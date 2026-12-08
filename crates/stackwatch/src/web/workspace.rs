//! The private personal software inventory.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use askama::Template;
use axum::extract::{
    DefaultBodyLimit, Form, FromRequest, FromRequestParts, Path, RawQuery, Request, State,
};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use subtle::ConstantTimeEq;
use tokio::time::{Instant, timeout};
use tower_sessions::{Session, session::Id};
use uuid::Uuid;

use super::authz::{Access, Principal, UserId};
use super::client_ip::ClientAddr;
use super::errors::{self, AppError};
use super::headers::same_origin;
use super::session::form_token;
use super::stack::Routes;
use crate::clock::SharedClock;
use crate::config::BaseUrl;
use crate::database::tenant::inventory::{
    InventoryStack, InventoryTeam, ParsedItem, StackCheckRequest,
};
use crate::database::tenant::{
    STACK_ITEM_NAME_MAX, STACK_ITEM_VERSION_MAX, Stack, StackItem, WebTransaction, WorkspaceWrite,
};
use crate::ui::{self, Layout};

mod imports;
mod match_review;
mod parsed_inventory;
mod recommendations;

pub(crate) const STACKS_PATH: &str = "/stack";
const STACK_NAME_MAX: usize = 80;
const WORKSPACE_FORM_MAX: usize = 4096;
const FORM_TRANSFER_DEADLINE: Duration = Duration::from_secs(5);
const WRITE_WINDOW: Duration = Duration::from_secs(60);
const WRITES_PER_USER: usize = 120;
const WRITES_PER_ADDRESS: usize = 240;
const WRITES_PER_REPLICA: usize = 600;
const PREVIEW_KEY: &str = "stack_item_preview";
const PREVIEW_LIFETIME_SECONDS: i64 = 600;

#[derive(Clone)]
pub(crate) struct WorkspaceState {
    database: PgPool,
    base: BaseUrl,
    clock: SharedClock,
    monitoring_enabled: bool,
    recommendations: Option<crate::finding_ai::Key>,
    writes: Arc<Mutex<VecDeque<WorkspaceWriteAttempt>>>,
}

impl WorkspaceState {
    pub(crate) fn new(database: PgPool, base: BaseUrl, clock: SharedClock) -> Self {
        Self {
            database,
            base,
            clock,
            monitoring_enabled: crate::monitoring::enabled(),
            recommendations: None,
            writes: Arc::default(),
        }
    }

    pub(crate) fn with_recommendations(mut self, key: Option<crate::finding_ai::Key>) -> Self {
        self.recommendations = key;
        self
    }

    fn allow_write(&self, user: UserId, address: Option<ClientAddr>) -> bool {
        let mut writes = self.writes.lock().expect("workspace write limiter");
        let at = Instant::now();
        while writes
            .front()
            .is_some_and(|prior| at - prior.at >= WRITE_WINDOW)
        {
            writes.pop_front();
        }
        if writes.len() >= WRITES_PER_REPLICA
            || writes.iter().filter(|prior| prior.user == user).count() >= WRITES_PER_USER
            || writes
                .iter()
                .filter(|prior| prior.address == address)
                .count()
                >= WRITES_PER_ADDRESS
        {
            return false;
        }
        writes.push_back(WorkspaceWriteAttempt { user, address, at });
        true
    }
}

struct WorkspaceWriteAttempt {
    user: UserId,
    address: Option<ClientAddr>,
    at: Instant,
}

pub(crate) fn routes(state: WorkspaceState) -> Routes {
    let routes = Routes::new()
        .route(Access::SignedIn, STACKS_PATH, get(stacks))
        .route(
            Access::SignedIn,
            "/stack/new",
            get(new_stack)
                .post(create_stack)
                .layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(Access::SignedIn, "/stack/{id}", get(stack_detail))
        .route(
            Access::SignedIn,
            "/stack/{id}/recommendations",
            get(recommendations::page)
                .post(recommendations::submit)
                .layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(
            Access::SignedIn,
            "/stack/{id}/items/{item}/match",
            get(match_review::page)
                .post(match_review::submit)
                .layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(
            Access::SignedIn,
            "/stack/{id}/check",
            post(run_stack_check).layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(Access::SignedIn, "/stack/{id}/items/new", get(new_item))
        .route(
            Access::SignedIn,
            "/stack/{id}/items/preview",
            post(preview_item).layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(
            Access::SignedIn,
            "/stack/{id}/items",
            post(save_item).layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(
            Access::SignedIn,
            "/stack/{id}/items/{item}/remove",
            get(confirm_item_removal)
                .post(remove_item)
                .layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        );
    imports::routes(routes).with_state(state)
}

async fn transaction(
    state: &WorkspaceState,
    principal: Principal,
) -> Result<WebTransaction, AppError> {
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    db(WebTransaction::begin(&state.database, user).await)
}

async fn visible_stack(
    state: &WorkspaceState,
    principal: Principal,
    id: &str,
) -> Result<(WebTransaction, InventoryStack), AppError> {
    let id = Uuid::parse_str(id).map_err(|_| AppError::NotFound)?;
    let mut tx = transaction(state, principal).await?;
    let stack = db(tx.inventory_stack(id).await)?.ok_or(AppError::NotFound)?;
    Ok((tx, stack))
}

async fn editable_stack(
    state: &WorkspaceState,
    principal: Principal,
    id: &str,
) -> Result<(WebTransaction, InventoryStack), AppError> {
    let (tx, stack) = visible_stack(state, principal, id).await?;
    if !stack.editable {
        return Err(AppError::Forbidden);
    }
    Ok((tx, stack))
}

async fn stacks(
    State(state): State<WorkspaceState>,
    principal: Principal,
) -> Result<Response, AppError> {
    let mut tx = transaction(&state, principal).await?;
    let stacks = db(tx.visible_stacks().await)?;
    let verified = db(tx.alert_address_verified().await)?;
    db(tx.commit().await)?;
    Ok(render(&StacksPage {
        layout: layout("Stacks"),
        stacks,
        verified,
    }))
}

async fn new_stack(
    State(state): State<WorkspaceState>,
    principal: Principal,
    session: Session,
) -> Result<Response, AppError> {
    let mut tx = transaction(&state, principal).await?;
    let teams = stack_choices(&mut tx).await?;
    db(tx.commit().await)?;
    Ok(render(&NewStackPage {
        layout: layout("Create a stack"),
        name: String::new(),
        error: None,
        csrf: csrf_token(&session).await?,
        teams,
    }))
}

#[derive(Deserialize)]
struct StackFields {
    name: String,
    team: Option<String>,
    continue_to: Option<String>,
}

async fn stack_choices(tx: &mut WebTransaction) -> Result<Vec<InventoryTeam>, AppError> {
    let verified = db(tx.alert_address_verified().await)?;
    let mut teams = db(tx.edit_teams().await)?;
    teams.retain(|team| team.personal || verified);
    Ok(teams)
}

async fn create_stack(
    State(state): State<WorkspaceState>,
    principal: Principal,
    WorkspaceForm { fields, csrf }: WorkspaceForm<StackFields>,
) -> Result<Response, AppError> {
    let mut tx = transaction(&state, principal).await?;
    let teams = stack_choices(&mut tx).await?;
    let name = fields.name.trim();
    let (status, error) = if !valid_text(name, STACK_NAME_MAX) {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a stack name of 1 to 80 characters.",
        )
    } else {
        let team = match fields.team {
            Some(id) => {
                let id = Uuid::parse_str(&id).map_err(|_| AppError::NotFound)?;
                teams.iter().find(|team| team.id == id)
            }
            None => teams.iter().find(|team| team.personal),
        }
        .ok_or(AppError::NotFound)?;
        match db(tx
            .create_workspace_stack(crate::database::tenant::TeamId(team.id), name)
            .await)?
        {
            WorkspaceWrite::Saved(stack) => {
                db(tx.commit().await)?;
                let mut destination = stack_path(&stack);
                if fields.continue_to.as_deref() == Some("import") {
                    destination.push_str("/import");
                }
                return Ok(Redirect::to(&destination).into_response());
            }
            WorkspaceWrite::LimitReached => (
                StatusCode::CONFLICT,
                "This team has reached its stack limit.",
            ),
            WorkspaceWrite::AlreadyExists => (
                StatusCode::CONFLICT,
                "A stack with that name already exists.",
            ),
        }
    };
    Ok(form_error(
        status,
        &NewStackPage {
            layout: layout("Create a stack"),
            name: name.to_owned(),
            error: Some(error),
            csrf,
            teams,
        },
    ))
}

async fn stack_detail(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
    session: Session,
) -> Result<Response, AppError> {
    let (mut tx, stack) = visible_stack(&state, principal, &id).await?;
    let items = db(tx.stack_items(stack.stack.id).await)?;
    let full = db(tx.active_capacity_reached(stack.team()).await)?;
    let can_request_check = stack.editable && !items.is_empty() && state.monitoring_enabled;
    let check_pending = can_request_check && db(tx.stack_check_pending(stack.stack.id).await)?;
    db(tx.commit().await)?;
    let check_notice = if stack.editable && state.monitoring_enabled {
        let query = query.as_deref().unwrap_or_default();
        let check = url::form_urlencoded::parse(query.as_bytes()).find(|(name, _)| name == "check");
        match check.as_ref().map(|(_, value)| value.as_ref()) {
            Some("queued") if !check_pending => Some("Check requested. See the results below."),
            Some("cooldown") => Some("A check was requested recently. Try again in a few minutes."),
            Some("empty") => Some("Add software to this stack before requesting a check."),
            _ => None,
        }
    } else {
        None
    };
    let check_csrf = if can_request_check && !check_pending {
        Some(csrf_token(&session).await?)
    } else {
        None
    };
    Ok(render(&StackPage {
        layout: layout("Stack"),
        stack: stack.stack,
        editable: stack.editable,
        items,
        full,
        monitoring_enabled: state.monitoring_enabled,
        check_pending,
        check_notice,
        check_csrf,
        recommendations_enabled: state.recommendations.is_some(),
    }))
}

#[derive(Deserialize)]
struct RunCheck {}

async fn run_stack_check(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    _: WorkspaceForm<RunCheck>,
) -> Result<Response, AppError> {
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let path = stack_path(&stack.stack);
    if !state.monitoring_enabled {
        return Ok(Redirect::to(&path).into_response());
    }
    let result = db(tx.request_stack_check(stack.stack.id).await)?;
    let status = match result {
        StackCheckRequest::Queued => "queued",
        StackCheckRequest::CoolingDown => "cooldown",
        StackCheckRequest::Empty => "empty",
        StackCheckRequest::Forbidden => return Err(AppError::Forbidden),
    };
    db(tx.commit().await)?;
    Ok(Redirect::to(&format!("{path}?check={status}")).into_response())
}

async fn new_item(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
) -> Result<Response, AppError> {
    let (tx, stack) = editable_stack(&state, principal, &id).await?;
    let stack = stack.stack;
    db(tx.commit().await)?;
    Ok(render(&item_form(
        stack,
        ItemFields::default(),
        None,
        csrf_token(&session).await?,
    )))
}

async fn confirm_item_removal(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path((id, item)): Path<(String, String)>,
    session: Session,
) -> Result<Response, AppError> {
    let item = Uuid::parse_str(&item).map_err(|_| AppError::NotFound)?;
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let (name, version) = db(tx.stack_item_name_and_version(stack.stack.id, item).await)?
        .ok_or(AppError::NotFound)?;
    db(tx.commit().await)?;
    Ok(render(&RemoveItemPage {
        layout: layout("Remove software"),
        stack: stack.stack,
        item,
        name,
        version,
        csrf: csrf_token(&session).await?,
    }))
}

#[derive(Deserialize)]
struct RemoveItem {
    action: String,
}

async fn remove_item(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path((id, item)): Path<(String, String)>,
    WorkspaceForm { fields, .. }: WorkspaceForm<RemoveItem>,
) -> Result<Response, AppError> {
    if fields.action != "remove" {
        return Err(AppError::Forbidden);
    }
    let item = Uuid::parse_str(&item).map_err(|_| AppError::NotFound)?;
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    if !db(tx.remove_stack_item(&stack, item).await)? {
        return Err(AppError::NotFound);
    }
    db(tx.commit().await)?;
    Ok(Redirect::to(&stack_path(&stack.stack)).into_response())
}

#[derive(Default, Deserialize)]
struct ItemFields {
    name: String,
    version: String,
}

#[derive(Serialize, Deserialize)]
struct ItemPreview {
    stack_id: String,
    token: String,
    fingerprint: [u8; 32],
    expires_at: i64,
}

async fn preview_item(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    WorkspaceForm { fields, csrf }: WorkspaceForm<ItemFields>,
) -> Result<Response, AppError> {
    let (tx, stack) = editable_stack(&state, principal, &id).await?;
    let stack = stack.stack;
    db(tx.commit().await)?;
    let fields = ItemFields {
        name: fields.name.trim().to_owned(),
        version: fields.version.trim().to_owned(),
    };
    if !valid_text(&fields.name, STACK_ITEM_NAME_MAX)
        || !valid_text(&fields.version, STACK_ITEM_VERSION_MAX)
    {
        return Ok(form_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            &item_form(
                stack,
                fields,
                Some(
                    "Enter a software name of up to 160 characters and a version of up to 80 characters.",
                ),
                csrf,
            ),
        ));
    }

    let preview = ItemPreview {
        stack_id: stack.id.to_string(),
        token: Id::default().to_string(),
        fingerprint: item_fingerprint(&fields.name, &fields.version),
        expires_at: state.clock.now().unix_timestamp() + PREVIEW_LIFETIME_SECONDS,
    };
    session
        .insert(PREVIEW_KEY, &preview)
        .await
        .map_err(|_| AppError::Internal)?;
    Ok(render(&PreviewPage {
        layout: layout("Preview software"),
        stack,
        name: fields.name,
        version: fields.version,
        token: preview.token,
        csrf,
    }))
}

#[derive(Deserialize)]
struct Confirmation {
    token: String,
    name: String,
    version: String,
}

async fn save_item(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    WorkspaceForm {
        fields: confirmation,
        csrf,
    }: WorkspaceForm<Confirmation>,
) -> Result<Response, AppError> {
    let (mut tx, inventory_stack) = editable_stack(&state, principal, &id).await?;
    let preview = session
        .get::<ItemPreview>(PREVIEW_KEY)
        .await
        .map_err(|_| AppError::Internal)?;
    let matches_preview = preview.is_some_and(|preview| {
        preview.stack_id == inventory_stack.stack.id.to_string()
            && bool::from(
                preview
                    .token
                    .as_bytes()
                    .ct_eq(confirmation.token.as_bytes()),
            )
            && preview.expires_at > state.clock.now().unix_timestamp()
            && preview.fingerprint == item_fingerprint(&confirmation.name, &confirmation.version)
    });
    if !matches_preview {
        return Ok(form_error(
            StatusCode::CONFLICT,
            &item_form(
                inventory_stack.stack,
                ItemFields::default(),
                Some("This preview is no longer active. Preview the item again."),
                csrf,
            ),
        ));
    }
    let fields = ItemFields {
        name: confirmation.name,
        version: confirmation.version,
    };
    let item = ParsedItem {
        kind: "product".into(),
        ecosystem: String::new(),
        package_key: None,
        product_id: None,
        item_key: fields.name.to_lowercase(),
        raw_name: fields.name.clone(),
        version_spec: fields.version.clone(),
        version_resolved: None,
        resolution: "unknown".into(),
        scope: String::new(),
    };
    let outcome = db(tx.add_typed_stack_item(&inventory_stack, &item).await)?;
    let stack = inventory_stack.stack;
    db(tx.commit().await)?;
    session
        .remove::<ItemPreview>(PREVIEW_KEY)
        .await
        .map_err(|_| AppError::Internal)?;
    let error = match outcome {
        WorkspaceWrite::Saved(_) => return Ok(Redirect::to(&stack_path(&stack)).into_response()),
        WorkspaceWrite::LimitReached => "Your personal workspace already has 50 software versions.",
        WorkspaceWrite::AlreadyExists => "This software version is already in your stack.",
    };
    Ok(form_error(
        StatusCode::CONFLICT,
        &item_form(stack, fields, Some(error), csrf),
    ))
}

fn valid_text(value: &str, maximum: usize) -> bool {
    !value.is_empty() && !value.chars().any(char::is_control) && value.chars().count() <= maximum
}

fn item_fingerprint(name: &str, version: &str) -> [u8; 32] {
    let mut digest = Sha256::new();
    // Length framing keeps the two fields distinct even on a malformed submission.
    digest.update((name.len() as u64).to_be_bytes());
    digest.update(name.as_bytes());
    digest.update(version.as_bytes());
    digest.finalize().into()
}

#[derive(Deserialize)]
struct WorkspaceForm<T> {
    #[serde(flatten)]
    fields: T,
    csrf: String,
}

impl<T: DeserializeOwned> FromRequest<WorkspaceState> for WorkspaceForm<T> {
    type Rejection = Response;

    async fn from_request(request: Request, state: &WorkspaceState) -> Result<Self, Response> {
        let (request, expected) = authorize_write(request, state).await?;
        let Form(form) = timeout(
            FORM_TRANSFER_DEADLINE,
            Form::<Self>::from_request(request, state),
        )
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT.into_response())?
        .map_err(IntoResponse::into_response)?;
        if !bool::from(form.csrf.as_bytes().ct_eq(expected.as_bytes())) {
            return Err(AppError::Forbidden.into_response());
        }
        Ok(form)
    }
}

async fn authorize_write(
    request: Request,
    state: &WorkspaceState,
) -> Result<(Request, String), Response> {
    let headers = request.headers();
    if !same_origin(headers, &state.base)
        || headers
            .get("sec-fetch-site")
            .is_some_and(|site| site != "same-origin")
    {
        return Err(AppError::Forbidden.into_response());
    }
    let (mut parts, body) = request.into_parts();
    let Ok(principal) = Principal::from_request_parts(&mut parts, state).await;
    let user = principal
        .user_id()
        .ok_or_else(|| AppError::NotFound.into_response())?;
    let address = parts.extensions.get::<ClientAddr>().copied();
    if !state.allow_write(user, address) {
        return Err((StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "60")]).into_response());
    }
    let session = Session::from_request_parts(&mut parts, state)
        .await
        .map_err(IntoResponse::into_response)?;
    let expected = csrf_token(&session)
        .await
        .map_err(IntoResponse::into_response)?;
    Ok((Request::from_parts(parts, body), expected))
}

async fn csrf_token(session: &Session) -> Result<String, AppError> {
    form_token(session).await.map_err(|_| AppError::Internal)
}

fn db<T>(result: sqlx::Result<T>) -> Result<T, AppError> {
    result.map_err(|_| AppError::Internal)
}

fn stack_path(stack: &Stack) -> String {
    format!("{STACKS_PATH}/{}", stack.id)
}

fn layout(title: &'static str) -> Layout {
    Layout::signed_in(title, STACKS_PATH)
}

fn render<T: Template>(template: &T) -> Response {
    let mut response = ui::render(template, true);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

fn form_error<T: Template>(status: StatusCode, page: &T) -> Response {
    let response = render(page);
    if response.status().is_server_error() {
        return response;
    }
    errors::deliberate_error((status, response).into_response())
}

fn item_form(
    stack: Stack,
    fields: ItemFields,
    error: Option<&'static str>,
    csrf: String,
) -> ItemFormPage {
    ItemFormPage {
        layout: layout("Add software"),
        stack,
        name: fields.name,
        version: fields.version,
        error,
        csrf,
    }
}

#[derive(Template)]
#[template(path = "stacks.html")]
struct StacksPage {
    layout: Layout,
    stacks: Vec<Stack>,
    verified: bool,
}

#[derive(Template)]
#[template(path = "stack-new.html")]
struct NewStackPage {
    layout: Layout,
    name: String,
    error: Option<&'static str>,
    csrf: String,
    teams: Vec<InventoryTeam>,
}

#[derive(Template)]
#[template(path = "stack-detail.html")]
struct StackPage {
    layout: Layout,
    stack: Stack,
    items: Vec<StackItem>,
    full: bool,
    editable: bool,
    monitoring_enabled: bool,
    check_pending: bool,
    check_notice: Option<&'static str>,
    check_csrf: Option<String>,
    recommendations_enabled: bool,
}

#[derive(Template)]
#[template(path = "stack-item-remove.html")]
struct RemoveItemPage {
    layout: Layout,
    stack: Stack,
    item: Uuid,
    name: String,
    version: String,
    csrf: String,
}

#[derive(Template)]
#[template(path = "stack-item-form.html")]
struct ItemFormPage {
    layout: Layout,
    stack: Stack,
    name: String,
    version: String,
    error: Option<&'static str>,
    csrf: String,
}

#[derive(Template)]
#[template(path = "stack-item-preview.html")]
struct PreviewPage {
    layout: Layout,
    stack: Stack,
    name: String,
    version: String,
    token: String,
    csrf: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SystemClock;

    #[tokio::test(start_paused = true)]
    async fn write_rate_limits_share_state_and_reset() {
        let state = WorkspaceState::new(
            PgPool::connect_lazy("postgres://127.0.0.1:1/unused").unwrap(),
            BaseUrl::parse("https://stackwatch.example.test").unwrap(),
            Arc::new(SystemClock),
        );
        let shared = state.clone();
        let address = ClientAddr("192.0.2.1".parse().unwrap());
        let distinct = ClientAddr("192.0.2.2".parse().unwrap());
        let first = UserId(Uuid::from_u128(1));
        let second = UserId(Uuid::from_u128(2));
        let third = UserId(Uuid::from_u128(3));
        for _ in 0..WRITES_PER_USER {
            assert!(state.allow_write(first, Some(address)));
        }
        assert!(!shared.allow_write(first, Some(distinct)));
        for _ in WRITES_PER_USER..WRITES_PER_ADDRESS {
            assert!(shared.allow_write(second, Some(address)));
        }
        assert!(!state.allow_write(third, Some(address)));
        assert!(shared.allow_write(third, Some(distinct)));
        tokio::time::advance(WRITE_WINDOW).await;
        assert!(state.allow_write(first, Some(address)));
    }
}

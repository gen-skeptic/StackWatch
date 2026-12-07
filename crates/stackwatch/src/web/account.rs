//! Tenant-scoped account settings, data control, and team membership.

use std::sync::Arc;

use askama::Template;
use axum::extract::{DefaultBodyLimit, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, query, query_as, query_scalar};
use tower_sessions::{Session, session::Id};
use uuid::Uuid;

use super::authz::{Access, Principal, UserId};
use super::errors::{self, AppError};
use super::oidc::Oidc;
use super::protected::{FormOrigin, ProtectedForm};
use super::session::{self, form_token};
use super::stack::Routes;
use crate::config::BaseUrl;
use crate::database::tenant::WebTransaction;
use crate::ui::{self, Layout};

mod teams;

const ACCOUNT: &str = "/account";
const FORM_LIMIT: usize = 4096;

#[derive(Clone)]
pub(crate) struct DeletionConfig {
    pepper: Arc<str>,
    path: String,
}

impl std::fmt::Debug for DeletionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeletionConfig(<redacted>)")
    }
}

impl DeletionConfig {
    pub(crate) fn new(pepper: String, path: String) -> Option<Self> {
        let flow = path.strip_prefix("/if/flow/")?.strip_suffix('/')?;
        (pepper.len() >= 32
            && !flow.is_empty()
            && flow.len() <= 100
            && flow.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| Self {
            pepper: pepper.into(),
            path,
        })
    }

    fn audit_hash(&self, user: UserId) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.pepper.as_bytes())
            .expect("HMAC accepts an arbitrary-length key");
        mac.update(user.0.as_bytes());
        mac.finalize()
            .into_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[derive(Clone)]
struct AccountState {
    database: PgPool,
    base: BaseUrl,
    oidc: Arc<Oidc>,
    deletion: Option<DeletionConfig>,
}

pub(crate) fn routes(
    database: PgPool,
    base: BaseUrl,
    oidc: Arc<Oidc>,
    deletion: Option<DeletionConfig>,
) -> Routes {
    let routes = Routes::new()
        .route(Access::SignedIn, ACCOUNT, get(account))
        .route(
            Access::SignedIn,
            "/account/email",
            form_limit(post(request_email)),
        )
        .route(
            Access::Public,
            "/verify-email",
            form_limit(get(verify_email_page).post(verify_email)),
        )
        .route(
            Access::SignedIn,
            "/alerts",
            form_limit(get(preferences).post(save_preferences)),
        )
        .route(
            Access::SignedIn,
            "/account/export",
            form_limit(post(export)),
        )
        .route(
            Access::SignedIn,
            "/account/sign-out-all",
            form_limit(post(sign_out_all)),
        )
        .route(
            Access::SignedIn,
            "/account/delete",
            form_limit(get(delete_page).post(delete_account)),
        );
    teams::routes(routes).with_state(AccountState {
        database,
        base,
        oidc,
        deletion,
    })
}

impl FormOrigin for AccountState {
    fn form_origin(&self) -> &BaseUrl {
        &self.base
    }
}

fn form_limit<S: Clone + Send + Sync + 'static>(
    router: axum::routing::MethodRouter<S>,
) -> axum::routing::MethodRouter<S> {
    router.layer(DefaultBodyLimit::max(FORM_LIMIT))
}

fn current_user(principal: Principal) -> Result<UserId, AppError> {
    principal.user_id().ok_or(AppError::Forbidden)
}

async fn tenant(database: &PgPool, user: UserId) -> Result<WebTransaction, AppError> {
    WebTransaction::begin(database, user)
        .await
        .map_err(db_error)
}

fn db_error(_: sqlx::Error) -> AppError {
    AppError::Internal
}

async fn csrf(session: &Session) -> Result<String, AppError> {
    form_token(session).await.map_err(|_| AppError::Internal)
}

fn private(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

// Browser fetch metadata and the Origin check require the same-origin
// referrer policy on pages with forms.
fn page<T: Template>(template: &T) -> Response {
    let mut response = ui::render(template, true);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

fn info(title: &'static str, message: &'static str) -> Response {
    page(&MessagePage {
        layout: Layout::signed_in(title, ACCOUNT),
        title,
        message,
    })
}

fn problem(status: StatusCode, title: &'static str, message: &'static str) -> Response {
    errors::deliberate_error((status, info(title, message)).into_response())
}

#[derive(Template)]
#[template(path = "account-settings.html")]
struct AccountPage {
    layout: Layout,
    csrf: String,
    email: String,
    verified: bool,
    deletion: bool,
}

async fn account(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let (email, verified) = email_status(&mut tx).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(page(&AccountPage {
        layout: Layout::signed_in("Your account", ACCOUNT),
        csrf: csrf(&session).await?,
        email,
        verified,
        deletion: state.deletion.is_some(),
    }))
}

async fn email_status(tx: &mut WebTransaction) -> Result<(String, bool), AppError> {
    let account = query_as("SELECT address, verified_at IS NOT NULL FROM app.email_address")
        .fetch_optional(tx.connection())
        .await
        .map_err(db_error)?;
    Ok(account.unwrap_or_default())
}

#[derive(Deserialize)]
struct AlertAddress {
    address: String,
}

fn alert_address(raw: &str) -> Option<String> {
    let value = raw.trim();
    let (local, domain) = value.split_once('@')?;
    if value.len() > 254
        || local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || !local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b))
        || !domain.contains('.')
        || !domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(format!("{local}@{}", domain.to_ascii_lowercase()))
}

async fn request_email(
    State(state): State<AccountState>,
    principal: Principal,
    ProtectedForm(form): ProtectedForm<AlertAddress>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let Some(address) = alert_address(&form.address) else {
        return Ok(problem(
            StatusCode::BAD_REQUEST,
            "Check the alert address",
            "Enter a valid email address.",
        ));
    };
    let token = Id::default().to_string();
    let digest = token_digest(&token);
    let mut tx = tenant(&state.database, user).await?;
    let pending: bool = query_scalar("SELECT app.request_alert_email($1, $2)")
        .bind(&address)
        .bind(digest.as_slice())
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    if pending {
        query("SELECT ops.enqueue_email_verification($1, $2, $3)")
            .bind(user.0)
            .bind(&address)
            .bind(&token)
            .execute(tx.connection())
            .await
            .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(info(
        "Check your email",
        "If a verification message is needed, it will arrive shortly. Open the link within 24 hours.",
    ))
}

fn token_digest(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn valid_link_token(token: &str) -> bool {
    token.len() == 22
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn query_token(query: Option<&str>) -> Option<String> {
    let query = query.filter(|data| data.len() <= 32)?;
    let mut fields = url::form_urlencoded::parse(query.as_bytes());
    let (key, token) = fields.next()?;
    (key == "token" && valid_link_token(&token) && fields.next().is_none())
        .then(|| token.into_owned())
}

#[derive(Template)]
#[template(path = "account-link.html")]
struct LinkPage {
    layout: Layout,
    signed_in: bool,
    title: &'static str,
    message: &'static str,
    action: &'static str,
    label: &'static str,
    csrf: String,
    token: String,
}

async fn link_page(
    principal: Principal,
    session: Session,
    token: String,
    title: &'static str,
    message: &'static str,
    action: &'static str,
    label: &'static str,
) -> Result<Response, AppError> {
    let signed_in = principal.user_id().is_some();
    let (layout, csrf, token) = if signed_in {
        (
            Layout::signed_in(title, ACCOUNT),
            csrf(&session).await?,
            token,
        )
    } else {
        let mut layout = Layout::public(title, "");
        layout.noindex = true;
        (layout, String::new(), String::new())
    };
    Ok(page(&LinkPage {
        layout,
        signed_in,
        title,
        message,
        action,
        label,
        csrf,
        token,
    }))
}

async fn verify_email_page(
    principal: Principal,
    session: Session,
    RawQuery(query): RawQuery,
) -> Result<Response, AppError> {
    let token = query_token(query.as_deref()).ok_or(AppError::NotFound)?;
    link_page(
        principal,
        session,
        token,
        "Verify your alert address",
        "Confirm this address for StackWatch alerts.",
        "/verify-email",
        "Verify address",
    )
    .await
}

#[derive(Deserialize)]
struct LinkToken {
    token: String,
}

async fn verify_email(
    State(state): State<AccountState>,
    principal: Principal,
    ProtectedForm(form): ProtectedForm<LinkToken>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    if !valid_link_token(&form.token) {
        return Err(AppError::NotFound);
    }
    let mut tx = tenant(&state.database, user).await?;
    let verified: bool = query_scalar("SELECT app.verify_email($1)")
        .bind(token_digest(&form.token).as_slice())
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    if !verified {
        return Ok(problem(
            StatusCode::BAD_REQUEST,
            "Verification link unavailable",
            "Sign in to the account that requested this link, or request a new one.",
        ));
    }
    Ok(Redirect::to("/alerts").into_response())
}

#[derive(Template)]
#[template(path = "account-alerts.html")]
struct PreferencesPage {
    layout: Layout,
    csrf: String,
    verified: bool,
    malware: bool,
    kev: bool,
    vuln: bool,
    eol: bool,
    lead: i32,
    digest: bool,
}

async fn preferences(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let (_, verified) = email_status(&mut tx).await?;
    let (kinds, lead, delivery): (Vec<String>, i32, String) =
        query_as("SELECT kinds, eol_lead_days, delivery FROM app.alert_preference")
            .fetch_optional(tx.connection())
            .await
            .map_err(db_error)?
            .unwrap_or_else(|| {
                (
                    ["malware", "kev", "vuln", "eol"].map(String::from).to_vec(),
                    90,
                    "immediate".into(),
                )
            });
    tx.commit().await.map_err(db_error)?;
    let enabled = |kind: &str| kinds.iter().any(|entry| entry == kind);
    Ok(page(&PreferencesPage {
        layout: Layout::signed_in("Alert preferences", "/alerts"),
        csrf: csrf(&session).await?,
        verified,
        malware: enabled("malware"),
        kev: enabled("kev"),
        vuln: enabled("vuln"),
        eol: enabled("eol"),
        lead,
        digest: delivery == "digest",
    }))
}

#[derive(Deserialize)]
struct PreferenceForm {
    malware: Option<String>,
    kev: Option<String>,
    vuln: Option<String>,
    eol: Option<String>,
    lead: String,
    delivery: String,
}

async fn save_preferences(
    State(state): State<AccountState>,
    principal: Principal,
    ProtectedForm(form): ProtectedForm<PreferenceForm>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let lead = form
        .lead
        .parse::<i32>()
        .ok()
        .filter(|days| (0..=365).contains(days));
    let Some(lead) = lead.filter(|_| matches!(form.delivery.as_str(), "immediate" | "digest"))
    else {
        return Ok(problem(
            StatusCode::BAD_REQUEST,
            "Check your preferences",
            "Choose a delivery schedule and an end-of-life warning between 0 and 365 days.",
        ));
    };
    let kinds: Vec<&str> = [
        ("malware", form.malware),
        ("kev", form.kev),
        ("vuln", form.vuln),
        ("eol", form.eol),
    ]
    .into_iter()
    .filter_map(|(kind, value)| value.map(|_| kind))
    .collect();
    let mut tx = tenant(&state.database, user).await?;
    query(
        "INSERT INTO app.alert_preference (user_id, kinds, eol_lead_days, delivery)
           VALUES ($1, $2, $3, $4)
           ON CONFLICT (user_id) DO UPDATE SET kinds = EXCLUDED.kinds,
               eol_lead_days = EXCLUDED.eol_lead_days, delivery = EXCLUDED.delivery",
    )
    .bind(user.0)
    .bind(&kinds)
    .bind(lead)
    .bind(&form.delivery)
    .execute(tx.connection())
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(Redirect::to("/alerts").into_response())
}

#[derive(Deserialize)]
struct EmptyForm {}

async fn export(
    State(state): State<AccountState>,
    principal: Principal,
    ProtectedForm(_): ProtectedForm<EmptyForm>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    let data: sqlx::types::Json<serde_json::Value> = query_scalar(
        "SELECT pg_catalog.jsonb_build_object(
           'version', 1,
           'generated_at', pg_catalog.now(),
           'stacks', COALESCE((SELECT pg_catalog.jsonb_agg(
               pg_catalog.jsonb_build_object('id', stack.id, 'team_id', stack.team_id,
                   'name', stack.name) ORDER BY stack.id)
               FROM app.stack AS stack), '[]'::jsonb),
           'items', COALESCE((SELECT pg_catalog.jsonb_agg(
               pg_catalog.to_jsonb(item) ORDER BY item.id)
               FROM app.stack_item AS item), '[]'::jsonb),
           'findings', COALESCE((SELECT pg_catalog.jsonb_agg(
               pg_catalog.to_jsonb(finding) ORDER BY finding.id)
               FROM app.finding AS finding), '[]'::jsonb),
           'sites', COALESCE((SELECT pg_catalog.jsonb_agg(
               pg_catalog.jsonb_build_object('id', site.id, 'stack_id', site.stack_id,
                   'hostname', site.hostname, 'verified_at', site.verified_at)
               ORDER BY site.id) FROM app.site AS site), '[]'::jsonb),
           'site_scans', COALESCE((SELECT pg_catalog.jsonb_agg(
               pg_catalog.to_jsonb(scan) ORDER BY scan.id)
               FROM app.site_scan AS scan), '[]'::jsonb)
         )",
    )
    .fetch_one(tx.connection())
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    let body = serde_json::to_vec(&data.0).map_err(|_| AppError::Internal)?;
    Ok(private(
        (
            [
                (header::CONTENT_TYPE, "application/json"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"stackwatch.json\"",
                ),
            ],
            body,
        )
            .into_response(),
    ))
}

async fn sign_out_all(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
    ProtectedForm(_): ProtectedForm<EmptyForm>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let mut tx = tenant(&state.database, user).await?;
    query("SELECT app.end_my_sessions()")
        .execute(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    let cookie = session::sign_out(&session)
        .await
        .map_err(|_| AppError::Internal)?;
    let destination = state.oidc.end_session_url().await;
    Ok(clear_session(
        page(&ClosedPage {
            layout: closed_layout("Signed out"),
            title: "Signed out everywhere",
            message: "All of your StackWatch sessions have ended.",
            destination: destination.as_ref().map(url::Url::as_str),
            label: "Continue to the sign-in service",
            script_file: crate::assets::LOGOUT_SCRIPT_FILE,
        }),
        cookie,
    ))
}

#[derive(Template)]
#[template(path = "account-delete.html")]
struct DeletePage {
    layout: Layout,
    csrf: String,
    fresh: bool,
}

async fn delete_page(
    State(state): State<AccountState>,
    session: Session,
) -> Result<Response, AppError> {
    if state.deletion.is_none() {
        return Ok(problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "Account deletion is temporarily unavailable",
            "Try again later.",
        ));
    }
    let fresh = session::step_up_time(&session)
        .await
        .map_err(|_| AppError::Internal)?
        .is_some_and(|time| state.oidc.is_fresh_authentication(time));
    Ok(page(&DeletePage {
        layout: Layout::signed_in("Delete your account", ACCOUNT),
        csrf: csrf(&session).await?,
        fresh,
    }))
}

#[derive(Deserialize)]
struct DeleteForm {
    confirmation: String,
}

async fn delete_account(
    State(state): State<AccountState>,
    principal: Principal,
    session: Session,
    ProtectedForm(form): ProtectedForm<DeleteForm>,
) -> Result<Response, AppError> {
    let user = current_user(principal)?;
    let Some(deletion) = &state.deletion else {
        return Ok(problem(
            StatusCode::SERVICE_UNAVAILABLE,
            "Account deletion is temporarily unavailable",
            "Try again later.",
        ));
    };
    let fresh = session::step_up_time(&session)
        .await
        .map_err(|_| AppError::Internal)?
        .is_some_and(|time| state.oidc.is_fresh_authentication(time));
    if !fresh || form.confirmation != "delete" {
        return Ok(Redirect::to("/account/delete").into_response());
    }
    let mut tx = tenant(&state.database, user).await?;
    let deleted: bool = query_scalar("SELECT app.delete_account($1)")
        .bind(deletion.audit_hash(user))
        .fetch_one(tx.connection())
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    if !deleted {
        return Ok(problem(
            StatusCode::CONFLICT,
            "Resolve shared team ownership",
            "Transfer ownership or delete shared teams before deleting your account.",
        ));
    }
    let cookie = session::sign_out(&session)
        .await
        .map_err(|_| AppError::Internal)?;
    let destination = state.oidc.same_provider_url(&deletion.path);
    Ok(clear_session(
        page(&ClosedPage {
            layout: closed_layout("Account deleted"),
            title: "Your StackWatch account has been deleted",
            message: "Finish deleting your sign-in record in the sign-in service.",
            destination: Some(destination.as_str()),
            label: "Delete your sign-in record",
            script_file: crate::assets::LOGOUT_SCRIPT_FILE,
        }),
        cookie,
    ))
}

fn closed_layout(title: &'static str) -> Layout {
    let mut layout = Layout::public(title, "");
    layout.noindex = true;
    layout
}

fn clear_session(mut response: Response, cookie: HeaderValue) -> Response {
    response.headers_mut().append(header::SET_COOKIE, cookie);
    response.headers_mut().insert(
        "clear-site-data",
        HeaderValue::from_static("\"cache\", \"storage\""),
    );
    private(response)
}

#[derive(Template)]
#[template(path = "account-closed.html")]
struct ClosedPage<'a> {
    layout: Layout,
    title: &'static str,
    message: &'static str,
    destination: Option<&'a str>,
    label: &'static str,
    script_file: &'static str,
}

#[derive(Template)]
#[template(path = "account-message.html")]
struct MessagePage {
    layout: Layout,
    title: &'static str,
    message: &'static str,
}

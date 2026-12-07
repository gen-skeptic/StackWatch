//! Preview-confirm software entry and manifest re-import.

use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, RawQuery, Request};
use axum::http::header;
use sqlx::{query, query_as, types::Json};
use tokio::sync::{Semaphore, SemaphorePermit};
use url::form_urlencoded;

use super::parsed_inventory::{self, ImportKind, PASTE_MAX, UPLOAD_MAX};
use super::*;
use crate::database::tenant::inventory::{ApplyImport, CatalogMatch, ImportInput, ImportPlan};
use crate::web::session;

const IMPORT_PREVIEW: &str = "import";
const CATALOG_PREVIEW: &str = "catalog";
const INPUT_LIMIT: usize = UPLOAD_MAX + 64 * 1024;
const PARSE_DEADLINE: Duration = Duration::from_secs(4);
static IMPORT_PARSES: Semaphore = Semaphore::const_new(3);

pub(super) fn routes(routes: Routes<WorkspaceState>) -> Routes<WorkspaceState> {
    routes
        .route(Access::SignedIn, "/stack/{id}/import", get(import_form))
        .route(
            Access::SignedIn,
            "/stack/{id}/import/preview",
            post(import_preview).layer(DefaultBodyLimit::max(INPUT_LIMIT)),
        )
        .route(
            Access::SignedIn,
            "/stack/{id}/import/apply",
            post(import_apply).layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(Access::SignedIn, "/stack/{id}/catalog", get(catalog))
        .route(
            Access::SignedIn,
            "/stack/{id}/catalog/version",
            get(catalog_version),
        )
        .route(
            Access::SignedIn,
            "/stack/{id}/catalog/preview",
            post(catalog_preview).layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
        .route(
            Access::SignedIn,
            "/stack/{id}/catalog/apply",
            post(catalog_apply).layer(DefaultBodyLimit::max(WORKSPACE_FORM_MAX)),
        )
}

#[derive(Template)]
#[template(path = "stack-import-form.html")]
struct ImportPage {
    layout: Layout,
    stack: Stack,
    csrf: String,
    error: Option<&'static str>,
}

async fn import_form(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
) -> Result<Response, AppError> {
    let (tx, stack) = editable_stack(&state, principal, &id).await?;
    db(tx.commit().await)?;
    Ok(render(&ImportPage {
        layout: layout("Import software"),
        stack: stack.stack,
        csrf: csrf_token(&session).await?,
        error: None,
    }))
}

struct ImportUpload {
    content: Vec<u8>,
    kind: ImportKind,
    label: String,
    csrf: String,
    permit: SemaphorePermit<'static>,
}

struct UploadFields {
    csrf: Option<String>,
    format: Option<String>,
    label: Option<String>,
    paste: Option<Vec<u8>>,
    file: Option<(String, Vec<u8>)>,
}

impl FromRequest<WorkspaceState> for ImportUpload {
    type Rejection = Response;

    async fn from_request(request: Request, state: &WorkspaceState) -> Result<Self, Response> {
        let (request, expected) = authorize_write(request, state).await?;
        let permit = IMPORT_PARSES.try_acquire().map_err(|_| {
            (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "5")]).into_response()
        })?;
        let fields = timeout(FORM_TRANSFER_DEADLINE, read_upload(request, state))
            .await
            .map_err(|_| StatusCode::REQUEST_TIMEOUT.into_response())??;
        let csrf = fields
            .csrf
            .ok_or_else(|| AppError::Forbidden.into_response())?;
        if !bool::from(expected.as_bytes().ct_eq(csrf.as_bytes())) {
            return Err(AppError::Forbidden.into_response());
        }
        let kind = match fields.format.as_deref() {
            Some("package") => ImportKind::Package,
            Some("lockfile") => ImportKind::Lockfile,
            Some("compose") => ImportKind::Compose,
            Some("kubernetes") => ImportKind::Kubernetes,
            _ => {
                return Err(upload_error(
                    "Choose the format of the file you want to import.",
                ));
            }
        };
        let label = fields.label.unwrap_or_default().trim().to_owned();
        if !valid_text(&label, 60) {
            return Err(upload_error("Enter an import label of 1 to 60 characters."));
        }
        let paste = fields
            .paste
            .filter(|bytes| !bytes.iter().all(u8::is_ascii_whitespace));
        let content = match (paste, fields.file) {
            (Some(bytes), None) => bytes,
            (None, Some((filename, bytes))) if kind.accepts_filename(&filename) => bytes,
            (None, Some(_)) => {
                return Err(upload_error(
                    "Choose a file that matches the selected format.",
                ));
            }
            _ => {
                return Err(upload_error(
                    "Choose a file to upload or paste its contents.",
                ));
            }
        };
        Ok(Self {
            content,
            kind,
            label,
            csrf,
            permit,
        })
    }
}

fn upload_error(message: &'static str) -> Response {
    errors::deliberate_error(
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            ui::error_page("Import could not be prepared", message),
        )
            .into_response(),
    )
}

async fn read_upload(request: Request, state: &WorkspaceState) -> Result<UploadFields, Response> {
    let mut multipart = Multipart::from_request(request, state)
        .await
        .map_err(IntoResponse::into_response)?;
    let mut fields = UploadFields {
        csrf: None,
        format: None,
        label: None,
        paste: None,
        file: None,
    };
    let unknown = || upload_error("Start again from the import form on the stack page.");
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(IntoResponse::into_response)?
    {
        let name = field.name().ok_or_else(unknown)?.to_owned();
        let filename = field
            .file_name()
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let limit = match name.as_str() {
            "file" => UPLOAD_MAX,
            "paste" => PASTE_MAX,
            "csrf" | "format" | "label" => 512,
            _ => return Err(unknown()),
        };
        let mut field = field;
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(IntoResponse::into_response)? {
            if bytes.len() + chunk.len() > limit {
                return Err(StatusCode::PAYLOAD_TOO_LARGE.into_response());
            }
            bytes.extend_from_slice(&chunk);
        }
        match name.as_str() {
            "file" if fields.file.is_none() => {
                if let Some(filename) = filename {
                    if filename.len() > 255 {
                        return Err(unknown());
                    }
                    fields.file = Some((filename, bytes));
                }
            }
            "paste" if fields.paste.is_none() => fields.paste = Some(bytes),
            "csrf" if fields.csrf.is_none() => {
                fields.csrf = Some(String::from_utf8(bytes).map_err(|_| unknown())?)
            }
            "format" if fields.format.is_none() => {
                fields.format = Some(String::from_utf8(bytes).map_err(|_| unknown())?)
            }
            "label" if fields.label.is_none() => {
                fields.label = Some(String::from_utf8(bytes).map_err(|_| unknown())?)
            }
            _ => return Err(unknown()),
        }
    }
    Ok(fields)
}

#[derive(Template)]
#[template(path = "stack-import-review.html")]
struct ImportReview {
    layout: Layout,
    stack: Stack,
    title: String,
    plan: ImportPlan,
    warnings: usize,
    ranges: usize,
    csrf: String,
    confirmation: String,
}

async fn import_preview(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    upload: ImportUpload,
) -> Result<Response, AppError> {
    let (tx, stack) = editable_stack(&state, principal, &id).await?;
    db(tx.commit().await)?;
    let ImportUpload {
        content,
        kind,
        label,
        csrf,
        permit,
    } = upload;
    let budgeted = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let input_hash = Sha256::digest(&content).into();
        parsed_inventory::parse(kind, &content).map(|result| (input_hash, result))
    });
    let result = match timeout(PARSE_DEADLINE, budgeted).await {
        Err(_) => {
            return Ok(upload_error(
                "The file took too long to read. Try a smaller file.",
            ));
        }
        Ok(result) => result.map_err(|_| AppError::Internal)?,
    };
    let (input_hash, parsed) = match result {
        Ok(parsed) => parsed,
        Err(error) => {
            return Ok(form_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                &ImportPage {
                    layout: layout("Import software"),
                    stack: stack.stack,
                    csrf,
                    error: Some(error.message()),
                },
            ));
        }
    };
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let mut input = ImportInput {
        kind: kind.key().into(),
        source: format!("{}:{label}", kind.key()),
        input_hash,
        warnings: parsed.warnings,
        items: parsed.items,
    };
    if matches!(kind, ImportKind::Compose | ImportKind::Kubernetes) {
        db(tx.attach_docker_products(&mut input.items).await)?;
    }
    let plan = db(tx.plan_import(stack.stack.id, &input).await)?;
    let snapshot = plan_digest(&plan)?;
    let confirmation = save_pending(
        &mut tx,
        &state,
        &session,
        IMPORT_PREVIEW,
        stack.stack.id,
        &input,
        &snapshot,
    )
    .await?;
    db(tx.commit().await)?;
    Ok(render(&ImportReview {
        layout: layout("Preview import"),
        stack: stack.stack,
        title: label,
        warnings: input.warnings,
        ranges: input
            .items
            .iter()
            .filter(|item| item.resolution == "range")
            .count(),
        plan,
        csrf,
        confirmation,
    }))
}

#[derive(Deserialize)]
struct ConfirmInput {
    confirmation: String,
}

#[derive(sqlx::FromRow)]
struct PendingWrite<T> {
    payload: Json<T>,
    snapshot: Vec<u8>,
}

fn plan_digest(plan: &ImportPlan) -> Result<[u8; 32], AppError> {
    let encoded = serde_json::to_vec(plan).map_err(|_| AppError::Internal)?;
    Ok(Sha256::digest(&encoded).into())
}

fn session_key(session: &Session) -> Result<Vec<u8>, AppError> {
    let id = session.id().ok_or(AppError::NotFound)?;
    Ok(session::digest(&id))
}

async fn save_pending<T: Serialize>(
    tx: &mut WebTransaction,
    state: &WorkspaceState,
    session: &Session,
    kind: &str,
    stack: Uuid,
    payload: &T,
    snapshot: &[u8; 32],
) -> Result<String, AppError> {
    let token = Id::default().to_string();
    let expires = state.clock.now() + time::Duration::seconds(PREVIEW_LIFETIME_SECONDS);
    db(query(
        "INSERT INTO sessions.inventory_preview (session_id, kind, stack_id, token_hash, snapshot, payload, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (session_id, kind) DO UPDATE
             SET stack_id = EXCLUDED.stack_id, token_hash = EXCLUDED.token_hash,
                 snapshot = EXCLUDED.snapshot, payload = EXCLUDED.payload, expires_at = EXCLUDED.expires_at",
    )
    .bind(session_key(session)?)
    .bind(kind)
    .bind(stack)
    .bind(Sha256::digest(token.as_bytes()).as_slice())
    .bind(snapshot.as_slice())
    .bind(Json(payload))
    .bind(expires)
    .execute(tx.connection())
    .await)?;
    Ok(token)
}

async fn pending<T: DeserializeOwned + Send + Unpin + 'static>(
    tx: &mut WebTransaction,
    state: &WorkspaceState,
    session: &Session,
    kind: &str,
    stack: Uuid,
    hash: &[u8; 32],
) -> Result<Option<PendingWrite<T>>, AppError> {
    db(query_as(
        "SELECT payload, snapshot FROM sessions.inventory_preview
         WHERE session_id = $1 AND kind = $2 AND stack_id = $3 AND token_hash = $4
           AND expires_at > $5
         FOR UPDATE",
    )
    .bind(session_key(session)?)
    .bind(kind)
    .bind(stack)
    .bind(hash.as_slice())
    .bind(state.clock.now())
    .fetch_optional(tx.connection())
    .await)
}

fn confirmation_hash(fields: &ConfirmInput) -> Option<[u8; 32]> {
    fields.confirmation.parse::<Id>().ok()?;
    Some(Sha256::digest(fields.confirmation.as_bytes()).into())
}

async fn consume_pending(
    tx: &mut WebTransaction,
    session: &Session,
    kind: &str,
) -> Result<(), AppError> {
    db(
        query("DELETE FROM sessions.inventory_preview WHERE session_id = $1 AND kind = $2")
            .bind(session_key(session)?)
            .bind(kind)
            .execute(tx.connection())
            .await,
    )?;
    Ok(())
}

fn stale_preview() -> Response {
    errors::deliberate_error(
        (
            StatusCode::CONFLICT,
            ui::error_page(
                "Preview expired",
                "Open the stack and preview your changes again.",
            ),
        )
            .into_response(),
    )
}

async fn import_apply(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    WorkspaceForm { fields, csrf }: WorkspaceForm<ConfirmInput>,
) -> Result<Response, AppError> {
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let Some(confirmation) = confirmation_hash(&fields) else {
        return Ok(stale_preview());
    };
    let Some(preview) = pending::<ImportInput>(
        &mut tx,
        &state,
        &session,
        IMPORT_PREVIEW,
        stack.stack.id,
        &confirmation,
    )
    .await?
    else {
        return Ok(stale_preview());
    };
    let Json(input) = preview.payload;
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    db(tx.import_lock(user, stack.team()).await)?;
    let plan = db(tx.plan_import(stack.stack.id, &input).await)?;
    let snapshot = plan_digest(&plan)?;
    if !bool::from(preview.snapshot.as_slice().ct_eq(&snapshot)) {
        return Ok(stale_preview());
    }
    let outcome = db(tx
        .apply_import(&stack, user, &input, plan, &confirmation)
        .await)?;
    if matches!(outcome, ApplyImport::Saved) {
        consume_pending(&mut tx, &session, IMPORT_PREVIEW).await?;
    }
    db(tx.commit().await)?;
    match outcome {
        ApplyImport::Stale => Ok(stale_preview()),
        ApplyImport::Saved => Ok(Redirect::to(&stack_path(&stack.stack)).into_response()),
        ApplyImport::Limit => Ok(form_error(
            StatusCode::CONFLICT,
            &ImportPage {
                layout: layout("Import software"),
                stack: stack.stack,
                csrf,
                error: Some(
                    "This import would exceed the 50-item limit. Verify your alert address for more capacity.",
                ),
            },
        )),
        ApplyImport::Rate => Ok(form_error(
            StatusCode::TOO_MANY_REQUESTS,
            &ImportPage {
                layout: layout("Import software"),
                stack: stack.stack,
                csrf,
                error: Some("You can import up to ten files an hour. Try again later."),
            },
        )),
    }
}

#[derive(Template)]
#[template(path = "stack-catalog.html")]
struct CatalogPage {
    layout: Layout,
    stack: Stack,
    term: String,
    choices: Vec<CatalogChoice>,
}

struct CatalogChoice {
    name: String,
    description: String,
    selection: String,
}

impl From<CatalogMatch> for CatalogChoice {
    fn from(result: CatalogMatch) -> Self {
        let selection = form_urlencoded::Serializer::new(String::new())
            .append_pair("ecosystem", &result.ecosystem)
            .append_pair("package", &result.package_key)
            .append_pair("product", &result.product_id)
            .finish();
        let description = if result.ecosystem.is_empty() {
            "Product".into()
        } else {
            format!("{} · {}", result.ecosystem, result.package_key)
        };
        Self {
            name: result.name,
            description,
            selection,
        }
    }
}

async fn catalog(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, AppError> {
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let term = form_urlencoded::parse(query.as_deref().unwrap_or("").as_bytes())
        .find(|(key, _)| key == "q")
        .map_or_else(String::new, |(_, value)| value.trim().to_owned());
    let choices = if valid_text(&term, 100) && term.chars().count() >= 2 {
        db(tx.search_catalog(&term).await)?
            .into_iter()
            .map(CatalogChoice::from)
            .collect()
    } else {
        Vec::new()
    };
    db(tx.commit().await)?;
    Ok(render(&CatalogPage {
        layout: layout("Search software"),
        stack: stack.stack,
        term,
        choices,
    }))
}

#[derive(Default, Deserialize)]
struct CatalogFields {
    ecosystem: String,
    package: String,
    product: String,
    #[serde(default)]
    version: String,
}

async fn catalog_lookup(
    tx: &mut WebTransaction,
    fields: &CatalogFields,
) -> Result<CatalogMatch, AppError> {
    if fields.product.is_empty()
        && valid_text(&fields.ecosystem, 32)
        && valid_text(&fields.package, 480)
    {
        db(tx
            .select_catalog_package(&fields.ecosystem, &fields.package)
            .await)?
    } else if fields.ecosystem.is_empty() && fields.package.is_empty() {
        let id = Uuid::parse_str(&fields.product).map_err(|_| AppError::NotFound)?;
        db(tx.select_catalog_product(id).await)?
    } else {
        None
    }
    .ok_or(AppError::NotFound)
}

#[derive(Template)]
#[template(path = "stack-catalog-version.html")]
struct CatalogVersionPage {
    layout: Layout,
    stack: Stack,
    choice: CatalogMatch,
    csrf: String,
    error: Option<&'static str>,
    version: String,
}

async fn catalog_version(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
    session: Session,
) -> Result<Response, AppError> {
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let mut fields = CatalogFields::default();
    for (name, value) in form_urlencoded::parse(query.as_deref().unwrap_or("").as_bytes()) {
        match name.as_ref() {
            "ecosystem" => fields.ecosystem = value.into_owned(),
            "package" => fields.package = value.into_owned(),
            "product" => fields.product = value.into_owned(),
            _ => {}
        }
    }
    let choice = catalog_lookup(&mut tx, &fields).await?;
    db(tx.commit().await)?;
    Ok(render(&CatalogVersionPage {
        layout: layout("Choose a version"),
        stack: stack.stack,
        choice,
        csrf: csrf_token(&session).await?,
        error: None,
        version: String::new(),
    }))
}

fn catalog_item(choice: &CatalogMatch, version: &str) -> Option<ParsedItem> {
    if !valid_text(version, 128) || version.contains([':', '@', '/', '\\', '?', '#']) {
        return None;
    }
    let product = choice.ecosystem.is_empty();
    let exact = match choice.ecosystem.as_str() {
        "npm" | "crates.io" => semver::Version::parse(version).is_ok(),
        "go" => semver::Version::parse(version.strip_prefix('v').unwrap_or(version)).is_ok(),
        "pypi" => version.parse::<pep440_rs::Version>().is_ok(),
        "" => version.bytes().next().is_some_and(|b| b.is_ascii_digit()),
        _ => false,
    };
    Some(ParsedItem {
        kind: if product { "product" } else { "package" }.into(),
        ecosystem: choice.ecosystem.clone(),
        package_key: (!product).then(|| choice.package_key.clone()),
        product_id: product.then(|| choice.product_id.clone()),
        item_key: if product {
            choice.product_id.clone()
        } else {
            choice.package_key.clone()
        },
        raw_name: choice.name.clone(),
        version_spec: version.into(),
        version_resolved: exact.then(|| version.into()),
        resolution: if exact { "pinned" } else { "range" }.into(),
        scope: if product { "" } else { "runtime" }.into(),
    })
}

#[derive(Template)]
#[template(path = "stack-catalog-preview.html")]
struct CatalogPreviewPage {
    layout: Layout,
    stack: Stack,
    item: ParsedItem,
    csrf: String,
    confirmation: String,
}

async fn catalog_preview(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    WorkspaceForm { fields, csrf }: WorkspaceForm<CatalogFields>,
) -> Result<Response, AppError> {
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let choice = catalog_lookup(&mut tx, &fields).await?;
    let version = fields.version.trim();
    let item = match catalog_item(&choice, version) {
        Some(item) => item,
        None => {
            return Ok(form_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                &CatalogVersionPage {
                    layout: layout("Choose a version"),
                    stack: stack.stack,
                    choice,
                    csrf,
                    error: Some("Enter the software version or tag, up to 128 characters."),
                    version: String::new(),
                },
            ));
        }
    };
    let confirmation = save_pending(
        &mut tx,
        &state,
        &session,
        CATALOG_PREVIEW,
        stack.stack.id,
        &item,
        &[0; 32],
    )
    .await?;
    db(tx.commit().await)?;
    Ok(render(&CatalogPreviewPage {
        layout: layout("Preview software"),
        stack: stack.stack,
        item,
        csrf,
        confirmation,
    }))
}

async fn catalog_apply(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    WorkspaceForm { fields, .. }: WorkspaceForm<ConfirmInput>,
) -> Result<Response, AppError> {
    let (mut tx, stack) = editable_stack(&state, principal, &id).await?;
    let Some(confirmation) = confirmation_hash(&fields) else {
        return Ok(stale_preview());
    };
    let Some(preview) = pending::<ParsedItem>(
        &mut tx,
        &state,
        &session,
        CATALOG_PREVIEW,
        stack.stack.id,
        &confirmation,
    )
    .await?
    else {
        return Ok(stale_preview());
    };
    let Json(item) = preview.payload;
    let result = db(tx.add_typed_stack_item(&stack, &item).await)?;
    consume_pending(&mut tx, &session, CATALOG_PREVIEW).await?;
    db(tx.commit().await)?;
    match result {
        WorkspaceWrite::Saved(()) => Ok(Redirect::to(&stack_path(&stack.stack)).into_response()),
        WorkspaceWrite::LimitReached => {
            Ok(upload_error("This workspace has reached its item limit."))
        }
        WorkspaceWrite::AlreadyExists => Ok(upload_error("This version is already in the stack.")),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;

    use super::*;
    use crate::clock::SystemClock;

    #[tokio::test]
    async fn multipart_preserves_the_selected_input_without_storing_either_source() {
        let state = WorkspaceState::new(
            PgPool::connect_lazy("postgres://127.0.0.1:1/unused").unwrap(),
            BaseUrl::parse("https://stackwatch.example.test").unwrap(),
            Arc::new(SystemClock),
        );
        let image = "kind: Pod\nspec:\n  containers: [{image: nginx:1.26}]";
        for section in [
            format!("name=\"paste\"\r\n\r\n{image}"),
            format!(
                "name=\"file\"; filename=\"workloads.yaml\"\r\nContent-Type: text/yaml\r\n\r\n{image}"
            ),
        ] {
            let body = format!(
                "--fixture\r\nContent-Disposition: form-data; {section}\r\n--fixture--\r\n"
            );
            let request = Request::post("/stack/workspace/import/preview")
                .header(
                    header::CONTENT_TYPE,
                    "multipart/form-data; boundary=fixture",
                )
                .body(Body::from(body))
                .unwrap();
            let input = match read_upload(request, &state).await {
                Ok(fields) => fields
                    .paste
                    .or_else(|| fields.file.map(|(_, bytes)| bytes))
                    .unwrap(),
                Err(_) => panic!("valid multipart fixture"),
            };
            let result = parsed_inventory::parse(ImportKind::Kubernetes, &input).unwrap();
            assert_eq!(result.items.len(), 1);
            assert_eq!(result.items[0].item_key, "docker.io/library/nginx");
        }
    }
}

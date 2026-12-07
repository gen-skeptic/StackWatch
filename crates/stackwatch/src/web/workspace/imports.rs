//! Preview-confirm software entry and manifest re-import.

use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, RawQuery, Request};
use axum::http::header;
use tokio::sync::{Semaphore, SemaphorePermit};
use url::form_urlencoded;

use super::parsed_inventory::{self, ImportKind, PASTE_MAX, UPLOAD_MAX};
use super::*;
use crate::database::tenant::inventory::{ApplyImport, CatalogMatch, ImportInput, ImportPlan};

const IMPORT_PREVIEW: &str = "stackwatch_import_preview";
const CATALOG_PREVIEW: &str = "stackwatch_catalog_preview";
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
            post(import_apply).layer(DefaultBodyLimit::max(INPUT_LIMIT)),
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
    payload: String,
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
    db(tx.commit().await)?;
    let payload = encode(&input)?;
    let snapshot = Sha256::digest(encode(&plan)?.as_bytes()).into();
    let confirmation = save_pending(
        &state,
        &session,
        IMPORT_PREVIEW,
        stack.stack.id,
        &payload,
        snapshot,
    )
    .await?;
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
        payload,
    }))
}

#[derive(Deserialize)]
struct ConfirmInput {
    confirmation: String,
    payload: String,
}

#[derive(Serialize, Deserialize)]
struct PendingWrite {
    stack: String,
    token: String,
    payload: [u8; 32],
    snapshot: [u8; 32],
    expires_at: i64,
}

fn encode<T: Serialize>(value: &T) -> Result<String, AppError> {
    serde_json::to_string(value).map_err(|_| AppError::Internal)
}

async fn save_pending(
    state: &WorkspaceState,
    session: &Session,
    key: &str,
    stack: Uuid,
    payload: &str,
    snapshot: [u8; 32],
) -> Result<String, AppError> {
    let token = Id::default().to_string();
    let pending = PendingWrite {
        stack: stack.to_string(),
        token: token.clone(),
        payload: Sha256::digest(payload.as_bytes()).into(),
        snapshot,
        expires_at: state.clock.now().unix_timestamp() + PREVIEW_LIFETIME_SECONDS,
    };
    session
        .insert(key, pending)
        .await
        .map_err(|_| AppError::Internal)?;
    Ok(token)
}

async fn pending(
    state: &WorkspaceState,
    session: &Session,
    key: &str,
    stack: Uuid,
    fields: &ConfirmInput,
) -> Result<Option<PendingWrite>, AppError> {
    let pending = session
        .get::<PendingWrite>(key)
        .await
        .map_err(|_| AppError::Internal)?;
    let payload: [u8; 32] = Sha256::digest(fields.payload.as_bytes()).into();
    Ok(pending.filter(|pending| {
        pending.stack == stack.to_string()
            && pending.expires_at > state.clock.now().unix_timestamp()
            && bool::from(
                pending
                    .token
                    .as_bytes()
                    .ct_eq(fields.confirmation.as_bytes()),
            )
            && bool::from(pending.payload.ct_eq(&payload))
    }))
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
    let Some(preview) = pending(&state, &session, IMPORT_PREVIEW, stack.stack.id, &fields).await?
    else {
        return Ok(stale_preview());
    };
    let input: ImportInput =
        serde_json::from_str(&fields.payload).map_err(|_| AppError::Internal)?;
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    db(tx.import_lock(user, stack.team()).await)?;
    let plan = db(tx.plan_import(stack.stack.id, &input).await)?;
    let snapshot: [u8; 32] = Sha256::digest(encode(&plan)?.as_bytes()).into();
    if !bool::from(preview.snapshot.ct_eq(&snapshot)) {
        return Ok(stale_preview());
    }
    let confirmation = Sha256::digest(preview.token.as_bytes()).into();
    let outcome = db(tx
        .apply_import(&stack, user, &input, plan, &confirmation)
        .await)?;
    db(tx.commit().await)?;
    match outcome {
        ApplyImport::Stale => Ok(stale_preview()),
        ApplyImport::Saved => {
            session
                .remove::<PendingWrite>(IMPORT_PREVIEW)
                .await
                .map_err(|_| AppError::Internal)?;
            Ok(Redirect::to(&stack_path(&stack.stack)).into_response())
        }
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
    payload: String,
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
    db(tx.commit().await)?;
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
    let payload = encode(&item)?;
    let confirmation = save_pending(
        &state,
        &session,
        CATALOG_PREVIEW,
        stack.stack.id,
        &payload,
        [0; 32],
    )
    .await?;
    Ok(render(&CatalogPreviewPage {
        layout: layout("Preview software"),
        stack: stack.stack,
        item,
        csrf,
        confirmation,
        payload,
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
    if pending(&state, &session, CATALOG_PREVIEW, stack.stack.id, &fields)
        .await?
        .is_none()
    {
        return Ok(stale_preview());
    }
    let item = serde_json::from_str(&fields.payload).map_err(|_| AppError::Internal)?;
    let result = db(tx.add_typed_stack_item(&stack, &item).await)?;
    db(tx.commit().await)?;
    session
        .remove::<PendingWrite>(CATALOG_PREVIEW)
        .await
        .map_err(|_| AppError::Internal)?;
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

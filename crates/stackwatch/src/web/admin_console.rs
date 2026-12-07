//! Isolated admin authentication and read-only review of model proposals.

mod chat;
mod source;
#[cfg(test)]
mod tests;

use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use askama::Template;
use axum::extract::{DefaultBodyLimit, Extension, Form, FromRequest, RawQuery, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgPool, query, query_as};
use subtle::ConstantTimeEq;
use tower_sessions::session::Id;
use uuid::Uuid;

use crate::config::BaseUrl;
use crate::ui::{self, Layout, Nav};

use super::authz::{Access, Principal, UserId};
use super::errors::AppError;
use super::headers::same_origin;
use super::login::LoginLimiter;
use super::oidc::{
    AuthorizationResponse, BrowserKey, CALLBACK_PATH, LOGIN_LIFETIME_SECONDS, LoginAttempts, Oidc,
    VerifiedIdentity,
};
use super::stack::Routes;

const ATTEMPT: &str = "__Host-stackwatch-agent-attempt";
const SESSION: &str = "__Host-stackwatch-agent";
const AUTH_FIELDS: &str = "Path=/; Secure; HttpOnly; SameSite=Lax";

#[derive(Clone)]
pub(crate) struct AgentOptions {
    definitions: Arc<[Definition]>,
    api_key: Arc<str>,
    daily_tokens: i64,
}

impl fmt::Debug for AgentOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AgentOptions(<redacted>)")
    }
}

#[derive(Deserialize)]
struct Definition {
    slug: String,
    name: String,
    model: String,
    description: String,
    system: String,
    paths: Vec<String>,
}

impl AgentOptions {
    pub(crate) fn load(
        path: &str,
        key: String,
        models: &str,
        budget: &str,
    ) -> Result<Self, &'static str> {
        let file = std::fs::File::open(path).map_err(|_| "cannot open definitions")?;
        let mut bytes = Vec::new();
        file.take(131_073)
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read definitions")?;
        if bytes.len() > 131_072 {
            return Err("definitions exceed 128 KiB");
        }
        let definitions: Vec<Definition> =
            serde_json::from_slice(&bytes).map_err(|_| "invalid definitions JSON")?;
        let allow: Vec<_> = models
            .split(',')
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .collect();
        if definitions.is_empty()
            || definitions.len() > 32
            || definitions.iter().any(|definition| {
                definition.slug.is_empty()
                    || definition.slug.len() > 48
                    || !definition
                        .slug
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || definition.name.is_empty()
                    || definition.name.len() > 120
                    || definition.description.len() > 320
                    || definition.system.len() > 32_768
                    || !allow.contains(&definition.model.as_str())
                    || definition.paths.len() > 20
                    || definition.paths.iter().any(|path| {
                        !path.ends_with('/') || !allowed_path(path.trim_end_matches('/'))
                    })
            })
            || definitions.iter().enumerate().any(|(i, entry)| {
                definitions[..i]
                    .iter()
                    .any(|other| other.slug == entry.slug)
            })
        {
            return Err("definitions contain invalid names, models, paths or duplicates");
        }
        let daily_tokens = budget
            .parse::<i64>()
            .ok()
            .filter(|value| (1..=1_000_000).contains(value))
            .ok_or("daily token limit must be 1 to 1000000")?;
        HeaderValue::from_str(&key).map_err(|_| "invalid API key")?;
        Ok(Self {
            definitions: definitions.into(),
            api_key: key.into(),
            daily_tokens,
        })
    }
}

fn allowed_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 400
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
        && (path == "docs"
            || path.starts_with("docs/")
            || path == "crates/stackwatch/src"
            || path.starts_with("crates/stackwatch/src/")
            || path == "crates/stackwatch/templates"
            || path.starts_with("crates/stackwatch/templates/"))
}

#[derive(Clone)]
pub(super) struct Console {
    pool: PgPool,
    base: BaseUrl,
    oidc: Arc<Oidc>,
    attempts: LoginAttempts,
    options: AgentOptions,
    client: reqwest::Client,
    messages_endpoint: String,
    repository_endpoint: url::Url,
    limiter: LoginLimiter,
}

#[derive(Clone, FromRow)]
struct AdminSession {
    user_id: Uuid,
    csrf: String,
}

pub(crate) fn routes(
    pool: PgPool,
    base: BaseUrl,
    oidc: Arc<Oidc>,
    options: AgentOptions,
) -> Result<Routes, reqwest::Error> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .user_agent("StackWatch")
        .build()?;
    let state = Console {
        pool: pool.clone(),
        base,
        oidc,
        attempts: LoginAttempts::for_agents(pool),
        options,
        client,
        messages_endpoint: chat::MESSAGES.into(),
        repository_endpoint: url::Url::parse(source::REPOSITORY).expect("fixed public repository"),
        limiter: LoginLimiter::default(),
    };
    Ok(console_routes(state))
}

fn console_routes(state: Console) -> Routes {
    Routes::new()
        .route(
            Access::Public,
            "/agents/sign-in",
            get(sign_in_page)
                .post(begin)
                .layer(DefaultBodyLimit::max(256)),
        )
        .route(Access::Public, CALLBACK_PATH, get(callback))
        .route(Access::Admin, "/agents", get(index))
        .route(
            Access::Admin,
            "/agents/sign-out",
            post(sign_out).layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            Access::Admin,
            "/agents/chat/{id}",
            get(chat::page)
                .post(chat::send)
                .layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(Access::Admin, "/agents/proposals/{id}", get(chat::proposal))
        .with_state(state.clone())
        .with_admin_sessions(state)
}

pub(super) async fn load_admin(
    State(state): State<Console>,
    mut request: Request,
    next: Next,
) -> Response {
    if let Some(key) = cookie(request.headers(), SESSION).and_then(|key| key.parse::<Id>().ok()) {
        let digest: Vec<u8> = Sha256::digest(key.to_string().as_bytes()).to_vec();
        let result = query_as::<_, AdminSession>(
            "UPDATE agents.admin_session SET idle_expires_at=
              least(absolute_expires_at,pg_catalog.now()+interval '15 minutes')
              WHERE browser_key=$1 AND idle_expires_at>pg_catalog.now()
                AND absolute_expires_at>pg_catalog.now() RETURNING user_id,csrf",
        )
        .bind(digest)
        .fetch_optional(&state.pool)
        .await;
        if let Ok(Some(session)) = result {
            request
                .extensions_mut()
                .insert(Principal::admin(UserId(session.user_id)));
            request.extensions_mut().insert(session);
        }
    }
    next.run(request).await
}

fn same_site(base: &BaseUrl, headers: &HeaderMap) -> bool {
    same_origin(headers, base)
        && headers
            .get("sec-fetch-site")
            .is_none_or(|site| site == "same-origin")
}

struct AdminForm<T>(T);

#[derive(Deserialize)]
struct AdminFields<T> {
    csrf: String,
    #[serde(flatten)]
    values: T,
}

impl<T: DeserializeOwned + Send> FromRequest<Console> for AdminForm<T> {
    type Rejection = Response;

    async fn from_request(request: Request, state: &Console) -> Result<Self, Response> {
        if !same_site(&state.base, request.headers()) {
            return Err(AppError::Forbidden.into_response());
        }
        let csrf = request
            .extensions()
            .get::<AdminSession>()
            .ok_or_else(|| AppError::NotFound.into_response())?
            .csrf
            .clone();
        let Form(fields) = tokio::time::timeout(
            Duration::from_secs(5),
            Form::<AdminFields<T>>::from_request(request, state),
        )
        .await
        .map_err(|_| StatusCode::REQUEST_TIMEOUT.into_response())?
        .map_err(IntoResponse::into_response)?;
        if !bool::from(csrf.as_bytes().ct_eq(fields.csrf.as_bytes())) {
            return Err(AppError::Forbidden.into_response());
        }
        Ok(Self(fields.values))
    }
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter_map(|(cookie, value)| (cookie == name).then_some(value));
    let value = values.next()?;
    values.next().is_none().then_some(value)
}

fn set_cookie(response: &mut Response, name: &str, value: &str, max_age: i32) {
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&format!("{name}={value}; {AUTH_FIELDS}; Max-Age={max_age}"))
            .expect("generated cookie"),
    );
}

async fn sign_in_page() -> Response {
    render(&SignInPage {
        layout: layout("Agents sign-in"),
    })
}

async fn begin(
    State(state): State<Console>,
    headers: HeaderMap,
    client: Option<Extension<super::client_ip::ClientAddr>>,
) -> Result<Response, AppError> {
    if !same_site(&state.base, &headers) {
        return Err(AppError::NotFound);
    }
    if state
        .limiter
        .try_begin(client.map(|Extension(address)| address))
        .is_err()
    {
        return Ok(StatusCode::TOO_MANY_REQUESTS.into_response());
    }
    let authorization = state
        .oidc
        .authorize_step_up()
        .await
        .map_err(|_| AppError::Internal)?;
    let key = state
        .attempts
        .save(authorization.pending)
        .await
        .map_err(|_| AppError::Internal)?;
    let mut response = private(Redirect::to(authorization.url.as_str()).into_response());
    set_cookie(&mut response, ATTEMPT, key.value(), LOGIN_LIFETIME_SECONDS);
    Ok(response)
}

async fn callback(
    State(state): State<Console>,
    headers: HeaderMap,
    RawQuery(query_string): RawQuery,
) -> Result<Response, AppError> {
    let browser = cookie(&headers, ATTEMPT)
        .and_then(BrowserKey::parse)
        .ok_or(AppError::NotFound)?;
    let response = AuthorizationResponse::parse(query_string.as_deref().unwrap_or_default())
        .map_err(|_| AppError::NotFound)?;
    let pending = state
        .attempts
        .consume(&browser, &response)
        .await
        .map_err(|_| AppError::Internal)?
        .ok_or(AppError::NotFound)?;
    let verified = state
        .oidc
        .exchange(response, pending)
        .await
        .map_err(|_| AppError::NotFound)?;
    if !admin_admitted(&state.oidc, &verified) {
        return Err(AppError::NotFound);
    }
    let mut hash = Sha256::new();
    hash.update(verified.issuer.as_bytes());
    hash.update([0]);
    hash.update(verified.subject.as_bytes());
    let digest = hash.finalize();
    let actor = Uuid::from_bytes(digest[..16].try_into().expect("SHA-256 length"));
    let session = Id::default().to_string();
    let browser_key: Vec<u8> = Sha256::digest(session.as_bytes()).to_vec();
    let mut tx = state.pool.begin().await.map_err(|_| AppError::Internal)?;
    query("DELETE FROM agents.admin_session WHERE idle_expires_at<=pg_catalog.now() OR user_id=$1")
        .bind(actor)
        .execute(&mut *tx)
        .await
        .map_err(|_| AppError::Internal)?;
    query("INSERT INTO agents.admin_session VALUES ($1,$2,$3,pg_catalog.now()+interval '15 minutes',pg_catalog.now()+interval '4 hours')")
        .bind(browser_key).bind(actor).bind(Id::default().to_string()).execute(&mut *tx).await.map_err(|_| AppError::Internal)?;
    query("INSERT INTO agents.agent_audit(actor,action) VALUES ($1,'sign_in')")
        .bind(actor)
        .execute(&mut *tx)
        .await
        .map_err(|_| AppError::Internal)?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    let mut response = private(Redirect::to("/agents").into_response());
    set_cookie(&mut response, ATTEMPT, "", 0);
    set_cookie(&mut response, SESSION, &session, 14_400);
    Ok(response)
}

fn admin_admitted(oidc: &Oidc, identity: &VerifiedIdentity) -> bool {
    identity
        .groups
        .iter()
        .any(|group| group == "stackwatch-admins")
        && identity.amr.iter().any(|method| method == "webauthn")
        && identity
            .auth_time
            .is_some_and(|time| oidc.is_fresh_authentication(time))
}

#[derive(Deserialize)]
struct SignOutFields {}

async fn sign_out(
    State(state): State<Console>,
    Extension(admin): Extension<AdminSession>,
    AdminForm(_): AdminForm<SignOutFields>,
) -> Result<Response, AppError> {
    let mut tx = state.pool.begin().await.map_err(|_| AppError::Internal)?;
    query("DELETE FROM agents.admin_session WHERE user_id=$1")
        .bind(admin.user_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AppError::Internal)?;
    query("INSERT INTO agents.agent_audit(actor,action) VALUES ($1,'sign_out')")
        .bind(admin.user_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AppError::Internal)?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    let mut response = private(Redirect::to("/agents/sign-in").into_response());
    set_cookie(&mut response, SESSION, "", 0);
    Ok(response)
}

async fn index(
    State(state): State<Console>,
    Extension(admin): Extension<AdminSession>,
) -> Response {
    render(&IndexPage {
        layout: layout("Agents"),
        definitions: &state.options.definitions,
        csrf: &admin.csrf,
    })
}

fn layout(title: &'static str) -> Layout {
    Layout {
        nav: Nav::Admin,
        noindex: true,
        ..Layout::public(title, "/agents")
    }
}

fn private(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

fn render(page: &impl Template) -> Response {
    private(ui::render(page, true))
}

#[derive(Template)]
#[template(path = "admin-sign-in.html")]
struct SignInPage {
    layout: Layout,
}

#[derive(Template)]
#[template(path = "admin-agents.html")]
struct IndexPage<'a> {
    layout: Layout,
    definitions: &'a [Definition],
    csrf: &'a str,
}

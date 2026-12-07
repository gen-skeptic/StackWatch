//! Browser entry points for the opt-in public web OIDC client.

use std::sync::Arc;

use askama::Template;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use tower_sessions::Session;

use super::authz::Principal;
use super::errors::{self, AppError};
use super::oidc::{
    AuthorizationResponse, BrowserKey, LOGIN_LIFETIME_SECONDS, LoginAttempts, Oidc, OidcError,
};
use super::session::{self, WebSessionStore};
use crate::config::BaseUrl;
use crate::ui::{self, Layout};

const PENDING_COOKIE: &str = "__Host-stackwatch-login";
const COOKIE_ATTRIBUTES: &str = "Path=/; Secure; HttpOnly; SameSite=Lax";
const ACCOUNT_PATH: &str = "/account";

#[derive(Clone)]
pub(crate) struct LoginState {
    pub oidc: Arc<Oidc>,
    pub attempts: LoginAttempts,
    pub sessions: WebSessionStore,
    pub base: BaseUrl,
}

pub(crate) async fn login(State(state): State<LoginState>, principal: Principal) -> Response {
    if principal.user_id().is_some() {
        return auth_headers(Redirect::to(ACCOUNT_PATH).into_response());
    }
    let authorization = match state.oidc.authorize().await {
        Ok(authorization) => authorization,
        Err(error) => return auth_error(error),
    };
    let cookie = match state.attempts.save(authorization.pending).await {
        Ok(cookie) => cookie,
        Err(error) => return auth_error(error),
    };
    let mut response = auth_headers(Redirect::to(authorization.url.as_str()).into_response());
    response.headers_mut().append(
        header::SET_COOKIE,
        pending_cookie(cookie.value(), LOGIN_LIFETIME_SECONDS),
    );
    response
}

pub(crate) async fn callback(
    State(state): State<LoginState>,
    session: Session,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(key) = browser_key(&headers) else {
        return auth_error(OidcError::InvalidIdentity);
    };
    let attempt = match AuthorizationResponse::parse(query.as_deref().unwrap_or_default()) {
        Ok(attempt) => attempt,
        Err(error) => return auth_error(error),
    };
    let pending = match state.attempts.consume(&key, &attempt).await {
        Ok(Some(pending)) => pending,
        Ok(None) => return auth_error(OidcError::InvalidIdentity),
        Err(error) => return auth_error(error),
    };
    let mut response = match state.oidc.exchange(attempt, pending).await {
        Ok(identity) => match session::sign_in(
            &state.sessions,
            &session,
            &identity.issuer,
            &identity.subject,
        )
        .await
        {
            Ok(_) => auth_headers(Redirect::to(ACCOUNT_PATH).into_response()),
            Err(_) => auth_error(OidcError::Storage),
        },
        Err(error) => auth_error(error),
    };
    response
        .headers_mut()
        .append(header::SET_COOKIE, pending_cookie("", 0));
    response
}

pub(crate) async fn account() -> Response {
    auth_headers(ui::render(
        &AccountPage {
            layout: Layout {
                noindex: true,
                ..Layout::public("Your account", ACCOUNT_PATH)
            },
        },
        true,
    ))
}

pub(crate) async fn logout(
    State(state): State<LoginState>,
    session: Session,
    headers: HeaderMap,
) -> Response {
    if headers
        .get(header::ORIGIN)
        .and_then(|origin| origin.to_str().ok())
        != Some(state.base.as_str())
    {
        return auth_headers(AppError::Forbidden.into_response());
    }
    let cookie = match session::sign_out(&session).await {
        Ok(cookie) => cookie,
        Err(_) => return auth_error(OidcError::Storage),
    };
    let destination = state.oidc.end_session_url().await;
    let mut response = auth_headers(ui::render(
        &LogoutPage {
            layout: Layout {
                noindex: true,
                ..Layout::public("Signed out", "")
            },
            destination: destination.as_ref().map(url::Url::as_str),
            script_file: crate::assets::LOGOUT_SCRIPT_FILE,
        },
        true,
    ));
    response.headers_mut().append(header::SET_COOKIE, cookie);
    response
        .headers_mut()
        .append(header::SET_COOKIE, pending_cookie("", 0));
    response.headers_mut().insert(
        HeaderName::from_static("clear-site-data"),
        HeaderValue::from_static("\"cache\", \"storage\""),
    );
    response
}

fn auth_headers(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

fn auth_error(error: OidcError) -> Response {
    let (status, message) = match error {
        OidcError::InvalidIdentity => (StatusCode::BAD_REQUEST, "Start again from StackWatch."),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Sign-in is temporarily unavailable. Try again in a moment.",
        ),
    };
    errors::deliberate_error(auth_headers(
        (
            status,
            ui::error_page("We could not finish sign-in", message),
        )
            .into_response(),
    ))
}

fn browser_key(headers: &HeaderMap) -> Option<BrowserKey> {
    let mut matches = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(name, _)| *name == PENDING_COOKIE);
    let (_, value) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    BrowserKey::parse(value)
}

fn pending_cookie(value: &str, lifetime: i32) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{PENDING_COOKIE}={value}; Max-Age={lifetime}; {COOKIE_ATTRIBUTES}"
    ))
    .expect("generated login cookie is visible ASCII")
}

#[derive(Template)]
#[template(path = "auth-account.html")]
struct AccountPage {
    layout: Layout,
}

#[derive(Template)]
#[template(path = "auth-logout.html")]
struct LogoutPage<'a> {
    layout: Layout,
    destination: Option<&'a str>,
    script_file: &'static str,
}

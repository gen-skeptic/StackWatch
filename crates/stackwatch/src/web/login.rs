//! Browser entry points for the opt-in public web OIDC client.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use askama::Template;
use axum::extract::{Extension, RawQuery, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use tokio::time::Instant;
use tower_sessions::Session;

use super::authz::Principal;
use super::client_ip::ClientAddr;
use super::errors::{self, AppError};
use super::headers::same_origin;
use super::oidc::{
    AuthorizationResponse, BrowserKey, LOGIN_LIFETIME_SECONDS, LoginAttempts, Oidc, OidcError,
};
use super::session::{self, WebSessionStore};
use super::workspace::STACKS_PATH;
use crate::config::BaseUrl;
use crate::ui::{self, Layout};

const PENDING_COOKIE: &str = "__Host-stackwatch-login";
const COOKIE_ATTRIBUTES: &str = "Path=/; Secure; HttpOnly; SameSite=Lax";
const RATE_WINDOW: Duration = Duration::from_secs(60);
const RATE_PER_CLIENT: usize = 8;
const RATE_TOTAL: usize = 60;

#[derive(Clone)]
pub(crate) struct LoginState {
    pub oidc: Arc<Oidc>,
    pub attempts: LoginAttempts,
    pub sessions: WebSessionStore,
    pub base: BaseUrl,
    pub limiter: LoginLimiter,
}

/// Both limits share one queue, whose size is capped by the total limit.
#[derive(Clone, Default)]
pub(crate) struct LoginLimiter(Arc<Mutex<VecDeque<LoginAttempt>>>);

struct LoginAttempt {
    client: Option<ClientAddr>,
    at: Instant,
}

impl LoginLimiter {
    pub(super) fn try_begin(&self, client: Option<ClientAddr>) -> Result<(), Duration> {
        let mut attempts = self.0.lock().expect("login rate limiter");
        let now = Instant::now();
        while attempts
            .front()
            .is_some_and(|entry| now.duration_since(entry.at) >= RATE_WINDOW)
        {
            attempts.pop_front();
        }
        let mut client_attempts = attempts.iter().filter(|entry| entry.client == client);
        let oldest_client = client_attempts.next();
        let client_limit = oldest_client.filter(|_| client_attempts.count() >= RATE_PER_CLIENT - 1);
        let total_limit = attempts.front().filter(|_| attempts.len() >= RATE_TOTAL);
        if let Some(blocking_attempt) = client_limit
            .into_iter()
            .chain(total_limit)
            .max_by_key(|entry| entry.at)
        {
            return Err(blocking_attempt.at + RATE_WINDOW - now);
        }
        attempts.push_back(LoginAttempt { client, at: now });
        Ok(())
    }
}

pub(crate) async fn login(
    State(state): State<LoginState>,
    principal: Principal,
    client: Option<Extension<ClientAddr>>,
) -> Response {
    if principal.user_id().is_some() {
        return auth_headers(Redirect::to(STACKS_PATH).into_response());
    }
    authorize(state, client, None).await
}

pub(crate) async fn reauthenticate(
    State(state): State<LoginState>,
    principal: Principal,
    client: Option<Extension<ClientAddr>>,
) -> Response {
    let Some(user) = principal.user_id() else {
        return auth_error(OidcError::InvalidIdentity);
    };
    authorize(state, client, Some(user.0)).await
}

async fn authorize(
    state: LoginState,
    client: Option<Extension<ClientAddr>>,
    step_up_user: Option<uuid::Uuid>,
) -> Response {
    if let Err(wait) = state.limiter.try_begin(client.map(|Extension(addr)| addr)) {
        let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
        let mut response = auth_headers(
            (
                StatusCode::TOO_MANY_REQUESTS,
                ui::error_page(
                    "Too many sign-in requests",
                    "Wait a moment, then try again.",
                ),
            )
                .into_response(),
        );
        response.headers_mut().insert(
            header::RETRY_AFTER,
            HeaderValue::from_str(&seconds.to_string()).expect("positive retry delay"),
        );
        return errors::deliberate_error(response);
    }
    let authorization = if step_up_user.is_some() {
        state.oidc.authorize_step_up().await
    } else {
        state.oidc.authorize().await
    };
    let authorization = match authorization {
        Ok(authorization) => authorization,
        Err(error) => return auth_error(error),
    };
    let saved = if step_up_user.is_some() {
        state
            .attempts
            .save_for(authorization.pending, step_up_user)
            .await
    } else {
        state.attempts.save(authorization.pending).await
    };
    let cookie = match saved {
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
    let step_up_user = pending.step_up_user();
    let mut response = match state.oidc.exchange(attempt, pending).await {
        Ok(identity) if step_up_user.is_some() => {
            complete_step_up(
                &state,
                &session,
                step_up_user.expect("step-up user"),
                identity,
            )
            .await
        }
        Ok(identity) => match session::sign_in(
            &state.sessions,
            &session,
            &identity.issuer,
            &identity.subject,
        )
        .await
        {
            Ok(_) => auth_headers(Redirect::to(STACKS_PATH).into_response()),
            Err(_) => auth_error(OidcError::Storage),
        },
        Err(error) => auth_error(error),
    };
    response
        .headers_mut()
        .append(header::SET_COOKIE, pending_cookie("", 0));
    response
}

async fn complete_step_up(
    state: &LoginState,
    session: &Session,
    user: uuid::Uuid,
    identity: super::oidc::VerifiedIdentity,
) -> Response {
    let Some(auth_time) = identity
        .auth_time
        .filter(|time| state.oidc.is_fresh_authentication(*time))
    else {
        return auth_error(OidcError::InvalidIdentity);
    };
    match session::step_up(
        &state.sessions,
        session,
        user,
        &identity.issuer,
        &identity.subject,
        auth_time,
    )
    .await
    {
        Ok(true) => auth_headers(Redirect::to("/account/delete").into_response()),
        Ok(false) => auth_error(OidcError::InvalidIdentity),
        Err(_) => auth_error(OidcError::Storage),
    }
}

pub(crate) async fn logout(
    State(state): State<LoginState>,
    session: Session,
    headers: HeaderMap,
) -> Response {
    if !same_origin(&headers, &state.base) {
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
#[template(path = "auth-logout.html")]
struct LogoutPage<'a> {
    layout: Layout,
    destination: Option<&'a str>,
    script_file: &'static str,
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use axum::body::Body;
    use axum::extract::{ConnectInfo, Request};
    use sqlx::PgPool;
    use tokio::time::advance;

    use super::*;
    use crate::config::Issuer;
    use crate::roles::{serve, testing::public_state};
    use crate::web::client_ip::TrustedProxies;
    use crate::web::testing::{Actor, send_request};

    fn client(n: u8) -> ClientAddr {
        ClientAddr(IpAddr::V4(Ipv4Addr::new(192, 0, 2, n)))
    }

    #[tokio::test(start_paused = true)]
    async fn login_limits_are_shared_bounded_and_expire() {
        let limiter = LoginLimiter::default();
        let shared = limiter.clone();
        for _ in 0..RATE_PER_CLIENT {
            limiter.try_begin(None).unwrap();
        }
        assert_eq!(shared.try_begin(None), Err(RATE_WINDOW));
        for n in 0..(RATE_TOTAL - RATE_PER_CLIENT) as u8 {
            shared.try_begin(Some(client(n))).unwrap();
        }
        assert_eq!(limiter.try_begin(Some(client(254))), Err(RATE_WINDOW));
        assert_eq!(limiter.0.lock().unwrap().len(), RATE_TOTAL);

        advance(RATE_WINDOW - Duration::from_millis(300)).await;
        assert_eq!(limiter.try_begin(None), Err(Duration::from_millis(300)));
        advance(Duration::from_millis(300)).await;
        limiter.try_begin(None).unwrap();
        assert_eq!(shared.0.lock().unwrap().len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn login_route_uses_the_trusted_client_key_and_rounds_up_retry_after() {
        let client = client(8);
        let limiter = LoginLimiter::default();
        for _ in 0..RATE_PER_CLIENT {
            limiter.try_begin(Some(client)).unwrap();
        }
        advance(RATE_WINDOW - Duration::from_millis(300)).await;

        let mut state = public_state();
        state.trusted_proxies = TrustedProxies::parse_list("127.0.0.1").unwrap();
        let database = PgPool::connect_lazy("postgres://127.0.0.1:1/unused").unwrap();
        let login = LoginState {
            oidc: Arc::new(
                Oidc::new(
                    &Issuer::parse("http://127.0.0.1:1/").unwrap(),
                    &state.public_base_url,
                    jwtf_proto::ClientId::new("fixture"),
                    jwtf_proto::ClientSecret::new("fixture"),
                    state.clock.clone(),
                )
                .unwrap(),
            ),
            attempts: LoginAttempts::new(database.clone()),
            sessions: WebSessionStore::new(database.clone()),
            base: state.public_base_url.clone(),
            limiter,
        };
        let app = serve::app_with_login(state, login, database, None, None);
        let mut request = Request::get("/login")
            .header("x-forwarded-for", "192.0.2.254, 192.0.2.8")
            .body(Body::empty())
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(
            "127.0.0.1:12345".parse::<SocketAddr>().unwrap(),
        ));
        let reply = send_request(&app, Actor::Anonymous, request).await;
        assert_eq!(reply.status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(reply.headers[header::RETRY_AFTER], "1");
        assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
        assert!(!reply.headers.contains_key(header::SET_COOKIE));
    }
}

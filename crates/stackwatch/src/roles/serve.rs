//! The `serve` role: the public product.

use axum::http::StatusCode;
use axum::routing::{get, post};
use sqlx::PgPool;

use super::PublicState;
use crate::assets;
use crate::web::account::{self, DeletionConfig};
use crate::web::authz::Access;
use crate::web::dashboard;
use crate::web::findings;
use crate::web::login::{self, LoginState};
use crate::web::oidc::CALLBACK_PATH;
use crate::web::pwa;
use crate::web::sites;
use crate::web::stack::{HardenedRouter, Routes, harden};
use crate::web::workspace::{self, WorkspaceState};

/// Builds the public role's completed middleware stack.
///
/// ```compile_fail,E0599
/// use axum::routing::get;
/// use stackwatch::roles::{PublicState, serve};
///
/// fn build(state: PublicState) {
///     serve::app(state).route("/forgotten", get(|| async { "hello" }));
/// }
/// ```
pub fn app(state: PublicState) -> HardenedRouter {
    harden(common_routes(false), state.edge())
}

pub(crate) fn app_with_login(
    state: PublicState,
    login: LoginState,
    database: PgPool,
    deletion: Option<DeletionConfig>,
    finding_ai: Option<crate::finding_ai::Key>,
) -> HardenedRouter {
    let sessions = login.sessions.clone();
    let account_routes = account::routes(
        database.clone(),
        state.public_base_url.clone(),
        login.oidc.clone(),
        deletion,
    );
    let dashboard_routes = dashboard::routes(database.clone(), finding_ai.is_some());
    let finding_routes = findings::routes(
        database.clone(),
        state.public_base_url.clone(),
        finding_ai.clone(),
    );
    let site_routes = sites::routes(database.clone(), state.public_base_url.clone());
    let workspace_routes = workspace::routes(
        WorkspaceState::new(database, state.public_base_url.clone(), state.clock.clone())
            .with_recommendations(finding_ai),
    );
    let auth_routes = Routes::new()
        .route(
            Access::Public,
            "/login",
            get(login::login).head(reject_head),
        )
        .route(
            Access::Public,
            CALLBACK_PATH,
            get(login::callback).head(reject_head),
        )
        .route(
            Access::SignedIn,
            "/account/reauth",
            get(login::reauthenticate).head(reject_head),
        )
        .route(Access::SignedIn, "/logout", post(login::logout))
        .with_state(login)
        .merge(account_routes)
        .merge(dashboard_routes)
        .merge(finding_routes)
        .merge(site_routes)
        .merge(workspace_routes)
        .with_web_sessions(sessions);
    harden(common_routes(true).merge(auth_routes), state.edge())
}

fn common_routes<S: Clone + Send + Sync + 'static>(signin_available: bool) -> Routes<S> {
    Routes::new()
        .route(Access::Public, "/", get(move || landing(signin_available)))
        .route(Access::Public, assets::ROUTE, get(assets::serve_asset))
        .route(Access::Public, "/manifest.webmanifest", get(pwa::manifest))
        .route(Access::Public, "/sw.js", get(pwa::service_worker))
        .route(Access::Public, "/offline", get(pwa::offline))
        // Browsers ask for this by default; the pages link the hashed icons.
        .route(Access::Public, "/favicon.ico", get(assets::favicon))
}

async fn reject_head() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

/// The public landing page explains the service and its planned availability.
async fn landing(signin_available: bool) -> axum::response::Response {
    crate::ui::render(
        &crate::ui::Landing {
            layout: crate::ui::Layout {
                installable: signin_available,
                ..crate::ui::Layout::public("Software vulnerability monitoring", "/")
            },
            signin_available,
        },
        false,
    )
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, header};

    use super::*;
    use crate::roles::testing::public_state;
    use crate::web::testing::{Actor, Case, USER_A, assert_identical, run_matrix, send};

    #[tokio::test]
    async fn favicon_is_the_public_32px_png_for_every_actor() {
        let router = app(public_state());
        let anonymous = send(&router, Actor::Anonymous, Method::GET, "/favicon.ico").await;
        assert_eq!(anonymous.status, axum::http::StatusCode::OK);
        assert_eq!(anonymous.headers[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            anonymous.headers[header::CACHE_CONTROL],
            "public, max-age=86400"
        );
        assert_eq!(&anonymous.body[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&anonymous.body[16..24], &[0, 0, 0, 32, 0, 0, 0, 32]);
        let user = send(&router, Actor::User(USER_A), Method::GET, "/favicon.ico").await;
        assert_identical(&anonymous, &user, "favicon");
    }

    #[tokio::test]
    async fn serves_the_security_headers_and_a_404_for_unknown_paths() {
        let state = public_state();
        let csp = state.edge().csp;
        let router = app(state);
        run_matrix(
            &router,
            &[
                Case::get("/", [200; 4]),
                Case::new(Method::HEAD, "/", [200; 4]),
                Case::get("/favicon.ico", [200; 4]),
                Case::hidden(Method::GET, "/_skeleton"),
                Case::hidden(Method::GET, "/agents"),
            ],
        )
        .await;

        for path in ["/", "/favicon.ico", "/nope"] {
            let reply = send(&router, Actor::Anonymous, Method::GET, path).await;
            assert_eq!(reply.headers[header::CONTENT_SECURITY_POLICY], csp);
            assert_eq!(
                reply.headers[header::STRICT_TRANSPORT_SECURITY],
                "max-age=31536000"
            );
            assert_eq!(reply.headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert_eq!(
                reply.headers[header::REFERRER_POLICY],
                "strict-origin-when-cross-origin"
            );
            assert_eq!(reply.headers["cross-origin-opener-policy"], "same-origin");
        }
        let reply = send(&router, Actor::Anonymous, Method::GET, "/nope").await;
        let again = send(&router, Actor::User(USER_A), Method::GET, "/other").await;
        assert_identical(&reply, &again, "404s");
    }

    #[tokio::test]
    async fn unpublished_features_use_the_canonical_missing_page() {
        run_matrix(
            &app(public_state()),
            &[
                Case::hidden(Method::GET, "/sign-in"),
                Case::hidden(Method::HEAD, "/sign-in"),
                Case::hidden(Method::GET, "/login"),
                Case::hidden(Method::HEAD, "/login"),
                Case::hidden(Method::GET, "/stack"),
                Case::hidden(Method::HEAD, "/stack"),
            ],
        )
        .await;
    }
}

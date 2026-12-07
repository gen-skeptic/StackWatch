//! The `agents` role: the admin Agents page, on its own hostname.
//!
//! The shared static assets style the public error page. Agents pages will
//! require admin access, with the canonical 404 for callers who lack access.

use axum::routing::get;
use sqlx::PgPool;
use std::sync::Arc;

use super::PublicState;
use crate::assets;
use crate::web::admin_console::{self, AgentOptions};
use crate::web::authz::Access;
use crate::web::oidc::Oidc;
use crate::web::stack::{HardenedRouter, Routes, harden};

/// Builds the Agents role's completed middleware stack.
///
/// ```compile_fail,E0599
/// use axum::routing::get;
/// use stackwatch::roles::{PublicState, agents};
///
/// fn build(state: PublicState) {
///     agents::app(state).route("/forgotten", get(|| async { "hello" }));
/// }
/// ```
pub fn app(state: PublicState) -> HardenedRouter {
    wrap(Routes::new(), &state)
}

pub(crate) fn configured(
    state: PublicState,
    database: PgPool,
    oidc: Arc<Oidc>,
    options: AgentOptions,
) -> Result<HardenedRouter, reqwest::Error> {
    let routes = admin_console::routes(database, state.public_base_url.clone(), oidc, options)?;
    Ok(wrap(routes, &state))
}

fn wrap(routes: Routes, state: &PublicState) -> HardenedRouter {
    let routes = routes
        .route(Access::Public, assets::ROUTE, get(assets::serve_asset))
        .route(Access::Public, "/favicon.ico", get(assets::favicon));
    harden(routes, state.edge())
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use super::*;
    use crate::roles::serve;
    use crate::roles::testing::public_state;
    use crate::web::testing::{Actor, Case, USER_A, assert_identical, run_matrix, send};

    #[tokio::test]
    async fn favicon_matches_the_public_origin_for_every_actor() {
        let public = send(
            &serve::app(public_state()),
            Actor::Anonymous,
            Method::GET,
            "/favicon.ico",
        )
        .await;
        assert_eq!(public.status, axum::http::StatusCode::OK);
        let router = app(public_state());
        for actor in [Actor::Anonymous, Actor::User(USER_A)] {
            let reply = send(&router, actor, Method::GET, "/favicon.ico").await;
            assert_identical(&reply, &public, "favicon");
        }
    }

    #[tokio::test]
    async fn admin_routes_are_hidden_from_non_admins() {
        // A stand-in route, added the way real ones will be.
        let router = wrap(
            Routes::new().route(Access::Admin, "/agents", get(|| async { "agents" })),
            &public_state(),
        );
        run_matrix(&router, &[Case::get("/agents", [404, 404, 404, 200])]).await;
        let denied = send(&router, Actor::User(USER_A), Method::GET, "/agents").await;
        let unknown = send(
            &serve::app(public_state()),
            Actor::Anonymous,
            Method::GET,
            "/unmatched",
        )
        .await;
        assert_identical(
            &denied,
            &unknown,
            "hidden Agents page and unknown public path",
        );
    }

    #[tokio::test]
    async fn the_role_has_no_landing_page() {
        let router = app(public_state());
        run_matrix(
            &router,
            &[
                Case::hidden(Method::GET, "/"),
                Case::hidden(Method::GET, "/_skeleton"),
                Case::hidden(Method::GET, "/agents"),
            ],
        )
        .await;
    }
}

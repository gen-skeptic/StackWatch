//! The `serve` role: the public product.

use axum::routing::get;

use super::PublicState;
use crate::assets;
use crate::web::authz::Access;
use crate::web::stack::{HardenedRouter, Routes, harden};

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
    let routes = Routes::new()
        .route(Access::Public, "/", get(landing))
        .route(Access::Public, assets::ROUTE, get(assets::serve_asset))
        // No icon yet (and no Dautel mark); a real one can come with SW-029.
        .route(
            Access::Public,
            "/favicon.ico",
            get(|| async { axum::http::StatusCode::NO_CONTENT }),
        );
    harden(routes, state.csp())
}

/// Placeholder landing page on the base layout; the real one is SW-029.
async fn landing() -> axum::response::Response {
    crate::ui::render(
        &crate::ui::Landing {
            layout: crate::ui::Layout::public(
                "Get notified on all your vulnerabilities in real time from one place.",
                "/",
            ),
        },
        false,
    )
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use super::*;
    use crate::roles::testing::public_state;
    use crate::web::testing::{Actor, Case, USER_A, assert_identical, run_matrix, send};

    #[tokio::test]
    async fn favicon_is_204_for_now() {
        let reply = send(
            &app(public_state()),
            Actor::Anonymous,
            Method::GET,
            "/favicon.ico",
        )
        .await;
        assert_eq!(reply.status, axum::http::StatusCode::NO_CONTENT);
        assert!(reply.body.is_empty());
    }

    #[tokio::test]
    async fn serves_the_security_headers_and_a_404_for_unknown_paths() {
        let router = app(public_state());
        run_matrix(&router, &[Case::get("/nope", [404, 404, 404, 404])]).await;
        let reply = send(&router, Actor::Anonymous, Method::GET, "/nope").await;
        assert!(reply.headers.contains_key("content-security-policy"));
        let again = send(&router, Actor::User(USER_A), Method::GET, "/other").await;
        assert_identical(&reply, &again, "404s");
    }
}

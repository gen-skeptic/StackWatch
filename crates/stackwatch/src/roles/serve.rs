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
        // Suppress browsers' implicit icon requests until StackWatch has one.
        .route(
            Access::Public,
            "/favicon.ico",
            get(|| async { axum::http::StatusCode::NO_CONTENT }),
        );
    harden(routes, state.edge())
}

/// The public landing page explains the service and its planned availability.
async fn landing() -> axum::response::Response {
    crate::ui::render(
        &crate::ui::Landing {
            layout: crate::ui::Layout::public("Software vulnerability monitoring", "/"),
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
        let state = public_state();
        let csp = state.edge().csp;
        let router = app(state);
        run_matrix(
            &router,
            &[
                Case::get("/", [200; 4]),
                Case::new(Method::HEAD, "/", [200; 4]),
                Case::get("/favicon.ico", [204; 4]),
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

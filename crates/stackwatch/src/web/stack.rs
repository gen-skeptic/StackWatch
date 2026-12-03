//! The shared middleware stack for `serve` and `agents`.

use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::Response;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::timeout::TimeoutLayer;

use super::{authz, errors, headers};

/// Longest a request may take before it gets a 408. Upload routes will need
/// their own limits (later story); this is the default.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Wraps `router` in the stack. `csp` comes from
/// [`headers::content_security_policy`].
pub fn harden(router: Router, csp: HeaderValue) -> Router {
    router
        .fallback(errors::unknown_path)
        // Innermost first; each `.layer` wraps everything above it.
        .layer(from_fn(authz::default_to_anonymous))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            REQUEST_TIMEOUT,
        ))
        .layer(CatchPanicLayer::custom(
            |_panic: Box<dyn std::any::Any + Send + 'static>| -> Response<Body> {
                errors::server_error()
            },
        ))
        .layer(from_fn(errors::error_pages))
        .layer(from_fn_with_state(csp, headers::security_headers))
}

#[cfg(test)]
mod tests {
    use axum::extract::Path;
    use axum::http::Method;
    use axum::routing::{get, post};

    use super::*;
    use crate::web::authz::{Access, Principal, RouterAccessExt, UserId};
    use crate::web::errors::AppError;
    use crate::web::testing::{ACTORS, Actor, Case, assert_identical, run_matrix, send};

    async fn stack_page(
        principal: Principal,
        Path(id): Path<u64>,
    ) -> Result<&'static str, AppError> {
        let owner = match id {
            1 => UserId(1),
            2 => UserId(2),
            _ => return Err(AppError::NotFound),
        };
        principal.must_own(owner)?;
        Ok("stack")
    }

    async fn team_stack_edit(principal: Principal) -> Result<&'static str, AppError> {
        if principal.is_admin() {
            Ok("edited")
        } else {
            Err(AppError::Forbidden)
        }
    }

    async fn boom() -> &'static str {
        panic!("handler bug")
    }

    /// Stand-in routes that exercise each authorization outcome. Later stories
    /// build their own router and reuse the matrix harness the same way.
    fn fake_app() -> Router {
        let public = Router::new()
            .route("/public", get(|| async { "hello" }))
            .route("/boom", get(boom));
        let signed_in = Router::new()
            .route("/stacks/{id}", get(stack_page))
            .route("/team/stack", post(team_stack_edit))
            .require(Access::SignedIn);
        let admin = Router::new()
            .route(
                "/admin/tools",
                get(|| async { "tools" }).post(|| async { "posted" }),
            )
            .require(Access::Admin);
        let csp = headers::content_security_policy("https://login.example.test");
        harden(public.merge(signed_in).merge(admin), csp)
    }

    // Order of expectations: anonymous, user A, user B, admin.
    #[tokio::test]
    async fn router_matrix() {
        let router = fake_app();
        let cases = [
            Case::get("/public", [200, 200, 200, 200]),
            Case::get("/stacks/1", [303, 200, 404, 404]),
            Case::get("/stacks/2", [303, 404, 200, 404]),
            Case::get("/stacks/99", [303, 404, 404, 404]),
            Case::get("/admin/tools", [404, 404, 404, 200]),
            Case::new(Method::POST, "/admin/tools", [404, 404, 404, 200]),
            // Wrong method on an admin route: still hidden from non-admins.
            Case::new(Method::DELETE, "/admin/tools", [404, 404, 404, 405]),
            Case::get("/nope", [404, 404, 404, 404]),
            // Visible but not allowed: 403, never 404.
            Case::new(Method::POST, "/team/stack", [303, 403, 403, 200]),
        ];
        run_matrix(&router, &cases).await;
    }

    #[tokio::test]
    async fn unseen_resource_is_byte_identical_to_unknown_path() {
        let router = fake_app();
        let unknown = send(&router, Actor::UserA, Method::GET, "/no/such/path").await;
        assert_eq!(unknown.status, 404);

        // Another user's stack, and one that does not exist.
        for path in ["/stacks/2", "/stacks/99"] {
            let seen = send(&router, Actor::UserA, Method::GET, path).await;
            assert_identical(&seen, &unknown, path);
        }
        // Admin area as a user, and as a signed-out visitor.
        for actor in [Actor::Anonymous, Actor::UserA, Actor::UserB] {
            let admin = send(&router, actor, Method::GET, "/admin/tools").await;
            assert_identical(&admin, &unknown, "/admin/tools");
        }
        // The 404 does not depend on who asked.
        for actor in ACTORS {
            let other = send(&router, actor, Method::GET, "/no/such/path").await;
            assert_identical(&other, &unknown, "unknown path, any actor");
        }
    }

    #[tokio::test]
    async fn every_response_carries_the_security_headers() {
        let router = fake_app();
        for (method, path) in [
            (Method::GET, "/public"),
            (Method::GET, "/nope"),
            (Method::DELETE, "/public"),
            (Method::GET, "/stacks/1"),
        ] {
            let r = send(&router, Actor::Anonymous, method, path).await;
            for name in [
                "content-security-policy",
                "strict-transport-security",
                "x-content-type-options",
                "referrer-policy",
                "cross-origin-opener-policy",
            ] {
                assert!(r.headers.contains_key(name), "{name} missing on {path}");
            }
            assert_eq!(r.headers["x-content-type-options"], "nosniff");
        }
    }

    #[tokio::test]
    async fn method_not_allowed_gets_a_page_and_keeps_allow() {
        let r = send(&fake_app(), Actor::Anonymous, Method::POST, "/public").await;
        assert_eq!(r.status, 405);
        assert!(r.headers.contains_key("allow"));
        assert!(String::from_utf8_lossy(&r.body).contains("<h1>"));
    }

    #[tokio::test]
    async fn a_panicking_handler_gets_the_500_page_with_headers() {
        let r = send(&fake_app(), Actor::Anonymous, Method::GET, "/boom").await;
        assert_eq!(r.status, 500);
        let body = String::from_utf8_lossy(&r.body);
        assert!(body.contains("Something went wrong"), "{body}");
        assert!(!body.contains("handler bug"));
        assert!(r.headers.contains_key("content-security-policy"));
    }
}

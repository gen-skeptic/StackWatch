//! The shared middleware stack for `serve` and `agents`.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::Response;
use axum::routing::{MethodRouter, RouterIntoService};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::timeout::TimeoutLayer;

use super::authz::{Access, authorize};
use super::client_ip::{TrustedProxies, attach_client_addr};
use super::internal::{Metrics, count_responses};
use super::{errors, headers};

/// Deadline for the service to produce a response, including time spent
/// reading the request body in a handler or extractor.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Routes that have an explicit access policy before entering the stack.
pub struct Routes<S = ()>(Router<S>);

impl<S: Clone + Send + Sync + 'static> Routes<S> {
    pub fn new() -> Self {
        Self(Router::new())
    }

    /// Register all methods for a path together under the same access policy.
    pub fn route(self, access: Access, path: &str, methods: MethodRouter<S>) -> Self {
        // An explicit fallback keeps one access policy per path and puts the
        // method-not-allowed response behind the same check as the handlers.
        let methods = methods
            .fallback(|| async { StatusCode::METHOD_NOT_ALLOWED })
            .layer(from_fn_with_state(access, authorize));
        Self(self.0.route(path, methods))
    }

    pub fn with_state(self, state: S) -> Routes {
        Routes(self.0.with_state(state))
    }
}

impl Routes {
    pub(super) fn with_admin_sessions(self, state: super::admin_console::Console) -> Self {
        Self(
            self.0
                .route_layer(from_fn_with_state(state, super::admin_console::load_admin)),
        )
    }

    pub(crate) fn merge(self, other: Self) -> Self {
        Self(self.0.merge(other.0))
    }

    pub(crate) fn with_web_sessions(self, store: super::session::WebSessionStore) -> Self {
        Self(
            self.0
                .route_layer(from_fn(super::authz::load_web_principal))
                .route_layer(super::session::layer(store)),
        )
    }
}

impl<S: Clone + Send + Sync + 'static> Default for Routes<S> {
    fn default() -> Self {
        Self::new()
    }
}

/// The completed stack. Route registration takes place on [`Routes`].
#[derive(Clone)]
pub struct HardenedRouter(Router);

impl HardenedRouter {
    /// Use the completed stack as a Tower service for requests or middleware.
    pub fn into_service(self) -> RouterIntoService<Body> {
        self.0.into_service()
    }

    /// Converts the completed stack for the role's serving boundary.
    pub(crate) fn into_router(self) -> Router {
        self.0
    }
}

/// What the stack needs from a role.
#[derive(Clone)]
pub struct Edge {
    /// From [`headers::content_security_policy`].
    pub csp: HeaderValue,
    /// Proxies whose `X-Forwarded-For` is believed.
    pub trusted_proxies: TrustedProxies,
    /// Counts responses for `/metrics`.
    pub metrics: Arc<Metrics>,
}

/// Wraps the role's declared routes in the shared stack. An unclassified
/// router is rejected at compile time.
///
/// ```compile_fail,E0308
/// use axum::{Router, routing::get};
/// use stackwatch::web::stack::{Edge, harden};
///
/// fn build(edge: Edge) {
///     let routes: Router = Router::new().route("/forgotten", get(|| async { "hello" }));
///     harden(routes, edge);
/// }
/// ```
///
/// ```compile_fail,E0599
/// use axum::routing::get;
/// use stackwatch::web::stack::{Edge, Routes, harden};
///
/// fn build(edge: Edge) {
///     let app = harden(Routes::new(), edge);
///     app.route("/forgotten", get(|| async { "hello" }));
/// }
/// ```
pub fn harden(routes: Routes, edge: Edge) -> HardenedRouter {
    // Axum can append Allow after a method router's middleware runs. Wrap
    // the whole router service so error_pages sees the final routed response.
    let router = Router::new()
        .fallback_service(routes.0)
        .layer(from_fn_with_state(edge.trusted_proxies, attach_client_addr))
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
        .layer(from_fn_with_state(edge.csp, headers::security_headers))
        .layer(from_fn_with_state(edge.metrics, count_responses));
    HardenedRouter(router)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::convert::Infallible;

    use axum::extract::{Extension, Form, Path, Request};
    use axum::http::{Method, header};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use futures_util::stream;

    use super::*;
    use crate::web::authz::{Principal, UserId};
    use crate::web::errors::AppError;
    use crate::web::testing::{Actor, Case, USER_A, USER_B, run_matrix, send, send_request};

    const FORM_TYPE: &str = "application/x-www-form-urlencoded";

    #[derive(Clone)]
    struct RequiredContext;

    async fn stack_page(
        principal: Principal,
        Path(id): Path<u64>,
    ) -> Result<&'static str, AppError> {
        let owner = match id {
            1 => USER_A,
            2 => USER_B,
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

    async fn form_page(Form(_): Form<HashMap<String, u64>>) -> &'static str {
        "saved"
    }

    fn form_request(body: Body) -> Request {
        Request::post("/form")
            .header(header::CONTENT_TYPE, FORM_TYPE)
            .body(body)
            .unwrap()
    }

    /// Stand-in routes that exercise each authorization outcome. Later stories
    /// build their own router and reuse the matrix harness the same way.
    fn fake_app() -> HardenedRouter {
        let routes = Routes::new()
            .route(Access::Public, "/public", get(|| async { "hello" }))
            .route(Access::Public, "/boom", get(boom))
            .route(Access::Public, "/form", post(form_page))
            .route(
                Access::Public,
                "/value/{id}",
                get(|Path(id): Path<u64>| async move { id.to_string() }),
            )
            .route(
                Access::Public,
                "/context",
                get(|Extension(_): Extension<RequiredContext>| async { "context" }),
            )
            .route(
                Access::Public,
                "/limited",
                get(|| async {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        [
                            (header::RETRY_AFTER.as_str(), "20"),
                            ("x-internal-context", "context"),
                        ],
                    )
                }),
            )
            .route(Access::SignedIn, "/stack/{id}", get(stack_page))
            .route(Access::SignedIn, "/team/stack", post(team_stack_edit))
            .route(
                Access::Admin,
                "/admin/tools",
                get(|| async { "tools" }).post(|| async { "posted" }),
            )
            .route(
                Access::Admin,
                "/admin/missing",
                get(|| async {
                    errors::deliberate_error(
                        (
                            StatusCode::NOT_FOUND,
                            [(header::RETRY_AFTER, "20")],
                            "missing",
                        )
                            .into_response(),
                    )
                }),
            );
        let edge = Edge {
            csp: headers::content_security_policy("https://login.example.test"),
            trusted_proxies: TrustedProxies::none(),
            metrics: Arc::default(),
        };
        harden(routes, edge)
    }

    // Order of expectations: anonymous, user A, user B, admin.
    #[tokio::test]
    async fn router_matrix() {
        let router = fake_app();
        let cases = [
            Case::get("/public", [200, 200, 200, 200]),
            Case::get("/stack/1", [303, 200, 404, 404])
                .with_actor(Actor::User(UserId(uuid::Uuid::from_u128(3))), 404),
            Case::get("/stack/2", [303, 404, 200, 404]),
            Case::get("/stack/99", [303, 404, 404, 404]),
            Case::get("/admin/tools", [404, 404, 404, 200]),
            Case::new(Method::HEAD, "/admin/tools", [404, 404, 404, 200]),
            Case::new(Method::OPTIONS, "/admin/tools", [404, 404, 404, 405]),
            Case::new(Method::POST, "/admin/tools", [404, 404, 404, 200]),
            Case::new(Method::DELETE, "/admin/tools", [404, 404, 404, 405]),
            Case::new(Method::PUT, "/admin/tools", [404, 404, 404, 405]),
            Case::hidden(Method::GET, "/admin/missing"),
            Case::hidden(Method::GET, "/nope"),
            Case::new(Method::POST, "/form", [200; 4])
                .with_header(header::CONTENT_TYPE, HeaderValue::from_static(FORM_TYPE))
                .with_body("count=3"),
            // Visible but not allowed: 403, never 404.
            Case::new(Method::POST, "/team/stack", [303, 403, 403, 200]),
        ];
        run_matrix(&router, &cases).await;
    }

    #[tokio::test]
    async fn every_response_carries_the_security_headers() {
        let router = fake_app();
        for (method, path) in [
            (Method::GET, "/public"),
            (Method::GET, "/nope"),
            (Method::DELETE, "/public"),
            (Method::GET, "/stack/1"),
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
        assert!(String::from_utf8_lossy(&r.body).contains("We could not finish that"));
    }

    #[tokio::test]
    async fn extractor_rejections_get_generic_pages() {
        let router = fake_app();
        let path = send(&router, Actor::Anonymous, Method::GET, "/value/sample").await;
        let form = send_request(
            &router,
            Actor::Anonymous,
            form_request(Body::from("count=sample")),
        )
        .await;
        let extension = send(&router, Actor::Anonymous, Method::GET, "/context").await;
        for (response, status) in [(path, 400), (form, 422), (extension, 500)] {
            assert_eq!(response.status, status);
            assert_eq!(
                response.headers[header::CONTENT_TYPE],
                "text/html; charset=utf-8"
            );
            assert_eq!(response.headers[header::CACHE_CONTROL], "no-store");
            let body = String::from_utf8(response.body).unwrap();
            assert!(body.contains("We could not finish that"), "{body}");
            for private in ["sample", "u64", "RequiredContext"] {
                assert!(!body.contains(private), "{body}");
            }
        }
    }

    #[tokio::test]
    async fn replacement_keeps_only_status_specific_headers() {
        let reply = send(&fake_app(), Actor::Anonymous, Method::GET, "/limited").await;
        assert_eq!(reply.status, 429);
        assert_eq!(reply.headers[header::RETRY_AFTER], "20");
        assert!(!reply.headers.contains_key("x-internal-context"));
    }

    #[tokio::test(start_paused = true)]
    async fn service_timeout_bounds_body_extraction() {
        let router = fake_app();
        let body = Body::from_stream(stream::pending::<Result<&'static str, Infallible>>());
        let start = tokio::time::Instant::now();
        let reply = send_request(&router, Actor::Anonymous, form_request(body)).await;
        assert_eq!(reply.status, 408);
        assert!(
            String::from_utf8(reply.body)
                .unwrap()
                .contains("We could not finish that")
        );
        assert_eq!(start.elapsed(), REQUEST_TIMEOUT);

        let reply = send_request(
            &router,
            Actor::Anonymous,
            form_request(Body::from("count=3")),
        )
        .await;
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, b"saved");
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

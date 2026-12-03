//! Router matrix harness. Reused by every story that adds routes.
//!
//! Build the router the role really serves, then list one [`Case`] per route
//! and method with the status each of four actors must get, in the order
//! anonymous, user A, user B, admin:
//!
//! ```ignore
//! run_matrix(&app, &[Case::get("/stack/1", [303, 200, 404, 404])]).await;
//! ```
//!
//! The actor is injected as an in-process request extension, exactly where the
//! session loader will put the real one. Every 404 is compared with an
//! unknown path using the same request method, body, headers and actor.

use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use tower::ServiceExt;

use super::authz::{Principal, UserId};
use super::stack::HardenedRouter;

pub const USER_A: UserId = UserId(uuid::Uuid::from_u128(1));
pub const USER_B: UserId = UserId(uuid::Uuid::from_u128(2));
const ADMIN: UserId = UserId(uuid::Uuid::from_u128(100));
const UNKNOWN_PATH: &str = "/__unknown_matrix_path";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Anonymous,
    User(UserId),
    Admin(UserId),
}

/// Matches the order of the `expect` arrays in [`Case`].
const ACTORS: [Actor; 4] = [
    Actor::Anonymous,
    Actor::User(USER_A),
    Actor::User(USER_B),
    Actor::Admin(ADMIN),
];

impl Actor {
    fn principal(self) -> Option<Principal> {
        match self {
            Actor::Anonymous => None,
            Actor::User(id) => Some(Principal::test_user(id)),
            Actor::Admin(id) => Some(Principal::test_admin(id)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

pub struct Case {
    method: Method,
    path: &'static str,
    headers: HeaderMap,
    body: &'static str,
    expect: Vec<(Actor, u16)>,
}

impl Case {
    /// Expected status for anonymous, user A, user B and admin, in that order.
    pub fn new(method: Method, path: &'static str, expect: [u16; 4]) -> Self {
        Self {
            method,
            path,
            headers: HeaderMap::new(),
            body: "",
            expect: ACTORS.into_iter().zip(expect).collect(),
        }
    }

    pub fn get(path: &'static str, expect: [u16; 4]) -> Self {
        Self::new(Method::GET, path, expect)
    }

    pub fn hidden(method: Method, path: &'static str) -> Self {
        Self::new(method, path, [404; 4])
    }

    pub fn with_body(mut self, body: &'static str) -> Self {
        self.body = body;
        self
    }

    pub fn with_header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.append(name, value);
        self
    }

    pub fn with_actor(mut self, actor: Actor, expect: u16) -> Self {
        self.expect.push((actor, expect));
        self
    }

    fn request(&self, path: &str) -> Request {
        let mut request = Request::builder()
            .method(self.method.clone())
            .uri(path)
            .body(Body::from(self.body))
            .unwrap();
        *request.headers_mut() = self.headers.clone();
        request
    }
}

/// Sends one request as `actor` through a clone of `router`.
pub async fn send(router: &HardenedRouter, actor: Actor, method: Method, path: &str) -> Reply {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    send_request(router, actor, request).await
}

pub async fn send_request(router: &HardenedRouter, actor: Actor, mut request: Request) -> Reply {
    if let Some(principal) = actor.principal() {
        request.extensions_mut().insert(principal);
    }
    let response = router
        .clone()
        .into_service()
        .oneshot(request)
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, 256 * 1024).await.unwrap().to_vec();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body,
    }
}

/// Runs every case for every actor and fails once, listing all mismatches.
pub async fn run_matrix(router: &HardenedRouter, cases: &[Case]) {
    let mut failures = Vec::new();
    for case in cases {
        for &(actor, want) in &case.expect {
            let got = send_request(router, actor, case.request(case.path)).await;
            if got.status.as_u16() != want {
                failures.push(format!(
                    "{} {} as {actor:?}: expected {want}, got {}",
                    case.method, case.path, got.status
                ));
            }
            if got.status == StatusCode::NOT_FOUND {
                let unknown = send_request(router, actor, case.request(UNKNOWN_PATH)).await;
                if got != unknown {
                    failures.push(format!(
                        "{} {} as {actor:?}: 404 differs from the unknown path (status {}, headers {}, body {})",
                        case.method, case.path,
                        got.status == unknown.status, got.headers == unknown.headers,
                        got.body == unknown.body
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "router matrix:\n{}",
        failures.join("\n")
    );
}

pub fn assert_identical(a: &Reply, b: &Reply, what: &str) {
    assert_eq!(a.status, b.status, "{what}: status");
    assert_eq!(a.headers, b.headers, "{what}: headers");
    assert_eq!(a.body, b.body, "{what}: body");
}

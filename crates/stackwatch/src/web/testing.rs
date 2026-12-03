//! Router matrix harness. Reused by every story that adds routes.
//!
//! Build the router the role really serves, then list one [`Case`] per route
//! and method with the status each of four actors must get, in the order
//! anonymous, user A, user B, admin:
//!
//! ```ignore
//! run_matrix(&app, &[Case::get("/stacks/1", [303, 200, 404, 404])]).await;
//! ```
//!
//! The actor is injected as an in-process request extension, exactly where the
//! session loader will put the real one. Use [`assert_identical`] for the
//! 404 rule: status, headers and body must all match.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::middleware::{Next, from_fn};
use axum::response::Response;
use tower::ServiceExt;

use super::authz::{Principal, UserId};

pub const USER_A: UserId = UserId(1);
pub const USER_B: UserId = UserId(2);
pub const ADMIN: UserId = UserId(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Anonymous,
    UserA,
    UserB,
    Admin,
}

/// Matches the order of the `expect` arrays in [`Case`].
pub const ACTORS: [Actor; 4] = [Actor::Anonymous, Actor::UserA, Actor::UserB, Actor::Admin];

impl Actor {
    pub fn principal(self) -> Principal {
        match self {
            Actor::Anonymous => Principal::Anonymous,
            Actor::UserA => Principal::User(USER_A),
            Actor::UserB => Principal::User(USER_B),
            Actor::Admin => Principal::Admin(ADMIN),
        }
    }
}

#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

pub struct Case {
    pub method: Method,
    pub path: &'static str,
    /// Expected status for anonymous, user A, user B, admin.
    pub expect: [u16; 4],
}

impl Case {
    pub fn new(method: Method, path: &'static str, expect: [u16; 4]) -> Self {
        Self {
            method,
            path,
            expect,
        }
    }

    pub fn get(path: &'static str, expect: [u16; 4]) -> Self {
        Self::new(Method::GET, path, expect)
    }
}

/// Sends one request as `actor` through a clone of `router`.
pub async fn send(router: &Router, actor: Actor, method: Method, path: &str) -> Reply {
    let principal = actor.principal();
    let router = router
        .clone()
        .layer(from_fn(move |mut req: Request, next: Next| async move {
            if principal != Principal::Anonymous {
                req.extensions_mut().insert(principal);
            }
            let response: Response = next.run(req).await;
            response
        }));
    let response = router
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .body(Body::empty())
                .unwrap(),
        )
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
pub async fn run_matrix(router: &Router, cases: &[Case]) {
    let mut failures = Vec::new();
    for case in cases {
        for (actor, want) in ACTORS.into_iter().zip(case.expect) {
            let got = send(router, actor, case.method.clone(), case.path)
                .await
                .status;
            if got.as_u16() != want {
                failures.push(format!(
                    "{} {} as {actor:?}: expected {want}, got {got}",
                    case.method, case.path
                ));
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

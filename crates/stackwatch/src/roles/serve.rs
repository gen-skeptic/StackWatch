//! The `serve` role: the public product.
//!
//! No product routes exist yet; they arrive with the UI stories. Until then
//! every path returns the canonical 404 through the shared middleware stack.

use axum::Router;

use super::PublicState;
use crate::web::stack::{Routes, harden};

pub fn app(state: PublicState) -> Router {
    harden(Routes::new(), state.csp()).into_router()
}

#[cfg(test)]
mod tests {
    use axum::http::Method;

    use super::*;
    use crate::roles::testing::public_state;
    use crate::web::testing::{Actor, Case, USER_A, assert_identical, run_matrix, send};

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

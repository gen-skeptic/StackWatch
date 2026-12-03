//! The `agents` role: the admin Agents page, on its own hostname.

use axum::Router;
use axum::extract::State;
use axum::routing::get;

use super::{PublicState, serve::skeleton_text};

pub fn app(state: PublicState) -> Router {
    Router::new()
        .route("/_skeleton", get(skeleton))
        .with_state(state)
}

async fn skeleton(State(state): State<PublicState>) -> String {
    skeleton_text("agents", &state)
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;
    use crate::roles::testing::{get, public_state};

    #[tokio::test]
    async fn skeleton_route_reports_its_role() {
        let (status, body) = get(app(public_state()), "/_skeleton").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.starts_with("role=agents\n"), "{body}");
    }
}

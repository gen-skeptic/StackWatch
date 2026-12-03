//! The `worker` role: scheduler, ingest, matching and alert delivery arrive
//! later. Its router is for the internal port only (health, readiness and
//! metrics in SW-012 and SW-013); it never serves product pages.

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use time::format_description::well_known::Rfc3339;

use super::WorkerState;

pub fn app(state: WorkerState) -> Router {
    Router::new()
        .route("/_skeleton", get(skeleton))
        .with_state(state)
}

async fn skeleton(State(state): State<WorkerState>) -> String {
    let now = state
        .clock
        .now()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "unknown".to_owned());
    format!("role=worker\nnow={now}\n")
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;
    use crate::roles::testing::{fixed_clock, get};

    #[tokio::test]
    async fn skeleton_route_reports_role_and_clock() {
        let router = app(WorkerState {
            clock: fixed_clock(),
        });
        let (status, body) = get(router, "/_skeleton").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "role=worker\nnow=1970-01-01T00:00:00Z\n");
    }
}

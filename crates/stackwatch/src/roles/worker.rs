//! The `worker` role: scheduler, ingest, matching and alert delivery arrive
//! later. Its router is for the internal port only and never serves product
//! pages. It serves only `/healthz`, `/readyz` and `/metrics` (SW-012, SW-013).

use axum::Router;

use super::WorkerState;

pub fn app(_state: WorkerState) -> Router {
    Router::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roles::testing::{fixed_clock, get};

    #[tokio::test]
    async fn serves_nothing_yet() {
        let router = app(WorkerState {
            clock: fixed_clock(),
        });
        let (status, _) = get(router, "/_skeleton").await;
        assert_eq!(status, 404);
    }
}

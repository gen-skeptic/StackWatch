//! The `worker` role: scheduler, ingest, matching and alert delivery arrive
//! later. Its router is for the internal port only and never serves product
//! pages. It serves only `/healthz`, `/readyz` and `/metrics`.

use axum::Router;

use super::WorkerState;
use crate::Role;
use crate::web::internal::{self, InternalState};

pub fn app(state: WorkerState) -> Router {
    internal::app(InternalState {
        role: Role::Worker,
        metrics: state.metrics,
        database: state.database,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::serving_pool;
    use crate::roles::testing::{database_url, fixed_clock, get};

    #[tokio::test]
    async fn serves_only_health_readiness_and_metrics() {
        let database = serving_pool(database_url());
        database.close().await;
        let router = || {
            app(WorkerState {
                clock: fixed_clock(),
                metrics: Default::default(),
                database: database.clone(),
            })
        };
        assert_eq!(get(router(), "/healthz").await.0, 200);
        assert_eq!(get(router(), "/readyz").await.0, 503);
        let (status, body) = get(router(), "/metrics").await;
        assert_eq!(status, 200);
        assert!(body.contains("role=\"worker\""), "{body}");
        assert!(!body.contains("stackwatch_http_requests_total"), "{body}");
        for path in ["/", "/_skeleton", "/stacks"] {
            assert_eq!(get(router(), path).await.0, 404, "{path}");
        }
    }
}

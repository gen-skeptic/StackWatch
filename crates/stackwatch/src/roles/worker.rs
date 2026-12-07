//! The worker refreshes public source data and evaluates private inventory.
//! Its router serves only `/healthz`, `/readyz` and `/metrics`.

use axum::Router;
use sqlx::PgPool;
use std::time::Duration;

use super::WorkerState;
use crate::Role;
use crate::web::internal::{self, InternalState};

pub(crate) async fn run(database: PgPool) {
    tokio::join!(
        crate::monitoring::run(database.clone()),
        purge_audit(database)
    );
}

async fn purge_audit(database: PgPool) {
    let mut interval = tokio::time::interval(Duration::from_secs(60 * 60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let swept = tokio::time::timeout(
            Duration::from_secs(15),
            sqlx::query("SELECT ops.purge_anonymized_audit()").execute(&database),
        )
        .await;
        match swept {
            Ok(Ok(_)) => tracing::debug!("anonymized audit sweep complete"),
            _ => tracing::warn!("anonymized audit sweep failed"),
        }
    }
}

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

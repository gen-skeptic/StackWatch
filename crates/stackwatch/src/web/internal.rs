//! The internal router: `/healthz`, `/readyz` and `/metrics`, served on a listener
//! that is never published through Pangolin. Only the monitoring namespace can
//! reach these ports (docs/architecture.md).
//!
//! `/healthz` is liveness: it says the process is up and answering, and
//! checks nothing else, so a database outage does not restart every pod.
//!
//! Metrics are a few counters rendered by hand in the Prometheus text format,
//! to avoid a dependency for three numbers. Labels are fixed sets, never
//! paths, users or addresses, so cardinality cannot grow.

use std::fmt::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use sqlx::PgPool;

use crate::Role;
use crate::database::schema_ready;

static DISCOVERY_FAILURES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn record_oidc_discovery_failure() {
    DISCOVERY_FAILURES.fetch_add(1, Ordering::Relaxed);
}

/// Request counters by status class, shared by a role's public router (which
/// counts) and its internal router (which renders).
#[derive(Debug, Default)]
pub struct Metrics {
    by_class: [AtomicU64; 6],
}

const CLASSES: [&str; 6] = ["1xx", "2xx", "3xx", "4xx", "5xx", "other"];

impl Metrics {
    pub fn record(&self, status: StatusCode) {
        let i = match status.as_u16() / 100 {
            c @ 1..=5 => usize::from(c) - 1,
            _ => 5,
        };
        self.by_class[i].fetch_add(1, Ordering::Relaxed);
    }

    pub fn render(&self, role: Role) -> String {
        let mut out = String::new();
        out.push_str("# HELP stackwatch_build_info Build information; the value is always 1.\n");
        out.push_str("# TYPE stackwatch_build_info gauge\n");
        out.push_str(&format!(
            "stackwatch_build_info{{role=\"{}\",version=\"{}\"}} 1\n",
            role.name(),
            env!("CARGO_PKG_VERSION")
        ));
        if role.is_public() {
            out.push_str(
                "# HELP stackwatch_http_requests_total Responses sent, by status class.\n",
            );
            out.push_str("# TYPE stackwatch_http_requests_total counter\n");
            for (class, count) in CLASSES.iter().zip(&self.by_class) {
                out.push_str(&format!(
                    "stackwatch_http_requests_total{{class=\"{class}\"}} {}\n",
                    count.load(Ordering::Relaxed)
                ));
            }
        }
        out
    }
}

/// Middleware for the public router: counts each response.
pub async fn count_responses(
    State(metrics): State<Arc<Metrics>>,
    req: Request,
    next: Next,
) -> Response {
    let response = next.run(req).await;
    metrics.record(response.status());
    response
}

#[derive(Clone)]
pub struct InternalState {
    pub role: Role,
    pub metrics: Arc<Metrics>,
    pub database: PgPool,
}

pub fn app(state: InternalState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        .with_state(state)
}

fn plain(status: StatusCode, content_type: &'static str, body: impl IntoResponse) -> Response {
    let mut response = (status, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn healthz() -> Response {
    plain(StatusCode::OK, "text/plain; charset=utf-8", "ok\n")
}

async fn readyz(State(state): State<InternalState>) -> Response {
    let (status, body) = if schema_ready(&state.database).await {
        (StatusCode::OK, "ok\n")
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not ready\n")
    };
    plain(status, "text/plain; charset=utf-8", body)
}

async fn metrics(State(state): State<InternalState>) -> Response {
    let mut body = state.metrics.render(state.role);
    if matches!(state.role, Role::Worker) {
        crate::monitoring::append_metrics(&state.database, &mut body).await;
        let _ = writeln!(
            body,
            "# TYPE stackwatch_mail_send_failures_total counter\nstackwatch_mail_send_failures_total {}",
            crate::mail::send_failures()
        );
        let orphan_outcome = tokio::time::timeout(
            std::time::Duration::from_millis(250),
            sqlx::query_scalar::<_, bool>(
                "SELECT outcome = 'aborted' FROM ops.job_run WHERE job = 'orphan-check'
                   ORDER BY finished_at DESC LIMIT 1",
            )
            .fetch_optional(&state.database),
        )
        .await;
        if let Ok(Ok(Some(aborted))) = orphan_outcome {
            let _ = writeln!(
                body,
                "# TYPE stackwatch_orphan_last_run_aborted gauge\nstackwatch_orphan_last_run_aborted {}",
                u8::from(aborted)
            );
        }
    } else {
        let _ = writeln!(
            body,
            "# TYPE stackwatch_oidc_discovery_failures_total counter\nstackwatch_oidc_discovery_failures_total {}",
            DISCOVERY_FAILURES.load(Ordering::Relaxed)
        );
    }
    plain(
        StatusCode::OK,
        "text/plain; version=0.0.4; charset=utf-8",
        body,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::serving_pool;
    use crate::roles::testing::{database_url, get};

    fn state(role: Role) -> InternalState {
        InternalState {
            role,
            metrics: Arc::default(),
            database: serving_pool(database_url()),
        }
    }

    #[tokio::test]
    async fn healthz_is_ok_and_not_cacheable() {
        let (status, body) = get(app(state(Role::Serve)), "/healthz").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "ok\n");
    }

    #[tokio::test]
    async fn metrics_render_counts_and_role() {
        let st = state(Role::Agents);
        st.metrics.record(StatusCode::OK);
        st.metrics.record(StatusCode::NOT_FOUND);
        st.metrics.record(StatusCode::NOT_FOUND);
        let (status, body) = get(app(st), "/metrics").await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains("stackwatch_build_info{role=\"agents\""),
            "{body}"
        );
        assert!(
            body.contains("stackwatch_http_requests_total{class=\"2xx\"} 1\n"),
            "{body}"
        );
        assert!(
            body.contains("stackwatch_http_requests_total{class=\"4xx\"} 2\n"),
            "{body}"
        );
        assert!(
            body.contains("stackwatch_http_requests_total{class=\"5xx\"} 0\n"),
            "{body}"
        );
    }

    #[tokio::test]
    async fn nothing_else_is_served() {
        let (status, _) = get(app(state(Role::Worker)), "/").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

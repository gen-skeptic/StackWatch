//! The application's JSON event stream on stdout.

use std::time::Instant;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{Layer, fmt};
use uuid::Uuid;

use crate::Role;

pub const TARGET: &str = "stackwatch::events";

/// Install the process-wide logger before starting the runtime or serving requests.
pub fn init(role: &'static str) {
    let events = fmt::layer()
        .json()
        .flatten_event(true)
        .with_current_span(false)
        .with_span_list(false)
        .with_target(false)
        .with_writer(std::io::stdout)
        // The filter is fixed. RUST_LOG must never enable dependency events
        // or attach arbitrary span fields to the application event stream.
        .with_filter(filter_fn(|metadata| {
            metadata.is_event() && metadata.target() == TARGET
        }));
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(events))
        .expect("the process installs one log subscriber");

    // The default hook writes the panic payload before CatchPanic can handle it.
    std::panic::set_hook(Box::new(move |_| {
        tracing::error!(target: TARGET, event = "panic", role);
    }));
}

/// Log the final HTTP status. The identifier only exists inside the service.
pub(crate) async fn request_completed(
    State(role): State<Role>,
    request: Request,
    next: Next,
) -> Response {
    let request_id = Uuid::now_v7();
    let started = Instant::now();
    let response = next.run(request).await;
    tracing::info!(
        target: TARGET,
        event = "request_completed",
        role = role.name(),
        %request_id,
        status = response.status().as_u16(),
        elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0,
    );
    response
}

//! The application's JSON event stream on stdout.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{Layer, fmt};
use uuid::Uuid;

use crate::Role;

pub const TARGET: &str = "stackwatch::events";
const QUEUE_CAPACITY: usize = 1_024;
const FLUSH_BUDGET: Duration = Duration::from_millis(250);

/// Install the process-wide logger before starting the runtime or serving requests.
pub fn init(role: &'static str) -> LogGuard {
    let (send, receive) = mpsc::sync_channel(QUEUE_CAPACITY);
    let (finished, flushed) = mpsc::sync_channel(1);
    let stopping = Arc::new(AtomicBool::new(false));
    let writer_stopping = Arc::clone(&stopping);
    // Leave the worker detached. If stdout stalls, only this thread can block.
    // If the sink or worker is unavailable, the receiver closes and events drop.
    let _ = thread::Builder::new()
        .name("stackwatch-log-writer".into())
        .spawn(move || {
            let _ = write_events(&receive, &writer_stopping, io::stdout());
            let _ = finished.send(());
        });
    let queue = send.clone();
    let events = fmt::layer()
        .json()
        .flatten_event(true)
        .with_current_span(false)
        .with_span_list(false)
        .with_target(false)
        .with_writer(move || EventWriter(queue.clone()))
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
    LogGuard {
        send,
        stopping,
        flushed,
    }
}

/// Keep the queue open until the process is ready to exit.
#[must_use]
pub struct LogGuard {
    send: SyncSender<Vec<u8>>,
    stopping: Arc<AtomicBool>,
    flushed: Receiver<()>,
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        // Wake a writer waiting for a record. A full queue already wakes it.
        let _ = self.send.try_send(Vec::new());
        let _ = self.flushed.recv_timeout(FLUSH_BUDGET);
    }
}

struct EventWriter(SyncSender<Vec<u8>>);

impl Write for EventWriter {
    fn write(&mut self, event: &[u8]) -> io::Result<usize> {
        // The JSON formatter gives us one complete record per write. Drop
        // the newest event on a full queue, even for lifecycle events.
        let _ = self.0.try_send(event.to_vec());
        Ok(event.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_events(
    receive: &Receiver<Vec<u8>>,
    stopping: &AtomicBool,
    mut output: impl Write,
) -> io::Result<()> {
    while let Some(event) = if stopping.load(Ordering::Acquire) {
        receive.try_recv().ok()
    } else {
        receive.recv().ok()
    } {
        output.write_all(&event)?;
    }
    output.flush()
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

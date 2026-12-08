//! Fixed public feeds are downloaded independently of the user's inventory.

mod device_lifecycle;
mod evaluate;
mod feeds;
mod findings;
mod store;

use std::path::PathBuf;
use std::time::Duration;

use sqlx::PgPool;
use time::OffsetDateTime;
use tokio::time::{MissedTickBehavior, interval};

const MINUTES: u64 = 60;
const REFRESH_INTERVAL: Duration = Duration::from_secs(60 * MINUTES);
const MATCH_INTERVAL: Duration = Duration::from_secs(2);
const MATCH_BURST: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ecosystem {
    Npm,
    Pypi,
    Go,
    Crates,
}

impl Ecosystem {
    const ALL: [Self; 4] = [Self::Npm, Self::Pypi, Self::Go, Self::Crates];

    fn key(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Pypi => "pypi",
            Self::Go => "go",
            Self::Crates => "crates.io",
        }
    }

    fn osv_name(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Pypi => "PyPI",
            Self::Go => "Go",
            Self::Crates => "crates.io",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Self::Npm => "osv-npm",
            Self::Pypi => "osv-pypi",
            Self::Go => "osv-go",
            Self::Crates => "osv-crates",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|ecosystem| ecosystem.key() == key)
    }
}

/// Match an exact imported identity to the package keys and versions the worker evaluates.
pub(crate) fn checked_package_identity(
    ecosystem: &str,
    name: &str,
    version: &str,
) -> Option<String> {
    let ecosystem = Ecosystem::from_key(ecosystem)?;
    evaluate::Version::parse(ecosystem, version)?;
    feeds::normalize_package(ecosystem, name)
}

/// Invalid vendor data and transport errors never advance the last-good state.
#[derive(Debug)]
enum Error {
    Http,
    Status,
    Limit,
    Invalid,
    Io,
    Database(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl Error {
    fn kind(&self) -> &'static str {
        match self {
            Self::Http => "transport",
            Self::Status => "status",
            Self::Limit => "limit",
            Self::Invalid => "invalid",
            Self::Io => "io",
            Self::Database(sqlx::Error::PoolClosed) => "pool_closed",
            Self::Database(_) => "database",
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

pub(crate) fn enabled() -> bool {
    std::env::var("STACKWATCH_MONITORING_ENABLED").as_deref() == Ok("true")
}

pub(crate) async fn run(pool: PgPool) {
    if !enabled() {
        return;
    }

    let scratch = std::env::var_os("STACKWATCH_MONITORING_SCRATCH_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    match feeds::Client::production(scratch) {
        Ok(client) => {
            tokio::join!(refresh_sources(&client, &pool), evaluate_queue(&pool));
        }
        Err(error) => record_error("configuration", &error),
    }
}

/// Small bounded SQL observation on the internal worker listener only.
pub(crate) async fn append_metrics(pool: &PgPool, output: &mut String) {
    use std::fmt::Write;

    output.push_str("# TYPE stackwatch_monitoring_enabled gauge\n");
    let _ = writeln!(
        output,
        "stackwatch_monitoring_enabled {}",
        u8::from(enabled())
    );
    if !enabled() {
        return;
    }
    output.push_str("# TYPE stackwatch_monitoring_snapshot_available gauge\n");
    match tokio::time::timeout(Duration::from_millis(250), metric_snapshot(pool)).await {
        Ok(Ok(snapshot)) => {
            output.push_str("stackwatch_monitoring_snapshot_available 1\n");
            output.push_str(&snapshot);
        }
        _ => output.push_str("stackwatch_monitoring_snapshot_available 0\n"),
    }
}

async fn metric_snapshot(pool: &PgPool) -> sqlx::Result<String> {
    use std::fmt::Write;

    let sources: Vec<(String, i64, bool)> = sqlx::query_as(
        "SELECT source, coalesce(extract(epoch FROM last_success_at)::bigint, 0), status='ready'
           FROM catalog.source_state
          WHERE source IN ('osv-npm','osv-pypi','osv-go','osv-crates','eol','kev')
             OR ($1 AND source = $2)
          ORDER BY source",
    )
    .bind(crate::arch_updates::enabled())
    .bind(crate::arch_updates::SOURCE)
    .fetch_all(pool)
    .await?;
    let (queued, oldest): (i64, i64) = sqlx::query_as(
        "SELECT count(*), coalesce(extract(epoch FROM
                greatest(interval '0', pg_catalog.now()-min(enqueued_at)))::bigint,0)
           FROM ops.match_job",
    )
    .fetch_one(pool)
    .await?;
    let mut output = String::from(
        "# TYPE stackwatch_monitoring_source_last_success_seconds gauge\n\
         # TYPE stackwatch_monitoring_source_ready gauge\n",
    );
    for (source, last_success_at, ready) in sources {
        let _ = writeln!(
            output,
            "stackwatch_monitoring_source_last_success_seconds{{source=\"{source}\"}} {last_success_at}"
        );
        let _ = writeln!(
            output,
            "stackwatch_monitoring_source_ready{{source=\"{source}\"}} {}",
            u8::from(ready)
        );
    }
    output.push_str("# TYPE stackwatch_monitoring_queue_depth gauge\n");
    let _ = writeln!(output, "stackwatch_monitoring_queue_depth {queued}");
    output.push_str("# TYPE stackwatch_monitoring_oldest_job_seconds gauge\n");
    let _ = writeln!(output, "stackwatch_monitoring_oldest_job_seconds {oldest}");
    Ok(output)
}

async fn refresh_sources(client: &feeds::Client, pool: &PgPool) {
    let mut ticker = interval(REFRESH_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        store::refresh(client, pool).await;
    }
}

async fn evaluate_queue(pool: &PgPool) {
    let mut ticker = interval(MATCH_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        for _ in 0..MATCH_BURST {
            match findings::process_next(pool, OffsetDateTime::now_utc()).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    record_error("match", &error);
                    break;
                }
            }
        }
    }
}

fn record_error(source: &'static str, error: &Error) {
    tracing::warn!(
        target: crate::logging::TARGET,
        event = "monitoring_job_failed",
        source,
        reason = error.kind()
    );
}

//! Migration Job and the serving roles' read-only schema probe.

use std::sync::LazyLock;
use std::time::Duration;

use sqlx::migrate::Migrator;
use sqlx::postgres::{PgConnection, PgPool, PgPoolOptions};
use sqlx::{Connection, query_scalar};
use tokio::time::timeout;

use crate::config::DatabaseUrl;

const MIGRATOR: Migrator = sqlx::migrate!("../../migrations");
// Explicit on first creation so all roles see the same ledger regardless of search_path.
const MIGRATION_TABLE: &str = "public._sqlx_migrations";
const READINESS_TIMEOUT: Duration = Duration::from_secs(1);
const MIGRATION_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

static EXPECTED_VERSIONS: LazyLock<Vec<i64>> = LazyLock::new(|| {
    MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .map(|migration| migration.version)
        .collect()
});

/// Connect on the first probe. Liveness and listener startup are independent of PostgreSQL.
pub(crate) fn serving_pool(url: DatabaseUrl) -> PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(READINESS_TIMEOUT)
        .connect_lazy_with(url.into_options())
}

/// Run the Job migrations on a dedicated connection. Dropping it also releases
/// SQLx's session advisory lock if a migration fails.
pub async fn migrate(url: DatabaseUrl) -> Result<(), &'static str> {
    let options = url.into_options();
    let mut connection = timeout(
        MIGRATION_CONNECT_TIMEOUT,
        PgConnection::connect_with(&options),
    )
    .await
    .map_err(|_| "database connection timed out")?
    .map_err(|_| "database connection failed")?;

    let mut migrator = MIGRATOR;
    migrator.dangerous_set_table_name(MIGRATION_TABLE);
    migrator.set_ignore_missing(true);
    migrator.run(&mut connection).await.map_err(|error| {
        use sqlx::migrate::MigrateError;
        match error {
            MigrateError::Dirty(_) => "database contains a partially applied migration",
            MigrateError::VersionMismatch(_) => "database migration checksum does not match",
            _ => "database migration failed",
        }
    })
}

/// Require the full migration history this binary knows about, while allowing
/// later clean migrations. A single snapshot also checks for any dirty entry.
pub(crate) async fn schema_ready(pool: &PgPool) -> bool {
    let query = query_scalar::<_, bool>(
        "SELECT COALESCE(bool_and(success IS TRUE), false)
             AND count(*) FILTER (WHERE version = ANY($1)) = cardinality($1)
         FROM public._sqlx_migrations",
    )
    .bind(EXPECTED_VERSIONS.as_slice());

    matches!(
        timeout(READINESS_TIMEOUT, query.fetch_one(pool)).await,
        Ok(Ok(true))
    )
}

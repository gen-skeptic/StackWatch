//! Migrations, schema readiness and tenant-scoped data access.

use std::sync::LazyLock;
use std::time::Duration;

use sqlx::migrate::{MigrateError, Migrator};
use sqlx::postgres::{PgConnection, PgPool, PgPoolOptions};
use sqlx::{Connection, query_scalar};
use tokio::time::timeout;

use crate::config::DatabaseUrl;

pub mod tenant;

const MIGRATOR: Migrator = sqlx::migrate!("../../migrations");
// Explicit on first creation so all roles see the same ledger regardless of search_path.
const MIGRATION_TABLE: &str = "public._sqlx_migrations";
const READINESS_TIMEOUT: Duration = Duration::from_secs(1);
const WORKER_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);
const MIGRATION_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const MIGRATION_SESSION_OPTIONS: [(&str, &str); 2] =
    [("lock_timeout", "5s"), ("statement_timeout", "30s")];

static EXPECTED_VERSIONS: LazyLock<Vec<i64>> = LazyLock::new(|| {
    MIGRATOR
        .iter()
        .filter(|migration| !migration.migration_type.is_down_migration())
        .map(|migration| migration.version)
        .collect()
});

/// Connect on the first probe. Liveness and listener startup are independent of PostgreSQL.
pub(crate) fn serving_pool(url: DatabaseUrl) -> PgPool {
    connect_lazy(url, READINESS_TIMEOUT)
}

pub(crate) fn worker_pool(url: DatabaseUrl) -> PgPool {
    // Several jobs acquire connections at startup. Only the HTTP readiness
    // probe needs to give up after one second.
    connect_lazy(url, WORKER_ACQUIRE_TIMEOUT)
}

fn connect_lazy(url: DatabaseUrl, acquire_timeout: Duration) -> PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(acquire_timeout)
        .after_connect(|connection, _| {
            Box::pin(async move {
                // PostgreSQL must release a blocked probe even if its HTTP caller has left.
                sqlx::query("SET statement_timeout = '900ms'")
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect_lazy_with(url.into_options())
}

/// Run the Job migrations on a dedicated connection. Dropping it also releases
/// SQLx's session advisory lock if a migration fails.
pub async fn migrate(url: DatabaseUrl) -> Result<(), &'static str> {
    let options = url.into_options().options(MIGRATION_SESSION_OPTIONS);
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
    migrator
        .run(&mut connection)
        .await
        .map_err(|error| match error {
            MigrateError::Dirty(_) => "database contains a partially applied migration",
            MigrateError::VersionMismatch(_) => "database migration checksum does not match",
            MigrateError::Execute(error) | MigrateError::ExecuteMigration(error, _) => {
                match error
                    .as_database_error()
                    .and_then(|error| error.code())
                    .as_deref()
                {
                    Some("55P03") => "database migration lock unavailable or timed out",
                    Some("57014") => "database migration statement canceled or timed out",
                    _ => "database migration failed",
                }
            }
            _ => "database migration failed",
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

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::migrate::Migrate;
    use sqlx::{ConnectOptions, query};

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn worker_can_wait_for_connections_after_readiness_deadline(
        pool: PgPool,
    ) -> sqlx::Result<()> {
        let url = DatabaseUrl::parse(pool.connect_options().to_url_lossy().as_str()).unwrap();
        migrate(url.clone()).await.unwrap();
        let worker = worker_pool(url);
        assert!(schema_ready(&worker).await);

        let held = (worker.acquire().await?, worker.acquire().await?);
        let (ready, background, ()) = tokio::join!(
            schema_ready(&worker),
            query_scalar::<_, i32>("SELECT 1").fetch_one(&worker),
            async {
                tokio::time::sleep(Duration::from_millis(1_200)).await;
                drop(held);
            },
        );
        assert!(!ready);
        assert_eq!(background?, 1);
        assert!(schema_ready(&worker).await);
        Ok(())
    }

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn migration_lock_wait_expires_and_can_retry(pool: PgPool) -> sqlx::Result<()> {
        let url = DatabaseUrl::parse(pool.connect_options().to_url_lossy().as_str()).unwrap();
        let mut blocker = PgConnection::connect_with(&pool.connect_options()).await?;
        blocker.lock().await.unwrap();

        // The outer bound makes this test fail promptly if the server-side limit is dropped.
        let result = timeout(Duration::from_secs(12), migrate(url.clone()))
            .await
            .expect("migration returns while its advisory lock is held");
        assert_eq!(
            result,
            Err("database migration lock unavailable or timed out")
        );

        blocker.unlock().await.unwrap();
        migrate(url).await.unwrap();
        assert!(schema_ready(&pool).await);
        Ok(())
    }

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn blocked_readiness_queries_release_the_probe_connections(
        pool: PgPool,
    ) -> sqlx::Result<()> {
        let url = DatabaseUrl::parse(pool.connect_options().to_url_lossy().as_str()).unwrap();
        migrate(url.clone()).await.unwrap();
        let probe_pool = serving_pool(url);
        assert!(schema_ready(&probe_pool).await);

        let mut lock = pool.begin().await?;
        query("LOCK TABLE public._sqlx_migrations IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *lock)
            .await?;
        let (first, second) = tokio::join!(schema_ready(&probe_pool), schema_ready(&probe_pool));
        assert!(!first && !second);

        // Hold both connections while the ledger is still locked. Neither probe can occupy one.
        let mut connections = [probe_pool.acquire().await?, probe_pool.acquire().await?];
        for connection in &mut connections {
            let result = query_scalar::<_, i32>("SELECT 1")
                .fetch_one(&mut **connection)
                .await?;
            assert_eq!(result, 1);
        }
        drop(connections);
        lock.rollback().await?;
        assert!(schema_ready(&probe_pool).await);
        Ok(())
    }
}

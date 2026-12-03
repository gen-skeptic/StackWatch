//! PostgreSQL integration tests. SQLx creates a fresh database per test from
//! the disposable PostgreSQL instance named by `DATABASE_URL`.

use std::process::{Command, Output};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::Value;
use sqlx::migrate::{Migration, MigrationType, Migrator};
use sqlx::postgres::PgPoolOptions;
use sqlx::{ConnectOptions, PgPool, SqlSafeStr, query, query_scalar};
use stackwatch::Role;
use stackwatch::web::internal::{InternalState, app};
use tower::ServiceExt;

const NEWER_VERSION: i64 = i64::MAX;

fn internal(pool: &PgPool) -> Router {
    app(InternalState {
        role: Role::Worker,
        metrics: Default::default(),
        database: pool.clone(),
    })
}

async fn probe(router: Router, path: &str, status: StatusCode, body: &str) {
    let response = router
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let actual = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(actual, body);
}

async fn ready(pool: &PgPool) {
    probe(internal(pool), "/readyz", StatusCode::OK, "ok\n").await;
}

async fn unready(pool: &PgPool) {
    probe(
        internal(pool),
        "/readyz",
        StatusCode::SERVICE_UNAVAILABLE,
        "not ready\n",
    )
    .await;
}

fn migrate(pool: &PgPool) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stackwatch"))
        .arg("migrate")
        .env_clear()
        .env(
            "STACKWATCH_DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        // The one-shot Job has no listeners or public identity.
        .env("STACKWATCH_LISTEN_ADDR", "invalid")
        .env("STACKWATCH_INTERNAL_LISTEN_ADDR", "invalid")
        .output()
        .unwrap()
}

fn apply(pool: &PgPool) {
    let output = migrate(pool);
    assert!(output.status.success(), "{:?}", output.status);
    migration_event(&output, "migrations_applied", "INFO");
}

fn migration_event(output: &Output, event: &str, level: &str) -> Value {
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    let mut logs = stdout.lines();
    let start: Value = serde_json::from_str(logs.next().unwrap()).unwrap();
    assert_eq!(start["event"], "starting");
    assert_eq!(start["role"], "migrate");
    let finished: Value = serde_json::from_str(logs.next().unwrap()).unwrap();
    assert_eq!(finished["event"], event);
    assert_eq!(finished["role"], "migrate");
    assert_eq!(finished["level"], level);
    assert!(logs.next().is_none(), "{stdout}");
    finished
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn migration_job_and_readiness_remain_compatible_with_newer_schema(
    pool: PgPool,
) -> sqlx::Result<()> {
    unready(&pool).await;
    apply(&pool);
    ready(&pool).await;
    apply(&pool);

    let mut future = Migrator::with_migrations(vec![Migration::new(
        NEWER_VERSION,
        "newer schema fixture".into(),
        MigrationType::Simple,
        "CREATE TABLE public.sw013_future_fixture (id integer PRIMARY KEY)".into_sql_str(),
        false,
    )]);
    future.dangerous_set_table_name("public._sqlx_migrations");
    future.set_ignore_missing(true);
    future.run(&pool).await?;

    // Re-running an older image's Job leaves the newer migration in place.
    apply(&pool);
    ready(&pool).await;
    let expected: i64 =
        query_scalar("SELECT max(version) FROM public._sqlx_migrations WHERE version < $1")
            .bind(NEWER_VERSION)
            .fetch_one(&pool)
            .await?;
    let newer_table: bool =
        query_scalar("SELECT to_regclass('public.sw013_future_fixture') IS NOT NULL")
            .fetch_one(&pool)
            .await?;
    assert!(newer_table);
    query("UPDATE public._sqlx_migrations SET version = 0 WHERE version = $1")
        .bind(expected)
        .execute(&pool)
        .await?;
    // Even a clean, successful newer row cannot hide a missing required migration.
    unready(&pool).await;
    query("DELETE FROM public._sqlx_migrations WHERE version = $1")
        .bind(NEWER_VERSION)
        .execute(&pool)
        .await?;
    unready(&pool).await;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn dirty_history_blocks_readiness_and_the_job_checks_known_checksums(
    pool: PgPool,
) -> sqlx::Result<()> {
    apply(&pool);
    query(
        "INSERT INTO public._sqlx_migrations (version, description, success, checksum, execution_time)
         VALUES ($1, 'fixture', false, ''::bytea, 0)",
    )
    .bind(NEWER_VERSION)
    .execute(&pool)
    .await?;

    unready(&pool).await;
    let output = migrate(&pool);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        migration_event(&output, "migration_failed", "ERROR")["reason"],
        "database contains a partially applied migration"
    );

    query("DELETE FROM public._sqlx_migrations WHERE version = $1")
        .bind(NEWER_VERSION)
        .execute(&pool)
        .await?;
    query("UPDATE public._sqlx_migrations SET checksum = ''::bytea")
        .execute(&pool)
        .await?;
    let output = migrate(&pool);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        migration_event(&output, "migration_failed", "ERROR")["reason"],
        "database migration checksum does not match"
    );
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn readiness_has_a_deadline_and_recovers_after_a_database_lock(
    pool: PgPool,
) -> sqlx::Result<()> {
    apply(&pool);
    let mut transaction = pool.begin().await?;
    query("LOCK TABLE public._sqlx_migrations IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *transaction)
        .await?;
    tokio::time::timeout(Duration::from_secs(4), unready(&pool))
        .await
        .expect("readiness returns within its deadline");
    probe(internal(&pool), "/healthz", StatusCode::OK, "ok\n").await;
    transaction.rollback().await?;
    ready(&pool).await;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn runtime_probe_needs_only_the_readiness_columns(pool: PgPool) -> sqlx::Result<()> {
    apply(&pool);
    query(
        "DO $$ BEGIN
            CREATE ROLE sw013_probe_fixture NOLOGIN;
        EXCEPTION WHEN duplicate_object THEN
            NULL;
        END $$",
    )
    .execute(&pool)
    .await?;
    let probe_pool = PgPoolOptions::new()
        .after_connect(|connection, _| {
            Box::pin(async move {
                query("SET ROLE sw013_probe_fixture")
                    .execute(connection)
                    .await?;
                Ok(())
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await?;

    unready(&probe_pool).await;
    query("GRANT USAGE ON SCHEMA public TO sw013_probe_fixture")
        .execute(&pool)
        .await?;
    query("GRANT SELECT (version, success) ON public._sqlx_migrations TO sw013_probe_fixture")
        .execute(&pool)
        .await?;
    ready(&probe_pool).await;
    assert!(
        query("UPDATE public._sqlx_migrations SET success = false")
            .execute(&probe_pool)
            .await
            .is_err()
    );
    probe_pool.close().await;
    query("DROP OWNED BY sw013_probe_fixture")
        .execute(&pool)
        .await?;
    query("DROP ROLE sw013_probe_fixture")
        .execute(&pool)
        .await?;
    Ok(())
}

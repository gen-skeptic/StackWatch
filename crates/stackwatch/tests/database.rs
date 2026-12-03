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
use sqlx::{ConnectOptions, PgPool, SqlSafeStr, query, query_scalar, raw_sql};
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
async fn schema_baseline_limits_each_database_login(pool: PgPool) -> sqlx::Result<()> {
    // SQLx creates the scratch database as the test administrator. Mirror CNPG ownership.
    raw_sql(
        "DO $$ BEGIN
            EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database());
        END $$",
    )
    .execute(&pool)
    .await?;

    let migrator = login(&pool, "sw_migrator").await?;
    let is_migration_owner: bool = query_scalar(
        "SELECT rolbypassrls AND NOT (rolsuper OR rolcreatedb OR rolcreaterole)
         FROM pg_catalog.pg_roles WHERE rolname = session_user",
    )
    .fetch_one(&migrator)
    .await?;
    assert!(is_migration_owner);
    apply(&migrator);
    apply(&migrator);

    let owned_schemas: Vec<String> = query_scalar(
        "SELECT nspname::text FROM pg_catalog.pg_namespace
         WHERE pg_catalog.pg_get_userbyid(nspowner) = 'sw_migrator'
         ORDER BY nspname",
    )
    .fetch_all(&migrator)
    .await?;
    assert_eq!(
        owned_schemas,
        ["agents", "app", "catalog", "ops", "sessions"]
    );
    let ledger_owner: String = query_scalar(
        "SELECT pg_catalog.pg_get_userbyid(relowner)::text FROM pg_catalog.pg_class
         WHERE oid = 'public._sqlx_migrations'::regclass",
    )
    .fetch_one(&migrator)
    .await?;
    assert_eq!(ledger_owner, "sw_migrator");

    // Future objects get no blanket grants, even where a role has schema usage.
    raw_sql(
        "CREATE TABLE public.sw020_fixture (id integer);
         CREATE FUNCTION public.sw020_fixture() RETURNS integer LANGUAGE sql AS 'SELECT 1';",
    )
    .execute(&migrator)
    .await?;

    for (role, expected_schemas) in [
        (
            "sw_web",
            &["app", "catalog", "ops", "public", "sessions"][..],
        ),
        ("sw_worker", &["app", "catalog", "ops", "public"][..]),
        ("sw_agents", &["agents", "public"][..]),
        ("sw_orphan", &[][..]),
    ] {
        let runtime = login(&pool, role).await?;
        let actual_schemas: Vec<String> = query_scalar(
            "SELECT nspname::text FROM pg_catalog.pg_namespace
             WHERE nspname IN ('agents', 'app', 'catalog', 'ops', 'public', 'sessions')
             AND pg_catalog.has_schema_privilege(oid, 'USAGE')
             ORDER BY nspname",
        )
        .fetch_all(&runtime)
        .await?;
        assert_eq!(actual_schemas, expected_schemas, "{role}");

        assert_denied(&runtime, "CREATE TEMP TABLE sw020_temp (id integer)").await;
        assert_denied(&runtime, "CREATE SCHEMA sw020_schema").await;
        for schema in expected_schemas {
            let can_create: bool = query_scalar("SELECT has_schema_privilege($1, 'CREATE')")
                .bind(schema)
                .fetch_one(&runtime)
                .await?;
            assert!(!can_create, "{role} can create objects in {schema}");
        }
        if role == "sw_orphan" {
            unready(&runtime).await;
            assert_denied(
                &runtime,
                "SELECT version, success FROM public._sqlx_migrations",
            )
            .await;
        } else {
            ready(&runtime).await;
            let readable_columns: Vec<String> = query_scalar(
                "SELECT attname::text FROM pg_catalog.pg_attribute
                 WHERE attrelid = 'public._sqlx_migrations'::regclass
                 AND attnum > 0 AND NOT attisdropped
                 AND pg_catalog.has_column_privilege(attrelid, attnum, 'SELECT')
                 ORDER BY attname",
            )
            .fetch_all(&runtime)
            .await?;
            assert_eq!(readable_columns, ["success", "version"], "{role}");
            assert_denied(
                &runtime,
                "UPDATE public._sqlx_migrations SET success = false",
            )
            .await;
            assert_denied(&runtime, "SELECT * FROM public.sw020_fixture").await;
            assert_denied(&runtime, "INSERT INTO public.sw020_fixture VALUES (1)").await;
            assert_denied(&runtime, "SELECT public.sw020_fixture()").await;
        }
        runtime.close().await;
    }
    migrator.close().await;
    Ok(())
}

async fn login(pool: &PgPool, role: &str) -> sqlx::Result<PgPool> {
    let seed = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD")
        .expect("set STACKWATCH_TEST_ROLE_PASSWORD when bootstrapping the disposable database");
    let options = (*pool.connect_options())
        .clone()
        .username(role)
        .password(&format!("{seed}-{role}"));
    let runtime = PgPoolOptions::new().connect_with(options).await?;
    let identity: (String, String) =
        sqlx::query_as("SELECT session_user::text, current_user::text")
            .fetch_one(&runtime)
            .await?;
    assert_eq!(identity, (role.into(), role.into()));
    Ok(runtime)
}

async fn assert_denied(pool: &PgPool, sql: &'static str) {
    let error = query(sql).execute(pool).await.expect_err(sql);
    let code = error.as_database_error().and_then(|error| error.code());
    assert_eq!(code.as_deref(), Some("42501"), "{sql}: {error}");
}

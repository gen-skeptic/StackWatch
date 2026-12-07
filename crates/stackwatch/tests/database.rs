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
use stackwatch::database::tenant::{TeamId, UserId, WebTransaction, WorkspaceWrite};
use stackwatch::web::internal::{InternalState, app};
use tokio::sync::Barrier;
use tower::ServiceExt;
use uuid::Uuid;

#[path = "database/delivery.rs"]
mod delivery;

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
    let migrator = login_migrator(&pool).await?;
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
        ("sw_orphan", &["app", "ops"][..]),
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
            assert_denied(&runtime, "SELECT * FROM app.app_user").await;
            assert_denied(&runtime, "SELECT * FROM ops.match_job").await;
            assert_denied(
                &runtime,
                "INSERT INTO ops.job_run (job, started_at, outcome, details)
                 VALUES ('unrelated', now(), 'dry-run', '{}')",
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

const TENANT_QUERIES: [&str; 4] = [
    "SELECT id FROM app.app_user",
    "SELECT id FROM app.team",
    "SELECT team_id FROM app.team_member",
    "SELECT id FROM app.stack",
];

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn tenant_rows_require_transaction_identity_and_team_membership(
    pool: PgPool,
) -> sqlx::Result<()> {
    let migrator = login_migrator(&pool).await?;
    apply(&migrator);
    raw_sql(include_str!("fixtures/tenant_rows.sql"))
        .execute(&migrator)
        .await?;

    let unprotected: Vec<String> = query_scalar(
        "SELECT c.relname::text
         FROM pg_catalog.pg_class AS c
         JOIN pg_catalog.pg_namespace AS n ON c.relnamespace = n.oid
         WHERE n.nspname = 'app' AND c.relkind = 'r'
           AND pg_catalog.has_any_column_privilege('sw_web', c.oid, 'SELECT')
           AND NOT (c.relrowsecurity AND c.relforcerowsecurity)
         ORDER BY c.relname",
    )
    .fetch_all(&migrator)
    .await?;
    assert!(unprotected.is_empty(), "{unprotected:?}");

    let web = login(&pool, "sw_web").await?;
    let user_a = UserId(Uuid::from_u128(1));
    let user_b = UserId(Uuid::from_u128(2));
    let team_a = TeamId(Uuid::from_u128(10));
    let team_b = TeamId(Uuid::from_u128(20));
    let stack_a = Uuid::from_u128(100);
    let stack_b = Uuid::from_u128(200);
    let backend: i32 = query_scalar("SELECT pg_catalog.pg_backend_pid()")
        .fetch_one(&web)
        .await?;
    assert_unscoped(&web, backend).await?;

    // Read through the serving login without any repository-side filter.
    for (user, team, stack) in [(user_a, team_a, stack_a), (user_b, team_b, stack_b)] {
        let mut transaction = web.begin().await?;
        query("SELECT pg_catalog.set_config('app.user_id', $1::uuid::text, true)")
            .bind(user.0)
            .execute(&mut *transaction)
            .await?;
        for (sql, expected) in TENANT_QUERIES
            .into_iter()
            .zip([user.0, team.0, team.0, stack])
        {
            let rows: Vec<Uuid> = query_scalar(sql).fetch_all(&mut *transaction).await?;
            assert_eq!(rows, [expected], "{sql}");
        }
        transaction.rollback().await?;
        assert_unscoped(&web, backend).await?;
    }

    let mut transaction = WebTransaction::begin(&web, user_a).await?;
    assert_eq!(
        transaction.stack(team_a, stack_a).await?.unwrap().id,
        stack_a
    );
    assert!(transaction.stack(team_b, stack_a).await?.is_none());
    assert!(transaction.stack(team_b, stack_b).await?.is_none());
    assert!(transaction.stack(team_a, stack_b).await?.is_none());
    let added = transaction.create_stack(team_a, "second stack").await?;
    assert_eq!(added.name, "second stack");
    assert_eq!(added.id.get_version_num(), 4);
    transaction.commit().await?;
    assert_unscoped(&web, backend).await?;

    let mut transaction = WebTransaction::begin(&web, user_b).await?;
    assert!(transaction.stack(team_a, added.id).await?.is_none());
    let error = transaction
        .create_stack(team_a, "other team's stack")
        .await
        .expect_err("creating a stack outside the actor's memberships must fail");
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.code())
            .as_deref(),
        Some("42501")
    );
    drop(transaction);
    assert_unscoped(&web, backend).await?;

    for sql in [
        "INSERT INTO app.app_user (idp_issuer, idp_subject) VALUES ('https://id.test', 'other')",
        "INSERT INTO app.team (name, kind) VALUES ('other', 'shared')",
        "INSERT INTO app.team_member (team_id, user_id, role)
         VALUES ('00000000-0000-0000-0000-00000000000a',
                 '00000000-0000-0000-0000-000000000002', 'owner')",
    ] {
        assert_denied(&web, sql).await;
    }
    for role in ["sw_worker", "sw_agents", "sw_orphan"] {
        let runtime = login(&pool, role).await?;
        for sql in TENANT_QUERIES {
            assert_denied(&runtime, sql).await;
        }
        assert_denied(&runtime, "SELECT app.my_team_ids()").await;
        runtime.close().await;
    }
    web.close().await;
    migrator.close().await;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn personal_workspace_persists_versions_and_isolates_tenants(
    pool: PgPool,
) -> sqlx::Result<()> {
    let migrator = login_migrator(&pool).await?;
    apply(&migrator);
    let web = login(&pool, "sw_web").await?;
    let create_user = "SELECT app.upsert_login('https://workspace.test', $1)";
    let owner = UserId(
        query_scalar(create_user)
            .bind("owner")
            .fetch_one(&web)
            .await?,
    );
    let visitor = UserId(
        query_scalar(create_user)
            .bind("visitor")
            .fetch_one(&web)
            .await?,
    );

    let mut transaction = WebTransaction::begin(&web, owner).await?;
    let team = transaction.personal_team(owner).await?.unwrap();
    assert!(transaction.personal_team(visitor).await?.is_none());
    assert!(transaction.personal_stacks(team).await?.is_empty());
    let WorkspaceWrite::Saved(stack) = transaction.create_personal_stack(team, "Laptop").await?
    else {
        panic!("expected new personal stack");
    };
    assert!(transaction.stack_items(stack.id).await?.is_empty());
    for version in ["1.2.0", "2.0.0"] {
        let WorkspaceWrite::Saved(item) = transaction
            .add_stack_item(stack.id, "Example Tool", "example tool", version)
            .await?
        else {
            panic!("expected new software version");
        };
        assert_eq!(item.raw_name, "Example Tool");
        assert_eq!(item.version_spec, version);
    }
    assert_eq!(
        transaction
            .add_stack_item(stack.id, "EXAMPLE TOOL", "example tool", "1.2.0")
            .await?,
        WorkspaceWrite::AlreadyExists
    );
    transaction.commit().await?;

    // A new request sees persisted data only for its own transaction identity.
    let mut transaction = WebTransaction::begin(&web, owner).await?;
    let versions = transaction.stack_items(stack.id).await?;
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].version_spec, "1.2.0");
    assert_eq!(versions[1].version_spec, "2.0.0");
    assert_eq!(
        transaction.personal_stacks(team).await?.as_slice(),
        std::slice::from_ref(&stack)
    );
    transaction.commit().await?;

    let mut transaction = WebTransaction::begin(&web, visitor).await?;
    let other_team = transaction.personal_team(visitor).await?.unwrap();
    assert!(transaction.personal_stacks(other_team).await?.is_empty());
    assert!(transaction.stack_items(stack.id).await?.is_empty());
    transaction.commit().await?;

    let mut direct = web.begin().await?;
    query("SELECT pg_catalog.set_config('app.user_id', $1::uuid::text, true)")
        .bind(visitor.0)
        .execute(&mut *direct)
        .await?;
    let visible: i64 = query_scalar("SELECT count(*) FROM app.stack_item")
        .fetch_one(&mut *direct)
        .await?;
    assert_eq!(visible, 0);
    assert_eq!(
        query("UPDATE app.stack_item SET version_spec = '3.0'")
            .execute(&mut *direct)
            .await?
            .rows_affected(),
        0
    );
    let denied = query(
        "INSERT INTO app.stack_item (stack_id, raw_name, item_key, version_spec)
         VALUES ($1, 'Other entry', 'other entry', '1.0')",
    )
    .bind(stack.id)
    .execute(&mut *direct)
    .await
    .expect_err("database RLS must reject cross-tenant writes independently of the handler");
    assert_eq!(
        denied
            .as_database_error()
            .and_then(|error| error.code())
            .as_deref(),
        Some("42501")
    );
    direct.rollback().await?;

    let unscoped: i64 = query_scalar("SELECT count(*) FROM app.stack_item")
        .fetch_one(&web)
        .await?;
    assert_eq!(unscoped, 0);
    assert_eq!(
        query("UPDATE app.stack_item SET version_spec = '3.0'")
            .execute(&web)
            .await?
            .rows_affected(),
        0
    );
    assert_denied(&web, "DELETE FROM app.stack_item").await;
    for role in ["sw_agents", "sw_orphan"] {
        let runtime = login(&pool, role).await?;
        assert_denied(&runtime, "SELECT id FROM app.stack_item").await;
        runtime.close().await;
    }
    web.close().await;
    migrator.close().await;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn personal_workspace_serializes_concurrent_quota_checks(pool: PgPool) -> sqlx::Result<()> {
    let migrator = login_migrator(&pool).await?;
    apply(&migrator);
    let web = login_with_connections(&pool, "sw_web", 2).await?;
    let owner = UserId(
        query_scalar("SELECT app.upsert_login('https://workspace.test', 'concurrent-owner')")
            .fetch_one(&web)
            .await?,
    );
    let mut transaction = WebTransaction::begin(&web, owner).await?;
    let team = transaction.personal_team(owner).await?.unwrap();
    transaction.commit().await?;

    let stack_barrier = Barrier::new(2);
    let create = |name: &'static str| {
        let web = &web;
        let barrier = &stack_barrier;
        async move {
            let mut transaction = WebTransaction::begin(web, owner).await?;
            barrier.wait().await;
            let result = transaction.create_personal_stack(team, name).await?;
            transaction.commit().await?;
            Ok::<_, sqlx::Error>(result)
        }
    };
    let (left, right) = tokio::join!(create("Laptop"), create("Home server"));
    let stack = match (left?, right?) {
        (WorkspaceWrite::Saved(stack), WorkspaceWrite::LimitReached)
        | (WorkspaceWrite::LimitReached, WorkspaceWrite::Saved(stack)) => stack,
        others => panic!("expected one new stack and one quota refusal, got {others:?}"),
    };
    let stack_id = stack.id;

    let mut transaction = WebTransaction::begin(&web, owner).await?;
    // Retain stacks made through the earlier helper, while enforcing one
    // account-wide item budget even when those stacks both receive writes.
    let existing = transaction.create_stack(team, "Existing stack").await?;
    for number in 1..=48 {
        assert!(matches!(
            transaction
                .add_stack_item(
                    stack_id,
                    "Example Tool",
                    "example tool",
                    &format!("{number}.0")
                )
                .await?,
            WorkspaceWrite::Saved(_)
        ));
    }
    assert!(matches!(
        transaction
            .add_stack_item(existing.id, "Example Tool", "example tool", "1.0")
            .await?,
        WorkspaceWrite::Saved(_)
    ));
    transaction.commit().await?;

    let item_barrier = Barrier::new(2);
    let add = |stack_id, version: &'static str| {
        let web = &web;
        let barrier = &item_barrier;
        async move {
            let mut transaction = WebTransaction::begin(web, owner).await?;
            barrier.wait().await;
            let result = transaction
                .add_stack_item(stack_id, "Example Tool", "example tool", version)
                .await?;
            transaction.commit().await?;
            Ok::<_, sqlx::Error>(result)
        }
    };
    let (left, right) = tokio::join!(add(stack_id, "50.0"), add(existing.id, "51.0"));
    assert!(matches!(
        (left?, right?),
        (WorkspaceWrite::Saved(_), WorkspaceWrite::LimitReached)
            | (WorkspaceWrite::LimitReached, WorkspaceWrite::Saved(_))
    ));
    let mut transaction = WebTransaction::begin(&web, owner).await?;
    let stacks = transaction.personal_stacks(team).await?;
    assert_eq!(stacks.len(), 2);
    assert!(stacks.contains(&stack));
    assert!(stacks.contains(&existing));
    let first_stack_count = transaction.stack_items(stack_id).await?.len();
    let second_stack_count = transaction.stack_items(existing.id).await?.len();
    assert_eq!(first_stack_count + second_stack_count, 50);
    transaction.commit().await?;
    web.close().await;
    migrator.close().await;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn personal_item_migration_preserves_existing_stacks(pool: PgPool) -> sqlx::Result<()> {
    let migrator = login_migrator(&pool).await?;
    let mut current = sqlx::migrate!("../../migrations");
    current.dangerous_set_table_name("public._sqlx_migrations");
    let mut previous = Migrator::with_migrations(
        current
            .iter()
            .filter(|migration| migration.version < 6)
            .cloned()
            .collect(),
    );
    previous.dangerous_set_table_name("public._sqlx_migrations");
    previous.run(&migrator).await.unwrap();
    let web = login(&pool, "sw_web").await?;
    let owner = UserId(
        query_scalar("SELECT app.upsert_login('https://workspace.test', 'existing-owner')")
            .fetch_one(&web)
            .await?,
    );
    let mut transaction = WebTransaction::begin(&web, owner).await?;
    let team = transaction.personal_team(owner).await?.unwrap();
    let original = transaction.create_stack(team, "Existing stack").await?;
    transaction.commit().await?;

    apply(&migrator);
    let mut transaction = WebTransaction::begin(&web, owner).await?;
    assert_eq!(
        transaction.stack(team, original.id).await?.as_ref(),
        Some(&original)
    );
    assert!(transaction.stack_items(original.id).await?.is_empty());
    assert!(matches!(
        transaction
            .add_stack_item(original.id, "Example", "example", "1.0")
            .await?,
        WorkspaceWrite::Saved(_),
    ));
    transaction.commit().await?;

    // Application rollback runs the previous image's forward migrator, leaving
    // successful later migrations and their data in place.
    previous.set_ignore_missing(true);
    previous.run(&migrator).await.unwrap();
    let mut transaction = WebTransaction::begin(&web, owner).await?;
    assert_eq!(
        transaction.stack_items(original.id).await?[0].version_spec,
        "1.0"
    );
    transaction.commit().await?;

    // Exercise the down file only on this disposable database.
    current.undo(&migrator, 5).await.unwrap();
    let exists: bool = query_scalar("SELECT to_regclass('app.stack_item') IS NOT NULL")
        .fetch_one(&migrator)
        .await?;
    assert!(!exists);
    let mut transaction = WebTransaction::begin(&web, owner).await?;
    assert_eq!(transaction.stack(team, original.id).await?, Some(original));
    transaction.commit().await?;
    web.close().await;
    migrator.close().await;
    Ok(())
}

async fn assert_unscoped(pool: &PgPool, backend: i32) -> sqlx::Result<()> {
    let state: (i32, Option<String>) = sqlx::query_as(
        "SELECT pg_catalog.pg_backend_pid(),
                NULLIF(pg_catalog.current_setting('app.user_id', true), '')",
    )
    .fetch_one(pool)
    .await?;
    assert_eq!(state, (backend, None));
    for sql in TENANT_QUERIES {
        let rows: Vec<Uuid> = query_scalar(sql).fetch_all(pool).await?;
        assert!(rows.is_empty(), "{sql}");
    }
    Ok(())
}

async fn login_migrator(pool: &PgPool) -> sqlx::Result<PgPool> {
    // SQLx creates the scratch database as the test administrator. Mirror CNPG ownership.
    raw_sql(
        "DO $$ BEGIN
            EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database());
        END $$",
    )
    .execute(pool)
    .await?;
    login(pool, "sw_migrator").await
}

async fn login(pool: &PgPool, role: &str) -> sqlx::Result<PgPool> {
    login_with_connections(pool, role, 1).await
}

async fn login_with_connections(
    pool: &PgPool,
    role: &str,
    connections: u32,
) -> sqlx::Result<PgPool> {
    let seed = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD")
        .expect("set STACKWATCH_TEST_ROLE_PASSWORD when bootstrapping the disposable database");
    let options = (*pool.connect_options())
        .clone()
        .username(role)
        .password(&format!("{seed}-{role}"));
    let runtime = PgPoolOptions::new()
        .max_connections(connections)
        .connect_with(options)
        .await?;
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

#[path = "database/account.rs"]
mod account;

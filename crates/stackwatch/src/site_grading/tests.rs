use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, Uri, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tokio::sync::Notify;

use super::*;
use crate::database::tenant::{UserId, WebTransaction};

#[test]
fn only_registrable_public_dns_names_are_accepted() {
    assert_eq!(hostname("WWW.Example.COM."), Some("www.example.com".into()));
    for rejected in [
        "localhost",
        "com",
        "co.uk",
        "foo.internal",
        "127.0.0.1",
        "[::1]",
        "a.com:443",
        "a.com/#x",
        "a..com",
    ] {
        assert!(hostname(rejected).is_none(), "{rejected}");
    }
    for rejected in [
        "127.0.0.1",
        "10.12.13.14",
        "100.64.1.1",
        "169.254.1.1",
        "::ffff:10.0.0.1",
        "fc00::1",
        "2002:a00::1",
    ] {
        assert!(!global(rejected.parse().unwrap()));
    }
    assert!(global("1.1.1.1".parse().unwrap()));
    assert!(global("2606:4700:4700::1111".parse().unwrap()));
}

#[test]
fn addresses_follow_the_requested_name_only() {
    let answers = serde_json::from_value::<Vec<Answer>>(json!([
        {"name": "www.example.com.", "type": 5, "data": "cdn.example.net."},
        {"name": "cdn.example.net.", "type": 1, "data": "1.1.1.1"},
        {"name": "unrelated.example.net.", "type": 1, "data": "2.2.2.2"},
    ]))
    .unwrap();
    assert_eq!(
        answers_for_host(&answers, "www.example.com", 1),
        Ok(vec!["1.1.1.1"])
    );
    assert_eq!(
        answers_for_host(&answers, "missing.example.com", 1),
        Ok(Vec::new())
    );
    let looped = serde_json::from_value::<Vec<Answer>>(json!([
        {"name": "www.example.com.", "type": 5, "data": "cdn.example.net."},
        {"name": "cdn.example.net.", "type": 5, "data": "WWW.EXAMPLE.COM."},
    ]))
    .unwrap();
    assert!(answers_for_host(&looped, "www.example.com", 1).is_err());
}

#[derive(Clone)]
struct Fixture {
    token: Uuid,
    mode: Arc<AtomicU8>,
    scans: Arc<AtomicUsize>,
    scan_started: Arc<Notify>,
    scan_resume: Arc<Notify>,
}

fn json_reply(value: Value) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/json")],
        value.to_string(),
    )
}

async fn dns_fixture(
    State(state): State<Fixture>,
    uri: Uri,
    headers: HeaderMap,
) -> impl IntoResponse {
    assert_eq!(headers["accept"], "application/dns-json");
    let arguments: std::collections::HashMap<_, _> =
        url::form_urlencoded::parse(uri.query().unwrap().as_bytes()).collect();
    let mode = state.mode.load(Ordering::Relaxed);
    let name = &arguments["name"];
    let answer = match &*arguments["type"] {
        "TXT" if mode == 0 => json!([]),
        "TXT" => {
            assert_eq!(name, "_stackwatch-verify.www.example.com");
            let record_name = if mode == 7 {
                "_stackwatch-verify.example.com.".to_owned()
            } else {
                format!("{name}.")
            };
            let token = if mode == 6 { Uuid::nil() } else { state.token };
            json!([{"name": record_name, "type": 16, "data": format!("\"stackwatch={token}\"")}])
        }
        "A" => {
            assert_eq!(name, "www.example.com");
            json!([
                {"name": format!("{name}."), "type": 5, "data": "cdn.example.net."},
                {"name": "cdn.example.net.", "type": 1, "data": "1.1.1.1"},
            ])
        }
        "AAAA" if mode == 1 => {
            json!([{"name": format!("{name}."), "type": 28, "data": "fd00::1"}])
        }
        "AAAA" => json!([]),
        _ => panic!("unexpected DNS query"),
    };
    json_reply(json!({"Status": 0, "TC": mode == 3, "Answer": answer}))
}

async fn observatory_fixture(State(state): State<Fixture>, uri: Uri) -> impl IntoResponse {
    assert_eq!(uri.query(), Some("host=www.example.com"));
    state.scans.fetch_add(1, Ordering::Relaxed);
    let mode = state.mode.load(Ordering::Relaxed);
    if mode == 5 {
        state.scan_started.notify_one();
        state.scan_resume.notified().await;
    }
    let mut grade = json!({
        "algorithm_version": 6, "grade": "A+", "score": 105, "tests_passed": 12,
        "tests_failed": 0, "error": null,
        "details_url": "https://developer.mozilla.org/en-US/observatory/analyze?host=www.example.com",
    });
    if mode == 4 {
        grade["details_url"] = json!("https://external.example.net/");
    }
    json_reply(grade)
}

async fn fixture_role(admin: &PgPool, role: &str) -> sqlx::Result<PgPool> {
    let secret = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD").unwrap();
    PgPoolOptions::new()
        .connect_with(
            admin
                .connect_options()
                .as_ref()
                .clone()
                .username(role)
                .password(&format!("{secret}-{role}")),
        )
        .await
}

async fn queue_site(worker: &PgPool, id: Uuid) -> sqlx::Result<()> {
    query("UPDATE app.site SET next_scan_at=pg_catalog.now(),state='queued' WHERE id=$1")
        .bind(id)
        .execute(worker)
        .await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn site_worker_requires_dns_ownership_and_keeps_private_results(
    admin: PgPool,
) -> sqlx::Result<()> {
    query("DO $$ BEGIN EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database()); END $$")
        .execute(&admin).await?;
    let migrator = fixture_role(&admin, "sw_migrator").await?;
    let mut migrations = sqlx::migrate!("../../migrations");
    migrations.dangerous_set_table_name("public._sqlx_migrations");
    migrations.run(&migrator).await?;
    migrator.close().await;
    let web = fixture_role(&admin, "sw_web").await?;
    let worker = fixture_role(&admin, "sw_worker").await?;
    let user = "SELECT app.upsert_login('https://identity.example.test',$1)";
    let owner = UserId(
        query_scalar(user)
            .bind("site-owner")
            .fetch_one(&web)
            .await?,
    );
    let other = UserId(
        query_scalar(user)
            .bind("site-other")
            .fetch_one(&web)
            .await?,
    );

    let mut tx = WebTransaction::begin(&web, owner).await?;
    let team = tx.personal_team(owner).await?.unwrap();
    let stack = tx.create_stack(team, "Site checks").await?.id;
    tx.commit().await?;
    let insert = "INSERT INTO app.site (stack_id, hostname) VALUES ($1, 'www.example.com') RETURNING id, verify_token";
    let mut tx = WebTransaction::begin(&web, owner).await?;
    let refused = query_as::<_, (Uuid, Uuid)>(insert)
        .bind(stack)
        .fetch_one(tx.connection())
        .await;
    assert!(
        refused
            .unwrap_err()
            .as_database_error()
            .is_some_and(|e| e.code().as_deref() == Some("42501"))
    );
    drop(tx);
    query(
        "INSERT INTO app.email_address(user_id,address,verified_at)
           VALUES ($1,'fixture@example.com',pg_catalog.now())",
    )
    .bind(owner.0)
    .execute(&admin)
    .await?;
    let mut tx = WebTransaction::begin(&web, owner).await?;
    let (site, token): (Uuid, Uuid) = query_as(insert)
        .bind(stack)
        .fetch_one(tx.connection())
        .await?;
    query("UPDATE app.site SET next_scan_at=pg_catalog.now(),state='queued' WHERE id=$1")
        .bind(site)
        .execute(tx.connection())
        .await?;
    tx.commit().await?;

    let state = Fixture {
        token,
        mode: Arc::default(),
        scans: Arc::default(),
        scan_started: Arc::default(),
        scan_resume: Arc::default(),
    };
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let dns = format!("{origin}/dns-query");
    let observatory = format!("{origin}/api/v2/scan");
    let endpoints = Endpoints {
        dns: &dns,
        observatory: &observatory,
    };
    let routes = Router::new()
        .route("/dns-query", get(dns_fixture))
        .route("/api/v2/scan", post(observatory_fixture))
        .with_state(state.clone());
    let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
    let client = http_client().unwrap();
    let site_state = "SELECT state FROM app.site WHERE id=$1";

    for mode in [0, 1, 3, 6, 7] {
        state.mode.store(mode, Ordering::Relaxed);
        queue_site(&worker, site).await?;
        let outcome = run_one(&worker, &client, &endpoints).await;
        assert_eq!(outcome.is_err(), mode == 3);
        assert_eq!(
            query_scalar::<_, String>(site_state)
                .bind(site)
                .fetch_one(&worker)
                .await?,
            "pending"
        );
        assert_eq!(state.scans.load(Ordering::Relaxed), 0);
    }

    state.mode.store(2, Ordering::Relaxed);
    queue_site(&worker, site).await?;
    let mut lock = worker.acquire().await?;
    query("SELECT pg_catalog.pg_advisory_lock(731296105161914)")
        .execute(&mut *lock)
        .await?;
    run_one(&worker, &client, &endpoints).await.unwrap();
    assert_eq!(state.scans.load(Ordering::Relaxed), 0);
    query("SELECT pg_catalog.pg_advisory_unlock(731296105161914)")
        .execute(&mut *lock)
        .await?;
    drop(lock);
    run_one(&worker, &client, &endpoints).await.unwrap();
    assert_eq!(
        query_scalar::<_, String>(site_state)
            .bind(site)
            .fetch_one(&worker)
            .await?,
        "ready"
    );

    queue_site(&worker, site).await?;
    run_one(&worker, &client, &endpoints).await.unwrap();
    assert_eq!(state.scans.load(Ordering::Relaxed), 1);
    query("UPDATE ops.site_scan_limit SET reserved_at=pg_catalog.now()-interval '2 minutes'")
        .execute(&worker)
        .await?;
    state.mode.store(4, Ordering::Relaxed);
    queue_site(&worker, site).await?;
    assert!(run_one(&worker, &client, &endpoints).await.is_err());
    assert_eq!(
        query_scalar::<_, String>(site_state)
            .bind(site)
            .fetch_one(&worker)
            .await?,
        "failed"
    );

    state.mode.store(0, Ordering::Relaxed);
    queue_site(&worker, site).await?;
    run_one(&worker, &client, &endpoints).await.unwrap();
    assert_eq!(
        query_scalar::<_, String>(site_state)
            .bind(site)
            .fetch_one(&worker)
            .await?,
        "lapsed"
    );
    assert_eq!(state.scans.load(Ordering::Relaxed), 2);
    let scan = "SELECT grade,score,algorithm_version FROM app.site_scan WHERE site_id=$1";
    let mut tx = WebTransaction::begin(&web, owner).await?;
    let scans: Vec<(String, i32, i16)> =
        query_as(scan).bind(site).fetch_all(tx.connection()).await?;
    assert_eq!(scans, [("A+".to_owned(), 105, 6)]);
    tx.commit().await?;
    let mut tx = WebTransaction::begin(&web, other).await?;
    assert_eq!(
        query_scalar::<_, String>(site_state)
            .bind(site)
            .fetch_optional(tx.connection())
            .await?,
        None
    );
    assert!(
        query_as::<_, (String, i32, i16)>(scan)
            .bind(site)
            .fetch_optional(tx.connection())
            .await?
            .is_none()
    );
    let changed =
        query("UPDATE app.site SET next_scan_at=pg_catalog.now(),state='queued' WHERE id=$1")
            .bind(site)
            .execute(tx.connection())
            .await?;
    assert_eq!(changed.rows_affected(), 0);
    tx.commit().await?;

    query("UPDATE ops.site_scan_limit SET reserved_at=pg_catalog.now()-interval '2 minutes'")
        .execute(&worker)
        .await?;
    query("DELETE FROM app.email_address WHERE user_id=$1")
        .bind(owner.0)
        .execute(&admin)
        .await?;
    state.mode.store(5, Ordering::Relaxed);
    queue_site(&worker, site).await?;
    let remove_during_scan = async {
        tokio::time::timeout(Duration::from_secs(10), state.scan_started.notified())
            .await
            .expect("scan reached Observatory fixture");
        let mut tx = WebTransaction::begin(&web, owner).await?;
        let deleted = query("DELETE FROM app.site WHERE id=$1")
            .bind(site)
            .execute(tx.connection())
            .await?;
        tx.commit().await?;
        state.scan_resume.notify_one();
        Ok::<_, sqlx::Error>(deleted.rows_affected())
    };
    let (outcome, deleted) =
        tokio::join!(run_one(&worker, &client, &endpoints), remove_during_scan);
    assert_eq!(deleted?, 1);
    assert!(outcome.is_ok());
    assert_eq!(state.scans.load(Ordering::Relaxed), 3);
    assert!(
        query_scalar::<_, String>(site_state)
            .bind(site)
            .fetch_optional(&worker)
            .await?
            .is_none()
    );
    assert!(
        query_as::<_, (String, i32, i16)>(scan)
            .bind(site)
            .fetch_optional(&worker)
            .await?
            .is_none()
    );
    server.abort();
    web.close().await;
    worker.close().await;
    Ok(())
}

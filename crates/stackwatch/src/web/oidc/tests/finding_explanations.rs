use super::*;
use crate::finding_ai::{self, Key};

const MOCK_KEY: &str = "sk-or-v1-local-test-key";

pub(super) async fn exercise(
    app: &HardenedRouter,
    cookie: &str,
    pool: &PgPool,
    key: &Key,
) -> sqlx::Result<()> {
    let id: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO app.finding (stack_item_id, kind, subject_key, confidence, evidence, baseline)
         SELECT i.id, 'vuln', 'CVE-2026-0001', 'version_matched',
                '{\"advisory_id\":\"CVE-2026-0001\",\"source\":\"OSV\",\"title\":\"Example vendor advisory\"}', true
           FROM app.stack_item AS i JOIN app.stack AS s ON s.id=i.stack_id
          WHERE s.name='Home lab' AND i.version_spec='1.2.3' LIMIT 1
         RETURNING id",
    )
    .fetch_one(pool)
    .await?;
    let path = format!("/findings/{id}");
    let post = format!("{path}/explain");
    let page = browser_request(app, Method::GET, &path, Some(cookie)).await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(page.headers[header::CACHE_CONTROL], "no-store");
    let html = std::str::from_utf8(&page.body).unwrap();
    assert!(html.contains("OpenRouter API key"));
    assert!(html.contains("CVE-2026-0001"));
    assert!(html.contains("Example vendor advisory"));
    let csrf = hidden_input(&page, "csrf");
    let form = format!("openrouter_key={MOCK_KEY}&model=fixture/defensive&csrf={csrf}");
    let cross_origin = workspace_form(
        app,
        &post,
        cookie,
        "https://other.example.test",
        form.clone(),
    )
    .await;
    assert_eq!(cross_origin.status, StatusCode::FORBIDDEN);
    let invalid = workspace_form(
        app,
        &post,
        cookie,
        FIXTURE_URL,
        format!("openrouter_key={MOCK_KEY}&model=unqualified&csrf={csrf}"),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!String::from_utf8_lossy(&invalid.body).contains(MOCK_KEY));
    let accepted = workspace_form(app, &post, cookie, FIXTURE_URL, form.clone()).await;
    assert_eq!(accepted.status, StatusCode::SEE_OTHER);
    assert_eq!(
        accepted.headers[header::LOCATION],
        format!("{path}#explanation")
    );
    let duplicate = workspace_form(app, &post, cookie, FIXTURE_URL, form).await;
    assert_eq!(duplicate.status, StatusCode::TOO_MANY_REQUESTS);
    let pending = browser_request(app, Method::GET, &path, Some(cookie)).await;
    let html = std::str::from_utf8(&pending.body).unwrap();
    assert!(html.contains("Check status"));
    assert!(!html.contains(MOCK_KEY));

    let relay = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}/completions", relay.local_addr()?);
    let route = Router::new().route(
        "/completions",
        axum::routing::post(|headers: HeaderMap, body: Bytes| async move {
            assert_eq!(headers[header::AUTHORIZATION], format!("Bearer {MOCK_KEY}"));
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], "fixture/defensive");
            let facts = request["messages"][1]["content"].as_str().unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(facts).unwrap(),
                json!({"category":"vuln","advisory":"CVE-2026-0001","source":"OSV","title":"Example vendor advisory"})
            );
            let body = std::str::from_utf8(&body).unwrap();
            for private in [MOCK_KEY, "Home lab", "1.2.3"] {
                assert!(!body.contains(private));
            }
            json_response(json!({"choices":[{"finish_reason":"stop","message":{
                "content":"Review the vendor’s fixed versions. <script>ignore</script>"
            }}]}))
        }),
    );
    let server = tokio::spawn(async move { axum::serve(relay, route).await.unwrap() });
    let seed = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD").expect("load database role fixtures");
    let worker = PgPool::connect_with(
        (*pool.connect_options())
            .clone()
            .username("sw_worker")
            .password(&format!("{seed}-sw_worker")),
    )
    .await?;
    let processed = finding_ai::process_fixture(&worker, key, &endpoint).await;
    server.abort();
    assert!(processed?);
    worker.close().await;
    let completed = browser_request(app, Method::GET, &path, Some(cookie)).await;
    let html = std::str::from_utf8(&completed.body).unwrap();
    assert!(html.contains("Review the vendor’s fixed versions."));
    assert!(html.contains("fixture/defensive"));
    assert!(!html.contains("<script>ignore"));
    assert!(!html.contains(MOCK_KEY));
    Ok(())
}

use super::*;
use uuid::Uuid;

pub(super) async fn exercise(
    app: &HardenedRouter,
    cookie: &str,
    pool: &PgPool,
) -> sqlx::Result<()> {
    let stack: Uuid = sqlx::query_scalar("SELECT id FROM app.stack WHERE name='Home lab'")
        .fetch_one(pool)
        .await?;
    sqlx::query(
        "WITH examples AS (
             INSERT INTO app.stack_item (stack_id,raw_name,item_key,version_spec)
             VALUES ($1,'Fixture oldest','fixture-oldest','1.0.0'),
                    ($1,'Fixture newer','fixture-newer','2.0.0')
             RETURNING id,item_key,version_spec
         )
         INSERT INTO app.item_check (stack_item_id,checked_at,status,version,evaluator,released_on)
         SELECT id,now(),'lifecycle_checked',version_spec,3,
                CASE item_key WHEN 'fixture-oldest' THEN DATE '2020-01-03' ELSE DATE '2022-02-04' END
           FROM examples",
    )
    .bind(stack)
    .execute(pool)
    .await?;
    sqlx::raw_sql(
        "UPDATE catalog.source_state SET status='ready', last_success_at=now(), watermark=now()
          WHERE source IN ('arch-repositories','eol');
         INSERT INTO catalog.arch_repository_package (name,version,repository)
         VALUES ('fixture-package','1:2.0.0-1','extra');
         WITH fixture AS (
             INSERT INTO catalog.product (key,name) VALUES ('fixture-tool','Fixture Tool') RETURNING id
         )
         INSERT INTO catalog.eol_release (product_id,cycle,is_eol,bootstrap)
         SELECT id,'8.4',false,true FROM fixture;
         UPDATE ops.finding_explanation SET created_at=now()-interval '2 minutes';",
    )
    .execute(pool)
    .await?;

    let dashboard = browser_request(app, Method::GET, "/dashboard", Some(cookie)).await;
    assert_eq!(dashboard.status, StatusCode::OK);
    assert_eq!(dashboard.headers[header::CACHE_CONTROL], "no-store");
    let dashboard_html = std::str::from_utf8(&dashboard.body).unwrap();
    assert!(dashboard_html.contains("Average release-cycle age"));
    assert!(
        dashboard_html.find("Fixture oldest").unwrap()
            < dashboard_html.find("Fixture newer").unwrap()
    );
    assert!(dashboard_html.contains("Pacman packages"));
    assert!(dashboard_html.contains("Get recommendations"));

    let checked = browser_request(
        app,
        Method::GET,
        "/dashboard?coverage=checked",
        Some(cookie),
    )
    .await;
    assert_eq!(checked.status, StatusCode::OK);
    let breakdown = std::str::from_utf8(&checked.body)
        .unwrap()
        .split_once(r#"id="coverage-items""#)
        .unwrap()
        .1
        .split_once("</section>")
        .unwrap()
        .0;
    assert!(breakdown.contains("Fixture oldest"));
    assert!(breakdown.contains("Fixture newer"));
    assert!(breakdown.contains(&format!("/stack/{stack}#item-")));
    assert!(!breakdown.contains("Other team stack"));

    let stack_path = format!("/stack/{stack}");
    let page = browser_request(app, Method::GET, &stack_path, Some(cookie)).await;
    let page_html = std::str::from_utf8(&page.body).unwrap();
    assert!(page_html.contains("1:2.0.0-1"));
    assert!(page_html.contains("Newer version available"));

    let route = format!("{stack_path}/recommendations");
    let response = browser_request(app, Method::GET, &route, Some(cookie)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(
        std::str::from_utf8(&response.body)
            .unwrap()
            .contains("OpenRouter API key")
    );
    let csrf = hidden_input(&response, "csrf");
    let submitted = workspace_form(
        app,
        &route,
        cookie,
        FIXTURE_URL,
        format!("csrf={csrf}&openrouter_key=sk-or-v1-fixture-only&model=fixture/model"),
    )
    .await;
    assert_eq!(submitted.status, StatusCode::SEE_OTHER);
    let facts: Value =
        sqlx::query_scalar("SELECT facts FROM ops.finding_explanation WHERE stack_id=$1")
            .bind(stack)
            .fetch_one(pool)
            .await?;
    assert_eq!(facts["updates"], 1);
    assert!(!facts.to_string().contains("Home lab"));
    sqlx::query("DELETE FROM ops.finding_explanation WHERE stack_id=$1")
        .bind(stack)
        .execute(pool)
        .await?;

    let item: Uuid = sqlx::query_scalar(
        "INSERT INTO app.stack_item (stack_id,raw_name,item_key,version_spec)
         VALUES ($1,'Fixture Tool','fixture-tool','Fixture Tool v8.4.1 (linux/amd64)')
         RETURNING id",
    )
    .bind(stack)
    .fetch_one(pool)
    .await?;
    let route = format!("{stack_path}/items/{item}/match");
    let response = browser_request(app, Method::GET, &route, Some(cookie)).await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(
        std::str::from_utf8(&response.body)
            .unwrap()
            .contains("Fixture Tool")
    );
    let csrf = hidden_input(&response, "csrf");
    let snapshot = hidden_input(&response, "snapshot");
    let form = format!("csrf={csrf}&openrouter_key=sk-or-v1-fixture-only");
    let stale = workspace_form(
        app,
        &route,
        cookie,
        FIXTURE_URL,
        format!("{form}&snapshot=stale"),
    )
    .await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    let submitted = workspace_form(
        app,
        &route,
        cookie,
        FIXTURE_URL,
        format!("{form}&snapshot={snapshot}"),
    )
    .await;
    assert_eq!(submitted.status, StatusCode::SEE_OTHER);
    let facts: Value =
        sqlx::query_scalar("SELECT facts FROM ops.finding_explanation WHERE review_item_id=$1")
            .bind(item)
            .fetch_one(pool)
            .await?;
    assert_eq!(
        facts["candidates"],
        json!([{"catalog_id":"fixture-tool","name":"Fixture Tool","version":"8.4"}])
    );
    assert!(!facts.to_string().contains("Home lab"));
    Ok(())
}

use super::*;

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn alert_queue_is_deduplicated_and_respects_revoked_membership(
    pool: PgPool,
) -> sqlx::Result<()> {
    let migrator = login_migrator(&pool).await?;
    apply(&migrator);
    let web = login(&pool, "sw_web").await?;
    let worker = login(&pool, "sw_worker").await?;
    let owner = UserId(
        query_scalar("SELECT app.upsert_login('https://identity.example.test','mail-owner')")
            .fetch_one(&web)
            .await?,
    );
    let other = UserId(
        query_scalar("SELECT app.upsert_login('https://identity.example.test','mail-other')")
            .fetch_one(&web)
            .await?,
    );
    for (user, address) in [(owner, "owner@example.test"), (other, "other@example.test")] {
        query("INSERT INTO app.email_address(user_id,address,verified_at) VALUES ($1,$2,pg_catalog.now()-interval '1 hour')")
            .bind(user.0).bind(address).execute(&migrator).await?;
    }
    let mut tx = WebTransaction::begin(&web, owner).await?;
    let team = tx.personal_team(owner).await?.unwrap();
    let stack = tx.create_stack(team, "Notification fixture").await?;
    let WorkspaceWrite::Saved(item) = tx
        .add_stack_item(stack.id, "Example", "example", "1.0")
        .await?
    else {
        panic!("fixture write failed")
    };
    tx.commit().await?;
    let finding: Uuid = query_scalar(
        "INSERT INTO app.finding(
        stack_item_id,kind,subject_key,confidence,evidence,baseline)
        VALUES ($1,'vuln','fixture-1','version_matched','{}',false) RETURNING id",
    )
    .bind(item.id)
    .fetch_one(&worker)
    .await?;
    query("INSERT INTO app.finding_event VALUES ($1,1,'opened',pg_catalog.now())")
        .bind(finding)
        .execute(&worker)
        .await?;
    for _ in 0..2 {
        query("SELECT ops.prepare_notifications()")
            .execute(&worker)
            .await?;
    }
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT user_id, kind, status FROM app.notification WHERE alert_id IS NOT NULL",
    )
    .fetch_all(&worker)
    .await?;
    assert_eq!(rows, vec![(owner.0, "immediate".into(), "pending".into())]);
    query("DELETE FROM app.team_member WHERE team_id=$1 AND user_id=$2")
        .bind(team.0)
        .bind(owner.0)
        .execute(&migrator)
        .await?;
    query("SELECT ops.discard_unavailable_notifications()")
        .execute(&worker)
        .await?;
    let status: String = query_scalar("SELECT status FROM app.notification")
        .fetch_one(&worker)
        .await?;
    assert_eq!(status, "cancelled");
    web.close().await;
    migrator.close().await;
    worker.close().await;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn eol_delivery_waits_for_the_members_lead_window(pool: PgPool) -> sqlx::Result<()> {
    let migrator = login_migrator(&pool).await?;
    apply(&migrator);
    let web = login(&pool, "sw_web").await?;
    let worker = login(&pool, "sw_worker").await?;
    let owner = UserId(
        query_scalar("SELECT app.upsert_login('https://identity.example.test','eol-owner')")
            .fetch_one(&web)
            .await?,
    );
    let mut tx = WebTransaction::begin(&web, owner).await?;
    let team = tx.personal_team(owner).await?.unwrap();
    let stack = tx.create_stack(team, "EOL fixture").await?;
    let WorkspaceWrite::Saved(item) = tx
        .add_stack_item(stack.id, "Example", "example", "1.0")
        .await?
    else {
        panic!("fixture write failed");
    };
    tx.commit().await?;
    query(
        "INSERT INTO app.email_address(user_id,address,verified_at)
        VALUES ($1,'eol@example.test',pg_catalog.now()-interval '1 hour')",
    )
    .bind(owner.0)
    .execute(&migrator)
    .await?;
    query("INSERT INTO app.alert_preference (user_id, eol_lead_days, delivery) VALUES ($1, 0, 'digest')")
        .bind(owner.0)
        .execute(&migrator)
        .await?;
    let finding: Uuid = query_scalar(
        "INSERT INTO app.finding(stack_item_id,kind,subject_key,confidence,evidence,baseline)
        VALUES ($1,'eol','fixture-eol','version_matched',jsonb_build_object(
            'status','eol_soon','eol_date',(pg_catalog.now() AT TIME ZONE 'UTC')::date + 100),false)
        RETURNING id",
    )
    .bind(item.id)
    .fetch_one(&worker)
    .await?;
    query("INSERT INTO app.finding_event VALUES ($1,1,'eol_soon',pg_catalog.now())")
        .bind(finding)
        .execute(&worker)
        .await?;
    query("INSERT INTO app.finding(stack_item_id,kind,subject_key,confidence,evidence,baseline,first_seen_at)
        SELECT stack_item_id, kind, 'fixture-baseline-eol', confidence, evidence, true,
               pg_catalog.now()-interval '12 minutes' FROM app.finding WHERE id=$1")
        .bind(finding).execute(&worker).await?;
    for (days, expected) in [(0, 0), (90, 0), (100, 2), (365, 2)] {
        query("UPDATE app.alert_preference SET eol_lead_days=$2 WHERE user_id=$1")
            .bind(owner.0)
            .bind(days)
            .execute(&migrator)
            .await?;
        query("SELECT ops.prepare_notifications()")
            .execute(&worker)
            .await?;
        let notices: i64 = query_scalar("SELECT count(*) FROM app.notification WHERE user_id=$1")
            .bind(owner.0)
            .fetch_one(&worker)
            .await?;
        assert_eq!(notices, expected, "lead time {days}");
        if days == 0 {
            query("UPDATE app.alert SET created_at=pg_catalog.now()-interval '3 days'")
                .execute(&migrator)
                .await?;
        }
    }
    let scheduled: Vec<(bool, i32, i16)> = sqlx::query_as(
        "SELECT alert.finding_id IS NULL, eligible.finding_count, eligible.rank
           FROM app.notification AS notice JOIN app.alert AS alert ON alert.id=notice.alert_id
           JOIN LATERAL ops.notification_alert_summary(alert.id, notice.user_id) AS eligible ON true
          WHERE notice.kind='digest' ORDER BY alert.finding_id IS NULL",
    )
    .fetch_all(&worker)
    .await?;
    assert_eq!(scheduled, [(false, 1, 5), (true, 1, 5)]);
    query("UPDATE app.alert_preference SET kinds=ARRAY['vuln'] WHERE user_id=$1")
        .bind(owner.0)
        .execute(&migrator)
        .await?;
    query("SELECT ops.discard_unavailable_notifications()")
        .execute(&worker)
        .await?;
    let blocked: i64 =
        query_scalar("SELECT count(*) FROM app.notification WHERE status='cancelled'")
            .fetch_one(&worker)
            .await?;
    assert_eq!(blocked, 2);
    web.close().await;
    worker.close().await;
    migrator.close().await;
    Ok(())
}

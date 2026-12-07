use super::*;

async fn actor(
    web: &PgPool,
    user: Uuid,
) -> sqlx::Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = web.begin().await?;
    query("SELECT pg_catalog.set_config('app.user_id', $1, true)")
        .bind(user.to_string())
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn shared_team_invites_roles_and_account_cleanup(pool: PgPool) -> sqlx::Result<()> {
    let migrator = login_migrator(&pool).await?;
    apply(&migrator);
    let web = login(&pool, "sw_web").await?;
    let users: Vec<Uuid> = query_scalar(
        "SELECT app.upsert_login('https://account-fixture.test', users.id)
           FROM (VALUES ('owner'), ('viewer'), ('other')) AS users(id)",
    )
    .fetch_all(&web)
    .await?;
    let [owner, viewer, other] = users.as_slice() else {
        panic!("fixture users")
    };
    let verification_digest = [17_u8; 32];
    let invite_digest = [22_u8; 32];

    let mut tx = actor(&web, *owner).await?;
    assert!(
        query_scalar::<_, bool>("SELECT app.request_alert_email('alerts@example.test', $1)")
            .bind(verification_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        !query_scalar::<_, bool>("SELECT app.request_alert_email('changed@example.test', $1)")
            .bind(verification_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?
    );
    tx.commit().await?;

    let mut tx = actor(&web, *other).await?;
    assert!(
        !query_scalar::<_, bool>("SELECT app.verify_email($1)")
            .bind(verification_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?
    );
    assert_eq!(
        query_scalar::<_, i64>("SELECT count(user_id) FROM app.email_address")
            .fetch_one(&mut *tx)
            .await?,
        0
    );
    tx.commit().await?;

    let mut tx = actor(&web, *owner).await?;
    assert!(
        query_scalar::<_, bool>("SELECT app.verify_email($1)")
            .bind(verification_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        !query_scalar::<_, bool>("SELECT app.verify_email($1)")
            .bind(verification_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?
    );
    let shared: Uuid = query_scalar("SELECT app.create_shared_team('Test team')")
        .fetch_one(&mut *tx)
        .await?;
    let personal: Uuid = query_scalar("SELECT id FROM app.team WHERE personal_owner_id = $1")
        .bind(owner)
        .fetch_one(&mut *tx)
        .await?;
    let stack: Uuid =
        query_scalar("INSERT INTO app.stack (team_id, name) VALUES ($1, 'Inventory') RETURNING id")
            .bind(personal)
            .fetch_one(&mut *tx)
            .await?;
    query(
        "INSERT INTO app.stack_item (stack_id, raw_name, item_key, version_spec)
           VALUES ($1, 'Example library', 'example library', '1.2.3')",
    )
    .bind(stack)
    .execute(&mut *tx)
    .await?;
    assert!(
        query_scalar::<_, bool>("SELECT app.move_stack($1, $2)")
            .bind(stack)
            .bind(shared)
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        query_scalar::<_, bool>("SELECT app.create_invite($1, 'viewer', $2)")
            .bind(shared)
            .bind(invite_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?
    );
    tx.commit().await?;

    let mut tx = actor(&web, *viewer).await?;
    assert_eq!(
        query_scalar::<_, Option<Uuid>>("SELECT app.accept_invite($1)")
            .bind(invite_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?,
        Some(shared)
    );
    assert_eq!(
        query_scalar::<_, i64>("SELECT count(*) FROM app.stack_item WHERE stack_id = $1")
            .bind(stack)
            .fetch_one(&mut *tx)
            .await?,
        1
    );
    assert!(
        !query_scalar::<_, bool>("SELECT app.can_edit_stack($1)")
            .bind(stack)
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        !query_scalar::<_, bool>("SELECT app.set_team_role($1, $2, 'owner')")
            .bind(shared)
            .bind(viewer)
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        !query_scalar::<_, bool>("SELECT app.create_invite($1, 'editor', $2)")
            .bind(shared)
            .bind([33_u8; 32].as_slice())
            .fetch_one(&mut *tx)
            .await?
    );
    tx.commit().await?;

    let mut tx = actor(&web, *viewer).await?;
    let denied = query(
        "INSERT INTO app.stack_item (stack_id, raw_name, item_key, version_spec)
           VALUES ($1, 'Not allowed', 'not allowed', '1.0')",
    )
    .bind(stack)
    .execute(&mut *tx)
    .await
    .unwrap_err();
    assert_eq!(
        denied.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );
    tx.rollback().await?;

    let mut tx = actor(&web, *other).await?;
    assert_eq!(
        query_scalar::<_, Option<Uuid>>("SELECT app.accept_invite($1)")
            .bind(invite_digest.as_slice())
            .fetch_one(&mut *tx)
            .await?,
        None
    );
    assert_eq!(
        query_scalar::<_, i64>("SELECT count(*) FROM app.stack_item WHERE stack_id = $1")
            .bind(stack)
            .fetch_one(&mut *tx)
            .await?,
        0
    );
    tx.commit().await?;

    let mut tx = actor(&web, *owner).await?;
    let anonymized = "a".repeat(64);
    assert!(
        !query_scalar::<_, bool>("SELECT app.delete_account($1)")
            .bind(anonymized.as_str())
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        !query_scalar::<_, bool>("SELECT app.set_team_role($1, $2, NULL)")
            .bind(shared)
            .bind(owner)
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        query_scalar::<_, bool>("SELECT app.set_team_role($1, $2, 'owner')")
            .bind(shared)
            .bind(viewer)
            .fetch_one(&mut *tx)
            .await?
    );
    assert!(
        query_scalar::<_, bool>("SELECT app.set_team_role($1, $2, 'editor')")
            .bind(shared)
            .bind(owner)
            .fetch_one(&mut *tx)
            .await?
    );
    query("INSERT INTO sessions.session_owner (session_id, user_id) VALUES ($1, $2)")
        .bind([65_u8; 32].as_slice())
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    query(
        "INSERT INTO app.audit_event (actor, team_id, action, target, details)
           VALUES ($1::uuid::text, $2, 'fixture', $1::uuid::text,
                   jsonb_build_object('nested', jsonb_build_array($1::uuid::text)))",
    )
    .bind(owner)
    .bind(shared)
    .execute(&migrator)
    .await?;
    assert!(
        query_scalar::<_, bool>("SELECT app.delete_account($1)")
            .bind(anonymized.as_str())
            .fetch_one(&mut *tx)
            .await?
    );
    tx.commit().await?;

    assert_eq!(
        query_scalar::<_, i64>("SELECT count(*) FROM sessions.session_owner WHERE user_id = $1")
            .bind(owner)
            .fetch_one(&migrator)
            .await?,
        0
    );
    assert_eq!(
        query_scalar::<_, i64>(
            "SELECT count(*) FROM app.audit_event
        WHERE actor LIKE $1 OR target LIKE $1 OR details::text LIKE $1"
        )
        .bind(format!("%{owner}%"))
        .fetch_one(&migrator)
        .await?,
        0
    );
    assert!(
        query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM app.audit_event
         WHERE action = 'account_deleted' AND actor = $1
           AND purge_after BETWEEN now() + interval '13 months' - interval '1 minute'
                               AND now() + interval '13 months')"
        )
        .bind(anonymized)
        .fetch_one(&migrator)
        .await?
    );
    assert_denied(&web, "SELECT ops.purge_anonymized_audit()").await;
    let worker = login(&pool, "sw_worker").await?;
    query("UPDATE app.audit_event SET purge_after = now() - interval '1 day' WHERE action = 'fixture'")
        .execute(&migrator)
        .await?;
    query("SELECT ops.purge_anonymized_audit()")
        .execute(&worker)
        .await?;
    let expired: i64 =
        query_scalar("SELECT count(*) FROM app.audit_event WHERE action = 'fixture'")
            .fetch_one(&migrator)
            .await?;
    assert_eq!(expired, 0);
    let retained: i64 =
        query_scalar("SELECT count(*) FROM app.audit_event WHERE action = 'account_deleted'")
            .fetch_one(&migrator)
            .await?;
    assert_eq!(retained, 1);
    worker.close().await;

    let mut tx = actor(&web, *viewer).await?;
    assert!(
        query_scalar::<_, bool>("SELECT app.can_edit_stack($1)")
            .bind(stack)
            .fetch_one(&mut *tx)
            .await?
    );
    assert_eq!(
        query_scalar::<_, i64>("SELECT count(*) FROM app.stack_item WHERE stack_id = $1")
            .bind(stack)
            .fetch_one(&mut *tx)
            .await?,
        1
    );
    tx.commit().await?;
    web.close().await;
    migrator.close().await;
    Ok(())
}

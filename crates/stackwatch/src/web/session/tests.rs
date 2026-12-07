use std::sync::Arc;

use sqlx::{ConnectOptions, raw_sql};

use super::*;

async fn postgres_roles(admin: &PgPool) -> (PgPool, PgPool) {
    raw_sql(
        "DO $$ BEGIN
            EXECUTE pg_catalog.format('ALTER DATABASE %I OWNER TO sw_migrator', current_database());
        END $$",
    )
    .execute(admin)
    .await
    .unwrap();

    let migrator = pool_as(admin, "sw_migrator").await;
    let url = crate::config::DatabaseUrl::parse(migrator.connect_options().to_url_lossy().as_str())
        .unwrap();
    crate::database::migrate(url).await.unwrap();
    let web = pool_as(admin, "sw_web").await;
    (migrator, web)
}

async fn pool_as(admin: &PgPool, role: &str) -> PgPool {
    let seed = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD").unwrap();
    let options = (*admin.connect_options())
        .clone()
        .username(role)
        .password(&format!("{seed}-{role}"));
    PgPool::connect_with(options).await.unwrap()
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn first_and_concurrent_logins_share_one_user_and_owner_membership(admin: PgPool) {
    let (migrator, web) = postgres_roles(&admin).await;
    let issuer = "https://identity.example.test/application/o/stackwatch/";
    let login = || {
        query_scalar::<_, Uuid>("SELECT app.upsert_login($1, $2)")
            .bind(issuer)
            .bind("same-subject")
            .fetch_one(&web)
    };
    let (first, second) = tokio::try_join!(login(), login()).unwrap();
    assert_eq!(first, second);
    let membership: (i64, Option<String>) = query_as(
        "SELECT count(*), min(member.role) FROM app.team AS team
         JOIN app.team_member AS member ON member.team_id = team.id
         WHERE team.personal_owner_id = $1 AND member.user_id = $1 AND team.kind = 'personal'",
    )
    .bind(first)
    .fetch_one(&migrator)
    .await
    .unwrap();
    assert_eq!(membership, (1, Some("owner".into())));

    let other: Uuid = query_scalar("SELECT app.upsert_login($1, $2)")
        .bind("https://other-identity.example.test/")
        .bind("same-subject")
        .fetch_one(&web)
        .await
        .unwrap();
    assert_ne!(first, other);
    let visible: i64 = query_scalar("SELECT count(*) FROM app.app_user")
        .fetch_one(&web)
        .await
        .unwrap();
    assert_eq!(visible, 0);

    let worker = pool_as(&admin, "sw_worker").await;
    let denied = query_scalar::<_, Uuid>("SELECT app.upsert_login($1, $2)")
        .bind(issuer)
        .bind("worker")
        .fetch_one(&worker)
        .await
        .unwrap_err();
    assert_eq!(
        denied.as_database_error().unwrap().code().as_deref(),
        Some("42501")
    );
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn session_rotation_lifetimes_and_revocation_keep_ownership_in_step(admin: PgPool) {
    let (migrator, web) = postgres_roles(&admin).await;
    let store = Arc::new(WebSessionStore::new(web.clone()));
    let issuer = "https://identity.example.test/application/o/stackwatch/";
    let session = Session::new(None, store.clone(), Some(IDLE_EXPIRY));
    let user = sign_in(&store, &session, issuer, "person").await.unwrap();
    let old_id = session.id().unwrap();
    let stale = store.load(&old_id).await.unwrap().unwrap();
    assert_eq!(user_id(&session).await.unwrap(), Some(user));
    let stored_data: Json<serde_json::Value> =
        query_scalar("SELECT data FROM sessions.session WHERE id = $1")
            .bind(digest(&old_id))
            .fetch_one(&web)
            .await
            .unwrap();
    let old_token = form_token(&session).await.unwrap();
    assert_eq!(stored_data.0.as_object().unwrap().len(), 1);
    assert!(stored_data.0[CSRF_KEY].as_str() == Some(old_token.as_str()));

    assert_eq!(
        sign_in(&store, &session, issuer, "person").await.unwrap(),
        user
    );
    let new_id = session.id().unwrap();
    assert_ne!(old_id, new_id);
    assert!(form_token(&session).await.unwrap() != old_token);
    store.save(&stale).await.unwrap();
    assert!(store.load(&old_id).await.unwrap().is_none());
    assert_eq!(row_counts(&web).await, (1, 1));

    let expiring = Session::new(None, store.clone(), Some(IDLE_EXPIRY));
    sign_in(&store, &expiring, issuer, "person").await.unwrap();
    let expiring_id = expiring.id().unwrap();
    let stale_expiring = store.load(&expiring_id).await.unwrap().unwrap();
    query("UPDATE sessions.session SET expiry_date = pg_catalog.now() WHERE id = $1")
        .bind(digest(&expiring_id))
        .execute(&migrator)
        .await
        .unwrap();
    store.save(&stale_expiring).await.unwrap();
    assert!(store.load(&expiring_id).await.unwrap().is_none());
    let stack: Uuid = query_scalar(
        "INSERT INTO app.stack (team_id, name)
         SELECT id, 'Preview fixture' FROM app.team WHERE personal_owner_id = $1 RETURNING id",
    )
    .bind(user.0)
    .fetch_one(&migrator)
    .await
    .unwrap();
    query(
        "INSERT INTO sessions.inventory_preview (session_id, kind, stack_id, token_hash, snapshot, payload, expires_at)
         VALUES ($1,'import',$3,sha256('fixture'),sha256('plan'),'{}',now() + interval '10 minutes'),
                ($2,'import',$3,sha256('fixture'),sha256('plan'),'{}',now() - interval '1 minute')",
    ).bind(digest(&expiring_id)).bind(digest(&new_id)).bind(stack).execute(&migrator).await.unwrap();
    store.delete_expired().await.unwrap();
    assert_eq!(row_counts(&web).await, (1, 1));
    let previews: i64 = query_scalar("SELECT count(*) FROM sessions.inventory_preview")
        .fetch_one(&migrator)
        .await
        .unwrap();
    assert_eq!(
        previews, 0,
        "session revocation and preview expiry both purge stored previews"
    );

    query(
        "UPDATE sessions.session_owner
           SET created_at = pg_catalog.now() - interval '23 hours 58 minutes'
           WHERE session_id = $1",
    )
    .bind(digest(&new_id))
    .execute(&migrator)
    .await
    .unwrap();
    session.save().await.unwrap();
    let absolute_limited: bool = query_scalar(
        "SELECT session.expiry_date = owner.created_at + interval '24 hours'
         FROM sessions.session AS session JOIN sessions.session_owner AS owner
         ON owner.session_id = session.id WHERE session.id = $1",
    )
    .bind(digest(&new_id))
    .fetch_one(&web)
    .await
    .unwrap();
    assert!(absolute_limited);

    let clearing = sign_out(&session).await.unwrap();
    assert_eq!(
        clearing,
        "__Host-stackwatch=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Lax"
    );
    assert_eq!(row_counts(&web).await, (0, 0));

    let fresh = Session::new(None, store.clone(), Some(IDLE_EXPIRY));
    sign_in(&store, &fresh, issuer, "person").await.unwrap();
    let other = Session::new(None, store.clone(), Some(IDLE_EXPIRY));
    let other_user = sign_in(&store, &other, issuer, "different-person")
        .await
        .unwrap();
    let mut scope = web.begin().await.unwrap();
    query("SELECT pg_catalog.set_config('app.user_id', $1::uuid::text, true)")
        .bind(user.0)
        .execute(&mut *scope)
        .await
        .unwrap();
    query("SELECT app.end_my_sessions()")
        .execute(&mut *scope)
        .await
        .unwrap();
    scope.commit().await.unwrap();
    assert!(store.load(&fresh.id().unwrap()).await.unwrap().is_none());
    assert!(store.load(&other.id().unwrap()).await.unwrap().is_some());
    assert_eq!(row_counts(&web).await, (1, 1));

    query("DELETE FROM app.app_user WHERE id = $1")
        .bind(other_user.0)
        .execute(&migrator)
        .await
        .unwrap();
    assert!(store.load(&other.id().unwrap()).await.unwrap().is_none());
    assert_eq!(row_counts(&web).await, (0, 0));
}

async fn row_counts(pool: &PgPool) -> (i64, i64) {
    query_as(
        "SELECT (SELECT count(*) FROM sessions.session),
                     (SELECT count(*) FROM sessions.session_owner)",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn configured_web_role_sweeps_at_startup_and_drains(admin: PgPool) {
    use std::time::Duration;

    use crate::config::{
        Config, DATABASE_URL, INTERNAL_LISTEN_ADDR, LISTEN_ADDR, OIDC_CLIENT_ID,
        OIDC_CLIENT_SECRET, OIDC_ISSUER, PUBLIC_BASE_URL,
    };

    let (migrator, web) = postgres_roles(&admin).await;
    let store = Arc::new(WebSessionStore::new(web.clone()));
    let issuer = "https://identity.example.test/application/o/stackwatch/";
    let expired = Session::new(None, store.clone(), Some(IDLE_EXPIRY));
    let active = Session::new(None, store.clone(), Some(IDLE_EXPIRY));
    sign_in(&store, &expired, issuer, "expiring").await.unwrap();
    sign_in(&store, &active, issuer, "active").await.unwrap();
    query("UPDATE sessions.session SET expiry_date = pg_catalog.now() WHERE id = $1")
        .bind(digest(&expired.id().unwrap()))
        .execute(&migrator)
        .await
        .unwrap();
    assert_eq!(row_counts(&web).await, (2, 2));

    let database = web.connect_options().to_url_lossy();
    let config = Config::load(crate::Role::Serve, |name| {
        let value = match name {
            DATABASE_URL => database.as_str(),
            PUBLIC_BASE_URL => "https://app.example.test",
            OIDC_ISSUER => issuer,
            OIDC_CLIENT_ID | OIDC_CLIENT_SECRET => "fixture",
            LISTEN_ADDR | INTERNAL_LISTEN_ADDR => "127.0.0.1:0",
            _ => return None,
        };
        Some(value.to_owned())
    })
    .unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let run = crate::roles::run(config, Arc::new(crate::clock::SystemClock), |_| {}, async {
        let _ = stopped.await;
    });
    let observe = async {
        loop {
            if row_counts(&web).await == (1, 1) {
                assert!(store.load(&active.id().unwrap()).await.unwrap().is_some());
                stop.send(()).unwrap();
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let (result, ()) =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(run, observe) })
            .await
            .expect("web service sweeps expired sessions and cancels the sweep on shutdown");
    result.unwrap();
}

//! Durable web sessions issuing only an opaque, host-only cookie.

use std::fmt;

use async_trait::async_trait;
use axum::http::HeaderValue;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, query, query_as, query_scalar, types::Json};
use time::{Duration, OffsetDateTime};
use tower_sessions::cookie::SameSite;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store;
use tower_sessions::{ExpiredDeletion, Expiry, Session, SessionManagerLayer, SessionStore};
use uuid::Uuid;

use crate::database::tenant::UserId;

#[cfg(test)]
mod tests;

const COOKIE_NAME: &str = "__Host-stackwatch";
const IDLE_EXPIRY: Expiry = Expiry::OnInactivity(Duration::hours(1));
const USER_KEY: &str = "user_id";
const STEP_UP_KEY: &str = "account_auth_time";
const CSRF_KEY: &str = "csrf_token";
const SESSION_DATABASE_ERROR: &str = "web session storage failed";
const SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(86_400);
const SWEEP_RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(300);

#[derive(Clone)]
pub struct WebSessionStore(PgPool);

impl fmt::Debug for WebSessionStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSessionStore").finish_non_exhaustive()
    }
}

impl WebSessionStore {
    pub fn new(pool: PgPool) -> Self {
        Self(pool)
    }

    /// The web service drops this future before draining its listeners.
    /// The pool's statement deadline bounds any in-progress database work.
    pub(crate) async fn sweep_expired(&self) -> ! {
        loop {
            let wait = match self.delete_expired().await {
                Ok(()) => SWEEP_INTERVAL,
                Err(_) => {
                    tracing::warn!(
                        target: crate::logging::TARGET,
                        event = "session_cleanup_failed",
                        role = "serve"
                    );
                    SWEEP_RETRY_DELAY
                }
            };
            tokio::time::sleep(wait).await;
        }
    }
}

/// Install only on the browser routes that can use the authenticated session.
pub fn layer(store: WebSessionStore) -> SessionManagerLayer<WebSessionStore> {
    SessionManagerLayer::new(store)
        .with_name(COOKIE_NAME)
        .with_secure(true)
        .with_http_only(true)
        .with_path("/")
        .with_same_site(SameSite::Lax)
        .with_expiry(IDLE_EXPIRY)
        .with_always_save(true)
}

#[derive(Debug)]
pub struct SessionError;

/// Accept only the issuer and subject from a verified OIDC result. Any prior
/// browser identity and its session data are discarded on a new sign-in.
pub async fn sign_in(
    store: &WebSessionStore,
    session: &Session,
    issuer: &str,
    subject: &str,
) -> Result<UserId, SessionError> {
    let id: Uuid = query_scalar("SELECT app.upsert_login($1, $2)")
        .bind(issuer)
        .bind(subject)
        .fetch_one(&store.0)
        .await
        .map_err(|_| SessionError)?;

    replace_session(session, UserId(id), None).await?;
    Ok(UserId(id))
}

async fn replace_session(
    session: &Session,
    user: UserId,
    auth_time: Option<i64>,
) -> Result<(), SessionError> {
    session.cycle_id().await.map_err(|_| SessionError)?;
    session.clear().await;
    session.set_expiry(Some(IDLE_EXPIRY));
    session
        .insert(USER_KEY, user.0.to_string())
        .await
        .map_err(|_| SessionError)?;
    if let Some(auth_time) = auth_time {
        session
            .insert(STEP_UP_KEY, auth_time)
            .await
            .map_err(|_| SessionError)?;
    }
    form_token(session).await?;
    session.save().await.map_err(|_| SessionError)?;
    Ok(())
}

/// Only a freshly authenticated, identical upstream identity may step up the session.
pub(super) async fn step_up(
    store: &WebSessionStore,
    session: &Session,
    expected: Uuid,
    issuer: &str,
    subject: &str,
    auth_time: i64,
) -> Result<bool, SessionError> {
    let user = UserId(expected);
    if user_id(session).await? != Some(user) {
        return Ok(false);
    }

    let mut tx = store.0.begin().await.map_err(|_| SessionError)?;
    query("SELECT pg_catalog.set_config('app.user_id', $1, true)")
        .bind(expected.to_string())
        .execute(&mut *tx)
        .await
        .map_err(|_| SessionError)?;
    let matches = query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM app.app_user
            WHERE id = $1 AND idp_issuer = $2 AND idp_subject = $3)",
    )
    .bind(expected)
    .bind(issuer)
    .bind(subject)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| SessionError)?;
    tx.commit().await.map_err(|_| SessionError)?;

    if matches {
        replace_session(session, user, Some(auth_time)).await?;
    }
    Ok(matches)
}

pub(super) async fn step_up_time(session: &Session) -> Result<Option<i64>, SessionError> {
    session.get(STEP_UP_KEY).await.map_err(|_| SessionError)
}

/// Existing authenticated sessions receive a token the first time they open a form.
pub(crate) async fn form_token(session: &Session) -> Result<String, SessionError> {
    if let Some(token) = session.get(CSRF_KEY).await.map_err(|_| SessionError)? {
        return Ok(token);
    }
    let token = Id::default().to_string();
    session
        .insert(CSRF_KEY, &token)
        .await
        .map_err(|_| SessionError)?;
    Ok(token)
}

/// Screen or middleware callers establish their tenant only from this value.
pub async fn user_id(session: &Session) -> Result<Option<UserId>, SessionError> {
    let value = session
        .get::<String>(USER_KEY)
        .await
        .map_err(|_| SessionError)?;
    value
        .map(|value| {
            Uuid::parse_str(&value)
                .map(UserId)
                .map_err(|_| SessionError)
        })
        .transpose()
}

/// The logout response must use this cookie expiry so the browser accepts
/// deletion of a __Host- cookie. The server-side session is revoked first.
pub async fn sign_out(session: &Session) -> Result<HeaderValue, SessionError> {
    session.flush().await.map_err(|_| SessionError)?;
    Ok(HeaderValue::from_static(concat!(
        "__Host-stackwatch=; Path=/; Max-Age=0; ",
        "Secure; HttpOnly; SameSite=Lax"
    )))
}

pub(super) fn digest(id: &Id) -> Vec<u8> {
    Sha256::digest(id.to_string().as_bytes()).to_vec()
}

fn record_user(record: &Record) -> session_store::Result<Uuid> {
    let id = record
        .data
        .get(USER_KEY)
        .and_then(serde_json::Value::as_str)
        .and_then(|value| Uuid::parse_str(value).ok());
    id.ok_or_else(|| session_store::Error::Backend("session owner is missing".to_owned()))
}

fn database_error(_: sqlx::Error) -> session_store::Error {
    session_store::Error::Backend(SESSION_DATABASE_ERROR.to_owned())
}

#[async_trait]
impl SessionStore for WebSessionStore {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        let user = record_user(record)?;
        let mut tx = self.0.begin().await.map_err(database_error)?;

        // Both rows commit together. On a collision the conflicting session
        // already belongs to another request, so generate a fresh ID.
        for _ in 0..4 {
            let key = digest(&record.id);
            let created = query_scalar::<_, bool>(
                "INSERT INTO sessions.session_owner (session_id, user_id) VALUES ($1, $2)
                 ON CONFLICT (session_id) DO NOTHING RETURNING true",
            )
            .bind(&key)
            .bind(user)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database_error)?;
            if created.is_none() {
                record.id = Id::default();
                continue;
            }

            query(
                "INSERT INTO sessions.session (id, data, expiry_date)
                 VALUES ($1, $2::jsonb - 'user_id', LEAST($3, pg_catalog.now() + interval '1 hour'))",
            )
            .bind(key)
            .bind(Json(&record.data))
            .bind(record.expiry_date)
            .execute(&mut *tx)
            .await
            .map_err(database_error)?;
            return tx.commit().await.map_err(database_error);
        }

        Err(session_store::Error::Backend(
            "unable to allocate session ID".to_owned(),
        ))
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        // This update cannot recreate an expired or previously revoked session
        // when a concurrent request finishes after logout.
        query(
            "UPDATE sessions.session AS session
               SET data = $2::jsonb - 'user_id',
                   expiry_date = LEAST($3, pg_catalog.now() + interval '1 hour',
                                       owner.created_at + interval '24 hours')
               FROM sessions.session_owner AS owner
               WHERE session.id = $1 AND owner.session_id = session.id
                 AND owner.user_id = $4 AND session.expiry_date > pg_catalog.now()",
        )
        .bind(digest(&record.id))
        .bind(Json(&record.data))
        .bind(record.expiry_date)
        .bind(record_user(record)?)
        .execute(&self.0)
        .await
        .map_err(database_error)?;
        Ok(())
    }

    async fn load(&self, id: &Id) -> session_store::Result<Option<Record>> {
        let row: Option<(Json<_>, OffsetDateTime)> = query_as(
            // Rehydrate identity only from the relational owner, which is
            // also the source of truth for user deletion and revocation.
            "SELECT session.data || pg_catalog.jsonb_build_object('user_id', owner.user_id),
                    session.expiry_date
             FROM sessions.session AS session
             JOIN sessions.session_owner AS owner ON owner.session_id = session.id
             WHERE session.id = $1 AND session.expiry_date > pg_catalog.now()
               AND owner.created_at + interval '24 hours' > pg_catalog.now()",
        )
        .bind(digest(id))
        .fetch_optional(&self.0)
        .await
        .map_err(database_error)?;
        Ok(row.map(|(Json(data), expiry_date)| Record {
            id: *id,
            data,
            expiry_date,
        }))
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        query("DELETE FROM sessions.session_owner WHERE session_id = $1")
            .bind(digest(id))
            .execute(&self.0)
            .await
            .map_err(database_error)?;
        Ok(())
    }
}

#[async_trait]
impl ExpiredDeletion for WebSessionStore {
    async fn delete_expired(&self) -> session_store::Result<()> {
        query(
            "DELETE FROM sessions.session_owner AS owner
               USING sessions.session AS session
               WHERE owner.session_id = session.id
                 AND (session.expiry_date <= pg_catalog.now()
                      OR owner.created_at + interval '24 hours' <= pg_catalog.now())",
        )
        .execute(&self.0)
        .await
        .map_err(database_error)?;
        query("SELECT sessions.purge_inventory_previews()")
            .execute(&self.0)
            .await
            .map_err(database_error)?;
        Ok(())
    }
}

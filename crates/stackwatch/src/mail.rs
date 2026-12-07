//! Verified email and the durable StackWatch notification outbox.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use sqlx::{FromRow, PgPool, query, query_as, query_scalar};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::config::BaseUrl;

const SEND_INTERVAL: Duration = Duration::from_secs(5);
const SCHEDULE_INTERVAL: Duration = Duration::from_secs(60);
static SEND_FAILURES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn send_failures() -> u64 {
    SEND_FAILURES.load(Ordering::Relaxed)
}

#[derive(Clone)]
pub(crate) struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    sender: Mailbox,
    origin: BaseUrl,
}

impl fmt::Debug for Mailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Mailer(<redacted>)")
    }
}

impl Mailer {
    pub(crate) fn configured(
        relay: &str,
        username: String,
        password: String,
        sender: &str,
        origin: BaseUrl,
    ) -> Result<Self, &'static str> {
        if !origin.as_str().starts_with("https://") {
            return Err("the mail link origin must use HTTPS");
        }
        Ok(Self {
            transport: AsyncSmtpTransport::<Tokio1Executor>::relay(relay)
                .map_err(|_| "invalid SMTP relay")?
                .credentials(Credentials::new(username, password))
                .timeout(Some(Duration::from_secs(15)))
                .build(),
            sender: sender.parse().map_err(|_| "invalid sender mailbox")?,
            origin,
        })
    }

    async fn send(&self, batch: &[Claim]) -> Result<(), ()> {
        let first = &batch[0];
        let (subject, body) = message_body(&self.origin, batch)?;
        let message = Message::builder()
            .from(self.sender.clone())
            .to(first.recipient.parse().map_err(|_| ())?)
            .subject(subject)
            .message_id(Some(format!("<{}@stackwatch.local>", first.id)))
            .body(body)
            .map_err(|_| ())?;
        self.transport
            .send(message)
            .await
            .map(|_| ())
            .map_err(|_| ())
    }
}

#[derive(FromRow)]
struct Claim {
    id: Uuid,
    kind: String,
    recipient: String,
    verification_token: Option<String>,
    count: Option<i32>,
    rank: Option<i16>,
    lease_until: OffsetDateTime,
}

fn message_body(origin: &BaseUrl, batch: &[Claim]) -> Result<(&'static str, String), ()> {
    let first = batch.first().ok_or(())?;
    if first.kind == "verify" {
        let mut url = url::Url::parse(&origin.join("/verify-email")).map_err(|_| ())?;
        url.query_pairs_mut()
            .append_pair("token", first.verification_token.as_deref().ok_or(())?);
        return Ok((
            "Verify your StackWatch alert address",
            format!("Verify this address to receive StackWatch alerts.\n\n{url}\n"),
        ));
    }
    let count: i64 = batch
        .iter()
        .map(|notice| i64::from(notice.count.unwrap_or(0)))
        .sum();
    let status = match batch.iter().filter_map(|notice| notice.rank).min() {
        Some(1) => "Malicious package",
        Some(2) => "Actively exploited",
        Some(3) => "Known vulnerability",
        Some(4) => "End of life",
        Some(5) => "End of life soon",
        _ => return Err(()),
    };
    if count == 0 {
        return Err(());
    }
    Ok((
        "StackWatch findings need attention",
        format!(
            "{count} findings need attention. Highest status: {status}.\n\n{}\n",
            origin.join("/findings")
        ),
    ))
}

async fn claim(pool: &PgPool) -> sqlx::Result<Vec<Claim>> {
    let mut tx = pool.begin().await?;
    let acquired: bool =
        query_scalar("SELECT pg_catalog.pg_try_advisory_xact_lock(731296105161913)")
            .fetch_one(&mut *tx)
            .await?;
    if !acquired {
        return Ok(Vec::new());
    }
    query("SELECT ops.discard_unavailable_notifications()")
        .execute(&mut *tx)
        .await?;
    query(
        "UPDATE app.notification SET status = 'failed', verification_token = NULL, lease_until = NULL
          WHERE status IN ('pending', 'sending') AND attempts >= 6
            AND (lease_until IS NULL OR lease_until <= pg_catalog.now())",
    ).execute(&mut *tx).await?;
    let rows = query_as(
        "WITH first AS (
             SELECT id, user_id, kind, recipient
               FROM app.notification
              WHERE attempts < 6 AND next_attempt_at <= pg_catalog.now()
                AND (status = 'pending' OR (status = 'sending' AND lease_until <= pg_catalog.now()))
              ORDER BY next_attempt_at, id LIMIT 1
         ), claimed AS (
             UPDATE app.notification AS notice
                SET status = 'sending', lease_until = pg_catalog.now() + interval '1 minute',
                    attempts = notice.attempts + 1
               FROM first
              WHERE (notice.id = first.id OR (first.kind = 'digest' AND notice.kind = 'digest'
                      AND notice.user_id = first.user_id AND notice.recipient = first.recipient))
                AND notice.attempts < 6 AND notice.next_attempt_at <= pg_catalog.now()
                AND (notice.status = 'pending' OR
                     (notice.status = 'sending' AND notice.lease_until <= pg_catalog.now()))
              RETURNING notice.id, notice.kind, notice.recipient, notice.alert_id,
                        notice.verification_token, notice.lease_until
         )
         SELECT claimed.id, claimed.kind, claimed.recipient, claimed.verification_token,
                claimed.lease_until, allowed.finding_count AS count, allowed.rank
           FROM claimed LEFT JOIN LATERAL ops.notification_alert_summary(claimed.alert_id, claimed.user_id) AS allowed
                ON claimed.alert_id IS NOT NULL
          WHERE claimed.kind = 'verify' OR allowed.finding_count > 0
          ORDER BY claimed.id",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows)
}

async fn finish(pool: &PgPool, rows: &[Claim], sent: bool) -> sqlx::Result<()> {
    let ids = rows.iter().map(|row| row.id).collect::<Vec<_>>();
    query(
        "UPDATE app.notification
            SET status = CASE WHEN $3 THEN 'sent' WHEN attempts >= 6 THEN 'failed' ELSE 'pending' END,
                sent_at = CASE WHEN $3 THEN pg_catalog.now() ELSE sent_at END,
                verification_token = CASE WHEN $3 OR attempts >= 6 THEN NULL ELSE verification_token END,
                next_attempt_at = pg_catalog.now() + (interval '1 minute' * pg_catalog.power(2, attempts - 1)),
                lease_until = NULL
          WHERE id = ANY($1) AND lease_until = $2 AND status = 'sending'",
    ).bind(ids).bind(rows[0].lease_until).bind(sent).execute(pool).await?;
    Ok(())
}

pub(crate) async fn run(pool: PgPool, mailer: Mailer) {
    let mut dispatch = tokio::time::interval(SEND_INTERVAL);
    let mut schedule = tokio::time::interval(SCHEDULE_INTERVAL);
    loop {
        tokio::select! {
            _ = schedule.tick() => {
                if query("SELECT ops.prepare_notifications()").execute(&pool).await.is_err() {
                    warn("notification_schedule_failed");
                }
            }
            _ = dispatch.tick() => match claim(&pool).await {
                Ok(rows) if !rows.is_empty() => {
                    let sent = mailer.send(&rows).await.is_ok();
                    if !sent {
                        SEND_FAILURES.fetch_add(1, Ordering::Relaxed);
                        warn("notification_send_failed");
                    }
                    if finish(&pool, &rows, sent).await.is_err() { warn("notification_finalize_failed"); }
                }
                Ok(_) => {}
                Err(_) => warn("notification_claim_failed"),
            }
        }
    }
}

fn warn(event: &'static str) {
    tracing::warn!(target: crate::logging::TARGET, event, role = "worker");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_contains_only_status_count_and_private_link() {
        let origin = BaseUrl::parse("https://stackwatch.example").unwrap();
        let batch = [Claim {
            id: Uuid::nil(),
            kind: "digest".into(),
            recipient: "person@example.test".into(),
            verification_token: None,
            count: Some(2),
            rank: Some(2),
            lease_until: OffsetDateTime::UNIX_EPOCH,
        }];
        let (_, body) = message_body(&origin, &batch).unwrap();
        assert!(body.contains("2 findings"));
        assert!(body.contains("Actively exploited"));
        assert!(body.contains("https://stackwatch.example/findings"));
        assert!(!body.contains("person@example.test"));
    }
}

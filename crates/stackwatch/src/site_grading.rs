//! Ownership-gated checks through a fixed DNS resolver and HTTP Observatory.

use std::collections::HashSet;
use std::net::IpAddr;
use std::time::Duration;

use serde::Deserialize;
use sqlx::{FromRow, PgPool, query, query_as, query_scalar};
use url::{Host, Url};
use uuid::Uuid;

struct Endpoints<'a> {
    dns: &'a str,
    observatory: &'a str,
}

const ENDPOINTS: Endpoints<'static> = Endpoints {
    dns: "https://cloudflare-dns.com/dns-query",
    observatory: "https://observatory-api.mdn.mozilla.net/api/v2/scan",
};
const MAX_RESPONSE: usize = 256 * 1024;

pub(crate) fn hostname(input: &str) -> Option<String> {
    let name = input.trim().trim_end_matches('.');
    if name.is_empty() || name.contains(['/', '\\', ':', '@', '?', '#', '%']) {
        return None;
    }
    let Host::Domain(name) = Host::parse(name).ok()? else {
        return None;
    };
    let name = name.to_ascii_lowercase();
    if name.len() > 253
        || !name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || psl::domain_str(&name).is_none()
        || psl::suffix(name.as_bytes()).is_none_or(|suffix| !suffix.is_known())
    {
        return None;
    }
    Some(name)
}

#[derive(Deserialize)]
struct DnsResponse {
    #[serde(rename = "Status")]
    status: u16,
    #[serde(rename = "TC", default)]
    truncated: bool,
    #[serde(rename = "Answer", default)]
    answer: Vec<Answer>,
}

#[derive(Deserialize)]
struct Answer {
    name: String,
    #[serde(rename = "type")]
    kind: u8,
    data: String,
}

#[derive(Deserialize)]
struct Grade {
    algorithm_version: i16,
    grade: String,
    score: i32,
    tests_passed: i32,
    tests_failed: i32,
    details_url: String,
    error: Option<String>,
}

impl Grade {
    fn valid(&self) -> bool {
        let details = Url::parse(&self.details_url).ok();
        self.error.is_none()
            && self.algorithm_version > 0
            && matches!(
                self.grade.as_str(),
                "A+" | "A"
                    | "A-"
                    | "B+"
                    | "B"
                    | "B-"
                    | "C+"
                    | "C"
                    | "C-"
                    | "D+"
                    | "D"
                    | "D-"
                    | "E+"
                    | "E"
                    | "E-"
                    | "F"
            )
            && (0..=200).contains(&self.score)
            && (0..=100).contains(&self.tests_passed)
            && (0..=100).contains(&self.tests_failed)
            && details.is_some_and(|url| {
                url.scheme() == "https"
                    && url.host_str() == Some("developer.mozilla.org")
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.port().is_none()
            })
    }
}

async fn response_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, ()> {
    let mut response = response;
    if !response.status().is_success() {
        return Err(());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
        if chunk.len() > MAX_RESPONSE.saturating_sub(bytes.len()) {
            return Err(());
        }
        bytes.extend(chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| ())
}

async fn lookup(
    client: &reqwest::Client,
    endpoint: &str,
    name: &str,
    kind: &str,
) -> Result<Vec<Answer>, ()> {
    let response = client
        .get(endpoint)
        .query(&[("name", name), ("type", kind)])
        .header("accept", "application/dns-json")
        .send()
        .await
        .map_err(|_| ())?;
    let result: DnsResponse = response_json(response).await?;
    match (result.truncated, result.status) {
        (false, 0) => Ok(result.answer),
        (false, 3) => Ok(Vec::new()),
        _ => Err(()),
    }
}

fn global(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            a > 0
                && a < 224
                && a != 10
                && a != 127
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 169 && b == 254)
                && !(a == 172 && (16..=31).contains(&b))
                && !(a == 192 && b == 168)
                && !(a == 192 && b == 0 && c <= 2)
                && !(a == 192 && b == 88 && c == 99)
                && !(a == 198 && matches!(b, 18 | 19))
                && !(a == 198 && b == 51 && c == 100)
                && !(a == 203 && b == 0 && c == 113)
        }
        IpAddr::V6(ip) => {
            let first = ip.segments();
            first[0] & 0xe000 == 0x2000
                && first[0] != 0x2002
                && !(first[0] == 0x2001 && (first[1] <= 0x01ff || first[1] == 0x0db8))
                && !(first[0] == 0x3fff && first[1] < 0x1000)
        }
    }
}

fn answers_for_host<'a>(answers: &'a [Answer], host: &str, kind: u8) -> Result<Vec<&'a str>, ()> {
    let mut current = host;
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(current.to_ascii_lowercase()) {
            return Err(());
        }
        let records = answers.iter().filter(|record| {
            record
                .name
                .trim_end_matches('.')
                .eq_ignore_ascii_case(current)
        });
        let mut aliases = records.clone().filter(|record| record.kind == 5);
        let addresses: Vec<_> = records.filter(|record| record.kind == kind).collect();
        let Some(alias) = aliases.next() else {
            return Ok(addresses
                .into_iter()
                .map(|record| record.data.as_str())
                .collect());
        };
        if !addresses.is_empty() || aliases.next().is_some() {
            return Err(());
        }
        current = alias.data.trim_end_matches('.');
    }
}

async fn owner_and_public(
    client: &reqwest::Client,
    dns: &str,
    host: &str,
    token: Uuid,
) -> Result<bool, ()> {
    if hostname(host).as_deref() != Some(host) {
        return Ok(false);
    }
    let challenge = format!("_stackwatch-verify.{host}");
    let expected = format!("stackwatch={token}");
    let proof = lookup(client, dns, &challenge, "TXT").await?;
    if !proof.iter().any(|answer| {
        answer.kind == 16
            && answer
                .name
                .trim_end_matches('.')
                .eq_ignore_ascii_case(&challenge)
            && (answer.data == expected
                || answer
                    .data
                    .strip_prefix('"')
                    .and_then(|text| text.strip_suffix('"'))
                    == Some(expected.as_str()))
    }) {
        return Ok(false);
    }
    let (a, aaaa) = tokio::try_join!(
        lookup(client, dns, host, "A"),
        lookup(client, dns, host, "AAAA")
    )?;
    let v4 = answers_for_host(&a, host, 1)?;
    let v6 = answers_for_host(&aaaa, host, 28)?;
    Ok((!v4.is_empty() || !v6.is_empty())
        && v4.iter().all(|ip| {
            ip.parse::<std::net::Ipv4Addr>()
                .is_ok_and(|ip| global(ip.into()))
        })
        && v6.iter().all(|ip| {
            ip.parse::<std::net::Ipv6Addr>()
                .is_ok_and(|ip| global(ip.into()))
        }))
}

#[derive(FromRow)]
struct Site {
    id: Uuid,
    hostname: String,
    verify_token: Uuid,
}

async fn run_one(
    pool: &PgPool,
    client: &reqwest::Client,
    endpoints: &Endpoints<'_>,
) -> Result<(), ()> {
    let mut connection = pool.acquire().await.map_err(|_| ())?;
    let due: bool = query_scalar(
        "SELECT EXISTS (SELECT 1 FROM app.site WHERE next_scan_at <= pg_catalog.now())",
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(|_| ())?;
    if !due {
        return Ok(());
    }
    // Cancellation during lock acquisition must never return a session
    // holding the advisory lock to the pool.
    connection.close_on_drop();
    let obtained: bool = query_scalar("SELECT pg_catalog.pg_try_advisory_lock(731296105161914)")
        .fetch_one(&mut *connection)
        .await
        .map_err(|_| ())?;
    if !obtained {
        return Ok(());
    }
    let site: Option<Site> = query_as(
        "WITH due AS (SELECT id FROM app.site WHERE next_scan_at <= pg_catalog.now()
            ORDER BY next_scan_at, id LIMIT 1 FOR UPDATE SKIP LOCKED)
         UPDATE app.site SET state='checking', next_scan_at=pg_catalog.now() + interval '10 minutes'
         FROM due WHERE site.id=due.id RETURNING site.id, site.hostname, site.verify_token",
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(|_| ())?;
    let Some(site) = site else { return Ok(()) };
    let verified = owner_and_public(client, endpoints.dns, &site.hostname, site.verify_token).await;
    if verified != Ok(true) {
        query("UPDATE app.site SET state=CASE WHEN verified_at IS NULL THEN 'pending' ELSE 'lapsed' END,
               last_verified_check_at=pg_catalog.now(),
               next_scan_at=CASE WHEN $2 THEN next_scan_at ELSE NULL END WHERE id=$1")
            .bind(site.id).bind(verified.is_err()).execute(&mut *connection).await.map_err(|_| ())?;
        return verified.map(|_| ());
    }
    let reserved: Option<String> = query_scalar(
        "INSERT INTO ops.site_scan_limit (hostname,reserved_at) VALUES ($1,pg_catalog.now())
         ON CONFLICT (hostname) DO UPDATE SET reserved_at=EXCLUDED.reserved_at
         WHERE ops.site_scan_limit.reserved_at <= pg_catalog.now()- interval '60 seconds'
         RETURNING hostname",
    )
    .bind(&site.hostname)
    .fetch_optional(&mut *connection)
    .await
    .map_err(|_| ())?;
    if reserved.is_none() {
        query("UPDATE app.site SET state='queued', next_scan_at=pg_catalog.now()+interval '60 seconds' WHERE id=$1")
            .bind(site.id).execute(&mut *connection).await.map_err(|_| ())?;
        return Ok(());
    }
    let grade = match client
        .post(endpoints.observatory)
        .query(&[("host", &site.hostname)])
        .send()
        .await
    {
        Ok(response) => response_json::<Grade>(response).await,
        Err(_) => Err(()),
    };
    match grade {
        Ok(grade) if grade.valid() => {
            use sqlx::Connection;
            let mut tx = connection.begin().await.map_err(|_| ())?;
            // Lock the site before saving history so removal can win cleanly.
            let updated = query("UPDATE app.site SET state='ready', verified_at=COALESCE(verified_at,pg_catalog.now()),
                   last_verified_check_at=pg_catalog.now(),next_scan_at=pg_catalog.now()+interval '7 days' WHERE id=$1")
                .bind(site.id).execute(&mut *tx).await.map_err(|_| ())?;
            if updated.rows_affected() != 0 {
                query("INSERT INTO app.site_scan (site_id,algorithm_version,grade,score,tests_passed,tests_failed,details_url)
                       VALUES ($1,$2,$3,$4,$5,$6,$7)")
                    .bind(site.id).bind(grade.algorithm_version).bind(grade.grade).bind(grade.score)
                    .bind(grade.tests_passed).bind(grade.tests_failed).bind(grade.details_url)
                    .execute(&mut *tx).await.map_err(|_| ())?;
            }
            tx.commit().await.map_err(|_| ())?;
            Ok(())
        }
        _ => {
            query("UPDATE app.site SET state='failed', verified_at=COALESCE(verified_at,pg_catalog.now()),
                   last_verified_check_at=pg_catalog.now(),next_scan_at=pg_catalog.now()+interval '1 hour' WHERE id=$1")
                .bind(site.id).execute(&mut *connection).await.map_err(|_| ())?;
            Err(())
        }
    }
}

pub(crate) async fn run(pool: PgPool) {
    let Ok(client) = http_client() else {
        tracing::warn!(target: crate::logging::TARGET, event = "site_scanner_configuration_invalid", role = "worker");
        return;
    };
    let mut tick = tokio::time::interval(Duration::from_secs(15));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if run_one(&pool, &client, &ENDPOINTS).await.is_err() {
            tracing::warn!(target: crate::logging::TARGET, event = "site_scan_failed", role = "worker");
        }
    }
}

fn http_client() -> Result<reqwest::Client, ()> {
    crate::worker_egress::configure(reqwest::Client::builder())
        .map_err(|_| ())?
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!(
            "StackWatch/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/gen-skeptic/StackWatch)"
        ))
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| ())
}

#[cfg(test)]
mod tests;

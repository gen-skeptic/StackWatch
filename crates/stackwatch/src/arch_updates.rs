//! Compare installed versions with bulk metadata from Arch Linux's x86-64 mirrors.
//! Only public package names, versions and repositories enter the catalog.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::time::Duration;

use amivuln_version::pacman_vercmp;
use flate2::read::MultiGzDecoder;
use reqwest::{Client, StatusCode};
use sqlx::{PgPool, query, query_scalar};
use time::{Duration as TimeDuration, OffsetDateTime};

pub(crate) const SOURCE: &str = "arch-repositories";
const ENABLED: &str = "STACKWATCH_ARCH_REPOSITORY_ENABLED";
const MIRROR: &str = "https://geo.mirror.pkgbuild.com/";
const REPOSITORIES: [&str; 3] = ["core", "extra", "multilib"];
const COMPRESSED_LIMIT: usize = 24 * 1024 * 1024;
const EXPANDED_LIMIT: u64 = 80 * 1024 * 1024;
const ENTRY_LIMIT: usize = 60_000;
const RECORD_LIMIT: u64 = 64 * 1024;
const REFRESH_INTERVAL: Duration = Duration::from_secs(3600);
const RETRY_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Eq, PartialEq)]
struct Package {
    version: String,
    repository: &'static str,
}

#[derive(Debug)]
enum Error {
    Http,
    Limit,
    Invalid,
    Stale,
    SyncChanged,
    Database(sqlx::Error),
}

impl Error {
    fn reason(&self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Limit => "limit",
            Self::Invalid => "invalid",
            Self::Stale => "stale",
            Self::SyncChanged => "sync_changed",
            Self::Database(sqlx::Error::PoolTimedOut) => "pool_timeout",
            Self::Database(_) => "database",
        }
    }
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Invalid
    }
}

/// Which full pacman version sorts first. Reject missing package releases and
/// malformed versions instead of treating them as equal to repository metadata.
pub(crate) fn compare(installed: &str, repository: &str) -> Option<Ordering> {
    (valid_version(installed) && valid_version(repository))
        .then(|| pacman_vercmp(installed, repository))
}

fn valid_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'@' | b'.' | b'_' | b'+' | b'-'))
}

fn valid_version(version: &str) -> bool {
    if version.len() > 128 {
        return false;
    }
    let mut version_text = version;
    if let Some((epoch, release)) = version.split_once(':') {
        if epoch.is_empty() || !epoch.bytes().all(|c| c.is_ascii_digit()) {
            return false;
        }
        version_text = release;
    }
    let Some((vers, pkgrel)) = version_text.split_once('-') else {
        return false;
    };
    let number = |value: &str| !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit());
    !vers.is_empty()
        && vers
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'+' | b'~'))
        && pkgrel.split_once('.').map_or_else(
            || number(pkgrel),
            |(major, minor)| number(major) && number(minor),
        )
}

fn parse_sync_time(data: &[u8], now: OffsetDateTime) -> Result<OffsetDateTime, Error> {
    let text = std::str::from_utf8(data)
        .map_err(|_| Error::Invalid)?
        .trim();
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_digit()) {
        return Err(Error::Invalid);
    }
    let stamp = text.parse().map_err(|_| Error::Invalid)?;
    let synced = OffsetDateTime::from_unix_timestamp(stamp).map_err(|_| Error::Invalid)?;
    if synced <= now - TimeDuration::hours(24) || synced > now + TimeDuration::minutes(5) {
        return Err(Error::Stale);
    }
    Ok(synced)
}

fn field<'a>(content: &'a str, tag: &str) -> Result<&'a str, Error> {
    let mut blocks = content.split("\n\n").filter_map(|block| {
        let (name, value) = block.split_once('\n')?;
        (name == tag).then_some(value)
    });
    let value = blocks.next().ok_or(Error::Invalid)?;
    if blocks.next().is_some() || value.is_empty() || value.contains('\n') {
        return Err(Error::Invalid);
    }
    Ok(value)
}

fn parse_repository(
    data: &[u8],
    repository: &'static str,
) -> Result<BTreeMap<String, Package>, Error> {
    let decoder = MultiGzDecoder::new(data).take(EXPANDED_LIMIT + 1);
    let mut archive = tar::Archive::new(decoder);
    let mut packages = BTreeMap::new();
    for (index, entry) in archive.entries()?.raw(true).enumerate() {
        if index >= ENTRY_LIMIT {
            return Err(Error::Limit);
        }
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() {
            return Err(Error::Invalid);
        }
        if entry.size() > RECORD_LIMIT {
            return Err(Error::Limit);
        }
        let mut desc = String::new();
        entry.read_to_string(&mut desc)?;
        let name = field(&desc, "%NAME%")?;
        let version = field(&desc, "%VERSION%")?;
        let arch = field(&desc, "%ARCH%")?;
        if !valid_name(name) || !valid_version(version) || !matches!(arch, "any" | "x86_64") {
            return Err(Error::Invalid);
        }
        if entry.path_bytes().as_ref() != format!("{name}-{version}/desc").as_bytes() {
            return Err(Error::Invalid);
        }
        let package = Package {
            version: version.into(),
            repository,
        };
        if packages.insert(name.into(), package).is_some() {
            return Err(Error::Invalid);
        }
    }
    // Consume any padding and validate the gzip trailer even after tar finds its end marker.
    let mut decoder = archive.into_inner();
    io::copy(&mut decoder, &mut io::sink())?;
    if decoder.limit() == 0 {
        return Err(Error::Limit);
    }
    if packages.is_empty() {
        return Err(Error::Invalid);
    }
    Ok(packages)
}

async fn fetch(client: &Client, relative: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let mut response = client
        .get(format!("{MIRROR}{relative}"))
        .send()
        .await
        .map_err(|_| Error::Http)?;
    if response.status() != StatusCode::OK {
        return Err(Error::Http);
    }
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(Error::Limit);
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Http)? {
        if chunk.len() > limit - data.len() {
            return Err(Error::Limit);
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn load(client: &Client) -> Result<(OffsetDateTime, BTreeMap<String, Package>), Error> {
    let before = fetch(client, "lastsync", 64).await?;
    let synced = parse_sync_time(&before, OffsetDateTime::now_utc())?;
    let mut all = BTreeMap::new();
    for repository in REPOSITORIES {
        let path = format!("{repository}/os/x86_64/{repository}.db");
        let data = fetch(client, &path, COMPRESSED_LIMIT).await?;
        let parsed = tokio::task::spawn_blocking(move || parse_repository(&data, repository))
            .await
            .map_err(|_| Error::Invalid)??;
        // pacman prefers an earlier repository when package names overlap.
        for (name, package) in parsed {
            all.entry(name).or_insert(package);
        }
    }
    let after = fetch(client, "lastsync", 64).await?;
    if parse_sync_time(&after, OffsetDateTime::now_utc())? != synced {
        return Err(Error::SyncChanged);
    }
    Ok((synced, all))
}

async fn publish(
    pool: &PgPool,
    synced: OffsetDateTime,
    packages: &BTreeMap<String, Package>,
) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    let previous: Option<OffsetDateTime> =
        query_scalar("SELECT watermark FROM catalog.source_state WHERE source = $1 FOR UPDATE")
            .bind(SOURCE)
            .fetch_one(&mut *tx)
            .await?;
    if previous.is_some_and(|previous| previous > synced) {
        return Err(Error::Stale);
    }

    let names: Vec<&str> = packages.keys().map(String::as_str).collect();
    let versions: Vec<&str> = packages
        .values()
        .map(|package| package.version.as_str())
        .collect();
    let repositories: Vec<&str> = packages
        .values()
        .map(|package| package.repository)
        .collect();
    for ((names, versions), repositories) in names
        .chunks(512)
        .zip(versions.chunks(512))
        .zip(repositories.chunks(512))
    {
        query(
            "INSERT INTO catalog.arch_repository_package(name, version, repository)
             SELECT * FROM unnest($1::text[], $2::text[], $3::text[])
             ON CONFLICT (name) DO UPDATE SET version = EXCLUDED.version, repository = EXCLUDED.repository
             WHERE (arch_repository_package.version, arch_repository_package.repository)
                IS DISTINCT FROM (EXCLUDED.version, EXCLUDED.repository)",
        )
        .bind(names)
        .bind(versions)
        .bind(repositories)
        .execute(&mut *tx)
        .await?;
    }
    query(
        "DELETE FROM catalog.arch_repository_package AS package
         WHERE NOT EXISTS (
             SELECT 1 FROM unnest($1::text[]) AS snapshot(name) WHERE snapshot.name = package.name
         )",
    )
    .bind(&names)
    .execute(&mut *tx)
    .await?;
    query(
        "UPDATE catalog.source_state
         SET status = 'ready', last_success_at = now(), last_full_at = now(), watermark = $2,
             record_count = $3, changed_at = now()
         WHERE source = $1",
    )
    .bind(SOURCE)
    .bind(synced)
    .bind(i32::try_from(packages.len()).map_err(|_| Error::Limit)?)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn refresh(client: &Client, pool: &PgPool) -> Result<(), Error> {
    // A mirror sync can start while the archives are downloading. Retry the
    // whole snapshot once before marking the feed unavailable.
    let (synced, packages) = match load(client).await {
        Err(Error::SyncChanged) => load(client).await?,
        result => result?,
    };
    publish(pool, synced, &packages).await
}

fn mirror_client() -> Result<Client, Error> {
    let builder = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(45));
    crate::worker_egress::configure(builder)
        .map_err(|_| Error::Http)?
        .build()
        .map_err(|_| Error::Http)
}

pub(crate) fn enabled() -> bool {
    std::env::var(ENABLED).as_deref() == Ok("true")
}

pub(crate) async fn run(pool: PgPool) {
    if !enabled() {
        return;
    }
    let Ok(client) = mirror_client() else {
        tracing::warn!(target: crate::logging::TARGET, event = "arch_repository_configuration_invalid", role = "worker");
        return;
    };
    loop {
        let started = OffsetDateTime::now_utc();
        let delay = match refresh(&client, &pool).await {
            Ok(()) => REFRESH_INTERVAL,
            Err(error) => {
                tracing::warn!(target: crate::logging::TARGET, event = "arch_repository_refresh_failed", reason = error.reason(), role = "worker");
                if let Err(error) = query(
                    "UPDATE catalog.source_state SET status = 'unavailable', last_error_at = now(), changed_at = now()
                     WHERE source = $1 AND changed_at <= $2",
                )
                .bind(SOURCE)
                .bind(started)
                .execute(&pool)
                .await
                {
                    tracing::warn!(target: crate::logging::TARGET, event = "arch_repository_status_failed", reason = Error::Database(error).reason(), role = "worker");
                }
                RETRY_INTERVAL
            }
        };
        tokio::time::sleep(delay).await;
    }
}

#[cfg(test)]
mod tests;

//! Anonymous, revision-pinned reads from the public StackWatch repository.

use axum::http::{StatusCode, header};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use sqlx::{query, query_scalar};
use url::Url;

use super::{Console, allowed_path};

pub(super) const REPOSITORY: &str = "https://api.github.com/repos/gen-skeptic/StackWatch/";
pub(super) const MAX_SOURCE_BYTES: usize = 32_768;
const MAX_RESPONSE_BYTES: usize = 65_536;

#[derive(Debug)]
pub(super) enum SourceError {
    Unavailable,
    RateLimited,
}

impl From<sqlx::Error> for SourceError {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

pub(super) async fn read(state: &Console, path: &str) -> Result<String, SourceError> {
    if !allowed_path(path) {
        return Err(SourceError::Unavailable);
    }
    let commit = head(state).await?;
    if let Some(cached) =
        query_scalar("SELECT contents FROM agents.source_cache WHERE commit_sha=$1 AND path=$2")
            .bind(&commit)
            .bind(path)
            .fetch_optional(&state.pool)
            .await?
    {
        return Ok(cached);
    }

    let mut url = state
        .repository_endpoint
        .join("contents/")
        .expect("fixed route");
    url.path_segments_mut()
        .map_err(|_| SourceError::Unavailable)?
        .pop_if_empty()
        .extend(path.split('/'));
    url.query_pairs_mut().append_pair("ref", &commit);
    let value = github_json(state, url).await?;
    let contents = decode_file(value, path).ok_or(SourceError::Unavailable)?;

    let mut tx = state.pool.begin().await?;
    query("SELECT pg_catalog.pg_advisory_xact_lock(731296105161925)")
        .execute(&mut *tx)
        .await?;
    query(
        "INSERT INTO agents.source_cache (commit_sha,path,contents) VALUES ($1,$2,$3)
           ON CONFLICT (commit_sha,path) DO NOTHING",
    )
    .bind(&commit)
    .bind(path)
    .bind(&contents)
    .execute(&mut *tx)
    .await?;
    query(
        "DELETE FROM agents.source_cache WHERE (commit_sha,path) IN (
               SELECT commit_sha,path FROM agents.source_cache
               ORDER BY cached_at DESC, commit_sha, path OFFSET 256
           )",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(contents)
}

async fn head(state: &Console) -> Result<String, SourceError> {
    if let Some(cached) = query_scalar(
        "SELECT commit_sha FROM agents.source_head WHERE observed_at >= pg_catalog.now()-interval '5 minutes'",
    )
    .fetch_optional(&state.pool)
    .await?
    {
        return Ok(cached);
    }

    let url = state
        .repository_endpoint
        .join("git/ref/heads/main")
        .expect("fixed route");
    let head = github_json(state, url).await?;
    let Some(commit) = head["object"]["sha"].as_str().filter(|sha| {
        matches!(sha.len(), 40 | 64)
            && sha
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }) else {
        return Err(SourceError::Unavailable);
    };
    if head["ref"] != "refs/heads/main" || head["object"]["type"] != "commit" {
        return Err(SourceError::Unavailable);
    }
    query(
        "INSERT INTO agents.source_head (commit_sha) VALUES ($1)
         ON CONFLICT (singleton) DO UPDATE
            SET commit_sha=EXCLUDED.commit_sha, observed_at=EXCLUDED.observed_at",
    )
    .bind(commit)
    .execute(&state.pool)
    .await?;
    Ok(commit.into())
}

fn decode_file(value: Value, path: &str) -> Option<String> {
    if value["type"] != "file" || value["encoding"] != "base64" || value["path"] != path {
        return None;
    }
    let encoded: String = value["content"]
        .as_str()?
        .split_ascii_whitespace()
        .collect();
    let bytes = STANDARD.decode(encoded).ok()?;
    if bytes.len() > MAX_SOURCE_BYTES || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

async fn github_json(state: &Console, url: Url) -> Result<Value, SourceError> {
    let mut response = state
        .client
        .get(url)
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| SourceError::Unavailable)?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS
        || (response.status() == StatusCode::FORBIDDEN
            && (response.headers().contains_key(header::RETRY_AFTER)
                || response
                    .headers()
                    .get("x-ratelimit-remaining")
                    .is_some_and(|value| value == "0")))
    {
        return Err(SourceError::RateLimited);
    }
    if !response.status().is_success() {
        return Err(SourceError::Unavailable);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| SourceError::Unavailable)?
    {
        if chunk.len() > MAX_RESPONSE_BYTES.saturating_sub(bytes.len()) {
            return Err(SourceError::Unavailable);
        }
        bytes.extend(chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| SourceError::Unavailable)
}

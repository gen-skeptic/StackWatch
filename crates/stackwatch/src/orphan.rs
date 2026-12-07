//! Bounded account reconciliation for the separately provisioned orphan role.
//! The web and ordinary worker roles cannot call it with their database users.

use std::collections::HashSet;
use std::str::FromStr;
use std::time::Duration;

use reqwest::{Client, Method, StatusCode, Url, redirect::Policy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction, query, query_scalar};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

const PATH_PREFIX: &str = "stackwatch/";
const USER_ENDPOINT: &str = "/api/v3/core/users/";
const PAGE_SIZE: usize = 100;
const MAX_USERS: usize = 10_000;
const MAX_BODY: usize = 2 * 1024 * 1024;
const MIN_AGE: time::Duration = time::Duration::hours(24);

#[derive(Clone, Copy, Debug)]
pub enum SubjectField {
    Uid,
    Uuid,
    Pk,
}

impl FromStr for SubjectField {
    type Err = OrphanError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "uid" => Ok(Self::Uid),
            "uuid" => Ok(Self::Uuid),
            "pk" => Ok(Self::Pk),
            _ => Err(OrphanError::Configuration),
        }
    }
}

pub struct OrphanConfig {
    issuer: Url,
    token: String,
    field: SubjectField,
    excluded_groups: [Uuid; 2],
    fingerprint: String,
    allow_apply: bool,
}

impl OrphanConfig {
    /// The subject field and group IDs come from approved identity deployment
    /// verification. Issue the job token only once its scope has been checked.
    pub fn new(
        issuer: &str,
        token: String,
        field: SubjectField,
        mut excluded_groups: [Uuid; 2],
        image_revision: &str,
        allow_apply: bool,
    ) -> Result<Self, OrphanError> {
        let issuer = Url::parse(issuer).map_err(|_| OrphanError::Configuration)?;
        if issuer.scheme() != "https"
            || issuer.host_str().is_none()
            || !issuer.username().is_empty()
            || issuer.password().is_some()
            || issuer.query().is_some()
            || issuer.fragment().is_some()
            || !issuer.path().starts_with("/application/o/")
            || token.is_empty()
            || token.len() > 4096
            || !token.bytes().all(|byte| byte.is_ascii_graphic())
            || excluded_groups[0].is_nil()
            || excluded_groups[1].is_nil()
            || excluded_groups[0] == excluded_groups[1]
            || image_revision.is_empty()
            || image_revision.len() > 128
        {
            return Err(OrphanError::Configuration);
        }
        excluded_groups.sort_unstable();
        let mut fingerprint = Sha256::new();
        let parameters = format!(
            "orphan-v1\n{issuer}\n{PATH_PREFIX}\n{field:?}\n{}\n{}\n{image_revision}\n{allow_apply}\ncap:5:2\nshrink:10",
            excluded_groups[0], excluded_groups[1]
        );
        fingerprint.update(parameters.as_bytes());
        fingerprint.update(Sha256::digest(token.as_bytes()));
        let fingerprint: String = fingerprint
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(Self {
            issuer,
            token,
            field,
            excluded_groups,
            fingerprint,
            allow_apply,
        })
    }

    fn endpoint(&self, path: &str) -> Url {
        let mut target = self.issuer.clone();
        target.set_path(path);
        target
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrphanError {
    Configuration,
    Database,
    Busy,
}

impl std::fmt::Display for OrphanError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(match self {
            Self::Configuration => "orphan check configuration is invalid",
            Self::Database => "orphan check database is unavailable",
            Self::Busy => "orphan check is already running",
        })
    }
}

impl std::error::Error for OrphanError {}

#[derive(Debug, Default, Serialize)]
pub struct OrphanRun {
    pub subjects: usize,
    pub external: usize,
    pub excluded: usize,
    pub candidates: usize,
    pub deleted: usize,
    pub dry_run: bool,
    pub outcome: &'static str,
    pub reason: &'static str,
}

#[derive(Deserialize)]
struct Page {
    results: Vec<DirectoryUser>,
    pagination: Pagination,
}

#[derive(Deserialize)]
struct Pagination {
    next: usize,
    current: usize,
    count: usize,
}

#[derive(Deserialize)]
struct DirectoryUser {
    pk: u64,
    uid: String,
    uuid: String,
    path: String,
    #[serde(rename = "type")]
    kind: String,
    groups: Vec<String>,
    date_joined: String,
    is_superuser: bool,
}

impl DirectoryUser {
    fn subject(&self, field: SubjectField) -> String {
        match field {
            SubjectField::Uid => self.uid.clone(),
            SubjectField::Uuid => self.uuid.clone(),
            SubjectField::Pk => self.pk.to_string(),
        }
    }

    fn eligible(&self, config: &OrphanConfig, now: OffsetDateTime) -> Result<bool, &'static str> {
        if self.pk == 0 {
            return Err("invalid-directory-user");
        }
        if self.kind != "external" || !self.path.starts_with(PATH_PREFIX) || self.is_superuser {
            return Ok(false);
        }
        let joined = OffsetDateTime::parse(&self.date_joined, &Rfc3339)
            .map_err(|_| "invalid-directory-age")?;
        let groups = self
            .groups
            .iter()
            .map(|group| Uuid::parse_str(group))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "invalid-directory-groups")?;
        Ok(now - joined >= MIN_AGE
            && groups
                .iter()
                .all(|group| !config.excluded_groups.contains(group)))
    }
}

async fn read_json<T: serde::de::DeserializeOwned>(
    client: &Client,
    url: Url,
    token: &str,
) -> Result<T, &'static str> {
    let mut response = client
        .get(url)
        .bearer_auth(token)
        .header("accept", "application/json")
        .send()
        .await
        .map_err(|_| "directory-unavailable")?;
    if response.status() != StatusCode::OK {
        return Err("directory-response-refused");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "directory-unavailable")?
    {
        if body.len() + chunk.len() > MAX_BODY {
            return Err("directory-response-limit");
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| "directory-response-invalid")
}

async fn directory(
    client: &Client,
    config: &OrphanConfig,
) -> Result<Vec<DirectoryUser>, &'static str> {
    let mut users = Vec::new();
    let mut ids = HashSet::new();
    let mut expected_count = None;

    for number in 1..=(MAX_USERS / PAGE_SIZE) {
        let mut url = config.endpoint(USER_ENDPOINT);
        url.query_pairs_mut()
            .append_pair("type", "external")
            .append_pair("path_startswith", PATH_PREFIX)
            .append_pair("include_groups", "true")
            .append_pair("include_roles", "false")
            .append_pair("ordering", "pk")
            .append_pair("page", &number.to_string())
            .append_pair("page_size", &PAGE_SIZE.to_string());
        let page: Page = read_json(client, url, &config.token).await?;
        if page.pagination.current != number
            || page.pagination.count > MAX_USERS
            || page.results.len() > PAGE_SIZE
            || expected_count.is_some_and(|count| count != page.pagination.count)
        {
            return Err("directory-pagination-invalid");
        }
        expected_count = Some(page.pagination.count);
        for user in page.results {
            if user.kind != "external"
                || !user.path.starts_with(PATH_PREFIX)
                || !ids.insert(user.pk)
            {
                return Err("directory-scope-invalid");
            }
            users.push(user);
        }
        if page.pagination.next == 0 {
            return if users.len() == page.pagination.count {
                Ok(users)
            } else {
                Err("directory-count-mismatch")
            };
        }
        if page.pagination.next != number + 1 {
            return Err("directory-pagination-invalid");
        }
    }
    Err("directory-size-limit")
}

fn broken_population(count: usize, previous: Option<usize>) -> bool {
    count == 0 || previous.is_some_and(|before| count * 10 < before * 9)
}

fn cap_exceeded(candidates: usize, external: usize) -> bool {
    candidates > std::cmp::max(5, external * 2 / 100)
}

fn checked_subject(user: &DirectoryUser, field: SubjectField) -> Result<String, &'static str> {
    let subject = user.subject(field);
    if subject.is_empty()
        || subject.len() > 255
        || !subject.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err("directory-subject-invalid");
    }
    Ok(subject)
}

fn candidates<'a>(
    config: &OrphanConfig,
    now: OffsetDateTime,
    subjects: &HashSet<String>,
    users: &'a [DirectoryUser],
    result: &mut OrphanRun,
) -> Result<Vec<(&'a DirectoryUser, String)>, &'static str> {
    let mut distinct = HashSet::new();
    let mut candidates = Vec::new();
    for user in users {
        let subject = checked_subject(user, config.field)?;
        if !distinct.insert(subject.clone()) {
            return Err("directory-subject-ambiguous");
        }
        if !user.eligible(config, now)? {
            result.excluded += 1;
        } else if !subjects.contains(&subject) {
            candidates.push((user, subject));
        }
    }
    Ok(candidates)
}

async fn compare_and_delete(
    client: &Client,
    config: &OrphanConfig,
    tx: &mut Transaction<'_, Postgres>,
    candidates: Vec<(&DirectoryUser, String)>,
    result: &mut OrphanRun,
) -> Result<(), &'static str> {
    for (candidate, subject) in candidates {
        let endpoint = config.endpoint(&format!("{USER_ENDPOINT}{}/", candidate.pk));
        let current: DirectoryUser = read_json(client, endpoint.clone(), &config.token).await?;
        // Recheck the candidate and database immediately before each deletion.
        // The two systems cannot provide an atomic cross-service transaction.
        if current.pk != candidate.pk
            || current.subject(config.field) != subject
            || current.uuid != candidate.uuid
            || current.path != candidate.path
            || !current.eligible(config, OffsetDateTime::now_utc())?
        {
            return Err("directory-candidate-changed");
        }
        let exists: bool = query_scalar(
            "SELECT EXISTS (SELECT 1 FROM app.v_identity_subjects WHERE idp_issuer = $1 AND idp_subject = $2)",
        ).bind(config.issuer.as_str())
         .bind(&subject)
         .fetch_one(&mut **tx)
         .await
         .map_err(|_| "subject-recheck-unavailable")?;
        if exists {
            continue;
        }
        let response = client
            .request(Method::DELETE, endpoint)
            .bearer_auth(&config.token)
            .send()
            .await
            .map_err(|_| "directory-delete-unavailable")?;
        if response.status() != StatusCode::NO_CONTENT {
            return Err("directory-delete-refused");
        }
        result.deleted += 1;
    }
    Ok(())
}

fn record_failure(result: &mut OrphanRun, reason: &'static str) {
    result.outcome = "aborted";
    result.reason = reason;
}

fn dry_run_required(config: &OrphanConfig, verified_runs: u64) -> bool {
    !config.allow_apply || verified_runs < 2
}

pub async fn run_configured(
    database: crate::config::DatabaseUrl,
    config: &OrphanConfig,
) -> Result<OrphanRun, OrphanError> {
    run(&crate::database::serving_pool(database), config).await
}

pub async fn run(pool: &PgPool, config: &OrphanConfig) -> Result<OrphanRun, OrphanError> {
    let started_at = OffsetDateTime::now_utc();
    let mut tx = pool.begin().await.map_err(|_| OrphanError::Database)?;
    let role: String = query_scalar("SELECT current_user::text")
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| OrphanError::Database)?;
    if role != "sw_orphan" {
        return Err(OrphanError::Configuration);
    }
    let locked: bool =
        query_scalar("SELECT pg_catalog.pg_try_advisory_xact_lock(7695490183384051619)")
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| OrphanError::Database)?;
    if !locked {
        return Err(OrphanError::Busy);
    }

    let previous: Option<serde_json::Value> = query_scalar(
        "SELECT details FROM ops.job_run WHERE job = 'orphan-check'
            AND outcome IN ('complete', 'dry-run') ORDER BY finished_at DESC, id DESC LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| OrphanError::Database)?;
    let fingerprint_unchanged = previous
        .as_ref()
        .and_then(|doc| doc["configuration"].as_str())
        == Some(config.fingerprint.as_str());
    let previous_population = previous
        .as_ref()
        .and_then(|doc| doc["subjects"].as_u64())
        .and_then(|value| usize::try_from(value).ok());
    let verified_runs = previous
        .as_ref()
        .filter(|_| fingerprint_unchanged)
        .and_then(|doc| doc["verified_runs"].as_u64())
        .unwrap_or_default()
        .min(2);
    let mut result = OrphanRun {
        dry_run: dry_run_required(config, verified_runs),
        outcome: "complete",
        reason: "ok",
        ..OrphanRun::default()
    };
    let operation = perform(
        config,
        &mut tx,
        started_at,
        previous_population,
        &mut result,
    );
    match tokio::time::timeout(Duration::from_secs(8 * 60), operation).await {
        Ok(Ok(())) if result.dry_run => result.outcome = "dry-run",
        Ok(Ok(())) => {}
        Ok(Err(reason)) => record_failure(&mut result, reason),
        Err(_) => record_failure(&mut result, "run-time-limit"),
    }

    let mut details = serde_json::to_value(&result).map_err(|_| OrphanError::Database)?;
    details["configuration"] = serde_json::Value::String(config.fingerprint.clone());
    details["verified_runs"] = (verified_runs + u64::from(result.outcome == "dry-run"))
        .min(2)
        .into();
    query("INSERT INTO ops.job_run (job, started_at, outcome, details) VALUES ('orphan-check', $1, $2, $3)")
        .bind(started_at)
        .bind(result.outcome)
        .bind(details)
        .execute(&mut *tx)
        .await
        .map_err(|_| OrphanError::Database)?;
    tx.commit().await.map_err(|_| OrphanError::Database)?;
    Ok(result)
}

async fn perform(
    config: &OrphanConfig,
    tx: &mut Transaction<'_, Postgres>,
    now: OffsetDateTime,
    previous_population: Option<usize>,
    result: &mut OrphanRun,
) -> Result<(), &'static str> {
    let subjects: HashSet<String> = query_scalar(
        "SELECT idp_subject FROM app.v_identity_subjects WHERE idp_issuer = $1 LIMIT $2",
    )
    .bind(config.issuer.as_str())
    .bind(MAX_USERS as i64 + 1)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| "subject-list-unavailable")?
    .into_iter()
    .collect();
    result.subjects = subjects.len();
    if result.subjects > MAX_USERS || broken_population(result.subjects, previous_population) {
        return Err("subject-population-breaker");
    }
    let client = Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(|_| "directory-client-unavailable")?;
    let users = directory(&client, config).await?;
    result.external = users.len();
    let candidates = candidates(config, now, &subjects, &users, result)?;
    result.candidates = candidates.len();
    if cap_exceeded(result.candidates, result.external) {
        return Err("candidate-cap-breaker");
    }
    if !result.dry_run {
        compare_and_delete(&client, config, tx, candidates, result).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::Router;
    use axum::http::{HeaderMap, Uri, header};
    use axum::response::IntoResponse;
    use axum::routing::get;
    use serde_json::json;
    use sqlx::ConnectOptions;
    use tokio::net::TcpListener;

    fn fixture_config(allow_apply: bool) -> OrphanConfig {
        OrphanConfig::new(
            "https://identity.example.test/application/o/stackwatch/",
            "synthetic-api-credential".into(),
            SubjectField::Uid,
            [Uuid::from_u128(1), Uuid::from_u128(2)],
            "synthetic-release",
            allow_apply,
        )
        .unwrap()
    }

    fn fixture_user(pk: u64, path: &str, date_joined: &str) -> DirectoryUser {
        DirectoryUser {
            pk,
            uid: format!("test-user-{pk}"),
            uuid: Uuid::from_u128(u128::from(pk)).to_string(),
            path: path.into(),
            kind: "external".into(),
            groups: Vec::new(),
            date_joined: date_joined.into(),
            is_superuser: false,
        }
    }

    #[test]
    fn protected_recent_and_matched_accounts_are_excluded() {
        let config = fixture_config(false);
        let now = OffsetDateTime::parse("2026-01-10T12:00:00Z", &Rfc3339).unwrap();
        let mut directory = vec![
            fixture_user(1, "stackwatch/external", "2026-01-01T00:00:00Z"),
            fixture_user(2, "stackwatch/external", "2026-01-10T10:00:00Z"),
            fixture_user(3, "stackwatch/external", "2026-01-01T00:00:00Z"),
            fixture_user(4, "stackwatch/external", "2026-01-01T00:00:00Z"),
            fixture_user(5, "unrelated/people", "2026-01-01T00:00:00Z"),
            fixture_user(6, "stackwatch/external", "2026-01-01T00:00:00Z"),
        ];
        directory[2]
            .groups
            .push(config.excluded_groups[0].to_string());
        directory[3].is_superuser = true;
        let subjects = HashSet::from(["test-user-1".to_owned()]);
        let mut result = OrphanRun::default();
        let planned = candidates(&config, now, &subjects, &directory, &mut result).unwrap();
        assert_eq!(result.excluded, 4);
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].0.pk, 6);
    }

    #[test]
    fn breaker_thresholds_and_explicit_dry_run() {
        assert!(broken_population(0, None));
        assert!(broken_population(89, Some(100)));
        assert!(!broken_population(90, Some(100)));
        assert!(cap_exceeded(6, 250));
        assert!(!cap_exceeded(8, 400));
        assert!(cap_exceeded(9, 400));
        assert!(dry_run_required(&fixture_config(false), 10));
        assert!(dry_run_required(&fixture_config(true), 0));
        assert!(dry_run_required(&fixture_config(true), 1));
        assert!(!dry_run_required(&fixture_config(true), 2));
        assert_ne!(
            fixture_config(false).fingerprint,
            fixture_config(true).fingerprint
        );
    }

    #[test]
    fn endpoint_stays_at_the_configured_https_origin() {
        let config = fixture_config(false);
        assert_eq!(
            config.endpoint(USER_ENDPOINT).origin(),
            config.issuer.origin()
        );
    }

    #[test]
    fn duplicate_subjects_and_invalid_groups_fail_closed() {
        let config = fixture_config(false);
        let now = OffsetDateTime::parse("2026-01-10T12:00:00Z", &Rfc3339).unwrap();
        let mut duplicate = fixture_user(2, "stackwatch/user", "2026-01-01T00:00:00Z");
        duplicate.uid = "test-user-1".into();
        let directory = [
            fixture_user(1, "stackwatch/user", "2026-01-01T00:00:00Z"),
            duplicate,
        ];
        let mut result = OrphanRun::default();
        assert!(matches!(
            candidates(&config, now, &HashSet::new(), &directory, &mut result),
            Err("directory-subject-ambiguous")
        ));
        let mut invalid = fixture_user(3, "stackwatch/user", "2026-01-01T00:00:00Z");
        invalid.groups.push("invalid".into());
        assert_eq!(
            invalid.eligible(&config, now),
            Err("invalid-directory-groups")
        );
    }

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn reads_only_the_scoped_directory_and_records_dry_runs(
        admin: PgPool,
    ) -> sqlx::Result<()> {
        sqlx::raw_sql(
            "DO $$ BEGIN
                EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database());
            END $$",
        )
        .execute(&admin)
        .await?;
        let seed =
            std::env::var("STACKWATCH_TEST_ROLE_PASSWORD").expect("load database role fixtures");
        let role_options = |role: &str| {
            (*admin.connect_options())
                .clone()
                .username(role)
                .password(&format!("{seed}-{role}"))
        };
        let migrator = role_options("sw_migrator").to_url_lossy();
        crate::database::migrate(crate::config::DatabaseUrl::parse(migrator.as_str()).unwrap())
            .await
            .unwrap();
        let orphan = PgPool::connect_with(role_options("sw_orphan")).await?;

        let app = Router::new().route(
            USER_ENDPOINT,
            get(|headers: HeaderMap, uri: Uri| async move {
                assert_eq!(
                    headers[header::AUTHORIZATION],
                    "Bearer synthetic-api-credential"
                );
                let fields: std::collections::HashMap<_, _> =
                    url::form_urlencoded::parse(uri.query().unwrap().as_bytes()).collect();
                assert_eq!(fields["path_startswith"], PATH_PREFIX);
                assert_eq!(fields["type"], "external");
                assert_eq!(fields["include_groups"], "true");
                assert_eq!(fields["page"], "1");

                let user = |pk: u64| {
                    json!({
                        "pk": pk, "uid": format!("test-user-{pk}"),
                        "uuid": Uuid::from_u128(u128::from(pk)).to_string(), "path": "stackwatch/user",
                        "type": "external", "groups": [],
                        "date_joined": "2026-01-01T00:00:00Z", "is_superuser": false,
                    })
                };
                let response = json!({
                    "pagination": {"current": 1, "count": 2, "next": 0},
                    "results": [user(1), user(2)],
                });
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    response.to_string(),
                )
                    .into_response()
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = listener.local_addr().unwrap();
        let server = tokio::spawn(async { axum::serve(listener, app).await.unwrap() });
        let mut dry_run = fixture_config(false);
        // Only the fixture uses plain HTTP, to an in-process loopback router.
        dry_run.issuer = Url::parse(&format!("http://{origin}/application/o/stackwatch/")).unwrap();

        let empty = run(&orphan, &dry_run).await.unwrap();
        assert_eq!(empty.outcome, "aborted");
        assert_eq!(empty.reason, "subject-population-breaker");
        let issuer = dry_run.issuer.as_str();
        query("SELECT app.upsert_login($1, 'test-user-1')")
            .bind(issuer)
            .execute(&admin)
            .await?;
        let valid = run(&orphan, &dry_run).await.unwrap();
        assert!(valid.dry_run);
        assert_eq!(valid.outcome, "dry-run");
        assert_eq!(valid.subjects, 1);
        assert_eq!(valid.external, 2);
        assert_eq!(valid.candidates, 1);
        assert_eq!(valid.deleted, 0);

        let mut configured_apply = fixture_config(true);
        configured_apply.issuer = dry_run.issuer.clone();
        for _ in 0..2 {
            let run_in_new_epoch = run(&orphan, &configured_apply).await.unwrap();
            assert!(run_in_new_epoch.dry_run);
            assert_eq!(run_in_new_epoch.outcome, "dry-run");
        }
        let new_epoch = run(&orphan, &dry_run).await.unwrap();
        assert_eq!(new_epoch.outcome, "dry-run");
        let runs: Vec<(String, i64)> = sqlx::query_as(
            "SELECT outcome, (details->>'verified_runs')::bigint FROM ops.job_run
                ORDER BY finished_at, id",
        )
        .fetch_all(&orphan)
        .await?;
        assert_eq!(
            runs,
            [
                ("aborted".into(), 0),
                ("dry-run".into(), 1),
                ("dry-run".into(), 1),
                ("dry-run".into(), 2),
                ("dry-run".into(), 1),
            ],
        );
        server.abort();
        orphan.close().await;
        Ok(())
    }
}

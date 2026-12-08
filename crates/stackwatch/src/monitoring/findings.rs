//! Match one queued subject at a time using only its local catalog snapshot.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction, query, query_as, query_scalar, types::Json};
use time::{Date, Duration, OffsetDateTime};
use uuid::Uuid;

use super::device_lifecycle;
use super::evaluate::{Evaluation, Version, cycle_matches, docker_cycle, evaluate};
use super::feeds::Conditions;
use super::{Ecosystem, Error, Result};

const EVALUATOR: i32 = 3;
const SERIAL_MATCH_LOCK: i64 = 3_272_614_372;
// Cover the full configured notification window. The outbox applies each member's lead time.
const EOL_LEAD: Duration = Duration::days(365);

#[derive(sqlx::FromRow)]
struct Job {
    subject_kind: String,
    subject_key: String,
    generation: i64,
}

#[derive(sqlx::FromRow)]
struct Item {
    id: Uuid,
    item_key: String,
    raw_name: String,
    version_spec: String,
    version_resolved: Option<String>,
    ecosystem: String,
    package_key: Option<String>,
    product: Option<Uuid>,
    docker: bool,
    device_scope: Option<String>,
    baseline_import: bool,
    first_evaluated_at: Option<OffsetDateTime>,
    rebaseline_started_at: Option<OffsetDateTime>,
    created_at: OffsetDateTime,
    removed: bool,
}

#[derive(sqlx::FromRow)]
struct OsV {
    id: String,
    subject: String,
    title: String,
    license: String,
    bootstrap: bool,
    introduced_at: OffsetDateTime,
    published: Option<OffsetDateTime>,
    modified: OffsetDateTime,
    missing: bool,
    withdrawn: bool,
    conditions: Json<Vec<Conditions>>,
    kev_title: Option<String>,
    kev_id: Option<String>,
    kev_bootstrap: Option<bool>,
    kev_introduced_at: Option<OffsetDateTime>,
}

#[derive(sqlx::FromRow)]
struct ProductRelease {
    key: String,
    name: String,
    cycle: String,
    eol_from: Option<Date>,
    is_eol: Option<bool>,
    released_on: Option<Date>,
    bootstrap: bool,
    introduced_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Kev {
    cve_id: String,
    title: String,
    bootstrap: bool,
    introduced_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct PriorFinding {
    id: Uuid,
    kind: String,
    subject_key: String,
    canonical: String,
    state: String,
    evidence: Json<Value>,
    ack_note: Option<String>,
    ack_by: Option<Uuid>,
}

struct Finding {
    kind: &'static str,
    subject: String,
    confidence: &'static str,
    evidence: Value,
    bootstrap: bool,
    introduced_at: OffsetDateTime,
    opened_event: &'static str,
}

impl Finding {
    fn key(&self) -> (String, bool) {
        (self.subject.clone(), self.kind == "malware")
    }

    fn rank(&self) -> u8 {
        match self.kind {
            "malware" => 1,
            "kev" => 2,
            "vuln" => 3,
            _ => 4,
        }
    }
}

pub(super) async fn process_next(pool: &PgPool, now: OffsetDateTime) -> Result<bool> {
    let mut tx = pool.begin().await?;
    query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    let locked: bool = query_scalar("SELECT pg_catalog.pg_try_advisory_xact_lock($1)")
        .bind(SERIAL_MATCH_LOCK)
        .fetch_one(&mut *tx)
        .await?;
    if !locked {
        return Ok(false);
    }
    start_evaluator_run(&mut tx, EVALUATOR).await?;
    let job = query_as(
        "SELECT subject_kind, subject_key, generation FROM ops.match_job
          WHERE enqueued_at <= pg_catalog.now()
          ORDER BY enqueued_at, subject_kind, subject_key LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(job): Option<Job> = job else {
        tx.commit().await?;
        return Ok(false);
    };
    if let Err(error) = process_job(&mut tx, &job, now).await {
        tx.rollback().await?;
        // A malformed or momentarily locked subject cannot block the queue behind it.
        query(
            "UPDATE ops.match_job
                SET attempts = least(attempts + 1, 10),
                    enqueued_at = pg_catalog.now() + make_interval(secs => 2 ^ least(attempts, 8))
              WHERE subject_kind = $1 AND subject_key = $2 AND generation = $3",
        )
        .bind(&job.subject_kind)
        .bind(&job.subject_key)
        .bind(job.generation)
        .execute(pool)
        .await?;
        return Err(error);
    }
    query("DELETE FROM ops.match_job WHERE subject_kind = $1 AND subject_key = $2 AND generation = $3")
        .bind(&job.subject_kind).bind(&job.subject_key).bind(job.generation)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(true)
}

pub(super) async fn start_evaluator_run(
    tx: &mut Transaction<'_, Postgres>,
    version: i32,
) -> Result<()> {
    query(
        "WITH new_run AS (
             INSERT INTO ops.evaluator_run (evaluator) VALUES ($1)
             ON CONFLICT (evaluator) DO NOTHING RETURNING evaluator
         )
         INSERT INTO ops.match_job (subject_kind, subject_key)
         SELECT DISTINCT
                CASE WHEN item.package_key IS NOT NULL THEN 'package'
                     WHEN item.product_id IS NOT NULL THEN 'product' ELSE 'item' END,
                COALESCE(item.ecosystem || ':' || item.package_key, item.product_id::text, item.id::text)
           FROM new_run CROSS JOIN app.stack_item AS item
           LEFT JOIN app.stack_import AS batch ON batch.id = item.import_id
          WHERE item.removed_at IS NULL
            AND (item.evaluated_with < new_run.evaluator
                 OR (item.evaluated_with IS NULL AND batch.kind='device'
                     AND item.kind='product' AND item.scope IN ('software','kernel')))
         ON CONFLICT (subject_kind, subject_key) DO NOTHING",
    )
    .bind(version)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn process_job(
    tx: &mut Transaction<'_, Postgres>,
    job: &Job,
    now: OffsetDateTime,
) -> Result<()> {
    let (ecosystem, package_key) = if job.subject_kind == "package" {
        job.subject_key.split_once(':').ok_or(Error::Invalid)?
    } else {
        ("", "")
    };
    let target = if job.subject_kind != "package" {
        Some(Uuid::parse_str(&job.subject_key).map_err(|_| Error::Invalid)?)
    } else {
        None
    };
    let mut after = Uuid::nil();
    loop {
        let items: Vec<Item> = query_as(
            "SELECT item.id, item.item_key, item.raw_name, item.version_spec, item.version_resolved, item.ecosystem,
                    item.package_key, COALESCE(item.product_id, docker.product_id) AS product,
                    (item.kind='product' AND item.import_id IS NOT NULL) AS docker,
                    CASE WHEN batch.kind='device' AND item.kind='product' THEN item.scope END AS device_scope,
                    COALESCE(batch.baseline, false) AS baseline_import,
                    item.first_evaluated_at, evaluator.started_at AS rebaseline_started_at,
                    item.created_at, (item.removed_at IS NOT NULL) AS removed
               FROM app.stack_item AS item
               LEFT JOIN app.stack_import AS batch ON batch.id = item.import_id
               LEFT JOIN ops.evaluator_run AS evaluator ON evaluator.evaluator=$6
                    AND (item.evaluated_with < evaluator.evaluator
                         OR (item.evaluated_with IS NULL AND batch.kind='device'
                             AND item.kind='product' AND item.scope IN ('software','kernel')
                             AND item.created_at <= evaluator.started_at))
               LEFT JOIN catalog.product_docker AS docker ON item.product_id IS NULL
                    AND item.kind='product' AND item.import_id IS NOT NULL AND docker.repository=item.item_key
              WHERE item.id > $5
                AND (($1='package' AND item.ecosystem=$2 AND item.package_key=$3 AND item.removed_at IS NULL)
                 OR ($1='product' AND COALESCE(item.product_id, docker.product_id)=$4 AND item.removed_at IS NULL)
                 OR ($1='item' AND item.id=$4))
              ORDER BY item.id LIMIT 256 FOR UPDATE OF item",
        ).bind(&job.subject_kind).bind(ecosystem).bind(package_key).bind(target).bind(after).bind(EVALUATOR)
            .fetch_all(&mut **tx).await?;
        if items.is_empty() {
            break;
        }
        for item in &items {
            evaluate_item(tx, item, now).await?;
            after = item.id;
        }
    }
    Ok(())
}

struct Matches {
    records: BTreeMap<(String, bool), Finding>,
    definitive: BTreeSet<(String, bool)>,
    uncertain: BTreeSet<(String, bool)>,
    withdrawn: BTreeSet<(String, bool)>,
    status: &'static str,
    evaluated: bool,
    released_on: Option<Date>,
}

impl Matches {
    fn empty(status: &'static str) -> Self {
        Self {
            records: BTreeMap::new(),
            definitive: BTreeSet::new(),
            uncertain: BTreeSet::new(),
            withdrawn: BTreeSet::new(),
            status,
            evaluated: false,
            released_on: None,
        }
    }

    fn record(&mut self, finding: Finding) {
        let entry = self.records.entry(finding.key());
        use std::collections::btree_map::Entry;
        match entry {
            Entry::Occupied(mut entry) if finding.rank() < entry.get().rank() => {
                entry.insert(finding);
            }
            Entry::Vacant(entry) => {
                entry.insert(finding);
            }
            Entry::Occupied(_) => {}
        }
    }
}

async fn evaluate_item(
    tx: &mut Transaction<'_, Postgres>,
    item: &Item,
    now: OffsetDateTime,
) -> Result<()> {
    let evaluated_version = item.version_resolved.as_ref().unwrap_or(&item.version_spec);
    let prior_check: Option<String> =
        query_scalar("SELECT version FROM app.item_check WHERE stack_item_id=$1")
            .bind(item.id)
            .fetch_optional(&mut **tx)
            .await?;
    let version_changed = prior_check
        .as_ref()
        .is_some_and(|version| version != evaluated_version);
    let prior: Vec<PriorFinding> = query_as(
        "SELECT finding.id, finding.kind, finding.subject_key, finding.state, finding.evidence,
                finding.ack_note, finding.ack_by, COALESCE(grouping.group_key, finding.subject_key) AS canonical
           FROM app.finding AS finding
           LEFT JOIN catalog.vuln_group_member AS grouping ON grouping.alias=finding.subject_key
                AND finding.kind IN ('vuln','kev','malware')
          WHERE finding.stack_item_id=$1
          ORDER BY finding.id",
    ).bind(item.id).fetch_all(&mut **tx).await?;
    if item.removed {
        for finding in prior.iter().filter(|row| row.state != "resolved") {
            resolve(tx, finding.id, "item_removed", now).await?;
        }
        query("DELETE FROM app.item_check WHERE stack_item_id=$1")
            .bind(item.id)
            .execute(&mut **tx)
            .await?;
        return Ok(());
    }
    let mut matches = if let (Some(ecosystem), Some(key)) = (
        Ecosystem::from_key(&item.ecosystem),
        item.package_key.as_deref(),
    ) {
        evaluate_package(tx, item, ecosystem, key).await?
    } else if let Some(product) = item.product {
        evaluate_product(tx, item, product, now.date(), None).await?
    } else if let Some(release) = item
        .device_scope
        .as_deref()
        .zip(item.version_resolved.as_deref())
        .and_then(|(scope, version)| device_lifecycle::identify(scope, &item.raw_name, version))
    {
        let product = query_scalar("SELECT id FROM catalog.product WHERE key=$1")
            .bind(release.product)
            .fetch_optional(&mut **tx)
            .await?;
        if let Some(product) = product {
            evaluate_product(tx, item, product, now.date(), Some(release.version)).await?
        } else {
            Matches::empty("partly_checked")
        }
    } else {
        Matches::empty("not_matched")
    };
    for matched in matches.records.values_mut() {
        matched.evidence["inventory_version"] = json!(&item.version_spec);
        matched.evidence["evaluated_version"] = json!(evaluated_version);
    }
    reconcile(tx, item, &prior, &matches, version_changed, now).await?;
    query(
        "INSERT INTO app.item_check (stack_item_id, checked_at, status, version, evaluator, released_on)
             VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (stack_item_id) DO UPDATE
             SET checked_at=EXCLUDED.checked_at,status=EXCLUDED.status,
                 version=EXCLUDED.version,evaluator=EXCLUDED.evaluator,released_on=EXCLUDED.released_on",
    )
    .bind(item.id)
    .bind(now)
    .bind(matches.status)
    .bind(evaluated_version)
    .bind(EVALUATOR)
    .bind(matches.released_on)
    .execute(&mut **tx)
    .await?;
    if matches.evaluated {
        query(
            "UPDATE app.stack_item SET first_evaluated_at=COALESCE(first_evaluated_at,$2), evaluated_with=$3
             WHERE id=$1 AND (first_evaluated_at IS NULL OR evaluated_with IS DISTINCT FROM $3)",
        ).bind(item.id).bind(now).bind(EVALUATOR).execute(&mut **tx).await?;
    }
    Ok(())
}

async fn fresh(tx: &mut Transaction<'_, Postgres>, source: &str, hours: i32) -> Result<bool> {
    Ok(query_scalar(
        "SELECT status='ready' AND COALESCE(last_success_at > pg_catalog.now() -
                make_interval(hours => $2),false) FROM catalog.source_state WHERE source=$1",
    )
    .bind(source)
    .bind(hours)
    .fetch_one(&mut **tx)
    .await?)
}

async fn evaluate_package(
    tx: &mut Transaction<'_, Postgres>,
    item: &Item,
    ecosystem: Ecosystem,
    key: &str,
) -> Result<Matches> {
    let osv_fresh = fresh(tx, ecosystem.source(), 3).await?;
    let kev_fresh = fresh(tx, "kev", 3).await?;
    let candidates: Vec<OsV> = query_as(
        "SELECT advisory.id, COALESCE(groups.group_key,advisory.id) AS subject, advisory.title,
                advisory.license, advisory.bootstrap, advisory.introduced_at, advisory.published, advisory.modified,
                (advisory.missing_since IS NOT NULL) AS missing,
                (advisory.withdrawn IS NOT NULL) AS withdrawn, affected.conditions,
                kev.title AS kev_title, kev.cve_id AS kev_id, kev.bootstrap AS kev_bootstrap,
                kev.introduced_at AS kev_introduced_at
           FROM catalog.osv_affected AS affected
           JOIN catalog.osv_advisory AS advisory ON advisory.source=affected.source AND advisory.id=affected.advisory_id
           LEFT JOIN catalog.vuln_group_member AS groups ON groups.alias=advisory.id
           LEFT JOIN LATERAL (
                SELECT entry.title, entry.cve_id, entry.bootstrap, entry.introduced_at
                  FROM catalog.vuln_group_member AS aliases
                  JOIN catalog.kev_entry AS entry ON entry.cve_id=aliases.alias AND entry.removed_at IS NULL
                 WHERE aliases.group_key=groups.group_key
                 ORDER BY entry.cve_id LIMIT 1
           ) AS kev ON true
          WHERE affected.ecosystem=$1 AND affected.package_key IN ($2, '*')
          ORDER BY advisory.id",
    ).bind(ecosystem.key()).bind(key).fetch_all(&mut **tx).await?;
    let mut matches = Matches::empty("partly_checked");
    let exact = item.version_resolved.as_deref();
    let mut incomplete = !osv_fresh
        || !kev_fresh
        || !exact.is_some_and(|version| Version::parse(ecosystem, version).is_some());
    for candidate in candidates {
        let malware = candidate.id.starts_with("MAL-");
        let finding_key = (candidate.subject.clone(), malware);
        if candidate.withdrawn {
            if osv_fresh && !candidate.missing {
                matches.withdrawn.insert(finding_key);
            }
            continue;
        }
        incomplete |= candidate.missing;
        let unversioned =
            malware
                && candidate.conditions.0.iter().any(|conditions| {
                    conditions.ranges.is_empty() && conditions.versions.is_empty()
                });
        let evaluation = if unversioned {
            Evaluation::Affected
        } else {
            exact.map_or(Evaluation::CannotEvaluate, |version| {
                evaluate(ecosystem, version, &candidate.conditions.0, malware)
            })
        };
        match evaluation {
            Evaluation::Affected => matches.record(candidate.into_finding(malware, unversioned)),
            Evaluation::NotAffected if osv_fresh && !candidate.missing => {
                matches.definitive.insert(finding_key);
            }
            Evaluation::NotAffected | Evaluation::CannotEvaluate => {
                matches.uncertain.insert(finding_key);
                incomplete = true;
            }
        }
    }
    if !incomplete {
        matches.status = "checked";
    }
    matches.evaluated = osv_fresh && exact.is_some();
    Ok(matches)
}

impl OsV {
    fn into_finding(self, malware: bool, unversioned: bool) -> Finding {
        let kev = self.kev_id.as_deref().filter(|_| !malware);
        let (kind, title, source, url, license, bootstrap, introduced_at) = match kev {
            Some(cve) => (
                "kev",
                self.kev_title.unwrap_or(self.title),
                "CISA KEV",
                kev_url(cve),
                "CC0 1.0",
                self.kev_bootstrap.unwrap_or(self.bootstrap),
                self.kev_introduced_at.unwrap_or(self.introduced_at),
            ),
            None => (
                if malware { "malware" } else { "vuln" },
                self.title,
                "OSV",
                format!("https://osv.dev/vulnerability/{}", self.id),
                self.license.as_str(),
                self.bootstrap,
                self.introduced_at,
            ),
        };
        Finding {
            kind,
            subject: self.subject,
            confidence: if unversioned {
                "product_only"
            } else {
                "version_matched"
            },
            evidence: json!({
                "title": title,
                "source": source,
                "source_url": url,
                "license": license,
                "advisory_id": kev.unwrap_or(&self.id),
                "osv_id": self.id,
                "published": self.published.map(|date| date.date().to_string()),
                "modified": self.modified.date().to_string(),
            }),
            bootstrap,
            introduced_at,
            opened_event: "opened",
        }
    }
}

fn kev_url(cve: &str) -> String {
    format!(
        "https://www.cisa.gov/known-exploited-vulnerabilities-catalog?search_api_fulltext={cve}"
    )
}

async fn evaluate_product(
    tx: &mut Transaction<'_, Postgres>,
    item: &Item,
    product: Uuid,
    today: Date,
    upstream_version: Option<&str>,
) -> Result<Matches> {
    let eol_fresh = fresh(tx, "eol", 24).await?;
    let mut matches = Matches::empty("partly_checked");
    if upstream_version.is_some() && !eol_fresh {
        return Ok(matches);
    }
    let releases: Vec<ProductRelease> = query_as(
        "SELECT product.key, product.name, release.cycle, release.eol_from,
                release.is_eol, release.released_on, release.bootstrap, release.introduced_at
           FROM catalog.product AS product
           JOIN catalog.eol_release AS release ON release.product_id=product.id
          WHERE product.id=$1 ORDER BY char_length(release.cycle) DESC, release.cycle",
    )
    .bind(product)
    .fetch_all(&mut **tx)
    .await?;
    let mut completed = false;
    if let Some(release) = releases.into_iter().find(|release| {
        if let Some(version) = upstream_version {
            return cycle_matches(version, &release.cycle);
        }
        let reviewed = item
            .docker
            .then(|| docker_cycle(&release.key, &item.item_key, &item.version_spec))
            .flatten();
        match reviewed {
            Some(cycle) => cycle == release.cycle,
            None => item
                .version_resolved
                .as_deref()
                .is_some_and(|version| cycle_matches(version, &release.cycle)),
        }
    }) {
        if eol_fresh {
            matches.released_on = release.released_on.filter(|date| *date <= today);
        }
        let subject = format!("eol:{}:{}", release.key, release.cycle);
        let status =
            if release.eol_from.is_some_and(|date| date <= today) || release.is_eol == Some(true) {
                Some("eol_reached")
            } else if release
                .eol_from
                .is_some_and(|date| date <= today + EOL_LEAD)
            {
                Some("eol_soon")
            } else {
                None
            };
        completed = release.eol_from.is_some() || release.is_eol.is_some();
        if let Some(status) = status {
            let date = release.eol_from.map(|date| date.to_string());
            let mut evidence = json!({
                "title": format!("{} {}", release.name, release.cycle),
                "source": "endoflife.date",
                "source_url": format!("https://endoflife.date/{}", release.key),
                "license": "MIT",
                "eol_date": date,
                "status": status,
            });
            if let Some(version) = upstream_version {
                evidence["lifecycle_version"] = json!(version);
            }
            matches.record(Finding {
                kind: "eol",
                subject,
                confidence: "version_matched",
                evidence,
                bootstrap: release.bootstrap,
                introduced_at: release.introduced_at,
                opened_event: status,
            });
        } else if eol_fresh && completed {
            matches.definitive.insert((subject, false));
        }
    }
    matches.evaluated = completed && eol_fresh;
    if upstream_version.is_some() {
        if matches.evaluated && matches.records.is_empty() {
            matches.status = "lifecycle_checked";
        }
        return Ok(matches);
    }
    let kev_fresh = item.docker || fresh(tx, "kev", 3).await?;
    let mut kev_covered = item.docker;
    if !item.docker {
        kev_covered = query_scalar(
            "SELECT EXISTS (SELECT 1 FROM catalog.kev_product AS mapping
                 JOIN catalog.product AS product ON product.key=mapping.product_key
                WHERE product.id=$1)",
        )
        .bind(product)
        .fetch_one(&mut **tx)
        .await?;
        let known_kev: Vec<Kev> = query_as(
            "SELECT kev.cve_id, kev.title, kev.bootstrap, kev.introduced_at
               FROM catalog.product AS product
               JOIN catalog.kev_product AS mapping ON mapping.product_key=product.key
               JOIN catalog.kev_entry AS kev ON kev.vendor=mapping.vendor AND kev.product=mapping.product
              WHERE product.id=$1 AND kev.removed_at IS NULL",
        ).bind(product).fetch_all(&mut **tx).await?;
        for kev in known_kev {
            let subject: Option<String> =
                query_scalar("SELECT group_key FROM catalog.vuln_group_member WHERE alias=$1")
                    .bind(&kev.cve_id)
                    .fetch_optional(&mut **tx)
                    .await?;
            matches.record(Finding {
                kind: "kev",
                subject: subject.unwrap_or_else(|| kev.cve_id.clone()),
                confidence: "product_only",
                evidence: json!({
                    "title": kev.title,
                    "source": "CISA KEV",
                    "source_url": kev_url(&kev.cve_id),
                    "license": "CC0 1.0",
                    "advisory_id": kev.cve_id,
                    "basis": "Product listed as actively exploited. Check the vendor advisory for your version.",
                }),
                bootstrap: kev.bootstrap,
                introduced_at: kev.introduced_at,
                opened_event: "opened",
            });
        }
    }
    if completed && eol_fresh && kev_fresh && kev_covered {
        matches.status = "checked";
    }
    Ok(matches)
}

async fn reconcile(
    tx: &mut Transaction<'_, Postgres>,
    item: &Item,
    prior: &[PriorFinding],
    matches: &Matches,
    version_changed: bool,
    now: OffsetDateTime,
) -> Result<()> {
    let lifecycle_confirmed = matches.status == "checked"
        || (item.device_scope.is_some() && item.product.is_none() && matches.evaluated);
    let mut retained = BTreeSet::new();
    for (key, finding) in &matches.records {
        let equivalent =
            |row: &&PriorFinding| row.canonical == key.0 && (row.kind == "malware") == key.1;
        let candidates: Vec<_> = prior.iter().filter(equivalent).collect();
        // Prefer the row using the canonical identity, to avoid a uniqueness
        // conflict while alias groups merge. Bring along its latest acknowledgement.
        let existing = candidates.iter().copied().max_by_key(|row| {
            (
                row.subject_key == finding.subject && row.kind == finding.kind,
                row.state != "resolved",
                row.subject_key == finding.subject,
            )
        });
        let acknowledgement = candidates
            .iter()
            .copied()
            .find(|row| row.state == "acknowledged");
        match existing {
            Some(row) => {
                update_finding(tx, row, finding, acknowledgement).await?;
                retained.insert(row.id);
                for duplicate in candidates
                    .iter()
                    .filter(|prior| prior.id != row.id && prior.state != "resolved")
                {
                    resolve(tx, duplicate.id, "merged", now).await?;
                    retained.insert(duplicate.id);
                }
            }
            None => {
                let baseline = (item.baseline_import && item.first_evaluated_at.is_none())
                    || (finding.bootstrap && item.created_at <= finding.introduced_at)
                    || item
                        .rebaseline_started_at
                        .is_some_and(|started| finding.introduced_at < started);
                let id: Uuid = query_scalar(
                    "INSERT INTO app.finding (stack_item_id,kind,subject_key,confidence,evidence,baseline)
                     VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
                ).bind(item.id).bind(finding.kind).bind(&finding.subject).bind(finding.confidence)
                    .bind(Json(&finding.evidence)).bind(baseline).fetch_one(&mut **tx).await?;
                append_event(tx, id, 1, finding.opened_event).await?;
            }
        }
    }
    for row in prior
        .iter()
        .filter(|row| row.state != "resolved" && !retained.contains(&row.id))
    {
        let key = (row.canonical.clone(), row.kind == "malware");
        if matches.uncertain.contains(&key) {
            continue;
        }
        let evaluation_version = item.version_resolved.as_ref().unwrap_or(&item.version_spec);
        let version_changed = row
            .evidence
            .0
            .get("evaluated_version")
            .and_then(Value::as_str)
            .map_or(version_changed, |evaluated| evaluated != evaluation_version);
        let reason = if matches.withdrawn.contains(&key) && !matches.definitive.contains(&key) {
            Some("withdrawn")
        } else if matches.definitive.contains(&key)
            || (version_changed && lifecycle_confirmed && row.kind == "eol")
        {
            Some(if version_changed {
                "version_changed"
            } else {
                "advisory_changed"
            })
        } else {
            None
        };
        if let Some(reason) = reason {
            resolve(tx, row.id, reason, now).await?;
        }
    }
    Ok(())
}

async fn update_finding(
    tx: &mut Transaction<'_, Postgres>,
    existing: &PriorFinding,
    matched: &Finding,
    acknowledgement: Option<&PriorFinding>,
) -> Result<()> {
    let reopened = existing.state == "resolved";
    let escalated = matched.kind == "kev" && existing.kind == "vuln";
    let eol_reached = matched.kind == "eol"
        && matched.opened_event == "eol_reached"
        && existing.evidence.0.get("status").and_then(Value::as_str) == Some("eol_soon");
    // CISA removals should raise an operator signal instead of auto-closing or
    // downgrading a finding that still applies to this software version.
    let preserve_kev = !reopened && existing.kind == "kev" && matched.kind == "vuln";
    let mut evidence = matched.evidence.clone();
    if preserve_kev {
        evidence = existing.evidence.0.clone();
        evidence["inventory_version"] = matched.evidence["inventory_version"].clone();
        evidence["evaluated_version"] = matched.evidence["evaluated_version"].clone();
    }
    let event = if reopened {
        Some("reopened")
    } else if escalated {
        Some("escalated_to_kev")
    } else if eol_reached {
        Some("eol_reached")
    } else {
        None
    };
    let acknowledged = !reopened && acknowledgement.is_some();
    let revision: i64 = query_scalar(
        "UPDATE app.finding SET kind=$2, subject_key=$3, confidence=$4, evidence=$5,
               state=$6, resolved_at=NULL, resolved_reason=NULL, ack_note=$7, ack_by=$8,
               revision=revision+$9
          WHERE id=$1 RETURNING revision",
    )
    .bind(existing.id)
    .bind(if preserve_kev { "kev" } else { matched.kind })
    .bind(&matched.subject)
    .bind(matched.confidence)
    .bind(Json(evidence))
    .bind(if acknowledged { "acknowledged" } else { "open" })
    .bind(
        acknowledgement
            .filter(|_| acknowledged)
            .and_then(|row| row.ack_note.as_deref()),
    )
    .bind(
        acknowledgement
            .filter(|_| acknowledged)
            .and_then(|row| row.ack_by),
    )
    .bind(i64::from(event.is_some()))
    .fetch_one(&mut **tx)
    .await?;
    if let Some(event) = event {
        append_event(tx, existing.id, revision, event).await?;
    }
    Ok(())
}

async fn resolve(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    reason: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let revision: i64 = query_scalar(
        "UPDATE app.finding SET state='resolved', resolved_at=$2, resolved_reason=$3,
               revision=revision+1 WHERE id=$1 RETURNING revision",
    )
    .bind(id)
    .bind(now)
    .bind(reason)
    .fetch_one(&mut **tx)
    .await?;
    append_event(tx, id, revision, "resolved").await
}

async fn append_event(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    revision: i64,
    event: &str,
) -> Result<()> {
    query("INSERT INTO app.finding_event (finding_id,revision,event) VALUES ($1,$2,$3)")
        .bind(id)
        .bind(revision)
        .bind(event)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

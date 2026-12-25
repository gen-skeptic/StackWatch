//! Atomically publish validated feeds and schedule affected inventory.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use sqlx::{
    PgPool, Postgres, QueryBuilder, Transaction, query, query_as, query_scalar, types::Json,
};
use time::OffsetDateTime;

use super::feeds::{
    Client, EolProduct, KevRecord, OsvArchive, OsvRecord, Snapshot, docker_identifier, parse_date,
};
use super::{Ecosystem, Error, Result, record_error};

const BATCH_SIZE: usize = 128;
const SOURCE_DEADLINE: Duration = Duration::from_secs(600);
// PostgreSQL transaction-level lock distinct from the matcher and quota locks.
const FEED_LOCK: i64 = 3_272_614_371;

#[derive(PartialEq, sqlx::FromRow)]
struct Checkpoint {
    status: String,
    last_success_at: Option<OffsetDateTime>,
    last_full_at: Option<OffsetDateTime>,
    watermark: Option<OffsetDateTime>,
    etag: Option<String>,
    last_modified: Option<String>,
    record_count: i32,
    changed_at: OffsetDateTime,
}

#[derive(Clone, Copy)]
enum Source {
    Osv(Ecosystem),
    Kev,
    Eol,
}

impl Source {
    fn key(self) -> &'static str {
        match self {
            Self::Osv(ecosystem) => ecosystem.source(),
            Self::Kev => "kev",
            Self::Eol => "eol",
        }
    }
}

enum Data {
    Osv(Vec<OsvRecord>, Ecosystem, bool),
    OsvArchive(OsvArchive, Ecosystem),
    Kev(Snapshot<Vec<KevRecord>>),
    Eol(Snapshot<Vec<EolProduct>>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunKind {
    Bootstrap,
    Incremental,
    Reconcile,
}

impl RunKind {
    fn key(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::Incremental => "incremental",
            Self::Reconcile => "reconcile",
        }
    }
}

pub(super) async fn refresh(client: &Client, pool: &PgPool) {
    for source in [Source::Kev, Source::Eol]
        .into_iter()
        .chain(Ecosystem::ALL.into_iter().map(Source::Osv))
    {
        let started = OffsetDateTime::now_utc();
        let result = tokio::time::timeout(
            SOURCE_DEADLINE,
            refresh_source(client, pool, source, started),
        )
        .await
        .unwrap_or(Err(Error::Limit));
        if let Err(error) = result {
            record_error(source.key(), &error);
            if let Err(error) = record_failure(pool, source, started).await {
                record_error(source.key(), &error);
            }
        }
    }
}

async fn refresh_source(
    client: &Client,
    pool: &PgPool,
    source: Source,
    started: OffsetDateTime,
) -> Result<()> {
    let checkpoint = checkpoint(pool, source).await?;
    if matches!(source, Source::Eol)
        && checkpoint.status == "ready"
        && checkpoint
            .last_success_at
            .is_some_and(|previous| started - previous < time::Duration::hours(6))
    {
        return Ok(());
    }
    let data = match source {
        Source::Kev => Data::Kev(client.kev(checkpoint.last_modified.as_deref()).await?),
        Source::Eol => Data::Eol(client.eol(checkpoint.etag.as_deref()).await?),
        Source::Osv(ecosystem) => {
            let recently_reconciled = checkpoint
                .last_full_at
                .is_some_and(|last| started - last < time::Duration::days(7));
            let incremental = match checkpoint.watermark {
                Some(watermark) if recently_reconciled => {
                    client.osv_incremental(ecosystem, watermark).await?
                }
                _ => None,
            };
            match incremental {
                Some(records) => Data::Osv(records, ecosystem, false),
                None => Data::OsvArchive(client.osv_full(ecosystem).await?, ecosystem),
            }
        }
    };
    publish(pool, source, &checkpoint, started, data).await
}

async fn checkpoint(pool: &PgPool, source: Source) -> Result<Checkpoint> {
    Ok(query_as(
        "SELECT status, last_success_at, last_full_at, watermark, etag,
                last_modified, record_count, changed_at
           FROM catalog.source_state WHERE source = $1",
    )
    .bind(source.key())
    .fetch_one(pool)
    .await?)
}

async fn publish(
    pool: &PgPool,
    source: Source,
    checkpoint: &Checkpoint,
    started: OffsetDateTime,
    data: Data,
) -> Result<()> {
    let mut tx = pool.begin().await?;
    query("SELECT pg_catalog.pg_advisory_xact_lock($1)")
        .bind(FEED_LOCK)
        .execute(&mut *tx)
        .await?;
    let state_updated: OffsetDateTime =
        query_scalar("SELECT changed_at FROM catalog.source_state WHERE source = $1 FOR UPDATE")
            .bind(source.key())
            .fetch_one(&mut *tx)
            .await?;
    if state_updated != checkpoint.changed_at {
        // Another worker already published a snapshot fetched after this checkpoint.
        return Ok(());
    }
    let unchanged = matches!(
        data,
        Data::Kev(Snapshot::Unchanged) | Data::Eol(Snapshot::Unchanged)
    );
    let kind = if checkpoint.last_success_at.is_none() {
        RunKind::Bootstrap
    } else if matches!(&data, Data::Osv(_, _, true) | Data::OsvArchive(..)) {
        RunKind::Reconcile
    } else {
        RunKind::Incremental
    };
    let run_id: i64 = query_scalar(
        "INSERT INTO catalog.source_run (source, kind, started_at, outcome)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(source.key())
    .bind(kind.key())
    .bind(started)
    .bind(if unchanged { "unchanged" } else { "success" })
    .fetch_one(&mut *tx)
    .await?;
    let bootstrap = kind == RunKind::Bootstrap;
    let mut count = checkpoint.record_count;
    let mut missing = 0_i32;
    let mut etag = checkpoint.etag.clone();
    let mut modified = checkpoint.last_modified.clone();
    let mut full = false;
    let mut watermark = checkpoint.watermark;
    match data {
        Data::Osv(records, ecosystem, reconcile) => {
            full = reconcile;
            if reconcile {
                let ids: Vec<_> = records.iter().map(|record| record.id.as_str()).collect();
                missing = mark_missing(&mut tx, ecosystem, &ids).await?;
            }
            for chunk in records.chunks(BATCH_SIZE) {
                publish_osv(&mut tx, ecosystem, chunk, bootstrap, run_id).await?;
            }
            count = finish_osv(&mut tx, ecosystem).await?;
            watermark = records
                .iter()
                .map(|record| record.modified)
                .chain(watermark)
                .max();
        }
        Data::OsvArchive(mut archive, ecosystem) => {
            full = true;
            let ids = std::mem::take(&mut archive.ids);
            missing = mark_missing(&mut tx, ecosystem, &ids).await?;
            watermark = watermark.max(Some(archive.watermark));
            let expected = ids.len();
            drop(ids);
            let mut published = 0;
            let mut batches = archive.batches(BATCH_SIZE);
            while let Some(batch) = batches.recv().await {
                let batch = batch?;
                published += batch.len();
                publish_osv(&mut tx, ecosystem, &batch, bootstrap, run_id).await?;
            }
            if published != expected {
                // The parser stopped early, so the snapshot is incomplete.
                return Err(Error::Io);
            }
            count = finish_osv(&mut tx, ecosystem).await?;
        }
        Data::Kev(Snapshot::Changed { records, validator }) => {
            count = i32::try_from(records.len()).map_err(|_| Error::Limit)?;
            if i64::from(count) * 10 < i64::from(checkpoint.record_count) * 9 {
                return Err(Error::Invalid);
            }
            missing = publish_kev(&mut tx, &records, bootstrap, run_id).await?;
            modified = validator;
        }
        Data::Eol(Snapshot::Changed { records, validator }) => {
            count = i32::try_from(records.len()).map_err(|_| Error::Limit)?;
            // A malformed or truncated feed cannot replace its validators or coverage.
            if i64::from(count) * 10 < i64::from(checkpoint.record_count) * 9 {
                return Err(Error::Invalid);
            }
            publish_eol(&mut tx, &records, bootstrap, run_id).await?;
            etag = validator;
        }
        Data::Eol(Snapshot::Unchanged) => {
            // A calendar boundary can change a finding even when the feed is unchanged.
            enqueue_products(&mut tx).await?;
            enqueue_device_lifecycles(&mut tx).await?;
        }
        Data::Kev(Snapshot::Unchanged) => {}
    }
    query(
        "UPDATE catalog.source_state
            SET status = 'ready', last_success_at = pg_catalog.clock_timestamp(),
                last_full_at = CASE WHEN $2 THEN pg_catalog.clock_timestamp() ELSE last_full_at END,
                record_count = $3, etag = $4, last_modified = $5, watermark = $6,
                changed_at = pg_catalog.clock_timestamp()
          WHERE source = $1",
    )
    .bind(source.key())
    .bind(full)
    .bind(count)
    .bind(etag)
    .bind(modified)
    .bind(watermark)
    .execute(&mut *tx)
    .await?;
    query(
        "UPDATE catalog.source_run SET records = $2, missing_records = $3,
                  finished_at = pg_catalog.clock_timestamp() WHERE id = $1",
    )
    .bind(run_id)
    .bind(count)
    .bind(missing)
    .execute(&mut *tx)
    .await?;
    if missing > 0 {
        tracing::warn!(target: crate::logging::TARGET, event = "monitoring_source_records_missing",
            source = source.key(), count = missing);
    }
    query(
        "DELETE FROM catalog.source_run WHERE finished_at < pg_catalog.now() - interval '90 days'",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn record_failure(pool: &PgPool, source: Source, started: OffsetDateTime) -> Result<()> {
    let mut tx = pool.begin().await?;
    let changed = query(
        "UPDATE catalog.source_state SET status = 'unavailable',
            last_error_at = pg_catalog.clock_timestamp(), changed_at = pg_catalog.clock_timestamp()
         WHERE source = $1 AND changed_at <= $2",
    )
    .bind(source.key())
    .bind(started)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed > 0 {
        query(
            "INSERT INTO catalog.source_run (source, kind, started_at, outcome)
              SELECT source, CASE WHEN last_success_at IS NULL THEN 'bootstrap' ELSE 'incremental' END,
                     $2, 'failed' FROM catalog.source_state WHERE source = $1",
        ).bind(source.key()).bind(started).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Flags stored advisories that a full export no longer lists.
async fn mark_missing<T: AsRef<str>>(
    tx: &mut Transaction<'_, Postgres>,
    ecosystem: Ecosystem,
    ids: &[T],
) -> Result<i32> {
    let ids: Vec<_> = ids.iter().map(AsRef::as_ref).collect();
    let missing = query(
        "UPDATE catalog.osv_advisory SET missing_since = pg_catalog.now()
           WHERE source = $1 AND missing_since IS NULL AND NOT (id = ANY($2))",
    )
    .bind(ecosystem.source())
    .bind(ids)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    i32::try_from(missing).map_err(|_| Error::Limit)
}

async fn publish_osv(
    tx: &mut Transaction<'_, Postgres>,
    ecosystem: Ecosystem,
    chunk: &[OsvRecord],
    bootstrap: bool,
    run_id: i64,
) -> Result<()> {
    let updated = upsert_osv_batch(tx, ecosystem.source(), chunk, run_id, bootstrap).await?;
    let changed: Vec<_> = chunk
        .iter()
        .filter(|record| updated.contains(&record.id))
        .collect();
    let conditions_to_replace: Vec<_> = changed
        .iter()
        .copied()
        .filter(|record| record.withdrawn.is_none() || !record.affected.is_empty())
        .collect();
    upsert_affected(tx, ecosystem, &conditions_to_replace).await?;
    merge_groups(tx, &changed).await
}

async fn finish_osv(tx: &mut Transaction<'_, Postgres>, ecosystem: Ecosystem) -> Result<i32> {
    // The index is keyed by source and package. Queue each live subject once
    // on a full refresh or after changed advisories / alias-group membership.
    enqueue_ecosystem(tx, ecosystem).await?;
    Ok(
        query_scalar("SELECT count(*)::int FROM catalog.osv_advisory WHERE source = $1")
            .bind(ecosystem.source())
            .fetch_one(&mut **tx)
            .await?,
    )
}

async fn upsert_osv_batch(
    tx: &mut Transaction<'_, Postgres>,
    source: &str,
    chunk: &[OsvRecord],
    run_id: i64,
    bootstrap: bool,
) -> Result<BTreeSet<String>> {
    let mut statement = QueryBuilder::new(
        "INSERT INTO catalog.osv_advisory (source,id,modified,published,withdrawn,title,
            aliases,license,introduced_by_run,bootstrap) ",
    );
    statement.push_values(chunk, |mut row, record| {
        row.push_bind(source)
            .push_bind(&record.id)
            .push_bind(record.modified)
            .push_bind(record.published)
            .push_bind(record.withdrawn)
            .push_bind(&record.title)
            .push_bind(&record.aliases)
            .push_bind(record.license)
            .push_bind(run_id)
            .push_bind(bootstrap);
    });
    statement.push(
        " ON CONFLICT (source,id) DO UPDATE SET modified = EXCLUDED.modified,
             published = EXCLUDED.published, withdrawn = EXCLUDED.withdrawn,
             title = EXCLUDED.title, aliases = EXCLUDED.aliases, license = EXCLUDED.license,
             missing_since = NULL
           WHERE catalog.osv_advisory.modified <= EXCLUDED.modified
          RETURNING id",
    );
    Ok(statement
        .build_query_scalar()
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .collect())
}

async fn upsert_affected(
    tx: &mut Transaction<'_, Postgres>,
    ecosystem: Ecosystem,
    records: &[&OsvRecord],
) -> Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = records.iter().map(|record| record.id.as_str()).collect();
    query("DELETE FROM catalog.osv_affected WHERE source = $1 AND advisory_id = ANY($2)")
        .bind(ecosystem.source())
        .bind(ids)
        .execute(&mut **tx)
        .await?;

    let packages: Vec<_> = records
        .iter()
        .flat_map(|record| {
            record
                .affected
                .iter()
                .map(|(key, conditions)| (record.id.as_str(), key.as_str(), conditions))
        })
        .collect();
    for chunk in packages.chunks(BATCH_SIZE) {
        let mut statement = QueryBuilder::new(
            "INSERT INTO catalog.osv_affected (source,advisory_id,ecosystem,package_key,conditions) ",
        );
        statement.push_values(chunk, |mut row, (id, key, package)| {
            row.push_bind(ecosystem.source())
                .push_bind(id)
                .push_bind(ecosystem.key())
                .push_bind(key)
                .push_bind(Json(&package.conditions));
        });
        statement.build().execute(&mut **tx).await?;

        let names: Vec<_> = chunk
            .iter()
            .map(|(_, _, package)| package.name.as_str())
            .collect();
        let keys: Vec<_> = chunk.iter().map(|(_, key, _)| *key).collect();
        query(
            "INSERT INTO catalog.package (ecosystem,package_key,name)
             SELECT $1, names.key, names.name FROM unnest($2::text[],$3::text[]) AS names(key,name)
              WHERE names.key <> '*'
             ON CONFLICT DO NOTHING",
        )
        .bind(ecosystem.key())
        .bind(keys)
        .bind(names)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

#[derive(Default)]
struct Groups {
    parents: HashMap<String, String>,
}

impl Groups {
    fn root(&mut self, element: &str) -> String {
        let mut node = element.to_owned();
        let mut route = Vec::new();
        while let Some(parent) = self.parents.get(&node) {
            route.push(node);
            node = parent.clone();
        }
        for previous in route {
            self.parents.insert(previous, node.clone());
        }
        node
    }

    fn merge(&mut self, left: &str, right: &str) {
        let left = self.root(left);
        let right = self.root(right);
        if left == right {
            return;
        }
        if group_priority(&left) < group_priority(&right) {
            self.parents.insert(right, left);
        } else {
            self.parents.insert(left, right);
        }
    }
}

fn group_priority(id: &str) -> (u8, &str) {
    (
        if super::feeds::is_cve(id) {
            0
        } else if id.starts_with("GHSA-") {
            1
        } else {
            2
        },
        id,
    )
}

async fn merge_groups(tx: &mut Transaction<'_, Postgres>, records: &[&OsvRecord]) -> Result<()> {
    if records.is_empty() {
        return Ok(());
    }
    let aliases: BTreeSet<_> = records
        .iter()
        .flat_map(|record| record.aliases.iter())
        .collect();
    let aliases: Vec<_> = aliases.into_iter().map(String::as_str).collect();
    let existing: Vec<(String, String)> =
        query_as("SELECT alias, group_key FROM catalog.vuln_group_member WHERE alias = ANY($1)")
            .bind(&aliases)
            .fetch_all(&mut **tx)
            .await?;
    let mut groups = Groups::default();
    for (alias, key) in &existing {
        groups.merge(alias, key);
    }
    for record in records {
        for alias in &record.aliases {
            groups.merge(&record.id, alias);
        }
    }
    let prior: BTreeSet<_> = existing.iter().map(|(_, key)| key.as_str()).collect();
    let (old_keys, new_keys): (Vec<_>, Vec<_>) = prior
        .into_iter()
        .filter_map(|key| {
            let next = groups.root(key);
            (next != key).then_some((key, next))
        })
        .unzip();
    query(
        "UPDATE catalog.vuln_group_member AS members SET group_key = changes.new_key
           FROM unnest($1::text[], $2::text[]) AS changes(old_key, new_key)
          WHERE members.group_key = changes.old_key",
    )
    .bind(old_keys)
    .bind(new_keys)
    .execute(&mut **tx)
    .await?;

    let roots: Vec<_> = aliases.iter().map(|alias| groups.root(alias)).collect();
    query(
        "INSERT INTO catalog.vuln_group_member (alias, group_key)
         SELECT alias, group_key FROM unnest($1::text[], $2::text[]) AS updated(alias, group_key)
         ON CONFLICT (alias) DO UPDATE SET group_key = EXCLUDED.group_key",
    )
    .bind(aliases)
    .bind(roots)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn publish_kev(
    tx: &mut Transaction<'_, Postgres>,
    records: &[KevRecord],
    bootstrap: bool,
    run_id: i64,
) -> Result<i32> {
    let ids: Vec<_> = records
        .iter()
        .map(|record| record.cve_id.as_str())
        .collect();
    let missing = query(
        "UPDATE catalog.kev_entry SET removed_at = pg_catalog.now()
         WHERE removed_at IS NULL AND NOT (cve_id = ANY($1))",
    )
    .bind(ids)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    for chunk in records.chunks(BATCH_SIZE) {
        let mut statement = QueryBuilder::new(
            "INSERT INTO catalog.kev_entry (cve_id,vendor,product,title,added_on,
                                            introduced_by_run,bootstrap) ",
        );
        statement.push_values(chunk, |mut row, record| {
            row.push_bind(&record.cve_id)
                .push_bind(&record.vendor)
                .push_bind(&record.product)
                .push_bind(&record.title)
                .push_bind(record.added_on)
                .push_bind(run_id)
                .push_bind(bootstrap);
        });
        statement.push(
            " ON CONFLICT (cve_id) DO UPDATE SET vendor=EXCLUDED.vendor, product=EXCLUDED.product,
               title=EXCLUDED.title, added_on=EXCLUDED.added_on, removed_at=NULL",
        ).build().execute(&mut **tx).await?;
    }
    for ecosystem in Ecosystem::ALL {
        enqueue_ecosystem(tx, ecosystem).await?;
    }
    enqueue_products(tx).await?;
    i32::try_from(missing).map_err(|_| Error::Limit)
}

async fn publish_eol(
    tx: &mut Transaction<'_, Postgres>,
    records: &[EolProduct],
    bootstrap: bool,
    run_id: i64,
) -> Result<()> {
    for chunk in records.chunks(BATCH_SIZE) {
        let mut products = QueryBuilder::new("INSERT INTO catalog.product (key,name) ");
        products.push_values(chunk, |mut row, product| {
            row.push_bind(&product.key).push_bind(&product.name);
        });
        products.push(" ON CONFLICT (key) DO UPDATE SET name=EXCLUDED.name RETURNING key,id");
        let ids: HashMap<String, uuid::Uuid> = products
            .build_query_as()
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .collect();
        let keys: Vec<_> = ids.values().copied().collect();
        query(
            "DELETE FROM catalog.product_identifier WHERE scheme='purl' AND namespace='docker'
                   AND confidence='declared' AND product_id = ANY($1)",
        )
        .bind(keys)
        .execute(&mut **tx)
        .await?;
        let identifiers: Vec<_> = chunk
            .iter()
            .flat_map(|product| {
                let id = ids[&product.key];
                product
                    .identifiers
                    .iter()
                    .filter(|identifier| identifier.scheme == "purl")
                    .filter_map(move |identifier| Some((id, docker_identifier(&identifier.id)?)))
            })
            .collect();
        for identifiers in identifiers.chunks(BATCH_SIZE) {
            let mut statement = QueryBuilder::new(
                "INSERT INTO catalog.product_identifier (product_id,scheme,namespace,value,confidence) ",
            );
            statement.push_values(identifiers, |mut row, (id, repository)| {
                row.push_bind(id)
                    .push("'purl'")
                    .push("'docker'")
                    .push_bind(repository)
                    .push("'declared'");
            });
            statement
                .push(" ON CONFLICT DO NOTHING")
                .build()
                .execute(&mut **tx)
                .await?;
        }
        let releases: Vec<_> = chunk
            .iter()
            .flat_map(|product| {
                let id = ids[&product.key];
                product.releases.iter().map(move |release| (id, release))
            })
            .collect();
        for releases in releases.chunks(BATCH_SIZE) {
            let mut statement = QueryBuilder::new(
                "INSERT INTO catalog.eol_release (product_id,cycle,eol_from,is_eol,released_on,
                                                  introduced_by_run,bootstrap) ",
            );
            statement.push_values(releases, |mut row, (id, release)| {
                row.push_bind(id)
                    .push_bind(&release.cycle)
                    .push_bind(release.eol_from.as_deref().and_then(parse_date))
                    .push_bind(release.is_eol)
                    .push_bind(release.released_on.as_deref().and_then(parse_date))
                    .push_bind(run_id)
                    .push_bind(bootstrap);
            });
            statement.push(" ON CONFLICT (product_id,cycle) DO UPDATE SET
                eol_from=EXCLUDED.eol_from, is_eol=EXCLUDED.is_eol, released_on=EXCLUDED.released_on"
            ).build().execute(&mut **tx).await?;
        }
    }
    enqueue_products(tx).await?;
    enqueue_device_lifecycles(tx).await
}

async fn enqueue_device_lifecycles(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    query(
        "INSERT INTO ops.match_job (subject_kind, subject_key)
         SELECT 'item', item.id::text
           FROM app.stack_item AS item
           JOIN app.stack_import AS batch ON batch.id = item.import_id
          WHERE batch.kind = 'device' AND item.kind = 'product'
            AND item.scope IN ('software','kernel') AND item.product_id IS NULL
            AND item.version_resolved IS NOT NULL AND item.removed_at IS NULL
         ON CONFLICT (subject_kind,subject_key) DO UPDATE
            SET generation=ops.match_job.generation+1, enqueued_at=pg_catalog.now(), attempts=0",
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn enqueue_products(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    query(
        "INSERT INTO ops.match_job (subject_kind, subject_key)
         SELECT DISTINCT 'product', COALESCE(item.product_id, docker.product_id)::text
           FROM app.stack_item AS item
           LEFT JOIN catalog.product_docker AS docker ON item.product_id IS NULL AND item.kind='product'
                 AND item.import_id IS NOT NULL AND docker.repository=item.item_key
          WHERE COALESCE(item.product_id, docker.product_id) IS NOT NULL AND item.removed_at IS NULL
         ON CONFLICT (subject_kind,subject_key) DO UPDATE
            SET generation=ops.match_job.generation+1, enqueued_at=pg_catalog.now(), attempts=0",
    ).execute(&mut **tx).await?;
    Ok(())
}

async fn enqueue_ecosystem(tx: &mut Transaction<'_, Postgres>, ecosystem: Ecosystem) -> Result<()> {
    query(
        "INSERT INTO ops.match_job (subject_kind, subject_key)
         SELECT DISTINCT 'package', ecosystem || ':' || package_key FROM app.stack_item
          WHERE ecosystem = $1 AND package_key IS NOT NULL AND removed_at IS NULL
         ON CONFLICT (subject_kind,subject_key) DO UPDATE
            SET generation=ops.match_job.generation+1, enqueued_at=pg_catalog.now(), attempts=0",
    )
    .bind(ecosystem.key())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use sqlx::{ConnectOptions, raw_sql};
    use uuid::Uuid;

    use crate::database::tenant::inventory::StackCheckRequest;
    use crate::database::tenant::{StackItem, UserId, WebTransaction};
    use crate::monitoring::feeds::{EolRelease, Identifier, PackageConditions};
    use crate::monitoring::findings::{process_next, start_evaluator_run};

    #[test]
    fn unions_merge_transitive_aliases_deterministically() {
        let mut groups = Groups::default();
        groups.merge("GHSA-one", "RUSTSEC-two");
        groups.merge("OSV-three", "CVE-2026-0001");
        groups.merge("RUSTSEC-two", "OSV-three");
        assert_eq!(groups.root("GHSA-one"), "CVE-2026-0001");
        assert_eq!(groups.root("OSV-three"), "CVE-2026-0001");
    }

    async fn fixture_roles(pool: &PgPool) -> Result<(PgPool, PgPool)> {
        raw_sql("DO $$ BEGIN EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database()); END $$")
            .execute(pool).await?;
        let seed = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD").expect("fixture role password");
        let role = |name: &str| {
            (*pool.connect_options())
                .clone()
                .username(name)
                .password(&format!("{seed}-{name}"))
        };
        let url = role("sw_migrator").to_url_lossy();
        crate::database::migrate(crate::config::DatabaseUrl::parse(url.as_str()).unwrap())
            .await
            .unwrap();
        let worker = PgPool::connect_with(role("sw_worker")).await?;
        let web = PgPool::connect_with(role("sw_web")).await?;
        Ok((worker, web))
    }

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn healthy_snapshots_preserve_acknowledgements_and_failures_never_clear_findings(
        pool: PgPool,
    ) -> Result<()> {
        let (worker, web) = fixture_roles(&pool).await?;
        let user: Uuid = query_scalar("SELECT app.upsert_login('https://id.example.test','owner')")
            .fetch_one(&web)
            .await?;
        let other: Uuid =
            query_scalar("SELECT app.upsert_login('https://id.example.test','other')")
                .fetch_one(&web)
                .await?;
        let stack: Uuid = query_scalar(
            "INSERT INTO app.stack (name,team_id)
             SELECT 'Stack',id FROM app.team WHERE personal_owner_id=$1 RETURNING id",
        )
        .bind(user)
        .fetch_one(&pool)
        .await?;
        let item: Uuid = query_scalar(
            "INSERT INTO app.stack_item (stack_id,raw_name,item_key,version_spec,kind,
                    ecosystem,package_key,version_resolved,resolution)
                  VALUES ($1,'example','example','1.0.0','package','npm','example','1.0.0','pinned')
                  RETURNING id",
        )
        .bind(stack)
        .fetch_one(&pool)
        .await?;

        let record = |withdrawn: bool| OsvRecord {
            id: "GHSA-example".into(),
            aliases: vec!["CVE-2026-99999".into(), "GHSA-example".into()],
            modified: OffsetDateTime::now_utc(),
            published: None,
            withdrawn: withdrawn.then(OffsetDateTime::now_utc),
            title: "Synthetic advisory".into(),
            license: "CC BY 4.0",
            affected: if withdrawn {
                BTreeMap::new()
            } else {
                BTreeMap::from([("example".into(), PackageConditions {
                    name: "example".into(),
                    conditions: serde_json::from_str(r#"[{"ranges":[{"type":"SEMVER","events":[{"introduced":"0"},{"fixed":"2.0.0"}]}]}]"#).unwrap(),
                })])
            },
        };
        let osv = Source::Osv(Ecosystem::Npm);
        publish(
            &worker,
            osv,
            &checkpoint(&worker, osv).await?,
            OffsetDateTime::now_utc(),
            Data::Osv(vec![record(false)], Ecosystem::Npm, true),
        )
        .await?;
        assert!(process_next(&worker, OffsetDateTime::now_utc()).await?);
        let (finding, kind, baseline): (Uuid, String, bool) =
            query_as("SELECT id,kind,baseline FROM app.finding WHERE stack_item_id=$1")
                .bind(item)
                .fetch_one(&pool)
                .await?;
        assert_eq!(kind, "vuln");
        assert!(baseline);
        let shown = item_for_web(&web, user, stack).await?;
        assert_eq!(shown.monitoring_label(), "Known vulnerability");
        assert_eq!(shown.finding_id, Some(finding));
        assert!(shown.checked_on.is_some());

        let mut tx = WebTransaction::begin(&web, UserId(user)).await?;
        assert_eq!(
            tx.request_stack_check(stack).await?,
            StackCheckRequest::Queued
        );
        assert!(tx.stack_check_pending(stack).await?);
        tx.commit().await?;
        assert!(process_next(&worker, OffsetDateTime::now_utc()).await?);
        let mut tx = WebTransaction::begin(&web, UserId(user)).await?;
        assert!(!tx.stack_check_pending(stack).await?);
        tx.commit().await?;
        assert_eq!(
            item_for_web(&web, user, stack).await?.finding_id,
            Some(finding)
        );

        let mut scoped = web.begin().await?;
        query("SELECT pg_catalog.set_config('app.user_id',$1,true)")
            .bind(other.to_string())
            .execute(&mut *scoped)
            .await?;
        let visible: i64 = query_scalar("SELECT count(*) FROM app.finding WHERE id=$1")
            .bind(finding)
            .fetch_one(&mut *scoped)
            .await?;
        assert_eq!(visible, 0);
        scoped.commit().await?;

        let mut scoped = web.begin().await?;
        query("SELECT pg_catalog.set_config('app.user_id',$1,true)")
            .bind(user.to_string())
            .execute(&mut *scoped)
            .await?;
        query(
            "UPDATE app.finding SET state='acknowledged',ack_note='Reviewed',ack_by=$2 WHERE id=$1",
        )
        .bind(finding)
        .bind(user)
        .execute(&mut *scoped)
        .await?;
        scoped.commit().await?;
        publish(
            &worker,
            Source::Kev,
            &checkpoint(&worker, Source::Kev).await?,
            OffsetDateTime::now_utc(),
            Data::Kev(Snapshot::Changed {
                records: vec![KevRecord {
                    cve_id: "CVE-2026-99999".into(),
                    vendor: "Fixture".into(),
                    product: "Fixture".into(),
                    title: "Synthetic KEV advisory".into(),
                    added_on: OffsetDateTime::now_utc().date(),
                }],
                validator: Some("fixture-valid".into()),
            }),
        )
        .await?;
        assert!(process_next(&worker, OffsetDateTime::now_utc()).await?);
        let escalated: (String, String, i64) =
            query_as("SELECT kind,state,revision FROM app.finding WHERE id=$1")
                .bind(finding)
                .fetch_one(&pool)
                .await?;
        assert_eq!(escalated, ("kev".into(), "acknowledged".into(), 2));

        let before_failure = checkpoint(&worker, osv).await?;
        record_failure(&worker, osv, OffsetDateTime::now_utc()).await?;
        let after_failure = checkpoint(&worker, osv).await?;
        assert_eq!(
            after_failure.last_success_at,
            before_failure.last_success_at
        );
        assert_eq!(after_failure.watermark, before_failure.watermark);
        assert_eq!(after_failure.status, "unavailable");
        query(
            "UPDATE app.stack_item SET version_spec='2.0.0',version_resolved='2.0.0' WHERE id=$1",
        )
        .bind(item)
        .execute(&pool)
        .await?;
        assert!(process_next(&worker, OffsetDateTime::now_utc()).await?);
        let active: String = query_scalar("SELECT state FROM app.finding WHERE id=$1")
            .bind(finding)
            .fetch_one(&pool)
            .await?;
        assert_eq!(active, "acknowledged");
        let shown = item_for_web(&web, user, stack).await?;
        assert_eq!(shown.monitoring_label(), "Partly checked");
        assert_eq!(shown.finding_id, None);

        publish(
            &worker,
            osv,
            &checkpoint(&worker, osv).await?,
            OffsetDateTime::now_utc(),
            Data::Osv(vec![record(false)], Ecosystem::Npm, false),
        )
        .await?;
        assert!(process_next(&worker, OffsetDateTime::now_utc()).await?);
        let resolved: (String, String) =
            query_as("SELECT state,resolved_reason FROM app.finding WHERE id=$1")
                .bind(finding)
                .fetch_one(&pool)
                .await?;
        assert_eq!(resolved, ("resolved".into(), "version_changed".into()));
        assert_eq!(
            item_for_web(&web, user, stack).await?.monitoring_label(),
            "No known issues"
        );
        query("UPDATE catalog.source_state SET last_success_at=pg_catalog.now()-interval '4 hours' WHERE source='kev'")
            .execute(&pool).await?;
        assert_eq!(
            item_for_web(&web, user, stack).await?.monitoring_label(),
            "Partly checked"
        );

        query(
            "UPDATE app.stack_item SET version_spec='1.0.0',version_resolved='1.0.0' WHERE id=$1",
        )
        .bind(item)
        .execute(&pool)
        .await?;
        assert!(process_next(&worker, OffsetDateTime::now_utc()).await?);
        let reopened: String = query_scalar("SELECT state FROM app.finding WHERE id=$1")
            .bind(finding)
            .fetch_one(&pool)
            .await?;
        assert_eq!(reopened, "open");
        publish(
            &worker,
            osv,
            &checkpoint(&worker, osv).await?,
            OffsetDateTime::now_utc(),
            Data::Osv(vec![record(true)], Ecosystem::Npm, false),
        )
        .await?;
        assert!(process_next(&worker, OffsetDateTime::now_utc()).await?);
        let withdrawn: String = query_scalar("SELECT resolved_reason FROM app.finding WHERE id=$1")
            .bind(finding)
            .fetch_one(&pool)
            .await?;
        assert_eq!(withdrawn, "withdrawn");

        assert_docker_lifecycle(&pool, &worker, stack, user).await?;
        worker.close().await;
        web.close().await;
        Ok(())
    }

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn reevaluates_legacy_device_lifecycles_without_rewriting_inventory(
        pool: PgPool,
    ) -> Result<()> {
        let (worker, web) = fixture_roles(&pool).await?;
        let owner: Uuid =
            query_scalar("SELECT app.upsert_login('https://id.example.test','owner')")
                .fetch_one(&web)
                .await?;
        let outsider: Uuid =
            query_scalar("SELECT app.upsert_login('https://id.example.test','outsider')")
                .fetch_one(&web)
                .await?;
        let stack: Uuid = query_scalar(
            "INSERT INTO app.stack (name,team_id)
             SELECT 'Fixture',id FROM app.team WHERE personal_owner_id=$1 RETURNING id",
        )
        .bind(owner)
        .fetch_one(&pool)
        .await?;
        let now = OffsetDateTime::now_utc();
        let release = |cycle: &str, days: i64| EolRelease {
            cycle: cycle.into(),
            eol_from: Some((now.date() + time::Duration::days(days)).to_string()),
            is_eol: Some(days < 0),
            released_on: None,
        };
        let source = Source::Eol;
        publish(
            &worker,
            source,
            &checkpoint(&worker, source).await?,
            now,
            Data::Eol(Snapshot::Changed {
                records: vec![
                    EolProduct {
                        key: "git".into(),
                        name: "Git".into(),
                        identifiers: vec![],
                        releases: vec![EolRelease {
                            cycle: "2.56".into(),
                            eol_from: None,
                            is_eol: Some(false),
                            released_on: None,
                        }],
                    },
                    EolProduct {
                        key: "linux".into(),
                        name: "Linux Kernel".into(),
                        identifiers: vec![],
                        releases: vec![release("7.3", -15), release("7.4", 700)],
                    },
                ],
                validator: Some("fixture-eol".into()),
            }),
        )
        .await?;
        let import: Uuid = query_scalar(
            "INSERT INTO app.stack_import (stack_id,kind,source_key,baseline,input_sha256,
                 confirmation_hash,added,updated,removed,unchanged,warnings,created_by)
             VALUES ($1,'device','device:fixture',false,pg_catalog.decode(repeat('00',32),'hex'),
                 pg_catalog.decode(repeat('11',32),'hex'),4,0,0,0,0,$2) RETURNING id",
        )
        .bind(stack)
        .bind(owner)
        .fetch_one(&pool)
        .await?;

        for (name, key, version, scope) in [
            (
                "Git",
                "device:fixture:software:git",
                "git version 2.56.1",
                "software",
            ),
            ("Kernel", "device:fixture:kernel", "7.3.5-arch1-1", "kernel"),
            (
                "Chromium",
                "device:fixture:software:chromium",
                "158.0.0",
                "software",
            ),
        ] {
            query(
                "WITH legacy AS (
                   INSERT INTO app.stack_item (stack_id,raw_name,item_key,version_spec,kind,
                            version_resolved,resolution,scope,import_id,source_key)
                   VALUES ($1,$2,$3,$4,'product',$4,'pinned',$5,$6,'device:fixture')
                   RETURNING id,version_spec
                 )
                 INSERT INTO app.item_check (stack_item_id, checked_at, status, version, evaluator)
                 SELECT id, now(), 'not_matched', version_spec, 1 FROM legacy",
            )
            .bind(stack)
            .bind(name)
            .bind(key)
            .bind(version)
            .bind(scope)
            .bind(import)
            .execute(&pool)
            .await?;
        }
        query(
            "WITH legacy AS (
               INSERT INTO app.stack_item (stack_id,raw_name,item_key,version_spec,kind,
                        version_resolved,resolution,scope,import_id,source_key,ecosystem,package_key)
               VALUES ($1,'example-native','example-native','1:2.0-1','package',
                       '1:2.0-1','locked','installed',$2,'device:fixture','pacman','example-native')
               RETURNING id,version_spec
             )
             INSERT INTO app.item_check (stack_item_id, checked_at, status, version, evaluator)
             SELECT id,now(),'not_matched',version_spec,1 FROM legacy",
        )
        .bind(stack)
        .bind(import)
        .execute(&pool)
        .await?;
        raw_sql(
            "INSERT INTO ops.evaluator_run (evaluator) VALUES (1);
             DELETE FROM ops.match_job;",
        )
        .execute(&pool)
        .await?;
        // A deployment should evaluate saved rows even with no user action or new catalog feed.
        while process_next(&worker, now).await? {}
        let mut tx = WebTransaction::begin(&web, UserId(owner)).await?;
        let rows = tx.stack_items(stack).await?;
        tx.commit().await?;
        let git = rows.iter().find(|item| item.raw_name == "Git").unwrap();
        assert_eq!(git.version_spec, "git version 2.56.1");
        assert_eq!(git.monitoring_status, "lifecycle_checked");
        assert!(git.checked_on.is_some());
        let chromium = rows
            .iter()
            .find(|item| item.raw_name == "Chromium")
            .unwrap();
        assert_eq!(chromium.monitoring_status, "not_matched");
        let native = rows
            .iter()
            .find(|item| item.raw_name == "example-native")
            .unwrap();
        assert_eq!(native.version_spec, "1:2.0-1");
        assert_eq!(native.monitoring_label(), "No advisory feed");
        let kernel = rows.iter().find(|item| item.raw_name == "Kernel").unwrap();
        assert_eq!(kernel.version_spec, "7.3.5-arch1-1");
        assert_eq!(kernel.monitoring_status, "eol_reached");
        let finding = kernel
            .finding_id
            .expect("visible finding on original version");
        let (subject, lifecycle_version, evaluated_version, is_baseline): (String, String, String, bool) =
            query_as(
                "SELECT subject_key,evidence->>'lifecycle_version',evidence->>'evaluated_version',baseline
                   FROM app.finding WHERE id=$1",
            ).bind(finding).fetch_one(&pool).await?;
        assert_eq!(subject, "eol:linux:7.3");
        assert_eq!(lifecycle_version, "7.3.5");
        assert_eq!(evaluated_version, "7.3.5-arch1-1");
        assert!(
            is_baseline,
            "the software was saved before the matcher upgrade"
        );
        let mut tx = WebTransaction::begin(&web, UserId(outsider)).await?;
        assert!(tx.stack_items(stack).await?.is_empty());
        tx.commit().await?;

        record_failure(&worker, source, OffsetDateTime::now_utc()).await?;
        query(
            "UPDATE app.stack_item SET version_spec='7.4.0-arch1-1',version_resolved='7.4.0-arch1-1'
              WHERE id=$1",
        ).bind(kernel.id).execute(&pool).await?;
        assert!(process_next(&worker, now).await?);
        let state: String = query_scalar("SELECT state FROM app.finding WHERE id=$1")
            .bind(finding)
            .fetch_one(&pool)
            .await?;
        assert_eq!(state, "open");

        publish(
            &worker,
            source,
            &checkpoint(&worker, source).await?,
            now,
            Data::Eol(Snapshot::Unchanged),
        )
        .await?;
        assert!(process_next(&worker, now).await?);
        while process_next(&worker, now).await? {}
        let (state, reason): (String, String) =
            query_as("SELECT state,resolved_reason FROM app.finding WHERE id=$1")
                .bind(finding)
                .fetch_one(&pool)
                .await?;
        assert_eq!(
            (state.as_str(), reason.as_str()),
            ("resolved", "version_changed")
        );
        let mut tx = WebTransaction::begin(&web, UserId(owner)).await?;
        let rows = tx.stack_items(stack).await?;
        tx.commit().await?;
        let kernel = rows.iter().find(|item| item.raw_name == "Kernel").unwrap();
        assert_eq!(kernel.monitoring_status, "lifecycle_checked");
        assert_eq!(kernel.version_spec, "7.4.0-arch1-1");
        worker.close().await;
        web.close().await;
        Ok(())
    }

    async fn item_for_web(web: &PgPool, user: Uuid, stack: Uuid) -> Result<StackItem> {
        let mut tx = WebTransaction::begin(web, UserId(user)).await?;
        let mut items = tx.stack_items(stack).await?;
        tx.commit().await?;
        assert_eq!(items.len(), 1);
        Ok(items.remove(0))
    }

    async fn assert_docker_lifecycle(
        pool: &PgPool,
        worker: &PgPool,
        stack: Uuid,
        user: Uuid,
    ) -> Result<()> {
        let import: Uuid = query_scalar(
            "INSERT INTO app.stack_import (stack_id,kind,source_key,baseline,input_sha256,
                      confirmation_hash,added,updated,removed,unchanged,warnings,created_by)
               VALUES ($1,'compose','compose:fixture',false,pg_catalog.decode(repeat('00',32),'hex'),
                       pg_catalog.decode(repeat('11',32),'hex'),1,0,0,0,0,$2) RETURNING id",
        )
        .bind(stack)
        .bind(user)
        .fetch_one(pool)
        .await?;
        let item: Uuid = query_scalar(
            "INSERT INTO app.stack_item (stack_id,raw_name,item_key,version_spec,kind,
                      version_resolved,resolution,import_id,source_key)
               VALUES ($1,'postgres','docker.io/library/postgres','14.1.0','product',
                       '14.1.0','pinned',$2,'compose:fixture') RETURNING id",
        )
        .bind(stack)
        .bind(import)
        .fetch_one(pool)
        .await?;
        let now = OffsetDateTime::now_utc();
        let source = Source::Eol;
        publish(
            worker,
            source,
            &checkpoint(worker, source).await?,
            now,
            Data::Eol(Snapshot::Changed {
                records: vec![EolProduct {
                    key: "postgresql".into(),
                    name: "PostgreSQL".into(),
                    identifiers: vec![Identifier {
                        scheme: "purl".into(),
                        id: "pkg:docker/library/postgres".into(),
                    }],
                    releases: vec![EolRelease {
                        cycle: "14".into(),
                        eol_from: Some((now.date() + time::Duration::days(25)).to_string()),
                        is_eol: Some(false),
                        released_on: None,
                    }],
                }],
                validator: Some("fixture-eol".into()),
            }),
        )
        .await?;
        for _ in 0..5 {
            if !process_next(worker, now).await? {
                break;
            }
        }
        let (id, status, revision): (Uuid, String, i64) = query_as(
            "SELECT id,evidence->>'status',revision FROM app.finding WHERE stack_item_id=$1",
        )
        .bind(item)
        .fetch_one(pool)
        .await?;
        assert_eq!((status.as_str(), revision), ("eol_soon", 1));

        publish(
            worker,
            source,
            &checkpoint(worker, source).await?,
            now,
            Data::Eol(Snapshot::Unchanged),
        )
        .await?;
        assert!(process_next(worker, now + time::Duration::days(30)).await?);
        let (status, event, revision): (String, String, i64) = query_as(
            "SELECT finding.evidence->>'status',event.event,event.revision
               FROM app.finding AS finding JOIN app.finding_event AS event
                 ON event.finding_id = finding.id AND event.revision = finding.revision
              WHERE finding.id=$1",
        )
        .bind(id)
        .fetch_one(pool)
        .await?;
        assert_eq!(
            (status.as_str(), event.as_str(), revision),
            ("eol_reached", "eol_reached", 2)
        );

        let snapshot = crate::monitoring::metric_snapshot(worker).await?;
        assert!(snapshot.contains("stackwatch_monitoring_source_ready{source=\"eol\"} 1\n"));
        assert!(snapshot.contains("stackwatch_monitoring_source_ready{source=\"osv-go\"} 0\n"));
        assert!(snapshot.contains("stackwatch_monitoring_queue_depth 0\n"));
        let mut tx = worker.begin().await?;
        start_evaluator_run(&mut tx, 4).await?;
        let queued: Vec<String> =
            query_scalar("SELECT subject_key FROM ops.match_job ORDER BY subject_key")
                .fetch_all(&mut *tx)
                .await?;
        assert!(!queued.is_empty());
        tx.commit().await?;

        let mut tx = worker.begin().await?;
        query("DELETE FROM ops.match_job").execute(&mut *tx).await?;
        start_evaluator_run(&mut tx, 4).await?;
        let count: i64 = query_scalar("SELECT count(*) FROM ops.match_job")
            .fetch_one(&mut *tx)
            .await?;
        assert_eq!(count, 0);
        tx.commit().await?;
        Ok(())
    }
}

//! Tenant queries on the web role's request pool.

use std::cmp::Ordering;

use sqlx::{PgPool, Postgres, Transaction, query, query_as};
use uuid::Uuid;

pub(crate) mod inventory;

pub const STACK_ITEM_NAME_MAX: usize = 160;
pub const STACK_ITEM_VERSION_MAX: usize = 80;

const PERSONAL_STACK_LIMIT: i64 = 1;
const PERSONAL_ITEM_LIMIT: i64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TeamId(pub Uuid);

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Stack {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct StackItem {
    pub id: Uuid,
    pub raw_name: String,
    pub version_spec: String,
    pub monitoring_status: String,
    pub checked_on: Option<String>,
    pub finding_id: Option<Uuid>,
    pub needs_lockfile: bool,
    pub(crate) is_product: bool,
    arch_repository_version: Option<String>,
}

pub(crate) struct ArchReference<'a> {
    pub(crate) version: &'a str,
    pub(crate) newer: bool,
}

impl StackItem {
    pub fn monitoring_label(&self) -> &'static str {
        match self.monitoring_status.as_str() {
            "malware" => "Malicious package",
            "kev" => "Actively exploited",
            "vuln" => "Known vulnerability",
            "eol_reached" => "End of life",
            "eol_soon" => "End of life soon",
            "checked" => "No known issues",
            "lifecycle_checked" => "Upstream lifecycle checked",
            "partly_checked" => "Partly checked",
            "no_package_advisories" => "No advisory feed",
            "not_matched" => "No catalog match",
            _ => "Not checked yet",
        }
    }

    pub(crate) fn arch_reference(&self) -> Option<ArchReference<'_>> {
        let version = self.arch_repository_version.as_deref()?;
        let ordering = crate::arch_updates::compare(&self.version_spec, version)?;
        Some(ArchReference {
            version,
            newer: ordering == Ordering::Less,
        })
    }

    pub(crate) fn arch_update_available(&self) -> bool {
        self.arch_reference()
            .is_some_and(|reference| reference.newer)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceWrite<T> {
    Saved(T),
    LimitReached,
    AlreadyExists,
}

/// The signed-in user's request transaction. Dropping it rolls it back.
pub struct WebTransaction(Transaction<'static, Postgres>);

impl WebTransaction {
    pub(crate) fn connection(&mut self) -> &mut sqlx::PgConnection {
        &mut self.0
    }

    /// Use a `sw_web` request pool and the authenticated session's user ID.
    pub async fn begin(pool: &PgPool, user: UserId) -> sqlx::Result<Self> {
        let mut transaction = pool.begin().await?;
        query("SELECT pg_catalog.set_config('app.user_id', $1::uuid::text, true)")
            .bind(user.0)
            .execute(&mut *transaction)
            .await?;
        Ok(Self(transaction))
    }

    /// Find the personal team created when the session's user signed in.
    pub async fn personal_team(&mut self, user: UserId) -> sqlx::Result<Option<TeamId>> {
        let id = sqlx::query_scalar(
            "SELECT id FROM app.team WHERE kind = 'personal' AND personal_owner_id = $1",
        )
        .bind(user.0)
        .fetch_optional(&mut *self.0)
        .await?;
        Ok(id.map(TeamId))
    }

    pub async fn personal_stacks(&mut self, team: TeamId) -> sqlx::Result<Vec<Stack>> {
        query_as("SELECT id, name FROM app.stack WHERE team_id = $1 ORDER BY name, id")
            .bind(team.0)
            .fetch_all(&mut *self.0)
            .await
    }

    /// Select a stack inside the session's active team.
    pub async fn stack(&mut self, team: TeamId, id: Uuid) -> sqlx::Result<Option<Stack>> {
        query_as("SELECT id, name FROM app.stack WHERE team_id = $1 AND id = $2")
            .bind(team.0)
            .bind(id)
            .fetch_optional(&mut *self.0)
            .await
    }

    /// Create a stack after the handler authorizes the action in the active team.
    pub async fn create_stack(&mut self, team: TeamId, name: &str) -> sqlx::Result<Stack> {
        query_as("INSERT INTO app.stack (team_id, name) VALUES ($1, $2) RETURNING id, name")
            .bind(team.0)
            .bind(name)
            .fetch_one(&mut *self.0)
            .await
    }

    pub async fn create_personal_stack(
        &mut self,
        team: TeamId,
        name: &str,
    ) -> sqlx::Result<WorkspaceWrite<Stack>> {
        self.lock_personal_inventory(team).await?;
        let (count, duplicate): (i64, bool) = query_as(
            "SELECT count(*), COALESCE(bool_or(name = $2), false)
               FROM app.stack
              WHERE team_id = $1",
        )
        .bind(team.0)
        .bind(name)
        .fetch_one(&mut *self.0)
        .await?;
        if duplicate {
            return Ok(WorkspaceWrite::AlreadyExists);
        }
        if count >= PERSONAL_STACK_LIMIT {
            return Ok(WorkspaceWrite::LimitReached);
        }

        let created = query_as(
            "INSERT INTO app.stack (team_id, name)
             SELECT id, $2 FROM app.team
              WHERE id = $1 AND kind = 'personal'
                AND personal_owner_id =
                    NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
             RETURNING id, name",
        )
        .bind(team.0)
        .bind(name)
        .fetch_one(&mut *self.0)
        .await?;
        Ok(WorkspaceWrite::Saved(created))
    }

    pub async fn stack_items(&mut self, stack_id: Uuid) -> sqlx::Result<Vec<StackItem>> {
        query_as(
            "WITH fresh_source AS (
                 SELECT source FROM catalog.source_state
                  WHERE status = 'ready' AND last_success_at > pg_catalog.now() -
                        CASE source WHEN 'eol' THEN interval '24 hours' ELSE interval '3 hours' END
             ), arch_sources AS (
                 SELECT DISTINCT link.source_key
                   FROM app.stack_item AS os
                   JOIN app.stack_item_source AS link ON link.item_id = os.id
                  WHERE os.stack_id = $1 AND os.removed_at IS NULL AND os.kind = 'product'
                    AND os.scope = 'os' AND pg_catalog.lower(os.raw_name) = 'arch linux'
                    AND link.source_key LIKE 'device:%'
             )
             SELECT item.id, item.raw_name, item.version_spec,
                    CASE WHEN issue.id IS NOT NULL THEN issue.label
                         WHEN checked.status IS NULL THEN 'pending'
                         WHEN checked.status = 'not_matched' AND item.kind = 'package'
                              AND item.ecosystem IN ('pacman', 'dpkg', 'snap', 'native')
                              THEN 'no_package_advisories'
                         WHEN checked.status = 'not_matched' THEN checked.status
                         WHEN main.source IS NULL OR (kev.source IS NULL AND
                              (item.kind = 'package' OR item.import_id IS NULL))
                              OR checked.checked_at <= pg_catalog.now() -
                                  CASE item.kind WHEN 'package' THEN interval '3 hours' ELSE interval '24 hours' END
                              THEN 'partly_checked'
                         ELSE checked.status END AS monitoring_status,
                    pg_catalog.to_char(checked.checked_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI') AS checked_on,
                    issue.id AS finding_id,
                    (item.kind = 'package' AND item.resolution = 'range') AS needs_lockfile,
                    item.kind = 'product' AS is_product,
                    arch.version AS arch_repository_version
               FROM app.stack_item AS item
               LEFT JOIN app.item_check AS checked ON checked.stack_item_id = item.id AND
                    checked.version = COALESCE(item.version_resolved, item.version_spec)
               LEFT JOIN fresh_source AS main ON main.source = CASE item.kind WHEN 'product' THEN 'eol'
                    ELSE CASE item.ecosystem WHEN 'crates.io' THEN 'osv-crates' ELSE 'osv-' || item.ecosystem END END
               LEFT JOIN fresh_source AS kev ON kev.source = 'kev'
               LEFT JOIN catalog.arch_repository_current AS arch ON arch.name = item.package_key
                    AND item.kind = 'package' AND item.ecosystem = 'pacman'
                    AND item.scope IN ('installed', 'x86_64', 'any')
                    AND EXISTS (
                        SELECT 1 FROM app.stack_item_source AS link
                        JOIN arch_sources USING (source_key)
                        WHERE link.item_id = item.id
                    )
               LEFT JOIN LATERAL (
                   SELECT finding.id, CASE WHEN finding.kind = 'eol' THEN CASE
                             WHEN finding.evidence->>'status' = 'eol_reached' OR
                                  finding.evidence->>'eol_date' <= pg_catalog.to_char(
                                      pg_catalog.now() AT TIME ZONE 'UTC', 'YYYY-MM-DD')
                             THEN 'eol_reached' ELSE 'eol_soon' END ELSE finding.kind END AS label
                     FROM app.finding AS finding
                    WHERE finding.stack_item_id = item.id AND finding.state <> 'resolved'
                      AND finding.evidence->>'evaluated_version' = COALESCE(item.version_resolved, item.version_spec)
                    ORDER BY CASE finding.kind WHEN 'malware' THEN 1 WHEN 'kev' THEN 2
                                 WHEN 'vuln' THEN 3 ELSE 4 END, finding.id
                    LIMIT 1
               ) AS issue ON true
              WHERE item.stack_id = $1 AND item.removed_at IS NULL
              ORDER BY item.raw_name, item.version_spec, item.id",
        )
        .bind(stack_id)
        .fetch_all(&mut *self.0)
        .await
    }

    pub async fn personal_inventory_full(&mut self, team: TeamId) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "SELECT count(*) >= $2
               FROM app.stack_item AS item
               JOIN app.stack AS stack ON stack.id = item.stack_id
              WHERE stack.team_id = $1",
        )
        .bind(team.0)
        .bind(PERSONAL_ITEM_LIMIT)
        .fetch_one(&mut *self.0)
        .await
    }

    pub async fn add_stack_item(
        &mut self,
        stack_id: Uuid,
        raw_name: &str,
        item_key: &str,
        version_spec: &str,
    ) -> sqlx::Result<WorkspaceWrite<StackItem>> {
        let team = TeamId(
            sqlx::query_scalar(
                "SELECT stack.team_id FROM app.stack AS stack
                   JOIN app.team AS team ON team.id = stack.team_id
                  WHERE stack.id = $1 AND team.kind = 'personal'
                    AND team.personal_owner_id =
                        NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid",
            )
            .bind(stack_id)
            .fetch_one(&mut *self.0)
            .await?,
        );
        self.lock_personal_inventory(team).await?;
        let (count, duplicate): (i64, bool) = query_as(
            "SELECT count(*),
                    COALESCE(bool_or(item.stack_id = $2 AND item.item_key = $3
                                     AND item.version_spec = $4), false)
               FROM app.stack_item AS item
               JOIN app.stack AS stack ON stack.id = item.stack_id
              WHERE stack.team_id = $1",
        )
        .bind(team.0)
        .bind(stack_id)
        .bind(item_key)
        .bind(version_spec)
        .fetch_one(&mut *self.0)
        .await?;
        if duplicate {
            return Ok(WorkspaceWrite::AlreadyExists);
        }
        if count >= PERSONAL_ITEM_LIMIT {
            return Ok(WorkspaceWrite::LimitReached);
        }

        let created = query_as(
            "INSERT INTO app.stack_item (stack_id, raw_name, item_key, version_spec)
             VALUES ($1, $2, $3, $4)
             RETURNING id, raw_name, version_spec, 'pending'::text AS monitoring_status,
                       NULL::text AS checked_on, NULL::uuid AS finding_id, false AS needs_lockfile,
                       kind='product' AS is_product, NULL::text AS arch_repository_version",
        )
        .bind(stack_id)
        .bind(raw_name)
        .bind(item_key)
        .bind(version_spec)
        .fetch_one(&mut *self.0)
        .await?;
        Ok(WorkspaceWrite::Saved(created))
    }

    async fn lock_personal_inventory(&mut self, team: TeamId) -> sqlx::Result<()> {
        // The quota query runs as a separate statement after the lock, so its
        // snapshot includes inserts committed by the previous lock holder.
        query(
            "SELECT pg_catalog.pg_advisory_xact_lock(
                 pg_catalog.hashtextextended('stackwatch:personal-team:' || $1::uuid::text, 0)
             )",
        )
        .bind(team.0)
        .execute(&mut *self.0)
        .await?;
        Ok(())
    }

    pub async fn commit(self) -> sqlx::Result<()> {
        self.0.commit().await
    }
}

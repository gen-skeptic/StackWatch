//! Catalog selections, parsed input, and transaction-scoped import reconciliation.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{query, query_as, query_scalar};
use uuid::Uuid;

use super::{Stack, TeamId, UserId, WebTransaction, WorkspaceWrite};

#[derive(Clone, Debug, Deserialize, Serialize, sqlx::FromRow)]
pub(crate) struct ParsedItem {
    pub kind: String,
    pub ecosystem: String,
    pub package_key: Option<String>,
    pub product_id: Option<String>,
    pub item_key: String,
    pub raw_name: String,
    pub version_spec: String,
    pub version_resolved: Option<String>,
    pub resolution: String,
    pub scope: String,
}

type Group<'a> = (&'a str, &'a str, &'a str, &'a str);
pub(crate) type Identity<'a> = (Group<'a>, &'a str);

impl ParsedItem {
    fn group(&self) -> Group<'_> {
        (&self.kind, &self.ecosystem, &self.item_key, &self.scope)
    }

    pub(crate) fn version_key(&self) -> &str {
        if self.kind == "product" {
            &self.version_spec
        } else {
            self.version_resolved
                .as_deref()
                .unwrap_or(&self.version_spec)
        }
    }

    pub(crate) fn identity(&self) -> Identity<'_> {
        (self.group(), self.version_key())
    }
}

#[derive(sqlx::FromRow)]
struct ActiveItem {
    id: Uuid,
    source_count: i64,
    from_source: bool,
    manual: bool,
    #[sqlx(flatten)]
    item: ParsedItem,
}

#[derive(Serialize)]
struct ModifiedItem {
    id: String,
    #[serde(flatten)]
    item: ParsedItem,
}

#[derive(Serialize)]
pub(crate) struct ImportPlan {
    pub added: Vec<ParsedItem>,
    updated: Vec<ModifiedItem>,
    removed: Vec<String>,
    detach: Vec<String>,
    attach: Vec<String>,
    pub unchanged: usize,
    pub rows: Vec<PlanRow>,
}

#[derive(Serialize)]
pub(crate) struct PlanRow {
    pub action: &'static str,
    pub name: String,
    pub previous: String,
    pub version: String,
    pub resolution: String,
    pub scope: String,
}

impl ImportPlan {
    pub(crate) fn updated_count(&self) -> usize {
        self.updated.len()
    }

    pub(crate) fn removed_count(&self) -> usize {
        self.removed.len()
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ImportInput {
    pub kind: String,
    pub source: String,
    pub input_hash: [u8; 32],
    pub warnings: usize,
    pub items: Vec<ParsedItem>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct InventoryStack {
    #[sqlx(flatten)]
    pub stack: Stack,
    team_id: Uuid,
    pub editable: bool,
}

impl InventoryStack {
    pub(crate) fn team(&self) -> TeamId {
        TeamId(self.team_id)
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct InventoryTeam {
    pub id: Uuid,
    pub name: String,
    pub personal: bool,
}

#[derive(sqlx::FromRow)]
pub(crate) struct CatalogMatch {
    pub name: String,
    pub ecosystem: String,
    pub package_key: String,
    pub product_id: String,
}

pub(crate) enum ApplyImport {
    Saved,
    Limit,
    Rate,
    Stale,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StackCheckRequest {
    Queued,
    CoolingDown,
    Empty,
    Forbidden,
}

fn row(action: &'static str, item: &ParsedItem, previous: &str, version: &str) -> PlanRow {
    PlanRow {
        action,
        name: item.raw_name.clone(),
        previous: previous.into(),
        version: version.into(),
        resolution: item.resolution.clone(),
        scope: item.scope.clone(),
    }
}

fn reconcile(active: &[ActiveItem], incoming: &[ParsedItem]) -> ImportPlan {
    let mut plan = ImportPlan {
        added: Vec::new(),
        updated: Vec::new(),
        removed: Vec::new(),
        detach: Vec::new(),
        attach: Vec::new(),
        unchanged: 0,
        rows: Vec::new(),
    };
    let all: BTreeMap<_, _> = active
        .iter()
        .map(|item| (item.item.identity(), item))
        .collect();
    let mut old_groups = BTreeMap::<_, Vec<_>>::new();
    for item in active.iter().filter(|item| item.from_source) {
        old_groups.entry(item.item.group()).or_default().push(item);
    }
    let mut new_counts = BTreeMap::new();
    for item in incoming {
        *new_counts.entry(item.group()).or_insert(0usize) += 1;
    }
    let mut kept = BTreeSet::new();
    for item in incoming {
        if let Some(current) = all.get(&item.identity()) {
            kept.insert(current.id);
            if !current.from_source {
                plan.attach.push(current.id.to_string());
            }
            plan.unchanged += 1;
            continue;
        }
        let pure_change = match old_groups.get(&item.group()).map(Vec::as_slice) {
            Some([previous])
                if new_counts[&item.group()] == 1
                    && !previous.manual
                    && previous.source_count == 1 =>
            {
                Some(*previous)
            }
            _ => None,
        };
        if let Some(previous) = pure_change {
            kept.insert(previous.id);
            plan.rows.push(row(
                "Update",
                item,
                &previous.item.version_spec,
                &item.version_spec,
            ));
            plan.updated.push(ModifiedItem {
                id: previous.id.to_string(),
                item: item.clone(),
            });
        } else {
            plan.rows.push(row("Add", item, "", &item.version_spec));
            plan.added.push(item.clone());
        }
    }
    for item in active
        .iter()
        .filter(|item| item.from_source && !kept.contains(&item.id))
    {
        plan.detach.push(item.id.to_string());
        if !item.manual && item.source_count == 1 {
            plan.rows
                .push(row("Remove", &item.item, &item.item.version_spec, ""));
            plan.removed.push(item.id.to_string());
        } else {
            plan.rows.push(row(
                "Keep from another source",
                &item.item,
                &item.item.version_spec,
                "",
            ));
        }
    }
    plan
}

impl WebTransaction {
    pub(crate) async fn request_stack_check(
        &mut self,
        stack_id: Uuid,
    ) -> sqlx::Result<StackCheckRequest> {
        let outcome: String = query_scalar("SELECT app.request_stack_check($1)")
            .bind(stack_id)
            .fetch_one(&mut *self.0)
            .await?;
        match outcome.as_str() {
            "queued" => Ok(StackCheckRequest::Queued),
            "cooling_down" => Ok(StackCheckRequest::CoolingDown),
            "empty" => Ok(StackCheckRequest::Empty),
            "forbidden" => Ok(StackCheckRequest::Forbidden),
            _ => Err(sqlx::Error::Protocol(
                "unknown stack check request outcome".into(),
            )),
        }
    }

    pub(crate) async fn stack_check_pending(&mut self, stack_id: Uuid) -> sqlx::Result<bool> {
        query_scalar("SELECT app.stack_check_pending($1)")
            .bind(stack_id)
            .fetch_one(&mut *self.0)
            .await
    }

    pub(crate) async fn inventory_stack(
        &mut self,
        id: Uuid,
    ) -> sqlx::Result<Option<InventoryStack>> {
        query_as(
            "SELECT stack.id, stack.name, stack.team_id,
                    member.role IN ('owner', 'editor') AS editable
             FROM app.stack AS stack JOIN app.team_member AS member ON member.team_id = stack.team_id
             WHERE stack.id = $1
               AND member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid",
        )
        .bind(id)
        .fetch_optional(&mut *self.0)
        .await
    }

    pub(crate) async fn edit_teams(&mut self) -> sqlx::Result<Vec<InventoryTeam>> {
        query_as(
            "SELECT team.id, team.name, team.kind = 'personal' AS personal
             FROM app.team AS team JOIN app.team_member AS member ON member.team_id = team.id
             WHERE member.user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
               AND member.role IN ('owner', 'editor')
             ORDER BY personal DESC, team.name, team.id",
        )
        .fetch_all(&mut *self.0)
        .await
    }

    pub(crate) async fn visible_stacks(&mut self) -> sqlx::Result<Vec<Stack>> {
        query_as("SELECT id, name FROM app.stack ORDER BY name, id")
            .fetch_all(&mut *self.0)
            .await
    }

    pub(crate) async fn alert_address_verified(&mut self) -> sqlx::Result<bool> {
        query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM app.email_address
                 WHERE user_id = NULLIF(pg_catalog.current_setting('app.user_id', true), '')::uuid
                   AND verified_at IS NOT NULL
            )",
        )
        .fetch_one(&mut *self.0)
        .await
    }

    pub(crate) async fn create_workspace_stack(
        &mut self,
        team: TeamId,
        name: &str,
    ) -> sqlx::Result<WorkspaceWrite<Stack>> {
        if !self.alert_address_verified().await? {
            return self.create_personal_stack(team, name).await;
        }
        self.lock_personal_inventory(team).await?;
        let (count, duplicate): (i64, bool) = query_as(
            "SELECT count(*), COALESCE(bool_or(name = $2), false) FROM app.stack WHERE team_id = $1",
        )
        .bind(team.0)
        .bind(name)
        .fetch_one(&mut *self.0)
        .await?;
        if duplicate {
            return Ok(WorkspaceWrite::AlreadyExists);
        }
        if count >= 20 {
            return Ok(WorkspaceWrite::LimitReached);
        }
        self.create_stack(team, name)
            .await
            .map(WorkspaceWrite::Saved)
    }

    pub(crate) async fn active_capacity_reached(&mut self, team: TeamId) -> sqlx::Result<bool> {
        if self.alert_address_verified().await? {
            return Ok(false);
        }
        Ok(self.active_item_count(team).await? >= 50)
    }

    async fn active_item_count(&mut self, team: TeamId) -> sqlx::Result<i64> {
        query_scalar(
            "SELECT count(*) FROM app.stack_item AS item
             JOIN app.stack AS stack ON stack.id = item.stack_id
             WHERE stack.team_id = $1 AND item.removed_at IS NULL",
        )
        .bind(team.0)
        .fetch_one(&mut *self.0)
        .await
    }

    pub(crate) async fn stack_item_name_and_version(
        &mut self,
        stack: Uuid,
        item: Uuid,
    ) -> sqlx::Result<Option<(String, String)>> {
        query_as(
            "SELECT raw_name, version_spec FROM app.stack_item
             WHERE stack_id = $1 AND id = $2 AND removed_at IS NULL",
        )
        .bind(stack)
        .bind(item)
        .fetch_optional(&mut *self.0)
        .await
    }

    pub(crate) async fn remove_stack_item(
        &mut self,
        stack: &InventoryStack,
        item: Uuid,
    ) -> sqlx::Result<bool> {
        self.lock_personal_inventory(stack.team()).await?;
        query_scalar("SELECT app.remove_stack_item($1, $2)")
            .bind(stack.stack.id)
            .bind(item)
            .fetch_one(&mut *self.0)
            .await
    }

    pub(crate) async fn search_catalog(&mut self, term: &str) -> sqlx::Result<Vec<CatalogMatch>> {
        query_as(
            "SELECT name, ecosystem, package_key, product_id
             FROM (
                SELECT name, ecosystem, package_key, '' AS product_id
                FROM catalog.package
                WHERE strpos(lower(name), lower($1)) > 0
                   OR strpos(lower(package_key), lower($1)) > 0
                   OR lower($1) = 'pkg:' || CASE ecosystem WHEN 'crates.io' THEN 'cargo' ELSE ecosystem END
                                    || '/' || lower(package_key)
                UNION ALL
                SELECT product.name, '', '', product.id::text FROM catalog.product AS product
                WHERE strpos(lower(product.name), lower($1)) > 0
                   OR strpos(lower(product.key), lower($1)) > 0
                   OR EXISTS (
                       SELECT 1 FROM catalog.product_identifier AS identifier
                       WHERE identifier.product_id = product.id
                         AND lower(identifier.value) = lower($1)
                   )
             ) AS catalog_match
             ORDER BY (lower(name) = lower($1)) DESC, lower(name), ecosystem, package_key, product_id
             LIMIT 25",
        )
        .bind(term)
        .fetch_all(&mut *self.0)
        .await
    }

    pub(crate) async fn select_catalog_package(
        &mut self,
        ecosystem: &str,
        key: &str,
    ) -> sqlx::Result<Option<CatalogMatch>> {
        query_as(
            "SELECT name, ecosystem, package_key, '' AS product_id
             FROM catalog.package WHERE ecosystem = $1 AND package_key = $2",
        )
        .bind(ecosystem)
        .bind(key)
        .fetch_optional(&mut *self.0)
        .await
    }

    pub(crate) async fn select_catalog_product(
        &mut self,
        id: Uuid,
    ) -> sqlx::Result<Option<CatalogMatch>> {
        query_as(
            "SELECT name, '' AS ecosystem, '' AS package_key, id::text AS product_id
             FROM catalog.product WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&mut *self.0)
        .await
    }

    pub(crate) async fn attach_docker_products(
        &mut self,
        items: &mut [ParsedItem],
    ) -> sqlx::Result<()> {
        let is_image = |item: &ParsedItem| item.kind == "product" && item.scope == "runtime";
        let repos: Vec<&str> = items
            .iter()
            .filter(|item| is_image(item))
            .map(|item| item.item_key.as_str())
            .collect();
        if repos.is_empty() {
            return Ok(());
        }
        let identifiers: BTreeMap<_, _> = query_as::<_, (String, String)>(
            "SELECT repository, product_id::text FROM catalog.product_docker
              WHERE repository = ANY($1)",
        )
        .bind(repos)
        .fetch_all(&mut *self.0)
        .await?
        .into_iter()
        .collect();
        for item in items.iter_mut().filter(|item| is_image(item)) {
            if let Some(id) = identifiers.get(&item.item_key) {
                item.product_id = Some(id.clone());
            }
        }
        Ok(())
    }

    pub(crate) async fn add_typed_stack_item(
        &mut self,
        stack: &InventoryStack,
        item: &ParsedItem,
    ) -> sqlx::Result<WorkspaceWrite<()>> {
        self.lock_personal_inventory(stack.team()).await?;
        if !self.still_editable(stack).await? {
            return Err(sqlx::Error::RowNotFound);
        }
        if self.active_capacity_reached(stack.team()).await? {
            return Ok(WorkspaceWrite::LimitReached);
        }
        let version_key = item.version_key();
        let duplicate: Option<Uuid> = query_scalar(
            "SELECT id FROM app.stack_item
             WHERE stack_id = $1 AND kind = $2 AND ecosystem = $3 AND item_key = $4
               AND scope = $5 AND version_key = $6 AND removed_at IS NULL",
        )
        .bind(stack.stack.id)
        .bind(&item.kind)
        .bind(&item.ecosystem)
        .bind(&item.item_key)
        .bind(&item.scope)
        .bind(version_key)
        .fetch_optional(&mut *self.0)
        .await?;
        if duplicate.is_some() {
            return Ok(WorkspaceWrite::AlreadyExists);
        }
        self.insert_items(stack.stack.id, "manual", None, std::slice::from_ref(item))
            .await?;
        Ok(WorkspaceWrite::Saved(()))
    }

    pub(crate) async fn plan_import(
        &mut self,
        stack: Uuid,
        input: &ImportInput,
    ) -> sqlx::Result<ImportPlan> {
        let requested = Json(&input.items);
        let rows = query_as(
            "SELECT item.id, item.kind, item.ecosystem, item.package_key, item.product_id::text AS product_id,
                    item.item_key, item.raw_name, item.version_spec, item.version_resolved,
                    item.resolution, item.scope, item.source_key = 'manual' AS manual,
                    (SELECT count(*) FROM app.stack_item_source AS origin
                      WHERE origin.item_id = item.id) AS source_count,
                    EXISTS(SELECT 1 FROM app.stack_item_source AS origin
                            WHERE origin.item_id = item.id AND origin.source_key = $2) AS from_source
             FROM app.stack_item AS item
             WHERE item.stack_id = $1 AND item.removed_at IS NULL AND (
                EXISTS (SELECT 1 FROM app.stack_item_source AS origin
                         WHERE origin.item_id = item.id AND origin.source_key = $2)
                OR (item.kind, item.ecosystem, item.item_key, item.scope, item.version_key) IN (
                    SELECT desired.kind, desired.ecosystem, desired.item_key, desired.scope,
                           CASE WHEN desired.kind = 'product' THEN desired.version_spec
                                ELSE COALESCE(desired.version_resolved, desired.version_spec) END
                    FROM pg_catalog.jsonb_to_recordset($3) AS desired(
                        kind text, ecosystem text, item_key text, scope text, version_spec text,
                        version_resolved text
                    )
                )
             ) ORDER BY item.id",
        )
        .bind(stack)
        .bind(&input.source)
        .bind(requested)
        .fetch_all(&mut *self.0)
        .await?;
        Ok(reconcile(&rows, &input.items))
    }

    pub(crate) async fn import_lock(&mut self, user: UserId, team: TeamId) -> sqlx::Result<()> {
        query(
            "SELECT pg_catalog.pg_advisory_xact_lock(
                pg_catalog.hashtextextended('stackwatch:import-account:' || $1::uuid::text, 0)
            )",
        )
        .bind(user.0)
        .execute(&mut *self.0)
        .await?;
        self.lock_personal_inventory(team).await
    }

    pub(crate) async fn apply_import(
        &mut self,
        stack: &InventoryStack,
        user: UserId,
        input: &ImportInput,
        plan: ImportPlan,
        confirmation: &[u8; 32],
    ) -> sqlx::Result<ApplyImport> {
        if !self.still_editable(stack).await? {
            return Ok(ApplyImport::Stale);
        }
        let recent: i64 = query_scalar(
            "SELECT count(*) FROM app.stack_import
             WHERE created_by = $1 AND created_at >= pg_catalog.now() - interval '1 hour'",
        )
        .bind(user.0)
        .fetch_one(&mut *self.0)
        .await?;
        if recent >= 10 {
            return Ok(ApplyImport::Rate);
        }
        if !self.alert_address_verified().await? {
            let current = self.active_item_count(stack.team()).await?;
            let projected = current + plan.added.len() as i64 - plan.removed.len() as i64;
            if projected > 50 && projected > current {
                return Ok(ApplyImport::Limit);
            }
        }
        let id: Option<Uuid> = query_scalar(
            "INSERT INTO app.stack_import
               (stack_id, kind, source_key, baseline, input_sha256, confirmation_hash, added, updated, removed,
                unchanged, warnings, created_by)
             VALUES ($1, $2, $3, NOT EXISTS (
                      SELECT 1 FROM app.stack_import WHERE stack_id = $1
                    ), $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (stack_id, confirmation_hash) DO NOTHING RETURNING id",
        )
        .bind(stack.stack.id)
        .bind(&input.kind)
        .bind(&input.source)
        .bind(input.input_hash.as_slice())
        .bind(confirmation.as_slice())
        .bind(plan.added.len() as i32)
        .bind(plan.updated.len() as i32)
        .bind(plan.removed.len() as i32)
        .bind(plan.unchanged as i32)
        .bind(input.warnings as i32)
        .bind(user.0)
        .fetch_optional(&mut *self.0)
        .await?;
        let Some(id) = id else {
            return Ok(ApplyImport::Saved);
        };

        query(
            "DELETE FROM app.stack_item_source
             WHERE source_key = $1 AND item_id IN (
                 SELECT entry::uuid FROM pg_catalog.unnest($2::text[]) AS entry
             )",
        )
        .bind(&input.source)
        .bind(&plan.detach)
        .execute(&mut *self.0)
        .await?;
        query("SELECT app.retire_import_items($1, $2::text[]::uuid[])")
            .bind(stack.stack.id)
            .bind(&plan.removed)
            .execute(&mut *self.0)
            .await?;
        query(
            "UPDATE app.stack_item AS item
             SET raw_name = desired.raw_name, version_spec = desired.version_spec,
                 version_resolved = desired.version_resolved, resolution = desired.resolution,
                 import_id = $2
             FROM pg_catalog.jsonb_to_recordset($3) AS desired(
                  id uuid, raw_name text, version_spec text, version_resolved text, resolution text)
             WHERE item.stack_id = $1 AND item.id = desired.id AND item.removed_at IS NULL",
        )
        .bind(stack.stack.id)
        .bind(id)
        .bind(Json(&plan.updated))
        .execute(&mut *self.0)
        .await?;
        let inserted = self
            .insert_items(stack.stack.id, &input.source, Some(id), &plan.added)
            .await?;
        let linked: Vec<_> = inserted.into_iter().chain(plan.attach).collect();
        query(
            "INSERT INTO app.stack_item_source (item_id, source_key)
             SELECT entry::uuid, $2 FROM pg_catalog.unnest($1::text[]) AS entry
             ON CONFLICT DO NOTHING",
        )
        .bind(linked)
        .bind(&input.source)
        .execute(&mut *self.0)
        .await?;
        Ok(ApplyImport::Saved)
    }

    async fn insert_items(
        &mut self,
        stack: Uuid,
        source: &str,
        import_id: Option<Uuid>,
        items: &[ParsedItem],
    ) -> sqlx::Result<Vec<String>> {
        query_scalar(
            "INSERT INTO app.stack_item (stack_id, kind, ecosystem, package_key, product_id,
                item_key, raw_name, version_spec, version_resolved, resolution, scope,
                source_key, import_id)
             SELECT $1, kind, ecosystem, package_key, product_id, item_key, raw_name, version_spec,
                    version_resolved, resolution, scope, $2, $3
               FROM pg_catalog.jsonb_to_recordset($4) AS item(
                   kind text, ecosystem text, package_key text, product_id uuid,
                   item_key text, raw_name text, version_spec text, version_resolved text,
                   resolution text, scope text)
             RETURNING id::text",
        )
        .bind(stack)
        .bind(source)
        .bind(import_id)
        .bind(Json(items))
        .fetch_all(&mut *self.0)
        .await
    }

    async fn still_editable(&mut self, snapshot: &InventoryStack) -> sqlx::Result<bool> {
        Ok(self
            .inventory_stack(snapshot.stack.id)
            .await?
            .is_some_and(|stack| stack.editable && stack.team() == snapshot.team()))
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use sqlx::{
        PgPool,
        postgres::{PgConnectOptions, PgPoolOptions},
    };

    use super::*;

    fn package(name: &str, version: &str) -> ParsedItem {
        ParsedItem {
            kind: "package".into(),
            ecosystem: "npm".into(),
            package_key: Some(name.into()),
            product_id: None,
            item_key: name.into(),
            raw_name: name.into(),
            version_spec: version.into(),
            version_resolved: Some(version.into()),
            resolution: "locked".into(),
            scope: "runtime".into(),
        }
    }

    #[test]
    fn distinguishes_existing_locations_and_retains_a_single_version_item_id() {
        let id = Uuid::from_u128(30);
        let old = ActiveItem {
            id,
            source_count: 1,
            from_source: true,
            manual: false,
            item: package("example", "1.0.0"),
        };
        let plan = reconcile(&[old], &[package("example", "2.0.0")]);
        assert_eq!(plan.updated_count(), 1);
        assert_eq!(plan.updated[0].id, id.to_string());
        assert!(plan.removed.is_empty());
        assert!(plan.added.is_empty());

        let old = ActiveItem {
            id,
            source_count: 2,
            from_source: true,
            manual: false,
            item: package("example", "1.0.0"),
        };
        let plan = reconcile(&[old], &[package("example", "2.0.0")]);
        assert_eq!(plan.added.len(), 1);
        assert_eq!(plan.detach, [id.to_string()]);
        assert!(plan.removed.is_empty());
    }

    fn input(source: &str, items: Vec<ParsedItem>) -> ImportInput {
        ImportInput {
            kind: "lockfile".into(),
            source: source.into(),
            input_hash: [0; 32],
            warnings: 0,
            items,
        }
    }

    async fn fixture(admin: &PgPool) -> sqlx::Result<PgPool> {
        let db: String = query_scalar("SELECT current_database()")
            .fetch_one(admin)
            .await?;
        query(
            "DO $$ BEGIN
                EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database());
            END $$",
        )
        .execute(admin)
        .await?;
        let options =
            PgConnectOptions::from_str(&std::env::var("DATABASE_URL").unwrap())?.database(&db);
        let password = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD").unwrap();
        let migrator = PgPoolOptions::new()
            .connect_with(
                options
                    .clone()
                    .username("sw_migrator")
                    .password(&format!("{password}-sw_migrator")),
            )
            .await?;
        let mut migrations = sqlx::migrate!("../../migrations");
        migrations.dangerous_set_table_name("public._sqlx_migrations");
        migrations.run(&migrator).await.unwrap();
        migrator.close().await;
        PgPoolOptions::new()
            .connect_with(
                options
                    .username("sw_web")
                    .password(&format!("{password}-sw_web")),
            )
            .await
    }

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn stack_checks_are_scoped_and_concurrent_requests_share_one_cooldown(
        admin: PgPool,
    ) -> sqlx::Result<()> {
        let pool = fixture(&admin).await?;
        let can_write_queue: bool = query_scalar(
            "SELECT has_table_privilege('sw_web', 'ops.match_job', 'INSERT')
                 OR has_table_privilege('sw_web', 'ops.stack_check_request', 'INSERT')",
        )
        .fetch_one(&admin)
        .await?;
        assert!(!can_write_queue);
        let mut users = Vec::new();
        for subject in ["owner", "editor", "viewer", "outsider"] {
            let id: Uuid = query_scalar("SELECT app.upsert_login($1, $2)")
                .bind("https://stack-check.example.test")
                .bind(subject)
                .fetch_one(&pool)
                .await?;
            users.push(UserId(id));
        }
        let [owner, editor, viewer, outsider]: [UserId; 4] = users.try_into().unwrap();
        let team: Uuid = query_scalar(
            "INSERT INTO app.team (name, kind) VALUES ('Check fixture', 'shared') RETURNING id",
        )
        .fetch_one(&admin)
        .await?;
        query(
            "INSERT INTO app.team_member (team_id, user_id, role)
             VALUES ($1, $2, 'owner'), ($1, $3, 'editor'), ($1, $4, 'viewer')",
        )
        .bind(team)
        .bind(owner.0)
        .bind(editor.0)
        .bind(viewer.0)
        .execute(&admin)
        .await?;

        let mut tx = WebTransaction::begin(&pool, owner).await?;
        let stack = tx
            .create_stack(TeamId(team), "Recheck this stack")
            .await?
            .id;
        let other = tx.create_stack(TeamId(team), "Another stack").await?.id;
        assert_eq!(
            tx.request_stack_check(stack).await?,
            StackCheckRequest::Empty
        );
        assert!(!tx.stack_check_pending(stack).await?);
        tx.commit().await?;

        let [active, retrying, retired, unrelated] = [1, 2, 3, 4].map(Uuid::from_u128);
        query(
            "INSERT INTO app.stack_item (id, stack_id, raw_name, item_key, version_spec, removed_at)
             VALUES ($3, $1, 'Active', 'active', '1', NULL),
                    ($4, $1, 'Retrying', 'retrying', '1', NULL),
                    ($5, $1, 'Retired', 'retired', '1', pg_catalog.now()),
                    ($6, $2, 'Unrelated', 'unrelated', '1', NULL)",
        )
        .bind(stack)
        .bind(other)
        .bind(active)
        .bind(retrying)
        .bind(retired)
        .bind(unrelated)
        .execute(&admin)
        .await?;
        query("DELETE FROM ops.match_job WHERE subject_key <> $1")
            .bind(retrying.to_string())
            .execute(&admin)
            .await?;
        query(
            "UPDATE ops.match_job SET attempts = 2, generation = 4,
                    enqueued_at = pg_catalog.now() + interval '1 minute' WHERE subject_key = $1",
        )
        .bind(retrying.to_string())
        .execute(&admin)
        .await?;

        for user in [viewer, outsider] {
            let mut tx = WebTransaction::begin(&pool, user).await?;
            assert_eq!(
                tx.request_stack_check(stack).await?,
                StackCheckRequest::Forbidden
            );
            assert!(!tx.stack_check_pending(stack).await?);
            tx.commit().await?;
        }

        let request = |user| {
            let pool = &pool;
            async move {
                let mut tx = WebTransaction::begin(pool, user).await?;
                let outcome = tx.request_stack_check(stack).await?;
                tx.commit().await?;
                Ok::<_, sqlx::Error>(outcome)
            }
        };
        let outcomes = tokio::try_join!(request(owner), request(editor))?;
        assert!(matches!(
            outcomes,
            (StackCheckRequest::Queued, StackCheckRequest::CoolingDown)
                | (StackCheckRequest::CoolingDown, StackCheckRequest::Queued)
        ));

        let mut tx = WebTransaction::begin(&pool, editor).await?;
        assert!(tx.stack_check_pending(stack).await?);
        assert!(!tx.stack_check_pending(other).await?);
        tx.commit().await?;
        let mut worker = admin.begin().await?;
        query("SET LOCAL ROLE sw_worker")
            .execute(&mut *worker)
            .await?;
        let jobs: Vec<(String, i32, i64, bool)> = query_as(
            "SELECT subject_key, attempts, generation, enqueued_at > pg_catalog.now()
               FROM ops.match_job WHERE subject_kind = 'item' ORDER BY subject_key",
        )
        .fetch_all(&mut *worker)
        .await?;
        assert_eq!(
            jobs,
            [
                (active.to_string(), 0, 1, false),
                (retrying.to_string(), 2, 4, true)
            ]
        );
        query("DELETE FROM ops.match_job")
            .execute(&mut *worker)
            .await?;
        worker.commit().await?;

        let mut tx = WebTransaction::begin(&pool, owner).await?;
        assert!(!tx.stack_check_pending(stack).await?);
        assert_eq!(
            tx.request_stack_check(stack).await?,
            StackCheckRequest::CoolingDown
        );
        tx.commit().await?;
        query(
            "UPDATE ops.stack_check_request SET requested_at = pg_catalog.now() - interval '5 minutes'
              WHERE stack_id = $1",
        )
        .bind(stack)
        .execute(&admin)
        .await?;
        assert_eq!(request(editor).await?, StackCheckRequest::Queued);
        pool.close().await;
        Ok(())
    }

    #[sqlx::test(migrations = false)]
    #[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
    async fn imports_reconcile_atomically_and_leave_manual_and_other_sources_in_place(
        admin: PgPool,
    ) -> sqlx::Result<()> {
        let pool = fixture(&admin).await?;
        query(
            "INSERT INTO catalog.package (ecosystem, package_key, name)
             VALUES ('npm', 'example', 'Example')",
        )
        .execute(&admin)
        .await?;
        let product: Uuid = query_scalar(
            "INSERT INTO catalog.product (key, name)
             VALUES ('fixture-product', 'Fixture product') RETURNING id",
        )
        .fetch_one(&admin)
        .await?;
        query(
            "INSERT INTO catalog.product_identifier (product_id, scheme, namespace, value, confidence)
             VALUES ($1, 'purl', 'docker', 'docker.io/library/fixture', 'declared')",
        )
        .bind(product)
        .execute(&admin)
        .await?;
        let owner = UserId(
            query_scalar("SELECT app.upsert_login($1, $2)")
                .bind("https://inventory.example.test")
                .bind("owner")
                .fetch_one(&pool)
                .await?,
        );
        let another = UserId(
            query_scalar("SELECT app.upsert_login($1, $2)")
                .bind("https://inventory.example.test")
                .bind("another")
                .fetch_one(&pool)
                .await?,
        );
        let mut tx = WebTransaction::begin(&pool, owner).await?;
        let matched = tx.search_catalog("pkg:npm/example").await?;
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].package_key, "example");
        let matched = tx.search_catalog("docker.io/library/fixture").await?;
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].product_id, product.to_string());
        let mut image = ParsedItem {
            kind: "product".into(),
            ecosystem: String::new(),
            package_key: None,
            product_id: None,
            item_key: "docker.io/library/fixture".into(),
            raw_name: "docker.io/library/fixture".into(),
            version_spec: "1.0".into(),
            version_resolved: Some("1.0".into()),
            resolution: "pinned".into(),
            scope: "runtime".into(),
        };
        tx.attach_docker_products(std::slice::from_mut(&mut image))
            .await?;
        assert_eq!(
            image.product_id.as_deref(),
            Some(product.to_string().as_str())
        );
        let team = tx.personal_team(owner).await?.unwrap();
        let stack_id = tx.create_stack(team, "Reconciliation fixture").await?.id;
        let stack = tx.inventory_stack(stack_id).await?.unwrap();
        assert!(matches!(
            tx.add_typed_stack_item(&stack, &package("manual", "1.0.0"))
                .await?,
            WorkspaceWrite::Saved(())
        ));
        tx.commit().await?;

        let first = input(
            "lockfile:backend",
            vec![
                package("example", "1.0.0"),
                package("example", "2.0.0"),
                package("manual", "1.0.0"),
                package("single", "1.0.0"),
            ],
        );
        let mut tx = WebTransaction::begin(&pool, owner).await?;
        let stack = tx.inventory_stack(stack_id).await?.unwrap();
        tx.import_lock(owner, team).await?;
        let plan = tx.plan_import(stack_id, &first).await?;
        assert_eq!(plan.added.len(), 3);
        assert!(matches!(
            tx.apply_import(&stack, owner, &first, plan, &[1; 32])
                .await?,
            ApplyImport::Saved
        ));
        let before = tx.stack_items(stack_id).await?;
        let stable_id = before
            .iter()
            .find(|item| item.raw_name == "single")
            .unwrap()
            .id;
        tx.commit().await?;

        let second = input("lockfile:frontend", vec![package("example", "1.0.0")]);
        let mut tx = WebTransaction::begin(&pool, owner).await?;
        let stack = tx.inventory_stack(stack_id).await?.unwrap();
        tx.import_lock(owner, team).await?;
        let plan = tx.plan_import(stack_id, &second).await?;
        assert!(plan.added.is_empty());
        assert!(matches!(
            tx.apply_import(&stack, owner, &second, plan, &[2; 32])
                .await?,
            ApplyImport::Saved
        ));
        tx.commit().await?;

        let replacement = input("lockfile:backend", vec![package("single", "2.0.0")]);
        let mut tx = WebTransaction::begin(&pool, owner).await?;
        let stack = tx.inventory_stack(stack_id).await?.unwrap();
        tx.import_lock(owner, team).await?;
        let plan = tx.plan_import(stack_id, &replacement).await?;
        assert_eq!((plan.updated_count(), plan.removed_count()), (1, 1));
        assert!(matches!(
            tx.apply_import(&stack, owner, &replacement, plan, &[3; 32])
                .await?,
            ApplyImport::Saved
        ));
        let after = tx.stack_items(stack_id).await?;
        assert_eq!(after.len(), 3);
        assert!(
            after
                .iter()
                .any(|item| item.id == stable_id && item.version_spec == "2.0.0")
        );
        assert!(after.iter().any(|item| item.raw_name == "manual"));
        assert!(
            after
                .iter()
                .any(|item| item.raw_name == "example" && item.version_spec == "1.0.0")
        );
        // The previous image used these queries without filtering removed_at.
        let legacy_rows: Vec<Uuid> = query_scalar(
            "SELECT id FROM app.stack_item WHERE stack_id = $1 ORDER BY raw_name, version_spec, id",
        )
        .bind(stack_id)
        .fetch_all(&mut *tx.0)
        .await?;
        assert_eq!(
            legacy_rows,
            after.iter().map(|item| item.id).collect::<Vec<_>>()
        );
        let legacy_count: i64 = query_scalar(
            "SELECT count(*) FROM app.stack_item AS item
                JOIN app.stack AS stack ON stack.id = item.stack_id WHERE stack.team_id = $1",
        )
        .bind(team.0)
        .fetch_one(&mut *tx.0)
        .await?;
        assert_eq!(legacy_count, 3);
        tx.commit().await?;
        let retired: i64 = query_scalar(
            "SELECT count(*) FROM app.stack_item WHERE stack_id = $1 AND removed_at IS NOT NULL",
        )
        .bind(stack_id)
        .fetch_one(&admin)
        .await?;
        assert_eq!(retired, 1);

        let mut tx = WebTransaction::begin(&pool, another).await?;
        assert!(tx.inventory_stack(stack_id).await?.is_none());
        assert!(tx.stack_items(stack_id).await?.is_empty());
        assert!(
            !query_scalar::<_, bool>("SELECT app.remove_stack_item($1, $2)")
                .bind(stack_id)
                .bind(stable_id)
                .fetch_one(&mut *tx.0)
                .await?
        );
        tx.commit().await?;

        let mut tx = WebTransaction::begin(&pool, owner).await?;
        let stack = tx.inventory_stack(stack_id).await?.unwrap();
        assert_eq!(
            tx.stack_item_name_and_version(stack_id, stable_id).await?,
            Some(("single".into(), "2.0.0".into()))
        );
        assert!(tx.remove_stack_item(&stack, stable_id).await?);
        assert!(!tx.remove_stack_item(&stack, stable_id).await?);
        assert!(
            tx.stack_item_name_and_version(stack_id, stable_id)
                .await?
                .is_none()
        );
        assert_eq!(tx.stack_items(stack_id).await?.len(), 2);
        let plan = tx.plan_import(stack_id, &replacement).await?;
        assert_eq!((plan.added.len(), plan.removed_count()), (1, 0));
        tx.commit().await?;
        pool.close().await;
        Ok(())
    }
}

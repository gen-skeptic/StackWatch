//! Tenant queries on the web role's request pool.

use sqlx::{PgPool, Postgres, Transaction, query, query_as};
use uuid::Uuid;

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
            "SELECT id, raw_name, version_spec FROM app.stack_item
              WHERE stack_id = $1 ORDER BY raw_name, version_spec, id",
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
             RETURNING id, raw_name, version_spec",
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

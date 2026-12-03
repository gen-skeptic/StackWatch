//! Tenant queries on the web role's request pool.

use sqlx::{PgPool, Postgres, Transaction, query, query_as};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TeamId(pub Uuid);

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct Stack {
    pub id: Uuid,
    pub name: String,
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

    pub async fn commit(self) -> sqlx::Result<()> {
        self.0.commit().await
    }
}

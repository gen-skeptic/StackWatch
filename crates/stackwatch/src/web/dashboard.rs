use askama::Template;
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::routing::get;
use sqlx::{FromRow, PgPool, query_as};
use uuid::Uuid;

use crate::database::tenant::WebTransaction;
use crate::ui::{self, Layout};

use super::authz::{Access, Principal};
use super::errors::AppError;
use super::stack::Routes;

pub(crate) fn routes(pool: PgPool) -> Routes {
    Routes::new()
        .route(Access::SignedIn, "/dashboard", get(dashboard))
        .with_state(pool)
}

#[derive(FromRow)]
struct StackSummary {
    id: Uuid,
    name: String,
    software: i64,
    findings: i64,
    sites: i64,
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct Dashboard {
    layout: Layout,
    stacks: Vec<StackSummary>,
    software: i64,
    findings: i64,
    sites: i64,
}

async fn dashboard(State(pool): State<PgPool>, principal: Principal) -> Result<Response, AppError> {
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    let mut tx = WebTransaction::begin(&pool, user)
        .await
        .map_err(|_| AppError::Internal)?;
    let stacks: Vec<StackSummary> = query_as(
        "SELECT stack.id, stack.name,
            (SELECT count(*) FROM app.stack_item AS item
             WHERE item.stack_id = stack.id AND item.removed_at IS NULL) AS software,
            (SELECT count(*) FROM app.finding AS finding
             JOIN app.stack_item AS item ON item.id = finding.stack_item_id
             WHERE item.stack_id = stack.id AND item.removed_at IS NULL
               AND finding.state <> 'resolved') AS findings,
            (SELECT count(*) FROM app.site AS site WHERE site.stack_id = stack.id) AS sites
         FROM app.stack AS stack
         ORDER BY stack.name, stack.id",
    )
    .fetch_all(tx.connection())
    .await
    .map_err(|_| AppError::Internal)?;
    tx.commit().await.map_err(|_| AppError::Internal)?;

    let mut response = ui::render(
        &Dashboard {
            layout: Layout::signed_in("Dashboard", "/dashboard"),
            software: stacks.iter().map(|stack| stack.software).sum(),
            findings: stacks.iter().map(|stack| stack.findings).sum(),
            sites: stacks.iter().map(|stack| stack.sites).sum(),
            stacks,
        },
        true,
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    Ok(response)
}

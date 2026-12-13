use askama::Template;
use axum::extract::{RawQuery, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::routing::get;
use sqlx::{FromRow, PgPool, query_as};
use time::Date;
use uuid::Uuid;

use crate::database::tenant::WebTransaction;
use crate::ui::{self, Layout};

use super::authz::{Access, Principal};
use super::errors::AppError;
use super::stack::Routes;

pub(crate) fn routes(pool: PgPool, recommendations_enabled: bool) -> Routes {
    Routes::new()
        .route(Access::SignedIn, "/dashboard", get(dashboard))
        .with_state(DashboardState {
            pool,
            recommendations_enabled,
        })
}

#[derive(Clone)]
struct DashboardState {
    pool: PgPool,
    recommendations_enabled: bool,
}

#[derive(FromRow)]
struct StackSummary {
    id: Uuid,
    name: String,
    software: i64,
    findings: i64,
    sites: i64,
}

#[derive(FromRow)]
struct CheckSummary {
    checked: i64,
    unmatched: i64,
    partial: i64,
    pending: i64,
    dated: i64,
    average_age_days: Option<i64>,
}

struct CoverageGroup {
    key: &'static str,
    label: &'static str,
    color: &'static str,
    count: i64,
    start: i64,
}

impl CheckSummary {
    fn groups(&self) -> [CoverageGroup; 4] {
        let mut start = 0;
        [
            (
                "checked",
                "Checked or lifecycle checked",
                "mint",
                self.checked,
            ),
            ("partly_checked", "Partly checked", "caution", self.partial),
            (
                "not_matched",
                "Without a catalog match",
                "quiet",
                self.unmatched,
            ),
            ("pending", "No current result", "lavender", self.pending),
        ]
        .map(|(key, label, color, count)| {
            let group = CoverageGroup {
                key,
                label,
                color,
                count,
                start,
            };
            start += count;
            group
        })
    }
}

#[derive(FromRow)]
struct CoverageItem {
    item_id: Uuid,
    stack_id: Uuid,
    stack_name: String,
    name: String,
    version: String,
}

struct CoveragePage {
    group: CoverageGroup,
    items: Vec<CoverageItem>,
    offset: i64,
}

const PAGE_SIZE: i64 = 50;

async fn coverage_page(
    tx: &mut WebTransaction,
    checks: &CheckSummary,
    query: &str,
) -> Result<Option<CoveragePage>, AppError> {
    let mut params = url::form_urlencoded::parse(query.as_bytes());
    let Some((_, key)) = params.clone().find(|(name, _)| name == "coverage") else {
        return Ok(None);
    };
    let Some(group) = checks.groups().into_iter().find(|g| g.key == key) else {
        return Ok(None);
    };
    let offset = params
        .find(|(name, _)| name == "offset")
        .and_then(|(_, value)| value.parse::<i64>().ok())
        .filter(|n| (0..group.count).contains(n) && n % PAGE_SIZE == 0)
        .unwrap_or_default();
    let items = query_as(
        "SELECT item.id AS item_id, stack.id AS stack_id, stack.name AS stack_name,
                item.raw_name AS name, item.version_spec AS version
           FROM app.stack_item AS item
           JOIN app.stack AS stack ON stack.id = item.stack_id
           LEFT JOIN app.item_check AS result ON result.stack_item_id = item.id
                AND result.version = COALESCE(item.version_resolved, item.version_spec)
          WHERE item.removed_at IS NULL
            AND CASE WHEN result.status = 'lifecycle_checked' THEN 'checked'
                     ELSE COALESCE(result.status, 'pending') END = $1
          ORDER BY stack.name, item.raw_name, item.id
          LIMIT $2 OFFSET $3",
    )
    .bind(group.key)
    .bind(PAGE_SIZE)
    .bind(offset)
    .fetch_all(tx.connection())
    .await
    .map_err(|_| AppError::Internal)?;
    Ok(Some(CoveragePage {
        group,
        items,
        offset,
    }))
}

#[derive(FromRow)]
struct OldestSoftware {
    item_id: Uuid,
    stack_id: Uuid,
    stack_name: String,
    name: String,
    version: String,
    released_on: Date,
    age_days: i32,
}

#[derive(FromRow)]
struct SoftwareCategory {
    category: String,
    versions: i64,
}

#[derive(Template)]
#[template(path = "dashboard.html")]
struct Dashboard {
    layout: Layout,
    stacks: Vec<StackSummary>,
    software: i64,
    findings: i64,
    sites: i64,
    checks: CheckSummary,
    coverage: Option<CoveragePage>,
    oldest: Vec<OldestSoftware>,
    categories: Vec<SoftwareCategory>,
    recommendations_enabled: bool,
}

async fn dashboard(
    State(state): State<DashboardState>,
    principal: Principal,
    RawQuery(query): RawQuery,
) -> Result<Response, AppError> {
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    let mut tx = WebTransaction::begin(&state.pool, user)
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
    let checks = query_as(
        "SELECT count(*) FILTER (WHERE result.status IN ('checked', 'lifecycle_checked')) AS checked,
                count(*) FILTER (WHERE result.status IS NULL) AS pending,
                count(*) FILTER (WHERE result.status = 'not_matched') AS unmatched,
                count(*) FILTER (WHERE result.status = 'partly_checked') AS partial,
                count(result.released_on) AS dated,
                pg_catalog.round(pg_catalog.avg(((pg_catalog.now() AT TIME ZONE 'UTC')::date)
                                               - result.released_on))::bigint AS average_age_days
           FROM app.stack_item AS item
           LEFT JOIN app.item_check AS result ON result.stack_item_id = item.id
                AND result.version = COALESCE(item.version_resolved, item.version_spec)
          WHERE item.removed_at IS NULL",
    )
    .fetch_one(tx.connection())
    .await
    .map_err(|_| AppError::Internal)?;
    let coverage = coverage_page(&mut tx, &checks, query.as_deref().unwrap_or_default()).await?;
    let oldest = query_as(
        "SELECT item.id AS item_id, stack.id AS stack_id, stack.name AS stack_name,
                item.raw_name AS name, item.version_spec AS version, result.released_on,
                ((pg_catalog.now() AT TIME ZONE 'UTC')::date) - result.released_on AS age_days
           FROM app.stack_item AS item
           JOIN app.stack AS stack ON stack.id = item.stack_id
           JOIN app.item_check AS result ON result.stack_item_id = item.id
                AND result.version = COALESCE(item.version_resolved, item.version_spec)
          WHERE item.removed_at IS NULL AND result.released_on IS NOT NULL
          ORDER BY result.released_on, item.raw_name, item.id
          LIMIT 12",
    )
    .fetch_all(tx.connection())
    .await
    .map_err(|_| AppError::Internal)?;
    let categories = query_as(
        "SELECT CASE WHEN kind = 'product' THEN 'Products and container images'
                     WHEN ecosystem = 'pacman' THEN 'Pacman packages'
                     WHEN ecosystem = 'dpkg' THEN 'Dpkg packages'
                     WHEN ecosystem = 'snap' THEN 'Snap packages'
                     WHEN ecosystem = 'npm' THEN 'npm packages'
                     WHEN ecosystem = 'pypi' THEN 'PyPI packages'
                     WHEN ecosystem = 'go' THEN 'Go modules'
                     WHEN ecosystem = 'crates.io' THEN 'Rust crates'
                     ELSE 'Other packages' END AS category, count(*) AS versions
           FROM app.stack_item WHERE removed_at IS NULL
           GROUP BY category ORDER BY versions DESC, category",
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
            checks,
            coverage,
            oldest,
            categories,
            recommendations_enabled: state.recommendations_enabled,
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

use askama::Template;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use serde::Deserialize;
use sqlx::{FromRow, PgPool, query, query_as, query_scalar};
use tower_sessions::Session;
use uuid::Uuid;

use crate::config::BaseUrl;
use crate::database::tenant::WebTransaction;
use crate::site_grading::hostname;
use crate::ui::{self, Layout};

use super::authz::{Access, Principal};
use super::errors::{self, AppError};
use super::protected::{FormOrigin, ProtectedForm};
use super::session::form_token;
use super::stack::Routes;

#[derive(Clone)]
struct SitesState {
    pool: PgPool,
    base: BaseUrl,
    checks_enabled: bool,
}

impl FormOrigin for SitesState {
    fn form_origin(&self) -> &BaseUrl {
        &self.base
    }
}

pub(crate) fn routes(pool: PgPool, base: BaseUrl) -> Routes {
    let checks_enabled = std::env::var("STACKWATCH_SITE_GRADING_ENABLED").as_deref() == Ok("true");
    Routes::new()
        .route(Access::SignedIn, "/sites", get(index))
        .route(
            Access::SignedIn,
            "/sites/new",
            get(new_site).post(add).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            Access::SignedIn,
            "/sites/{id}",
            get(detail).post(request).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            Access::SignedIn,
            "/sites/{id}/remove",
            get(remove_form)
                .post(remove)
                .layer(DefaultBodyLimit::max(4096)),
        )
        .with_state(SitesState {
            pool,
            base,
            checks_enabled,
        })
}

#[derive(FromRow)]
struct Site {
    id: Uuid,
    hostname: String,
    verify_token: Uuid,
    state: String,
    stack_name: String,
    verification_attempted: bool,
    can_remove: bool,
}

impl Site {
    fn status(&self) -> &'static str {
        match self.state.as_str() {
            "queued" => "Check queued",
            "checking" => "Checking DNS and headers",
            "ready" => "DNS control verified",
            "lapsed" => "DNS verification lapsed",
            "failed" => "DNS control verified. Header check failed.",
            "pending" if self.verification_attempted => "DNS verification unsuccessful",
            _ => "Needs DNS verification",
        }
    }

    fn check_pending(&self) -> bool {
        matches!(self.state.as_str(), "queued" | "checking")
    }

    fn verification_needs_attention(&self) -> bool {
        self.state == "lapsed" || (self.state == "pending" && self.verification_attempted)
    }
}

#[derive(FromRow)]
struct Scan {
    grade: String,
    score: i32,
    tests_passed: i32,
    tests_failed: i32,
    details_url: String,
    algorithm_version: i16,
    changed_algorithm: bool,
    scanned_at: String,
    stale: bool,
}

#[derive(FromRow)]
struct StackChoice {
    id: Uuid,
    name: String,
}

#[derive(Template)]
#[template(path = "sites.html")]
struct Index {
    layout: Layout,
    sites: Vec<Site>,
    checks_enabled: bool,
}

#[derive(Template)]
#[template(path = "site-new.html")]
struct Add {
    layout: Layout,
    stacks: Vec<StackChoice>,
    csrf: String,
    error: Option<&'static str>,
}

#[derive(Template)]
#[template(path = "site.html")]
struct Detail {
    layout: Layout,
    site: Site,
    scan: Option<Scan>,
    csrf: String,
    can_check: bool,
    checks_enabled: bool,
}

#[derive(Template)]
#[template(path = "site-remove.html")]
struct Remove {
    layout: Layout,
    site: Site,
    csrf: String,
}

const SELECT: &str =
    "SELECT site.id, site.hostname, site.verify_token, site.state, stack.name AS stack_name,
            site.last_verified_check_at IS NOT NULL AS verification_attempted,
            app.can_edit_stack(site.stack_id) AS can_remove
 FROM app.site JOIN app.stack ON stack.id=site.stack_id";

async fn begin(state: &SitesState, principal: Principal) -> Result<WebTransaction, AppError> {
    WebTransaction::begin(&state.pool, principal.user_id().ok_or(AppError::NotFound)?)
        .await
        .map_err(|_| AppError::Internal)
}

async fn index(
    State(state): State<SitesState>,
    principal: Principal,
) -> Result<Response, AppError> {
    let mut tx = begin(&state, principal).await?;
    let sites = query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY site.hostname, site.id"
    )))
    .fetch_all(tx.connection())
    .await
    .map_err(|_| AppError::Internal)?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(render(&Index {
        layout: Layout::signed_in("Sites", "/sites"),
        sites,
        checks_enabled: state.checks_enabled,
    }))
}

async fn choices(
    tx: &mut WebTransaction,
    principal: Principal,
) -> Result<Vec<StackChoice>, AppError> {
    query_as("SELECT stack.id, stack.name FROM app.stack AS stack
        JOIN app.team_member AS member ON member.team_id=stack.team_id
        JOIN app.email_address AS email ON email.user_id=member.user_id
        WHERE member.user_id=$1 AND member.role IN ('owner','editor') AND email.verified_at IS NOT NULL
        ORDER BY stack.name, stack.id")
        .bind(principal.user_id().ok_or(AppError::NotFound)?.0)
        .fetch_all(tx.connection()).await.map_err(|_| AppError::Internal)
}

async fn new_site(
    State(state): State<SitesState>,
    principal: Principal,
    session: Session,
) -> Result<Response, AppError> {
    let mut tx = begin(&state, principal).await?;
    let stacks = choices(&mut tx, principal).await?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(render(&Add {
        layout: Layout::signed_in("Add site", "/sites"),
        stacks,
        csrf: form_token(&session).await.map_err(|_| AppError::Internal)?,
        error: None,
    }))
}

#[derive(Deserialize)]
struct AddFields {
    stack_id: String,
    hostname: String,
}

async fn add(
    State(state): State<SitesState>,
    principal: Principal,
    session: Session,
    ProtectedForm(form): ProtectedForm<AddFields>,
) -> Result<Response, AppError> {
    let stack_id: Uuid = form.stack_id.parse().map_err(|_| AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let stacks = choices(&mut tx, principal).await?;
    if !stacks.iter().any(|stack| stack.id == stack_id) {
        return Err(AppError::Forbidden);
    }
    let error = if let Some(name) = hostname(&form.hostname) {
        let team: Uuid = query_scalar("SELECT team_id FROM app.stack WHERE id=$1")
            .bind(stack_id)
            .fetch_optional(tx.connection())
            .await
            .map_err(|_| AppError::Internal)?
            .ok_or(AppError::NotFound)?;
        query("SELECT pg_catalog.pg_advisory_xact_lock(pg_catalog.hashtextextended('stackwatch:sites:' || $1::uuid::text, 0))")
            .bind(team).execute(tx.connection()).await.map_err(|_| AppError::Internal)?;
        let count: i64 = query_scalar("SELECT count(*) FROM app.site JOIN app.stack ON stack.id=site.stack_id WHERE stack.team_id=$1")
            .bind(team).fetch_one(tx.connection()).await.map_err(|_| AppError::Internal)?;
        if count >= 5 {
            "This team has reached the five-site limit."
        } else {
            let id: Option<Uuid> = query_scalar(
                "INSERT INTO app.site (stack_id,hostname) VALUES ($1,$2)
                ON CONFLICT (stack_id,hostname) DO NOTHING RETURNING id",
            )
            .bind(stack_id)
            .bind(name)
            .fetch_optional(tx.connection())
            .await
            .map_err(|_| AppError::Internal)?;
            if let Some(id) = id {
                tx.commit().await.map_err(|_| AppError::Internal)?;
                return Ok(Redirect::to(&format!("/sites/{id}")).into_response());
            }
            "This hostname is already in the selected stack."
        }
    } else {
        "Enter a public hostname, such as www.example.com."
    };
    Ok(errors::deliberate_error(
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            render(&Add {
                layout: Layout::signed_in("Add site", "/sites"),
                stacks,
                csrf: form_token(&session).await.map_err(|_| AppError::Internal)?,
                error: Some(error),
            }),
        )
            .into_response(),
    ))
}

async fn detail(
    State(state): State<SitesState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
) -> Result<Response, AppError> {
    let id: Uuid = id.parse().map_err(|_| AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let site = visible_site(&mut tx, id).await?;
    let scan = query_as("SELECT grade, score, tests_passed, tests_failed, details_url, algorithm_version,
        COALESCE(algorithm_version <> lead(algorithm_version) OVER (ORDER BY scanned_at DESC,id DESC),false) AS changed_algorithm,
        pg_catalog.to_char(scanned_at AT TIME ZONE 'UTC', 'YYYY-MM-DD HH24:MI') AS scanned_at,
        scanned_at < pg_catalog.now() - interval '14 days' AS stale
        FROM app.site_scan WHERE site_id=$1 ORDER BY app.site_scan.scanned_at DESC,id DESC LIMIT 1")
        .bind(id).fetch_optional(tx.connection()).await.map_err(|_| AppError::Internal)?;
    let can_check = can_request(&mut tx, principal, id).await?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(render(&Detail {
        layout: Layout::signed_in("Site", "/sites"),
        site,
        scan,
        can_check,
        checks_enabled: state.checks_enabled,
        csrf: form_token(&session).await.map_err(|_| AppError::Internal)?,
    }))
}

async fn visible_site(tx: &mut WebTransaction, id: Uuid) -> Result<Site, AppError> {
    query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE site.id=$1")))
        .bind(id)
        .fetch_optional(tx.connection())
        .await
        .map_err(|_| AppError::Internal)?
        .ok_or(AppError::NotFound)
}

async fn remove_form(
    State(state): State<SitesState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
) -> Result<Response, AppError> {
    let id: Uuid = id.parse().map_err(|_| AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let site = visible_site(&mut tx, id).await?;
    if !site.can_remove {
        return Err(AppError::Forbidden);
    }
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(render(&Remove {
        layout: Layout::signed_in("Remove site", "/sites"),
        site,
        csrf: form_token(&session).await.map_err(|_| AppError::Internal)?,
    }))
}

async fn remove(
    State(state): State<SitesState>,
    principal: Principal,
    Path(id): Path<String>,
    ProtectedForm(form): ProtectedForm<SiteAction>,
) -> Result<Response, AppError> {
    let id: Uuid = id.parse().map_err(|_| AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let site = visible_site(&mut tx, id).await?;
    if form.action != "remove" || !site.can_remove {
        return Err(AppError::Forbidden);
    }
    let result = query("DELETE FROM app.site WHERE id=$1")
        .bind(id)
        .execute(tx.connection())
        .await
        .map_err(|_| AppError::Internal)?;
    if result.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(Redirect::to("/sites").into_response())
}

async fn can_request(
    tx: &mut WebTransaction,
    principal: Principal,
    id: Uuid,
) -> Result<bool, AppError> {
    query_scalar(
        "SELECT EXISTS (SELECT 1 FROM app.site JOIN app.stack ON stack.id=site.stack_id
      JOIN app.team_member AS member ON member.team_id=stack.team_id JOIN app.email_address AS email
      ON email.user_id=member.user_id WHERE site.id=$1 AND member.user_id=$2
      AND member.role IN ('owner','editor') AND email.verified_at IS NOT NULL)",
    )
    .bind(id)
    .bind(principal.user_id().ok_or(AppError::NotFound)?.0)
    .fetch_one(tx.connection())
    .await
    .map_err(|_| AppError::Internal)
}

#[derive(Deserialize)]
struct SiteAction {
    action: String,
}

async fn request(
    State(state): State<SitesState>,
    principal: Principal,
    Path(id): Path<String>,
    ProtectedForm(form): ProtectedForm<SiteAction>,
) -> Result<Response, AppError> {
    let id: Uuid = id.parse().map_err(|_| AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let known: bool = query_scalar("SELECT EXISTS (SELECT 1 FROM app.site WHERE id=$1)")
        .bind(id)
        .fetch_one(tx.connection())
        .await
        .map_err(|_| AppError::Internal)?;
    if !known {
        return Err(AppError::NotFound);
    }
    if form.action != "check" || !can_request(&mut tx, principal, id).await? {
        return Err(AppError::Forbidden);
    }
    let path = format!("/sites/{id}");
    if !state.checks_enabled {
        return Ok(Redirect::to(&path).into_response());
    }
    query("UPDATE app.site SET state='queued', next_scan_at=pg_catalog.now()
           WHERE id=$1 AND state NOT IN ('queued','checking') AND
             (last_verified_check_at IS NULL OR last_verified_check_at <= pg_catalog.now()-interval '60 seconds')")
        .bind(id).execute(tx.connection()).await.map_err(|_| AppError::Internal)?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(Redirect::to(&path).into_response())
}

fn render(page: &impl Template) -> Response {
    let mut response = ui::render(page, true);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

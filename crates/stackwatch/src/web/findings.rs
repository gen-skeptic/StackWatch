use askama::Template;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool, query, query_as};
use time::OffsetDateTime;
use tower_sessions::Session;
use uuid::Uuid;

use crate::config::BaseUrl;
use crate::database::tenant::WebTransaction;
use crate::ui::{self, Layout};

use super::authz::{Access, Principal};
use super::errors::AppError;
use super::protected::{FormOrigin, ProtectedForm};
use super::session::form_token;
use super::stack::Routes;

#[derive(Clone)]
struct FindingsState {
    pool: PgPool,
    base: BaseUrl,
}

impl FormOrigin for FindingsState {
    fn form_origin(&self) -> &BaseUrl {
        &self.base
    }
}

pub(crate) fn routes(pool: PgPool, base: BaseUrl) -> Routes {
    Routes::new()
        .route(Access::SignedIn, "/findings", get(index))
        .route(
            Access::SignedIn,
            "/findings/{id}",
            get(detail)
                .post(acknowledge)
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(Access::Public, "/about-data", get(about))
        .with_state(FindingsState { pool, base })
}

#[derive(FromRow)]
struct Finding {
    id: Uuid,
    kind: String,
    state: String,
    confidence: String,
    subject_key: String,
    raw_name: String,
    version_spec: String,
    stack_id: Uuid,
    stack_name: String,
    evidence: Value,
    ack_note: Option<String>,
}

impl Finding {
    fn title(&self) -> &str {
        self.evidence["title"].as_str().unwrap_or(&self.subject_key)
    }

    fn status(&self) -> &str {
        match self.kind.as_str() {
            "kev" => "Actively exploited",
            "malware" => "Malicious package",
            "vuln" => "Known vulnerability",
            "eol"
                if self.evidence["status"].as_str() != Some("eol_reached")
                    && self.evidence["eol_date"].as_str().is_some_and(|date| {
                        time::Date::parse(
                            date,
                            &time::macros::format_description!("[year]-[month]-[day]"),
                        )
                        .is_ok_and(|date| date > OffsetDateTime::now_utc().date())
                    }) =>
            {
                "End of life soon"
            }
            _ => "End of life",
        }
    }

    fn source(&self) -> &str {
        self.evidence["source"]
            .as_str()
            .unwrap_or("Source unavailable")
    }

    fn license(&self) -> &str {
        self.evidence["license"]
            .as_str()
            .unwrap_or("See the source")
    }

    fn link(&self) -> Option<&str> {
        let link = self.evidence["source_url"].as_str()?;
        let parsed = url::Url::parse(link).ok()?;
        (parsed.scheme() == "https"
            && parsed.host().is_some()
            && parsed.username().is_empty()
            && parsed.password().is_none())
        .then_some(link)
    }

    fn active(&self) -> bool {
        self.state != "resolved"
    }

    fn note_required(&self) -> bool {
        matches!(self.kind.as_str(), "malware" | "kev")
    }
}

const SELECT: &str = "SELECT f.id, f.kind, f.state, f.confidence, f.subject_key, f.evidence,
       s.id AS stack_id, s.name AS stack_name, i.raw_name, i.version_spec, f.ack_note
  FROM app.finding AS f JOIN app.stack_item AS i ON i.id = f.stack_item_id
  JOIN app.stack AS s ON s.id = i.stack_id";

async fn index(
    State(state): State<FindingsState>,
    principal: Principal,
) -> Result<Response, AppError> {
    let mut tx = begin(&state, principal).await?;
    let entries = query_as(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE f.state <> 'resolved' ORDER BY
         CASE f.kind WHEN 'malware' THEN 1 WHEN 'kev' THEN 2 WHEN 'vuln' THEN 3 ELSE 4 END,
         f.first_seen_at DESC, f.id LIMIT 200"
    )))
    .fetch_all(tx.connection())
    .await
    .map_err(|_| AppError::Internal)?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(render(&Index {
        layout: Layout::signed_in("Findings", "/findings"),
        entries,
    }))
}

async fn detail(
    State(state): State<FindingsState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
) -> Result<Response, AppError> {
    let id = id.parse().map_err(|_| AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let finding = by_id(&mut tx, id).await?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    let csrf = form_token(&session).await.map_err(|_| AppError::Internal)?;
    Ok(render(&Detail {
        layout: Layout::signed_in("Finding", "/findings"),
        finding,
        csrf,
        error: None,
    }))
}

#[derive(Deserialize)]
struct Acknowledgement {
    note: String,
    action: String,
}

async fn acknowledge(
    State(state): State<FindingsState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    ProtectedForm(form): ProtectedForm<Acknowledgement>,
) -> Result<Response, AppError> {
    let id = id.parse().map_err(|_| AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let finding = by_id(&mut tx, id).await?;
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    let note = form.note.trim();
    let next = match form.action.as_str() {
        "clear" => "open",
        "acknowledge" => "acknowledged",
        _ => return Err(AppError::Forbidden),
    };
    if next == "acknowledged"
        && ((finding.note_required() && note.is_empty())
            || note.chars().count() > 512
            || note.chars().any(char::is_control))
    {
        let csrf = form_token(&session).await.map_err(|_| AppError::Internal)?;
        let response = render(&Detail {
            layout: Layout::signed_in("Finding", "/findings"),
            finding,
            csrf,
            error: Some("Enter a short note to acknowledge this finding."),
        });
        return Ok(super::errors::deliberate_error(
            (axum::http::StatusCode::UNPROCESSABLE_ENTITY, response).into_response(),
        ));
    }
    let updated = query("UPDATE app.finding SET state=$2, ack_note=$3, ack_by=$4 WHERE id=$1")
        .bind(id)
        .bind(next)
        .bind(
            (next == "acknowledged")
                .then_some(note)
                .filter(|note| !note.is_empty()),
        )
        .bind((next == "acknowledged").then_some(user.0))
        .execute(tx.connection())
        .await
        .map_err(|_| AppError::Internal)?;
    if updated.rows_affected() != 1 {
        return Err(AppError::Forbidden);
    }
    tx.commit().await.map_err(|_| AppError::Internal)?;
    Ok(Redirect::to(&format!("/findings/{id}")).into_response())
}

async fn begin(state: &FindingsState, principal: Principal) -> Result<WebTransaction, AppError> {
    WebTransaction::begin(&state.pool, principal.user_id().ok_or(AppError::NotFound)?)
        .await
        .map_err(|_| AppError::Internal)
}

async fn by_id(tx: &mut WebTransaction, id: Uuid) -> Result<Finding, AppError> {
    query_as(sqlx::AssertSqlSafe(format!("{SELECT} WHERE f.id=$1")))
        .bind(id)
        .fetch_optional(tx.connection())
        .await
        .map_err(|_| AppError::Internal)?
        .ok_or(AppError::NotFound)
}

fn render(page: &impl Template) -> Response {
    let mut response = ui::render(page, true);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

async fn about() -> Response {
    ui::render(
        &About {
            layout: Layout::public("About our data", "/about-data"),
        },
        false,
    )
}

#[derive(Template)]
#[template(path = "findings.html")]
struct Index {
    layout: Layout,
    entries: Vec<Finding>,
}

#[derive(Template)]
#[template(path = "finding.html")]
struct Detail {
    layout: Layout,
    finding: Finding,
    csrf: String,
    error: Option<&'static str>,
}

#[derive(Template)]
#[template(path = "about-data.html")]
struct About {
    layout: Layout,
}

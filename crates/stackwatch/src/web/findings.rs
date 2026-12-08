use askama::Template;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool, query, query_as};
use time::OffsetDateTime;
use tower_sessions::Session;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::config::BaseUrl;
use crate::database::tenant::WebTransaction;
use crate::finding_ai::{self, EnqueueOutcome, Explanation, Facts, Key};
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
    ai_key: Option<Key>,
}

impl FormOrigin for FindingsState {
    fn form_origin(&self) -> &BaseUrl {
        &self.base
    }
}

pub(crate) fn routes(pool: PgPool, base: BaseUrl, ai_key: Option<Key>) -> Routes {
    Routes::new()
        .route(Access::SignedIn, "/findings", get(index))
        .route(
            Access::SignedIn,
            "/findings/{id}",
            get(detail)
                .post(acknowledge)
                .layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            Access::SignedIn,
            "/findings/{id}/explain",
            post(explain).layer(DefaultBodyLimit::max(4096)),
        )
        .route(Access::Public, "/about-data", get(about))
        .with_state(FindingsState { pool, base, ai_key })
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
                    && self
                        .eol_date()
                        .is_some_and(|date| date > OffsetDateTime::now_utc().date()) =>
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

    fn lifecycle_version(&self) -> Option<&str> {
        self.evidence["lifecycle_version"].as_str()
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

    fn public_facts(&self) -> Option<Facts> {
        let (category, source, advisory) = match (self.kind.as_str(), self.source()) {
            ("kev", "CISA KEV") => ("kev", "CISA KEV", self.advisory()?),
            ("vuln", "OSV") => ("vuln", "OSV", self.advisory()?),
            ("malware", "OSV") => ("malware", "OSV", self.advisory()?),
            ("eol", "endoflife.date") => {
                let (product, cycle) = self.subject_key.strip_prefix("eol:")?.split_once(':')?;
                if !public_identifier(product) || !public_identifier(cycle) {
                    return None;
                }
                let release = match self.eol_date() {
                    Some(date) => format!("{product} release {cycle} (end of life: {date})"),
                    None => format!("{product} release {cycle}"),
                };
                if release.len() > 160 {
                    return None;
                }
                ("eol", "endoflife.date", release)
            }
            _ => return None,
        };
        Some(Facts {
            category: category.into(),
            advisory,
            source: source.into(),
            title: self.evidence["title"]
                .as_str()
                .map(str::trim)
                .filter(|title| Facts::valid_title(title))
                .map(str::to_owned),
        })
    }

    fn advisory(&self) -> Option<String> {
        let id = self.evidence["advisory_id"].as_str()?;
        public_identifier(id).then(|| id.to_owned())
    }

    fn eol_date(&self) -> Option<time::Date> {
        time::Date::parse(
            self.evidence["eol_date"].as_str()?,
            &time::macros::format_description!("[year]-[month]-[day]"),
        )
        .ok()
    }
}

fn public_identifier(value: &str) -> bool {
    value.len() <= 100
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b':'))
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
    let explanation = explanation_view(&state, &mut tx, &finding).await?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    let csrf = form_token(&session).await.map_err(|_| AppError::Internal)?;
    Ok(render(&Detail {
        layout: Layout::signed_in("Finding", "/findings"),
        finding,
        csrf,
        error: None,
        explanation,
    }))
}

#[derive(Deserialize)]
struct ExplainForm {
    openrouter_key: String,
    model: String,
}

async fn explain(
    State(state): State<FindingsState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    ProtectedForm(form): ProtectedForm<ExplainForm>,
) -> Result<Response, AppError> {
    let api_key = Zeroizing::new(form.openrouter_key);
    let key = state.ai_key.as_ref().ok_or(AppError::NotFound)?;
    let id = id.parse().map_err(|_| AppError::NotFound)?;
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    let mut tx = begin(&state, principal).await?;
    let finding = by_id(&mut tx, id).await?;
    let facts = finding.public_facts().ok_or(AppError::NotFound)?;
    let outcome = finding_ai::enqueue(
        tx.connection(),
        key,
        user.0,
        id,
        &api_key,
        &form.model,
        &facts,
    )
    .await
    .map_err(|_| AppError::Internal)?;
    drop(api_key);
    let (status, message) = match outcome {
        EnqueueOutcome::Queued => {
            tx.commit().await.map_err(|_| AppError::Internal)?;
            return Ok(Redirect::to(&format!("/findings/{id}#explanation")).into_response());
        }
        EnqueueOutcome::Forbidden => return Err(AppError::NotFound),
        EnqueueOutcome::Busy => (
            StatusCode::TOO_MANY_REQUESTS,
            "Wait for any pending explanation to finish and try again in a minute.",
        ),
        EnqueueOutcome::InvalidKey => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a valid OpenRouter API key.",
        ),
        EnqueueOutcome::InvalidModel => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter an OpenRouter model ID in the form provider/model.",
        ),
    };
    let mut explanation = explanation_view(&state, &mut tx, &finding).await?;
    tx.commit().await.map_err(|_| AppError::Internal)?;
    if let Some(view) = &mut explanation {
        view.error = Some(message);
    }
    let csrf = form_token(&session).await.map_err(|_| AppError::Internal)?;
    let response = render(&Detail {
        layout: Layout::signed_in("Finding", "/findings"),
        finding,
        csrf,
        error: None,
        explanation,
    });
    Ok(super::errors::deliberate_error(
        (status, response).into_response(),
    ))
}

async fn explanation_view(
    state: &FindingsState,
    tx: &mut WebTransaction,
    finding: &Finding,
) -> Result<Option<ExplanationView>, AppError> {
    let Some(facts) = finding.public_facts().filter(|_| state.ai_key.is_some()) else {
        return Ok(None);
    };
    let latest = finding_ai::latest(tx.connection(), finding.id)
        .await
        .map_err(|_| AppError::Internal)?;
    Ok(Some(ExplanationView {
        facts,
        latest,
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
        let explanation = explanation_view(&state, &mut tx, &finding).await?;
        let response = render(&Detail {
            layout: Layout::signed_in("Finding", "/findings"),
            finding,
            csrf,
            error: Some("Enter a short note to acknowledge this finding."),
            explanation,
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
    explanation: Option<ExplanationView>,
}

struct ExplanationView {
    facts: Facts,
    latest: Option<Explanation>,
    error: Option<&'static str>,
}

impl ExplanationView {
    fn pending(&self) -> bool {
        self.latest
            .as_ref()
            .is_some_and(|job| matches!(job.status.as_str(), "queued" | "running"))
    }
}

#[derive(Template)]
#[template(path = "about-data.html")]
struct About {
    layout: Layout,
}

use askama::Template;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, query_as};
use tower_sessions::Session;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::finding_ai::{
    self, EnqueueOutcome, Explanation, MATCH_REVIEW_MODEL, MatchCandidate, MatchReviewFacts,
};

use super::{
    AppError, Layout, Principal, Stack, WebTransaction, WorkspaceForm, WorkspaceState, csrf_token,
    db, form_error, layout, render, visible_stack,
};

#[derive(FromRow)]
struct Observed {
    id: Uuid,
    raw_name: String,
    version_spec: String,
}

#[derive(FromRow)]
struct Candidate {
    catalog_id: String,
    name: String,
    version: String,
}

struct Review {
    stack: Stack,
    observed: Observed,
    candidates: Vec<Candidate>,
}

impl Review {
    fn facts(&self) -> MatchReviewFacts {
        MatchReviewFacts {
            name: self.observed.raw_name.clone(),
            reported_version: self.observed.version_spec.clone(),
            candidates: self
                .candidates
                .iter()
                .map(|candidate| MatchCandidate {
                    catalog_id: candidate.catalog_id.clone(),
                    name: candidate.name.clone(),
                    version: candidate.version.clone(),
                })
                .collect(),
        }
    }
}

fn snapshot(payload: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(payload.as_bytes()))
}

async fn review(
    state: &WorkspaceState,
    principal: Principal,
    id: &str,
    item: &str,
) -> Result<(WebTransaction, Review), AppError> {
    state.recommendations.as_ref().ok_or(AppError::NotFound)?;
    let item_id = Uuid::parse_str(item).map_err(|_| AppError::NotFound)?;
    let (mut tx, stack) = visible_stack(state, principal, id).await?;
    let observed: Observed = db(query_as(
        "SELECT id, raw_name, version_spec FROM app.stack_item
          WHERE stack_id = $1 AND id = $2 AND removed_at IS NULL AND kind = 'product'",
    )
    .bind(stack.stack.id)
    .bind(item_id)
    .fetch_optional(tx.connection())
    .await)?
    .ok_or(AppError::NotFound)?;
    let versions: Vec<&str> = observed
        .version_spec
        .split(|character: char| !character.is_ascii_digit() && character != '.')
        .map(|value| value.trim_matches('.'))
        .filter(|value| value.len() <= 32 && value.contains('.'))
        .take(6)
        .collect();
    let candidates = db(query_as(
        "WITH observed AS (
             SELECT pg_catalog.regexp_replace(pg_catalog.lower($1), '[^a-z0-9]', '', 'g') AS name
         ), products AS (
             SELECT p.id,p.key,p.name,
                    pg_catalog.regexp_replace(pg_catalog.lower(p.name), '[^a-z0-9]', '', 'g') AS label,
                    pg_catalog.regexp_replace(pg_catalog.lower(p.key), '[^a-z0-9]', '', 'g') AS slug
               FROM catalog.product AS p
         )
         SELECT p.key AS catalog_id, p.name, release.cycle AS version
           FROM observed, products AS p
           JOIN LATERAL (
                SELECT cycle FROM catalog.eol_release AS release
                 WHERE release.product_id = p.id AND EXISTS (
                       SELECT 1 FROM pg_catalog.unnest($2::text[]) AS saved(version)
                        WHERE saved.version = release.cycle
                           OR pg_catalog.starts_with(saved.version, release.cycle || '.')
                 )
                 ORDER BY pg_catalog.length(cycle) DESC, cycle LIMIT 1
           ) AS release ON true
          WHERE EXISTS (SELECT 1 FROM catalog.source_state
              WHERE source = 'eol' AND status = 'ready'
                AND last_success_at > pg_catalog.now() - interval '24 hours')
            AND (
                 observed.name IN (p.slug, p.label)
                 OR (pg_catalog.length(observed.name) >= 5 AND (
                     pg_catalog.strpos(p.label, observed.name) > 0
                     OR (pg_catalog.length(p.slug) >= 5 AND pg_catalog.strpos(observed.name, p.slug) > 0)
                 ))
            )
          ORDER BY (observed.name IN (p.slug, p.label)) DESC, p.name, p.key LIMIT 8",
    )
    .bind(&observed.raw_name)
    .bind(&versions)
    .fetch_all(tx.connection())
    .await)?;
    let mut review = Review {
        stack: stack.stack,
        observed,
        candidates,
    };
    while !review.candidates.is_empty() && review.facts().checked_json().is_none() {
        review.candidates.pop();
    }
    Ok((tx, review))
}

pub(super) async fn page(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path((id, item)): Path<(String, String)>,
    session: Session,
) -> Result<Response, AppError> {
    let (mut tx, review) = review(&state, principal, &id, &item).await?;
    let latest = db(finding_ai::latest_match_review(tx.connection(), review.observed.id).await)?;
    db(tx.commit().await)?;
    Ok(render(&MatchPage::new(
        review,
        latest,
        csrf_token(&session).await?,
    )))
}

#[derive(Deserialize)]
pub(super) struct MatchRequest {
    openrouter_key: String,
    snapshot: String,
}

pub(super) async fn submit(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path((id, item)): Path<(String, String)>,
    session: Session,
    form: WorkspaceForm<MatchRequest>,
) -> Result<Response, AppError> {
    let key = state.recommendations.as_ref().ok_or(AppError::NotFound)?;
    let api_key = Zeroizing::new(form.fields.openrouter_key);
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    let (mut tx, review) = review(&state, principal, &id, &item).await?;
    let facts = review.facts();
    let payload = facts.checked_json().ok_or(AppError::NotFound)?;
    if form.fields.snapshot != snapshot(&payload) {
        drop(api_key);
        let latest =
            db(finding_ai::latest_match_review(tx.connection(), review.observed.id).await)?;
        db(tx.commit().await)?;
        let mut page = MatchPage::new(review, latest, csrf_token(&session).await?);
        page.error = Some(
            "The saved observation or catalog candidates changed. Review the updated details before submitting.",
        );
        return Ok(form_error(StatusCode::CONFLICT, &page));
    }
    let outcome = db(finding_ai::enqueue_match_review(
        tx.connection(),
        key,
        user.0,
        review.observed.id,
        &api_key,
        MATCH_REVIEW_MODEL,
        &facts,
    )
    .await)?;
    drop(api_key);
    let (status, error) = match outcome {
        EnqueueOutcome::Queued => {
            db(tx.commit().await)?;
            return Ok(Redirect::to(&format!(
                "/stack/{}/items/{}/match",
                review.stack.id, review.observed.id,
            ))
            .into_response());
        }
        EnqueueOutcome::Busy => (
            StatusCode::TOO_MANY_REQUESTS,
            "Wait for your pending request to finish and try again in a minute.",
        ),
        EnqueueOutcome::InvalidKey => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Enter a valid OpenRouter API key.",
        ),
        EnqueueOutcome::InvalidModel | EnqueueOutcome::Forbidden => return Err(AppError::NotFound),
    };
    let latest = db(finding_ai::latest_match_review(tx.connection(), review.observed.id).await)?;
    db(tx.commit().await)?;
    let mut page = MatchPage::new(review, latest, csrf_token(&session).await?);
    page.error = Some(error);
    Ok(form_error(status, &page))
}

#[derive(Template)]
#[template(path = "stack-match-review.html")]
struct MatchPage {
    layout: Layout,
    review: Review,
    latest: Option<Explanation>,
    error: Option<&'static str>,
    csrf: String,
    model: &'static str,
    snapshot: Option<String>,
}

impl MatchPage {
    fn new(review: Review, latest: Option<Explanation>, csrf: String) -> Self {
        let snapshot = review.facts().checked_json().as_deref().map(snapshot);
        Self {
            layout: layout("Review software match"),
            review,
            latest,
            error: None,
            csrf,
            model: MATCH_REVIEW_MODEL,
            snapshot,
        }
    }

    fn pending(&self) -> bool {
        self.latest
            .as_ref()
            .is_some_and(|job| matches!(job.status.as_str(), "queued" | "running"))
    }
}

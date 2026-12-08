use askama::Template;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use tower_sessions::Session;
use zeroize::Zeroizing;

use crate::finding_ai::{self, EnqueueOutcome, Explanation, MATCH_REVIEW_MODEL, StackFacts};

use super::{
    AppError, Layout, Principal, Stack, StackItem, WorkspaceForm, WorkspaceState, csrf_token, db,
    form_error, layout, render, visible_stack,
};

pub(super) async fn page(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
) -> Result<Response, AppError> {
    state.recommendations.as_ref().ok_or(AppError::NotFound)?;
    let (mut tx, stack) = visible_stack(&state, principal, &id).await?;
    let facts = summarize(&db(tx.stack_items(stack.stack.id).await)?);
    let latest = db(finding_ai::latest_stack(tx.connection(), stack.stack.id).await)?;
    db(tx.commit().await)?;
    Ok(render(&RecommendationsPage {
        layout: layout("Recommendations"),
        stack: stack.stack,
        facts,
        latest,
        error: None,
        csrf: csrf_token(&session).await?,
        model: MATCH_REVIEW_MODEL,
    }))
}

#[derive(Deserialize)]
pub(super) struct Request {
    openrouter_key: String,
    model: String,
}

pub(super) async fn submit(
    State(state): State<WorkspaceState>,
    principal: Principal,
    Path(id): Path<String>,
    session: Session,
    form: WorkspaceForm<Request>,
) -> Result<Response, AppError> {
    let key = state.recommendations.as_ref().ok_or(AppError::NotFound)?;
    let api_key = Zeroizing::new(form.fields.openrouter_key);
    let (mut tx, stack) = visible_stack(&state, principal, &id).await?;
    let user = principal.user_id().ok_or(AppError::NotFound)?;
    let facts = summarize(&db(tx.stack_items(stack.stack.id).await)?);
    if facts.total == 0 {
        return Err(AppError::NotFound);
    }
    let outcome = db(finding_ai::enqueue_stack(
        tx.connection(),
        key,
        user.0,
        stack.stack.id,
        &api_key,
        &form.fields.model,
        &facts,
    )
    .await)?;
    drop(api_key);
    let (status, error) = match outcome {
        EnqueueOutcome::Queued => {
            db(tx.commit().await)?;
            let route = format!("/stack/{}/recommendations", stack.stack.id);
            return Ok(Redirect::to(&route).into_response());
        }
        EnqueueOutcome::Forbidden => return Err(AppError::NotFound),
        EnqueueOutcome::Busy => (
            StatusCode::TOO_MANY_REQUESTS,
            "Wait for your pending request to finish and try again in a minute.",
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
    let latest = db(finding_ai::latest_stack(tx.connection(), stack.stack.id).await)?;
    db(tx.commit().await)?;
    Ok(form_error(
        status,
        &RecommendationsPage {
            layout: layout("Recommendations"),
            stack: stack.stack,
            facts,
            latest,
            error: Some(error),
            csrf: csrf_token(&session).await?,
            model: MATCH_REVIEW_MODEL,
        },
    ))
}

fn summarize(items: &[StackItem]) -> StackFacts {
    let mut facts = StackFacts {
        total: items.len() as u32,
        findings: 0,
        end_of_life: 0,
        updates: 0,
        partly_checked: 0,
        unmatched: 0,
        no_advisory_feed: 0,
        unchecked: 0,
    };
    for item in items {
        match item.monitoring_status.as_str() {
            "malware" | "kev" | "vuln" => facts.findings += 1,
            "eol_soon" | "eol_reached" => facts.end_of_life += 1,
            "partly_checked" => facts.partly_checked += 1,
            "not_matched" => facts.unmatched += 1,
            "no_package_advisories" => facts.no_advisory_feed += 1,
            "checked" | "lifecycle_checked" => {}
            _ => facts.unchecked += 1,
        }
        if item.arch_update_available() {
            facts.updates += 1;
        }
    }
    facts
}

#[derive(Template)]
#[template(path = "stack-recommendations.html")]
struct RecommendationsPage {
    layout: Layout,
    stack: Stack,
    facts: StackFacts,
    latest: Option<Explanation>,
    error: Option<&'static str>,
    csrf: String,
    model: &'static str,
}

impl RecommendationsPage {
    fn pending(&self) -> bool {
        self.latest
            .as_ref()
            .is_some_and(|job| matches!(job.status.as_str(), "queued" | "running"))
    }
}

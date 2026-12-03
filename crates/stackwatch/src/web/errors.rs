//! Error pages and the canonical `404`.
//!
//! The 404 rule (docs/architecture.md, decision 4): a resource you may not
//! know about gets the same response as an unknown path, byte for byte. Every
//! path to a 404 goes through [`not_found`], and that response depends on
//! nothing about the request (no path, no user, no request ID), so it cannot
//! differ. Do not add per-request data to it.
//!
//! Error pages use the shared public layout.

use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// What a handler returns when it cannot continue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppError {
    /// The caller may not know the resource exists. Renders the canonical 404.
    NotFound,
    /// The caller can see the resource but may not do this to it.
    Forbidden,
    /// Our fault. Never carries detail to the browser.
    Internal,
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self {
            AppError::NotFound => not_found(),
            AppError::Forbidden => page(
                StatusCode::FORBIDDEN,
                "Not allowed",
                "You can see this, but you are not allowed to do that.",
            ),
            AppError::Internal => server_error(),
        }
    }
}

/// The one 404. Same bytes for an unknown path and for a resource the caller
/// may not see.
pub fn not_found() -> Response {
    page(
        StatusCode::NOT_FOUND,
        "Page not found",
        "We could not find that page. It may not exist, or you may not have access to it.",
    )
}

pub fn server_error() -> Response {
    page(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong on our side",
        "We could not finish that. Try again in a moment.",
    )
}

#[derive(Clone)]
struct DeliberateError;

/// Keep a handler's intentionally rendered error through the shared stack.
/// Use only for responses whose body and headers are safe to expose.
pub fn deliberate_error(mut response: Response) -> Response {
    response.extensions_mut().insert(DeliberateError);
    response
}

fn page(status: StatusCode, title: &'static str, message: &'static str) -> Response {
    deliberate_error((status, crate::ui::error_page(title, message)).into_response())
}

/// Canonicalizes every 404 and replaces unmarked errors with generic pages.
/// Framework rejections can carry input or implementation details in their
/// body and headers. Only status-specific protocol headers are kept.
pub async fn error_pages(req: Request, next: Next) -> Response {
    let response = next.run(req).await;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return not_found();
    }
    if !(status.is_client_error() || status.is_server_error())
        || response.extensions().get::<DeliberateError>().is_some()
    {
        return response;
    }
    let mut replacement = match status {
        StatusCode::FORBIDDEN => AppError::Forbidden.into_response(),
        s if s.is_server_error() => server_error(),
        s => page(
            s,
            "We could not finish that",
            "That request was not accepted.",
        ),
    };
    *replacement.status_mut() = status;
    let retained_header = match status {
        StatusCode::METHOD_NOT_ALLOWED => Some(header::ALLOW),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
            Some(header::RETRY_AFTER)
        }
        _ => None,
    };
    if let Some(name) = retained_header {
        for value in response.headers().get_all(&name) {
            replacement.headers_mut().append(&name, value.clone());
        }
    }
    replacement
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_errors_map_to_statuses() {
        assert_eq!(AppError::NotFound.into_response().status(), 404);
        assert_eq!(AppError::Forbidden.into_response().status(), 403);
        assert_eq!(AppError::Internal.into_response().status(), 500);
    }

    #[tokio::test]
    async fn app_error_pages_share_the_public_layout_and_disable_caching() {
        for (error, title, message) in [
            (
                AppError::NotFound,
                "Page not found",
                "We could not find that page. It may not exist, or you may not have access to it.",
            ),
            (
                AppError::Forbidden,
                "Not allowed",
                "You can see this, but you are not allowed to do that.",
            ),
            (
                AppError::Internal,
                "Something went wrong on our side",
                "We could not finish that. Try again in a moment.",
            ),
        ] {
            let response = error.into_response();
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "text/html; charset=utf-8"
            );
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            let html = std::str::from_utf8(&bytes).unwrap();
            assert!(html.contains(&format!("<title>{title} | StackWatch</title>")));
            assert!(html.contains(message));
            assert!(html.contains(r#"<meta name="robots" content="noindex">"#));
            assert!(html.contains(r#"<nav class="site-nav" aria-label="Main">"#));
            assert!(html.contains(&format!(
                r#"<link rel="stylesheet" href="/static/{}">"#,
                crate::assets::STYLESHEET_FILE
            )));
        }
    }
}

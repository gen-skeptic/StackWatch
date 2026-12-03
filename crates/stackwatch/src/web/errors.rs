//! Error pages and the canonical `404`.
//!
//! The 404 rule (docs/architecture.md, decision 4): a resource you may not
//! know about gets the same response as an unknown path, byte for byte. Every
//! path to a 404 goes through [`not_found`], and that response depends on
//! nothing about the request (no path, no user, no request ID), so it cannot
//! differ. Do not add per-request data to it.
//!
//! The pages are plain, unstyled HTML until the base layout (SW-021) replaces
//! them with templates. They load no script and no style, so the strict CSP
//! needs nothing special for them.

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, StatusCode, header};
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

fn page(status: StatusCode, title: &str, message: &str) -> Response {
    let body = format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"color-scheme\" content=\"dark light\">\n\
         <meta name=\"robots\" content=\"noindex\">\n\
         <title>{title} | StackWatch</title>\n</head>\n<body>\n\
         <main id=\"main\">\n<h1>&gt;_ {title}</h1>\n<p>{message}</p>\n\
         <p><a href=\"/\">Go to the home page</a></p>\n</main>\n</body>\n</html>\n"
    );
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    deliberate_error(response)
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

    #[test]
    fn pages_are_not_cacheable_html() {
        let r = not_found();
        assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            r.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
    }
}

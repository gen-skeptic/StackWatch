//! The `serve` role: the public product.

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use time::format_description::well_known::Rfc3339;

use super::PublicState;

pub fn app(state: PublicState) -> Router {
    Router::new()
        .route("/_skeleton", get(skeleton))
        .with_state(state)
}

/// Skeleton route: proves the injected clock and base URL reach handlers.
pub(super) fn skeleton_text(role: &str, state: &PublicState) -> String {
    let now = state
        .clock
        .now()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "unknown".to_owned());
    format!(
        "role={role}\nnow={now}\nbase={}\nissuer={}\n",
        state.public_base_url, state.oidc_issuer
    )
}

async fn skeleton(State(state): State<PublicState>) -> String {
    skeleton_text("serve", &state)
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;
    use crate::roles::testing::{get, public_state};

    #[tokio::test]
    async fn skeleton_route_reports_role_clock_and_base_urls() {
        let (status, body) = get(app(public_state()), "/_skeleton").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            "role=serve\nnow=1970-01-01T00:00:00Z\nbase=https://app.example.test\nissuer=https://login.example.test/application/o/stackwatch/\n"
        );
    }

    #[tokio::test]
    async fn unknown_paths_are_404() {
        let (status, _) = get(app(public_state()), "/nope").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

//! The `agents` role: the admin Agents page, on its own hostname.
//!
//! Every route here is admin-only: anyone else, signed out or not, gets the
//! canonical 404 (docs/architecture.md, decision 4). The page itself arrives
//! with the agents stories.

use super::PublicState;
use crate::web::stack::{HardenedRouter, Routes, harden};

/// Builds the Agents role's completed middleware stack.
///
/// ```compile_fail,E0599
/// use axum::routing::get;
/// use stackwatch::roles::{PublicState, agents};
///
/// fn build(state: PublicState) {
///     agents::app(state).route("/forgotten", get(|| async { "hello" }));
/// }
/// ```
pub fn app(state: PublicState) -> HardenedRouter {
    wrap(Routes::new(), &state)
}

fn wrap(routes: Routes, state: &PublicState) -> HardenedRouter {
    harden(routes, state.csp())
}

#[cfg(test)]
mod tests {
    use axum::routing::get;

    use super::*;
    use crate::roles::testing::public_state;
    use crate::web::authz::Access;
    use crate::web::testing::{Case, run_matrix};

    #[tokio::test]
    async fn every_agents_route_is_hidden_from_non_admins() {
        // A stand-in route, added the way real ones will be.
        let router = wrap(
            Routes::new().route(Access::Admin, "/agents", get(|| async { "agents" })),
            &public_state(),
        );
        run_matrix(&router, &[Case::get("/agents", [404, 404, 404, 200])]).await;
    }

    #[tokio::test]
    async fn the_role_starts_with_no_routes() {
        let router = app(public_state());
        run_matrix(&router, &[Case::hidden(axum::http::Method::GET, "/")]).await;
    }
}

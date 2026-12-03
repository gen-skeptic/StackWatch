//! The `agents` role: the admin Agents page, on its own hostname.
//!
//! Every route here is admin-only: anyone else, signed out or not, gets the
//! canonical 404 (docs/architecture.md, decision 4). The page itself arrives
//! with the agents stories; routes added to `routes()` inherit the rule.

use axum::Router;

use super::PublicState;
use crate::web::authz::{Access, RouterAccessExt};
use crate::web::stack::harden;

/// Add the page's routes here. `app` wraps them all in the admin check, so a
/// new route cannot be left open by forgetting a layer.
fn routes() -> Router {
    Router::new()
}

pub fn app(state: PublicState) -> Router {
    wrap(routes(), &state)
}

fn wrap(routes: Router, state: &PublicState) -> Router {
    harden(routes.require_all(Access::Admin), state.csp())
}

#[cfg(test)]
mod tests {
    use axum::http::Method;
    use axum::routing::get;

    use super::*;
    use crate::roles::testing::public_state;
    use crate::web::testing::{ACTORS, Actor, Case, assert_identical, run_matrix, send};

    #[tokio::test]
    async fn every_agents_route_is_hidden_from_non_admins() {
        // A stand-in route, added the way real ones will be.
        let router = wrap(
            Router::new().route("/agents", get(|| async { "agents" })),
            &public_state(),
        );
        run_matrix(&router, &[Case::get("/agents", [404, 404, 404, 200])]).await;
        let unknown = send(&router, Actor::UserA, Method::GET, "/nope").await;
        for actor in ACTORS.into_iter().filter(|a| *a != Actor::Admin) {
            let hidden = send(&router, actor, Method::GET, "/agents").await;
            assert_identical(&hidden, &unknown, "agents route vs unknown path");
        }
    }

    #[tokio::test]
    async fn the_role_starts_with_no_routes() {
        let router = app(public_state());
        run_matrix(&router, &[Case::get("/", [404, 404, 404, 404])]).await;
    }
}

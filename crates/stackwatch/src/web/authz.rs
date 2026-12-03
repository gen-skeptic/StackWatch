//! The one authorization layer.
//!
//! Identity is a stub until sessions land: [`Principal`] is `Anonymous`, or a
//! user or admin that something in-process put in the request extensions
//! (tests do; the session loader will). Nothing a client sends can set it.
//!
//! Rules, from docs/architecture.md (decision 4):
//!
//! * A route declares what it needs with [`RouterAccessExt::require`].
//! * Signed-out visitors to a signed-in page are sent to `/login`. That says
//!   nothing about whether the resource exists.
//! * A route a caller may not know about (every Agents route for a non-admin)
//!   returns the canonical `404`.
//! * A handler that loads a resource the caller does not own returns
//!   [`AppError::NotFound`], never `Forbidden`. `Forbidden` (403) is only for
//!   an action on something the caller can see.

use std::convert::Infallible;

use axum::Router;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Redirect, Response};

use super::errors::{self, AppError};

/// Placeholder until the schemas (SW-020) define the real user ID type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Principal {
    Anonymous,
    User(UserId),
    Admin(UserId),
}

impl Principal {
    pub fn user_id(self) -> Option<UserId> {
        match self {
            Principal::Anonymous => None,
            Principal::User(id) | Principal::Admin(id) => Some(id),
        }
    }

    pub fn is_admin(self) -> bool {
        matches!(self, Principal::Admin(_))
    }

    /// For a resource owned by `owner`: `Ok` if the caller is the owner,
    /// otherwise the canonical 404.
    pub fn must_own(self, owner: UserId) -> Result<UserId, AppError> {
        match self.user_id() {
            Some(id) if id == owner => Ok(id),
            _ => Err(AppError::NotFound),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Principal {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(parts
            .extensions
            .get::<Principal>()
            .copied()
            .unwrap_or(Principal::Anonymous))
    }
}

/// What a route needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Public,
    SignedIn,
    /// Admins only. Everyone else gets the canonical 404.
    Admin,
}

pub trait RouterAccessExt {
    /// Applies `access` to the routes added so far.
    fn require(self, access: Access) -> Self;

    /// Like `require`, but wraps the whole router, routes added later in the
    /// chain and the fallback included. For a role where every route has the
    /// same requirement (`agents`).
    fn require_all(self, access: Access) -> Self;
}

impl<S: Clone + Send + Sync + 'static> RouterAccessExt for Router<S> {
    fn require(self, access: Access) -> Self {
        self.route_layer(from_fn_with_state(access, authorize))
    }

    fn require_all(self, access: Access) -> Self {
        self.layer(from_fn_with_state(access, authorize))
    }
}

async fn authorize(
    State(access): State<Access>,
    principal: Principal,
    req: Request,
    next: Next,
) -> Response {
    match (access, principal) {
        (Access::Public, _) | (Access::SignedIn, Principal::User(_) | Principal::Admin(_)) => {
            next.run(req).await
        }
        (Access::Admin, Principal::Admin(_)) => next.run(req).await,
        (Access::SignedIn, Principal::Anonymous) => {
            let mut response = Redirect::to("/login").into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        (Access::Admin, _) => errors::not_found(),
    }
}

/// Puts `Anonymous` in the request if nothing in-process set a principal.
pub async fn default_to_anonymous(mut req: Request, next: Next) -> Response {
    if req.extensions().get::<Principal>().is_none() {
        req.extensions_mut().insert(Principal::Anonymous);
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn must_own_hides_other_peoples_resources() {
        let me = UserId(1);
        assert_eq!(Principal::User(me).must_own(me), Ok(me));
        assert_eq!(
            Principal::User(me).must_own(UserId(2)),
            Err(AppError::NotFound)
        );
        assert_eq!(
            Principal::Admin(me).must_own(UserId(2)),
            Err(AppError::NotFound)
        );
        assert_eq!(Principal::Anonymous.must_own(me), Err(AppError::NotFound));
    }
}

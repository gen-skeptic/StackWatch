//! The one authorization layer.
//!
//! The session loader will establish a [`Principal`] and put it in the
//! request extensions. Without a session, identity defaults to anonymous.
//!
//! Rules, from docs/architecture.md (decision 4):
//!
//! * Every route registered with [`super::stack::Routes::route`] declares its access.
//! * Signed-out visitors to a signed-in page are sent to `/login`. That says
//!   nothing about whether the resource exists.
//! * A route a caller may not know about (every Agents route for a non-admin)
//!   returns the canonical `404`.
//! * A handler that loads a resource the caller does not own returns
//!   [`AppError::NotFound`], never `Forbidden`. `Forbidden` (403) is only for
//!   an action on something the caller can see.

use std::convert::Infallible;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use tower_sessions::Session;

use super::errors::{self, AppError};

pub use crate::database::tenant::UserId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Principal(Identity);

// Only this module and its children can construct a signed-in principal.
// Keep the session-to-principal conversion here when the session loader lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Identity {
    Anonymous,
    User(UserId),
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Agents sessions are not wired yet")
    )]
    Admin(UserId),
}

pub(super) async fn load_web_principal(
    session: Session,
    mut request: Request,
    next: Next,
) -> Response {
    match super::session::user_id(&session).await {
        Ok(Some(user)) => {
            request
                .extensions_mut()
                .insert(Principal(Identity::User(user)));
        }
        Ok(None) => {}
        Err(_) => return errors::server_error(),
    }
    next.run(request).await
}

impl Principal {
    pub fn user_id(self) -> Option<UserId> {
        match self.0 {
            Identity::Anonymous => None,
            Identity::User(id) | Identity::Admin(id) => Some(id),
        }
    }

    pub fn is_admin(self) -> bool {
        matches!(self.0, Identity::Admin(_))
    }

    /// For a resource owned by `owner`: `Ok` if the caller is the owner,
    /// otherwise the canonical 404.
    pub fn must_own(self, owner: UserId) -> Result<UserId, AppError> {
        match self.user_id() {
            Some(id) if id == owner => Ok(id),
            _ => Err(AppError::NotFound),
        }
    }

    #[cfg(test)]
    pub(crate) fn test_user(id: UserId) -> Self {
        Self(Identity::User(id))
    }

    #[cfg(test)]
    pub(crate) fn test_admin(id: UserId) -> Self {
        Self(Identity::Admin(id))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Principal {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(parts
            .extensions
            .get::<Principal>()
            .copied()
            .unwrap_or(Principal(Identity::Anonymous)))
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

pub(super) async fn authorize(
    State(access): State<Access>,
    principal: Principal,
    req: Request,
    next: Next,
) -> Response {
    match (access, principal.0) {
        (Access::Public, _) | (Access::SignedIn, Identity::User(_) | Identity::Admin(_)) => {
            next.run(req).await
        }
        (Access::Admin, Identity::Admin(_)) => next.run(req).await,
        (Access::SignedIn, Identity::Anonymous) => {
            let mut response = Redirect::to("/login").into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response
        }
        (Access::Admin, _) => errors::not_found(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn must_own_hides_other_peoples_resources() {
        let me = UserId(uuid::Uuid::from_u128(1));
        let other = UserId(uuid::Uuid::from_u128(2));
        assert_eq!(Principal::test_user(me).must_own(me), Ok(me));
        assert_eq!(
            Principal::test_user(me).must_own(other),
            Err(AppError::NotFound)
        );
        assert_eq!(
            Principal::test_admin(me).must_own(other),
            Err(AppError::NotFound)
        );
        assert_eq!(
            Principal(Identity::Anonymous).must_own(me),
            Err(AppError::NotFound)
        );
    }
}

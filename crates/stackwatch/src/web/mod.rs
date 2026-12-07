//! Shared HTTP plumbing for the roles that face a browser (`serve` and
//! `agents`): security headers, the one authorization layer, the 404 rule and
//! the error pages. [`stack::harden`] wraps a role's router in all of it, so
//! both roles get the same stack.
//!
//! Request path, outermost first (see `docs/architecture.md`): security
//! headers, error pages, panic catching, request timeout, then the role's
//! routes with their [`authz::Access`] requirement. The listener logs
//! completions around this stack. CSRF, body limits and rate limiting follow.

pub(crate) mod account;
pub(crate) mod admin_console;
pub mod authz;
pub mod client_ip;
pub(crate) mod dashboard;
pub mod errors;
pub(crate) mod findings;
pub mod headers;
pub mod internal;
pub(crate) mod login;
pub mod oidc;
pub(crate) mod protected;
pub(crate) mod pwa;
pub mod session;
pub(crate) mod sites;
pub mod stack;
pub(crate) mod workspace;

#[cfg(test)]
pub(crate) mod testing;

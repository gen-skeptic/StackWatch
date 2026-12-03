//! Stack Watch: one binary, three roles.
//!
//! * `serve` is the public product.
//! * `worker` runs the scheduler, ingest, matching and alert delivery.
//! * `agents` is the admin Agents page on its own hostname.
//!
//! Each role has a typed configuration (`config`), an injected clock
//! (`clock`) and an `app(state) -> Router` function (`roles`), so tests and
//! `main` build the same router.

pub mod clock;
pub mod config;
pub mod roles;
pub mod web;

pub use roles::Role;

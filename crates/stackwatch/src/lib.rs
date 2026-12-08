//! Stack Watch: one binary, three serving roles and one migration command.
//!
//! * `serve` is the public product.
//! * `worker` runs the scheduler, ingest, matching, alert delivery and finding explanations.
//! * `agents` is the admin Agents page on its own hostname.
//! * `migrate` applies the embedded database migrations and exits.
//!
//! Each role has a typed configuration (`config`), an injected clock
//! (`clock`) and an `app(state)` function (`roles`), so tests and
//! `main` build the same router.

pub(crate) mod arch_updates;
pub mod assets;
pub mod clock;
pub mod config;
pub mod database;
pub(crate) mod finding_ai;
pub mod logging;
pub(crate) mod mail;
pub(crate) mod monitoring;
pub mod orphan;
pub mod roles;
pub(crate) mod site_grading;
pub mod ui;
pub mod web;
pub(crate) mod worker_egress;

pub use roles::Role;

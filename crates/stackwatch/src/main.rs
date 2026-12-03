//! `stackwatch serve | worker | agents`: one binary, three roles.
//!
//! Configuration comes from the environment (see `stackwatch::config`).
//! Logging and tracing arrive in SW-014; until then startup problems go to
//! standard error, and never include a secret value.

use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use stackwatch::clock::SystemClock;
use stackwatch::config::Config;
use stackwatch::{Role, roles};

#[derive(Debug, Parser)]
#[command(name = "stackwatch", version, about = "Stack Watch")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the public product.
    Serve,
    /// Run the scheduler, ingest, matching and alert delivery.
    Worker,
    /// Run the admin Agents page.
    Agents,
}

impl From<Command> for Role {
    fn from(command: Command) -> Self {
        match command {
            Command::Serve => Role::Serve,
            Command::Worker => Role::Worker,
            Command::Agents => Role::Agents,
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let role = Role::from(Cli::parse().command);

    let config = match Config::load(role, |name| std::env::var(name).ok()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("stackwatch {}: {err}", role.name());
            return ExitCode::from(2);
        }
    };

    let on_ready = |addr| eprintln!("stackwatch {}: listening on {addr}", role.name());
    match roles::run(config, Arc::new(SystemClock), on_ready, shutdown_signal()).await {
        Ok(()) => {
            eprintln!("stackwatch {}: stopped", role.name());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("stackwatch {}: {err}", role.name());
            ExitCode::FAILURE
        }
    }
}

/// Completes on Ctrl+C or SIGTERM (what Kubernetes sends).
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};

    let ctrl_c = tokio::signal::ctrl_c();
    match signal(SignalKind::terminate()) {
        Ok(mut term) => {
            tokio::select! {
                _ = ctrl_c => {}
                _ = term.recv() => {}
            }
        }
        Err(_) => {
            let _ = ctrl_c.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn each_role_is_a_subcommand() {
        for (arg, role) in [
            ("serve", Role::Serve),
            ("worker", Role::Worker),
            ("agents", Role::Agents),
        ] {
            let cli = Cli::try_parse_from(["stackwatch", arg]).unwrap();
            assert_eq!(Role::from(cli.command), role);
        }
        assert!(Cli::try_parse_from(["stackwatch"]).is_err());
        assert!(Cli::try_parse_from(["stackwatch", "other"]).is_err());
    }
}

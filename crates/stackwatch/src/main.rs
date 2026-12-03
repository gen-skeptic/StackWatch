//! `stackwatch serve | worker | agents | migrate`: one binary.
//!
//! Configuration comes from the environment (see `stackwatch::config`).
//! Logging and tracing arrive in SW-014; until then startup problems go to
//! standard error, and never include a secret value.

use std::future::Future;
use std::io;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use stackwatch::clock::SystemClock;
use stackwatch::config::{Config, DatabaseUrl};
use stackwatch::{Role, database, roles};

#[derive(Debug, Parser)]
#[command(name = "stackwatch", version, about = "Stack Watch")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum Command {
    /// Run the public product.
    Serve,
    /// Run the scheduler, ingest, matching and alert delivery.
    Worker,
    /// Run the admin Agents page.
    Agents,
    /// Apply embedded database migrations and exit.
    Migrate,
}

#[tokio::main]
async fn main() -> ExitCode {
    let role = match Cli::parse().command {
        Command::Serve => Role::Serve,
        Command::Worker => Role::Worker,
        Command::Agents => Role::Agents,
        Command::Migrate => return migrate().await,
    };

    let config = match Config::load(role, |name| std::env::var(name).ok()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("stackwatch {}: {err}", role.name());
            return ExitCode::from(2);
        }
    };

    let shutdown = match shutdown_signal() {
        Ok(shutdown) => shutdown,
        Err(err) => {
            eprintln!("stackwatch {}: {err}", role.name());
            return ExitCode::FAILURE;
        }
    };
    let on_ready = |addr| eprintln!("stackwatch {}: listening on {addr}", role.name());
    match roles::run(config, Arc::new(SystemClock), on_ready, shutdown).await {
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

async fn migrate() -> ExitCode {
    let config = match DatabaseUrl::load(|name| std::env::var(name).ok()) {
        Ok(config) => config,
        Err(err) => {
            eprintln!("stackwatch migrate: {err}");
            return ExitCode::from(2);
        }
    };
    match database::migrate(config).await {
        Ok(()) => {
            eprintln!("stackwatch migrate: complete");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("stackwatch migrate: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Registers both handlers before startup can announce the listening address.
fn shutdown_signal() -> io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    })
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
        for (arg, expected) in [
            ("serve", Command::Serve),
            ("worker", Command::Worker),
            ("agents", Command::Agents),
            ("migrate", Command::Migrate),
        ] {
            let cli = Cli::try_parse_from(["stackwatch", arg]).unwrap();
            assert_eq!(cli.command, expected);
        }
        assert!(Cli::try_parse_from(["stackwatch"]).is_err());
        assert!(Cli::try_parse_from(["stackwatch", "other"]).is_err());
    }
}

//! `stackwatch serve | worker | agents | migrate | orphan-check`: one binary.
//!
//! Configuration comes from the environment (see `stackwatch::config`).
//! Application events are structured JSON on stdout.

use std::future::Future;
use std::io;
use std::process::ExitCode;
use std::sync::Arc;

use clap::error::ErrorKind;
use clap::{CommandFactory, Parser, Subcommand};
use stackwatch::clock::SystemClock;
use stackwatch::config::{Config, DatabaseUrl};
use stackwatch::logging::{self, TARGET};
use stackwatch::{Role, database, roles};
use tracing::{error, info};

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
    /// Check for orphaned sign-in accounts with the intended scoped credential.
    OrphanCheck,
}

fn main() -> ExitCode {
    let command = match Cli::try_parse() {
        Ok(cli) => cli.command,
        Err(error) => match error.kind() {
            ErrorKind::DisplayHelp
            | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            | ErrorKind::DisplayVersion => error.exit(),
            kind => Cli::command()
                .error(kind, "invalid command or arguments")
                .exit(),
        },
    };
    let role = match command {
        Command::Serve => Some(Role::Serve),
        Command::Worker => Some(Role::Worker),
        Command::Agents => Some(Role::Agents),
        Command::Migrate | Command::OrphanCheck => None,
    };
    let name = role.map_or(
        if command == Command::OrphanCheck {
            "orphan-check"
        } else {
            "migrate"
        },
        Role::name,
    );
    let _logs = logging::init(name);
    info!(target: TARGET, event = "starting", role = name);
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            error!(target: TARGET, event = "runtime_start_failed", role = name, kind = ?error.kind());
            return ExitCode::FAILURE;
        }
    };
    match role {
        Some(role) => runtime.block_on(run(role)),
        None if command == Command::OrphanCheck => runtime.block_on(orphan_check()),
        None => runtime.block_on(migrate()),
    }
}

async fn run(role: Role) -> ExitCode {
    let name = role.name();
    let config = match Config::load(role, |name| std::env::var(name).ok()) {
        Ok(config) => config,
        Err(error) => {
            error!(target: TARGET, event = "configuration_invalid", role = name, problems = %error);
            return ExitCode::from(2);
        }
    };

    let shutdown = match shutdown_signal() {
        Ok(shutdown) => shutdown,
        Err(error) => {
            error!(target: TARGET, event = "signal_setup_failed", role = name, kind = ?error.kind());
            return ExitCode::FAILURE;
        }
    };
    let shutdown = async move {
        shutdown.await;
        info!(target: TARGET, event = "stopping", role = name);
    };
    let on_ready = |_| info!(target: TARGET, event = "listening", role = name);
    match roles::run(config, Arc::new(SystemClock), on_ready, shutdown).await {
        Ok(()) => {
            info!(target: TARGET, event = "stopped", role = name);
            ExitCode::SUCCESS
        }
        Err(error) => {
            error!(target: TARGET, event = "service_failed", role = name, kind = ?error.kind());
            ExitCode::FAILURE
        }
    }
}

async fn migrate() -> ExitCode {
    let config = match DatabaseUrl::load(|name| std::env::var(name).ok()) {
        Ok(config) => config,
        Err(error) => {
            error!(target: TARGET, event = "configuration_invalid", role = "migrate", problems = %error);
            return ExitCode::from(2);
        }
    };
    match database::migrate(config).await {
        Ok(()) => {
            info!(target: TARGET, event = "migrations_applied", role = "migrate");
            ExitCode::SUCCESS
        }
        Err(message) => {
            error!(target: TARGET, event = "migration_failed", role = "migrate", reason = message);
            ExitCode::FAILURE
        }
    }
}

async fn orphan_check() -> ExitCode {
    use stackwatch::orphan::{OrphanConfig, run_configured};
    let get = |name: &str| std::env::var(name).ok();
    let config = (|| {
        let database = DatabaseUrl::load(get).ok()?;
        let raw_groups = get("STACKWATCH_ORPHAN_EXCLUDED_GROUPS")?;
        let groups = raw_groups
            .split(',')
            .map(str::trim)
            .map(str::parse)
            .collect::<Result<Vec<_>, _>>()
            .ok()?
            .try_into()
            .ok()?;
        let apply = match get("STACKWATCH_ORPHAN_APPLY").as_deref() {
            Some("true") => true,
            None | Some("false") => false,
            _ => return None,
        };
        let options = OrphanConfig::new(
            &get("STACKWATCH_OIDC_ISSUER")?,
            get("STACKWATCH_ORPHAN_TOKEN")?,
            get("STACKWATCH_ORPHAN_SUBJECT_FIELD")?.parse().ok()?,
            groups,
            &get("STACKWATCH_IMAGE_REVISION")?,
            apply,
        )
        .ok()?;
        Some((database, options))
    })();
    let Some((database, options)) = config else {
        error!(target: TARGET, event = "configuration_invalid", role = "orphan-check");
        return ExitCode::from(2);
    };
    match run_configured(database, &options).await {
        Ok(report) => {
            println!(
                "{}",
                serde_json::to_string(&report).expect("aggregate serializes")
            );
            ExitCode::SUCCESS
        }
        Err(_) => {
            error!(target: TARGET, event = "orphan_check_failed", role = "orphan-check");
            ExitCode::FAILURE
        }
    }
}

/// Registers both handlers before listeners are announced.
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
            ("orphan-check", Command::OrphanCheck),
        ] {
            let cli = Cli::try_parse_from(["stackwatch", arg]).unwrap();
            assert_eq!(cli.command, expected);
        }
        assert!(Cli::try_parse_from(["stackwatch"]).is_err());
        assert!(Cli::try_parse_from(["stackwatch", "other"]).is_err());
    }
}

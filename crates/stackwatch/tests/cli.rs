//! Runs the real binary with a dummy configuration. No database is contacted:
//! the database URL is validated but not connected until SW-013.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

fn stackwatch(role: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_stackwatch"));
    cmd.arg(role)
        .env_clear()
        .env("STACKWATCH_LISTEN_ADDR", "127.0.0.1:0")
        .env("STACKWATCH_INTERNAL_LISTEN_ADDR", "127.0.0.1:0")
        .env("STACKWATCH_DATABASE_URL", "postgres://unused.invalid/db")
        .env("STACKWATCH_PUBLIC_BASE_URL", "http://127.0.0.1:1")
        .env("STACKWATCH_OIDC_ISSUER", "http://127.0.0.1:2/issuer/")
        .stderr(Stdio::piped());
    cmd
}

#[test]
fn missing_required_variable_exits_2_and_names_it() {
    let output = stackwatch("serve")
        .env_remove("STACKWATCH_PUBLIC_BASE_URL")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("STACKWATCH_PUBLIC_BASE_URL: is required"),
        "{stderr}"
    );
    assert!(
        !stderr.contains("unused.invalid"),
        "no values in output: {stderr}"
    );
}

#[test]
fn every_role_exits_cleanly_on_sigterm() {
    for role in ["serve", "worker", "agents"] {
        let mut child = stackwatch(role).spawn().unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());

        // The role prints this line only after it has bound every listener.
        let mut line = String::new();
        stderr.read_line(&mut line).unwrap();
        assert!(
            line.contains(&format!("stackwatch {role}: listening on 127.0.0.1:")),
            "{line}"
        );

        let status = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
        let exit = child.wait().unwrap();
        assert_eq!(exit.code(), Some(0), "{role} should exit 0 on SIGTERM");
    }
}

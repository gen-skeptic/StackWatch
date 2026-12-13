//! Run the real binary with dummy configuration and inspect both output streams.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::Value;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(5);

fn stackwatch(role: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_stackwatch"));
    cmd.arg(role)
        .env_clear()
        .env("RUST_LOG", "trace,axum=trace,hyper=trace,sqlx=trace")
        .env("RUST_BACKTRACE", "full")
        .env("STACKWATCH_LISTEN_ADDR", "127.0.0.1:0")
        .env("STACKWATCH_INTERNAL_LISTEN_ADDR", "127.0.0.1:0")
        .env("STACKWATCH_DATABASE_URL", "postgres://unused.invalid/db")
        .env("STACKWATCH_PUBLIC_BASE_URL", "http://127.0.0.1:1")
        .env("STACKWATCH_OIDC_ISSUER", "http://127.0.0.1:2/issuer/")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn assert_event(event: &Value, name: &str, role: &str, level: &str) {
    assert_eq!(event["event"], name);
    assert_eq!(event["role"], role);
    assert_eq!(event["level"], level);
    assert!(event["timestamp"].as_str().is_some(), "{event}");
}

fn failure_event(output: Output, name: &str, role: &str, exit: i32) -> Value {
    assert_eq!(output.status.code(), Some(exit));
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    for private in ["private-test-value", "unused.invalid", "127.0.0.1"] {
        assert!(!stdout.contains(private), "{stdout}");
    }
    let mut lines = stdout.lines();
    let start = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_event(&start, "starting", role, "INFO");
    let event = serde_json::from_str(lines.next().unwrap()).unwrap();
    assert_event(&event, name, role, "ERROR");
    assert!(lines.next().is_none(), "{stdout}");
    event
}

#[test]
fn missing_required_variable_exits_2_and_names_it() {
    let output = stackwatch("serve")
        .env_remove("STACKWATCH_PUBLIC_BASE_URL")
        .output()
        .unwrap();
    let event = failure_event(output, "configuration_invalid", "serve", 2);
    assert_eq!(
        event["problems"],
        "invalid configuration:\n  STACKWATCH_PUBLIC_BASE_URL: is required"
    );
}

#[test]
fn migrate_rejects_bad_database_config_without_showing_the_value() {
    let output = stackwatch("migrate")
        .env(
            "STACKWATCH_DATABASE_URL",
            "postgres://user:private-test-value@127.0.0.1:bad/test",
        )
        .output()
        .unwrap();
    let event = failure_event(output, "configuration_invalid", "migrate", 2);
    assert_eq!(
        event["problems"],
        "invalid configuration:\n  STACKWATCH_DATABASE_URL: must be a valid PostgreSQL connection URL"
    );
}

#[test]
fn migrate_connection_failure_is_redacted() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let acceptor = std::thread::spawn(move || {
        drop(listener.accept().unwrap());
    });
    let output = stackwatch("migrate")
        .env(
            "STACKWATCH_DATABASE_URL",
            format!("postgres://user:private-test-value@{addr}/test?sslmode=disable"),
        )
        .output()
        .unwrap();
    let event = failure_event(output, "migration_failed", "migrate", 1);
    assert_eq!(event["reason"], "database connection failed");
    acceptor.join().unwrap();
}

#[test]
fn listener_failure_does_not_log_addresses() {
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let output = stackwatch("worker")
        .env(
            "STACKWATCH_LISTEN_ADDR",
            occupied.local_addr().unwrap().to_string(),
        )
        .output()
        .unwrap();
    let event = failure_event(output, "service_failed", "worker", 1);
    assert_eq!(event["kind"], "AddrInUse");
}

#[test]
fn invalid_cli_arguments_are_redacted_and_help_is_printed() {
    let output = stackwatch("serve")
        .arg("--private-test-value")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("invalid command or arguments"), "{stderr}");
    assert!(!stderr.contains("private-test-value"), "{stderr}");

    let help = stackwatch("--help").output().unwrap();
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("Usage: stackwatch")
    );
}

struct RoleProcess {
    child: Child,
    logs: Option<Receiver<String>>,
}

impl RoleProcess {
    fn spawn(mut command: Command) -> Self {
        let mut child = command.spawn().unwrap();
        let logs = child.stdout.take().map(|stdout| {
            let (send, logs) = mpsc::channel();
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    if send.send(line.unwrap()).is_err() {
                        break;
                    }
                }
            });
            logs
        });
        Self { child, logs }
    }

    fn start(command: Command, role: &str) -> Self {
        let process = Self::spawn(command);
        assert_event(&process.next_log(), "starting", role, "INFO");
        // This event follows signal registration and binding all listeners.
        assert_event(&process.next_log(), "listening", role, "INFO");
        process
    }

    fn next_log(&self) -> Value {
        let line = self
            .logs
            .as_ref()
            .unwrap()
            .recv_timeout(WAIT)
            .expect("next stdout event");
        assert!(!line.contains("127.0.0.1"), "{line}");
        serde_json::from_str(&line).unwrap()
    }

    fn signal_term(&self) {
        let status = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
    }

    fn stop(mut self, role: &str) {
        self.signal_term();
        assert_event(&self.next_log(), "stopping", role, "INFO");
        assert_event(&self.next_log(), "stopped", role, "INFO");
        self.wait_for_exit();
        assert!(
            self.logs.as_ref().unwrap().recv_timeout(WAIT).is_err(),
            "extra log after exit"
        );
    }

    fn wait_for_exit(&mut self) {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(exit) = self.child.try_wait().unwrap() {
                assert_eq!(exit.code(), Some(0));
                break;
            }
            assert!(Instant::now() < deadline, "role exits after SIGTERM");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut stderr = String::new();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert!(stderr.is_empty(), "{stderr}");
    }
}

impl Drop for RoleProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn every_role_exits_cleanly_on_sigterm() {
    for role in ["serve", "worker", "agents"] {
        // Keep startup database work pending until cancellation. A failed DNS
        // lookup can otherwise race SIGTERM and emit an unrelated sweep warning.
        let database = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut command = stackwatch(role);
        command.env(
            "STACKWATCH_DATABASE_URL",
            format!(
                "postgres://{}/db?sslmode=disable",
                database.local_addr().unwrap()
            ),
        );
        RoleProcess::start(command, role).stop(role);
    }
}

#[test]
fn requests_and_sigterm_continue_with_stdout_stalled() {
    let (_unread, mut stdout) = UnixStream::pair().unwrap();
    stdout.set_nonblocking(true).unwrap();
    // Fill the socket send buffer before the process starts. Keep the read end
    // open and unread until the child exits, so the writer cannot make progress.
    loop {
        match stdout.write(&[b'x'; 8_192]) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("filling stdout fixture: {error}"),
        }
    }
    stdout.set_nonblocking(false).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let mut command = stackwatch("worker");
    command
        .env("STACKWATCH_LISTEN_ADDR", addr.to_string())
        .stdout(Stdio::from(OwnedFd::from(stdout)));
    let mut process = RoleProcess::spawn(command);

    let deadline = Instant::now() + WAIT;
    while TcpStream::connect_timeout(&addr, WAIT).is_err() {
        assert!(
            Instant::now() < deadline,
            "listener starts with stdout stalled"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // More completions than the 1,024-event queue can hold.
    for _ in 0..1_100 {
        let response = request(
            addr,
            "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        );
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
    }
    process.signal_term();
    process.wait_for_exit();
}

fn request(addr: SocketAddr, bytes: &str) -> String {
    let mut client = TcpStream::connect_timeout(&addr, WAIT).unwrap();
    client.set_read_timeout(Some(WAIT)).unwrap();
    client.set_write_timeout(Some(WAIT)).unwrap();
    client.write_all(bytes.as_bytes()).unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).unwrap();
    response
}

#[test]
fn real_http_completions_have_only_allowlisted_fields() {
    let public = TcpListener::bind("127.0.0.1:0").unwrap();
    let internal = TcpListener::bind("127.0.0.1:0").unwrap();
    let (public_addr, internal_addr) =
        (public.local_addr().unwrap(), internal.local_addr().unwrap());
    drop((public, internal));
    let mut command = stackwatch("serve");
    command
        .env("STACKWATCH_LISTEN_ADDR", public_addr.to_string())
        .env("STACKWATCH_INTERNAL_LISTEN_ADDR", internal_addr.to_string())
        .env("STACKWATCH_TRUSTED_PROXIES", "127.0.0.1");
    let process = RoleProcess::start(command, "serve");

    let mut ids = HashSet::new();
    let mut bodies = Vec::new();
    for (addr, request_bytes, status) in [
        (
            public_addr,
            concat!(
                "POST /private-path?email=private-email@example.test HTTP/1.1\r\n",
                "Host: private-host.example.test\r\n",
                "X-Forwarded-For: 198.51.100.7\r\n",
                "X-Request-ID: private-client-id\r\n",
                "Authorization: Bearer private-token\r\n",
                "Cookie: session=private-cookie\r\n",
                "Content-Type: text/plain\r\n",
                "Content-Length: 18\r\n",
                "Connection: close\r\n\r\n",
                "private-paste-text"
            ),
            404,
        ),
        (
            public_addr,
            "GET /different-private-path HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            404,
        ),
        (
            internal_addr,
            "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            200,
        ),
    ] {
        let response = request(addr, request_bytes);
        assert!(response.starts_with(&format!("HTTP/1.1 {status} ")));
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(!headers.to_ascii_lowercase().contains("x-request-id"));
        bodies.push(body.to_owned());

        let event = process.next_log();
        assert_event(&event, "request_completed", "serve", "INFO");
        assert_eq!(event["status"], status);
        assert!(event["elapsed_ms"].as_f64().is_some_and(|ms| ms >= 0.0));
        let request_id = event["request_id"].as_str().unwrap();
        let id = Uuid::parse_str(request_id).unwrap();
        assert_eq!(id.get_version_num(), 7);
        assert!(ids.insert(id));
        let fields: HashSet<&str> = event
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            fields,
            HashSet::from([
                "timestamp",
                "level",
                "event",
                "role",
                "request_id",
                "status",
                "elapsed_ms"
            ])
        );
        let record = event.to_string();
        for private in ["private-", "198.51.100.7", "localhost", "/healthz"] {
            assert!(!record.contains(private), "{event}");
        }
    }
    assert_eq!(bodies[0], bodies[1]);
    assert_eq!(bodies[2], "ok\n");
    process.stop("serve");
}

#[test]
fn panic_hook_and_dependency_filter_redact_both_process_streams() {
    const CHILD_TEST: &str = "STACKWATCH_TEST_PANIC_CHILD";
    const MARKER: &str = "private-panic-and-dependency-payload";
    if std::env::var_os(CHILD_TEST).is_some() {
        let logs = stackwatch::logging::init("serve");
        tracing::error!(target: "dependency_fixture", payload = MARKER);
        let result = std::panic::catch_unwind(|| panic!("{MARKER}"));
        drop(logs);
        std::process::exit(i32::from(result.is_ok()));
    }

    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "panic_hook_and_dependency_filter_redact_both_process_streams",
            "--nocapture",
        ])
        .env_clear()
        .env(CHILD_TEST, "1")
        .env("RUST_BACKTRACE", "full")
        .env("RUST_LOG", "trace,dependency_fixture=trace")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(!stdout.contains(MARKER), "{stdout}");
    let mut logs = stdout.lines().filter(|line| line.starts_with('{'));
    let event = serde_json::from_str(logs.next().unwrap()).unwrap();
    assert_event(&event, "panic", "serve", "ERROR");
    assert!(logs.next().is_none(), "{stdout}");
}

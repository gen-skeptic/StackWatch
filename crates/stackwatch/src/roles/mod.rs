//! The three roles. Each role module has an `app(state)` function shared by
//! [`run`] and the router tests. `run` binds the listeners and serves those
//! routers until a shutdown future completes.
//!
//! `serve` and `agents` are wrapped by the shared stack in `web` (security
//! headers, authorization, 404 rule, error pages) and each has a second,
//! internal listener for `/healthz`, `/readyz` and `/metrics`. The worker
//! has only the internal listener.

pub mod agents;
pub mod serve;
pub mod worker;

use std::future::{Future, pending};
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::serve::Listener;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tower::Service;

use crate::clock::SharedClock;
use crate::config::{BaseUrl, Config, Issuer};
use crate::database::serving_pool;
use crate::logging::request_completed;
use crate::web::client_ip::TrustedProxies;
use crate::web::internal::{self, InternalState, Metrics};
use crate::web::login::{LoginLimiter, LoginState};
use crate::web::oidc::{LoginAttempts, Oidc};
use crate::web::session::WebSessionStore;
use crate::web::stack::Edge;

/// After a shutdown signal, in-flight requests get this long to finish.
/// Kubernetes sends SIGKILL after `terminationGracePeriodSeconds` (30 s by
/// default), so the deadline is shorter; DevOps keeps the grace period above
/// it. At the deadline, the role returns and process exit closes any
/// remaining connections.
pub const DRAIN_DEADLINE: Duration = Duration::from_secs(25);

// Applies before Axum's handlers and service timeout, including between requests
// on a keep-alive connection.
const HEADER_READ_DEADLINE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Serve,
    Worker,
    Agents,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Serve => "serve",
            Role::Worker => "worker",
            Role::Agents => "agents",
        }
    }

    /// Roles that face a browser need a public base URL and an OIDC issuer.
    pub fn is_public(self) -> bool {
        !matches!(self, Role::Worker)
    }

    pub fn default_listen(self) -> SocketAddr {
        let port = match self {
            Role::Serve => 8080,
            Role::Worker => 9090,
            Role::Agents => 8081,
        };
        SocketAddr::from(([0, 0, 0, 0], port))
    }

    /// Where health and metrics listen. The worker's only listener is
    /// internal, so for it this is its normal listen address.
    pub fn default_internal_listen(self) -> SocketAddr {
        let port = match self {
            Role::Serve => 9091,
            Role::Worker => 9090,
            Role::Agents => 9092,
        };
        SocketAddr::from(([0, 0, 0, 0], port))
    }
}

/// State for the roles that face a browser (`serve` and `agents`). Cheap to
/// clone: the clock is shared and the URLs are short strings.
#[derive(Clone)]
pub struct PublicState {
    pub clock: SharedClock,
    pub public_base_url: BaseUrl,
    pub oidc_issuer: Issuer,
    pub trusted_proxies: TrustedProxies,
    /// Shared with the internal router, which renders it.
    pub metrics: Arc<Metrics>,
}

impl PublicState {
    /// What the shared middleware stack needs for this role.
    pub fn edge(&self) -> Edge {
        Edge {
            csp: crate::web::headers::content_security_policy(self.oidc_issuer.as_str()),
            trusted_proxies: self.trusted_proxies.clone(),
            metrics: self.metrics.clone(),
        }
    }
}

/// State for the `worker` role.
#[derive(Clone)]
pub struct WorkerState {
    pub clock: SharedClock,
    pub metrics: Arc<Metrics>,
    pub database: PgPool,
}

/// Serves `router` on `listener` until `shutdown` completes, then lets
/// in-flight requests finish for up to [`DRAIN_DEADLINE`]. At the deadline,
/// remaining connection tasks are aborted.
pub async fn serve_until(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    serve_with_deadlines(
        listener,
        router,
        shutdown,
        HEADER_READ_DEADLINE,
        DRAIN_DEADLINE,
    )
    .await
}

async fn serve_with_deadlines(
    mut listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
    header_read: Duration,
    drain: Duration,
) -> io::Result<()> {
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(header_read);
    let mut make_service = router.into_make_service_with_connect_info::<SocketAddr>();
    let graceful = GracefulShutdown::new();
    let mut connections = JoinSet::new();
    tokio::pin!(shutdown);

    loop {
        tokio::select! {
            () = &mut shutdown => break,
            // Reap completed tasks while the listener is running.
            Some(result) = connections.join_next() => {
                if let Ok(Err(error)) = result {
                    tracing::trace!(%error, "HTTP connection closed");
                }
            }
            // Axum's implementation retries transient accept failures.
            (stream, peer) = Listener::accept(&mut listener) => {
                let service = make_service.call(peer).await.unwrap_or_else(|error| match error {});
                let conn = http.serve_connection(TokioIo::new(stream), TowerToHyperService::new(service));
                connections.spawn(graceful.watch(conn));
            }
        }
    }

    drop(listener);
    let _ = tokio::time::timeout(drain, graceful.shutdown()).await;
    // Dropping the JoinSet aborts anything left after the drain.
    Ok(())
}

/// Completes once `rx` sees `true`.
async fn stopped(mut rx: watch::Receiver<bool>) {
    let _ = rx.wait_for(|stop| *stop).await;
}

/// Starts the role described by `config` and runs it until `shutdown`.
///
/// `serve` and `agents` run two listeners, the public one and the internal one
/// (`/healthz`, `/readyz`, `/metrics`); the worker runs only the internal one.
/// Both are bound before either serves. Once all binds succeed, `on_ready` receives
/// the actual public address for `serve` or `agents`, or the worker address
/// for `worker`. If one server fails, the other is dropped and the error
/// is returned.
pub async fn run(
    config: Config,
    clock: SharedClock,
    on_ready: impl FnOnce(SocketAddr),
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let metrics = Arc::new(Metrics::default());
    let mut session_cleanup = None;
    let mut background = tokio::task::JoinSet::new();
    let (role, public, internal_listen, internal_router) = match config {
        Config::Serve(c) => {
            let state = PublicState {
                clock,
                public_base_url: c.public_base_url,
                oidc_issuer: c.oidc_issuer,
                trusted_proxies: c.trusted_proxies,
                metrics: metrics.clone(),
            };
            let database = serving_pool(c.common.database_url);
            let router = if let Some(client) = c.oidc_client {
                let oidc = Oidc::new(
                    &state.oidc_issuer,
                    &state.public_base_url,
                    client.id,
                    client.secret,
                    state.clock.clone(),
                )
                .map_err(|_| io::Error::other("OIDC client setup failed"))?;
                let sessions = WebSessionStore::new(database.clone());
                session_cleanup = Some(sessions.clone());
                let login = LoginState {
                    oidc: Arc::new(oidc),
                    attempts: LoginAttempts::new(database.clone()),
                    sessions,
                    base: state.public_base_url.clone(),
                    limiter: LoginLimiter::default(),
                };
                let finding_ai = crate::finding_ai::Key::from_env()
                    .map_err(|_| io::Error::other("Invalid STACKWATCH_AI_JOB_KEY"))?;
                serve::app_with_login(state, login, database.clone(), c.deletion, finding_ai)
            } else {
                serve::app(state)
            };
            (
                Role::Serve,
                Some((c.common.listen, router.into_router())),
                c.internal_listen,
                internal::app(InternalState {
                    role: Role::Serve,
                    metrics,
                    database,
                }),
            )
        }
        Config::Agents(c) => {
            let state = PublicState {
                clock,
                public_base_url: c.public_base_url,
                oidc_issuer: c.oidc_issuer,
                trusted_proxies: c.trusted_proxies,
                metrics: metrics.clone(),
            };
            let database = serving_pool(c.common.database_url);
            let router = if let (Some(client), Some(options)) = (c.oidc_client, c.agents) {
                let oidc = Oidc::new(
                    &state.oidc_issuer,
                    &state.public_base_url,
                    client.id,
                    client.secret,
                    state.clock.clone(),
                )
                .map_err(|_| io::Error::other("Agents OIDC client setup failed"))?;
                agents::configured(state, database.clone(), Arc::new(oidc), options)
                    .map_err(|_| io::Error::other("Agents HTTP client setup failed"))?
            } else {
                agents::app(state)
            };
            (
                Role::Agents,
                Some((c.common.listen, router.into_router())),
                c.internal_listen,
                internal::app(InternalState {
                    role: Role::Agents,
                    metrics,
                    database,
                }),
            )
        }
        Config::Worker(c) => {
            crate::worker_egress::validate().map_err(|error| {
                tracing::error!(target: crate::logging::TARGET, event = "worker_egress_configuration_invalid");
                io::Error::other(error)
            })?;
            let finding_ai = crate::finding_ai::Key::from_env()
                .map_err(|_| io::Error::other("Invalid STACKWATCH_AI_JOB_KEY"))?;
            let database = crate::database::worker_pool(c.common.database_url);
            background.spawn(worker::run(database.clone()));
            background.spawn(crate::arch_updates::run(database.clone()));
            if let Some(mailer) = c.mailer {
                background.spawn(crate::mail::run(database.clone(), mailer));
            }
            if c.site_grading {
                background.spawn(crate::site_grading::run(database.clone()));
            }
            background.spawn(crate::finding_ai::run(database.clone(), finding_ai));
            (
                Role::Worker,
                None,
                c.common.listen,
                worker::app(WorkerState {
                    clock,
                    metrics,
                    database,
                }),
            )
        }
    };

    let internal_listener = TcpListener::bind(internal_listen).await?;
    // Wrap the final routers so completions include canonical errors and probes.
    let request_log = from_fn_with_state(role, request_completed);
    let internal_router = internal_router.layer(request_log.clone());
    let public = match public {
        Some((addr, router)) => Some((TcpListener::bind(addr).await?, router.layer(request_log))),
        None => None,
    };
    let primary_addr = public
        .as_ref()
        .map_or(&internal_listener, |(listener, _)| listener)
        .local_addr()?;

    on_ready(primary_addr);

    let (stop_tx, stop_rx) = watch::channel(false);
    let servers = async {
        let internal_server =
            serve_until(internal_listener, internal_router, stopped(stop_rx.clone()));
        match public {
            Some((listener, router)) => {
                let public_server = serve_until(listener, router, stopped(stop_rx));
                tokio::try_join!(public_server, internal_server).map(|_| ())
            }
            None => internal_server.await,
        }
    };
    tokio::pin!(servers);
    {
        let sweep = async move {
            match session_cleanup {
                Some(store) => store.sweep_expired().await,
                None => pending().await,
            }
        };
        tokio::select! {
            () = shutdown => {}
            result = &mut servers => return result,
            () = sweep => unreachable!("session sweep does not return"),
        }
    }
    let _ = stop_tx.send(true);
    // Aborting alone lets an in-flight worker poll log after "stopped".
    // Join cancelled tasks while the listeners drain.
    let (result, ()) = tokio::join!(servers, background.shutdown());
    result
}

#[cfg(test)]
pub(crate) mod testing {
    use axum::Router;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use time::OffsetDateTime;
    use tower::ServiceExt;

    use super::*;
    use crate::clock::FixedClock;

    pub fn fixed_clock() -> SharedClock {
        Arc::new(FixedClock(OffsetDateTime::UNIX_EPOCH))
    }

    pub fn database_url() -> crate::config::DatabaseUrl {
        crate::config::DatabaseUrl::parse("postgres://127.0.0.1:1/unused").unwrap()
    }

    pub fn public_state() -> PublicState {
        PublicState {
            clock: fixed_clock(),
            public_base_url: BaseUrl::parse("https://app.example.test").unwrap(),
            oidc_issuer: Issuer::parse("https://login.example.test/application/o/stackwatch/")
                .unwrap(),
            trusted_proxies: TrustedProxies::none(),
            metrics: Arc::default(),
        }
    }

    /// Sends one GET through the router and returns the status and body.
    pub async fn get(router: Router, path: &str) -> (StatusCode, String) {
        let response = router
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpStream};
    use std::time::Instant;

    use tokio::sync::{Notify, oneshot};

    use super::*;
    use crate::config::{Common, PublicConfig, WorkerConfig};

    fn common() -> Common {
        Common {
            listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            database_url: testing::database_url(),
        }
    }

    fn public() -> PublicConfig {
        PublicConfig {
            common: common(),
            internal_listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            trusted_proxies: TrustedProxies::none(),
            public_base_url: BaseUrl::parse("https://app.example.test").unwrap(),
            oidc_issuer: Issuer::parse("https://login.example.test/application/o/stackwatch/")
                .unwrap(),
            oidc_client: None,
            deletion: None,
            agents: None,
        }
    }

    #[tokio::test]
    async fn every_role_starts_and_exits_cleanly_on_shutdown() {
        let configs = [
            Config::Serve(public()),
            Config::Worker(WorkerConfig {
                common: common(),
                mailer: None,
                site_grading: false,
            }),
            Config::Agents(public()),
        ];
        for config in configs {
            run(
                config,
                testing::fixed_clock(),
                |addr| {
                    assert!(addr.ip().is_loopback());
                    assert_ne!(addr.port(), 0);
                },
                std::future::ready(()),
            )
            .await
            .expect("role exits cleanly");
        }
    }

    #[test]
    fn roles_have_distinct_default_ports() {
        let ports = [Role::Serve, Role::Worker, Role::Agents].map(|r| r.default_listen().port());
        assert_eq!(ports, [8080, 9090, 8081]);
    }

    fn request(addr: SocketAddr, path: &str) -> TcpStream {
        let mut client = TcpStream::connect(addr).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(client, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        client
    }

    #[tokio::test]
    async fn a_stuck_connection_cannot_hold_shutdown_past_the_drain_deadline() {
        let entered = Arc::new(Notify::new());
        let router = Router::new().route(
            "/hang",
            axum::routing::get({
                let entered = entered.clone();
                move || async move {
                    entered.notify_one();
                    std::future::pending::<()>().await;
                }
            }),
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop_tx, stop_rx) = oneshot::channel();
        let server = tokio::spawn(serve_with_deadlines(
            listener,
            router,
            async move { stop_rx.await.unwrap() },
            HEADER_READ_DEADLINE,
            Duration::from_millis(100),
        ));
        let _client = request(addr, "/hang");
        tokio::time::timeout(Duration::from_secs(5), entered.notified())
            .await
            .expect("handler starts");

        let started = Instant::now();
        stop_tx.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("server stops within the deadline")
            .unwrap()
            .unwrap();
        assert!(started.elapsed() >= Duration::from_millis(100));
    }

    #[tokio::test]
    async fn a_request_finishing_during_shutdown_still_gets_its_response() {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let router = Router::new().route(
            "/finish",
            axum::routing::get({
                let entered = entered.clone();
                let release = release.clone();
                move || async move {
                    entered.notify_one();
                    release.notified().await;
                    "finished"
                }
            }),
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop_tx, stop_rx) = oneshot::channel();
        let (stopping_tx, stopping_rx) = oneshot::channel();
        let server = tokio::spawn(serve_with_deadlines(
            listener,
            router,
            async move {
                stop_rx.await.unwrap();
                stopping_tx.send(()).unwrap();
            },
            HEADER_READ_DEADLINE,
            Duration::from_secs(5),
        ));
        let mut client = request(addr, "/finish");
        tokio::time::timeout(Duration::from_secs(5), entered.notified())
            .await
            .expect("handler starts");

        stop_tx.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), stopping_rx)
            .await
            .expect("shutdown starts")
            .unwrap();
        release.notify_one();
        tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .expect("server drains")
            .unwrap()
            .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(response.ends_with("\r\n\r\nfinished"), "{response}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn http1_serves_the_peer_address_and_closes_an_idle_keep_alive_connection() {
        use axum::extract::ConnectInfo;

        let router = Router::new().route(
            "/peer",
            axum::routing::get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move {
                peer.to_string()
            }),
        );
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop_tx, stop_rx) = oneshot::channel();
        let deadline = Duration::from_millis(100);
        let server = tokio::spawn(serve_with_deadlines(
            listener,
            router,
            async move {
                let _ = stop_rx.await;
            },
            deadline,
            DRAIN_DEADLINE,
        ));

        let started = Instant::now();
        let mut client = request(addr, "/peer");
        let peer = client.local_addr().unwrap();
        let mut response = String::new();
        client
            .read_to_string(&mut response)
            .expect("idle connection closes");
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        assert!(response.ends_with(&format!("\r\n\r\n{peer}")), "{response}");
        assert!(started.elapsed() >= deadline);

        stop_tx.send(()).unwrap();
        server.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn bind_failures_prevent_readiness() {
        let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = taken.local_addr().unwrap();
        let mut c = common();
        c.listen = addr;
        let mut serve = public();
        serve.common.listen = addr;
        let mut agents = public();
        agents.internal_listen = addr;
        let configs = [
            Config::Serve(serve),
            Config::Worker(WorkerConfig {
                common: c,
                mailer: None,
                site_grading: false,
            }),
            Config::Agents(agents),
        ];

        for config in configs {
            let result = run(
                config,
                testing::fixed_clock(),
                |_| panic!("a role with an unavailable address must not report readiness"),
                std::future::ready(()),
            )
            .await;
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AddrInUse);
        }
    }

    #[tokio::test]
    async fn public_routers_do_not_serve_internal_endpoints() {
        use axum::http::Method;

        use crate::web::testing::{Case, run_matrix};

        let cases = [
            Case::hidden(Method::GET, "/healthz"),
            Case::hidden(Method::GET, "/readyz"),
            Case::hidden(Method::GET, "/metrics"),
        ];
        run_matrix(&serve::app(testing::public_state()), &cases).await;
        run_matrix(&agents::app(testing::public_state()), &cases).await;
    }
}

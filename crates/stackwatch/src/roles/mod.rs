//! The three roles. Each role module has an `app(state)` function shared by
//! [`run`] and the router tests. `run` binds the listener and serves that
//! router until a shutdown future completes.
//!
//! `serve` and `agents` are wrapped by the shared stack in `web` (security
//! headers, authorization, 404 rule, error pages). Real routes arrive with
//! later stories: health and metrics (SW-012), readiness and migrations
//! (SW-013), the UI (SW-021), the scheduler and the agents page.

pub mod agents;
pub mod serve;
pub mod worker;

use std::future::Future;
use std::io;
use std::net::SocketAddr;

use axum::Router;
use tokio::net::TcpListener;

use crate::clock::SharedClock;
use crate::config::{BaseUrl, Config, Issuer};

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
}

/// State for the roles that face a browser (`serve` and `agents`). Cheap to
/// clone: the clock is shared and the URLs are short strings.
#[derive(Clone)]
pub struct PublicState {
    pub clock: SharedClock,
    pub public_base_url: BaseUrl,
    pub oidc_issuer: Issuer,
}

impl PublicState {
    /// The Content-Security-Policy for this role's pages.
    pub fn csp(&self) -> axum::http::HeaderValue {
        crate::web::headers::content_security_policy(self.oidc_issuer.as_str())
    }
}

/// State for the `worker` role.
#[derive(Clone)]
pub struct WorkerState {
    pub clock: SharedClock,
}

/// Serves `router` on `listener` until `shutdown` completes, then drains
/// in-flight requests and returns.
pub async fn serve_until(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown)
        .await
}

/// Starts the role described by `config` and runs it until `shutdown`.
/// `on_ready` is called with the bound address once the listener is bound,
/// before the first request is served.
pub async fn run(
    config: Config,
    clock: SharedClock,
    on_ready: impl FnOnce(SocketAddr),
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let (listen, router) = match config {
        Config::Serve(c) => (
            c.common.listen,
            serve::app(PublicState {
                clock,
                public_base_url: c.public_base_url,
                oidc_issuer: c.oidc_issuer,
            })
            .into_router(),
        ),
        Config::Agents(c) => (
            c.common.listen,
            agents::app(PublicState {
                clock,
                public_base_url: c.public_base_url,
                oidc_issuer: c.oidc_issuer,
            })
            .into_router(),
        ),
        Config::Worker(c) => (c.common.listen, worker::app(WorkerState { clock })),
    };
    let listener = TcpListener::bind(listen).await?;
    on_ready(listener.local_addr()?);
    serve_until(listener, router, shutdown).await
}

#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Arc;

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

    pub fn public_state() -> PublicState {
        PublicState {
            clock: fixed_clock(),
            public_base_url: BaseUrl::parse("https://app.example.test").unwrap(),
            oidc_issuer: Issuer::parse("https://login.example.test/application/o/stackwatch/")
                .unwrap(),
        }
    }

    /// Sends one GET and returns the status, headers and raw body.
    pub async fn get_raw(
        router: Router,
        path: &str,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = router
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, headers, bytes.to_vec())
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
    use std::net::Ipv4Addr;

    use super::*;
    use crate::config::{Common, PublicConfig, Secret, WorkerConfig};

    fn common() -> Common {
        Common {
            listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            database_url: Secret::new("postgres://unused.invalid/db"),
        }
    }

    #[tokio::test]
    async fn every_role_starts_and_exits_cleanly_on_shutdown() {
        let public = || PublicConfig {
            common: common(),
            public_base_url: BaseUrl::parse("https://app.example.test").unwrap(),
            oidc_issuer: Issuer::parse("https://login.example.test/application/o/stackwatch/")
                .unwrap(),
        };
        let configs = [
            Config::Serve(public()),
            Config::Worker(WorkerConfig { common: common() }),
            Config::Agents(public()),
        ];
        for config in configs {
            run(
                config,
                testing::fixed_clock(),
                |_| {},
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
}

//! Configuration: twelve-factor environment variables, parsed into typed
//! structs and validated once at startup.
//!
//! Loading takes a lookup function instead of reading the process
//! environment, so tests need no `set_var` (which is `unsafe`, and we forbid
//! unsafe code). Secrets are wrapped in [`Secret`], and no error message
//! repeats a value, so neither a log line nor a startup failure can leak one.
//! Every problem is reported at once, not one per restart.
//!
//! Variables (names only; values come from the environment):
//!
//! | Name | serve | worker | agents | Notes |
//! | --- | --- | --- | --- | --- |
//! | `STACKWATCH_DATABASE_URL` | required | required | required | secret; `postgres://` or `postgresql://` |
//! | `STACKWATCH_PUBLIC_BASE_URL` | required | - | required | the role's own public origin |
//! | `STACKWATCH_OIDC_ISSUER` | required | - | required | issuer origin |
//! | `STACKWATCH_LISTEN_ADDR` | optional | optional | optional | defaults: serve `0.0.0.0:8080`, worker `0.0.0.0:9090`, agents `0.0.0.0:8081` |

use std::fmt;
use std::net::SocketAddr;

use axum::http::Uri;

use crate::Role;

pub const DATABASE_URL: &str = "STACKWATCH_DATABASE_URL";
pub const PUBLIC_BASE_URL: &str = "STACKWATCH_PUBLIC_BASE_URL";
pub const OIDC_ISSUER: &str = "STACKWATCH_OIDC_ISSUER";
pub const LISTEN_ADDR: &str = "STACKWATCH_LISTEN_ADDR";

/// A value that must never be printed. `Debug` and `Display` redact it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The only way to read the value. Call it where the secret is used.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// An absolute `http` or `https` origin with no credentials, query or path,
/// stored without a trailing slash. Used for the public base URL, the OIDC
/// issuer and (in later stories) outbound source base URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseUrl(String);

impl BaseUrl {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        let uri: Uri = input.parse().map_err(|_| "is not a valid URL")?;
        let scheme = match uri.scheme_str() {
            Some(s @ ("http" | "https")) => s,
            _ => return Err("must start with http:// or https://"),
        };
        let authority = uri.authority().ok_or("must include a host")?;
        if authority.as_str().contains('@') {
            return Err("must not contain credentials");
        }
        if uri.query().is_some() {
            return Err("must not contain a query");
        }
        if !matches!(uri.path(), "" | "/") {
            return Err("must be an origin without a path");
        }
        Ok(Self(format!("{scheme}://{authority}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Joins an absolute path such as `/auth/callback` onto the origin.
    pub fn join(&self, path: &str) -> String {
        format!("{}/{}", self.0, path.trim_start_matches('/'))
    }
}

impl fmt::Display for BaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One validation failure. Names the variable and the rule, never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub var: &'static str,
    pub reason: String,
}

/// Every problem found while loading, so one restart fixes them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub Vec<Problem>);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid configuration:")?;
        for p in &self.0 {
            write!(f, "\n  {}: {}", p.var, p.reason)?;
        }
        Ok(())
    }
}

impl std::error::Error for ConfigError {}

/// Settings every role has.
#[derive(Debug, Clone)]
pub struct Common {
    pub listen: SocketAddr,
    pub database_url: Secret,
}

/// Settings for the roles that face a browser: `serve` and `agents`.
#[derive(Debug, Clone)]
pub struct PublicConfig {
    pub common: Common,
    pub public_base_url: BaseUrl,
    pub oidc_issuer: BaseUrl,
}

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub common: Common,
}

/// The validated configuration for one role.
#[derive(Debug, Clone)]
pub enum Config {
    Serve(PublicConfig),
    Worker(WorkerConfig),
    Agents(PublicConfig),
}

impl Config {
    /// Loads and validates the configuration for `role`. `lookup` returns the
    /// value of an environment variable, or `None` when it is unset. Blank
    /// values count as unset.
    pub fn load(role: Role, lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut problems = Vec::new();
        let get = |name: &str| lookup(name).filter(|v| !v.trim().is_empty());

        let listen = match get(LISTEN_ADDR) {
            None => Some(role.default_listen()),
            Some(raw) => match raw.trim().parse::<SocketAddr>() {
                Ok(addr) => Some(addr),
                Err(_) => {
                    problems.push(problem(LISTEN_ADDR, "must be an address like 0.0.0.0:8080"));
                    None
                }
            },
        };

        let database_url = match get(DATABASE_URL) {
            None => {
                problems.push(problem(DATABASE_URL, "is required"));
                None
            }
            Some(raw) if is_postgres_url(&raw) => Some(Secret::new(raw)),
            Some(_) => {
                problems.push(problem(
                    DATABASE_URL,
                    "must start with postgres:// or postgresql://",
                ));
                None
            }
        };

        let mut base_url = |name: &'static str| match get(name) {
            None => {
                problems.push(problem(name, "is required"));
                None
            }
            Some(raw) => match BaseUrl::parse(raw.trim()) {
                Ok(url) => Some(url),
                Err(reason) => {
                    problems.push(problem(name, reason));
                    None
                }
            },
        };
        let urls = if role.is_public() {
            Some((base_url(PUBLIC_BASE_URL), base_url(OIDC_ISSUER)))
        } else {
            None
        };

        let (Some(listen), Some(database_url)) = (listen, database_url) else {
            return Err(ConfigError(problems));
        };
        let common = Common {
            listen,
            database_url,
        };
        match urls {
            None if problems.is_empty() => Ok(Config::Worker(WorkerConfig { common })),
            Some((Some(public_base_url), Some(oidc_issuer))) if problems.is_empty() => {
                let cfg = PublicConfig {
                    common,
                    public_base_url,
                    oidc_issuer,
                };
                Ok(match role {
                    Role::Agents => Config::Agents(cfg),
                    _ => Config::Serve(cfg),
                })
            }
            _ => Err(ConfigError(problems)),
        }
    }
}

fn problem(var: &'static str, reason: &str) -> Problem {
    Problem {
        var,
        reason: reason.to_owned(),
    }
}

fn is_postgres_url(raw: &str) -> bool {
    raw.starts_with("postgres://") || raw.starts_with("postgresql://")
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const DB: &str = "postgres://user:hunter2@db.invalid/stackwatch";

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| map.get(name).cloned()
    }

    fn full() -> Vec<(&'static str, &'static str)> {
        vec![
            (DATABASE_URL, DB),
            (PUBLIC_BASE_URL, "https://app.example.test"),
            (OIDC_ISSUER, "https://login.example.test"),
        ]
    }

    #[test]
    fn rejects_a_missing_required_value() {
        let mut pairs = full();
        pairs.retain(|(k, _)| *k != PUBLIC_BASE_URL);
        let err = Config::load(Role::Serve, env(&pairs)).unwrap_err();
        assert_eq!(err.0, vec![problem(PUBLIC_BASE_URL, "is required")]);
    }

    #[test]
    fn treats_a_blank_value_as_missing() {
        let err = Config::load(Role::Worker, env(&[(DATABASE_URL, "   ")])).unwrap_err();
        assert_eq!(err.0, vec![problem(DATABASE_URL, "is required")]);
    }

    #[test]
    fn reports_every_problem_at_once() {
        let err = Config::load(Role::Serve, env(&[])).unwrap_err();
        let vars: Vec<_> = err.0.iter().map(|p| p.var).collect();
        assert_eq!(vars, [DATABASE_URL, PUBLIC_BASE_URL, OIDC_ISSUER]);
    }

    #[test]
    fn worker_needs_no_base_urls() {
        let cfg = Config::load(Role::Worker, env(&[(DATABASE_URL, DB)])).unwrap();
        let Config::Worker(w) = cfg else {
            panic!("expected worker config")
        };
        assert_eq!(w.common.listen, Role::Worker.default_listen());
    }

    #[test]
    fn loads_each_public_role() {
        let serve = Config::load(Role::Serve, env(&full())).unwrap();
        assert!(matches!(serve, Config::Serve(_)));
        let agents = Config::load(Role::Agents, env(&full())).unwrap();
        assert!(matches!(agents, Config::Agents(_)));
    }

    #[test]
    fn listen_address_can_be_overridden_and_is_validated() {
        let mut pairs = full();
        pairs.push((LISTEN_ADDR, "127.0.0.1:0"));
        let Config::Serve(cfg) = Config::load(Role::Serve, env(&pairs)).unwrap() else {
            panic!("expected serve config")
        };
        assert_eq!(cfg.common.listen.port(), 0);

        let mut bad = full();
        bad.push((LISTEN_ADDR, "not-an-address"));
        let err = Config::load(Role::Serve, env(&bad)).unwrap_err();
        assert_eq!(err.0.len(), 1);
        assert_eq!(err.0[0].var, LISTEN_ADDR);
    }

    #[test]
    fn rejects_a_database_url_with_the_wrong_scheme() {
        let err = Config::load(Role::Worker, env(&[(DATABASE_URL, "mysql://x")])).unwrap_err();
        assert_eq!(err.0[0].var, DATABASE_URL);
    }

    #[test]
    fn secrets_never_appear_in_debug_or_error_output() {
        let cfg = Config::load(Role::Worker, env(&[(DATABASE_URL, DB)])).unwrap();
        let shown = format!("{cfg:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("<redacted>"));

        let err =
            Config::load(Role::Worker, env(&[(DATABASE_URL, "mysql://hunter2@x")])).unwrap_err();
        assert!(!format!("{err} {err:?}").contains("hunter2"));
    }

    #[test]
    fn base_url_accepts_an_origin_and_drops_the_trailing_slash() {
        let url = BaseUrl::parse("https://app.example.test/").unwrap();
        assert_eq!(url.as_str(), "https://app.example.test");
        assert_eq!(
            url.join("/auth/callback"),
            "https://app.example.test/auth/callback"
        );
        let local = BaseUrl::parse("http://127.0.0.1:3000").unwrap();
        assert_eq!(local.as_str(), "http://127.0.0.1:3000");
    }

    #[test]
    fn base_url_rejects_unsafe_or_malformed_values() {
        for bad in [
            "app.example.test",
            "ftp://app.example.test",
            "https://user:pw@app.example.test",
            "https://app.example.test/path",
            "https://app.example.test/?q=1",
            "https://",
            "",
        ] {
            assert!(BaseUrl::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }
}

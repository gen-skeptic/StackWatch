//! Configuration: twelve-factor environment variables, parsed into typed
//! structs and validated once at startup.
//!
//! Loading takes a lookup function instead of reading the process
//! environment, so tests need no `set_var` (which is `unsafe`, and we forbid
//! unsafe code). Database credentials are wrapped in [`DatabaseUrl`], and no error message
//! repeats a value, so neither a log line nor a startup failure can leak one.
//! Every problem is reported at once, not one per restart.
//!
//! Variables (names only; values come from the environment):
//!
//! | Name | serve | worker | agents | Notes |
//! | --- | --- | --- | --- | --- |
//! | `STACKWATCH_DATABASE_URL` | required | required | required | secret; `postgres://` or `postgresql://` |
//! | `STACKWATCH_PUBLIC_BASE_URL` | required | - | required | the role's own public origin |
//! | `STACKWATCH_OIDC_ISSUER` | required | - | required | issuer, kept exactly as given (path and trailing slash allowed); https, or http on loopback only |
//! | `STACKWATCH_OIDC_CLIENT_ID` and `STACKWATCH_OIDC_CLIENT_SECRET` | optional pair | - | - | confidential web client, requires an HTTPS public origin |
//! | `STACKWATCH_LISTEN_ADDR` | optional | optional | optional | defaults: serve `0.0.0.0:8080`, worker `0.0.0.0:9090`, agents `0.0.0.0:8081`; the worker's only listener is internal |
//! | `STACKWATCH_INTERNAL_LISTEN_ADDR` | optional | - | optional | health, readiness and metrics; defaults: serve `0.0.0.0:9091`, agents `0.0.0.0:9092`; must differ from the public address |
//! | `STACKWATCH_TRUSTED_PROXIES` | optional | - | optional | comma-separated addresses or ranges whose `X-Forwarded-For` is believed; empty (the default) trusts none |
//!
//! The one-shot `migrate` command reads only `STACKWATCH_DATABASE_URL`.

use std::fmt;
use std::net::SocketAddr;

use axum::http::Uri;
use axum::http::uri::Authority;
use sqlx::ConnectOptions;
use sqlx::postgres::PgConnectOptions;

use crate::Role;
use crate::web::client_ip::TrustedProxies;

pub const DATABASE_URL: &str = "STACKWATCH_DATABASE_URL";
pub const PUBLIC_BASE_URL: &str = "STACKWATCH_PUBLIC_BASE_URL";
pub const OIDC_ISSUER: &str = "STACKWATCH_OIDC_ISSUER";
pub const OIDC_CLIENT_ID: &str = "STACKWATCH_OIDC_CLIENT_ID";
pub const OIDC_CLIENT_SECRET: &str = "STACKWATCH_OIDC_CLIENT_SECRET";
pub const LISTEN_ADDR: &str = "STACKWATCH_LISTEN_ADDR";
pub const INTERNAL_LISTEN_ADDR: &str = "STACKWATCH_INTERNAL_LISTEN_ADDR";
pub const TRUSTED_PROXIES: &str = "STACKWATCH_TRUSTED_PROXIES";
const AUDIT_PEPPER: &str = "STACKWATCH_AUDIT_PEPPER";
const UNENROLL_PATH: &str = "STACKWATCH_UNENROLL_PATH";
const SITE_GRADING_ENABLED: &str = "STACKWATCH_SITE_GRADING_ENABLED";
const SMTP_RELAY: &str = "STACKWATCH_SMTP_RELAY";
const SMTP_USERNAME: &str = "STACKWATCH_SMTP_USERNAME";
const SMTP_PASSWORD: &str = "STACKWATCH_SMTP_PASSWORD";
const SMTP_SENDER: &str = "STACKWATCH_SMTP_SENDER";
const WEB_ORIGIN: &str = "STACKWATCH_WEB_ORIGIN";
const AGENT_DEFINITIONS: &str = "STACKWATCH_AGENT_DEFINITIONS";
const ANTHROPIC_API_KEY: &str = "STACKWATCH_ANTHROPIC_API_KEY";
const AGENT_MODELS: &str = "STACKWATCH_AGENT_MODELS";
const AGENT_DAILY_TOKENS: &str = "STACKWATCH_AGENT_DAILY_TOKENS";

/// Validated PostgreSQL connection settings. Formatting always redacts them.
#[derive(Clone)]
pub struct DatabaseUrl(PgConnectOptions);

impl DatabaseUrl {
    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        if !raw.starts_with("postgres://") && !raw.starts_with("postgresql://") {
            return Err("must start with postgres:// or postgresql://");
        }
        raw.parse::<PgConnectOptions>()
            .map(|options| Self(options.disable_statement_logging()))
            .map_err(|_| "must be a valid PostgreSQL connection URL")
    }

    pub fn load(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut problems = Vec::new();
        let value = lookup(DATABASE_URL).filter(|raw| !raw.trim().is_empty());
        required(&mut problems, DATABASE_URL, value, Self::parse).ok_or(ConfigError(problems))
    }

    pub(crate) fn into_options(self) -> PgConnectOptions {
        self.0
    }
}

impl fmt::Debug for DatabaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DatabaseUrl(<redacted>)")
    }
}

impl fmt::Display for DatabaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// An absolute `http` or `https` origin with no credentials, query, fragment
/// or path. Scheme and host are lowercased and a trailing slash is dropped.
/// Used for the public base URL. Base URLs that carry a path (outbound source
/// endpoints in later stories) need their own type; the OIDC issuer uses
/// [`Issuer`], which must not be normalised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseUrl(String);

impl BaseUrl {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        if input.contains('#') {
            return Err("must not contain a fragment");
        }
        let uri: Uri = input.parse().map_err(|_| "is not a valid URL")?;
        let scheme = match uri.scheme_str() {
            Some(s @ ("http" | "https")) => s,
            _ => return Err("must start with http:// or https://"),
        };
        let authority = uri.authority().ok_or("must include a host")?;
        if authority.as_str().contains('@') {
            return Err("must not contain credentials");
        }
        if !valid_port(authority) {
            return Err("has an invalid port");
        }
        if uri.query().is_some() {
            return Err("must not contain a query");
        }
        if !matches!(uri.path(), "" | "/") {
            return Err("must be an origin without a path");
        }
        Ok(Self(format!("{scheme}://{authority}").to_ascii_lowercase()))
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

/// The OIDC issuer identifier. It is compared byte for byte with the `iss`
/// claim, so it is stored exactly as configured: a path and a trailing slash
/// are kept (Authentik's per-provider issuer is
/// `https://<host>/application/o/<slug>/`). It must be `https`, or `http` on a
/// loopback host (local development and tests), with no credentials, query or
/// fragment, and no surrounding whitespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issuer(String);

impl Issuer {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        if input != input.trim() {
            return Err("must not contain surrounding whitespace");
        }
        if input.contains('#') {
            return Err("must not contain a fragment");
        }
        if input.contains('?') {
            return Err("must not contain a query");
        }
        let uri: Uri = input.parse().map_err(|_| "is not a valid URL")?;
        let authority = uri.authority().ok_or("must include a host")?;
        if authority.as_str().contains('@') {
            return Err("must not contain credentials");
        }
        if !valid_port(authority) {
            return Err("has an invalid port");
        }
        let scheme = uri.scheme_str().unwrap_or_default();
        match scheme {
            "https" => {}
            "http" if is_loopback(authority.host()) => {}
            "http" => return Err("must use https (http is allowed only on loopback)"),
            _ => return Err("must start with https://"),
        }
        if !input.starts_with(scheme) {
            return Err("must start with a lowercase scheme");
        }
        Ok(Self(input.to_owned()))
    }

    /// The issuer exactly as configured.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Issuer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A port, when present, must be a number that fits in a `u16`. (`http`
/// parses a bad port as "no port", so check the text after the host.)
fn valid_port(authority: &Authority) -> bool {
    match authority.as_str().strip_prefix(authority.host()) {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix(':')
            .is_some_and(|port| port.parse::<u16>().is_ok()),
        None => false,
    }
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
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
    pub database_url: DatabaseUrl,
}

/// Settings for the roles that face a browser: `serve` and `agents`.
#[derive(Debug, Clone)]
pub struct PublicConfig {
    pub common: Common,
    /// Where `/healthz`, `/readyz` and `/metrics` listen. Never published.
    pub internal_listen: SocketAddr,
    pub trusted_proxies: TrustedProxies,
    pub public_base_url: BaseUrl,
    pub oidc_issuer: Issuer,
    pub oidc_client: Option<OidcClientConfig>,
    pub(crate) deletion: Option<crate::web::account::DeletionConfig>,
    pub(crate) agents: Option<crate::web::admin_console::AgentOptions>,
}

#[derive(Debug, Clone)]
pub struct OidcClientConfig {
    pub id: jwtf_proto::ClientId,
    pub secret: jwtf_proto::ClientSecret,
}

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub common: Common,
    pub(crate) mailer: Option<crate::mail::Mailer>,
    pub(crate) site_grading: bool,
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
                    problems.push(problem(LISTEN_ADDR, "must be an IP address with a port"));
                    None
                }
            },
        };

        let database_url = required(
            &mut problems,
            DATABASE_URL,
            get(DATABASE_URL),
            DatabaseUrl::parse,
        );

        let urls = if role.is_public() {
            Some((
                required(
                    &mut problems,
                    PUBLIC_BASE_URL,
                    get(PUBLIC_BASE_URL),
                    |raw| BaseUrl::parse(raw.trim()),
                ),
                required(&mut problems, OIDC_ISSUER, get(OIDC_ISSUER), Issuer::parse),
            ))
        } else {
            None
        };

        let edge = if role.is_public() {
            let internal = match get(INTERNAL_LISTEN_ADDR) {
                None => Some(role.default_internal_listen()),
                Some(raw) => match raw.trim().parse::<SocketAddr>() {
                    Ok(addr) => Some(addr),
                    Err(_) => {
                        problems.push(problem(
                            INTERNAL_LISTEN_ADDR,
                            "must be an IP address with a port",
                        ));
                        None
                    }
                },
            };
            if let (Some(public), Some(internal)) = (listen, internal)
                && public == internal
                && public.port() != 0
            {
                problems.push(problem(
                    INTERNAL_LISTEN_ADDR,
                    "must differ from the public listen address",
                ));
            }
            let trusted = match get(TRUSTED_PROXIES) {
                None => Some(TrustedProxies::none()),
                Some(raw) => match TrustedProxies::parse_list(&raw) {
                    Ok(list) => Some(list),
                    Err(reason) => {
                        problems.push(problem(TRUSTED_PROXIES, reason));
                        None
                    }
                },
            };
            Some((internal, trusted))
        } else {
            None
        };

        let wants_agents = role == Role::Agents
            && [
                AGENT_DEFINITIONS,
                ANTHROPIC_API_KEY,
                AGENT_MODELS,
                AGENT_DAILY_TOKENS,
            ]
            .iter()
            .any(|name| get(name).is_some());
        let oidc_client = if role == Role::Serve || wants_agents {
            let id = get(OIDC_CLIENT_ID);
            let secret = get(OIDC_CLIENT_SECRET);
            match (id, secret) {
                (Some(id), Some(secret)) => {
                    if urls
                        .as_ref()
                        .and_then(|(base, _)| base.as_ref())
                        .is_some_and(|base| !base.as_str().starts_with("https://"))
                    {
                        problems.push(problem(
                            PUBLIC_BASE_URL,
                            "must use https when OIDC is enabled",
                        ));
                    }
                    Some(OidcClientConfig {
                        id: jwtf_proto::ClientId::new(id),
                        secret: jwtf_proto::ClientSecret::new(secret),
                    })
                }
                (Some(_), None) => {
                    problems.push(problem(
                        OIDC_CLIENT_SECRET,
                        "is required with the OIDC client ID",
                    ));
                    None
                }
                (None, Some(_)) => {
                    problems.push(problem(
                        OIDC_CLIENT_ID,
                        "is required with the OIDC client secret",
                    ));
                    None
                }
                (None, None) => None,
            }
        } else {
            None
        };

        let deletion = if role == Role::Serve {
            match (get(AUDIT_PEPPER), get(UNENROLL_PATH)) {
                (None, None) => None,
                (Some(pepper), Some(path)) => {
                    let config = crate::web::account::DeletionConfig::new(pepper, path);
                    if config.is_none() {
                        problems.push(problem(
                            UNENROLL_PATH,
                            "invalid unenrollment or deletion configuration",
                        ));
                    }
                    config
                }
                _ => {
                    problems.push(problem(
                        UNENROLL_PATH,
                        "both the audit pepper and unenrollment path are required",
                    ));
                    None
                }
            }
        } else {
            None
        };

        let agents = if role == Role::Agents {
            match [
                get(AGENT_DEFINITIONS),
                get(ANTHROPIC_API_KEY),
                get(AGENT_MODELS),
                get(AGENT_DAILY_TOKENS),
            ] {
                [Some(path), Some(key), Some(models), Some(budget)] if oidc_client.is_some() => {
                    match crate::web::admin_console::AgentOptions::load(
                        &path, key, &models, &budget,
                    ) {
                        Ok(options) => Some(options),
                        Err(reason) => {
                            problems.push(problem(AGENT_DEFINITIONS, reason));
                            None
                        }
                    }
                }
                [None, None, None, None] if oidc_client.is_none() => None,
                _ => {
                    problems.push(problem(
                        AGENT_DEFINITIONS,
                        "all four Agents settings and the separate OIDC client are required",
                    ));
                    None
                }
            }
        } else {
            None
        };

        let (mailer, site_grading) = if role == Role::Worker {
            let settings = [
                get(SMTP_RELAY),
                get(SMTP_USERNAME),
                get(SMTP_PASSWORD),
                get(SMTP_SENDER),
                get(WEB_ORIGIN),
            ];
            let mailer = match settings {
                [
                    Some(relay),
                    Some(username),
                    Some(password),
                    Some(sender),
                    Some(origin),
                ] => {
                    match BaseUrl::parse(&origin).and_then(|origin| {
                        crate::mail::Mailer::configured(&relay, username, password, &sender, origin)
                    }) {
                        Ok(mailer) => Some(mailer),
                        Err(reason) => {
                            problems.push(problem(SMTP_RELAY, reason));
                            None
                        }
                    }
                }
                [None, None, None, None, None] => None,
                _ => {
                    problems.push(problem(
                        SMTP_RELAY,
                        "all five mail settings must be set together",
                    ));
                    None
                }
            };
            let enabled = match get(SITE_GRADING_ENABLED).as_deref() {
                Some("true") => true,
                None | Some("false") => false,
                _ => {
                    problems.push(problem(SITE_GRADING_ENABLED, "must be true or false"));
                    false
                }
            };
            (mailer, enabled)
        } else {
            (None, false)
        };

        let (Some(listen), Some(database_url)) = (listen, database_url) else {
            return Err(ConfigError(problems));
        };
        let common = Common {
            listen,
            database_url,
        };
        match (role, urls) {
            (Role::Worker, _) if problems.is_empty() => Ok(Config::Worker(WorkerConfig {
                common,
                mailer,
                site_grading,
            })),
            (Role::Serve, Some((Some(public_base_url), Some(oidc_issuer))))
                if problems.is_empty() =>
            {
                let Some((Some(internal_listen), Some(trusted_proxies))) = edge else {
                    return Err(ConfigError(problems));
                };
                Ok(Config::Serve(PublicConfig {
                    common,
                    internal_listen,
                    trusted_proxies,
                    public_base_url,
                    oidc_issuer,
                    oidc_client,
                    deletion,
                    agents: None,
                }))
            }
            (Role::Agents, Some((Some(public_base_url), Some(oidc_issuer))))
                if problems.is_empty() =>
            {
                let Some((Some(internal_listen), Some(trusted_proxies))) = edge else {
                    return Err(ConfigError(problems));
                };
                Ok(Config::Agents(PublicConfig {
                    common,
                    internal_listen,
                    trusted_proxies,
                    public_base_url,
                    oidc_issuer,
                    oidc_client,
                    deletion: None,
                    agents,
                }))
            }
            _ => Err(ConfigError(problems)),
        }
    }
}

/// Parses a required value, recording a problem when it is missing or invalid.
fn required<T>(
    problems: &mut Vec<Problem>,
    var: &'static str,
    raw: Option<String>,
    parse: impl Fn(&str) -> Result<T, &'static str>,
) -> Option<T> {
    let Some(raw) = raw else {
        problems.push(problem(var, "is required"));
        return None;
    };
    match parse(&raw) {
        Ok(value) => Some(value),
        Err(reason) => {
            problems.push(problem(var, reason));
            None
        }
    }
}

fn problem(var: &'static str, reason: &str) -> Problem {
    Problem {
        var,
        reason: reason.to_owned(),
    }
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
    fn web_oidc_requires_a_pair_and_does_not_expose_the_secret() {
        let mut pairs = full();
        pairs.push((OIDC_CLIENT_ID, "web-fixture"));
        let incomplete = Config::load(Role::Serve, env(&pairs)).unwrap_err();
        assert_eq!(incomplete.0[0].var, OIDC_CLIENT_SECRET);

        pairs.push((OIDC_CLIENT_SECRET, "fixture-never-logged"));
        let config = Config::load(Role::Serve, env(&pairs)).unwrap();
        assert!(!format!("{config:?}").contains("fixture-never-logged"));
        let Config::Serve(public) = config else {
            panic!("expected serve configuration")
        };
        assert!(public.oidc_client.is_some());
        let Config::Agents(public) = Config::load(Role::Agents, env(&pairs)).unwrap() else {
            panic!("expected agents configuration");
        };
        assert!(public.oidc_client.is_none());

        pairs[1].1 = "http://app.example.test";
        let insecure = Config::load(Role::Serve, env(&pairs)).unwrap_err();
        assert_eq!(insecure.0[0].var, PUBLIC_BASE_URL);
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
            "https://app.example.test/#frag",
            "https://app.example.test:99999",
            "https://app.example.test:65536",
            "https://",
            "",
        ] {
            assert!(BaseUrl::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn base_url_lowercases_scheme_and_host() {
        let url = BaseUrl::parse("HTTPS://App.Example.TEST:8443").unwrap();
        assert_eq!(url.as_str(), "https://app.example.test:8443");
    }

    #[test]
    fn issuer_round_trips_unchanged() {
        for raw in [
            "https://login.example.test/application/o/stackwatch/",
            "https://login.example.test/application/o/stackwatch",
            "https://login.example.test",
            "https://login.example.test/",
        ] {
            let issuer = Issuer::parse(raw).unwrap();
            assert_eq!(issuer.as_str(), raw);
            assert_eq!(issuer.to_string(), raw);
        }
    }

    #[test]
    fn issuer_is_loaded_exactly_from_the_environment() {
        let mut pairs = full();
        pairs.retain(|(k, _)| *k != OIDC_ISSUER);
        pairs.push((
            OIDC_ISSUER,
            "https://login.example.test/application/o/stackwatch/",
        ));
        let Config::Serve(cfg) = Config::load(Role::Serve, env(&pairs)).unwrap() else {
            panic!("expected serve config")
        };
        assert_eq!(
            cfg.oidc_issuer.as_str(),
            "https://login.example.test/application/o/stackwatch/"
        );
    }

    #[test]
    fn issuer_allows_http_only_on_loopback() {
        assert!(Issuer::parse("http://127.0.0.1:9000/realm/").is_ok());
        assert!(Issuer::parse("http://localhost:9000").is_ok());
        assert!(Issuer::parse("http://login.example.test").is_err());
    }

    #[test]
    fn issuer_rejects_credentials_query_fragment_and_junk() {
        for bad in [
            "login.example.test",
            "https://user:pw@login.example.test/",
            "https://login.example.test/?x=1",
            "https://login.example.test/#frag",
            " https://login.example.test/",
            "https://login.example.test/ ",
            "https://login.example.test:99999/",
            "https://login.example.test:65536/",
            "HTTPS://login.example.test/",
            "ftp://login.example.test/",
            "https://",
            "",
        ] {
            assert!(Issuer::parse(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn issuer_names_surrounding_whitespace() {
        for raw in [
            "https://login.example.test/\n",
            " https://login.example.test/",
        ] {
            assert_eq!(
                Issuer::parse(raw),
                Err("must not contain surrounding whitespace")
            );
        }
    }

    #[test]
    fn ports_up_to_65535_are_accepted() {
        assert!(BaseUrl::parse("https://app.example.test:65535").is_ok());
        assert!(Issuer::parse("https://login.example.test:65535/").is_ok());
    }

    #[test]
    fn internal_listener_and_trusted_proxies_have_safe_defaults() {
        let Config::Serve(cfg) = Config::load(Role::Serve, env(&full())).unwrap() else {
            panic!("expected serve config")
        };
        assert_eq!(cfg.internal_listen.port(), 9091);
        assert!(cfg.trusted_proxies.is_empty());
        let Config::Agents(cfg) = Config::load(Role::Agents, env(&full())).unwrap() else {
            panic!("expected agents config")
        };
        assert_eq!(cfg.internal_listen.port(), 9092);
    }

    #[test]
    fn internal_listener_and_trusted_proxies_are_validated() {
        let mut pairs = full();
        pairs.push((INTERNAL_LISTEN_ADDR, "127.0.0.1:9999"));
        pairs.push((TRUSTED_PROXIES, "10.42.0.0/16, fd00::/8"));
        let Config::Serve(cfg) = Config::load(Role::Serve, env(&pairs)).unwrap() else {
            panic!("expected serve config")
        };
        assert_eq!(cfg.internal_listen.port(), 9999);
        assert!(cfg.trusted_proxies.contains("10.42.1.1".parse().unwrap()));

        let mut bad = full();
        bad.push((INTERNAL_LISTEN_ADDR, "nope"));
        bad.push((TRUSTED_PROXIES, "10.0.0.0/8,hunter2"));
        let err = Config::load(Role::Serve, env(&bad)).unwrap_err();
        let vars: Vec<_> = err.0.iter().map(|p| p.var).collect();
        assert_eq!(vars, [INTERNAL_LISTEN_ADDR, TRUSTED_PROXIES]);
        assert!(!format!("{err}").contains("hunter2"));
    }

    #[test]
    fn internal_and_public_listeners_must_differ() {
        let mut pairs = full();
        pairs.push((LISTEN_ADDR, "0.0.0.0:8080"));
        pairs.push((INTERNAL_LISTEN_ADDR, "0.0.0.0:8080"));
        let err = Config::load(Role::Serve, env(&pairs)).unwrap_err();
        assert_eq!(err.0[0].var, INTERNAL_LISTEN_ADDR);
    }

    #[test]
    fn worker_does_not_read_the_public_edge_settings() {
        let pairs = [(DATABASE_URL, DB), (TRUSTED_PROXIES, "garbage")];
        assert!(Config::load(Role::Worker, env(&pairs)).is_ok());
    }
}

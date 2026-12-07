//! Confidential OpenID Connect for the public web role.

use std::fmt;
use std::time::{Duration, SystemTime};

use jwtf_proto::{
    Algorithm, Algorithms, Callback, ClientId, ClientSecret, Discovery, Effect, Input,
    Issuer as ProviderIssuer, IssuerUrl, KeySet, Nonce, Operation, PkceVerifier, RedirectUrl,
    Registration, RelyingParty, Request, Response, SignIn, State, Step,
};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tokio::sync::Mutex;
use tokio::time::Instant;
use url::{Origin, Url, form_urlencoded};
use uuid::Uuid;

use crate::clock::SharedClock;
use crate::config::{BaseUrl, Issuer};

#[cfg(test)]
pub(super) mod tests;

pub const CALLBACK_PATH: &str = "/auth/callback";
pub const LOGIN_LIFETIME_SECONDS: i32 = 600;
const METADATA_LIFETIME: Duration = Duration::from_secs(3_600);
const REFRESH_INTERVAL: Duration = Duration::from_secs(10);
const MAX_PROVIDER_BODY: usize = 256 * 1024;

pub struct Oidc {
    http: PinnedHttp,
    issuer: IssuerUrl,
    registration: Registration,
    cache: Mutex<ProviderCache>,
}

#[derive(Default)]
struct ProviderCache {
    current: Option<Provider>,
    retry_after: Option<Instant>,
}

#[derive(Clone)]
struct Provider {
    client: RelyingParty,
    keys: KeySet,
    fetched: Instant,
}

pub struct Authorization {
    pub url: Url,
    pub pending: SignIn,
}

pub struct AuthorizationResponse {
    callback: Callback,
    state: State,
}

impl AuthorizationResponse {
    pub fn parse(query: &str) -> Result<Self, OidcError> {
        if query.len() > 8192 {
            return Err(OidcError::InvalidIdentity);
        }
        let callback = Callback::parse(query).map_err(|_| OidcError::InvalidIdentity)?;
        // Callback keeps its state private and rejects duplicates. Read that
        // field for the database lookup and let exchange verify it as well.
        let state = form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == "state")
            .map(|(_, state)| State::new(state))
            .ok_or(OidcError::InvalidIdentity)?;
        Ok(Self { callback, state })
    }
}

pub struct ConsumedLogin(SignIn, Option<Uuid>);

impl ConsumedLogin {
    pub(super) fn step_up_user(&self) -> Option<Uuid> {
        self.1
    }
}

/// An opaque browser cookie value. Only its digest is stored in PostgreSQL.
pub struct BrowserKey(State);

impl BrowserKey {
    pub fn parse(raw: &str) -> Option<Self> {
        (raw.len() == 43
            && raw
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
        .then(|| Self(State::new(raw)))
    }

    pub fn value(&self) -> &str {
        self.0.expose()
    }
}

#[derive(Clone)]
pub struct LoginAttempts(PgPool, &'static str);

impl LoginAttempts {
    pub fn new(pool: PgPool) -> Self {
        Self(pool, "sessions.oidc_login_attempt")
    }

    pub(crate) fn for_agents(pool: PgPool) -> Self {
        Self(pool, "agents.oidc_login_attempt")
    }

    /// Persist the state before returning a redirect and any browser cookie.
    pub async fn save(&self, pending: SignIn) -> Result<BrowserKey, OidcError> {
        self.save_for(pending, None).await
    }

    pub(super) async fn save_for(
        &self,
        pending: SignIn,
        step_up_user: Option<Uuid>,
    ) -> Result<BrowserKey, OidcError> {
        let key = BrowserKey(State::generate());
        let mut tx = self.0.begin().await.map_err(|_| OidcError::Storage)?;
        // Prune abandoned and expired transactions on the next login.
        // The table identifier is a crate-owned constant selected in the constructor.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {} WHERE expires_at <= pg_catalog.now()",
            self.1
        )))
        .execute(&mut *tx)
        .await
        .map_err(|_| OidcError::Storage)?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {}
                    (browser_key, state_key, nonce, verifier, expires_at, step_up_user)
             VALUES ($1, $2, $3, $4, pg_catalog.now() + $5 * interval '1 second', $6)",
            self.1
        )))
        .bind(digest(key.value()))
        .bind(digest(pending.state.expose()))
        .bind(pending.nonce.expose())
        .bind(pending.pkce_verifier.expose())
        .bind(LOGIN_LIFETIME_SECONDS)
        .bind(step_up_user)
        .execute(&mut *tx)
        .await
        .map_err(|_| OidcError::Storage)?;
        tx.commit().await.map_err(|_| OidcError::Storage)?;
        Ok(key)
    }

    /// Concurrent matching callbacks can consume an attempt once.
    pub async fn consume(
        &self,
        key: &BrowserKey,
        response: &AuthorizationResponse,
    ) -> Result<Option<ConsumedLogin>, OidcError> {
        let state = response.state.expose();
        if state.is_empty() || state.len() > 128 {
            return Ok(None);
        }
        let attempt =
            sqlx::query_as::<_, (String, String, Option<Uuid>)>(sqlx::AssertSqlSafe(format!(
                "DELETE FROM {}
             WHERE browser_key = $1 AND state_key = $2 AND expires_at > pg_catalog.now()
             RETURNING nonce, verifier, step_up_user",
                self.1
            )))
            .bind(digest(key.value()))
            .bind(digest(state))
            .fetch_optional(&self.0)
            .await
            .map_err(|_| OidcError::Storage)?;
        attempt
            .map(|(nonce, verifier, step_up_user)| {
                let verifier = PkceVerifier::new(verifier).map_err(|_| OidcError::Storage)?;
                Ok(ConsumedLogin(
                    SignIn::builder()
                        .state(response.state.clone())
                        .nonce(Nonce::new(nonce))
                        .pkce_verifier(verifier)
                        .build(),
                    step_up_user,
                ))
            })
            .transpose()
    }
}

// Configured group and MFA checks fail closed on an oversized or ill-typed claim.
fn small_string_claim(claims: &serde_json::Value, name: &str) -> Vec<String> {
    let Some(list) = claims.get(name).and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    if list.len() > 64 {
        return Vec::new();
    }
    list.iter()
        .map(|entry| {
            entry
                .as_str()
                .filter(|value| value.len() <= 128)
                .map(str::to_owned)
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

#[derive(PartialEq, Eq)]
pub struct VerifiedIdentity {
    pub issuer: String,
    pub subject: String,
    pub auth_time: Option<i64>,
    pub groups: Vec<String>,
    pub amr: Vec<String>,
}

// Keep upstream responses, claims and credentials out of error details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OidcError {
    Configuration,
    Discovery,
    Exchange,
    InvalidIdentity,
    Storage,
}

impl fmt::Display for OidcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Configuration => "invalid OIDC configuration",
            Self::Discovery => "OIDC provider unavailable",
            Self::Exchange => "OIDC exchange failed",
            Self::InvalidIdentity => "OIDC identity could not be verified",
            Self::Storage => "OIDC transaction storage unavailable",
        })
    }
}

impl std::error::Error for OidcError {}

impl Oidc {
    pub fn new(
        issuer: &Issuer,
        base_url: &BaseUrl,
        client_id: ClientId,
        client_secret: ClientSecret,
        clock: SharedClock,
    ) -> Result<Self, OidcError> {
        let issuer = IssuerUrl::new(issuer.as_str()).map_err(|_| OidcError::Configuration)?;
        let redirect =
            Url::parse(&base_url.join(CALLBACK_PATH)).map_err(|_| OidcError::Configuration)?;
        if redirect.scheme() != "https" {
            return Err(OidcError::Configuration);
        }
        Ok(Self {
            http: PinnedHttp::new(issuer.url(), clock)?,
            issuer,
            registration: Registration::builder()
                .id(client_id)
                .secret(client_secret)
                .redirect(RedirectUrl::new(redirect))
                .algorithms(Algorithms::only([Algorithm::RS256]))
                .build(),
            cache: Mutex::default(),
        })
    }

    pub async fn authorize(&self) -> Result<Authorization, OidcError> {
        let provider = self.provider(None).await?;
        let start = provider.client.start(&["profile"]);
        Ok(Authorization {
            url: start.url,
            pending: start.sign_in,
        })
    }

    pub(super) async fn authorize_step_up(&self) -> Result<Authorization, OidcError> {
        let mut authorization = self.authorize().await?;
        authorization
            .url
            .query_pairs_mut()
            .append_pair("prompt", "login")
            .append_pair("max_age", "0");
        Ok(authorization)
    }

    pub(super) fn is_fresh_authentication(&self, authentication: i64) -> bool {
        let now = self.http.clock.now().unix_timestamp();
        authentication >= now.saturating_sub(300) && authentication <= now.saturating_add(30)
    }

    pub(super) fn same_provider_url(&self, path: &str) -> Url {
        let mut endpoint = self.issuer.url().clone();
        endpoint.set_path(path);
        endpoint
    }

    pub async fn end_session_url(&self) -> Option<Url> {
        let provider = self.provider(None).await.ok()?;
        let endpoint = provider
            .client
            .issuer()
            .metadata()
            .end_session_endpoint
            .as_ref()?;
        if !self.http.is_pinned(endpoint.url()) || endpoint.url().query().is_some() {
            return None;
        }
        Some(endpoint.url().clone())
    }

    /// Exchange only after taking the browser's matching one-time state.
    pub async fn exchange(
        &self,
        response: AuthorizationResponse,
        pending: ConsumedLogin,
    ) -> Result<VerifiedIdentity, OidcError> {
        let provider = self.provider(None).await?;
        response
            .callback
            .check(&pending.0, provider.client.issuer())
            .map_err(|_| OidcError::InvalidIdentity)?;
        let mut exchange = provider.client.exchange(
            &response.callback,
            &pending.0,
            provider.keys.clone(),
            self.http.now(),
        );
        let Step::Effect(Effect::Send(request)) = exchange.start() else {
            return Err(OidcError::InvalidIdentity);
        };
        let result = self.http.send(request).await?;
        let mut step = exchange.resume(Input::Response(result.as_response()));
        if let Step::Effect(Effect::FetchKeys) = step {
            let replacement = self.provider(Some(provider.fetched)).await?;
            step = exchange.resume(Input::Keys(replacement.keys));
        }
        let Step::Done(Ok(signed_in)) = step else {
            return Err(OidcError::InvalidIdentity);
        };
        let claims: serde_json::Value = signed_in
            .id_token_claims()
            .map_err(|_| OidcError::InvalidIdentity)?;
        let subject = signed_in.subject.as_str();
        // The library validates at_hash when present. Authentik always sends
        // it for this grant, and StackWatch requires it.
        if claims
            .get("at_hash")
            .and_then(serde_json::Value::as_str)
            .is_none()
            || signed_in.tokens.refresh_token.is_some()
            || subject.is_empty()
            || subject.len() > 255
            || !subject
                .bytes()
                .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
        {
            return Err(OidcError::InvalidIdentity);
        }
        Ok(VerifiedIdentity {
            issuer: self.issuer.as_str().to_owned(),
            subject: subject.to_owned(),
            auth_time: claims.get("auth_time").and_then(serde_json::Value::as_i64),
            groups: small_string_claim(&claims, "groups"),
            amr: small_string_claim(&claims, "amr"),
        })
    }

    async fn provider(&self, replace: Option<Instant>) -> Result<Provider, OidcError> {
        let mut cache = self.cache.lock().await;
        if let Some(provider) = &cache.current
            && provider.fetched.elapsed() < METADATA_LIFETIME
            && replace.is_none_or(|replace| provider.fetched != replace)
        {
            return Ok(provider.clone());
        }
        let now = Instant::now();
        if cache
            .retry_after
            .is_some_and(|retry_after| now < retry_after)
        {
            return Err(OidcError::Discovery);
        }
        // Apply backoff before the await so a cancelled request still counts.
        cache.retry_after = Some(now + REFRESH_INTERVAL);
        let provider = self.discover().await.inspect_err(|_| {
            super::internal::record_oidc_discovery_failure();
        })?;
        if replace.is_none() {
            cache.retry_after = None;
        }
        cache.current = Some(provider.clone());
        Ok(provider)
    }

    async fn discover(&self) -> Result<Provider, OidcError> {
        let discovery = Discovery::openid().require_pkce();
        let issuer = self
            .http
            .complete(ProviderIssuer::discover_with(&self.issuer, &discovery))
            .await?;
        let metadata = issuer.metadata();
        if !metadata
            .authorization_endpoint
            .as_ref()
            .is_some_and(|endpoint| self.http.is_pinned(endpoint.url()))
            || !metadata
                .token_endpoint
                .as_ref()
                .is_some_and(|endpoint| self.http.is_pinned(endpoint.url()))
            || !metadata
                .jwks_uri
                .as_ref()
                .is_some_and(|endpoint| self.http.is_pinned(endpoint.url()))
            || !metadata
                .id_token_algorithms
                .is_some_and(|algorithms| algorithms.contains(Algorithm::RS256))
        {
            return Err(OidcError::Discovery);
        }
        let keys = self.http.complete(issuer.load_keys()).await?;
        let client = RelyingParty::new(issuer, self.registration.clone())
            .map_err(|_| OidcError::Discovery)?;
        Ok(Provider {
            client,
            keys,
            fetched: Instant::now(),
        })
    }
}

/// Discovery, key retrieval and credential exchange stay at the issuer origin.
struct PinnedHttp {
    client: reqwest::Client,
    origin: Origin,
    clock: SharedClock,
}

struct ProviderResponse {
    body: Vec<u8>,
    status: u16,
    content_type: Option<String>,
    received_at: SystemTime,
}

impl ProviderResponse {
    fn as_response(&self) -> Response<'_> {
        Response {
            body: &self.body,
            status: self.status,
            content_type: self.content_type.as_deref(),
            received_at: self.received_at,
        }
    }
}

impl PinnedHttp {
    fn new(issuer: &Url, clock: SharedClock) -> Result<Self, OidcError> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| OidcError::Configuration)?;
        Ok(Self {
            client,
            origin: issuer.origin(),
            clock,
        })
    }

    fn now(&self) -> SystemTime {
        SystemTime::from(self.clock.now())
    }

    fn is_pinned(&self, url: &Url) -> bool {
        url.origin() == self.origin
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    }

    async fn complete<O: Operation>(&self, mut operation: O) -> Result<O::Output, OidcError> {
        let Step::Effect(Effect::Send(request)) = operation.start() else {
            return Err(OidcError::Discovery);
        };
        let response = self.send(request).await.map_err(|_| OidcError::Discovery)?;
        match operation.resume(Input::Response(response.as_response())) {
            Step::Done(result) => result.map_err(|_| OidcError::Discovery),
            Step::Effect(_) => Err(OidcError::Discovery),
        }
    }

    async fn send(&self, request: Request) -> Result<ProviderResponse, OidcError> {
        if !self.is_pinned(&request.url) {
            return Err(OidcError::Configuration);
        }
        let mut outbound = match request.form {
            Some(form) => self
                .client
                .post(request.url)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(form.as_str().to_owned()),
            None => self.client.get(request.url),
        }
        .header("accept", "application/json");
        if let Some(authorization) = request.authorization {
            let mut header = reqwest::header::HeaderValue::from_str(&authorization)
                .map_err(|_| OidcError::Configuration)?;
            header.set_sensitive(true);
            outbound = outbound.header("authorization", header);
        }
        if request.no_cache {
            outbound = outbound.header("cache-control", "no-cache");
        }
        let mut response = outbound.send().await.map_err(|_| OidcError::Exchange)?;
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| OidcError::Exchange)? {
            if body.len() + chunk.len() > MAX_PROVIDER_BODY {
                return Err(OidcError::Exchange);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(ProviderResponse {
            body,
            status,
            content_type,
            received_at: self.now(),
        })
    }
}

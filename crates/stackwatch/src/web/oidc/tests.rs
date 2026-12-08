use std::sync::{Arc, LazyLock};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{KeyPair, RSA_PKCS1_SHA256, RsaKeyPair};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::ConnectOptions;
use tokio::net::TcpListener;

use super::*;
use crate::clock::FixedClock;
use crate::roles::{serve, testing::public_state};
use crate::web::login::LoginState;
use crate::web::session::WebSessionStore;
use crate::web::stack::HardenedRouter;
use crate::web::testing::{Actor, Reply, send_request};

mod finding_explanations;
mod workspace_insights;

const CLIENT_ID: &str = "fixture-application";
pub(in crate::web) const FIXTURE_URL: &str = "https://app.example.test";
const FIXTURE_CODE: &str = "fixture-code";
const FIXTURE_SECRET: &str = "fixture-secret";
const SUBJECT: &str = "fixture-subject";
const TOKEN: &str = "fixture-token";

static FIXTURE_KEY: LazyLock<RsaKeyPair> =
    LazyLock::new(|| RsaKeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap());

fn jwk() -> Value {
    let key = FIXTURE_KEY.public_key();
    json!({
        "kty": "RSA",
        "alg": "RS256",
        "kid": "fixture-jwk",
        "n": URL_SAFE_NO_PAD.encode(key.modulus().big_endian_without_leading_zero()),
        "e": URL_SAFE_NO_PAD.encode(key.exponent().big_endian_without_leading_zero()),
    })
}

fn sign_fixture(claims: Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","kid":"fixture-jwk"}"#);
    let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
    let body = format!("{header}.{claims}");
    let mut signature = vec![0; FIXTURE_KEY.public_modulus_len()];
    FIXTURE_KEY
        .sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            body.as_bytes(),
            &mut signature,
        )
        .unwrap();
    format!("{body}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn json_response(value: Value) -> impl IntoResponse {
    (
        [("content-type", "application/json")],
        serde_json::to_string(&value).unwrap(),
    )
}

fn callback(state: &State) -> AuthorizationResponse {
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("state", state.expose())
        .append_pair("code", FIXTURE_CODE)
        .finish();
    AuthorizationResponse::parse(&query).unwrap()
}

pub(in crate::web) struct FixtureProvider {
    client: Oidc,
    issuer: String,
    accepted: Arc<std::sync::Mutex<Option<(Nonce, String)>>>,
    extra_claims: Arc<std::sync::Mutex<serde_json::Map<String, Value>>>,
    server: tokio::task::JoinHandle<()>,
}

impl FixtureProvider {
    pub(in crate::web) fn client(&self) -> Oidc {
        Oidc::new(
            &Issuer::parse(&self.issuer).unwrap(),
            &BaseUrl::parse(FIXTURE_URL).unwrap(),
            ClientId::new(CLIENT_ID),
            ClientSecret::new(FIXTURE_SECRET),
            self.client.http.clock.clone(),
        )
        .unwrap()
    }

    pub(in crate::web) fn authorize(&self, location: &Url, claims: Value) -> String {
        let fields = location
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        *self.accepted.lock().unwrap() = Some((
            Nonce::new(fields["nonce"].clone()),
            fields["code_challenge"].to_string(),
        ));
        *self.extra_claims.lock().unwrap() = claims.as_object().unwrap().clone();
        format!(
            "{CALLBACK_PATH}?code={FIXTURE_CODE}&state={}",
            fields["state"]
        )
    }
}

impl Drop for FixtureProvider {
    fn drop(&mut self) {
        self.server.abort();
    }
}

pub(in crate::web) async fn fixture_provider() -> FixtureProvider {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer_url = format!("http://{}/", listener.local_addr().unwrap());
    let issuer = Issuer::parse(&issuer_url).unwrap();
    let now = time::OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let authorized = Arc::new(std::sync::Mutex::new(None::<(Nonce, String)>));
    let token_grant = Arc::clone(&authorized);
    let token_issuer = issuer_url.clone();
    let extra_claims = Arc::new(std::sync::Mutex::new(serde_json::Map::new()));
    let token_extras = extra_claims.clone();
    let metadata = json!({
        "issuer": issuer_url,
        "authorization_endpoint": format!("{issuer_url}authorize"),
        "token_endpoint": format!("{issuer_url}token"),
        "jwks_uri": format!("{issuer_url}jwks"),
        "end_session_endpoint": format!("{issuer_url}end-session"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "code_challenge_methods_supported": ["S256"],
        "id_token_signing_alg_values_supported": ["RS256"]
    });
    let router = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || async move { json_response(metadata) }),
        )
        .route(
            "/jwks",
            get(|| async { json_response(json!({"keys": [jwk()]})) }),
        )
        .route(
            "/token",
            post(move |headers: HeaderMap, body: Bytes| async move {
                assert_eq!(
                    headers["authorization"],
                    "Basic Zml4dHVyZS1hcHBsaWNhdGlvbjpmaXh0dXJlLXNlY3JldA=="
                );
                let fields =
                    form_urlencoded::parse(&body).collect::<std::collections::HashMap<_, _>>();
                assert_eq!(fields["code"], FIXTURE_CODE);
                assert_eq!(fields["grant_type"], "authorization_code");
                assert_eq!(
                    fields["redirect_uri"],
                    format!("{FIXTURE_URL}{CALLBACK_PATH}")
                );
                let verifier = PkceVerifier::new(fields["code_verifier"].as_ref()).unwrap();
                let (nonce, challenge) = token_grant.lock().unwrap().clone().unwrap();
                assert_eq!(verifier.challenge(), challenge);
                let at_hash = URL_SAFE_NO_PAD.encode(&Sha256::digest(TOKEN.as_bytes())[..16]);
                let mut claims = json!({
                    "iss": token_issuer,
                    "aud": CLIENT_ID,
                    "sub": SUBJECT,
                    "nonce": nonce.expose(),
                    "at_hash": at_hash,
                    "exp": (now + time::Duration::minutes(5)).unix_timestamp(),
                    "iat": now.unix_timestamp(),
                    "auth_time": now.unix_timestamp(),
                });
                claims
                    .as_object_mut()
                    .unwrap()
                    .extend(token_extras.lock().unwrap().clone());
                let token = sign_fixture(claims);
                json_response(json!({
                    "token_type": "Bearer",
                    "id_token": token,
                    "access_token": TOKEN,
                }))
            }),
        );
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = Oidc::new(
        &issuer,
        &BaseUrl::parse(FIXTURE_URL).unwrap(),
        ClientId::new(CLIENT_ID),
        ClientSecret::new(FIXTURE_SECRET),
        Arc::new(FixedClock(now)),
    )
    .unwrap();
    FixtureProvider {
        client,
        issuer: issuer_url,
        accepted: authorized,
        extra_claims,
        server,
    }
}

#[tokio::test]
async fn authorizes_with_s256_and_verifies_identity_from_the_token_endpoint() {
    let provider = fixture_provider().await;
    let authorization = provider.client.authorize().await.unwrap();
    let fields = authorization
        .url
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(fields["scope"], "openid profile");
    assert_eq!(fields["code_challenge_method"], "S256");
    assert_eq!(fields["response_type"], "code");
    assert_eq!(fields["state"], authorization.pending.state.expose());
    assert_eq!(fields["nonce"], authorization.pending.nonce.expose());
    let challenge = authorization.pending.pkce_verifier.challenge();
    assert_eq!(fields["code_challenge"], challenge);
    *provider.accepted.lock().unwrap() = Some((authorization.pending.nonce.clone(), challenge));

    let wrong_nonce = SignIn::builder()
        .state(authorization.pending.state.clone())
        .pkce_verifier(authorization.pending.pkce_verifier.clone())
        .build();
    let rejected = provider
        .client
        .exchange(
            callback(&wrong_nonce.state),
            ConsumedLogin(wrong_nonce, None),
        )
        .await;
    assert!(matches!(rejected, Err(OidcError::InvalidIdentity)));
    let identity = provider
        .client
        .exchange(
            callback(&authorization.pending.state),
            ConsumedLogin(authorization.pending, None),
        )
        .await
        .unwrap();
    assert_eq!(identity.issuer, provider.issuer);
    assert_eq!(identity.subject, SUBJECT);
}

#[tokio::test]
async fn pins_provider_endpoints_to_the_configured_origin() {
    let issuer = Url::parse("https://identity.example.test/application/o/web/").unwrap();
    let http = PinnedHttp::new(&issuer, Arc::new(crate::clock::SystemClock)).unwrap();
    assert!(http.is_pinned(&issuer.join("jwks/").unwrap()));
    for url in [
        "http://identity.example.test/application/o/token/",
        "https://identity.example.test:444/application/o/token/",
        "https://other.example.test/application/o/token/",
        "https://operator@identity.example.test/application/o/token/",
        "https://identity.example.test/application/o/token/?value=one",
        "https://identity.example.test/application/o/token/#value",
    ] {
        assert!(!http.is_pinned(&Url::parse(url).unwrap()));
    }
}

async fn web_pool(pool: &PgPool) -> sqlx::Result<PgPool> {
    sqlx::raw_sql(
        "DO $$ BEGIN
            EXECUTE format('ALTER DATABASE %I OWNER TO sw_migrator', current_database());
        END $$",
    )
    .execute(pool)
    .await?;
    let seed = std::env::var("STACKWATCH_TEST_ROLE_PASSWORD").expect("load database role fixtures");
    let role_options = |role: &str| {
        (*pool.connect_options())
            .clone()
            .username(role)
            .password(&format!("{seed}-{role}"))
    };
    let migrator = role_options("sw_migrator").to_url_lossy();
    crate::database::migrate(crate::config::DatabaseUrl::parse(migrator.as_str()).unwrap())
        .await
        .unwrap();
    PgPool::connect_with(role_options("sw_web")).await
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn only_one_matching_browser_callback_can_consume_state(pool: PgPool) -> sqlx::Result<()> {
    let attempts = LoginAttempts::new(web_pool(&pool).await?);
    let pending = SignIn::generate();
    let response = callback(&pending.state);
    let nonce = pending.nonce.clone();
    let key = attempts.save(pending).await.unwrap();
    assert!(BrowserKey::parse(key.value()).is_some());
    let wrong_browser = BrowserKey(State::generate());
    assert!(
        attempts
            .consume(&wrong_browser, &response)
            .await
            .unwrap()
            .is_none()
    );
    let wrong_state = callback(&State::generate());
    assert!(
        attempts
            .consume(&key, &wrong_state)
            .await
            .unwrap()
            .is_none()
    );
    let (first, second) = tokio::join!(
        attempts.consume(&key, &response),
        attempts.consume(&key, &response)
    );
    let consumed = [first.unwrap(), second.unwrap()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    assert_eq!(consumed.len(), 1);
    assert_eq!(consumed[0].0.nonce.expose(), nonce.expose());
    assert!(attempts.consume(&key, &response).await.unwrap().is_none());

    let pending = SignIn::generate();
    let response = callback(&pending.state);
    let key = attempts.save(pending).await.unwrap();
    sqlx::query("UPDATE sessions.oidc_login_attempt SET expires_at = pg_catalog.now()")
        .execute(&pool)
        .await?;
    assert!(attempts.consume(&key, &response).await.unwrap().is_none());
    attempts.0.close().await;
    Ok(())
}

async fn browser_request(
    app: &HardenedRouter,
    method: Method,
    path: &str,
    cookie: Option<&str>,
) -> Reply {
    let mut request = Request::builder().method(method.clone()).uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if method == Method::POST {
        request = request.header(header::ORIGIN, FIXTURE_URL);
    }
    send_request(app, Actor::Anonymous, request.body(Body::empty()).unwrap()).await
}

fn response_cookie(reply: &Reply, prefix: &str) -> String {
    reply
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .find(|cookie| cookie.starts_with(prefix) && !cookie.contains("Max-Age=0"))
        .and_then(|cookie| cookie.split(';').next())
        .unwrap()
        .to_owned()
}

async fn workspace_form(
    app: &HardenedRouter,
    path: &str,
    cookie: &str,
    origin: &str,
    body: String,
) -> Reply {
    let request = Request::post(path)
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, origin)
        .header("sec-fetch-site", "same-origin")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap();
    send_request(app, Actor::Anonymous, request).await
}

fn hidden_input<'a>(reply: &'a Reply, name: &str) -> &'a str {
    let html = std::str::from_utf8(&reply.body).unwrap();
    html.split_once(&format!("name=\"{name}\" value=\""))
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
}

async fn exercise_workspace(app: &HardenedRouter, cookie: &str, second_device: &str) {
    let stacks = browser_request(app, Method::GET, "/stack", Some(cookie)).await;
    assert_eq!(stacks.status, StatusCode::OK);
    assert_eq!(stacks.headers[header::CACHE_CONTROL], "no-store");
    assert!(String::from_utf8_lossy(&stacks.body).contains("/stack/new"));

    let new = browser_request(app, Method::GET, "/stack/new", Some(cookie)).await;
    let csrf = hidden_input(&new, "csrf");
    let invalid = workspace_form(
        app,
        "/stack/new",
        cookie,
        FIXTURE_URL,
        format!("name=+&csrf={csrf}"),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(String::from_utf8_lossy(&invalid.body).contains("Enter a stack name"));
    let refused = workspace_form(
        app,
        "/stack/new",
        cookie,
        "https://unrelated.example.test",
        format!("name=Denied&csrf={csrf}"),
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let wrong_token = workspace_form(
        app,
        "/stack/new",
        cookie,
        FIXTURE_URL,
        "name=Denied&csrf=wrong".into(),
    )
    .await;
    assert_eq!(wrong_token.status, StatusCode::FORBIDDEN);
    let wrong_site = Request::post("/stack/new")
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, FIXTURE_URL)
        .header("sec-fetch-site", "same-site")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("name=Denied&csrf={csrf}")))
        .unwrap();
    assert_eq!(
        send_request(app, Actor::Anonymous, wrong_site).await.status,
        StatusCode::FORBIDDEN,
    );
    let oversized = workspace_form(
        app,
        "/stack/new",
        cookie,
        FIXTURE_URL,
        format!("name={}&csrf={csrf}", "x".repeat(4096)),
    )
    .await;
    assert_eq!(oversized.status, StatusCode::PAYLOAD_TOO_LARGE);
    let slow = Request::post("/stack/new")
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, FIXTURE_URL)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from_stream(futures_util::stream::pending::<
            Result<axum::body::Bytes, std::convert::Infallible>,
        >()))
        .unwrap();
    assert_eq!(
        send_request(app, Actor::Anonymous, slow).await.status,
        StatusCode::REQUEST_TIMEOUT,
    );
    let created = workspace_form(
        app,
        "/stack/new",
        cookie,
        FIXTURE_URL,
        format!("name=Home+lab&continue_to=import&csrf={csrf}"),
    )
    .await;
    assert_eq!(created.status, StatusCode::SEE_OTHER);
    let import_url = created.headers[header::LOCATION].to_str().unwrap();
    let location = import_url.strip_suffix("/import").unwrap();
    assert!(location.starts_with("/stack/"));
    let import_form = browser_request(app, Method::GET, import_url, Some(cookie)).await;
    assert_eq!(import_form.status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&import_form.body).contains("multipart/form-data"));

    let unknown = browser_request(app, Method::GET, "/stack/not-a-uuid", Some(cookie)).await;
    let missing = browser_request(app, Method::GET, "/missing", Some(cookie)).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.body, missing.body);

    let add = format!("{location}/items/new");
    let item_form = browser_request(app, Method::GET, &add, Some(cookie)).await;
    assert_eq!(item_form.status, StatusCode::OK);
    assert_eq!(item_form.headers[header::REFERRER_POLICY], "same-origin");
    assert_eq!(hidden_input(&item_form, "csrf"), csrf);
    let item_fields = format!("name=Example+%26+Service&version=1.2.3&csrf={csrf}");
    let preview = workspace_form(
        app,
        &format!("{location}/items/preview"),
        cookie,
        FIXTURE_URL,
        item_fields.clone(),
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK);
    let preview_html = std::str::from_utf8(&preview.body).unwrap();
    assert!(preview_html.contains("1.2.3"));
    assert!(!preview_html.contains("Example & Service"));
    let token = hidden_input(&preview, "token");
    let before = browser_request(app, Method::GET, location, Some(cookie)).await;
    assert!(!String::from_utf8_lossy(&before.body).contains("1.2.3"));

    let save = format!("{location}/items");
    let changed = workspace_form(
        app,
        &save,
        cookie,
        FIXTURE_URL,
        format!("token={token}&name=Changed&version=1.2.3&csrf={csrf}"),
    )
    .await;
    assert_eq!(changed.status, StatusCode::CONFLICT);
    let confirmation = format!("token={token}&{item_fields}");
    let saved = workspace_form(app, &save, cookie, FIXTURE_URL, confirmation.clone()).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    assert_eq!(saved.headers[header::LOCATION], location);
    let replayed = workspace_form(app, &save, cookie, FIXTURE_URL, confirmation).await;
    assert_eq!(replayed.status, StatusCode::CONFLICT);

    let detail = browser_request(app, Method::GET, location, Some(cookie)).await;
    assert_eq!(detail.status, StatusCode::OK);
    let html = String::from_utf8_lossy(&detail.body);
    assert!(html.contains("Home lab"));
    assert_eq!(html.matches("<td class=\"mono\">1.2.3</td>").count(), 1);
    exercise_manifest_imports(app, cookie, location, csrf).await;
    exercise_catalog_confirmation(app, cookie, second_device, location, csrf).await;
}

async fn exercise_manifest_imports(app: &HardenedRouter, cookie: &str, stack: &str, csrf: &str) {
    let compose = "services:\n  app:\n    image: nginx:1.26\n  db:\n    image: postgres:17";
    let kubernetes = "kind: Deployment\nspec:\n  template:\n    spec:\n      containers: [{image: redis:7.4}]\n---\nkind: Secret\ndata: {private: synthetic-manifest-secret}";
    let device = r#"{
        "id":"fixture-laptop","name":"Fixture laptop",
        "os":{"name":"Arch Linux","kernel":"6.18.1-arch1-1"},
        "packages":[{"name":"fixture-package","version":"1:1.2.3-4","manager":"pacman"}],
        "versions":[],"workloads":[],"notes":["synthetic-manifest-secret"]
    }"#;
    let upload = format!(
        "name=\"file\"; filename=\"docker-compose.prod.yml\"\r\nContent-Type: text/yaml\r\n\r\n{compose}"
    );
    let paste = format!("name=\"paste\"\r\n\r\n{kubernetes}");
    let device_upload = format!(
        "name=\"file\"; filename=\"laptop.json\"\r\nContent-Type: application/json\r\n\r\n{device}"
    );
    let cyclonedx = r#"{
        "bomFormat":"CycloneDX","specVersion":"1.6","version":1,
        "components":[
            {"type":"library","name":"Fixture_Python","version":"1.2.0","purl":"pkg:pypi/Fixture_Python@1.2.0","description":"synthetic-manifest-secret"},
            {"type":"library","name":"fixture-native","version":"1.0","purl":"pkg:deb/debian/fixture-native@1.0"}
        ]
    }"#;
    let spdx = r#"{
        "spdxVersion":"SPDX-2.3","name":"synthetic-manifest-secret",
        "packages":[
            {"SPDXID":"SPDXRef-Rust","name":"fixture_rust","versionInfo":"4.2.0","externalRefs":[
                {"referenceCategory":"PACKAGE-MANAGER","referenceType":"purl","referenceLocator":"pkg:cargo/fixture_rust@4.2.0"}
            ]}
        ]
    }"#;
    let cdx_upload = format!(
        "name=\"file\"; filename=\"fixture.cdx.json\"\r\nContent-Type: application/json\r\n\r\n{cyclonedx}"
    );
    let spdx_paste = format!("name=\"paste\"\r\n\r\n{spdx}");
    for (kind, label, input, expected) in [
        (
            "compose",
            "Compose fixture",
            upload,
            &["nginx", "postgres"][..],
        ),
        ("kubernetes", "Kubernetes fixture", paste, &["redis"][..]),
        (
            "device",
            "Device fixture",
            device_upload,
            &[
                "Arch Linux",
                "6.18.1-arch1-1",
                "fixture-package",
                "1:1.2.3-4",
            ][..],
        ),
        (
            "sbom",
            "CycloneDX fixture",
            cdx_upload,
            &["fixture-python", "1.2.0"][..],
        ),
        (
            "sbom",
            "SPDX fixture",
            spdx_paste,
            &["fixture_rust", "4.2.0"][..],
        ),
    ] {
        let body = format!(
            "--fixture\r\nContent-Disposition: form-data; name=\"csrf\"\r\n\r\n{csrf}\r\n\
             --fixture\r\nContent-Disposition: form-data; name=\"format\"\r\n\r\n{kind}\r\n\
             --fixture\r\nContent-Disposition: form-data; name=\"label\"\r\n\r\n{label}\r\n\
             --fixture\r\nContent-Disposition: form-data; {input}\r\n--fixture--\r\n"
        );
        let request = Request::post(format!("{stack}/import/preview"))
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, FIXTURE_URL)
            .header("sec-fetch-site", "same-origin")
            .header(
                header::CONTENT_TYPE,
                "multipart/form-data; boundary=fixture",
            )
            .body(Body::from(body))
            .unwrap();
        let preview = send_request(app, Actor::Anonymous, request).await;
        assert_eq!(preview.status, StatusCode::OK);
        let html = String::from_utf8_lossy(&preview.body);
        assert!(!html.contains("synthetic-manifest-secret"));
        if label == "CycloneDX fixture" {
            assert!(html.contains("1 SBOM entry was skipped"));
            assert!(!html.contains("fixture-native"));
        }
        let before = browser_request(app, Method::GET, stack, Some(cookie)).await;
        for entry in expected {
            assert!(html.contains(entry));
            assert!(!String::from_utf8_lossy(&before.body).contains(entry));
        }
        confirm_inventory_preview(
            app,
            cookie,
            &format!("{stack}/import/apply"),
            csrf,
            &preview,
        )
        .await;
        let after = browser_request(app, Method::GET, stack, Some(cookie)).await;
        let html = String::from_utf8_lossy(&after.body);
        assert!(!html.contains("synthetic-manifest-secret"));
        for entry in expected {
            assert!(html.contains(entry));
        }
    }
}

async fn exercise_catalog_confirmation(
    app: &HardenedRouter,
    cookie: &str,
    second_device: &str,
    stack: &str,
    csrf: &str,
) {
    let preview = workspace_form(
        app,
        &format!("{stack}/catalog/preview"),
        cookie,
        FIXTURE_URL,
        format!("csrf={csrf}&ecosystem=npm&package=fixture-catalog&product=&version=3.5.0"),
    )
    .await;
    assert_eq!(preview.status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&preview.body).contains("3.5.0"));
    let path = format!("{stack}/catalog/apply");
    let other_form = browser_request(app, Method::GET, "/account", Some(second_device)).await;
    let other_csrf = hidden_input(&other_form, "csrf");
    let token = hidden_input(&preview, "confirmation");
    let rejected = workspace_form(
        app,
        &path,
        second_device,
        FIXTURE_URL,
        format!("csrf={other_csrf}&confirmation={token}"),
    )
    .await;
    assert_eq!(rejected.status, StatusCode::CONFLICT);
    confirm_inventory_preview(app, cookie, &path, csrf, &preview).await;
    let after = browser_request(app, Method::GET, stack, Some(cookie)).await;
    assert!(String::from_utf8_lossy(&after.body).contains("3.5.0"));
}

async fn confirm_inventory_preview(
    app: &HardenedRouter,
    cookie: &str,
    path: &str,
    csrf: &str,
    preview: &Reply,
) {
    assert!(!String::from_utf8_lossy(&preview.body).contains("name=\"payload\""));
    let wrong = format!("csrf={csrf}&confirmation=invalid");
    let rejected = workspace_form(app, path, cookie, FIXTURE_URL, wrong).await;
    assert_eq!(rejected.status, StatusCode::CONFLICT);

    let token = hidden_input(preview, "confirmation");
    let submitted = format!("csrf={csrf}&confirmation={token}");
    let response = workspace_form(app, path, cookie, FIXTURE_URL, submitted.clone()).await;
    assert_eq!(response.status, StatusCode::SEE_OTHER);
    let replay = workspace_form(app, path, cookie, FIXTURE_URL, submitted).await;
    assert_eq!(replay.status, StatusCode::CONFLICT);
}

async fn exercise_account(app: &HardenedRouter, cookie: &str, admin: &PgPool) -> sqlx::Result<()> {
    let account = browser_request(app, Method::GET, "/account", Some(cookie)).await;
    let csrf = hidden_input(&account, "csrf");
    let sent = workspace_form(
        app,
        "/account/email",
        cookie,
        FIXTURE_URL,
        format!("address=fixtures%40example.test&csrf={csrf}"),
    )
    .await;
    assert_eq!(sent.status, StatusCode::OK);
    let token: String =
        sqlx::query_scalar("SELECT verification_token FROM app.notification WHERE kind = 'verify'")
            .fetch_one(admin)
            .await?;
    let verified: bool =
        sqlx::query_scalar("SELECT verified_at IS NOT NULL FROM app.email_address")
            .fetch_one(admin)
            .await?;
    assert!(!verified);

    let confirm = browser_request(
        app,
        Method::GET,
        &format!("/verify-email?token={token}"),
        Some(cookie),
    )
    .await;
    assert_eq!(confirm.status, StatusCode::OK);
    let verify_body = format!("token={token}&csrf={csrf}");
    let verified = workspace_form(
        app,
        "/verify-email",
        cookie,
        FIXTURE_URL,
        verify_body.clone(),
    )
    .await;
    assert_eq!(verified.status, StatusCode::SEE_OTHER);
    let replay = workspace_form(app, "/verify-email", cookie, FIXTURE_URL, verify_body).await;
    assert_eq!(replay.status, StatusCode::BAD_REQUEST);

    let preferences = workspace_form(
        app,
        "/alerts",
        cookie,
        FIXTURE_URL,
        format!("delivery=digest&kev=on&lead=45&csrf={csrf}"),
    )
    .await;
    assert_eq!(preferences.status, StatusCode::SEE_OTHER);
    let stored: (String, i32, Vec<String>) =
        sqlx::query_as("SELECT delivery, eol_lead_days, kinds FROM app.alert_preference")
            .fetch_one(admin)
            .await?;
    assert_eq!(stored, ("digest".into(), 45, vec!["kev".into()]));

    let created = workspace_form(
        app,
        "/teams",
        cookie,
        FIXTURE_URL,
        format!("name=Lab+team&csrf={csrf}"),
    )
    .await;
    assert_eq!(created.status, StatusCode::SEE_OTHER);
    let team = browser_request(
        app,
        Method::GET,
        created.headers[header::LOCATION].to_str().unwrap(),
        Some(cookie),
    )
    .await;
    assert_eq!(team.status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&team.body).contains("Lab team"));

    let exported = workspace_form(
        app,
        "/account/export",
        cookie,
        FIXTURE_URL,
        format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(exported.status, StatusCode::OK);
    assert_eq!(exported.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(exported.headers[header::CONTENT_TYPE], "application/json");
    let json: Value = serde_json::from_slice(&exported.body).unwrap();
    let versions: std::collections::BTreeSet<_> = json["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["version_spec"].as_str().unwrap())
        .collect();
    assert_eq!(
        versions,
        [
            "1.2.0",
            "1.2.3",
            "1.26",
            "17",
            "1:1.2.3-4",
            "3.5.0",
            "4.2.0",
            "6.18.1-arch1-1",
            "7.4",
            "Version unreported",
        ]
        .into(),
    );
    assert_eq!(json["sites"], json!([]));
    Ok(())
}

async fn exercise_step_up(
    app: &HardenedRouter,
    cookie: &str,
    provider: &FixtureProvider,
) -> String {
    let beginning = browser_request(app, Method::GET, "/account/reauth", Some(cookie)).await;
    assert_eq!(beginning.status, StatusCode::SEE_OTHER);
    let pending = response_cookie(&beginning, "__Host-stackwatch-login=");
    let authorize = Url::parse(beginning.headers[header::LOCATION].to_str().unwrap()).unwrap();
    let fields = authorize
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(fields["prompt"], "login");
    assert_eq!(fields["max_age"], "0");
    *provider.accepted.lock().unwrap() = Some((
        Nonce::new(fields["nonce"].clone()),
        fields["code_challenge"].to_string(),
    ));
    let callback = format!(
        "{CALLBACK_PATH}?code={FIXTURE_CODE}&state={}",
        fields["state"]
    );
    let cookies = format!("{pending}; {cookie}");
    let step_up = browser_request(app, Method::GET, &callback, Some(&cookies)).await;
    assert_eq!(step_up.status, StatusCode::SEE_OTHER);
    assert_eq!(step_up.headers[header::LOCATION], "/account/delete");
    let rotated = response_cookie(&step_up, "__Host-stackwatch=");
    assert!(rotated != cookie);
    let revoked = browser_request(app, Method::GET, "/account", Some(cookie)).await;
    assert_eq!(revoked.status, StatusCode::SEE_OTHER);
    let ready = browser_request(app, Method::GET, "/account/delete", Some(&rotated)).await;
    assert_eq!(ready.status, StatusCode::OK);
    assert!(String::from_utf8_lossy(&ready.body).contains("Permanently delete account"));
    rotated
}

async fn fixture_sign_in(app: &HardenedRouter, provider: &FixtureProvider) -> String {
    let login = browser_request(app, Method::GET, "/login", None).await;
    assert_eq!(login.status, StatusCode::SEE_OTHER);
    let pending = response_cookie(&login, "__Host-stackwatch-login=");
    let authorize = Url::parse(login.headers[header::LOCATION].to_str().unwrap()).unwrap();
    let fields = authorize
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    *provider.accepted.lock().unwrap() = Some((
        Nonce::new(fields["nonce"].clone()),
        fields["code_challenge"].to_string(),
    ));
    let callback = format!(
        "{CALLBACK_PATH}?code={FIXTURE_CODE}&state={}",
        fields["state"]
    );
    let session = browser_request(app, Method::GET, &callback, Some(&pending)).await;
    assert_eq!(session.status, StatusCode::SEE_OTHER);
    assert_eq!(session.headers[header::LOCATION], "/stack");
    response_cookie(&session, "__Host-stackwatch=")
}

async fn exercise_session_cleanup(
    app: &HardenedRouter,
    provider: &FixtureProvider,
    admin: &PgPool,
) -> sqlx::Result<()> {
    let active = fixture_sign_in(app, provider).await;
    let second_device = fixture_sign_in(app, provider).await;
    let account = browser_request(app, Method::GET, "/account", Some(&active)).await;
    let csrf = hidden_input(&account, "csrf");
    let ended = workspace_form(
        app,
        "/account/sign-out-all",
        &active,
        FIXTURE_URL,
        format!("csrf={csrf}"),
    )
    .await;
    assert_eq!(ended.status, StatusCode::OK);
    assert_eq!(ended.headers["clear-site-data"], "\"cache\", \"storage\"");
    for cookie in [&active, &second_device] {
        let rejected = browser_request(app, Method::GET, "/account", Some(cookie)).await;
        assert_eq!(rejected.headers[header::LOCATION], "/login");
    }

    let active = fixture_sign_in(app, provider).await;
    let second_device = fixture_sign_in(app, provider).await;
    let account = browser_request(app, Method::GET, "/account", Some(&active)).await;
    let csrf = hidden_input(&account, "csrf");
    let unfresh = workspace_form(
        app,
        "/account/delete",
        &active,
        FIXTURE_URL,
        format!("confirmation=delete&csrf={csrf}"),
    )
    .await;
    assert_eq!(unfresh.headers[header::LOCATION], "/account/delete");
    let active = exercise_step_up(app, &active, provider).await;
    let confirm = browser_request(app, Method::GET, "/account/delete", Some(&active)).await;
    let csrf = hidden_input(&confirm, "csrf");
    let deleted = workspace_form(
        app,
        "/account/delete",
        &active,
        FIXTURE_URL,
        format!("confirmation=delete&csrf={csrf}"),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(deleted.headers["clear-site-data"], "\"cache\", \"storage\"");
    let html = std::str::from_utf8(&deleted.body).unwrap();
    assert!(html.contains("Your StackWatch account has been deleted"));
    let issuer = Url::parse(&provider.issuer).unwrap();
    let unenroll = issuer.join("/if/flow/test-unenrollment/").unwrap();
    assert!(html.contains(unenroll.as_str()));
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM app.app_user")
        .fetch_one(admin)
        .await?;
    assert_eq!(users, 0);
    let owned_sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions.session_owner")
        .fetch_one(admin)
        .await?;
    assert_eq!(owned_sessions, 0);
    for cookie in [&active, &second_device] {
        let rejected = browser_request(app, Method::GET, "/account", Some(cookie)).await;
        assert_eq!(rejected.headers[header::LOCATION], "/login");
    }
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires disposable PostgreSQL via DATABASE_URL"]
async fn web_router_signs_in_persists_and_revokes_a_real_session(pool: PgPool) -> sqlx::Result<()> {
    let database = web_pool(&pool).await?;
    let ai_key = crate::finding_ai::Key::from_encoded(&URL_SAFE_NO_PAD.encode([7; 32])).unwrap();
    sqlx::query("INSERT INTO catalog.package (ecosystem, package_key, name) VALUES ('npm', 'fixture-catalog', 'Fixture catalog entry')")
        .execute(&pool).await?;
    let provider = fixture_provider().await;
    let client = Oidc::new(
        &Issuer::parse(&provider.issuer).unwrap(),
        &BaseUrl::parse(FIXTURE_URL).unwrap(),
        ClientId::new(CLIENT_ID),
        ClientSecret::new(FIXTURE_SECRET),
        provider.client.http.clock.clone(),
    )
    .unwrap();
    let app = serve::app_with_login(
        public_state(),
        LoginState {
            oidc: Arc::new(client),
            attempts: LoginAttempts::new(database.clone()),
            sessions: WebSessionStore::new(database.clone()),
            base: BaseUrl::parse(FIXTURE_URL).unwrap(),
            limiter: Default::default(),
        },
        database.clone(),
        crate::web::account::DeletionConfig::new(
            "synthetic-pepper-for-the-disposable-test".into(),
            "/if/flow/test-unenrollment/".into(),
        ),
        Some(ai_key.clone()),
    );

    let anonymous = browser_request(&app, Method::GET, "/account", None).await;
    assert_eq!(anonymous.status, StatusCode::SEE_OTHER);
    assert_eq!(anonymous.headers[header::LOCATION], "/login");
    let dashboard = browser_request(&app, Method::GET, "/dashboard", None).await;
    assert_eq!(dashboard.status, StatusCode::SEE_OTHER);
    assert_eq!(dashboard.headers[header::LOCATION], "/login");
    let head = browser_request(&app, Method::HEAD, "/login", None).await;
    assert_eq!(head.status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(!head.headers.contains_key(header::SET_COOKIE));

    let beginning = browser_request(&app, Method::GET, "/login", None).await;
    assert_eq!(beginning.status, StatusCode::SEE_OTHER);
    assert_eq!(beginning.headers[header::CACHE_CONTROL], "no-store");
    let pending = response_cookie(&beginning, "__Host-stackwatch-login=");
    let authorize = Url::parse(beginning.headers[header::LOCATION].to_str().unwrap()).unwrap();
    let fields = authorize
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    *provider.accepted.lock().unwrap() = Some((
        Nonce::new(fields["nonce"].clone()),
        fields["code_challenge"].to_string(),
    ));
    let callback = format!(
        "{CALLBACK_PATH}?code={FIXTURE_CODE}&state={}",
        fields["state"]
    );
    let signed_in = browser_request(&app, Method::GET, &callback, Some(&pending)).await;
    assert_eq!(signed_in.status, StatusCode::SEE_OTHER);
    assert_eq!(signed_in.headers[header::LOCATION], "/stack");
    assert_eq!(signed_in.headers[header::REFERRER_POLICY], "no-referrer");
    let active = response_cookie(&signed_in, "__Host-stackwatch=");
    let account = browser_request(&app, Method::GET, "/account", Some(&active)).await;
    assert_eq!(account.status, StatusCode::OK);
    assert_eq!(account.headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(account.headers[header::REFERRER_POLICY], "same-origin");
    assert!(
        std::str::from_utf8(&account.body)
            .unwrap()
            .contains("You’re signed in")
    );
    sqlx::query(
        "WITH other_team AS (
             INSERT INTO app.team (name, kind) VALUES ('Another team', 'shared') RETURNING id
         )
         INSERT INTO app.stack (team_id, name) SELECT id, 'Other team stack' FROM other_team",
    )
    .execute(&pool)
    .await?;
    let empty_dashboard = browser_request(&app, Method::GET, "/dashboard", Some(&active)).await;
    assert_eq!(empty_dashboard.status, StatusCode::OK);
    assert_eq!(empty_dashboard.headers[header::CACHE_CONTROL], "no-store");
    let empty_html = std::str::from_utf8(&empty_dashboard.body).unwrap();
    assert!(empty_html.contains(r#"<a href="/dashboard" aria-current="page">Dashboard</a>"#));
    assert!(empty_html.contains("Get started with your first stack"));
    assert!(!empty_html.contains("Other team stack"));

    let second_device = fixture_sign_in(&app, &provider).await;
    exercise_workspace(&app, &active, &second_device).await;
    let dashboard = browser_request(&app, Method::GET, "/dashboard", Some(&active)).await;
    assert_eq!(dashboard.status, StatusCode::OK);
    let dashboard_html = std::str::from_utf8(&dashboard.body).unwrap();
    assert!(dashboard_html.contains("Home lab"));
    assert!(dashboard_html.contains("Saved software versions"));
    assert!(!dashboard_html.contains("Other team stack"));
    finding_explanations::exercise(&app, &active, &pool, &ai_key).await?;
    exercise_account(&app, &active, &pool).await?;
    workspace_insights::exercise(&app, &active, &pool).await?;
    let active = exercise_step_up(&app, &active, &provider).await;

    let stylesheet = format!("/static/{}", crate::assets::STYLESHEET_FILE);
    let asset = browser_request(&app, Method::GET, &stylesheet, Some(&active)).await;
    assert_eq!(asset.status, StatusCode::OK);
    assert_eq!(
        asset.headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert!(!asset.headers.contains_key(header::SET_COOKIE));

    let replayed = browser_request(&app, Method::GET, &callback, Some(&pending)).await;
    assert_eq!(replayed.status, StatusCode::BAD_REQUEST);
    let logout = browser_request(&app, Method::POST, "/logout", Some(&active)).await;
    assert_eq!(logout.status, StatusCode::OK);
    assert_eq!(logout.headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(logout.headers["clear-site-data"], "\"cache\", \"storage\"");
    let logout_page = std::str::from_utf8(&logout.body).unwrap();
    assert!(logout_page.contains("/end-session\""));
    assert!(logout_page.contains(crate::assets::LOGOUT_SCRIPT_FILE));
    assert!(!logout_page.contains("id_token_hint"));
    let revoked = browser_request(&app, Method::GET, "/account", Some(&active)).await;
    assert_eq!(revoked.status, StatusCode::SEE_OTHER);
    exercise_session_cleanup(&app, &provider, &pool).await?;
    database.close().await;
    Ok(())
}

# Rust web stack for StackWatch

Retrieved 2026-12-01. Versions, release dates and minimum supported Rust versions (MSRV) come from the crates.io API and docs.rs on that date. Research input to architecture, prepared by DIO's software solutions architect agent (an AI agent).

## >_ Summary

The proposed stack holds up on Rust 1.100.1. Every crate below is maintained, declares an MSRV at or below 1.100.1 (the highest is SQLx at 1.94.0), and the full set resolved and compiled with the pinned toolchain in a throwaway project. We recommend keeping it, with six adjustments:

1. **The static musl build needs a musl C compiler.** rustls uses aws-lc-rs by default, and its C code failed to build for `x86_64-unknown-linux-musl` on a host without one. Build in a musl-native builder image.
2. **Turn off openidconnect's default features.** They pull in reqwest 0.12 through oauth2 5.0.0, while the rest of the stack uses reqwest 0.13. Plug reqwest 0.13 in through its `AsyncHttpClient` trait instead.
3. **openidconnect 4.1.0 depends on `rsa` 0.9,** which carries RUSTSEC-2023-0071. Accepting it with a documented exception is a risk decision for Erich.
4. **Don't trust tower_governor's `SmartIpKeyExtractor` as is.** It takes the first address in `X-Forwarded-For`, which the client controls.
5. **Use htmx 2.0.11, configured for a strict Content-Security-Policy (CSP).** htmx 4 is released but still on npm's `next` tag.
6. **Run scheduled jobs on plain Tokio intervals with Postgres advisory locks** rather than a scheduler crate.

## >_ How we checked

- **Registry data:** the crates.io API for each crate (latest stable version, release date, declared `rust-version`, features and dependencies), and docs.rs for the APIs named below.
- **Resolution:** a throwaway Cargo project in `/tmp` with the recommended set and `rust-version = "1.100.1"`. `cargo generate-lockfile` locked 438 packages "to highest Rust 1.100.1 compatible versions". It had no OpenSSL and no `ring`, only aws-lc-rs.
- **Builds:** a glibc release build with a trivial axum handler, an Askama template, the session store, a reqwest client and the Prometheus recorder compiled and ran. The stripped binary was 7,934,368 bytes. The musl build is covered under the build and container section. The project was deleted afterwards.

## >_ Versions and MSRV

| Concern | Crate | Version (released) | Declared MSRV | Status |
| --- | --- | --- | --- | --- |
| HTTP framework | [axum](https://crates.io/crates/axum/0.8.9) | 0.8.9 (2026-04-14) | 1.80 | Active; the [repository](https://github.com/tokio-rs/axum) was updated 2026-11-30 |
| Async runtime | [tokio](https://crates.io/crates/tokio/1.54.1) | 1.54.1 (2026-10-21) | 1.85 | Active |
| Middleware | [tower-http](https://crates.io/crates/tower-http/0.7.1) | 0.7.1 (2026-08-31) | 1.65 | Active; 0.7 adds CSRF and body-deadline layers |
| Middleware base | [tower](https://crates.io/crates/tower/0.5.3) | 0.5.3 (2026-01-12) | 1.64.0 | Active |
| Rate limiting | [tower_governor](https://crates.io/crates/tower_governor/0.8.0) | 0.8.0 (2025-08-14) | none | Works with axum 0.8; no release in 15 months |
| Database | [sqlx](https://crates.io/crates/sqlx/0.9.1) | 0.9.1 (2026-11-18) | 1.94.0 | Active; the repository now resolves to [transact-rs/sqlx](https://github.com/transact-rs/sqlx) |
| Templates | [askama](https://crates.io/crates/askama/0.16.1) + [askama_web](https://crates.io/crates/askama_web/0.16.0) | 0.16.1 (2026-09-04) / 0.16.0 | 1.88 | Active |
| Sessions | [tower-sessions](https://crates.io/crates/tower-sessions/0.15.0) + [tower-sessions-sqlx-store](https://crates.io/crates/tower-sessions-sqlx-store/0.16.0) | 0.15.0 (2026-02-01) / 0.16.0 (2026-11-11) | none | Store 0.16 targets sqlx 0.9 |
| OIDC | [openidconnect](https://crates.io/crates/openidconnect/4.1.0) | 4.1.0 (2026-10-31) | 1.88 | Active; still uses oauth2 5.0.0 and rsa 0.9 |
| Outbound HTTP | [reqwest](https://crates.io/crates/reqwest/0.13.5) | 0.13.5 (2026-09-08) | 1.85.0 | Active; rustls with aws-lc-rs is the default TLS backend |
| TLS | [rustls](https://docs.rs/rustls/latest/rustls/) | 0.23.46 (2026-11-12) | 1.85 | Active; aws-lc-rs is the default provider |
| Logging | [tracing](https://crates.io/crates/tracing/0.1.44) + [tracing-subscriber](https://crates.io/crates/tracing-subscriber/0.3.23) | 0.1.44 / 0.3.23 | 1.65.0 | Active |
| Metrics | [metrics](https://crates.io/crates/metrics/0.25.1) + [metrics-exporter-prometheus](https://crates.io/crates/metrics-exporter-prometheus/0.19.0) | 0.25.1 (2026-12-01) / 0.19.0 (2026-11-30) | 1.85 | Active |
| Configuration | [clap](https://crates.io/crates/clap/4.6.10) with `env` | 4.6.10 (2026-11-24) | 1.85 | Active |
| YAML (compose files) | [serde-saphyr](https://crates.io/crates/serde-saphyr/2.2.0) | 2.2.0 (2026-11-18) | 1.89 | Active; [serde_yaml](https://crates.io/crates/serde_yaml) is published as `0.9.34+deprecated` |

## >_ Web and data

- **axum and tokio.** No change needed. axum 0.8.9 lists tower-http 0.6 only as an optional dependency, so tower-http 0.7.1 works alongside it.
- **tower-http 0.7.1.** It covers the hardening layers, per its [changelog](https://github.com/tower-rs/tower-http/blob/main/tower-http/CHANGELOG.md):
  - security headers and CSP: `SetResponseHeaderLayer::overriding`;
  - request timeouts: `TimeoutLayer`;
  - total body-transfer caps: the new `RequestBodyDeadlineLayer`, which stops slow-trickle clients;
  - body limits: `RequestBodyLimitLayer`;
  - request IDs and tracing.
  
  0.7.0 also added `CsrfLayer`, a Fetch-metadata and `Origin` check ported from Go 1.25 that needs no per-form tokens. It suits htmx forms.
- **Rate limiting.** tower_governor 0.8.0 builds with `default-features = false, features = ["axum"]`, which drops tonic. Its docs say the default `PeerIpKeyExtractor` needs `into_make_service_with_connect_info::<SocketAddr>`, and that `retain_recent()` must run on a timer to bound memory ([docs](https://docs.rs/tower_governor/0.8.0/tower_governor/)). Behind Pangolin the peer is the proxy, so every user would share one bucket. `SmartIpKeyExtractor` reads `x-forwarded-for`, then `x-real-ip`, then `forwarded`, and takes the **first** parseable address ([source](https://docs.rs/tower_governor/0.8.0/src/tower_governor/key_extractor.rs.html)). Clients can spoof that entry. We need a small custom `KeyExtractor` that takes the address added by the trusted proxy hop, and a per-user key for signed-in routes.
- **SQLx 0.9.1.** Use `default-features = false` with `runtime-tokio`, `tls-rustls-aws-lc-rs`, `postgres`, `macros`, `migrate`, `time`, `uuid` and `json`. The defaults include the `any` driver, which we don't need. Offline mode ([sqlx-cli](https://docs.rs/crate/sqlx-cli/0.9.1), [query macros](https://docs.rs/sqlx/0.9.1/sqlx/macro.query.html)):
  - run `cargo sqlx prepare -- --all-targets` against a dev database and commit `.sqlx/`;
  - CI runs `cargo sqlx prepare --check` and builds with `SQLX_OFFLINE=true`.
  
  Migrations live in `migrations/` as reversible pairs (`sqlx migrate add -r`). Run them as a Kubernetes Job before rollout, not at pod start, so two replicas never race.
- **Advisory locks.** `PgAdvisoryLock` exists in 0.9.1 ([docs](https://docs.rs/sqlx/0.9.1/sqlx/postgres/struct.PgAdvisoryLock.html)). It only takes session-scoped locks, and on pooled connections the unlock is deferred until the connection is used again. Take it with `try_acquire` on a dedicated connection held for the whole job.

## >_ Pages under a strict CSP

- **Templates.** Keep Askama. It compiles templates into the binary, escapes HTML by default, supports inheritance ([book](https://askama.rs/en/stable/)) and has first-party axum 0.8 support through `askama_web` (feature `axum-0.8`). Two alternatives:
  - [maud](https://crates.io/crates/maud) is weaker. Its last release was 0.27.0 on 2025-02-02, and designers can't edit its Rust-macro markup.
  - [minijinja](https://crates.io/crates/minijinja/3.1.0) 3.1.0 is healthy, but it checks templates at runtime. That trades compile-time safety for hot reload, which we don't need.
- **htmx version.** [htmx.org](https://htmx.org/) says 4.0 is released. It stays off npm's `latest` tag until 2027, so the 2.x line isn't upgraded by accident, and its announcement says 2.x will be supported indefinitely ([announcement](https://four.htmx.org/announcements/2026-08-28-htmx-4.0.0-is-released)). [npm](https://www.npmjs.com/package/htmx.org) shows `latest` 2.0.11 and `next` 4.0.2. Version 4 changes attribute inheritance, event names and history caching. Serve a vendored `htmx.min.js` from our own origin. 2.0.11 measured 16,826 bytes gzipped.
- **htmx under a strict CSP.** Set this config in a `<meta name="htmx-config">` tag, which is JSON and not script ([docs](https://htmx.org/docs/#security)):
  - `allowEval: false`. It disables `hx-on:*`, event filters and `js:` values; in the 2.0.11 [source](https://unpkg.com/htmx.org@2.0.11/dist/htmx.js) `hx-on` runs through `new Function`. Write behaviour in our own `app.js` with htmx events.
  - `includeIndicatorStyles: false`. Otherwise htmx injects a `<style>` element, which `style-src 'self'` blocks, so ship the indicator CSS in the Dautel stylesheet.
  - `allowScriptTags: false`.
  - `historyCacheSize: 0`. The default is 10 page snapshots kept in `localStorage`, and 2.0.11 skips the cache when the value is 0 or less ([source](https://unpkg.com/htmx.org@2.0.11/dist/htmx.js)). Signed-in pages must not stay on the device.
  - Keep `selfRequestsOnly: true`.
- **Proposed header:** `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self' https://login.stackwatch.dautel.io`.
  - `object-src 'none'` is set explicitly, as [OWASP ASVS](https://owasp.org/www-project-application-security-verification-standard/) requirement 3.4.3 names it, even though `default-src 'none'` already covers it.
  - `form-action` must name the Authentik origin. Chrome blocks redirects after a form submission that `form-action` doesn't allow ([MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/form-action)), and logout is a POST that redirects to Authentik.
  - No nonces are needed, so pages stay cacheable.

## >_ Sign-in and sessions

- **Flow.** The authorization code flow with PKCE is supported through `PkceCodeChallenge::new_random_sha256()`. ID tokens are checked with `IdTokenVerifier` plus a nonce, and the `at_hash` can be checked with `AccessTokenHash::from_token` ([docs](https://docs.rs/openidconnect/4.1.0/openidconnect/)). Store the PKCE verifier, `state` and `nonce` in the pre-login session.
- **HTTP client.** The default features pull in reqwest 0.12 through oauth2 5.0.0. Set `default-features = false` and pass a closure over our reqwest 0.13 client; `AsyncHttpClient` is implemented for `Fn(HttpRequest) -> Future`. The docs say to disable redirects on that client, which also helps against server-side request forgery (SSRF). With this setup our resolution had no reqwest 0.12.
- **JWKS caching and rotation.** The crate's docs describe no caching or refresh: keys come from `discover_async`. Cache the provider metadata in memory, refresh it on a timer (for example hourly), and re-run discovery once when a token's `kid` is unknown before rejecting it.
- **Authentik signing keys.** Its [OAuth2 provider docs](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/) say that with no signing key selected, tokens are HS256-signed with the client secret and no JWKS is published. Select an asymmetric signing key and allow only that algorithm.
- **Logout.** openidconnect has `ProviderMetadataWithLogout`, `LogoutRequest` and `PostLogoutRedirectUrl`, and Authentik serves `/application/o/<slug>/end-session/`. Flow: POST `/logout` (CSRF-checked) → delete the session → 303 to the end-session URL with `id_token_hint` and `post_logout_redirect_uri`. Keep the ID token in the session for the hint.
- **Sessions.** `tower-sessions` 0.15.0 with `default-features = false`, plus `PostgresStore` from the 0.16.0 store, which provides `migrate()`, `with_schema_name` and `ExpiredDeletion` for cleanup. Cookie settings: `__Host-` prefix, `Secure`, `HttpOnly` and `SameSite=Lax`; Lax still sends the cookie on the top-level redirect back from Authentik. Rotate the ID at sign-in with [`Session::cycle_id`](https://docs.rs/tower-sessions/0.15.0/tower_sessions/struct.Session.html). TLS ends at Pangolin, so set `Secure` from configuration, never from the request scheme.

## >_ Outbound calls and background jobs

- **reqwest 0.13.5.** `default-tls` now means `rustls`, which enables aws-lc-rs and `rustls-platform-verifier` ([features](https://crates.io/crates/reqwest/0.13.5)). On Linux that verifier reads the system CA store, so the runtime image must ship CA certificates; `scratch` doesn't.
  - Use one shared client with connect and total timeouts, `redirect::Policy::none()` and a `User-Agent` naming StackWatch.
  - Use conditional GETs (ETag or Last-Modified) for the CISA KEV and endoflife.date pulls.
- **Claude and GitHub APIs for the Agents page.** Anthropic publishes official client SDKs for Python, TypeScript, C#, Go, Java, PHP and Ruby, not Rust ([SDK list](https://platform.claude.com/docs/en/cli-sdks-libraries/overview)). Call the Messages API at `https://api.anthropic.com/v1/messages` over reqwest with the `x-api-key` and `anthropic-version` headers. Call GitHub's REST API the same way. Both keys are SOPS-managed secrets, used only on admin routes.
- **Scheduling.** Use plain `tokio::time::interval` loops. Each tick:
  1. takes `PgAdvisoryLock::try_acquire` for its job name;
  2. records the run in a `job_runs` table (start time, end time, outcome, ETag);
  3. releases the lock.
  
  This survives rolling updates, where two pods briefly overlap. Alternatives:
  - [tokio-cron-scheduler](https://crates.io/crates/tokio-cron-scheduler/0.15.1) 0.15.1 (2025-10-28) adds cron syntax, but its Postgres store features pull in native-tls or OpenSSL.
  - [apalis](https://crates.io/crates/apalis/1.3.0) 1.3.0 with [apalis-postgres](https://crates.io/crates/apalis-postgres/1.2.0) 1.2.0 is a full job queue with retries. Revisit it if alert delivery needs per-message retries.

## >_ Operations

- **Configuration:** twelve-factor environment variables parsed into one typed struct with clap's `derive` and `env` features, which also gives `--help` and validation. Secrets arrive as Kubernetes Secrets decrypted by SOPS. We passed on two crates. [figment](https://crates.io/crates/figment) last released on 2024-05-17 and [envy](https://crates.io/crates/envy) on 2021-01-04.
- **Logs:** `tracing` with JSON output to stdout, request IDs from tower-http, and no tokens, cookies or email addresses in fields.
- **Metrics:** worthwhile, because Prometheus and Grafana are already in the DIO stack. Use `metrics` 0.25.1 with `metrics-exporter-prometheus` 0.19.0 and `default-features = false`. That drops its own hyper listener and push gateway; render `/metrics` from an axum route on an internal-only port. [axum-prometheus](https://crates.io/crates/axum-prometheus/0.10.1) 0.10.1 still requires `metrics ^0.24.6`, so skip it rather than run two `metrics` versions.
- **Health checks:** `/healthz` (process up) and `/readyz` (database reachable, migrations at the expected version).

## >_ Build and container

- **musl build.** We confirmed the static build needs a musl C toolchain:
  - With no musl compiler on the host, the musl release build stopped in `aws-lc-sys` with "failed to find tool `x86_64-linux-musl-gcc`".
  - Forcing the host `clang` compiled but failed to link on glibc-only symbols (`__isoc23_sscanf`). The binary would have been broken.
  
  aws-lc-rs itself needs only a C compiler for non-FIPS builds, and no CMake or Go ([requirements](https://aws.github.io/aws-lc-rs/requirements/linux.html)). `ring` is also C, so switching provider doesn't avoid this. Build in [`rust:1.100.1-alpine`](https://hub.docker.com/_/rust) (musl-native; add `musl-dev`) or with a musl cross toolchain, pinned by digest. We didn't pull or run an image for this research.
- **rustls provider.** Keep one: aws-lc-rs, the default for rustls, reqwest and our SQLx feature. Install it once at startup with `rustls::crypto::aws_lc_rs::default_provider().install_default()`, as the [rustls docs](https://docs.rs/rustls/latest/rustls/) describe, so selection is never implicit.
- **Image sizes** (measured 2026-12-01 from registry manifests: sum of compressed layers, linux/amd64):

| Base image | Compressed size | Notes |
| --- | --- | --- |
| `gcr.io/distroless/static-debian13:nonroot` | 860,478 bytes | CA certificates, tzdata, `/tmp`, no libc ([distroless](https://github.com/GoogleContainerTools/distroless/blob/main/base/README.md)); nonroot tag |
| `gcr.io/distroless/static-debian12:nonroot` | 715,727 bytes | Previous Debian base |
| `cgr.dev/chainguard/static:latest` | 459,642 bytes | Nonroot UID 65532; specific tags are "contact us" ([Chainguard](https://images.chainguard.dev/directory/image/static/overview)) |
| `scratch` | 0 | No CA store, no user, no `/tmp`; we would have to add all three |
| `rust:1.100.1-alpine` (builder only) | 354,154,681 bytes | Never shipped |

Our probe binary was 7.9 MB (glibc, stripped, thin LTO). Estimate: the real binary will be larger, so expect a runtime image in the low tens of MB. We'll measure it in CI. Run with a read-only root filesystem, UID 65532, all capabilities dropped and no service-account token.

## >_ Alternatives considered

| Option | What it offers | Why not now |
| --- | --- | --- |
| [Leptos](https://crates.io/crates/leptos/0.8.23) 0.8.23 | Rust components with server rendering and WebAssembly hydration | A second build target and toolchain (wasm32, cargo-leptos). Running WebAssembly needs `'wasm-unsafe-eval'` in `script-src` ([MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/script-src)), which weakens the strict CSP. Too much for forms and tables. |
| [Loco](https://crates.io/crates/loco-rs/1.4.0) 1.4.0 | Rails-like scaffolding, jobs, mailers, auth | Requires Rust 1.94 and still depends on tower-http 0.6 and axum-extra 0.10. Uses Tera and SeaORM, which adds an ORM and a second template engine. More framework than one small app needs. |
| maud or minijinja | Covered under pages | Askama is stronger for this project |

## >_ Architecture

```text
 Browser: HTML + htmx 2.0.11, PWA manifest and service worker
     |  HTTPS
     v
 Pangolin reverse proxy: TLS termination, adds X-Forwarded-For
     |  tunnel into the cluster
     v
 k3s (GitOps-managed) ----------------------------------------------------------
 |  StackWatch pod: one static musl binary, nonroot, read-only root filesystem  |
 |    axum router                                                               |
 |      pages: Askama templates and htmx partials (CSRF layer, strict CSP)      |
 |      auth: openidconnect (code + PKCE), tower-sessions                       |
 |      Agents page: admin only                                                 |
 |      /healthz  /readyz  /metrics (internal port)                             |
 |    workers: Tokio intervals, one advisory lock per job                       |
 |        |  SQLx (rustls)                                                      |
 |        v                                                                     |
 |  PostgreSQL: users, teams, stacks, components, advisories, alerts,           |
 |              sessions, job_runs                                              |
 -------------------------------------------------------------------------------
     |  outbound HTTPS from one reqwest client (rustls, no redirects, timeouts)
     +--> StackWatch's own Authentik (proposed login.stackwatch.dautel.io, see 04-identity-setup.md):
     |      discovery, token, JWKS, end-session (the browser is also redirected here)
     +--> CISA KEV feed      +--> OSV.dev API      +--> endoflife.date API
     +--> MDN HTTP Observatory API
     +--> Claude Messages API, GitHub REST API (Agents page only)
```

## >_ Recommended crates

```toml
axum = { version = "0.8.9", features = ["macros"] }
tokio = { version = "1.54.1", features = ["rt-multi-thread", "macros", "signal", "time"] }
tower = "0.5.3"
tower-http = { version = "0.7.1", features = ["set-header", "timeout", "limit", "trace", "request-id", "fs", "compression-gzip", "catch-panic", "csrf"] }
tower_governor = { version = "0.8.0", default-features = false, features = ["axum"] }
sqlx = { version = "0.9.1", default-features = false, features = ["runtime-tokio", "tls-rustls-aws-lc-rs", "postgres", "macros", "migrate", "time", "uuid", "json"] }
askama = "0.16.1"
askama_web = { version = "0.16.0", features = ["axum-0.8"] }
tower-sessions = { version = "0.15.0", default-features = false, features = ["axum-core"] }
tower-sessions-sqlx-store = { version = "0.16.0", features = ["postgres"] }
openidconnect = { version = "4.1.0", default-features = false }
reqwest = { version = "0.13.5", default-features = false, features = ["rustls", "json", "gzip", "http2"] }
rustls = "0.23.46"
tracing = "0.1.44"
tracing-subscriber = { version = "0.3.23", features = ["env-filter", "json"] }
metrics = "0.25.1"
metrics-exporter-prometheus = { version = "0.19.0", default-features = false }
clap = { version = "4.6.10", features = ["derive", "env"] }
serde = { version = "1.0.229", features = ["derive"] }
serde_json = "1.0.154"
serde-saphyr = "2.2.0"
time = "0.3.55"
uuid = { version = "1.29.3", features = ["v7", "serde"] }
url = "2.5.9"
thiserror = "2.0.21"
anyhow = "1.0.105"
```

Tooling: `sqlx-cli` 0.9.1, installed with `--no-default-features --features rustls,postgres`. Our probe compiled this set except `clap` and tower-http's `csrf` feature. crates.io lists both the `csrf` feature on tower-http 0.7.1 and the `env` and `derive` features on clap 4.6.10, but the first real build should confirm them.

## >_ Main risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| The musl build needs a C cross toolchain (verified) | The CI build fails, or a glibc-tainted binary slips through | Build in a musl-native builder pinned by digest; a CI step asserts the binary is static |
| openidconnect pulls `rsa` 0.9.10, flagged by [RUSTSEC-2023-0071](https://rustsec.org/advisories/RUSTSEC-2023-0071.html) (patched in [0.10.0](https://crates.io/crates/rsa/0.10.0), released 2026-11-08) | `cargo audit` and `cargo deny` fail. The advisory describes private-key timing leaks; StackWatch only verifies signatures with public keys. | A dated exception in `deny.toml`, pending Erich's approval; upgrade when openidconnect moves to rsa 0.10 |
| Spoofed `X-Forwarded-For` | Rate limits evaded, or all users share one bucket | A custom key extractor that trusts only Pangolin's hop, plus per-user keys |
| JWKS not refreshed | Sign-in breaks when Authentik rotates keys | Timed rediscovery, plus one retry on an unknown `kid` |
| Authentik provider left without a signing key | HS256 tokens and no JWKS | Configure an asymmetric key; allow one algorithm |
| Duplicate jobs during rolling updates | Double alerts, wasted upstream calls | Advisory locks on a dedicated connection; idempotent alert keys |
| Quiet dependencies (tower_governor's last release was 2025-08-14) | Stuck on an old tower or axum later | Keep it behind our own layer; `governor` 0.10.4 directly is the fallback |
| Ecosystem churn (axum 0.9, htmx 4, two `metrics` lines) | Forced upgrades in the middle of the build | Pin exact versions in `Cargo.lock`; Renovate or Dependabot PRs; avoid crates that lag (Loco, axum-prometheus) |
| Rust is new to DIO | Slower reviews and incident response | Plain module layout; CI gates (`fmt`, `clippy -D warnings`, tests, `sqlx prepare --check`, `cargo deny`); a runbook |
| SHA-256 object IDs | CI checkout and GitOps tools may not support them | Not verified here; for the hosting research to confirm |

## >_ Decisions for Erich

1. **Accept RUSTSEC-2023-0071 as a documented exception** (a security risk decision).
   - **Options:** (a) accept it, with a review date of 2027-03-01; (b) replace openidconnect with hand-rolled OIDC on `jsonwebtoken` 12.0.0; (c) wait for an upstream release.
   - **Recommendation:** (a). The vulnerable code path signs or decrypts with private keys, and we never do. Hand-rolled OIDC is the larger risk.
2. **htmx version.**
   - **Options:** 2.0.11 (npm `latest`, supported indefinitely) or 4.0.2 (npm `next`).
   - **Recommendation:** 2.0.11 now. Revisit when 4.x becomes `latest` in 2027.
3. **Runtime base image.**
   - **Options:** distroless `static-debian13:nonroot`, Chainguard `static`, or `scratch`.
   - **Recommendation:** distroless `static-debian13:nonroot`, pinned by digest. It needs no account, ships CA certificates and tzdata, and costs about 0.86 MB.
4. **Builder approach.**
   - **Options:** the Alpine Rust image, or a musl cross toolchain on a glibc runner.
   - **Recommendation:** the Alpine image, because it is the least moving parts.

## >_ Open questions

- Does Pangolin overwrite or append `X-Forwarded-For`, and which hop should the app trust? (hosting research)
- Which signing algorithm will the Authentik provider use, and does its end-session endpoint honour `post_logout_redirect_uri` for this application? To be verified on the instance.
- Will StackWatch run more than one replica? That decides whether the in-memory rate limiter needs a shared store.
- Which PostgreSQL version and operator will hosting choose? SQLx 0.9 and the session store need nothing special, but migrations run as a Job.
- Which Claude and GitHub calls does the Agents page make, and with what token scopes? (agent console research)
- **Answered:** the npm semver crate for `package.json` ranges. [02-matching-and-data-model.md](02-matching-and-data-model.md) picks [`nodejs-semver`](https://crates.io/crates/nodejs-semver) 8.0.0. Add it to the crate list at step 3.

# Testing and CI strategy

Retrieved 2026-12-01. Author: Felix (`dio-qa-test-automation-engineer`, AI agent). Task card STACKWATCH-P09-R10-testing. Feeds architecture (P09 step 3) and testing (step 12).

Every fact links to its source. "Verified" means we read it in docs, source or a public API response today. "Unverified" means we found no source, so the smoke workflow in section 6 must prove it. Crate and action versions are the latest stable at retrieval; re-check when the lockfile is cut.

## >_ Summary

- Test the pyramid from the bottom: pure unit tests, `#[sqlx::test]` against real PostgreSQL, Axum router tests in-process, then a thin Playwright layer against a real server and a mock OIDC provider.
- CI never calls a live service. Every outbound client (CISA, OSV, endoflife.date, Observatory, Claude, GitHub) takes a base URL, so tests point it at wiremock.
- Our repository reports `sha256` as its hash algorithm ([REST docs](https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#get-the-hash-algorithm-for-a-repository); we called the endpoint anonymously today). `actions/checkout` and CodeQL now document SHA-256 fixes. Dependabot, attestations, BuildKit git contexts and dependency review are unproven. Prove them with one smoke run before building the full pipeline.
- Gate merges on one always-running aggregate job, with every action pinned by full commit SHA and `permissions: {}` at the top of each workflow.

## >_ 1. Unit and integration tests

Current versions: [axum 0.8.9](https://crates.io/crates/axum), [sqlx 0.9.1](https://crates.io/crates/sqlx), [tokio 1.54.1](https://crates.io/crates/tokio), [tower 0.5.3](https://crates.io/crates/tower), [axum-test 21.1.0](https://crates.io/crates/axum-test), [cargo-nextest 0.9.152](https://crates.io/crates/cargo-nextest), [askama 0.16.1](https://crates.io/crates/askama).

| Layer | Tool | How |
| --- | --- | --- |
| Unit | built-in `#[test]`, nextest runner | Pure functions: version-range matching, KEV/OSV/EOL parsing, alert dedupe, header grading, template rendering. No I/O. |
| Database | `#[sqlx::test]` | Each test gets a fresh database, migrations and `fixtures(...)` applied, passing databases dropped, failed ones kept for debugging. It needs `DATABASE_URL` as a superuser and the `macros` and `migrate` features ([docs](https://docs.rs/sqlx/0.9.1/sqlx/attr.test.html)). |
| HTTP | `tower::ServiceExt::oneshot` | `Router` is a `tower::Service`, so tests call it with no socket and read the body with `http_body_util::BodyExt::collect` ([axum example](https://raw.githubusercontent.com/tokio-rs/axum/main/examples/testing/src/main.rs)). |
| HTTP, stateful | axum-test `TestServer` | Request builders and a real-transport option ([docs](https://docs.rs/axum-test/21.1.0/axum_test/)). The page does not describe cookie handling, so confirm session cookies persist before relying on it for two-user tests. |

**PostgreSQL in CI.** Use a service container on the runner, mapped to `5432:5432` with `pg_isready` health options ([GitHub docs](https://docs.github.com/en/actions/using-containerized-services/creating-postgresql-service-containers)). The runner image also ships PostgreSQL 16.16, disabled by default ([image readme](https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md)), but a container lets us match the production major version. Testcontainers ([0.28.0](https://docs.rs/testcontainers/0.28.0/testcontainers/), Postgres via the community [testcontainers-modules 0.15.0](https://crates.io/crates/testcontainers-modules), last released February 2026) stays optional for local runs. We have not checked that those two versions resolve together. The service container is the CI path.

**Requirements for architecture (step 3).**
- Build the app in one function, `fn app(state: AppState) -> Router`, so tests and `main` share it.
- Inject the clock, the HTTP client base URLs, the OIDC issuer URL and the Anthropic and GitHub credentials through config, never constants.
- Put authorization in one layer, so one test matrix covers every route for anonymous, user A, user B and admin.
- Run `cargo test` and `cargo build` with `--locked` ([Cargo book](https://doc.rust-lang.org/cargo/commands/cargo-build.html)).

**htmx at HTTP level.** Send `HX-Request: true` and assert the response is a fragment, not a full page. Assert `HX-Redirect` and `HX-Trigger` response headers where used ([htmx reference](https://htmx.org/reference/)).

## >_ 2. Mocking external APIs

[wiremock 0.6.5](https://docs.rs/wiremock/0.6.5/wiremock/) starts a server per test on a random port, matches with `Mock::given`, answers unmatched requests with 404, and checks `expect(n)` when the server drops. Create one `MockServer` per test, never shared. The crate's last release was August 2025, so watch for staleness.

| Source | Fixture rule |
| --- | --- |
| CISA KEV | Trimmed copies of the [JSON feed](https://www.cisa.gov/known-exploited-vulnerabilities-catalog). CISA publishes a JSON Schema beside it; validate every fixture against it in a unit test. |
| OSV.dev | `POST /v1/query`, `/v1/querybatch`, `GET /v1/vulns/{id}` ([API](https://google.github.io/osv.dev/api/)); validate against its OpenAPI file. |
| endoflife.date | [API v1](https://endoflife.date/docs/api/v1/) (Swagger only; we could not read the schema text). Save real responses as fixtures. |
| MDN Observatory | v2 `POST /api/v2/scan?host=`, one scan per host per cooldown, then cached ([MDN FAQ](https://developer.mozilla.org/en-US/observatory/docs/faq)). Mock the cooldown and error replies. |
| Claude, GitHub | Hand-written fixtures. Assert the request (model, headers, no secrets in logs), never the model's wording. CI holds no real key. |

Fixtures are plain files under `tests/fixtures/<source>/`, with the retrieval date in a sibling `README`. wiremock does not record, so we capture by hand.

**Drift watch.** A scheduled workflow, not a required check, fetches each live source once a day and runs the same parser tests. It catches upstream schema changes without making pull requests depend on third parties. Observatory scans stay out of it; one weekly scan of our own site is enough.

## >_ 3. End-to-end tests with Playwright

[Playwright 1.65.1](https://playwright.dev/docs/intro) (Node 20 or newer, [npm](https://registry.npmjs.org/@playwright/test/latest)) in `e2e/`. Its `webServer` option starts the app, waits for a URL, and takes `env`, a `timeout` and `reuseExistingServer: !process.env.CI` ([docs](https://playwright.dev/docs/test-webserver)). In CI start the prebuilt release binary, not `cargo run`. Install browsers with `npx playwright install --with-deps chromium` ([CI guide](https://playwright.dev/docs/ci-intro)).

**Mock OIDC provider.** Run [navikt/mock-oauth2-server 7.0.2](https://github.com/navikt/mock-oauth2-server) as a service container (`ghcr.io/navikt/mock-oauth2-server`, port 8080, `GET /isalive`, pinned by digest). It supports authorization code with PKCE, discovery under `/{issuerId}/.well-known/openid-configuration`, and an interactive login form that posts a `username`, so each test picks its user ([README](https://github.com/navikt/mock-oauth2-server/blob/master/README.md)). The alternative, [oauth2-mock-server 9.3.0](https://www.npmjs.com/package/oauth2-mock-server) (Node 22.12 or newer), auto-approves `/authorize` and documents no per-login user choice ([README](https://raw.githubusercontent.com/axa-group/oauth2-mock-server/master/README.md)), so multi-user tests are harder. The app uses the [openidconnect 4.1.0](https://docs.rs/openidconnect/latest/openidconnect/) flow with PKCE and nonce checks, pointed at the mock through config. There is no test-only login route and no auth bypass in any build.

**Flows to cover.**
1. Sign-in and sign-out through the mock, for all three provider buttons (the mock stands in for each upstream).
2. Add, edit and remove a software item; the alert list updates with fixture data.
3. Multi-user isolation: two browser contexts, each signed in as a different user ([auth guide](https://playwright.dev/docs/auth)). User B requests user A's stack by URL and ID and gets 404, and A's items never appear in B's lists, exports or alert counts.
4. Admin-only Agents page: a non-admin gets 403, an admin reaches it, and the page calls only mock Claude and GitHub servers.
5. htmx: partial swaps, error responses (`htmx:responseError`), and history and back-button behaviour. Use web-first `expect` assertions that retry. Do not sleep.
6. PWA: manifest is served and linked; the page loads offline from the service worker's cache once that is designed.
7. Header check on our own responses (CSP, HSTS, framing, content type) at HTTP level.

Use a `setup` project that signs in once per user and saves `storageState` under `playwright/.auth/` (gitignored). Use per-worker accounts for tests that change server state ([auth guide](https://playwright.dev/docs/auth)). Keep one E2E test per user journey; the lower layers cover the permutations. Keep the multi-user isolation checks at database and HTTP level too.

## >_ 4. Accessibility and theme contrast

[@axe-core/playwright 4.14.1](https://registry.npmjs.org/@axe-core/playwright/latest) with `AxeBuilder.withTags(['wcag2a','wcag2aa','wcag21a','wcag21aa'])`, shared through a fixture ([Playwright guide](https://playwright.dev/docs/accessibility-testing)). The guide warns that automation finds only some problems.

- **Pages times themes.** Scan each public and signed-in page under all five themes by setting `data-theme` to `mocha`, `macchiato`, `frappe`, `latte` or `dautel` on the root element ([BRAND.md](https://github.com/gen-skeptic/dautel_brand/blob/main/Dautel_style/BRAND.md)).
- **States.** axe scans the current state only. Hover, focus, open menus, error messages and htmx-swapped fragments need explicit setup before `analyze()`.
- **Why axe alone is not enough for contrast.** The [color-contrast rule](https://dequeuniversity.com/rules/axe/4.10/color-contrast) does not report text on background images, and has trouble with gradients, pseudo-element backgrounds, overlap and off-screen elements. Add a unit test that reads the role tokens per theme from `dautel.css`, computes the [WCAG ratio](https://www.w3.org/WAI/WCAG21/Understanding/contrast-minimum.html) (4.5:1 normal text, 3:1 large text) for every text-on-surface pair, and checks the focus ring and UI borders against [non-text contrast](https://www.w3.org/WAI/WCAG21/Understanding/non-text-contrast.html). It fails the build when a theme token changes.
- **Keyboard paths.** Tab through sign-in, add item, delete with confirmation, the theme switcher and the Agents form. Assert focus order, a visible focus ring, and no keyboard trap. Assert that `prefers-reduced-motion` turns off animation.
- **Manual pass** before first release: screen reader on three flows, 200 percent zoom, and the Latte theme in bright light. Record results in the release test report.

## >_ 5. Supply-chain and quality gates

| Gate | Command or action | Source |
| --- | --- | --- |
| Format | `cargo fmt --all --check` | rustfmt is in `rust-toolchain.toml` |
| Lint | `CARGO_BUILD_WARNINGS=deny cargo clippy --locked --all-targets` (Cargo 1.97 or newer; the older `-- -Dwarnings` invalidates caches) | [Clippy usage](https://doc.rust-lang.org/clippy/usage.html) |
| Dependencies | `cargo deny check` runs advisories, bans, licenses, sources. [cargo-deny 0.22.2](https://crates.io/crates/cargo-deny), action [v2.1.5](https://github.com/EmbarkStudios/cargo-deny-action) | [checks](https://embarkstudios.github.io/cargo-deny/checks/index.html) |
| Advisories on a clock | The same `cargo deny check advisories` on a daily schedule, since new advisories appear without code changes. [cargo-audit 0.23.0](https://crates.io/crates/cargo-audit) is an optional second opinion. | [crates.io](https://crates.io/crates/cargo-audit) |
| SQLx offline | `cargo sqlx prepare --check --workspace` fails when `.sqlx/` is stale; build and test jobs set `SQLX_OFFLINE=true`. A `DATABASE_URL` overrides offline mode, so set it only in the jobs that need it. | [sqlx-cli](https://github.com/launchbadge/sqlx/blob/main/sqlx-cli/README.md) |
| Workflow lint | [zizmor 1.33.1](https://github.com/zizmorcore/zizmor-action) flags unpinned actions, excessive permissions, persisted credentials, template injection and dangerous triggers | [audits](https://docs.zizmor.sh/audits/) |
| Static analysis | CodeQL for `rust` and `actions`, which both support the languages and need `rustup` and `cargo` for Rust ([supported](https://codeql.github.com/docs/codeql-overview/supported-languages-and-frameworks/), [identifiers](https://docs.github.com/en/code-security/code-scanning/creating-an-advanced-setup-for-code-scanning/customizing-your-advanced-setup-for-code-scanning)) | section 6 |

Install tools with `taiki-e/install-action`, which checks SHA-256 checksums and attestations, and has manifests for cargo-deny, nextest, cargo-audit, zizmor and llvm-cov but not sqlx-cli ([README](https://github.com/taiki-e/install-action)). Install sqlx-cli with `cargo install --locked`, pinned to the `sqlx` crate version. Pin install-action by version tag or full commit hash, never by the moving `@<tool_name>` tag hash.

## >_ 6. GitHub Actions on a SHA-256 repository

**What is verified.**

| Component | Finding | Status |
| --- | --- | --- |
| GitHub platform | Public REST endpoint `GET /repos/{owner}/{repo}/hash-algorithm` returns `sha1` or `sha256` ([docs](https://docs.github.com/en/rest/repos/repos?apiVersion=2022-11-28#get-the-hash-algorithm-for-a-repository)); our repo answers `sha256`. We found no GitHub changelog or docs page announcing SHA-256 repository creation, and a [community thread](https://github.com/orgs/community/discussions/154056) reports pushes failing as of early 2026. Treat platform support as undocumented. | Endpoint verified; wider support unverified |
| Runner git | Ubuntu 24.04 image carries Git 2.56.1 ([readme](https://github.com/actions/runner-images/blob/main/images/ubuntu/Ubuntu2404-Readme.md)). SHA-256 arrived in [Git 2.29](https://github.blog/open-source/git/git-2-29-released/) and left experimental status in [2.42](https://devclass.com/2023/08/22/git-2-42-released-sha-256-repositories-no-longer-an-experimental-curiosity/). | Verified |
| `actions/checkout` | Before the fix, `git init` made a SHA-1 repo and fetch failed ([#1843](https://github.com/actions/checkout/issues/1843), still open). [PR #2439](https://github.com/actions/checkout/pull/2439) merged 2026-06-01: it infers the format from a 40 or 64 hex SHA, else calls the hash-algorithm endpoint, and falls back to SHA-1 if undetermined. It shipped in [v6.0.3](https://github.com/actions/checkout/releases/tag/v6.0.3); the commit is an ancestor of v7.0.1 (GitHub compare API: ahead 22, behind 0). v7.0.1 runs on node24 and needs Node 24 or newer. | Verified in source; run still needed |
| CodeQL | Hard-coded 40-char assumptions fixed by [PR #3893](https://github.com/github/codeql-action/pull/3893), released in [v4.36.0, 22 May 2026](https://github.com/github/codeql-action/blob/main/CHANGELOG.md). Use v4.36.0 or newer. | Verified in changelog; SARIF upload still unproven |
| `dtolnay/rust-toolchain` | [action.yml](https://github.com/dtolnay/rust-toolchain/blob/master/action.yml) runs shell and date arithmetic; we found no git calls. It publishes no versioned releases we can pin cleanly. Prefer `rustup` directly: the runner has rustup 1.29.3, and automatic install from `rust-toolchain.toml` was restored in [1.28.1](https://github.com/rust-lang/rustup/blob/master/CHANGELOG.md). Rust 1.100.0 is preinstalled, so 1.100.1 will download. | Verified by reading source |
| `Swatinem/rust-cache` | Keys come from hashing lockfile and manifest contents with `crypto`, and cache paths are under `CARGO_HOME` ([config.ts](https://github.com/Swatinem/rust-cache/blob/master/src/config.ts)). We found no read of our repository's git objects. | Verified by reading source |
| `docker/build-push-action` | Its default context is a Git context fetched by BuildKit ([README](https://github.com/docker/build-push-action/blob/master/README.md)). BuildKit's SHA-256 commit-ID PR [#5471](https://github.com/moby/buildkit/pull/5471) was closed as a draft. Set `context: .` after checkout and never use the default. | Verified; path context still to run |
| `docker/metadata-action` | `type=sha` is the first 7 characters of `context.sha` by default, and the revision label uses the full value ([source](https://github.com/docker/metadata-action/blob/master/src/meta.ts)). Its default workflow context reads the commit date through the API ([context.ts](https://github.com/docker/metadata-action/blob/master/src/context.ts)). We found no SHA-256 issue. | Unverified with a 64-char SHA |
| `actions/attest` (and `attest-build-provenance`, now a wrapper) | The library writes `gitCommit: claims.sha` from the OIDC token ([provenance.ts](https://github.com/actions/toolkit/blob/main/packages/attest/src/provenance.ts)). Public repositories use public Sigstore ([README](https://github.com/actions/attest-build-provenance/blob/main/README.md)). We found no issue about 64-char commit IDs. | Unverified |
| Dependabot | We found no SHA-256 issue or doc in [dependabot-core](https://github.com/dependabot/dependabot-core/issues?q=sha256+repository). GitHub Actions and Cargo ecosystems are supported ([docs](https://docs.github.com/en/code-security/dependabot/ecosystems-supported-by-dependabot/supported-ecosystems-and-repositories)). | Unverified |
| `dependency-review-action`, `upload-artifact`, `cache`, `login-action`, `setup-buildx-action` | No issue found. They do not read repository git objects as far as we saw. | Unverified; low risk |
| Rust crates in our build | libgit2 ships SHA-256 only behind an experimental build flag ([v1.6.0](https://www.github.com/libgit2/libgit2/discussions/6504), [v1.7.0](https://github.com/libgit2/libgit2/discussions/6595)). Any `build.rs` that uses the `git2` crate on our repo may fail. Use `GITHUB_SHA` or the `git` command. | Verified; check at lockfile |

**Smoke test.** One throwaway branch, one workflow, one `dependabot.yml`. It records the object format and builds a path-context image with no push (`image` job, read-only token). A separate `publish` job, manual dispatch only, pushes the image to GHCR and attests it. We have not created or run it; DevOps and Erich decide when. Versions below were resolved to full SHAs on 2026-12-01 from each action's own repository; re-resolve on the day.

```yaml
name: sha256-smoke
on:
  pull_request:
  workflow_dispatch:
  push:
    branches: [ci/sha256-smoke]
permissions: {}
concurrency:
  group: sha256-smoke-${{ github.ref }}
  cancel-in-progress: true
jobs:
  checkout-rust:
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - name: Object format and ID length
        run: |
          git --version
          test "$(git rev-parse --show-object-format)" = sha256
          test "${#GITHUB_SHA}" -eq 64
          test "$(git rev-parse HEAD | tr -d '\n' | wc -c)" -eq 64
      - name: Pinned toolchain from rust-toolchain.toml
        run: rustc --version | grep -F "rustc 1.100.1"
      - name: Throwaway crate for cache test
        run: cargo init --name smoke smoke-crate && cargo generate-lockfile --manifest-path smoke-crate/Cargo.toml
      - uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3
        with:
          workspaces: smoke-crate
      - run: cargo build --locked --manifest-path smoke-crate/Cargo.toml
  image:
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - run: printf 'FROM scratch\nLABEL smoke=1\n' > Dockerfile.smoke
      - uses: docker/setup-buildx-action@f87e5991a6d7451dcb8d9637bfbc97413f497069 # v4.4.1
      - id: meta
        uses: docker/metadata-action@dc802804100637a589fabce1cb79ff13a1411302 # v6.2.0
        with:
          images: ghcr.io/gen-skeptic/stackwatch-smoke
          tags: |
            type=sha
            type=sha,format=long
      - uses: docker/build-push-action@c3c9e263c25d99ce0380d002d59b67737d91b0dc # v7.4.0
        with:
          context: .
          file: Dockerfile.smoke
          push: false
          tags: ${{ steps.meta.outputs.tags }}
          labels: ${{ steps.meta.outputs.labels }}
  publish:
    if: github.event_name == 'workflow_dispatch'
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
      packages: write
      id-token: write
      attestations: write
      artifact-metadata: write
    env:
      IMAGE: ghcr.io/gen-skeptic/stackwatch-smoke
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - run: printf 'FROM scratch\nLABEL smoke=1\n' > Dockerfile.smoke
      - uses: docker/setup-buildx-action@f87e5991a6d7451dcb8d9637bfbc97413f497069 # v4.4.1
      - id: meta
        uses: docker/metadata-action@dc802804100637a589fabce1cb79ff13a1411302 # v6.2.0
        with:
          images: ${{ env.IMAGE }}
          tags: |
            type=sha
            type=sha,format=long
      - uses: docker/login-action@8aa5831fb8d48d8f76594c7ddde61ae58019f550 # v4.8.0
        with:
          registry: ghcr.io
          username: ${{ github.actor }}
          password: ${{ secrets.GITHUB_TOKEN }}
      - id: build
        uses: docker/build-push-action@c3c9e263c25d99ce0380d002d59b67737d91b0dc # v7.4.0
        with:
          context: .
          file: Dockerfile.smoke
          push: true
          tags: ${{ steps.meta.outputs.tags }}
          labels: ${{ steps.meta.outputs.labels }}
      - uses: actions/attest@1e69f48acb82d1966a394da916b4c1698aa569d6 # v4.2.2
        with:
          subject-name: ${{ env.IMAGE }}
          subject-digest: ${{ steps.build.outputs.digest }}
          push-to-registry: true
  codeql:
    runs-on: ubuntu-24.04
    timeout-minutes: 15
    permissions:
      contents: read
      security-events: write
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - uses: github/codeql-action/init@915412ff23e8b7659517e607487dbeae018f2934 # v4.39.5
        with:
          languages: actions
      - uses: github/codeql-action/analyze@915412ff23e8b7659517e607487dbeae018f2934 # v4.39.5
```

**How to read the result.**
- Pass means: checkout works on `push`, `pull_request` (merge commit) and `workflow_dispatch`; Rust 1.100.1 installs; rust-cache saves and restores on the second run; the image carries 7-char and 64-char tags; the attestation verifies with `gh attestation verify`; SARIF uploads and appears in code scanning.
- Add `.github/dependabot.yml` for `github-actions`, `cargo`, `npm` and `docker` on the same branch. Read the Dependabot job log for errors about commit IDs. Open one pull request that touches a dependency, to run dependency review.
- On any failure, record the step, the error text and the action version, then file an upstream issue. Switch only that step to a workaround (for example `GIT_DEFAULT_HASH=sha256`, which broke SHA-1 submodules per [#1843](https://github.com/actions/checkout/issues/1843); we have none). Do not switch the repository's hash format without a decision record.

## >_ 7. Pinning and least privilege

- Pin every `uses:` to a full-length commit SHA with the version in a trailing comment. Check that the SHA belongs to the action's repository, not a fork ([secure use](https://docs.github.com/en/actions/reference/security/secure-use)). Dependabot can update SHA pins with a version comment on the same line ([docs](https://docs.github.com/en/code-security/dependabot/ecosystems-supported-by-dependabot/supported-ecosystems-and-repositories)); we have not confirmed that on a SHA-256 repository.
- Turn on the repository policy "Require actions to be pinned to a full-length commit SHA" ([changelog](https://github.blog/changelog/2025-08-15-github-actions-policy-now-supports-blocking-and-sha-pinning-actions/)). Reusable workflows are exempt, so pin those in review. Allowlist entries must also be SHAs.
- Workflow lockfiles (`gh actions-lock`) pin transitive dependencies too, but the [docs](https://docs.github.com/en/actions/concepts/security/workflow-dependency-lockfiles) do not state whether the feature is preview or general. Revisit later.
- `permissions: {}` at workflow level; each job lists its own scopes; any scope you list sets the rest to none ([syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)). Typical jobs need only `contents: read`. Only the manual-dispatch `publish` job gets `packages: write`, `id-token: write`, `attestations: write` and `artifact-metadata: write`; pull request runs never receive them ([attest README](https://github.com/actions/attest)). CodeQL gets `security-events: write`.
- `persist-credentials: false` on every checkout, because zizmor's `artipacked` audit flags persisted credentials ([audits](https://docs.zizmor.sh/audits/)).
- Do not use `pull_request_target`, which runs with a read and write token even for forks ([secure use](https://docs.github.com/en/actions/reference/security/secure-use)). Pull requests from forks get a read-only token ([syntax](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)).
- Each job sets `timeout-minutes`; each workflow sets `concurrency` with `cancel-in-progress` for pull requests.

## >_ 8. Required status checks for the main ruleset

Add after CI exists and the smoke test passes ([ruleset rules](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets)).

| Check (job name) | Purpose |
| --- | --- |
| `ci-gate` | One aggregate job with `if: always()` and `needs:` on all jobs below; it fails if any needed job failed or was cancelled. This is the single required check. |
| `fmt`, `clippy` | Format and lint |
| `test` | Unit, database, HTTP and connector tests, plus `sqlx prepare --check` |
| `deny` | cargo-deny |
| `e2e-a11y` | Playwright E2E and axe scans, five themes |
| `image` | Build with no push |
| `workflow-lint` | zizmor |
| `Analyze (...)` from CodeQL | Add after the first run shows its exact name |

- A workflow skipped by path or branch filters leaves its checks pending and blocks merging, while a job skipped by a conditional reports success ([troubleshooting](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/collaborating-on-repositories-with-code-quality-features/troubleshooting-required-status-checks)). So: no path filters on required workflows, and the gate treats "skipped" as a failure for jobs that must run.
- Use the strict setting ("require branches to be up to date"). It is the default, at the cost of more builds ([ruleset rules](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets)).
- Restrict the required check's source to the GitHub Actions app so another integration cannot set the same status name ([ruleset rules](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets)).
- Keep the deletion and force-push blocks. If a merge queue is added later, workflows need the `merge_group` trigger ([Enterprise Cloud docs](https://docs.github.com/en/enterprise-cloud@latest/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks)).
- Scheduled workflows (daily deny, source drift) are not required checks.

## >_ 9. Test pyramid (targets, not results)

Counts are our planning targets for a first release, set before any code exists. Re-plan at step 3 once routes and tables are known.

| Layer | Target tests | Runs |
| --- | --- | --- |
| Unit (pure Rust) | about 150 | every pull request |
| Connector tests (wiremock and fixtures, schema checks) | about 30 | every pull request |
| Database (`sqlx::test`, including user-isolation queries) | about 45 | every pull request |
| HTTP (router, auth matrix, htmx fragments, headers) | about 60 | every pull request |
| Theme token contrast (table-driven, five themes) | 1 test, 5 theme cases | every pull request |
| E2E (Playwright, real server and mock OIDC) | about 15 journeys | every pull request |
| Accessibility (axe, about 9 pages times 5 themes) | about 45 scans | every pull request |
| Keyboard paths | about 5 | every pull request |
| Manual exploratory and screen reader | 1 session per release | before release |
| Live source drift | 1 job per source | daily, non-blocking |

Measure run time on the first real runs and set budgets then. Do not take a number from this document.

## >_ Decisions for Erich

1. **Run the SHA-256 smoke test before any other CI work.** Options: (a) run it first, then build the pipeline (recommended); (b) build the full pipeline and fix failures as they appear; (c) move to a SHA-1 repository now. Recommendation: (a). Nothing in section 6 is proven by a run yet, and failures change which actions we can use. Who pushes the branch is for you to say; this research created no workflow file.
2. **Mock OIDC provider.** Options: (a) navikt/mock-oauth2-server container (recommended, a login form picks the user); (b) oauth2-mock-server in Node (lighter, no documented per-login user choice).
3. **Required checks.** Options: (a) one `ci-gate` aggregate (recommended, survives job renames); (b) list each job.
4. **Pinning policy.** Options: (a) turn on "require actions pinned to a full SHA" now, plus zizmor (recommended); (b) rely on review only.
5. **Live-source drift job.** Options: (a) daily, non-blocking, with an issue opened on failure (recommended); (b) none, and discover changes when an alert breaks.

## >_ Open questions

- Which PostgreSQL major version does production run? The CI service container must match it.
- How do themes switch and persist (cookie, profile setting, `prefers-color-scheme`)? The a11y matrix depends on it.
- Will every outbound client take its base URL from config? This is a hard requirement for section 2.
- Are session cookies `Secure` over plain `http://localhost` in CI, and does the mock OIDC issuer URL work from both the app process and the browser? Prove both in the first E2E run; we found no source.
- Does the release image build in CI or in a Docker multi-stage build, and does the musl target need system packages on the runner (for example `musl-tools`)? We did not verify this.
- Do any planned crates use libgit2 or run `git` in `build.rs`?
- Is the Dependabot cadence daily or weekly for Actions, Cargo and npm?
- Should Observatory grading of our own site run in CI at all, given its cooldown and the live dependency?
- Do `testcontainers 0.28.0` and `testcontainers-modules 0.15.0` resolve together, if we want local testcontainers runs?

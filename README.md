<div align="center">

<img src="docs/assets/readme/banner.png" alt="StackWatch logo and tagline: tell it what software you run, and it tells you when something becomes dangerous. Data sources: CISA KEV, OSV.dev, endoflife.date and the HTTP Observatory. Beside it, the StackWatch dashboard with sample data and the landing page on a phone." width="100%">

<br>

**Self-hosted monitoring for the software you run.** StackWatch matches your inventory against public vulnerability and end-of-life data and alerts you when something becomes a risk.

[![CI](https://img.shields.io/github/actions/workflow/status/gen-skeptic/StackWatch/ci.yml?branch=main&style=flat-square&labelColor=1e1e2e&label=CI)](.github/workflows/ci.yml)
[![Live demo](https://img.shields.io/badge/demo-stackwatch.dautel.io-a6e3a1?style=flat-square&labelColor=1e1e2e)](https://stackwatch.dautel.io)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-89b4fa?style=flat-square&labelColor=1e1e2e)](rust-toolchain.toml)
[![Signed image](https://img.shields.io/badge/image-signed_%2B_SBOM-a6e3a1?style=flat-square&labelColor=1e1e2e)](#releases-and-verification)
[![WCAG 2.1 AA](https://img.shields.io/badge/a11y-WCAG_2.1_AA-cba6f7?style=flat-square&labelColor=1e1e2e)](#design)
[![License: MIT](https://img.shields.io/badge/license-MIT-cba6f7?style=flat-square&labelColor=1e1e2e)](LICENSE)

**[Live demo](https://stackwatch.dautel.io)** · **[Quick start](#quick-start)** · **[User guide](#user-guide)** · **[Configuration](docs/runbook/configuration.md)** · **[Architecture](docs/architecture.md)** · **[Security](SECURITY.md)**

</div>

---

## Contents

- [Overview](#overview)
- [Features](#features)
- [How it works](#how-it-works)
- [Quick start](#quick-start)
- [Configuration](#configuration)
- [Deployment](#deployment)
- [User guide](#user-guide)
- [Security and privacy](#security-and-privacy)
- [Development](#development)
- [Project status](#project-status)
- [Contributing](#contributing)
- [License](#license)

---

## Overview

Most small teams run dozens of open-source packages, containers and products, and nobody is paid to watch every advisory feed. StackWatch does that watching for them.

You list the software behind a site or system, or import a Docker Compose file, Kubernetes manifest, `package.json` or npm lockfile. StackWatch downloads public vulnerability and end-of-life data, matches it against your inventory **on its own servers**, and ranks what it finds: malicious packages and actively exploited vulnerabilities first, then known vulnerabilities, then software at or near end of life. Each finding cites its source, and alerts arrive by email.

StackWatch is built for small businesses, IT teams, homelab operators and developers. It is a single Rust binary backed by PostgreSQL, and it's designed to run on Kubernetes.

<img src="docs/assets/readme/screens.png" alt="Four views of StackWatch. Top left: the landing page, with a diagram of your stack flowing through StackWatch to CISA KEV, OSV.dev, endoflife.date and the HTTP Observatory, then to alerts. Top right: the dashboard with metric tiles for software, findings, sites and release-cycle age. Bottom left: the same dashboard in the light theme. Bottom right: the landing page and dashboard on a phone." width="100%">

<sub>Screenshots of the current build. Dashboard views use sample data.</sub>

---

## Features

| | |
| --- | --- |
| **Inventory and imports** | Add software by name and version, search the catalog, or import Docker Compose, Kubernetes YAML or JSON, `package.json` and npm lockfiles. Every import is previewed before it is applied. |
| **Ranked findings** | Malicious packages, actively exploited vulnerabilities, known vulnerabilities, end of life and end of life soon, each with its source. Findings can be acknowledged with a note. |
| **Dashboard** | Software, finding and site totals, the oldest release cycles you run, check coverage and a breakdown by software type. |
| **Email alerts** | Immediate or daily digest alerts to an address you verify. Alerts carry a count and a link, never the names of your software. |
| **Site checks** | Prove you own a hostname with a DNS TXT record, then grade its security headers with the MDN HTTP Observatory. |
| **Teams** | Share stacks with invited teammates as owner, editor or viewer. The database keeps teams apart with row-level security. |
| **AI assistance (optional)** | Explain a finding in plain language, get recommendations for a stack, or resolve ambiguous catalog matches, using each member's own OpenRouter key. |
| **Installable app** | A progressive web app with an offline page, dark and light themes that follow your device, and layouts that work down to 320 pixels wide. |

---

## How it works

<img src="docs/assets/readme/architecture.png" alt="Diagram: people and the admin reach StackWatch through Pangolin on the VPS edge. In the homelab k3s cluster, in isolated namespaces, the web, agents and worker roles of one binary talk to PostgreSQL with row-level security per team; Authentik handles StackWatch-only sign-in; the worker reads the public data sources; backups are encrypted before they leave." width="100%">

StackWatch is one binary with three long-running roles and two maintenance commands:

| Command | Role |
| --- | --- |
| `stackwatch serve` | The public web app: pages, sign-in, inventory, findings and settings. |
| `stackwatch worker` | Downloads the data sources, matches inventories, runs site checks and AI jobs, and sends email. It has no public listener. |
| `stackwatch agents` | An optional administrator console on its own host and sign-in. |
| `stackwatch migrate` | Applies the embedded database migrations and exits. |
| `stackwatch orphan-check` | Finds sign-in accounts with no StackWatch account. |

Each role connects with its own PostgreSQL login and receives only the secrets it needs.

### Data sources

All sources are public and need no API key. StackWatch downloads them in bulk and matches locally, so your package list never leaves your installation.

| Source | What it provides |
| --- | --- |
| [CISA Known Exploited Vulnerabilities](https://www.cisa.gov/known-exploited-vulnerabilities-catalog) | Vulnerabilities with evidence of active exploitation |
| [OSV.dev](https://osv.dev) | Vulnerability and malicious-package advisories for open-source ecosystems |
| [endoflife.date](https://endoflife.date) | Release cycles and end-of-support dates |
| [MDN HTTP Observatory](https://developer.mozilla.org/en-US/observatory) | Security-header grades for hostnames you have verified |

---

## Quick start

This runs the web app and worker locally against a disposable PostgreSQL container. Public pages work right away; sign-in needs an OpenID Connect provider and HTTPS (see [Enable sign-in](#enable-sign-in)).

### Prerequisites

- **Rust 1.100.1.** `rustup toolchain install` (or `mise install`) in the repository reads [`rust-toolchain.toml`](rust-toolchain.toml).
- **PostgreSQL 18**, the version CI tests against. The steps below use Docker; Podman works the same way.
- Linux or macOS. The release image targets `x86_64-unknown-linux-musl`.

### 1. Clone and build

```sh
git clone https://github.com/gen-skeptic/StackWatch.git
cd StackWatch
rustup toolchain install
cargo build --locked
```

### 2. Start PostgreSQL and create the roles

StackWatch expects one login per role. `sw_migrator` owns the database and applies migrations; the runtime logins are subject to row-level security.

```sh
docker run -d --name stackwatch-db -e POSTGRES_PASSWORD=postgres \
  -p 127.0.0.1:5432:5432 postgres:18

docker exec -i stackwatch-db psql -U postgres -v ON_ERROR_STOP=1 <<'SQL'
CREATE ROLE sw_migrator LOGIN BYPASSRLS PASSWORD 'migrator';
CREATE ROLE sw_web      LOGIN PASSWORD 'web';
CREATE ROLE sw_worker   LOGIN PASSWORD 'worker';
CREATE ROLE sw_agents   LOGIN PASSWORD 'agents';
CREATE DATABASE stackwatch OWNER sw_migrator;
SQL
```

These passwords are for local use only.

### 3. Apply migrations

```sh
STACKWATCH_DATABASE_URL='postgres://sw_migrator:migrator@127.0.0.1:5432/stackwatch?sslmode=disable' \
  cargo run --locked -- migrate
```

### 4. Run the web app

```sh
export STACKWATCH_DATABASE_URL='postgres://sw_web:web@127.0.0.1:5432/stackwatch?sslmode=disable'
export STACKWATCH_PUBLIC_BASE_URL='http://localhost:8080'
export STACKWATCH_OIDC_ISSUER='http://127.0.0.1:9000/application/o/stackwatch/'
cargo run --locked -- serve
```

Open <http://localhost:8080>. The issuer is required at startup; until a client ID and secret are set, the landing page shows that sign-in is unavailable. Health checks are on the internal listener at <http://127.0.0.1:9091/readyz>.

### 5. Run the worker

In a second terminal:

```sh
mkdir -p /tmp/stackwatch-scratch
export STACKWATCH_DATABASE_URL='postgres://sw_worker:worker@127.0.0.1:5432/stackwatch?sslmode=disable'
export STACKWATCH_MONITORING_ENABLED=true
export STACKWATCH_MONITORING_SCRATCH_DIR=/tmp/stackwatch-scratch
cargo run --locked -- worker
```

With monitoring enabled, the worker downloads the source catalogs (allow at least 512 MiB of scratch space) and starts matching. Every role logs structured JSON to stdout.

---

## Configuration

Every role reads environment variables once at startup. A missing or invalid value stops the role with exit code 2 and a message naming the variable and the rule it broke, never the value. The complete reference is the [configuration runbook](docs/runbook/configuration.md).

| Variable | Used by | Purpose |
| --- | --- | --- |
| `STACKWATCH_DATABASE_URL` | all | PostgreSQL URL for this role's own login |
| `STACKWATCH_PUBLIC_BASE_URL` | serve, agents | The role's public origin, such as `https://stackwatch.example.com` |
| `STACKWATCH_OIDC_ISSUER` | serve, agents | Issuer URL, copied exactly from the provider's discovery document |
| `STACKWATCH_OIDC_CLIENT_ID` / `_SECRET` | serve | Confidential client; setting both enables sign-in |
| `STACKWATCH_TRUSTED_PROXIES` | serve, agents | Proxy addresses whose `X-Forwarded-For` is trusted for rate limits |
| `STACKWATCH_MONITORING_ENABLED` | worker, serve | Catalog polling and matching; on Web, the **Run check now** button |
| `STACKWATCH_SMTP_RELAY`, `_USERNAME`, `_PASSWORD`, `_SENDER`, `STACKWATCH_WEB_ORIGIN` | worker | Email delivery over implicit TLS on port 465 |
| `STACKWATCH_SITE_GRADING_ENABLED` | worker, serve | DNS verification and HTTP Observatory grading |
| `STACKWATCH_AI_JOB_KEY` | worker, serve | Enables the AI features; encrypts members' OpenRouter keys while queued |

### Enable sign-in

StackWatch works with any OpenID Connect provider that supports the authorization code flow with S256 PKCE and RS256 signing. The reference deployment uses a dedicated [Authentik](https://goauthentik.io) instance offering GitHub, Google, Microsoft and email-and-password sign-up.

1. Create a confidential OIDC client and register the redirect URL `<STACKWATCH_PUBLIC_BASE_URL>/auth/callback`.
2. Serve StackWatch over HTTPS. Sign-in requires an `https` public origin.
3. Set `STACKWATCH_OIDC_ISSUER`, `STACKWATCH_OIDC_CLIENT_ID` and `STACKWATCH_OIDC_CLIENT_SECRET` on the web role.
4. Set `STACKWATCH_TRUSTED_PROXIES` to your reverse proxy's address range so rate limits apply per visitor.

Sign-out, account deletion hand-off and session cleanup are described in the [runbook](docs/runbook/configuration.md#_-web-sign-in).

---

## Deployment

StackWatch is designed for Kubernetes and is deployed in production on k3s with Flux GitOps and CloudNativePG.

- **Build the image** with `docker build -t stackwatch .`. The [Dockerfile](Dockerfile) produces a static musl binary on a distroless, non-root base image.
- **Run migrations first.** Run `stackwatch migrate` as a Job with the `sw_migrator` login before rolling out a new image.
- **One Deployment per role.** Run `serve`, `worker` and, if you use it, `agents` as separate Deployments with separate Secrets and network policies. The worker needs outbound HTTPS only to the providers you enable, listed in the [runbook](docs/runbook/configuration.md#_-worker-integrations).
- **Health and metrics** are served on a separate internal port: `/healthz` (liveness), `/readyz` (database and migrations) and `/metrics` (Prometheus). Don't expose this port publicly.
- **Backups.** Back up PostgreSQL on a schedule and rehearse a restore. The reference deployment encrypts backups before they leave the cluster.

The [architecture](docs/architecture.md) covers the full deployment model, network boundaries and rollback procedure.

### Releases and verification

After CI passes on `main`, the release workflow builds an image, scans it, and publishes it to `ghcr.io/gen-skeptic/stackwatch` with the tag `sha-<commit>`. Each image carries signed build provenance and an SBOM attestation. Verify an image before deploying it:

```sh
gh attestation verify oci://ghcr.io/gen-skeptic/stackwatch@<digest> --repo gen-skeptic/StackWatch
```

---

## User guide

The guide follows a new user from sign-in to alerts. Try it at [stackwatch.dautel.io](https://stackwatch.dautel.io).

1. **Sign in.** Choose GitHub, Google, Microsoft, or an email address and password. You land on your stacks.
2. **Create a stack.** A stack is the software behind one site or system. Select **Create a stack** and name it.
3. **Add software.**
   - **Search software** finds a product in the catalog and lets you pick a release.
   - **Add by name** saves any name and version.
   - **Import software** accepts an uploaded or pasted Docker Compose file, Kubernetes manifest, `package.json` or npm lockfile. Review the preview and confirm before anything is saved.
4. **Check it.** Monitoring runs on a schedule. Owners and editors can also select **Run check now** on a stack. Each item then shows its status, such as *Actively exploited*, *Known vulnerability*, *End of life*, *No known issues* or *Partly checked*.
5. **Review findings.** **Findings** lists every open finding across your stacks. Open one to see the source, the matched version and the end-of-life date, then **Acknowledge** it with a note once it's handled.
6. **Get alerts.** In **Account**, add and verify an alert address. In **Alert preferences**, choose finding types, how many days of warning you want before end of life, and immediate or daily digest delivery. Verifying an address also lifts the starter limits of one stack and 50 saved versions.
7. **Check your websites.** In **Sites**, add a hostname, publish the TXT record StackWatch shows you, and select **Verify DNS and check headers** to get an HTTP Observatory grade.
8. **Work as a team.** In **Teams**, create a shared team, invite people as editors or viewers with a one-time link, and move stacks into it.
9. **Use AI assistance (if enabled).** On a finding, **Explain finding** sends public facts about the advisory, never your inventory, to the OpenRouter model you choose, using your own API key. Stacks also offer **Get recommendations**, and unmatched items offer **Review match**.
10. **Install the app.** In a supported browser, install StackWatch from the address bar or share menu. The theme follows your device, or you can pick Mocha or Latte.
11. **Manage your account.** **Account** lets you download a JSON export of your data, sign out everywhere, or delete your account, which removes your data at once.

The [About our data](https://stackwatch.dautel.io/about-data) page explains what each status means and what coverage limits apply.

---

## Security and privacy

- **Local matching.** Inventories are matched on the server; data sources never see what you run.
- **Isolation by design.** Every stack belongs to a team, every query is scoped to the caller's teams, and PostgreSQL row-level security enforces it again. Resources you can't access return the same "not found" page as ones that don't exist.
- **Hardened web layer.** A strict content security policy with no third-party scripts, fonts or styles; server-side sessions in host-only cookies; CSRF protection on every form; and sign-in rate limits.
- **Minimal data and quiet logs.** Alert emails name no software. Logs never contain tokens, cookies, IP addresses or pasted content.
- **Supply chain.** All CI actions are pinned to commit SHAs, `cargo-deny` checks advisories and licenses daily, and release images are attested.

Please report vulnerabilities privately as described in [SECURITY.md](SECURITY.md). Don't open a public issue.

---

## Development

```sh
cargo fmt --all --check                                        # formatting
cargo clippy --locked --workspace --all-targets -- -D warnings # lints
cargo test --locked --workspace                                # unit and CLI tests
cargo deny check advisories licenses bans sources              # dependency policy
```

<details>
<summary><b>PostgreSQL integration tests</b></summary>

<br>

Point `DATABASE_URL` at a disposable PostgreSQL instance with a superuser, set `STACKWATCH_TEST_ROLE_PASSWORD` to a throwaway value, then run:

```sh
psql -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -f crates/stackwatch/tests/fixtures/database_roles.sql
cargo test --locked --lib --test database -- --ignored
```

Load the roles once per instance. SQLx creates and drops a separate database for each test.

</details>

### Project layout

```text
crates/stackwatch/
  src/          application code: roles, web handlers, matching, sources, AI jobs
  templates/    Askama HTML templates, compiled into the binary
  assets/       stylesheet, fonts, icons, service worker and manifest
  tests/        CLI and database integration tests
migrations/     SQL migrations, embedded at build time
docs/           architecture, runbooks, UX flows and research
```

### Built with

[Tokio](https://tokio.rs) and [Axum](https://github.com/tokio-rs/axum) for the web server, [Askama](https://github.com/askama-rs/askama) for templates, [SQLx](https://github.com/launchbadge/sqlx) for PostgreSQL, [htmx](https://htmx.org) for small interactions, and [Lettre](https://lettre.rs) for email.

### Continuous integration

A single required check, `ci-gate`, passes only when every job passes: formatting, lint, unit and database tests, dependency policy, workflow lint, action pinning, the image build, workflow security scanning and CodeQL.

### Design

The interface follows the Dautel Design System: Catppuccin Mocha and Latte themes, Manrope and JetBrains Mono, and accents that each carry one meaning. Every page meets WCAG 2.1 AA contrast in both themes, and status is always written in words. Brand assets are in [docs/assets/brand](docs/assets/brand/README.md).

---

## Project status

StackWatch v1 runs in production at [stackwatch.dautel.io](https://stackwatch.dautel.io) with guarded access. Sign-in, inventory and imports, teams, findings and alert-address verification are live. Scheduled feed polling, site grading and the Agents console are built and enabled per installation through configuration. The [sprint plan](docs/sprint-plan.md) tracks what comes next.

StackWatch was designed and built by DIO, a team of AI agents working under human review: every change passes the full CI gate and an owner review before it merges.

---

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request, and open an issue first for anything larger than a small fix.

## License

StackWatch is released under the [MIT License](LICENSE). The self-hosted fonts are under the SIL Open Font License, and the color palette comes from [Catppuccin](https://catppuccin.com) (MIT). See [THIRD-PARTY-NOTICES.txt](crates/stackwatch/assets/THIRD-PARTY-NOTICES.txt).

Vulnerability data is provided by CISA, OSV.dev and endoflife.date, and site grades by the MDN HTTP Observatory, under their respective terms.

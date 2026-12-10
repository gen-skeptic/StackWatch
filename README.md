<div align="center">

<img src="docs/assets/readme/banner.png" alt="StackWatch logo and tagline: tell it what software you run, and it tells you when something becomes dangerous. Data sources: CISA KEV, OSV.dev, endoflife.date and the HTTP Observatory. Beside it, the StackWatch dashboard with sample data and the landing page on a phone." width="100%">

<br>

**Try it at [stackwatch.dautel.io](https://stackwatch.dautel.io)**

[![Status: guarded testing](https://img.shields.io/badge/%3E__-guarded_testing-89b4fa?style=flat-square&labelColor=1e1e2e)](#_-status)
[![Live preview](https://img.shields.io/badge/preview-stackwatch.dautel.io-a6e3a1?style=flat-square&labelColor=1e1e2e)](https://stackwatch.dautel.io)
[![CI](https://img.shields.io/github/actions/workflow/status/gen-skeptic/StackWatch/ci.yml?branch=main&style=flat-square&labelColor=1e1e2e&label=CI)](.github/workflows/ci.yml)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-89b4fa?style=flat-square&labelColor=1e1e2e)](rust-toolchain.toml)
[![Attested image](https://img.shields.io/badge/image-attested_%2B_SBOM-a6e3a1?style=flat-square&labelColor=1e1e2e)](.github/workflows/release.yml)
[![Design system](https://img.shields.io/badge/UI-Dautel_Design_System-cba6f7?style=flat-square&labelColor=1e1e2e)](#_-design)
[![License: MIT](https://img.shields.io/badge/license-MIT-cba6f7?style=flat-square&labelColor=1e1e2e)](LICENSE)

**[What it is](#_-what-stackwatch-is)** · **[Screens](#_-screens)** · **[How it works](#_-how-it-works)** · **[Data sources](#_-where-the-data-comes-from)** · **[Privacy](#_-sign-in-and-privacy)** · **[Status](#_-status)** · **[Security](#_-how-the-code-is-kept-safe)** · **[Develop](#_-develop)** · **[Docs](#_-documentation)**

</div>

---

## >_ What StackWatch is

**StackWatch watches the software you depend on and tells you when it turns into a risk.** You list the products and packages you run, or paste a `package.json`, lockfile or `docker-compose.yml`. StackWatch matches them against public vulnerability and end-of-life data, and alerts you when something you run is being actively exploited, has a known vulnerability, or reaches end of life.

It's for small businesses, IT teams, homelabbers and developers who don't have a security team watching advisories for them.

<table>
<tr>
<td width="25%" align="center"><b>4</b><br>public, keyless data sources</td>
<td width="25%" align="center"><b>1</b><br>binary in three roles</td>
<td width="25%" align="center"><b>10</b><br>CI gates behind one required check</td>
<td width="25%" align="center"><b>153</b><br>automated tests on every change</td>
</tr>
</table>

| You get | What it does | Status |
| --- | --- | --- |
| **Your stack, in one place** | Add software by name and version, or upload or paste a Docker Compose file, Kubernetes YAML or JSON, `package.json` or npm lockfile. Every import is previewed before it is applied. | Built, in guarded testing |
| **Alerts that matter** | Ranked findings: malicious and actively exploited first, then known vulnerabilities, then end of life. Each finding shows its source, and you can acknowledge it. | Built, in guarded testing |
| **Alert email** | Immediate or digest alerts to an address you verify. Alerts carry a count and a link, never the names of your software. | Verification email tested in production |
| **Site checks** | Grade the security headers of websites you prove you own with a DNS record. | Built; needs operator settings |
| **Teams** | Share a stack with invited teammates and roles. Every stack belongs to a team, and the database keeps teams apart. | Built, in guarded testing |
| **Its own sign-in** | Sign in through an identity service used only by StackWatch, with durable sessions you can revoke. | Built, in guarded testing |
| **An app on any device** | Install it from the browser. Dark and light themes follow your device, with WCAG 2.1 AA contrast. | Built |

---

## >_ Screens

<img src="docs/assets/readme/screens.png" alt="Four views of StackWatch. Top left: the landing page, with a diagram of your stack flowing through StackWatch to CISA KEV, OSV.dev, endoflife.date and the HTTP Observatory, then to alerts. Top right: the dashboard with metric tiles for software, findings, sites and release-cycle age. Bottom left: the same dashboard in the light theme. Bottom right: the landing page and dashboard on a phone." width="100%">

<sub>Screenshots of the current build. The dashboard views use sample data. See it live at [stackwatch.dautel.io](https://stackwatch.dautel.io).</sub>

---

## >_ How it works

<img src="docs/assets/readme/architecture.png" alt="Diagram: people and the admin reach StackWatch through Pangolin on the VPS edge. In the homelab k3s cluster, in isolated namespaces, the web, agents and worker roles of one binary talk to PostgreSQL with row-level security per team; Authentik handles StackWatch-only sign-in; the worker reads the public data sources; backups are encrypted before they leave." width="100%">

This is the approved design. The dedicated Authentik instance runs alongside StackWatch in its own namespace. [Status](#_-status) shows which features are active.

1. **One binary, three roles.** `web` (the `serve` command) serves the public pages, `worker` ingests the data sources, matches them and sends alerts, and `agents` serves the admin Agents page on its own host. Each role has its own database login and its own secrets.
2. **Matching happens locally.** StackWatch downloads the public data in bulk and matches it against your stack on its own servers. Your package list is never sent to the data sources.
3. **The database keeps teams apart.** Every query is scoped to your teams, and PostgreSQL row-level security is a second wall behind it.
4. **Resources you can't see look like they don't exist.** Anything you aren't allowed to know about returns the same "not found" page as a path that doesn't exist.

---

## >_ Where the data comes from

StackWatch reads public, keyless sources and matches them against your stack.

| Source | What it tells you |
| --- | --- |
| [CISA Known Exploited Vulnerabilities](https://www.cisa.gov/known-exploited-vulnerabilities-catalog) | Vulnerabilities attackers are exploiting right now |
| [OSV.dev](https://osv.dev) | Known vulnerabilities in open-source packages, by ecosystem and version |
| [endoflife.date](https://endoflife.date) | Release and end-of-support dates for common products |
| [MDN HTTP Observatory](https://developer.mozilla.org/en-US/observatory) | How well a website's security headers protect its visitors |

---

## >_ Sign-in and privacy

These commitments are in the approved design ([architecture](docs/architecture.md)). The identity service and backup configuration are managed at deployment.

- **A sign-in service of its own.** StackWatch uses a dedicated Authentik instance only for its public accounts, kept separate from every other service. Sign-up options are GitHub, Google, Microsoft and email with password.
- **Your stack stays with StackWatch.** Matching is local, alert emails name no software, and backups are encrypted before they leave, with a key the operator holds.
- **Delete means delete.** Deleting an account removes its data at once, ends every session and hands off to the identity service to close the sign-in record too.
- **Nothing third-party in the page.** Fonts, styles and scripts are served by StackWatch itself, under a strict content security policy.

The full list of what leaves StackWatch, and why, is in the architecture's "What leaves StackWatch" section.

---

## >_ Status

**StackWatch v1 runs at [stackwatch.dautel.io](https://stackwatch.dautel.io) with guarded access.** Production supports sign-in, inventory and imports, teams, and alert-address verification. Live feed polling, site grading, and the separate Agents console require operator configuration.

**Application capabilities:**

- **The service skeleton.** One binary with `serve`, `worker` and `agents` roles. Settings are checked at startup, and secrets never reach the logs.
- **The request path.** A strict content security policy and security headers, one authorization layer, the "unseen is not found" rule, and error pages that reveal nothing.
- **Operations.** A separate internal port for `/healthz`, `/readyz` and `/metrics`, visitor addresses taken only from trusted proxies, request-header and drain deadlines, and structured JSON logs with no tokens, cookies, addresses or pasted content.
- **The database.** Embedded migrations with lock and statement timeouts, the schema and role baseline, and tenant row-level security.
- **Sign-in and inventory.** The Web role uses the configured Authentik issuer and durable sessions. Add software individually or upload a file or paste its contents. StackWatch previews changes before applying a Docker Compose, Kubernetes YAML or JSON, npm manifest, or npm lockfile import.
- **Monitoring and delivery.** The worker reads OSV, CISA KEV and endoflife.date. Findings show their source and can be acknowledged. Verified alert addresses can receive immediate or digest notifications.
- **Account and workspace controls.** Shared-team invitations and roles scope stack access. Account settings include JSON export, session revocation and account closure when the identity handoff is configured.
- **Verified sites and the installable app.** Sites use DNS ownership checks before HTTP Observatory grading. The installable web app caches its offline page and offers device, Mocha and Latte themes.
- **Agents.** The separate administrator role uses its own OIDC client and database role. It streams configured agent responses and saves proposals for review.
- **The interface foundation.** The stylesheet, self-hosted fonts, the base layout and light and dark themes that follow the device.
- **Delivery.** A release image built from `main`, signed with build provenance and an SBOM attestation, and verified before it is recorded for promotion.

See the [configuration runbook](docs/runbook/configuration.md) for role settings and the [release plan](docs/sprint-plan.md) for staging and launch acceptance.

---

## >_ How the code is kept safe

- **One required check.** `ci-gate` passes only when every job passes: format, lint, tests, database tests, dependency policy, workflow lint, action pinning, the image build, workflow security scanning and CodeQL. A script makes sure no job is left out of it.
- **Pinned and verified tools.** Every action is pinned to a full commit SHA. Downloaded tools are checked against pinned checksums, and the lint tools against their signed build records. New tool versions wait seven days before they are pinned.
- **Dependency policy.** `cargo-deny` checks advisories, licenses, bans and sources daily and on every change. Known-risky YAML crates are banned, and the one accepted advisory exception is scoped, and its acceptance ends on 2027-03-01, when it is reviewed.
- **Protected `main`.** Changes land only through reviewed pull requests, and high-severity CodeQL findings block a merge.
- **Attested releases.** Every release image carries build provenance and an SBOM, both verified in the release workflow.

---

## >_ Develop

StackWatch is written in Rust. The compiler version is pinned in [`rust-toolchain.toml`](rust-toolchain.toml), with the same version in [`mise.toml`](mise.toml):

- **With rustup:** run `rustup toolchain install` in the repository. It installs Rust 1.100.1 with `rustfmt`, `clippy` and the `x86_64-unknown-linux-musl` target.
- **With mise:** run `mise install` in the repository.

Build and test with `cargo test --locked --workspace`. Run a role with `cargo run -- serve`, `worker` or `agents`. Each reads its settings from environment variables, listed in [docs/runbook/configuration.md](docs/runbook/configuration.md).

`cargo run -- migrate` applies the embedded migrations and exits. Use the `sw_migrator` login on a database bootstrapped as described in the [configuration runbook](docs/runbook/configuration.md).

<details>
<summary><b>PostgreSQL integration tests</b></summary>

<br>

Set `DATABASE_URL` to a fresh, disposable PostgreSQL instance with a test superuser. Set `STACKWATCH_TEST_ROLE_PASSWORD` to a throwaway seed for the fixture login passwords, then run:

```sh
psql -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -f crates/stackwatch/tests/fixtures/database_roles.sql
cargo test --locked --lib --test database -- --ignored
```

Load the roles once per test instance. SQLx creates and drops separate databases for the tests.

</details>

---

## >_ Design

The interface uses the tokens and type of the Dautel Design System: Catppuccin Mocha and Latte colors, Manrope for text and JetBrains Mono for labels and code. Every page meets WCAG 2.1 AA contrast in both themes. Each accent has one meaning: blue for actions and stacks, mint for healthy and sites, lavender for operations, red for findings and yellow for end of life soon. Status is always shown in words, and color only reinforces it. Pages use drawn line grids, chamfered panels, icon tiles and small charts, with no shadows or color washes. The layout works down to 320 pixels wide, and the installable app has a maskable icon, theme colors and safe-area support for phones. StackWatch has its own logo and app icon, in [docs/assets/brand](docs/assets/brand/README.md), and carries no Dautel logo. The repository's social preview is [docs/assets/readme/social-preview.png](docs/assets/readme/social-preview.png). The approved screens are in the [clickable prototype](docs/prototype/index.html) and [user flows](docs/ux-flows.md).

---

## >_ Documentation

| Document | What's in it |
| --- | --- |
| [docs/architecture.md](docs/architecture.md) | The approved v1 design: components, data model, security controls, deployment model and estimate |
| [docs/sprint-plan.md](docs/sprint-plan.md) | Sprints, stories and who does what |
| [docs/README.md](docs/README.md) | The research notes behind the design |
| [docs/ux-flows.md](docs/ux-flows.md) and [docs/prototype/](docs/prototype/index.html) | User flows and the clickable prototype |
| [docs/runbook/](docs/runbook/) | Configuration, CI supply-chain pins and the SHA-256 smoke run |

---

## >_ License

[MIT](LICENSE). The self-hosted fonts are under the SIL Open Font License, and the color palette is from Catppuccin (MIT). See [THIRD-PARTY-NOTICES.txt](crates/stackwatch/assets/THIRD-PARTY-NOTICES.txt).

# StackWatch architecture

Written 2026-12-02 for P09 step 3 (build-versus-buy, architecture and estimate) by DIO's software solutions architect, an AI agent. It builds on the ten research notes in [research/](research/), listed in the [documentation index](README.md). [04-identity.md](research/04-identity.md) is superseded and not used.

**Status: approved, revision 4.** It passed the quality review (P09 step 5) and the architecture review (step 6) with notes on 2026-12-02, and Erich signed off on 2026-12-02. Later decisions are recorded in the decision tables below. The build is under way: the [README](../README.md#_-status) says which parts are built. Where this document proposes to settle a question a note left open, the note's owner updates the note after review. Where a choice belongs to Erich, it says **Erich decides** and gives options and our recommendation only. Accepting a security or privacy risk is always his call, never ours.

## >_ Summary

- **Build, but say why honestly.** Existing tools cover most of the need for a team that only wants alerts (see build-versus-buy). StackWatch is worth building as a small, public reference product for the stack DIO sells and as the host of the admin agent console, not because nothing else exists.
- **One Rust binary, three roles.** A `web` Deployment serves the public product; a `worker` Deployment runs the scheduler, ingest, matching, scans and alert delivery; an `agents` Deployment serves the admin Agents page on its own hostname behind Pangolin login. Each has its own database role and its own secrets.
- **Local matching on bulk data.** Users' stacks are not sent to any third party, on two conditions: Erich chooses link-only alert email (N5, option a), and off-site backups are encrypted before upload with a key we hold (D33). What leaves StackWatch, and to whom, is in "What leaves StackWatch".
- **Every stack belongs to a team.** Each user gets a personal team at first sign-in. One authorization rule and one row-level security rule cover everything, with named `security definer` functions for the few steps that run before membership exists.
- **Resources you cannot see return 404.**
- **Logout and account deletion end on a `200` page** that sends `Clear-Site-Data: "cache", "storage"` and then hands the browser to the identity instance.
- **Approve is not built in v1.** The Agents page lists agents, chats and shows proposed changes; the admin applies a change as an ordinary pull request. No GitHub App is installed and no GitHub key is deployed until Erich decides D4, D41 and D45.
- **Seven decisions block the start of the build:** index decisions D11, D14, D15, D17, D18 and D36, and new decision N6. Seven new decisions for Erich come out of this design (N1 to N7).
- **Estimate:** 400 to 993 hours, 645 likely. Plan on about **774 hours** (likely plus 20% contingency, of which the loop 2 and loop 4 fixes use about 17 hours, leaving about 112), and 97 to 161 hours a year to maintain it.

## >_ Build versus buy

Checked 2026-12-02. "Read today" facts come from the pages linked; the rest is general knowledge, labelled "not re-checked".

| Option | What it covers | What it misses for StackWatch's users |
| --- | --- | --- |
| GitHub Dependabot, Renovate | Dependency alerts and update pull requests for code in a repository (not re-checked) | Nothing outside a repository: no self-hosted apps, Docker images or vendor products, no end-of-life tracking, no view for a non-developer |
| OSV-Scanner | A command-line scan of lockfiles, SBOMs and images against OSV (not re-checked) | No stored inventory, no schedule, no alerts, no KEV or end-of-life view |
| OWASP Dependency-Track | An SBOM platform that matches components against several sources, including OSV; version 5.1 added mirroring of the CISA and ENISA KEV catalogs, with KEV-based notification filters ([5.1 release notes](https://dependencytrack.org/news/dependency-track-5-1/), [project page](https://owasp.org/projects/dependency-track), read today) | Built around CycloneDX SBOMs and one organisation running its own instance. We did not find end-of-life tracking in the pages we read. Heavy to run for a homelabber or a ten-person office |
| OpenCVE | Subscribe to vendors and products and get CVE emails; free hosted tier and an open-source edition ([docs](https://docs.opencve.io/), [pricing](https://www.opencve.io/pricing), read today) | CVE-level by vendor and product, with no package version evaluation, no lockfile import, no end-of-life view |
| endoflife.date | End-of-life dates through an API ([01](research/01-data-sources.md)); calendar feeds (not re-checked) | Dates only; no vulnerabilities |

**Verdict.** A capable team can get most of this today: Dependency-Track 5.1 for packages with KEV, OpenCVE for vendor products, Dependabot for repositories. If the only goal were "alert us about our own stack", we would recommend that combination and not build.

StackWatch is still worth building, for three reasons we can defend:

1. **One plain view for non-specialists.** Malicious packages, actively exploited flaws, known vulnerabilities and end of life, for packages and products together, from a pasted file or a typed list, with no SBOM tooling.
2. **Privacy by design.** Matching is local, so a user's stack, which is a target list, is not sent to a third party, provided alert email stays link-only (N5) and off-site backups are encrypted before upload with a key we hold (D33).
3. **DIO's own reasons.** It is a public reference for the stack DIO sells (Rust on k3s, Flux GitOps, a dedicated identity instance, a governed agent console) and it hosts the admin agent console that the assignment in [07](research/07-agent-console.md) asks for.

Two consequences: keep v1 small, and never market StackWatch as the only tool that does this.

## >_ Technology radar

| Ring | Items | Note |
| --- | --- | --- |
| Adopt | PostgreSQL, CloudNativePG, Flux with SOPS and age, Pangolin, Authentik, GitHub Actions with SHA-pinned actions, distroless images | DIO standard stack |
| Trial | Rust with Axum, SQLx and Askama; htmx 2; a dedicated Authentik instance for public sign-up; `serde-saphyr` | New to DIO. Review on 2027-06-01, after the first release and three months of operation |
| Assess | SHA-256 Git repositories on GitHub; a Rust DNS resolver crate with DNS-over-TLS or DNS-over-HTTPS support; an egress proxy or Cilium; web push (`web-push-native`); htmx 4 | SHA-256 is assessed by the smoke run (D36), with the exit rule there. The resolver crate is chosen and checked when the lockfile is cut (WP10) |
| Hold | Leptos, Loco, `serde_yaml`, per-query OSV matching, self-hosted CI runners on this public repository | Reasons in [03](research/03-rust-web-stack.md), [06](research/06-security-and-privacy.md) and conflict 1 |

## >_ Cross-note conflicts: proposed settlements

The six conflicts from the [index](README.md#_-cross-note-conflicts), in its order. Conflicts 1, 3, 4, 5 and 6 are the architect's to settle and were upheld in principle at review loop 1. Conflict 2 is Erich's.

### 1. OSV query mode: local matching on bulk data

**Settlement (architect):** match locally against per-ecosystem OSV exports. Never send a user's package names to OSV.

**Why:**
- [02](research/02-matching-and-data-model.md) and [06](research/06-security-and-privacy.md) both recommend it; [01](research/01-data-sources.md) sets out the trade-off and leaves it open.
- A stack list joined to its vulnerabilities is the asset [06](research/06-security-and-privacy.md) calls the crown jewel. Per-query mode would send every tracked name, including private package names, to a third party.
- "Which stacks does this new advisory hit?" is a reverse lookup that per-query mode cannot answer without re-querying everything ([02](research/02-matching-and-data-model.md)).
- `querybatch` returns only IDs, so each hit needs a second call, and the 1,000-query cap is observed, not documented ([01](research/01-data-sources.md)).

**Engineering cost of this choice:** a download per ecosystem (npm 223 MB, PyPI 38 MB, Go 13 MB, crates.io 4 MB, measured in [02](research/02-matching-and-data-model.md)), our own version evaluator, and storage in PostgreSQL.

**The one place OSV's API is used:** the daily drift workflow in CI compares our evaluator with `POST /v1/query` on a fixed sample of public packages. It sends no user data. The privacy side is Erich's decision D17; the architecture assumes his answer is the recommended (a).

### 2. Who can be scanned for header grades: Erich decides

This is ethical in nature: StackWatch would trigger public scans of other people's websites on a user's behalf ([01](research/01-data-sources.md)).

**The case for [06](research/06-security-and-privacy.md)'s option** (one-off scans of any public host, DNS TXT verification only for monitoring and alerts), at its strongest: it matches what MDN already allows anyone to do publicly, so a one-off scan through StackWatch reveals nothing a visitor to MDN couldn't learn; and requiring verification for anything recurring still keeps StackWatch from becoming a recurring recon or monitoring tool for sites the user doesn't control.

**The case for [01](research/01-data-sources.md)'s option A** (verify ownership before any scan):
- It matches the README's promise, "websites you own".
- StackWatch never leaves a scan record in a third party's public history, and holds no list linking users to third-party domains.
- v1 gets one code path instead of two: every site is verified, then monitored.

**Our recommendation for v1: 01's option A**, using DNS TXT only (never a file at a well-known path, which would bring SSRF back, [06](research/06-security-and-privacy.md)). 06's option can follow in v1.1 if users ask; it adds a second path with per-host caching and per-user quotas, an estimated 6 hours. Site grading is the last work package in v1, so a late decision does not hold up the rest.

### 3. Logout: a `200` page with `Clear-Site-Data`, then on to the identity instance

**Settlement (architect):**

1. `POST /logout`, CSRF-checked. The handler deletes the session and its `session_owner` row. The provider's end-session endpoint comes from discovery.
2. The response is `200` with `Clear-Site-Data: "cache", "storage"`, an explicitly expired `__Host-` session cookie (`Max-Age=0`, `Path=/`, `Secure`), `Cache-Control: no-store` and `Referrer-Policy: no-referrer`.
3. The page loads `/static/logout.js`, which deletes Cache Storage and clears `localStorage`, then sends the browser to Authentik's end-session URL. A visible "Continue" link and a `<noscript>` meta refresh do the same without script. No inline script is needed, so the strict CSP stands.
4. **End-session return.** Authentik 2026.8.7 requires an ID token hint if the caller supplies a post-logout redirect URI. StackWatch uses the bare end-session endpoint on the issuer origin to keep tokens out of logout URLs and sessions. The dedicated provider's invalidation flow signs the user out, then redirects to the fixed StackWatch home URL. Verify that sequence in the browser before rollout.

**Why:**
- [06](research/06-security-and-privacy.md) and [09](research/09-pwa.md) agree on the `200` page; only [03](research/03-rust-web-stack.md) uses a `303`.
- [09](research/09-pwa.md) could not confirm that browsers honour `Clear-Site-Data` on a redirect. MDN's compatibility data, as cited in 09, lists support in Chrome 61, Firefox 63 and Safari 17. That a final `200` response is the safer place for it is our reading, not a tested fact; the three-browser logout check before release (testing approach) verifies it.
- Never send `"cookies"`: it would clear cookies on every `dautel.io` subdomain ([06](research/06-security-and-privacy.md), [09](research/09-pwa.md)).
- The extra hop costs one page load at logout, which is rare.

### 4. Resources you cannot see return `404`

**Settlement (architect):** in the one authorization layer:
- A resource you are not allowed to know about is `404`, identical to the response for an unknown path: another team's stack, finding or site, and every Agents page route for anyone who is not a signed-in admin.
- An action on a resource you can see but may not perform is `403`: a viewer trying to edit their own team's stack.
- An admin whose session lacks a fresh MFA sign-in is sent to step-up sign-in, not refused.

With the Agents page on its own hostname (see components), the public host has no `/agents` routes at all, so it returns a plain `404`; on the agents host, the same rule applies behind Pangolin login.

**Why:** [07](research/07-agent-console.md) and [08](research/08-ux-and-design-system.md) propose `404` so the page does not reveal it exists; [10](research/10-testing-and-ci.md) already expects `404` for cross-tenant reads, so one rule covers both. [10](research/10-testing-and-ci.md)'s Agents test changes from `403` to `404` and checks that the 404 is byte-identical (status, headers, body) to the 404 for a random path.

### 5. Tenant model: every stack belongs to a team

**Settlement (architect):** [06](research/06-security-and-privacy.md)'s model. `stack.team_id` is `NOT NULL`. At first sign-in each user gets one personal team (`team.kind = 'personal'`) with that user as its only member and owner. Sharing means creating a shared team and moving the stack into it.

**Why:**
- One membership rule serves authorization in code and row-level security in PostgreSQL. [02](research/02-matching-and-data-model.md)'s "owner user or team, exactly one" doubles every policy and every query path, and doubles the chance of a missed branch.
- Alert recipients, roles and deletion all work the same way for personal and shared stacks.

**Rules:** a personal team can't take other members or become shared; a personal team is deleted with its user; the last owner of a shared team can't leave or be demoted ([06](research/06-security-and-privacy.md)).

### 6. Account deletion: immediate hard delete in the app, then Authentik's unenrollment flow

**Settlement (architect), mechanics:**

1. **Preconditions.** The user owns no shared team that has other members (transfer or delete it first, as [08](research/08-ux-and-design-system.md) shows), and the session has a fresh sign-in (step-up, within 5 minutes).
2. **One transaction, through `app.delete_account(actor_hash)`:**
   - delete every server-side session of the user, found through `session_owner`, so all devices are signed out ([ASVS 7.4.2](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x16-V7-Session-Management.md));
   - in `audit_event`, replace every occurrence of the user's ID, in `actor`, in `target` and inside `details`, with `actor_hash`, an HMAC-SHA256 of the user ID keyed with a **server-side pepper** held in a Kubernetes Secret and never stored in the database. Audit events store user IDs, never names or email addresses, so after this step nothing in them points to the person. `audit_event` has no foreign keys, so nothing cascades from it. A test checks that no copy of the user ID survives in any column;
   - delete the `app_user` row. Cascades remove memberships, the personal team and its stacks, items, imports, sites, findings, alerts, notifications, email addresses and preferences. References from shared-team rows (`finding.ack_by`, `invite.created_by`, `invite.accepted_by`, `stack_import.created_by`) are `ON DELETE SET NULL`, so other members keep their data.
3. **Hand-off.** A `200` page, as for logout, clears site data and sends the browser to the unenrollment flow in the identity instance ([04-identity-setup](research/04-identity-setup.md), section 4.8), which deletes the Authentik account.

**Why:** [08](research/08-ux-and-design-system.md)'s copy says "You cannot undo it", and [06](research/06-security-and-privacy.md) has deletion remove the data. [02](research/02-matching-and-data-model.md)'s `deleted_at` column and grace period would keep a leaving user's data and need a restore path, which v1 does not need, so we drop it. StackWatch data goes first, as both [04-identity-setup](research/04-identity-setup.md) and [06](research/06-security-and-privacy.md) require. The internet-facing web pod gets no Authentik API token. The only token that can delete identity accounts belongs to the weekly orphan-account check, which runs as a separate CronJob with no inbound path (N3).

**Two consequences are Erich's to decide**, because each keeps personal data after a deletion request: the Authentik account gap (N3) and the pseudonymous audit record (N4). How long backups keep deleted data is also his (D33, proposed 30 days).

## >_ Approve-to-production path (D41): Erich decides

**v1 does not build Approve.** It does not install the GitHub App or deploy its key. In v1 the Agents page shows a proposed change and its diff, and the admin applies it as an ordinary pull request ([08](research/08-ux-and-design-system.md), "Approval is off"). Approve returns as a later change once Erich decides D4, D41 and D45 and the admin MFA check passes at deployment verification.

For that later change, the path we recommend is **(a), two human merges**:

1. Admin **Approve**, after a fresh WebAuthn sign-in, opens a pull request on `agent/<proposal-id>` through a GitHub App installed on this repository only. It never commits to `main` ([07](research/07-agent-console.md)).
2. CI runs; Erich reviews as code owner and merges on GitHub. The `main` ruleset already requires this.
3. The merge builds, attests and opens a promotion pull request carrying only the new image digest in the private GitOps repository ([05](research/05-hosting-and-delivery.md)).
4. Erich merges the promotion pull request. That merge is the production approval under P10, and Flux deploys. Under the deployment model, DIO writes and verifies the handoff; Erich's infrastructure agent deploys.

Option (b) would remove his separate approval of final deployments, which the decision rights give to him. The same path serves every release, agent-made or not.

## >_ Architecture

### Components and boundaries

| Component | Runs as | Does | Holds (secrets) | Never does |
| --- | --- | --- | --- | --- |
| **web** | Deployment, 1 replica, `stackwatch serve` | Public pages and htmx fragments, sign-in, stacks, imports, findings, teams, sites UI, account, `/manifest.webmanifest`, `/sw.js` | OIDC client secret, session key, database role `sw_web`, the audit pepper | Fetch feeds, send mail, read across tenants, call Claude or GitHub |
| **worker** | Deployment, 1 replica, strategy `Recreate`, `stackwatch worker` | Scheduler (Tokio intervals with PostgreSQL advisory locks, [03](research/03-rust-web-stack.md)), ingest, match queue, Observatory scans and DNS TXT checks, alert and email delivery, retention clean-up | Database role `sw_worker`, mail credentials | Serve anything but `/healthz`, `/readyz`, `/metrics` on an internal port |
| **agents** | Deployment, 1 replica, `stackwatch agents`, on its own hostname (Erich names it, N2) behind Pangolin login | Admin Agents page: list agents, chat through the Claude Messages API with SSE relay, store and show proposals from the `propose_change` tool | Its own OIDC client secret and session key, database role `sw_agents`, Anthropic key, agent definitions | Read user data; give the model any token; write to GitHub (no GitHub credential in v1) |
| **migrate** | Job named per image digest, `stackwatch migrate` | SQLx migrations and the session store's migrations, backward compatible | Database role `sw_migrator` | Run at pod start |
| **orphan-check** | Weekly CronJob, `stackwatch orphan-check` (N3), production only | Deletes Authentik External users left behind after an account deletion, behind a circuit breaker | Database role `sw_orphan`, a narrowly scoped Authentik API token | Run in staging; delete anything when its breaker trips; accept inbound connections; read anything but the identity view and its own `job_run` rows |
| **offsite-copy** | Daily CronJob in the `stackwatch` namespace, running the encrypting copy tool chosen in WP14, pinned by digest (D33) | Copies both databases' backups from the primary store to the off-site store, encrypting before upload | Read credential for the primary store, the backup encryption key, the off-site store credential | Accept inbound connections; reach the databases; send anything unencrypted off site |
| **PostgreSQL** | CloudNativePG cluster, 1 instance, in the app namespace | All StackWatch data, in five schemas | Its own credentials | Share a cluster, role or backup path with any other system |
| **Authentik** | Server and worker plus their own CloudNativePG cluster, in their own namespace ([04-identity-setup](research/04-identity-setup.md)) | Sign-in with Google, GitHub and Microsoft Entra ID; enrollment; admin WebAuthn; unenrollment | Its own secret key, source client secrets, its own age key | Act as identity provider for anything but StackWatch's own clients; connect to Pangolin as an IdP |

One binary, built once, keeps the build and dependency set single. Three Deployments give each process only the secrets and network paths it needs: the internet-facing web process holds no model, GitHub or mail credential; the worker has no inbound path; the agents process sees no user data and sits behind two sign-ins (Pangolin's, then StackWatch's admin with WebAuthn). This differs from [03](research/03-rust-web-stack.md), which ran everything in one pod.

The agents process still holds the Anthropic key in a pod reachable from the internet behind Pangolin login. Whether that residual risk is acceptable, or the page should be reachable only by port-forward, is Erich's decision N2.

### Diagram

```mermaid
flowchart LR
  U["Browser or installed PWA"]
  ADM["Admin browser"]
  subgraph EDGE["Public edge"]
    P["Pangolin: TLS, routing, admin path blocks"]
  end
  subgraph K3S["Homelab k3s, managed by Flux"]
    N["Newt connector, dedicated to StackWatch"]
    subgraph APP["Namespace stackwatch, default-deny"]
      W["web"]
      AG["agents"]
      WK["worker"]
      MJ["migrate Job"]
      OC["orphan-check CronJob, production only"]
      OSC["offsite-copy CronJob"]
      DB[("PostgreSQL, CloudNativePG")]
    end
    subgraph IDN["Namespace stackwatch-identity, default-deny"]
      AS["Authentik server"]
      AW["Authentik worker"]
      ADB[("PostgreSQL, own cluster")]
    end
  end
  subgraph EXT["Public internet"]
    SRC["CISA KEV, OSV export bucket, endoflife.date"]
    OBS["MDN HTTP Observatory"]
    RES["Fixed public DNS resolver, DoT or DoH"]
    MAIL["Mail provider, SMTP submission"]
    AI["Claude Messages API"]
    GH["GitHub, public repository reads"]
    IDP["Google, GitHub, Microsoft sign-in"]
    OFF[("Off-site backup store, encrypted copies")]
  end
  BS[("Primary backup store, ours")]
  U -->|"stackwatch.dautel.io"| P
  U -->|"login.stackwatch.dautel.io"| P
  ADM -->|"agents host, Pangolin login on"| P
  P -->|"tunnel"| N
  N --> W
  N --> AG
  N --> AS
  W --> DB
  AG --> DB
  WK --> DB
  MJ --> DB
  OC --> DB
  OC -.->|"Authentik API via the public login host"| P
  AS --> ADB
  AW --> ADB
  DB --> BS
  ADB --> BS
  OSC --> BS
  OSC -->|"encrypted before upload"| OFF
  W -.->|"OIDC via the public login host"| P
  AG -.->|"OIDC via the public login host"| P
  WK --> SRC
  WK --> OBS
  WK --> RES
  WK --> MAIL
  AG --> AI
  AG --> GH
  AS --> IDP
```

Release path ([05](research/05-hosting-and-delivery.md)):

```mermaid
flowchart LR
  PR["Pull request"] --> CI["CI: ci-gate"]
  CI --> M["Merge to main, Erich as code owner"]
  M --> B["Build musl image, push to GHCR by digest, attest"]
  B --> PP["Promotion PR in private GitOps repo, digest only"]
  PP --> E["Erich merges: production approval"]
  E --> F["Flux: migrate Job for this digest, then rollout"]
```

### Data model

A current PostgreSQL major version that the cluster's CloudNativePG supports, chosen in WP14; CI's service container matches it ([10](research/10-testing-and-ci.md)). User-owned rows use random UUIDs (v4); catalog rows use `bigint` identity keys ([02](research/02-matching-and-data-model.md)). Authorization, not key obscurity, protects every row.

**Schemas and roles**

| Schema | Holds | `sw_web` | `sw_worker` | `sw_agents` |
| --- | --- | --- | --- | --- |
| `app` | Tenant data; row-level security forced on every table | DML, through RLS; `EXECUTE` on the named functions below | Access through policies written for `sw_worker` only, on the tables it needs | None |
| `catalog` | Public source data, no tenant | `SELECT` | DML | None |
| `ops` | `match_job` queue, `job_run` | `EXECUTE` on `ops.enqueue_match` only; no direct table access | DML | None |
| `sessions` | `tower-sessions` store for web, `session_owner` | DML | None | None |
| `agents` | Agents sessions, `agent_proposal`, `agent_audit` | None | None | DML |

`sw_migrator` owns every table, has `BYPASSRLS`, and is used only by the migrate Job and as the owner of the `security definer` functions. A fifth role, `sw_orphan`, has `SELECT` on one view, `app.v_identity_subjects (idp_issuer, idp_subject, created_at)`, plus `INSERT` and `SELECT` on `ops.job_run` to record and compare its run counts, and nothing else; only the orphan-account check uses it (N3). `TEMP` on the database is revoked from `PUBLIC` and granted to no application role.

**`app` schema**

| Table | Key and main columns |
| --- | --- |
| `app_user` | `id`; unique `(idp_issuer, idp_subject)`; `display_name`; `created_at`, `last_login_at`. Sign-in email and credentials stay with the identity service. No `deleted_at` |
| `email_address` | `id`; `user_id`; `address`; `verified_at`; `token_hash`, `token_expires_at`. One per user in v1 |
| `team` | `id`; `name`; `kind` (`personal` or `shared`); `personal_owner_id` unique when set |
| `team_member` | primary key `(team_id, user_id)`; `role` (`owner`, `editor`, `viewer`) |
| `invite` | `id`; `team_id`; `role`; `token_hash` (128-bit token, single use); `expires_at`; `created_by`, `accepted_by` (set null on user delete); `revoked_at`. Link only in v1 |
| `stack` | `id`; `team_id` not null; `name`; unique `(team_id, name)` |
| `stack_item` | `id`; `stack_id`; `kind` (`package` or `product`); `ecosystem` (empty for products); `package_key` (the name normalised per its purl type, PyPI per PEP 503); `product_id` (catalog products only: typed products and mapped Docker images); `item_key` (`package_key` for packages; `product_id`, or the normalised image repository when unmatched, for products); `raw_name`; `version_spec`; `version_resolved`; `version_key` (`version_resolved`, else `version_spec`, else empty); `resolution` (`pinned`, `locked`, `range`, `unknown`); `scope`; `source_key` (manual, or the import kind and label it came from); `import_id`; `first_evaluated_at`; `evaluated_with` (evaluator version); `removed_at`. Unique `(stack_id, kind, ecosystem, item_key, scope, version_key) WHERE removed_at IS NULL`, so one stack can hold several versions of one npm package (nested lockfile duplicates) or several tags of one image; index on `(ecosystem, package_key)` |
| `stack_import` | `id`; `stack_id`; `kind`; `source_key`; `baseline` (true for a stack's first import); `input_sha256`; counts; `warnings` jsonb; `created_by` (set null). Never the raw file |
| `site` | `id`; `stack_id`; `hostname`; `verify_token`; `verified_at`; `last_verified_check_at` |
| `site_scan` | `id`; `site_id`; `scanned_at`; `algorithm_version`; `grade`; `score`; `tests_passed`, `tests_failed`; `details_url` |
| `finding` | `id`; unique `(stack_item_id, kind, subject_key)`; `kind` (`malware`, `kev`, `vuln`, `eol`); `state` (`open`, `acknowledged`, `resolved`); `confidence` (`version_matched` or `product_only`); `evidence` jsonb; `baseline` (set once, when the finding is created, by the rule under "Finding lifecycle"); `summarised_at`; `first_seen_at`; `resolved_at`, `resolved_reason`; `ack_note`, `ack_by` (set null) |
| `alert` | `id`; `finding_id` (null for a summary); `stack_id`; `event` (`opened`, `escalated_to_kev`, `eol_soon`, `eol_reached`, `resolved`, `reopened`, `baseline_summary`); unique `dedupe_key` |
| `alert_preference` | primary key `user_id`; kinds to alert; `eol_lead_days` (default 90); `delivery` (`immediate` or `digest`) |
| `notification` | `id`; unique `(alert_id, user_id, channel)`; `status`; `attempts`; `next_attempt_at`; `sent_at`. Also used for verification mail |
| `audit_event` | `id` bigint; `at`; `actor` (user ID, or the peppered hash after deletion); `team_id`; `action`; `target`; `details`. User IDs only, never names or addresses. No foreign keys; insert-only grants for `sw_web` and `sw_worker`; only `app.delete_account` rewrites rows |

**`catalog` schema:** `product` and `product_identifier` (scheme, namespace, value unique; confidence `curated`, `declared` or `suggested`; reviewer and date), `osv_vuln`, `osv_alias`, `osv_affected` (index on `(ecosystem, package_key)`), `osv_watermark`, `kev_entry` (with `removed_at`), `eol_product`, `eol_release`, `vuln_group` and `vuln_group_member`, `source_run` (with `kind`: `bootstrap`, `incremental` or `reconcile`), and `data_source` (name, license, attribution link). Columns follow [02](research/02-matching-and-data-model.md). We store no OSV `details` text; we link to `osv.dev/<id>`. `osv_vuln`, `kev_entry` and `eol_release` record `introduced_by_run`, the `source_run` that first stored them, which the baseline rule reads. The curated KEV product map is public data, kept in the repository as a reviewed CSV and loaded by migration.

**`ops` schema:** `match_job` with a unique key `(subject_kind, subject_key)` (`package` with `(ecosystem, package_key)`, or `product` with `item_key`), a `generation` counter, `enqueued_at` and `attempts`. It carries no baseline flag; baseline is decided per finding.
- **Enqueue** (web through `ops.enqueue_match`, worker directly): `INSERT ... ON CONFLICT (subject_kind, subject_key) DO UPDATE SET generation = ops.match_job.generation + 1, enqueued_at = now()`. A burst of changes to one package stays one row.
- **Consumer: a single serial loop.** One loop in the worker consumes the queue, under one advisory lock, so even when two worker pods overlap only one job is ever in flight. It reads the oldest row (no row lock needed), remembers its `generation`, evaluates, then runs `DELETE ... WHERE subject_kind = $1 AND subject_key = $2 AND generation = $claimed`. If a change arrived while it worked, the generation has moved on, the delete removes nothing, and the row is evaluated again. If the worker dies mid-job, the row is still there and is picked up on restart. No change is lost, and no lease is needed.
- `job_run` records each scheduled run (job, start, end, outcome, ETag, `details` jsonb: counts, dry-run flag, configuration fingerprint). Its outcome can be `aborted`, which the orphan check's circuit breaker writes.

**`sessions` schema:** the `tower-sessions` PostgreSQL store ([03](research/03-rust-web-stack.md)) and `session_owner (session_id primary key, user_id references app.app_user on delete cascade, created_at)`.
- **Writing it.** A thin wrapper around the store's `SessionStore` writes `session_owner` in its `create` and `save` (reading the user ID from the session record, once the record has one) and deletes it in `delete`. So every ID change through `cycle_id`, every logout and every expiry clean-up keeps the two in step without handler code. WP3 confirms the store's ID lifecycle (which calls `cycle_id` makes on the store) before relying on it.
- **Migrations.** The store's own `migrate()` runs in the migrate Job, never at web start.
- It lets deletion and "sign out everywhere" end every session of a user.

**`agents` schema:** separate sessions for the agents host, `agent_proposal` and `agent_audit` as in [07](research/07-agent-console.md). Only `sw_agents` can touch it. No RLS tenant: one admin group.

**Row-level security**
- Every web transaction starts with `set_config('app.user_id', $1, true)`, so the value can't outlive the transaction on a pooled connection. When it is unset, every policy denies.
- `app.my_team_ids()` returns the team IDs of `app.user_id`. Policies use `team_id in (select app.my_team_ids())`, which PostgreSQL evaluates once per query, and which avoids policy recursion on `team_member`. Child tables reach their team through `app.can_read_stack(stack_id)`.
- **Bootstrap functions** for the steps that run before membership exists. Every `security definer` function in this design (the ones listed below) follows the same rules:
  - owned by `sw_migrator`; `set search_path = pg_catalog, app, pg_temp`, with `pg_temp` explicitly last;
  - every table, function and operator reference inside is schema-qualified (`app.team_member`, not `team_member`);
  - `EXECUTE` revoked from `PUBLIC` and granted to the one role that needs it (`sw_web`, except where stated);
  - bodies kept to the minimum: one purpose each, no dynamic SQL;
  - each has its own tests, including one that creates a temporary table with the name of an `app` table (as a superuser in the test, since no application role has `TEMP`) and shows the function's result does not change;
  - the security review at P09 step 14 reads each function.

  The functions:
  - `app.upsert_login(iss, sub)`: finds or creates the user and, on first sign-in, the personal team and its membership; returns the user ID.
  - `app.accept_invite(token_hash)`: checks the invite is live, adds `app.user_id` with the invite's role, marks it accepted.
  - `app.verify_email(token_hash)`: marks the matching address verified.
  - `app.my_team_ids()` and `app.can_read_stack(stack_id)`: the policy helpers.
  - `app.delete_account(actor_hash)` and `app.end_my_sessions()`: deletion and "sign out everywhere".
  - `ops.enqueue_match(subject_kind, subject_key)`: the only way web touches the match queue.

  The view `app.v_identity_subjects` is owned by `sw_migrator` and returns only issuer, subject and creation time for every user; it exists for the orphan-account check and is granted to `sw_orphan` alone.
- RLS enforces membership. Roles (owner, editor, viewer) are enforced in code, in the one authorization layer.
- No unique constraint spans tenants, to avoid the covert channel [06](research/06-security-and-privacy.md) names.
- **Performance check.** `security definer` functions are not inlined into the query plan. WP5 measures the findings list for a stack of 5,000 items; if it is too slow, the fallback is to copy `team_id` onto `stack_item` and `finding`, kept consistent by a composite foreign key with `ON UPDATE CASCADE`.

**Retention (proposals; final numbers are Erich's privacy decision):** catalog current state only; `source_run` 90 days; resolved findings, alerts and notifications 13 months ([02](research/02-matching-and-data-model.md)); removed items 13 months; expired sessions daily; security logs 30 days; backups 30 days; audit events per N4.

### Request path

1. The browser connects to `stackwatch.dautel.io`. Pangolin ends TLS and forwards through the tunnel to a Newt connector dedicated to StackWatch, which reaches the web Service on port 8080.
2. The public and Agents routers share these layers, outermost first: security headers; canonical error responses; panic catching; a 30-second service timeout; and an explicit access policy for every route before its handler runs. The service timeout covers body extraction while the service is producing a response. Every public and internal listener uses Hyper's 10-second HTTP/1 header-read deadline before the router, including each new request on a keep-alive connection. The first production route that reads a request body adds a non-buffering transfer deadline and per-route limits (256 KiB on paste routes, 10 MiB on lockfile upload). The body controls run inside the service timeout. Session loading establishes the principal before authorization. Add rate limiting using the address from the trusted proxy hop (a custom extractor, [03](research/03-rust-web-stack.md)), plus per-user keys once signed in, and CSRF checks (`Sec-Fetch-Site`, `Origin` and a per-session synchronizer token, [06](research/06-security-and-privacy.md)). Keep request IDs internal to tracing and out of canonical 404 responses.
3. The handler opens a transaction, sets `app.user_id`, queries through repository functions that take a `TeamId` from the session, renders an Askama template and returns a full page or, with `HX-Request: true`, a fragment.
4. Signed-in pages send `Cache-Control: no-store`. Static files under `/static/` are hash-named and `immutable`.

**Headers on every HTML response.** The CSP from [03](research/03-rust-web-stack.md) and [06](research/06-security-and-privacy.md), which now agree:

```text
default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self';
connect-src 'self'; manifest-src 'self'; worker-src 'self';
form-action 'self' https://login.stackwatch.dautel.io; frame-ancestors 'none';
base-uri 'none'; object-src 'none'
```

Plus HSTS for one year, `X-Content-Type-Options: nosniff`, `Referrer-Policy: strict-origin-when-cross-origin` (`no-referrer` on logout and deletion pages) and `Cross-Origin-Opener-Policy: same-origin`. htmx 2.0.11 is vendored and configured by meta tag with `allowEval`, `allowScriptTags`, `includeIndicatorStyles` and `historyCacheSize` off or zero ([03](research/03-rust-web-stack.md), [06](research/06-security-and-privacy.md), [08](research/08-ux-and-design-system.md)). The agents host sends the same policy.

### Sign-in and authorization flow

```mermaid
sequenceDiagram
  participant B as Browser
  participant W as StackWatch web
  participant A as Authentik (login host)
  participant S as Google, GitHub or Entra
  B->>W: GET /login
  W->>W: pre-login session with state, nonce and PKCE verifier
  W-->>B: 303 to authorize (openid profile, S256 PKCE)
  B->>A: authorize
  A-->>B: sign-in page with social and email options
  alt GitHub, Google or Microsoft
    B->>S: sign in upstream
    S-->>A: callback
    A->>A: first sign-in enrolls an External user in stackwatch-users
  else Email and password
    B->>A: create an account or sign in
    A->>A: check password and verify the address for new accounts
  end
  A-->>B: 302 to /auth/callback with code and state
  B->>W: GET /auth/callback
  W->>A: token request with code and PKCE verifier
  A-->>W: ID token, RS256
  W->>W: verify iss, aud, nonce, exp and at_hash, then key on iss plus sub
  W->>W: app.upsert_login, cycle session ID, write session_owner
  W-->>B: 303 to /stack, or to /onboarding/email if no verified address
```

- **Identity.** The public app uses one OIDC client and keys accounts by `(iss, sub)`. It requests `openid profile`. Authentik omits the email claim and discards email from upstream social sources (D2). Authentik holds local passwords and verified sign-in addresses. Each local or social identity gets its own subject. Sharing an email address never links accounts. The user separately chooses an alert address, which the worker verifies with a single-use link (128-bit token, hashed at rest, 24 hours).
- **Sign-in page.** StackWatch opens the branded Authentik page at `login.stackwatch.dautel.io`. It offers GitHub, Google and Microsoft for sign-in or account creation, plus separate actions to create an account with email and to sign in with email. A returning email user can request password recovery there.
- **Session.** Server-side in PostgreSQL. Cookie `__Host-`, `Secure` from configuration, `HttpOnly`, `SameSite=Lax`. 1 hour idle and 24 hours absolute ([06](research/06-security-and-privacy.md)). The access token is dropped after sign-in. No refresh token is issued. The account page offers "Sign out everywhere".
- **Quotas until the email is verified:** one stack, 50 items, no sites, no alerts. After: 20 stacks, 5,000 items per import ([02](research/02-matching-and-data-model.md)), 5 sites per team, 10 imports an hour. Starting numbers to tune.
- **Step-up.** Account deletion (and Approve, when it exists) sends the user to authorize with `prompt=login` and checks that `auth_time` is within **5 minutes** of the confirming request.
- **Admin (agents host).** The agents process is a second OIDC client in the StackWatch identity instance, bound to `stackwatch-admins` only (part of N2). A session is admin when the groups claim holds `stackwatch-admins` and `amr` holds the MFA entry from the WebAuthn stage ([04-identity-setup](research/04-identity-setup.md), section 4.9). Admin sessions last 15 minutes idle and 12 hours absolute. **Removing someone from `stackwatch-admins` takes effect at their next sign-in or step-up**, which is at most 12 hours later and within 15 minutes if they are idle; Erich can end it at once by deleting that admin's agents sessions. The app can't check group membership on every request without an Authentik API token, which the agents pod does not get, so this lag of up to 12 hours is part of N2's residual risk for Erich.
- **JWKS.** Provider metadata is cached and refreshed hourly, with one rediscovery on an unknown `kid` ([03](research/03-rust-web-stack.md)). Only RS256 is accepted.
- **Staging OIDC dependency.** The original `openidconnect` choice brings in `chrono`, which [RustSec flags as unmaintained](https://rustsec.org/advisories/RUSTSEC-2026-0543.html). The opt-in staging implementation pins `jwtf-proto` `0.0.1-alpha.2` behind the app's HTTPS transport. The registry publishes the source archive and checksum. The package metadata lacks a source repository URL. Review the prerelease dependency before enabling public sign-in. The resolved graph needs no advisory exception.

#### Email and password launch requirements

Authentik owns separate public enrollment, verification and recovery flows for ordinary External users under `stackwatch/local`. A new local account joins `stackwatch-users` and becomes eligible for app OIDC only after email verification. Recovery is scoped to verified local accounts. Public flows never enroll privileged users or change their credentials. The operator sign-in and Agents admission gates continue to apply.

Before enabling the email option, verify on the deployment that:

- The dedicated Authentik instance delivers verification and reset mail through the approved authenticated SMTP relay. Limit egress to that relay and its configured port. The links are HTTPS on the public login host, single-use and time-limited. Exercise new signup, repeat email sign-in and password reset with a test mailbox.
- Sign-up and recovery return a generic confirmation that does not reveal whether an address belongs to a local, social or privileged account. Apply rate limits to sign-in, enrollment, recovery and mail dispatch. Confirm that failed delivery leaves unverified accounts ineligible and that expired or used links cannot activate an account or change a password.
- The public edge serves the required Authentik flow and OIDC routes while the private operator and Agents gates hold. Confirm that a verified local account reaches the app as an ordinary user, that the app never receives sign-in email or credentials, and that sign-in and recovery cannot merge or admit social or privileged accounts through the local flow.

### Ingest and matching, per source

All outbound calls use one `reqwest` client per process: rustls, no redirects (except endoflife.date, below), connect and total timeouts, the User-Agent from [01](research/01-data-sources.md), and a base URL from configuration so tests can point it at wiremock ([10](research/10-testing-and-ci.md)). Each source keeps a validated last good copy; a failed fetch never closes a finding and never produces a clean state.

| Source | Cadence | Fetch | Validate and store | Freshness window |
| --- | --- | --- | --- | --- |
| CISA KEV | Every 60 min | Conditional GET with `If-Modified-Since` | Schema check, `count` equals array length, refuse a snapshot 10% smaller than the last good one; diff by `cveID`; upsert; a removed ID sets `removed_at` and raises an operator alert, never an automatic close | 3 hours |
| OSV (npm, PyPI, Go, crates.io) | Bootstrap once, then every 60 min per ecosystem; full re-download weekly | `all.zip` streamed to a scratch volume; then `Range` reads of `modified_id.csv` from the top until **2 hours behind** the watermark (an overlap, because the docs don't say the file is written after the records, [02](research/02-matching-and-data-model.md)); then `<ID>.json` per changed record | Upsert on `id` with a `modified` guard, one transaction per record; aliases merged into `vuln_group` by union-find; watermark moves only after a clean run; the weekly reconcile upserts everything and flags records that vanished for review; withdrawn records close findings with reason `withdrawn` | 3 hours |
| endoflife.date | Every 6 hours | `/api/v1/products/full` with `If-None-Match`; follow redirects within the same host | Upsert products, releases and identifiers (as `declared`); store `eol_from` and compute "is end of life today" at evaluation time ([01](research/01-data-sources.md)) | 24 hours |
| MDN Observatory | On verification, then weekly per site | `POST /api/v2/scan` only; no dependency on the undocumented `GET /analyze` | Hostname checks below; at most one scan per host per 60 seconds, one at a time globally; store grade, score, test counts and `details_url`; mark grade changes caused by a new `algorithm_version` | 14 days |
| DNS TXT ownership | On request, then monthly | TXT lookup of `_stackwatch-verify.<host>` through the fixed public resolver | A lapsed record stops scans and says so | n/a |

**User-supplied hostnames.** A hostname must parse as a DNS name with a registrable domain under the Public Suffix List (no IPs, ports, paths, single labels or bare public suffixes). It is resolved only through one fixed public resolver over DNS-over-TLS or DNS-over-HTTPS, chosen through P42, with an egress rule to that resolver's published address. The cluster resolver is never used for user input, so a user can't probe internal names. Every failure (no such name, private address, refused, timeout) gets the same message: "We could not verify this site." The Rust resolver crate and its DoT or DoH support are confirmed when the lockfile is cut.

When a source is older than its freshness window, affected items show "Partly checked" and the mint "No known issues" state is not shown ([08](research/08-ux-and-design-system.md)).

**Matching.** One Rust function, `evaluate(item, advisory) -> affected | not_affected | cannot_evaluate`, serves both directions. Work comes from `ops.match_job`, consumed by the single serial loop described under the `ops` schema and keyed by package or product, so each distinct package is evaluated once per change, whatever triggered it ([02](research/02-matching-and-data-model.md)).

- **Versions.** Ordering only (`>= introduced`, `< fixed`, `<= last_affected`), never range-satisfaction helpers: `semver` for npm, Go and crates.io; `pep440_rs` for PyPI; Go versions normalised for the `v` prefix and pseudo-versions (to verify in the build). **A version range from `package.json` alone is `cannot_evaluate`**, shown as "Partly checked: add your lockfile", never "not affected". Specs are classified as exact or not by parsing with `semver`; we don't evaluate npm ranges, so `nodejs-semver` and a `range_overlap` confidence are dropped. Maven, NuGet, RubyGems and Packagist show "Not checked yet".
- **Malicious packages** (OSV `MAL-` IDs): kind `malware` when the package matches and, where the report lists versions, the version matches.
- **KEV.** Version-evaluated when a KEV CVE is in the `vuln_group` of an OSV record that affects the item: the finding is upgraded and one "now actively exploited" alert is sent. Product-level otherwise, through the curated `kev` mapping (vendor and product both agree; generic names go to a human), worded "This product is in CISA's exploited list. Check your version against the vendor advisory" ([02](research/02-matching-and-data-model.md), [08](research/08-ux-and-design-system.md)). A name-only guess never creates a finding.
- **End of life.** The longest cycle name that equals or is a dotted prefix of the version ([02](research/02-matching-and-data-model.md)), with per-product rules in a reviewed file. Docker images get end-of-life checks only, through `pkg:docker` identifiers.
- **Ranks** (the item shows its highest; [08](research/08-ux-and-design-system.md)): 1 malicious package, 2 actively exploited, 3 known vulnerability, 4 end of life, 5 end of life soon, 6 no known issues, 7 unknown. Malicious ranks first because the package may already be running in the user's builds. The README's alert list gains "a package you use is published as malicious" when it works.

**Finding lifecycle.**
- **Item identity.** An item is one version of one package, or one tag of one product, in one stack and scope (the unique key on `stack_item`). A lockfile that installs `lodash` 4.17.15 at the root and 4.17.21 nested under another package gives two items; a compose file with `postgres:15` and `postgres:16` gives two items. Two install locations with the same version are one item.
- **Re-import.** An import reconciles with the stack's live items from the same `source_key`, group by group, where a group is `(ecosystem, package_key, scope)` for packages and `(item_key, scope)` for products:
  - a version present before and after keeps its item, its findings and their acknowledgements;
  - if the group had exactly one live version and the import has exactly one different version, that is a pure version change: the item keeps its ID and acknowledgements and gets the new version in place, and findings that no longer apply are resolved with reason `version_changed`;
  - otherwise each new version becomes a new item, and each old version that is gone gets `removed_at`, with its findings resolved with reason `item_removed`.
  Items added by hand are never removed by an import. The unique key ignores removed items, so a version can come back as a new item. The preview shows added, updated and removed items before the user confirms.
- **Acknowledgements** stay on a finding while it still applies, including after a version change.
- **Baseline findings.** Whether a new finding is baseline is decided once, when the finding is created, never per job. A finding is baseline when any of these is true:
  1. its item came from a baseline import (a stack's first import) and has not yet been evaluated (`first_evaluated_at` is empty);
  2. the advisory, KEV entry or end-of-life release that produced it was first stored by a `bootstrap` source run (`introduced_by_run`), which covers the first ingest of a source and an ecosystem added later;
  3. the item was last evaluated by an older evaluator (`evaluated_with` is set and lower than the current evaluator version) **and** the advisory, KEV entry or end-of-life release was stored before that evaluator version's re-evaluation run started (its `introduced_by_run` is older than the start of that run, recorded in `job_run`). An advisory that arrives during or after the re-evaluation alerts as usual. An evaluator change is the only trigger that enqueues every package at once.

  After each evaluation the worker sets `first_evaluated_at` (if empty) and `evaluated_with`. Baseline findings send no per-finding alert. A summary job every 10 minutes collects baseline findings with no `summarised_at`, sends one `baseline_summary` alert per stack ("We checked your stack: 2 actively exploited, 5 known vulnerabilities") and sets `summarised_at`. Anything else, such as an item added by hand to an existing stack or an advisory from an `incremental` or `reconcile` run, alerts as usual.
- **Bootstrap direction.** A new ecosystem is matched forward: iterate the distinct `(ecosystem, package_key)` values in users' stacks, enqueue one job each, and evaluate against the new advisories, rather than walking every advisory.

**Parsing pasted files** follows [02](research/02-matching-and-data-model.md) and [06](research/06-security-and-privacy.md): pure functions on a blocking thread with a timeout; `serde_json` with its recursion limit; `serde-saphyr` with tight budgets, one document, `max_inclusion_depth` 0; only `services.*.image` read from compose files; no interpolation beyond inline literal defaults; nothing from the raw body stored, logged or echoed.

### Alerting

- **Events.** Each finding state change writes one `alert` with a unique `dedupe_key`; a retry or duplicate source record can't create a second alert.
- **Recipients.** Every member of the stack's team with a verified address, filtered by their current `alert_preference` at enqueue and claim. Future end-of-life reminders from a baseline are grouped by stack and date so they can be delivered within each member's lead window.
- **Delivery.** The worker sends from the `notification` outbox, unique per alert, recipient and channel, with exponential backoff. `immediate` users get one email per alert up to 20 a day; the rest roll into the next digest ([06](research/06-security-and-privacy.md)'s cap, number proposed). `digest` users get one email a day at 13:00 UTC in v1.
- **Content (recommended; Erich decides, N5).** Email names no item, product, version, stack or advisory. It carries the count of new findings, the highest status word ("Actively exploited") and a link that needs sign-in. Subject lines are fixed text. So the mail provider learns only the recipient's address and that something changed. Never an "all clear" email.
- **Sending.** The homelab worker uses authenticated implicit TLS on TCP 465 through `lettre` to match the approved Hostinger relay path. The sender domain needs SPF, DKIM and DMARC records, which are Erich's DNS.
- **Web push** is deferred to v1.1. The `notification.channel` column leaves room for it.

### Operator alerting and logs (launch gate)

Part of WP14 and an exit condition of phase 1; nothing launches without it.

- **Prometheus rules** on the internal metrics: a source older than its freshness window; match queue depth and oldest job age; any `job_run` failure or abort (including an orphan-check circuit-breaker trip, which the worker's metrics report from `job_run`); mail send failures; CloudNativePG WAL archiving or backup failure, for both databases, and a failed off-site copy; OIDC discovery failures from web or agents (the first sign that the login host's pinned address changed, see the egress table); Authentik and app pods not ready.
- **Routing.** Alertmanager routes these to Erich on a channel he names in the private GitOps repository.
- **Dead-man's switch.** An always-firing watchdog alert goes to a heartbeat service outside the homelab, which alerts Erich when it stops arriving (vendor through P42 if third-party).
- **Uptime.** The same service outside the homelab that receives the heartbeat also probes the public landing page and the login host over HTTPS, so the check works even when the edge host or the home connection is down. An extra probe from the edge host is optional and never the only one.
- **Logs.** JSON to stdout, collected into a log store that DevOps names in phase 0 (the cluster's existing store if there is one). Security-log retention of 30 days is enforced by that store's retention setting and checked in the restore drill. Logs carry no tokens, cookies, email addresses or paste content. If the store is a third-party service, it is a privacy flow (see "What leaves StackWatch") and goes through P42.
- If the cluster has no Prometheus and Alertmanager, phase 0 says so and WP14 grows (see estimate assumptions).

### Agents page

As designed in [07](research/07-agent-console.md), with these settled points:

- It runs as the `agents` Deployment on its own hostname behind Pangolin login (N2), with its own OIDC client bound to `stackwatch-admins` and its own database role and schema. It reads no user data.
- Definitions come from a Secret rendered by the private GitOps pipeline and mounted read-only into the agents pod (D42, option A). The page shows only name, pinned model ID and a short personality line.
- Claude is called over plain HTTP with `anthropic-version: 2026-10-21` and no sampling parameters; streams are relayed with Axum's `Sse`, forwarding only text deltas and a final status. `text/event-stream` is excluded from compression on the whole path.
- Models come from an allow-list of pinned IDs; an unknown ID is refused (D47).
- The model's only write-shaped tool is `propose_change` (strict schema). The server checks the path allow-list, stores the diff and its SHA-256, and writes `agent_audit` in the same transaction. Repository content given to the model comes from the public repository only, read anonymously through GitHub's REST API. Unauthenticated REST calls are limited to about 60 requests an hour per source address (GitHub's documented limit, not re-checked today), shared with anything else that leaves the home address. We accept that limit for v1 and state it: the agents pod caches each file by commit SHA in the `agents` schema and fetches only the files a chat asks for, and the page says "GitHub limit reached, try again later" when it binds. If it binds in practice, the fallback is an hourly shallow fetch of the repository over HTTPS, cached in the pod, within GitHub's published ranges.
- Cost: a dedicated Claude workspace with Erich's spend limit, a daily token budget in the app, and a kill switch setting (D46).
- **No Approve in v1.** The page shows "Approval is off. Apply this change as a pull request." and offers the diff to copy or download ([08](research/08-ux-and-design-system.md)).

### Deployment and network isolation

#### Deployment model

Erich decided on 2026-12-02 (his local date):

- **The DIO team never deploys or touches his cluster, VPS or Pangolin.** DIO writes a **deployment handoff file** and verifies it. The file holds manifests or specs for: the `stackwatch` and `stackwatch-identity` namespaces and their network policy, the CloudNativePG database, SOPS, the three Deployments, the migrate Job, the orphan-check CronJob, the dedicated Authentik with its own database and blueprints, the Pangolin and Newt routes, and the monitoring hooks, plus a verification section (the phase 0 checks and the exit checks of each phase). Erich gives the file to his own infrastructure agent, which deploys it and returns the results. DIO reads those results against the verification section.
- **No lab.** The phase 0 checks run against the actual deployment, with the site deactivated while repairs are made.
- **Approval is unchanged.** The production approval under P10 stays Erich's. DIO writes and verifies the handoff; his infrastructure agent deploys.
- **Open question: where Authentik runs.** Erich mentioned that his infrastructure agent installs Authentik "on the VPS". This architecture places it in the homelab k3s cluster (`stackwatch-identity`, behind Pangolin). Erich confirms before the handoff is written.

Hosting follows [05](research/05-hosting-and-delivery.md) and [04-identity-setup](research/04-identity-setup.md). Cluster-internal names, addresses and the hostnames Erich has yet to name live only in the private GitOps repository.

- **Public routes.** Pangolin HTTP resources: `stackwatch.dautel.io` to web and `login.stackwatch.dautel.io` to the Authentik server, both with Pangolin authentication off; the agents host (Erich names it, N2) with Pangolin authentication on. The login resource blocks the admin and API paths [04-identity-setup](research/04-identity-setup.md) lists; the unenrollment flow stays reachable. Authentik's admin interface is reached only by a separate route (D3). The identity instance is never registered as an identity provider in Pangolin. StackWatch uses its own Newt connector, so no other workload's connector matches its ingress rules.
- **Namespaces.** `stackwatch` and `stackwatch-identity`, each labelled for the restricted Pod Security Standard, with default-deny ingress and egress. Pods run as non-root with a read-only root filesystem, all capabilities dropped, seccomp `RuntimeDefault` and no service-account token ([05](research/05-hosting-and-delivery.md)). The worker gets a 1 GiB `emptyDir` scratch volume for OSV downloads.
- **Ingress rules.** Web and agents from the StackWatch Newt pods only; Authentik server from the Newt pods on 9000 only; each database from its own namespace's pods and the CloudNativePG operator; metrics ports from the monitoring namespace only.

| Pod | Egress allowed (plus DNS to the cluster resolver and its own database) |
| --- | --- |
| web | The login host's public address on 443 only, as a single pinned `ipBlock` |
| agents | The login host's pinned address on 443; Anthropic's published ranges and GitHub's published ranges on 443, refreshed by a small job in the GitOps repository |
| orphan-check CronJob | The login host's pinned address on 443 (N3) |
| offsite-copy CronJob | The primary backup store's pinned address and port; public TCP 443 with private ranges excluded, narrowed to the off-site provider's addresses once Erich names it (D33) |
| worker | Public TCP 443 and 587, private ranges excluded; the fixed DNS resolver on its DoT or DoH port |
| Authentik server and worker | Public TCP 443, private ranges excluded. Email and password launch additionally requires egress scoped to the approved SMTP relay and port (D6) |
| Databases | The primary backup store only (below) |

The login host's pinned address is written in the runbook and re-checked in phase 0; if it changes, sign-in breaks, which the OIDC discovery alert (operator alerting) reports at once.

The excluded private ranges are 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10 and 169.254.0.0/16, plus IPv6 private ranges if the cluster is dual-stack. The hostname-allowing egress proxy follows before wide promotion; until then the worker and Authentik can reach any public HTTPS host, which is Erich's risk to accept (D31).

- **Phase 0 checks on the cluster:**
  - the embedded network policy controller enforces (a scratch-namespace test) and the Newt pods' labels are known ([05](research/05-hosting-and-delivery.md));
  - pods resolve `login.stackwatch.dautel.io` to its public address, not an internal one, and that address is the one pinned in the web, agents and orphan-check egress rules and recorded in the runbook;
  - **egress IP audit:** StackWatch's outbound traffic leaves from the home connection's public address. List every allow-list anywhere that trusts that address (edge host firewalls, admin consoles, provider IP allow-lists), then remove those entries or give StackWatch its own egress path. The result goes into Erich's D31 risk acceptance.
- **Secrets.** SOPS with a separate age key per namespace, values only in the private GitOps repository.
- **Backups.** CloudNativePG with the Barman Cloud plugin, which needs cert-manager ([05](research/05-hosting-and-delivery.md)), so cert-manager is required.
  - **Primary store, under our control.** Barman Cloud writes base backups and WAL to an object store that we run and hold the keys to, off the database node (Erich names it, D33). A database's egress rule names that store's address and port; a store on the LAN needs that explicit rule, because the private-range exclusion would otherwise block it.
  - **Off-site copy, encrypted before upload.** The `offsite-copy` CronJob (components table) copies the primary store off site once a day and encrypts on our side before anything leaves, with a key that we hold (in SOPS and offline with the age keys) and the off-site provider never sees. The tool (for example an encrypting sync or backup tool) is chosen and its client-side encryption verified in WP14; we have not tested one. If Erich prefers a third-party store as the primary, Barman's own client-side encryption must be verified first, which we have not done.
  - **Targets (proposed):** RPO 15 minutes for the primary store (WAL archiving) and up to 24 hours for the off-site copy (daily schedule); RTO 8 hours; deleted data ages out of backups in 30 days.
  - **Also backed up:** the age private keys and the backup encryption key (offline, [05](research/05-hosting-and-delivery.md)) and Authentik's `/data` ([04-identity-setup](research/04-identity-setup.md)).
  - The off-site copy is a privacy item: Erich chooses the provider (D33), and P42 reviews it if it is a third party.
  - **One compromised pod must not destroy both copies.** The off-site store credential cannot delete or overwrite existing copies: use object lock, an append-only key, or versioning with retention of at least 30 days. The primary-store credential held by `offsite-copy` is read-only.
- **Orphan-account check (N3, option a).** How the weekly check that removes Authentik accounts left behind after a deletion works:
  - **Where it runs.** A weekly CronJob in the `stackwatch` namespace, with no Service and no inbound rule. Its egress is the login host's pinned address only.
  - **What it reads.** The app's `(iss, sub)` pairs, through the view `app.v_identity_subjects` and the dedicated role `sw_orphan`, which can read nothing else. It never uses `sw_web`.
  - **Its Authentik token.** A service-account token whose role can list and delete only External users under the path `stackwatch/`. Whether Authentik's permissions can be narrowed to that path and user type is unverified; WP2's deployment verification checks it. If they can't, the token can delete any non-superuser account, and N3 must be decided on that basis.
  - **Where the token lives.** A SOPS-encrypted Secret mounted only into the CronJob's pod.
  - **Production only.** The CronJob and its token Secret exist only in the production overlay of the GitOps repository; staging has neither. Staging's tester accounts on the shared identity instance (N1, option a) are protected by the exclusion below.
  - **What it does.** It lists External users under `stackwatch/`, drops members of `stackwatch-admins` and of the staging tester group, and drops any account created in the last 24 hours (a sign-up still in progress). It matches the rest to the app's subjects for the configured production issuer only (which Authentik API field carries the issued `sub` is a WP2 deployment verification check). The remainder are candidates for deletion.
  - **Circuit breaker.** The run aborts with no deletions if the app's subject list for the configured issuer is empty, if it is more than 10% smaller than at the last completed run, or if candidates exceed the larger of 5 and 2% of External users under `stackwatch/`. A wrong or empty view after a restore, a changed issuer or a changed subject mode all show up as one of these.
  - **Dry runs.** The first two runs, and the first run after any change to its configuration (issuer, scope, excluded groups, thresholds, token or image), only count and delete nothing; the job compares a fingerprint of its configuration with the last run's. The restore runbook suspends the CronJob, and it resumes only after a dry run whose counts the admin has checked.
  - **Record and alert.** Every run writes its counts to `ops.job_run` (subjects, External users, excluded, candidates, deleted, dry run or not, outcome). An abort is recorded as `aborted` and reaches Erich through the operator-alerting route. Logs carry counts only.
  - **Blast radius if the token leaks:** the holder can list StackWatch users' identity records, including local sign-in email addresses, and delete them, which locks users out and orphans their StackWatch data until they sign up again. It can't read StackWatch data or touch the admin account if the scope check passes. A leak needs the cluster, the GitOps repository's age key or the pod, not the internet-facing web pod.
- **Delivery.** GitHub-hosted runners only. The image is a static musl binary on distroless `static-debian13:nonroot`, pinned by digest, built in the Alpine Rust image. Flux applies a migrations Kustomization before the app Kustomization (`dependsOn`).
- **Rollback.** Reverting the promotion pull request is the rollback. To make it safe:
  - migrations are expand-then-contract, so version N runs on schema N+1;
  - the migrator runs with SQLx's `set_ignore_missing(true)`, so version N's migrate Job does not fail on a newer applied migration, and `/readyz` checks the schema is **at least** the expected version;
  - the migrate Job is named per image digest (a Job is immutable), or that Kustomization uses Flux `force`;
  - a rollback test (deploy N+1, revert to N, run the smoke journeys) is part of the staging exit and of the restore drill.
- **Sizing (estimates to measure):** web and agents 100m CPU and 128 MiB request, 256 MiB limit each; worker 200m and 512 MiB request, 1 GiB limit; app database 10 GiB volume; Authentik as in [04-identity-setup](research/04-identity-setup.md).
- **Staging.** A `stackwatch-staging` namespace with its own database and the same policies, behind Pangolin login. Its hostname and sign-in are Erich's (N1).
- **Availability.** One replica of each, on a homelab cluster. We state no uptime target and never promise round-the-clock support.

### What leaves StackWatch (privacy flows)

| Recipient | What it receives | Decision |
| --- | --- | --- |
| Google, GitHub, Microsoft (through Authentik) | The sign-in itself | Settled |
| MDN HTTP Observatory | Verified hostnames to scan | D17, D13; P42 |
| The fixed public DNS resolver | Hostnames being verified or checked | D17; P42 |
| The mail provider | Recipient address; a count, a status word and a link (N5) | D26, D17, N5; P42 |
| Anthropic (Claude workspace) | The admin's chats with agents and the agent definitions; no user data | D46; P42 |
| GitHub | Anonymous reads of the public repository (agents) | Settled |
| The primary backup store | Database backups, on a store we run | D33 |
| The off-site backup store | Backup copies encrypted before upload with a key we hold; the provider can't read them | D33 (privacy item); P42 if third-party |
| The log store, only if it is a third-party service | Application logs: request metadata and client addresses, no tokens, email addresses or stack data | D17; P42 if third-party |
| The heartbeat and uptime service, if third-party | A periodic heartbeat; it probes our public URLs | P42 if third-party |
| OSV (drift workflow in CI only) | A fixed sample of public package names | D17 |

**P42 vendor approvals needed before staging:** MDN Observatory, the mail provider, the Anthropic workspace, the fixed DNS resolver, and, if they are third-party services, the off-site backup store, the log store and the heartbeat and uptime service.

### Security controls mapped to the threats in 06

| Threat ([06](research/06-security-and-privacy.md), STRIDE) | Controls in this design |
| --- | --- |
| **Spoofing:** account takeover by email linking; session theft or fixation; forged callbacks | `identifier` matching in Authentik and `(iss, sub)` in the app; no `email` scope; session ID cycled at sign-in and step-up; `__Host-` cookie; `state`, `nonce`, PKCE; RS256 only |
| **Tampering:** cross-tenant writes (IDOR), CSRF, mass assignment, supply chain | Repository functions that require a `TeamId`; forced RLS with named bootstrap functions; 404 for unseen resources; three-layer CSRF; typed form structs; cargo-deny gate, SHA-pinned actions, zizmor, CodeQL, attested images, digest promotion |
| **Repudiation:** no record of invites, role changes, deletions | Insert-only `audit_event` for team, role, invite, deletion and admin actions; `agent_audit` for chats and proposals |
| **Information disclosure:** cross-tenant reads, secrets in pastes, data to third parties | Isolation tests per table and route; raw pastes never stored or logged; access token dropped; secrets in `secrecy` types; `no-store` and `Clear-Site-Data`; htmx history cache off; local matching; link-only alert email; each process holds only its own secrets |
| **Denial of service:** YAML bombs, scan floods, alert storms, feed outages | Parser budgets and body limits; quotas; one scan at a time; email cap, digests and baseline summaries; last good snapshot per source; de-duplicated match queue |
| **Elevation of privilege:** role self-promotion, invite abuse, prompt injection, internal probing | Roles checked in one layer; single-use hashed invites; admin from group claim plus MFA in `amr`; Agents page on its own host behind two sign-ins; untrusted text only in `tool_result` blocks; server-side path allow-list; no GitHub write credential in v1; user hostnames never resolved by the cluster resolver |
| **Infrastructure** ([05](research/05-hosting-and-delivery.md)) | Restricted Pod Security; default-deny; narrow egress per pod; dedicated Newt connector; separate namespaces, databases and age keys; no service-account tokens; identity instance patched within 72 hours; egress IP audit |

Target: OWASP ASVS 5.0 Level 2, plus 8.4.2 and 7.5.3 from Level 3 for the Agents page (D15).

### Testing approach

From [10](research/10-testing-and-ci.md), with the requirements it placed on this step met:

- **Shape of the code.** `fn app(state: AppState) -> Router` per role, shared by tests and `main`; clock, outbound base URLs, OIDC issuer and the Anthropic credential injected through configuration; authorization in one layer.
- **Layers.** Unit tests for evaluators, parsers, dedupe and grading (with property tests for the image-reference grammar and version ordering); `#[sqlx::test]` database tests with a cross-user test for every `app` table and a test for each `security definer` function (including that `PUBLIC` can't execute it); router tests through `oneshot` with an anonymous, user A, user B and admin matrix; wiremock connector tests from captured fixtures; Playwright journeys against the release binary and the navikt mock OIDC server (D37); axe scans in all themes; the token-contrast unit test; keyboard paths.
- **Tests this document adds.** The 404 for an unseen resource is byte-identical to an unknown path; logout and deletion responses carry `Clear-Site-Data: "cache", "storage"` and no `"cookies"`; RLS denies when `app.user_id` is unset; a temporary table shadowing an `app` table does not change any `security definer` function's result, and no application role can create one; deletion ends every session of the user (through `session_owner`, including after a `cycle_id`) and leaves no copy of the user ID in `audit_event` actor, target or details; re-import keeps item IDs and acknowledgements on a pure version change; a lockfile with a nested duplicate (two versions of one package) gives two items, and removing the nested copy marks only that item removed; a compose file with two tags of one image gives two items; a change enqueued while the worker evaluates the same package is evaluated again (the generation check); a first import sends one summary and no per-finding email, a bootstrap advisory and an evaluator change likewise, while an item added by hand to an existing stack and an incremental advisory each alert; the orphan check skips accounts younger than 24 hours, never deletes one with a matching subject or in the admin or staging tester group, deletes nothing when the subject list is empty, aborts when the list shrank by more than 10% or candidates exceed the cap, and only counts on its first two runs and after a configuration change; the staging overlay of the GitOps repository renders no orphan-check CronJob and no token Secret (a check in that repository's CI); during an evaluator re-evaluation, an advisory stored after the run started still alerts; no raw paste text in logs; alert emails contain no item names; hostname validation gives one error for every failure; the agents path allow-list rejects `.github/**` and traversal.
- **CI.** The SHA-256 smoke run first (D36), then one `ci-gate` required check over fmt, clippy, test, deny, e2e-a11y, image and workflow lint (D38). No CI job calls a live service.
- **Daily drift workflow** (WP6, non-blocking, opens an issue): fetches each live source through the same parsers and checks the endoflife.date OpenAPI file against a vendored copy. The **OSV oracle** (WP7) runs in the same workflow; a disagreement opens an issue, because CI never calls live services and so can't fail a build on it.
- **Prompt-injection evaluation set** (WP13): advisory and package text with injection attempts, run against each agent before release.
- **Manual before release:** screen reader on three flows, 200% zoom, Latte in bright light, installed-PWA sign-in on iOS and Android ([09](research/09-pwa.md)'s highest risk), and [09](research/09-pwa.md)'s logout check in Chrome, Firefox and Safari: after logout, no service worker registration, no caches and empty `localStorage`.
- **Staging exit:** the rollback test and the restore drill.

## >_ v1 scope

**In v1**

- Sign-in through the dedicated Authentik instance with Google, GitHub and Microsoft Entra ID; app-side email verification; sign out everywhere.
- Personal and shared teams, roles, invite links.
- Stacks: add by catalog search, paste or upload `package.json`, `package-lock.json` (versions 1 to 3), Docker Compose YAML, and Kubernetes workload manifests (YAML or JSON), with a preview and reconciliation before saving.
- Matching: OSV for npm, PyPI, Go and crates.io including malicious packages; KEV through OSV aliases plus a curated product map; end of life through endoflife.date.
- Findings list and detail, acknowledge with a note, source and license on every advisory, an "About our data" page.
- Link-only email alerts, immediate or daily digest, with caps and baseline summaries.
- Site header grades for verified domains (subject to D13; last work package).
- Account data export (JSON) and deletion.
- Mocha and Latte themes with "match my device".
- Installable PWA: manifest, a thin service worker, an offline page, logout purge.
- Agents page on its own host: list, chat, proposals and their review. No Approve.
- Operator alerting, dead-man's switch and external uptime check.

**Deferred**

| Item | When or trigger |
| --- | --- |
| Approve, the GitHub App and its key | After Erich decides D4, D41 and D45 and the admin MFA check passes at deployment verification |
| Web push | v1.1 |
| Maven, NuGet, RubyGems, Packagist version checks | When comparators exist; "Not checked yet" meanwhile |
| Yarn and pnpm lockfiles; npm range evaluation | v1.1 at the earliest |
| Invite by email | v1.1, after alert mail is stable |
| One-off scans of unverified hosts; per-test Observatory results | If users ask, and if D13 allows |
| Egress proxy | Before wide promotion (D31) |
| NVD data for KEV version precision | Only if product-level KEV alerts prove too noisy (D9) |
| Webhooks and other channels, native app, background sync, offline editing, Frappé and Macchiato themes, cargo-vet, admission-time attestation checks, agent transcript retention | Not planned |

## >_ Estimate and phased plan

**What an hour means.** One hour of build-team effort: the time a DIO engineer would need to produce, test, document and peer-review the work (P09 step 11), whether an AI agent or a person does it. It excludes Erich's own time, which is estimated separately below. It is an internal project, so no price.

| Work package | Covers | Low | Likely | High |
| --- | --- | ---: | ---: | ---: |
| WP0 CI foundation | SHA-256 smoke run, workflows, `ci-gate`, cargo-deny with the RUSTSEC exception, zizmor, CodeQL, pinning | 8 | 14 | 24 |
| WP1 App skeleton | Workspace, config, three roles, middleware stack, headers and CSP, rate-limit key extractor, health and metrics, error pages, 404 rule, `set_ignore_missing` and `/readyz` | 16 | 27 | 41 |
| WP2 Identity instance | Authentik handoff spec (deployment, database, blueprints) and verification of the results Erich's infrastructure agent returns, three sources, enrollment, brand, path blocks, agents client, backups and restore, deployment verification checks (forwarded headers, path normalisation, admin MFA, logout with `client_id`) | 20 | 33 | 51 |
| WP3 App sign-in | OIDC client, sessions, the `SessionStore` wrapper that keeps `session_owner` in step and a check of the store's ID lifecycle, callback, logout page, email verification, timeouts, step-up | 18 | 29 | 45 |
| WP4 UI shell | Stylesheet additions, fonts, layout, navigation, theme switch, components, htmx config and focus script | 20 | 32 | 48 |
| WP5 Tenancy | Schemas and roles (including `sw_orphan` and its view), `TEMP` revoked, RLS, named `security definer` functions with pinned `search_path` and their tests (including the temporary-table shadowing test), audit-event rewrite on deletion, teams, invites, roles UI, audit events, isolation tests, the 5,000-item performance check | 24 | 37 | 56 |
| WP6 Catalog and ingest | KEV, endoflife.date, OSV bootstrap, incremental with overlap and weekly reconcile, alias groups, scheduler and locks, fixtures and connector tests, daily drift workflow | 35 | 53 | 82 |
| WP7 Matching | Version evaluators, OSV range evaluation, malicious packages, KEV join, end-of-life cycles, findings and dedupe, keyed match queue with the generation check, item identity per version or tag, finding lifecycle and per-finding baseline rule, `package_key`, OSV oracle | 37 | 60 | 90 |
| WP8 Stacks and import | Catalog search, three parsers with budgets, preview and per-group reconciliation (nested duplicates, several tags), findings list and detail, acknowledge | 29 | 44 | 66 |
| WP9 Alerting | Preferences, outbox, mailer, link-only templates, digest, caps, summaries | 16 | 26 | 40 |
| WP10 Sites | Hostname validation, fixed resolver over DoT or DoH, DNS TXT verification, Observatory client, scans, grades | 15 | 24 | 38 |
| WP11 Account | Export, deletion and sign out everywhere, unenrollment hand-off, "About our data", the orphan-check CronJob with its circuit breaker, dry runs and runbook entry | 12 | 19 | 30 |
| WP12 PWA | Manifest, service worker, offline page, logout purge, installed sign-in check | 6 | 12 | 20 |
| WP13 Agents page | Definitions loader, own role and schema, admin gate, Claude client and SSE relay, chat, `propose_change` and allow-list, proposal review, audit, budget and kill switch, prompt-injection evaluation set | 30 | 50 | 78 |
| WP14 Hosting and delivery | Writes and verifies the deployment handoff file (Erich's infrastructure agent deploys it): namespaces and policies, three Deployments, agents host route, app database, SOPS, Dockerfile, release workflow and attestation, promotion App, Flux and migration Job, rollback test, staging, operator alerting launch gate, primary backup store and the off-site copy encrypted before upload and write-once (its credential cannot delete or overwrite copies: object lock, append-only key or versioning with at least 30 days' retention; the primary-store credential it holds is read-only), restore drill, phase 0 cluster checks, pinned login-host address and egress IP audit, runbook | 38 | 60 | 90 |
| WP15 End-to-end and accessibility | Playwright with mock OIDC, journeys, axe in all themes, keyboard paths, manual pass | 20 | 32 | 48 |
| WP16 Security fixes and release | Fixes from the security review, README and user help, release handoff package | 12 | 20 | 32 |
| WP17 KEV product-map curation | Seed the curated vendor and product map, review generic names, document the review process | 8 | 14 | 24 |
| WP18 Coordination and QA loops | Planning, reviews, rework from QA; about 10% of the rest | 36 | 59 | 90 |
| **Total** | | **400** | **645** | **993** |

**Planning figure: about 774 hours** (likely plus 20% contingency, because Rust and Authentik are new to DIO and several behaviours are unverified until the deployment checks run). After the loop 2 and loop 4 fixes below, about 112 hours of contingency remain.

**How revision 2 reached 645 likely hours.** Each review change was costed on its own:

| Change from revision 1 | Likely hours |
| --- | ---: |
| Revision 1 likely total | 536 |
| WP13: no Approve, GitHub App or Git Data API test (−12); own Deployment role, OIDC client and schema (+6) | −6 |
| WP14: agents Deployment and route (+4), operator alerting gate (+8), off-site backups and RPO/RTO (+4), rollback test (+3), phase 0 checks and egress IP audit (+3) | +22 |
| WP5: named functions and tests (+6), deletion mechanics (+1), performance check (+2) | +9 |
| WP6: OSV overlap and weekly reconcile (+4), drift workflow assigned here (+3) | +7 |
| WP7: finding lifecycle and baseline runs (+8), `package_key` (+2), OSV oracle assigned here (+2) | +12 |
| WP8: reconciliation preview | +4 |
| WP10: fixed resolver, Public Suffix List, uniform errors | +4 |
| WP11: sign out everywhere (+2), orphan-account script (+3) | +5 |
| WP1 (+1), WP2 (+1), WP3 (+1): rollback readiness, agents client, logout variant | +3 |
| WP17: KEV map curation, new | +14 |
| WP18 coordination (numbered WP17 in revision 1): from 24 to about 10% | +35 |
| **Revision 2 likely total** | **645** |

The architecture review accepted 645 likely and about 774 planning at loop 2. We would rather cut scope (sites, PWA) than contingency if the total must come down.

**Loop 2 fixes, absorbed in contingency.** Revision 3 adds about 14 likely hours of work without changing the table: item identity per version or tag and its reconciliation (+3, WP7 and WP8), the generation check and per-finding baseline rule (+3, WP7), `security definer` hardening and its tests (+1, WP5), the audit rewrite on deletion (+1, WP5), the `SessionStore` wrapper (+1, WP3), the orphan-check CronJob, role and view (+3, WP11), and the encrypted off-site copy (+2, WP14). As the review directed, they come out of contingency: the planning figure stays about 774 hours, and contingency falls from about 129 to about 115 hours (18% of the likely total).

**Loop 4 fixes, absorbed in contingency.** The orphan-check safeguards and their tests add about 3 hours (WP11); the serial match consumer and the narrower baseline rule 3 change no hours. Contingency falls to about 112 hours (17% of the likely total); the planning figure stays about 774 hours.

**Erich's own time (not in the total).** He is the only code owner, so every pull request waits for his review: this is the critical path. Estimate: 70 to 90 pull requests at 15 to 30 minutes each, plus promotion merges and decisions, about **25 to 55 hours** over the build. Mitigation: two fixed review windows a week, small pull requests, and N6.

**Yearly maintenance: 15 to 25% of the build, about 97 to 161 hours** on the likely figure: dependency and Authentik patch releases (the 72-hour commitment), source format changes caught by the drift job, KEV map upkeep, the orphan-account check, restore drills.

**Assumptions:** the cluster already runs Flux, Pangolin with Newt, the CloudNativePG operator, cert-manager, Prometheus with Alertmanager and a log store. If the operator must be added, add 8 to 16 hours; if monitoring or logging must be added, add 12 to 24 hours. Not included: the UX prototype (P09 step 4), Erich's reviews and approvals, attorney work on the privacy policy, terms and data licenses, icon artwork, the egress proxy, web push and Approve.

**Phases**

| Phase | Work packages | Exit |
| --- | --- | --- |
| 0. Foundations | WP0, the deployment verification checks of WP2, the cluster checks in WP14 | SHA-256 smoke run green, or the D36 exit rule triggered; network policy enforcement proven; login host resolves to its public address; egress IP audit done; forwarded headers, path rules and logout variant tested; admin MFA result known at deployment verification; monitoring and log store confirmed |
| 1. MVP on staging | WP1, WP2, WP3, WP4, WP5, WP6, WP7, WP8, WP9, WP11, WP14, WP17 | Sign in, build and re-import a stack, get correct findings and link-only alerts, delete the account, on staging; **operator alerts reach Erich and the dead-man's switch works**; rollback test and restore drill pass |
| 2. Complete v1 | WP10, WP12, WP13, WP15 | All v1 scope on staging with the test suite green |
| 3. Launch | WP16, WP18; security review (P09 step 14), final QA (step 18), P10 | Attorney-reviewed policy and terms; P42 approvals; Erich's production approval (P10); DNS records live. DIO writes and verifies the handoff and Erich's infrastructure agent deploys |
| Later | Approve | Admin MFA verified at deployment, and Erich's decisions D4, D41, D45 |

## >_ Decisions for Erich: our recommendations

D-numbers are this document's numbering of the [index](README.md#_-decisions-for-erich) rows, in the index's order. "Agree" means we agree with the note's recommendation. "Needed by": **Build start** blocks the first code; a work package (WP) blocks that package; **Staging** or **Launch** block those gates; **Not blocking** means the architecture assumes the recommendation and a different answer is a small change. **Deployment verification** blocks the phase 0 checks, which run against the actual deployment, not a lab, from the deployment handoff (see [sprint-plan](sprint-plan.md)).

| # | Decision | Our recommendation | Agree? | Needed by |
| --- | --- | --- | --- | --- |
| D1 | Microsoft Entra tenant | `common`; throwaway tenants hit the low quotas for unverified accounts | Agree | Launch |
| D2 | Upstream email | Discard on all three sources; the app does not request the `email` scope and verifies its own | Agree | Not blocking |
| D3 | Admin route | Separate route plus a deny-list, tested against normalisation variants | Agree | Staging |
| D4 | Admin MFA for the Agents page | Admin MFA gates the v1 Agents admin session (the `stackwatch-admins` group and the WebAuthn MFA entry in `amr`), and Approve later. It is verified at deployment: Erich decided on 2026-12-02 to run the phase 0 checks against the actual deployment, not a lab. If MFA is not assured there, Erich decides a fallback: (a) passwordless WebAuthn for the admin account; (b) Pangolin sign-in with enforced MFA plus a written risk acceptance, which accepting is Erich's decision; or (c) the Agents page out of v1 | Verify at deployment. If it is not assured, fallback (a) is recommended; accepting (b)'s risk is Erich's decision | Deployment verification |
| D5 | CAPTCHA at launch | None at launch; quotas and a monthly new-account count first; add one if abuse shows, preferring a self-hostable script | Note had none; ours | Not blocking |
| D6 | Mail for the identity instance | Authenticated SMTP through a scoped relay for local email verification and recovery | Verify delivery before enabling email signup | Email signup launch |
| D7 | Patch commitment for the identity instance | Accept 72 hours; DevOps prepares the GitOps pull request the same day; a standing approval for Authentik security patches after a staging check | Agree, plus standing approval | Launch |
| D8 | `login.stackwatch.dautel.io` and its DNS record | Approve | Agree | Staging |
| D9 | KEV precision | A: product-level, version evaluated where a KEV CVE joins OSV | Agree | Not blocking |
| D10 | Malicious-package alerts | A fourth class at rank 1; README wording when it works | Agree | Not blocking |
| D11 | What we keep from pasted files | Parsed names and versions, counts, warnings; never the raw file | Agree, plus the input hash from 02 | **Build start** |
| D12 | Data licenses | Source and license per advisory, "About our data", four ecosystems only (Chainguard and Wolfi excluded), no advisory text stored, attorney review | Agree | Launch |
| D13 | Which websites can be scanned | **Erich decides.** Verify by DNS TXT before any scan in v1 | Agrees with 01, differs from 06 | WP10 |
| D14 | Tenant isolation depth | Scoped queries plus forced RLS | Agree | **Build start** |
| D15 | Security target | ASVS 5.0 L2 plus 8.4.2 and 7.5.3 | Agree | **Build start** |
| D16 | EU and UK privacy posture | (a), attorney to confirm; export and deletion for everyone in v1 | Agree | Launch |
| D17 | Third-party data flows | (a) local matching. The single, complete list of what leaves StackWatch, with the decision behind each flow, is the "What leaves StackWatch" table | Agree, list extended | **Build start** |
| D18 | RUSTSEC-2023-0071 exception | Accept until 2027-03-01 in `deny.toml`; watch for openidconnect on rsa 0.10 | Agree | **Build start** |
| D19 | License of `dautel.css` | A: MIT, reserving the Dautel name and logos | Agree | WP4 |
| D20 | Fonts | Ship woff2 with corrected OFL notices, no Nerd Font files | Agree | WP4 |
| D21 | Warning color | `--caution`, outline or icon only; `--quiet` until decided | Agree | Not blocking |
| D22 | `danger` for security findings | Allow for ranks 1 to 4, always with words | Agree | Not blocking |
| D23 | Latte `--on-accent` | Override to `#ffffff` | Agree | Not blocking |
| D24 | Theme switch scope | Mocha, Latte, match my device | Agree | Not blocking |
| D25 | Alert channels | Email first; push opt-in moves to v1.1 | Agree on order, differ on timing | Not blocking |
| D26 | Who sends alert email | A transactional provider over SMTP submission behind one interface. A privacy item: the provider receives recipient addresses and, with N5, only a count, a status word and a link. P42 approval before staging; named in the privacy policy | Agree with 09 | Staging |
| D27 | Native app | None | Agree | Not blocking |
| D28 | htmx version | 2.0.11, vendored | Agree | Not blocking |
| D29 | Runtime base image | Distroless `static-debian13:nonroot` by digest | Agree | Not blocking |
| D30 | Builder approach | Alpine Rust image by digest, plus a static-binary check | Agree | Not blocking |
| D31 | Egress for the app | Narrow per-pod egress (table above); worker public 443 and 587 with private ranges excluded; proxy before wide promotion. The written risk acceptance includes the phase 0 egress IP audit result | Agree, narrowed | Staging |
| D32 | Egress for the identity instance | Public 443 with private ranges excluded. Add only the approved relay and port for sign-in mail (D6) | Verify scope at deployment | Staging and email signup launch |
| D33 | Database and backups | CloudNativePG, one instance; a primary backup store we run (Erich names it); an off-site copy encrypted before upload with a key we hold. A privacy item: Erich chooses the off-site provider, and P42 reviews it if it is a third party. RPO 15 minutes for the primary store and up to 24 hours for the off-site copy (daily schedule); RTO 8 hours proposed; backups keep deleted data 30 days | Agree, extended | Staging |
| D34 | Promotion credential | GitHub App on the GitOps repository only | Agree | Staging |
| D35 | GHCR visibility | Public | Agree | Staging |
| D36 | SHA-256 smoke run | Run it first. **Exit rule:** if the workarounds it reveals would cost more than about 8 hours, Erich decides on option (c), a SHA-1 repository | Agree, plus exit rule | **Build start** |
| D37 | Mock OIDC provider | navikt container, pinned by digest | Agree | WP15 |
| D38 | Required checks | One `ci-gate` | Agree | Not blocking |
| D39 | Pinning policy | Full-SHA pins required now, plus zizmor | Agree | WP0 |
| D40 | Live-source drift job | Daily, non-blocking, opens an issue; also runs the OSV oracle | Agree | Not blocking |
| D41 | Approve to production | **Erich decides.** (a) two human merges | Agree | Approve (after v1) |
| D42 | Where agent definitions come from | A: Secret from the private GitOps pipeline, mounted only in the agents pod | Agree | WP13 |
| D43 | What Approve does on GitHub | Open the pull request on Approve | Agree | Approve (after v1) |
| D44 | How an approved pull request merges | By hand; auto-merge stays off | Agree | Approve (after v1) |
| D45 | GitHub credential for the page | GitHub App, this repository only, Contents and Pull requests write, no Workflows; not installed in v1 | Agree | Approve (after v1) |
| D46 | Spend limit | **Erich decides** (financial). Dedicated workspace with his limit plus an app daily budget | Agree | WP13 on staging |
| D47 | Models | Each agent's own model, mapped to pinned IDs; others refused | Agree | Not blocking |

**Block the start of the build:** D11, D14, D15, D17, D18, D36, and N6 below. The architecture assumes the recommended answer on each; D11 and D17 are privacy decisions and D18 a security-risk decision, so they are Erich's in substance, not formalities.

### New decisions from this design

| # | Decision | Options | Our recommendation | Needed by |
| --- | --- | --- | --- | --- |
| N1 | Staging hostname and sign-in | (a) a staging application in the StackWatch identity instance, bound to the admin and a tester group, behind Pangolin login; (b) staging against the mock OIDC server only; (c) a second identity instance | (a). Erich names the hostname and creates its DNS record | Staging |
| N2 | Agents page hostname, sign-in and residual risk | (a) the `agents` Deployment on its own hostname behind Pangolin login, with a second OIDC client bound to `stackwatch-admins`, egress to published ranges only; the residual risks are an Anthropic key in a pod reachable behind Pangolin login, bounded by the workspace spend limit, and a lag of up to 12 hours (15 minutes if idle) before removing someone from `stackwatch-admins` takes effect, because the pod has no Authentik token to re-check groups per request; (b) no public route, reached by port-forward only; (c) leave the Agents page out of v1 | (a). Erich names the hostname. Adding a second client to the identity instance is the review [04-identity-setup](research/04-identity-setup.md) asks for any new application | WP13 |
| N3 | Authentik account left behind after deletion | All options use the same narrowly scoped token (list and delete External users under `stackwatch/`; whether Authentik can narrow it that far is a WP2 deployment verification check). (a) The weekly orphan-check CronJob described under deployment, production only, with its circuit breaker and dry runs: gap up to 7 days after an abandoned unenrollment; the token sits in a pod with no inbound path. (b) The same check monthly: gap up to about 31 days. (c) Web deletes the Authentik account itself at deletion: no gap, but the token sits in the internet-facing web pod, so a web compromise gets the token's full blast radius (list and delete StackWatch identity records). (d) Erich runs the check by hand from his workstation: no token in the cluster, but it depends on him remembering. If the deployment verification shows the token can't be narrowed, (c) gets worse and (a) still keeps the token out of web | (a). Policy wording, **pending the WP2 deployment verification check** for generated usernames and discarded upstream email ([04-identity-setup](research/04-identity-setup.md)): "If you close your account but leave before the last confirmation step, our identity service deletes your sign-in record within 7 days. A social record holds a generated username, display name and provider account ID. An email account record includes the verified sign-in address and password hash." | Launch |
| N4 | Audit record after deletion | (a) keep the deleted user's audit events with the user ID replaced by a peppered hash, for 13 months, then delete; (b) delete all of the user's audit events at deletion, which loses the record of what they did in shared teams; (c) keep them with the raw user ID, which we advise against | (a). Policy wording: "When you delete your account, we keep a record that it was deleted and of the changes it made in shared teams, without your name or email address, for 13 months." | WP11 |
| N5 | Alert email content | (a) link-only: a count, the highest status word and a sign-in link, naming no item, version or stack; (b) item and finding names in the email, which sends stack details to the mail provider and makes the privacy claims in this document false | (a) | WP9 |
| N6 | Review load on the only code owner | (a) keep one code owner, with two fixed review windows a week and small pull requests; (b) add a second code owner, who would also be able to approve production-bound code | (a) for v1; revisit if reviews hold the build up for more than a week | Build start |
| N7 | Accept the residual egress risk in writing (part of D31) | (a) accept until the proxy exists, after the egress IP audit; (b) build the egress proxy before staging | (a) | Staging |

## >_ Other questions from the notes, settled here

| Question | Answer |
| --- | --- |
| KEV product matching with a curated alias table ([01](research/01-data-sources.md) q2) | Yes, with "may affect" wording, vendor and product both agreeing, and human review of generic names (WP17) |
| OSV batch cap ([01](research/01-data-sources.md) q3) | Not needed: local matching |
| endoflife.date Beta status ([01](research/01-data-sources.md) q4) | Vendor the OpenAPI file and check it in the daily drift job |
| Observatory `GET /analyze` ([01](research/01-data-sources.md) q5) | Not used in v1; link to `details_url` |
| Docker images ([01](research/01-data-sources.md) q6) | End-of-life only in v1 |
| Per-product version rules ([01](research/01-data-sources.md) q7) | A reviewed rules file owned by the data engineer role |
| npm semver crate ([03](research/03-rust-web-stack.md)) | Not needed in v1: ranges are not evaluated |
| More than one replica ([03](research/03-rust-web-stack.md)) | One of each in v1, so the in-memory rate limiter is enough |
| Web push crate ([09](research/09-pwa.md)) | Deferred with push; `web-push-native` remains the pick |
| Freshness windows ([08](research/08-ux-and-design-system.md)) | KEV and OSV 3 hours, endoflife.date 24 hours, site scans 14 days |
| Malicious-package rank and wording ([02](research/02-matching-and-data-model.md), [08](research/08-ux-and-design-system.md)) | Rank 1; "Malicious package"; README updated when it works |
| Does Authentik tell the app when a user is deleted? ([04-identity-setup](research/04-identity-setup.md) q10) | 04 found no such notice (Unverified, section 4.8). This design does not depend on one |

## >_ Risks and open items

| Risk or open item | Effect if it goes wrong | Mitigation | Owner role |
| --- | --- | --- | --- |
| A matching bug shows a clean state that is wrong | Users trust a false all-clear | `cannot_evaluate` never reads as clean; freshness windows; daily OSV oracle; mint only after a complete, fresh check | Back-end and API engineer |
| OSV bulk data is larger or slower than measured | Worker memory, disk or database growth | Stream to the scratch volume; four ecosystems only; measure in WP6 before sizing | Data engineer |
| RLS helper functions are slow on large stacks | Slow findings pages | Measure at 5,000 items in WP5; fallback copies `team_id` to child tables | Back-end and API engineer |
| Curated KEV map coverage is thin | Product-level KEV alerts miss products users type | WP17 seeds it; unmatched items say so; extend from user searches | Data engineer |
| Admin MFA cannot be proven in Authentik | Approve stays out | Already the v1 position; a second factor in StackWatch is a later option for Erich | Platform and DevOps engineer |
| Pangolin forwarded headers and path normalisation untested | Rate limits on the wrong key; admin paths reachable | Phase 0 deployment verification; separate admin route regardless | Platform and DevOps engineer |
| Home egress address is trusted somewhere | A compromised pod reaches a service that trusts the home address | Phase 0 egress IP audit; remove the entries or give StackWatch its own egress; Erich's acceptance (N7) | Platform and DevOps engineer; Erich (accept) |
| SHA-256 repository breaks a CI or bot step | Pipeline gaps | Smoke run first; the D36 exit rule | QA and test automation engineer |
| Sign-in inside the installed PWA fails on iOS or Android | Installed app unusable | Test first in WP12; adjust `scope` or open sign-in in the browser | Mobile developer |
| Rust is new to DIO | Slower reviews and incident response | Trial ring with a review date; strict CI gates; runbook; about 112 hours (17%) of contingency left after the review fixes | Software engineering lead |
| Homelab availability: one node, one database instance | Outages and delayed alerts | No uptime promise; operator alerting gate; off-site backups; restore drill; data age shown in the UI | Platform and DevOps engineer |
| Mail deliverability | Alerts land in spam | SPF, DKIM, DMARC; transactional provider; caps and baseline summaries | Platform and DevOps engineer |
| Prompt injection through advisory or user text | An agent proposes a harmful change | Server-side allow-list, no secrets in prompts, no GitHub write path in v1, evaluation set | Security and compliance specialist |
| Only one code owner | Reviews hold up the build | N6; two review windows a week | Software engineering lead; Erich (decide) |
| Legal operator of StackWatch, privacy policy, terms, data licenses, minimum age (13 or 18) | Launch blocked | Attorney review before launch ([06](research/06-security-and-privacy.md) q1, q7) | Business attorney; Erich decides |
| Retention periods (logs, alert history, backups, audit) | Privacy policy can't be written | Proposals above and N4; Erich decides as a privacy matter | Erich; security and compliance specialist |
| Vendor approvals (MDN, mail, Anthropic, DNS resolver; the off-site backup store, log store and heartbeat and uptime service if third-party) | Staging blocked | P42 before staging | Security and compliance specialist |
| No suitable Rust DNS resolver crate with DNS-over-TLS or DNS-over-HTTPS | Site verification falls back to the cluster resolver, which would reopen internal-name probing | Assess ring; choose and test the crate when the lockfile is cut in WP10; if none fits, site grading waits rather than use the cluster resolver | Back-end and API engineer |
| The orphan-check token can't be scoped to `stackwatch/` External users | A leaked token could delete any non-superuser identity account | WP2 deployment verification before the CronJob is deployed; N3 is decided on the result | Platform and DevOps engineer; Erich (decide) |
| Notes still say otherwise on settled points (03 logout and one pod, 10 `/agents` status, 02 tenant model, `deleted_at` and `range_overlap`, 08 sign-in buttons, invite email and Approve) | Builders follow the wrong note | Note owners update their notes after this document passes review | Each note's author role |

## >_ Loop 4 change ledger

Every edit in revision 4, with the finding it closes. Reviewers can read this section first.

| Edit | Where | Closes |
| --- | --- | --- |
| Orphan check runs in production only; staging has no CronJob and no token Secret | Deployment, orphan-account check; components table | O-1 |
| Members of `stackwatch-admins` and of the staging tester group (N1, option a) are never candidates | Deployment, orphan-account check | O-1 |
| Only subjects for the configured production issuer are matched | Deployment, orphan-account check | O-1 |
| Circuit breaker: no deletions if the subject list is empty, shrank more than 10% since the last run, or candidates exceed max(5, 2% of External users under `stackwatch/`) | Deployment, orphan-account check; components table | O-1 |
| Dry runs on the first two runs and after any configuration change; the restore runbook suspends the CronJob until a checked dry run | Deployment, orphan-account check | O-1 |
| Run counts written to `ops.job_run`; aborts reach Erich through the `job_run` alert rule, extended to aborts | Deployment, orphan-account check; operator alerting | O-1 |
| `sw_orphan` gains `INSERT` and `SELECT` on `ops.job_run` | Data model, roles | O-1 (needed to record and compare run counts) |
| Tests for the empty list, over-cap and shrink aborts, dry runs, excluded groups and the staging overlay | Testing approach | O-1 |
| N3 option (a) names the safeguards | N3 row | O-1 |
| Match queue consumed by a single serial loop under one advisory lock; `FOR UPDATE SKIP LOCKED` removed | `ops` schema; matching | n-a |
| Baseline rule 3 applies only to records stored before the evaluator's re-evaluation run started; test added | Finding lifecycle; testing approach | n-b |
| D17 now points to the "What leaves StackWatch" table as the single list | D17 row | Step 5 note |
| `offsite-copy` CronJob placed as a component, with its credentials, egress row and diagram nodes (with the primary and off-site backup stores) | Components table; egress table; backups; diagram | Step 5 note |
| "20% contingency" in the risks table replaced by about 112 hours (17%); the "about 700 hours" heading reworded; loop 4 hours recorded; Summary and planning line updated | Risks; estimate; Summary | Step 5 note |
| Status line updated to revision 4 | Status | Housekeeping |
| `job_run` gains a `details` jsonb column (counts, dry-run flag, configuration fingerprint) and an `aborted` outcome, so the orphan check's writes have a place to go | Data model, `ops` schema; orphan-account check | L4-1/2/3 (step 6 notes) |
| RPO stated for both stores: 15 minutes for the primary store, up to 24 hours for the off-site copy (daily schedule) | Backups targets; D33 | L4-1/2/3 (step 6 notes) |
| Off-site copy credential cannot delete or overwrite existing copies (object lock, append-only key, or versioning with at least 30 days' retention); primary-store credential held by `offsite-copy` is read-only | Backups; WP14 | L4-1/2/3 (step 6 notes) |

**Additions beyond the list, each needed by a listed fix:**
- `sw_orphan`'s `INSERT` and `SELECT` on `ops.job_run`: O-1 requires run counts in `job_run` and a comparison with the last run.
- The off-site copy job's read credential for the primary store: it can't copy backups without one. It was implied before, and is now stated.
- A daily schedule for the off-site copy: placing the job as a component needs a schedule. It means off-site copies can be up to a day behind; the 15-minute RPO applies to the primary store.

**Self-check of the changed sections:**
- New credentials: the primary-store read credential, now explicit, held only by `offsite-copy`. No other new credential or token.
- New egress: the `offsite-copy` row, which makes an existing flow explicit. No other change.
- New write paths: `sw_orphan` writes `ops.job_run` only.
- Removed behaviour: orphan checks in staging, and row locking in the match consumer.
- Cross-references re-checked: about 112 hours of contingency appears in the Summary, the planning line, the loop 4 note and the risks table (with 17% in the last two); 129 and 115 appear only in the loop 2 note; totals stay 400, 645, 993 and about 774. The flows table, D17, D33 and N3 agree. The N1 tester group the exclusion relies on is the one N1 names.

## >_ Sources

The ten research notes in [research/](research/), retrieved 2026-12-01, and the pages linked in the build-versus-buy section, read 2026-12-02. Every fact about a source, crate, service or standard is cited in the note it came from; this document adds design choices, which are labelled as settlements, decisions or recommendations.

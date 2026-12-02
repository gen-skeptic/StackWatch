# StackWatch security and privacy

Retrieved 2026-12-01. Research for the architecture step: threat model, controls and privacy obligations for a public, multi-tenant StackWatch. Sources are primary (OWASP, the htmx and crate docs, RustSec, GitHub docs, PostgreSQL docs, NIST, statutes and regulators) and linked where each fact is used. Proposed limits and timeouts are design choices, labelled "proposed", not facts.

The legal points below are issue-spotting only. They are not legal advice and need review by a licensed attorney before anything is published.

## >_ Summary

- **Target [OWASP ASVS 5.0](https://github.com/OWASP/ASVS/tree/master/5.0/en) Level 2** for the app, with selected Level 3 controls for the admin Agents page. ASVS itself says "most applications should be striving to achieve this level" ([What is the ASVS](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x03-What-is-the-ASVS.md)).
- **The stack list is the crown jewel.** A list of what a business runs, joined to its known vulnerabilities, is a ready-made target list. Treat cross-tenant reads as the top risk: scope every query in code, and add PostgreSQL row-level security as a second wall.
- **Pasted `docker-compose.yml` files will contain secrets.** Parse them in memory, keep only image names and tags, and never store or log the raw paste.
- **htmx works under a strict CSP** (`script-src 'self'`, no `unsafe-inline`, no `unsafe-eval`) once `allowEval`, `allowScriptTags` and `includeIndicatorStyles` are turned off.
- **Observatory results are already public.** MDN lets anyone scan any domain and publishes each domain's scan history ([FAQ](https://developer.mozilla.org/en-US/observatory/docs/faq)). One-off scans are low risk; recurring monitoring and alerts should need DNS TXT domain verification.
- **Do not send alerts to an address the IdP asserted.** Microsoft says its `email` claim "isn't guaranteed to be correct and is mutable" ([ID token claims](https://learn.microsoft.com/en-us/entra/identity-platform/id-token-claims-reference)). StackWatch collects and verifies the alert address itself and doesn't use upstream email, in line with [04-identity-setup.md](04-identity-setup.md).
- **The Florida Digital Bill of Rights' controller duties very likely don't apply** (its threshold starts at $1 billion in revenue). GDPR and UK GDPR turn on whether StackWatch targets EU or UK users. A privacy policy is still needed: California's CalOPPA has no size threshold.

## >_ Threat model

Method: STRIDE per trust boundary ([OWASP threat modeling cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Threat_Modeling_Cheat_Sheet.html), [Microsoft STRIDE categories](https://learn.microsoft.com/en-us/azure/security/develop/threat-modeling-tool-threats)).

**Assets:** stack inventories and alert history (security-sensitive); team memberships and roles; account data (email, name, IdP subject); session cookies; secrets (OIDC client secret, database and mail credentials, the agents' GitHub and model credentials); the public repository and its release artifacts; the sending reputation of the mail domain.

**Trust boundaries:** browser to the reverse proxy and app; app to Authentik and the upstream social IdPs; app to PostgreSQL; background workers to the feeds (CISA KEV, OSV.dev, endoflife.date) and to the MDN Observatory API; app to the mail provider; CI on GitHub to the release artifacts; the Agents page to model providers and to GitHub.

| STRIDE | Main threats to StackWatch | Primary controls (sections below) |
| --- | --- | --- |
| Spoofing | Account takeover by linking social accounts on a matching email; session theft or fixation; forged OIDC callbacks | Identify users by `iss` + `sub` only; rotate the session ID at login; `state`, `nonce` and PKCE |
| Tampering | Cross-tenant writes through guessed IDs (IDOR); CSRF; mass assignment; a compromised dependency or GitHub Action | Tenant-scoped queries plus RLS; CSRF tokens; typed form structs; supply-chain controls |
| Repudiation | No record of who invited whom, changed roles, deleted a stack or approved an agent change | Append-only audit events for team, role, deletion and admin actions |
| Information disclosure | One tenant reads another's stack; secrets in pasted compose files land in logs; IdP tokens or IPs kept longer than needed | Isolation tests; no raw-paste storage; log scrubbing; retention limits |
| Denial of service | YAML alias bombs; scan flooding; alert storms after a big KEV drop; upstream feed outages | Parser budgets and body limits; per-user and global quotas; queued work; digests |
| Elevation of privilege | A viewer promotes themselves; an invite reused or redirected; prompt injection steers an agent to a harmful code change | Server-side role checks; single-use bound invites; human-approved agent changes with scoped credentials |

## >_ Tenant isolation

- **Model.** Every stack belongs to a team, and a user's personal stacks live in a personal team, so one rule covers both. Authorization rules are written down per action and role ([ASVS 8.1.1](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x17-V8-Authorization.md), L1).
- **Scope every query.** Take the tenant from the server-side session and the current membership, never from a form field or path alone. The [OWASP multi-tenant cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Multi_Tenant_Security_Cheat_Sheet.html) says to "treat client-supplied tenant identifiers as selectors only". Use repository functions that take a `TenantId` from the session as a required argument, so an unscoped query is hard to write. This meets ASVS 8.2.2 (L1, IDOR and BOLA) and 8.4.1 (L2, cross-tenant controls).
- **Row-level security: worth it, with care.** SQLx checks SQL against the schema, but that doesn't check authorization, so RLS catches the query that forgot its `WHERE team_id`. The PostgreSQL facts that shape the design ([PostgreSQL 19 docs](https://www.postgresql.org/docs/current/ddl-rowsecurity.html)):
  - superusers and roles with `BYPASSRLS` always bypass policies, and table owners do too unless the table uses `FORCE ROW LEVEL SECURITY`;
  - with RLS on and no policy, the default is deny;
  - unique and foreign-key checks bypass RLS, which can leak whether a row exists ("covert channel").
- **The SQLx pattern.** Connect as a dedicated role that owns no tables and has no `BYPASSRLS`. Run each request in a transaction that starts with `SELECT set_config('app.user_id', $1, true)`: with `is_local = true` the value "will only apply during the current transaction" ([system administration functions](https://www.postgresql.org/docs/current/functions-admin.html)), so it can't leak to the next request on a pooled connection. Policies read it with `current_setting('app.user_id', true)`, which returns NULL rather than an error when it isn't set, so the policy denies. The alert matcher reads across all tenants, so it uses a separate role and pool with policies written for that job. Avoid unique constraints that span tenants (for example a globally unique stack name).
- **Test isolation.** Integration tests sign in as two users on two teams and check that every read and write route denies cross-team access, running "through the same role, connection path, and pooling mode used by the application" (multi-tenant cheat sheet).
- **Invites and roles.** Proposed roles: owner, editor, viewer.
  - An invite is a random token with at least 128 bits, stored hashed, single-use, time-limited, revocable, and bound to one team and one role.
  - Accepting needs a signed-in user. Never attach an invite to an account just because the emails match: the OpenID Connect spec says only `sub` and `iss` together are a stable identifier ([OIDC Core 5.7](https://openid.net/specs/openid-connect-core-1_0.html#ClaimStability)).
  - Only owners invite owners or change roles. The last owner can't leave or be demoted. Role changes apply immediately ([ASVS 8.3.2](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x17-V8-Authorization.md), L1).
  - Bind forms to typed structs that list only the editable fields ([ASVS 15.3.3](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x24-V15-Secure-Coding-and-Architecture.md), mass assignment).

## >_ Sessions and sign-out

- **Server-side sessions** in PostgreSQL (for example [`tower-sessions`](https://docs.rs/tower-sessions/latest/tower_sessions/) with its SQLx store), not OIDC tokens in cookies. Keep IdP tokens in the server-side session only, and drop the access token once sign-in is done if nothing calls Authentik on the user's behalf ([ASVS 10.1.1](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x19-V10-OAuth-and-OIDC.md)).
- **Cookie flags:** `__Host-` prefix, `Secure`, `HttpOnly`, `Path=/`, no `Domain` ([ASVS 3.3.1, 3.3.3, 3.3.4](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x12-V3-Web-Frontend-Security.md); [OWASP session cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html)).
  - `tower-sessions` defaults to `Secure`, `HttpOnly` and `SameSite=Strict` ([`SessionManagerLayer`](https://docs.rs/tower-sessions/latest/tower_sessions/service/struct.SessionManagerLayer.html)).
  - Proposed: `SameSite=Lax` for the session cookie, because users arrive from alert emails and a `Strict` cookie isn't sent on cross-site top-level navigations ([MDN Set-Cookie](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Set-Cookie)). CSRF tokens cover the gap.
  - The short-lived cookie that holds `state`, `nonce` and the PKCE verifier must be `Lax`, since the IdP's redirect back is a cross-site navigation.
- **Rotate at login.** Issue a new session ID on sign-in and on every re-authentication, and end the old one ([ASVS 7.2.4](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x16-V7-Session-Management.md), L1). In `tower-sessions` that is `Session::cycle_id()` ([docs](https://docs.rs/tower-sessions/latest/tower_sessions/struct.Session.html)).
- **Timeouts (proposed).** For users: 1 hour idle and 24 hours absolute. That matches the NIST SP 800-63B-4 AAL2 "SHOULD" values; for comparison, AAL1 asks only for an overall timeout of no more than 30 days ([NIST AALs](https://pages.nist.gov/800-63-4/sp800-63b/aal/)). For the admin Agents page: 15 minutes idle and 12 hours absolute (the AAL3 values). Store the login time in the session and enforce the absolute limit in middleware. Document both limits ([ASVS 7.1.1, 7.3.1, 7.3.2](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x16-V7-Session-Management.md), L2).
- **Logout.** Use `POST /logout`, protected by CSRF, which deletes the session row (ASVS 7.4.1). It answers with a `200` page (as [09-pwa.md](09-pwa.md) specifies) that sends `Clear-Site-Data: "cache", "storage"` and expires the session cookie explicitly (same `__Host-` name, `Path=/`, `Secure`, `Max-Age=0`; [MDN Set-Cookie](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Set-Cookie)).
  - Don't send `"cookies"`, even though the session cheat sheet lists it: MDN says it "affects the entire registered domain, including subdomains" ([MDN Clear-Site-Data](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Clear-Site-Data)). On a `stackwatch.dautel.io` response that would clear cookies on every `dautel.io` subdomain. `"cache"` and `"storage"` are scoped to the response's origin.
  - The page then sends the user on to Authentik's `end_session_endpoint` with `id_token_hint` and a registered `post_logout_redirect_uri` ([OIDC RP-Initiated Logout 1.0](https://openid.net/specs/openid-connect-rpinitiated-1_0.html)). Without this the Authentik session lives on: NIST notes that ending an RP session doesn't end the IdP session ([800-63B session](https://pages.nist.gov/800-63-4/sp800-63b/session/)).
- **Account deletion and deactivation** end all of the user's sessions ([ASVS 7.4.2](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x16-V7-Session-Management.md), L1).

## >_ CSRF with htmx

- **Layer three controls.** OWASP calls `SameSite` "useful as a defense-in-depth control" but not a replacement, and says stateful apps should use the synchronizer token pattern ([CSRF cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Cross-Site_Request_Forgery_Prevention_Cheat_Sheet.html)). The three:
  1. a per-session synchronizer token stored in the server-side session and compared in constant time on every non-GET request;
  2. a `Sec-Fetch-Site` check (reject `cross-site`), with an `Origin` fallback that rejects a missing or `null` origin;
  3. `SameSite=Lax`.
- **State changes are never GET** ([ASVS 3.5.3](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x12-V3-Web-Frontend-Security.md), L1).
- **Attaching the token without script.** The htmx docs recommend `hx-headers` on `<html>` or `<body>` so every request carries the token ([htmx security](https://htmx.org/docs/#security)), for example `<body hx-headers='{"X-CSRF-Token":"…"}'>`. That is a JSON attribute, not inline script, so it works under the CSP below. Askama's HTML escaping keeps the token from breaking out of the attribute. Plain forms also carry a hidden `csrf_token` input, so they work without JavaScript. With `hx-boost`, htmx doesn't swap `<body>`, so a per-session token (not per-request) avoids stale values.
- **Login CSRF.** The `state` parameter and PKCE protect the OIDC callback ([ASVS 10.1.2, 10.2.1](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x19-V10-OAuth-and-OIDC.md); [RFC 9700](https://www.rfc-editor.org/rfc/rfc9700)).

## >_ Content-Security-Policy and XSS

**Proposed policy**, sent as a response header on every HTML response:

```text
default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self';
connect-src 'self'; manifest-src 'self'; worker-src 'self';
form-action 'self' https://login.stackwatch.dautel.io; frame-ancestors 'none';
base-uri 'none'; object-src 'none'
```

- **The PWA needs two directives.** `manifest-src` falls back to `default-src` ([MDN manifest-src](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/manifest-src)), so under `default-src 'none'` the web app manifest would be blocked without `manifest-src 'self'`. `worker-src 'self'` is set explicitly for the service worker, as [09-pwa.md](09-pwa.md) recommends ([MDN worker-src](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/worker-src)).
- **The Authentik host is proposed.** `login.stackwatch.dautel.io` is the proposed host of StackWatch's own Authentik instance ([04-identity-setup.md](04-identity-setup.md)). Update the policy if it changes. [03-rust-web-stack.md](03-rust-web-stack.md) now proposes the same policy; the architect confirms it at step 3.

- **ASVS 3.4.3 (L2)** requires at least `object-src 'none'`, `base-uri 'none'` and either an allowlist or nonces ([V3](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x12-V3-Web-Frontend-Security.md)). A `'self'` allowlist meets L2, provided the origin never serves user-supplied files or JSONP. L3 would need per-response nonces.
- **`form-action` must list the Authentik origin.** Chrome applies `form-action` to redirects after a form POST, and Firefox doesn't ([MDN form-action](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/form-action)). A sign-in or logout form that ends at the IdP would otherwise break in Chrome.
- **Serve htmx from the app**, not a CDN; ASVS 3.6.1 (L3) requires SRI for external assets.
- **Other headers:** HSTS of at least one year (3.4.1), `X-Content-Type-Options: nosniff` (3.4.4), a `Referrer-Policy` (3.4.5) and `Cross-Origin-Opener-Policy: same-origin` (3.4.8, an L3 item that costs one header).

**htmx configuration.** htmx 2.x reads config from a meta tag ([reference](https://htmx.org/reference/)), so no script is needed:

```html
<meta name="htmx-config" content='{"allowEval":false,"allowScriptTags":false,"includeIndicatorStyles":false,"selfRequestsOnly":true,"historyCacheSize":0}'>
```

- **`allowEval:false`** turns off `hx-on:*`, event filters and the `js:` prefix in `hx-vals` and `hx-headers` ([htmx security](https://htmx.org/docs/#security)), so the CSP needs no `unsafe-eval`. Don't use `hx-on` anywhere: put behaviour in static `.js` files.
- **`allowScriptTags:false`** stops htmx from running `<script>` tags in swapped content.
- **`includeIndicatorStyles:false`** stops htmx from adding its own indicator style element, which a `style-src 'self'` policy would block. Ship the `.htmx-indicator` CSS in the app's stylesheet instead.
- **`historyCacheSize:0`** keeps page HTML, including stack data, out of `localStorage` ([ASVS 14.3.3](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x23-V14-Data-Protection.md)).
- **`selfRequestsOnly`** is already `true` by default.

**XSS from user-supplied names.** Team, stack and product names, package names from pasted files, and the text and links from the feeds are all untrusted.

- Askama escapes HTML for `.html` templates by default ([configuration](https://askama.rs/en/stable/configuration.html)), but it picks the escaper by file extension, not by context.
- So never use `|safe` on user or feed data, and never put it inside `<script>`, `<style>`, event attributes or unquoted attributes.
- Allow only `https:` and `http:` URLs in `href`. Advisory reference links come from third parties and could be `javascript:` links.
- Escaped output can't create `hx-*` attributes, which is the htmx injection path ([htmx security](https://htmx.org/docs/#security)).
- In alert emails, keep user-supplied names out of headers such as the Subject, and HTML-escape them in bodies ([ASVS 1.2.1](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x10-V1-Encoding-and-Sanitization.md), L1).

## >_ Parsing pasted files

- **Body limits.** Axum's default body limit is 2 MB for `Bytes`, `String`, `Json` and `Form` ([`DefaultBodyLimit`](https://docs.rs/axum/latest/axum/extract/struct.DefaultBodyLimit.html)). Proposed: a smaller per-route limit (for example 256 KiB) on the paste routes, and a cap on how many entries are extracted. Document the types and sizes ([ASVS 5.1.1](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x14-V5-File-Handling.md)).
- **JSON (`package.json`).** Deserialize into a typed struct that reads only the dependency maps. serde_json can only parse unbounded depth with its opt-in `unbounded_depth` feature ([docs](https://docs.rs/serde_json/latest/serde_json/struct.Deserializer.html)), so don't enable that feature.
- **YAML (`docker-compose.yml`). Choose the crate carefully:**
  - `serde_yaml` is published as `0.9.34+deprecated` ([crates.io](https://crates.io/crates/serde_yaml)) and has an old uncontrolled-recursion advisory ([RUSTSEC-2018-0005](https://rustsec.org/packages/serde_yaml.html));
  - `yaml-rust` is unmaintained ([RUSTSEC-2024-0320](https://rustsec.org/packages/yaml-rust.html));
  - `serde_yml` is "unsound and unmaintained" ([RUSTSEC-2025-0068](https://rustsec.org/packages/serde_yml.html));
  - [`serde-saphyr`](https://docs.rs/serde-saphyr/latest/serde_saphyr/) is maintained and has a [`Budget`](https://docs.rs/serde-saphyr/latest/serde_saphyr/struct.Budget.html) with `max_aliases` (default 50,000), `max_depth` (64), `max_nodes` (250,000), `max_reader_input_bytes` (256 MB) and an alias-to-anchor ratio check. Its docs call the defaults "intentionally quite permissive".
- **Proposed YAML settings.** Use tight budgets: low alias and node counts and a small depth. Set `max_inclusion_depth` to `0`, which turns off its `!include` support. Allow one document.
- **Treat compose content as data.** Don't resolve `include:`, `extends:`, `env_file:` or `${VAR}` interpolation. Read only `services.*.image`. Parse on a blocking thread with a timeout (ASVS 15.2.2, L2).
- **Secrets in pastes.** Compose files often carry passwords in `environment:`. Never store, log or trace the raw body, and don't echo it in error pages. Tell users in the paste UI that only image names are kept.

## >_ Observatory scans of hosts the user may not own

- **What MDN allows.** The Observatory API (`POST /api/v2/scan?host=`) caches results for a one-minute cooldown per host ([mdn-http-observatory](https://github.com/mdn/mdn-http-observatory/blob/main/README.md)). MDN states that "anyone can choose to scan any domain, and the scan history for each domain is public" ([FAQ](https://developer.mozilla.org/en-US/observatory/docs/faq)).
- **Risk.** A one-off scan through StackWatch reveals nothing new about a third party. The risks are elsewhere:
  - StackWatch becomes a quiet, recurring recon or monitoring tool for sites the user doesn't control;
  - it keeps a list linking users to third-party domains;
  - it could be used to flood MDN's API, harming a shared public service.
- **No SSRF from the scan itself**, because MDN, not the homelab, fetches the target. HTTP-file domain verification would bring SSRF back, since StackWatch would then fetch arbitrary hosts from inside the cluster ([ASVS 1.3.6](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x10-V1-Encoding-and-Sanitization.md); [SSRF cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Server_Side_Request_Forgery_Prevention_Cheat_Sheet.html)).
- **Proposed.** Validate input as a public DNS name (no IPs, ports, paths, single-label or reserved local names). Allow one-off scans of any such host, rate-limited and served from cache. Require **DNS TXT verification** (a random token at a fixed label, the same idea as ACME `dns-01`, [RFC 8555 8.4](https://www.rfc-editor.org/rfc/rfc8555#section-8.4)) before a host can be monitored on a schedule or trigger alerts. Re-check verification periodically.
- **This conflicts with other notes.** [01-data-sources.md](01-data-sources.md) and the README's "websites you own" call for verification before any scan. It is one consolidated decision for Erich in [docs/README.md](../README.md) (cross-note conflicts).

## >_ Abuse and rate limiting

- **Anti-automation is L2** ([ASVS 2.4.1](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x11-V2-Validation-and-Business-Logic.md)). Document per-user and global limits ([ASVS 2.1.3](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x11-V2-Validation-and-Business-Logic.md)) and the expensive functions ([15.1.3](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x24-V15-Secure-Coding-and-Architecture.md)).
- **Sign-up spam through social logins.** Rate-limit enrollment per IP at the IdP; the Authentik enrollment flow is covered in 04. Give new accounts low quotas (stacks, items, scans per day) until they verify an alert address.
- **Alert and email abuse.**
  - Send mail only to addresses the account has confirmed by a link StackWatch sent, never to free-text recipients or upstream addresses.
  - Cap emails per account per day and roll bursts into a digest; a large KEV addition shouldn't send hundreds of mails.
  - Invite emails carry no free text from the inviter, so the mail domain can't be used as a spam relay.
  - Alerts count as "transactional or relationship" messages under CAN-SPAM, which still bars false or misleading routing information ([FTC guide](https://www.ftc.gov/business-guidance/resources/can-spam-act-compliance-guide-business)).
- **Scan flooding.** Use a per-user quota, a global queue, per-host caching longer than MDN's cooldown, and backoff on MDN errors.
- **Implementation.** [`tower_governor`](https://crates.io/crates/tower_governor) handles per-key limits in Axum. Key limits on the client IP only as passed by the trusted proxy ([ASVS 15.3.4](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x24-V15-Secure-Coding-and-Architecture.md), L2); never trust a client-supplied `X-Forwarded-For`.

## >_ Rust supply chain

| Control | What it does | Proposed use |
| --- | --- | --- |
| [cargo-audit](https://github.com/rustsec/rustsec/tree/main/cargo-audit) / [RustSec](https://rustsec.org/) | Checks `Cargo.lock` against the RustSec advisory database | Covered by cargo-deny's `advisories` check in CI; run nightly too, so new advisories surface without a push |
| [cargo-deny](https://embarkstudios.github.io/cargo-deny/) | Advisories, licenses, banned crates, allowed sources | Required CI gate; ban the YAML crates above; allow only crates.io as a source |
| [cargo-vet](https://mozilla.github.io/cargo-vet/) | Records human audits of dependencies and imports others' audits | Trial after the first release; import published audit sets before auditing by hand |
| [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo) | CycloneDX SBOM from the Cargo graph | Generate on each release (ASVS 15.1.2, L2) |
| [Artifact attestations](https://docs.github.com/en/actions/how-tos/security-for-github-actions/using-artifact-attestations/using-artifact-attestations-to-establish-provenance-for-builds) | Signed provenance and SBOM attestations via `actions/attest` | Attest the container image (`push-to-registry`) and the SBOM (`sbom-path`); verify with `gh attestation verify` before deploy |
| [Pin Actions by SHA](https://docs.github.com/en/actions/reference/security/secure-use) | Guards against a backdoored action tag | Pin every `uses:` to a full commit SHA, or adopt the [workflow lockfile](https://docs.github.com/en/actions/concepts/security/workflow-dependency-lockfiles), which GitHub says "supersedes SHA pinning" |
| [Dependabot](https://docs.github.com/en/code-security/dependabot/ecosystems-supported-by-dependabot/supported-ecosystems-and-repositories) | Version and security update PRs | Enable for `cargo` and `github-actions`, grouped weekly |

- **Workflow hygiene** ([secure use](https://docs.github.com/en/actions/reference/security/secure-use)): a read-only default `GITHUB_TOKEN`, raised per job; no `pull_request_target`; untrusted input passed through environment variables.
- **No self-hosted runners for this public repo.** GitHub warns that on public repositories "any user can open pull requests against the repository and compromise the environment". A homelab runner would put the cluster within reach of strangers' pull requests.
- **Define remediation time frames** for vulnerable components ([ASVS 15.1.1, 15.2.1](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x24-V15-Secure-Coding-and-Architecture.md), L1).

## >_ Secrets

- **Inventory:** OIDC client secret, database credentials, mail credentials, any cookie-signing key, and the agents' GitHub and model credentials. Each has one owner and one purpose ([ASVS 13.3.1, 13.3.2](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x22-V13-Configuration.md), L2).
- **Storage.** Keep secrets in the cluster's secrets management, encrypted at rest (05 covers the mechanism), mounted only into the pods that need them. Never in the repo, images, logs or htmx responses. Push protection for users is on by default on GitHub.com and blocks pushes of secrets to public repos ([push protection](https://docs.github.com/en/code-security/secret-scanning/introduction/about-push-protection)).
- **In code.** Wrap secrets in [`secrecy`](https://crates.io/crates/secrecy) types so they don't reach `Debug` output or traces.
- **Least privilege.** The app's database role has DML only on its own tables; migrations run as a separate role (13.2.2).
- **Rotation.** Document a rotation schedule ([ASVS 13.1.4](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x22-V13-Configuration.md), L3); rotate at once on suspected exposure or a contributor leaving ([OWASP secrets cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Secrets_Management_Cheat_Sheet.html)).
- **Agents.** The agent runtime never sees application secrets.

## >_ ASVS 5.0 target

Target **Level 2**, which covers all L1 and L2 requirements ([levels](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x03-What-is-the-ASVS.md)). For the Agents page, also adopt **8.4.2** (layered admin access) and **7.5.3** (step-up before sensitive operations) from L3. Adopt these first, in build order:

| Area | Requirements (level) |
| --- | --- |
| Authorization and tenancy | 8.1.1, 8.2.1, 8.2.2, 8.3.1 (L1); 8.4.1 (L2) |
| Sessions | 7.2.1, 7.2.3, 7.2.4, 7.4.1, 7.4.2 (L1); 7.1.1, 7.3.1, 7.3.2, 7.4.4 (L2) |
| OIDC client | 10.1.2, 10.2.1, 10.5.1, 10.5.2, 10.5.4 (L2) |
| Browser and CSRF | 3.3.1, 3.4.1, 3.5.1, 3.5.3 (L1); 3.3.2, 3.3.3, 3.3.4, 3.4.3, 3.4.4, 3.4.6 (L2) |
| Input, output and parsing | 1.2.1, 2.2.1 (L1); 1.3.6, 1.5.2, 2.4.1, 5.1.1, 15.2.2 (L2) |
| Data, secrets and logging | 14.2.1 (L1); 13.3.1, 14.2.4, 16.2.5, 16.3.1, 16.3.2, 16.4.1, 16.5.1 (L2) |
| Components | 15.1.1, 15.2.1 (L1); 15.1.2 (L2) |

## >_ Privacy

**Data StackWatch would hold, and the minimum to keep**

| Data | Why | Proposed minimization and retention |
| --- | --- | --- |
| Authentik `sub` (with issuer) | Stable account key ([OIDC Core 5.7](https://openid.net/specs/openid-connect-core-1_0.html#ClaimStability)) | Kept for the account's life |
| Email (StackWatch-verified) | Alerts, invites | Collected and verified by StackWatch itself; upstream email is not used, in line with [04-identity-setup.md](04-identity-setup.md)'s recommendation to discard it. Kept for the account's life |
| Display name | UI, team member lists | Optional and user-editable |
| Stacks, team membership, alert history | The service | Delete with the team; trim alert history after a set period |
| Hostnames scanned | Observatory feature | Unverified one-off scans kept briefly |
| IP address, user agent | Security logs, rate limits | Short fixed retention; never in analytics |
| Raw pastes, IdP tokens | Not needed | Not stored |

- **Classify the data and document its protection levels** ([ASVS 14.1.1, 14.1.2](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x23-V14-Data-Protection.md)). Treat stack inventories as confidential.
- **Match feeds locally.** OSV publishes full data dumps for offline matching ([OSV data](https://google.github.io/osv.dev/data/)). Matching against local copies of OSV, KEV and endoflife.date keeps each user's stack from being sent to third parties.
- **Account deletion.** A self-service "delete account" removes the user, their memberships and their personal team, and transfers or deletes shared teams by rule. It ends their sessions and removes the matching Authentik account; how is an open question for the architect. Backups age the data out on their own schedule, which the privacy policy states.

**Florida Digital Bill of Rights.** A "controller" must be a for-profit business that, among other things, "makes in excess of $1 billion in global gross annual revenues" and meets one of three tests: 50% or more of revenue from online ads, a smart speaker with a voice assistant, or an app store with at least 250,000 apps ([s. 501.702(9)](http://www.leg.state.fl.us/statutes/index.cfm?App_mode=Display_Statute&URL=0500-0599/0501/Sections/0501.702.html)). StackWatch's operator would not meet this. Two provisions reach further:

- [s. 501.715](http://www.leg.state.fl.us/statutes/index.cfm?App_mode=Display_Statute&URL=0500-0599/0501/Sections/0501.715.html) bars selling sensitive data without consent, and applies without the revenue test. StackWatch shouldn't sell data at all.
- Florida's breach law, [s. 501.171](http://www.leg.state.fl.us/statutes/index.cfm?App_mode=Display_Statute&URL=0500-0599/0501/Sections/0501.171.html), requires "reasonable measures" and notice within 30 days. Its "personal information" includes a username or email "in combination with a password or security question and answer". StackWatch stores no passwords, so it may fall largely outside that definition; an attorney should confirm.

**California.** The CCPA applies above $25 million in revenue, among other tests ([CA AG](https://oag.ca.gov/privacy/ccpa)); the figure is CPI-adjusted to $26,625,000 from 2025 ([CPPA](https://cppa.ca.gov/regulations/cpi_adjustment.html)), so it very likely doesn't apply. CalOPPA ([B&P Code 22575](https://leginfo.legislature.ca.gov/faces/codes_displaySection.xhtml?lawCode=BPC&sectionNum=22575)) has no size threshold. It requires a posted privacy policy, including how the site responds to Do Not Track signals ([CA AG guide](https://oag.ca.gov/sites/all/files/agweb/pdfs/cybersecurity/making_your_privacy_practices_public.pdf)).

**GDPR and UK GDPR.** Article 3(2) reaches a non-EU operator that offers services to people in the Union, paid or free, or monitors their behaviour there ([GDPR](https://eur-lex.europa.eu/eli/reg/2016/679/oj); [UK GDPR art. 3](https://www.legislation.gov.uk/eur/2016/679/article/3)). Recital 23 and the [EDPB territorial-scope guidelines](https://www.edpb.europa.eu/our-work-tools/our-documents/guidelines/guidelines-32018-territorial-scope-gdpr-article-3-version_en) say a site merely being reachable isn't enough. EU languages or currencies, or marketing to EU users, point towards targeting. An English, US-focused StackWatch that doesn't market abroad is arguably outside scope even if some EU or UK residents sign up, but this is fact-specific. The recommendation is to apply GDPR-grade rights (access, export, deletion) to everyone anyway, since they cost little.

**Children.** COPPA applies to general-audience sites with "actual knowledge" of collecting data from children under 13 ([FTC FAQ](https://www.ftc.gov/business-guidance/resources/complying-coppa-frequently-asked-questions)). Set a minimum age in the terms.

**Privacy policy must cover:**

- the operator's identity and contact details;
- the data collected (table above) and why;
- who receives it: the IdPs (Google, GitHub, Microsoft) and Authentik, the mail provider, MDN (scanned hostnames), and any model provider used by the Agents page;
- retention periods;
- user rights and how to delete an account;
- security measures and the breach notice process;
- the Do Not Track disclosure;
- children;
- how changes are announced, and the effective date.

**Terms of use must cover:**

- acceptable use: scan only hosts you are allowed to test, no automation abuse;
- no warranty that alerts are complete, accurate or timely, since the data comes from third parties;
- not professional security advice;
- limitation of liability;
- minimum age;
- suspension and termination;
- governing law;
- attribution for the data sources. OSV's upstream sources carry their own licenses, for example CC-BY 4.0 for the GitHub Advisory Database and CC-BY-NC-ND 4.0 for one source ([OSV data](https://google.github.io/osv.dev/data/)), so licenses must be checked before redistributing.

**Cookie notice.** If StackWatch sets only the session, CSRF and OIDC-state cookies, they fall under the "strictly necessary" exemption in ePrivacy art. 5(3) ([Directive 2002/58/EC](https://eur-lex.europa.eu/eli/dir/2002/58/oj)) and PECR reg. 6 ([PECR](https://www.legislation.gov.uk/uksi/2003/2426/regulation/6); [ICO guidance](https://ico.org.uk/for-organisations/direct-marketing-and-privacy-and-electronic-communications/guidance-on-the-use-of-storage-and-access-technologies/)), so no consent banner is needed. List them in the privacy policy. Adding analytics or third-party embeds changes this.

## >_ Agents page (high level)

The Agents page is covered in detail in [07-agent-console.md](07-agent-console.md). At the security level:

- **Prompt injection.** It's the top LLM risk ([OWASP LLM01:2025](https://genai.owasp.org/llmrisk/llm01-prompt-injection/); [prevention cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/LLM_Prompt_Injection_Prevention_Cheat_Sheet.html)). Advisory text, package names, KEV notes and user-named stacks are all written by outsiders. Any agent that reads them can be steered by instructions hidden in that text. Delimiting the data helps but is not a control; the limits below are.
- **Commit authority.**
  - Agents propose changes as pull requests only.
  - Their GitHub credential is scoped to one repo, can't merge, approve, change settings or edit `.github/workflows`, and can't push to `main`.
  - Branch rules require Erich's review of the final commit.
  - CI on agent PRs runs without deploy secrets.
  - Agents hold no production database or cluster credentials.
  - Every proposal and approval is logged.
- **Data.** Don't send users' stacks or personal data to a model provider unless the privacy policy says so.
- **Admin access.** Erich's admin group in Authentik, with MFA checked from the IdP's claims ([ASVS 6.8.4](https://github.com/OWASP/ASVS/blob/master/5.0/en/0x15-V6-Authentication.md)), the shorter admin session limits above, and step-up before approving a change.

## >_ Decisions for Erich

1. **Observatory scans of hosts the user may not own.**
   - Options: (a) one-off scans of any public host, with DNS TXT verification required for monitoring and alerts; (b) verification required for every scan; (c) no verification.
   - Recommend (a): it matches what MDN already allows publicly and keeps StackWatch from being a recurring recon tool.
   - [01-data-sources.md](01-data-sources.md) recommends verification first. Erich decides once, in [docs/README.md](../README.md).
2. **Tenant isolation depth.**
   - Options: (a) query scoping plus forced RLS on tenant tables; (b) query scoping only.
   - Recommend (a): stack data is a target list, and RLS catches a single missed `WHERE`.
3. **Security target.**
   - Options: (a) ASVS L2, plus selected L3 controls for the Agents page; (b) L1 at launch, L2 later.
   - Recommend (a): most L2 items here are cheap if built in from the start.
4. **Privacy posture for EU and UK users.** This is a privacy decision.
   - Options: (a) don't target the EU or UK, and give every user GDPR-grade rights; (b) full GDPR compliance, including an Article 27 representative; (c) block EU and UK sign-ups.
   - Recommend (a), confirmed by an attorney.
5. **Third-party data flows.** This is a privacy decision.
   - Options: (a) match feeds locally and send only hostnames to MDN; (b) query OSV and the other APIs per user.
   - Recommend (a).
6. **Pasted files.** This is a privacy decision.
   - Options: (a) keep only extracted image and package names and version strings; (b) store the raw file for re-parsing.
   - Recommend (a). Option (b) would hold users' secrets.

## >_ Open questions

1. Who is the legal operator of StackWatch (DIO's entity or Erich personally)? The privacy policy, terms and breach duties depend on it. This one is for the attorney.
2. Which mail provider sends alerts? It becomes a subprocessor and needs vendor review.
3. Will the Agents page ever send user data to a model provider, and which one?
4. Does the Authentik setup ever link social accounts by email? This belongs to 04. Admin MFA is answered in [04-identity-setup.md](04-identity-setup.md) section 4.9: the `amr` claim carries `mfa` after a WebAuthn stage. A lab run must still prove it.
5. Do Dependabot, artifact attestations and secret scanning fully support this repository's SHA-256 object format? This belongs to 05.
6. What retention periods should apply to security logs, alert history and unverified scans? Each needs a number before the privacy policy is written.
7. Should the minimum age be 13 or 18?
8. How is the Authentik account removed when a user deletes their StackWatch account: does the app remove it, or does the app send the user to [04-identity-setup.md](04-identity-setup.md)'s unenrollment flow? Either way, StackWatch data goes first. This is for the architect.

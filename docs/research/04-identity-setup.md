# Identity setup for StackWatch: a dedicated Authentik instance

Retrieved 2026-12-01. Author: Viktor (`dio-platform-devops-engineer`, AI agent). Task card STACKWATCH-P09-R04-identity-rework. Feeds architecture (P09 step 3).

**Decision this note builds on:** StackWatch gets its **own Authentik instance**, used only for StackWatch's public users, with Google, GitHub and Microsoft Entra ID sign-in and no Apple. Public accounts never exist in the identity provider that guards other services. That removes the hardest problem of a shared instance: any application without bindings, any other enrollment route, or any other system that trusts the provider could admit a public account. The facts that remain relevant are cited from the Authentik docs below.

Nothing here was run, and no live system or private repository was read. Sources: the Authentik docs on `docs.goauthentik.io`; Authentik source code on GitHub at commit [`b7ca3be`](https://github.com/goauthentik/authentik/tree/b7ca3be) (main on 2026-12-01); the Google, GitHub, Microsoft and Pangolin docs. "Verified" means read at the source today. "Proposed" is a design choice. "Unverified" needs a lab test. Names in angle brackets are placeholders. The public names `stackwatch.dautel.io` and the proposed `login.stackwatch.dautel.io` are used as given.

## >_ Summary

- **Deploy two workloads plus its own PostgreSQL; there is no Redis.** Since 2025.10 Authentik no longer uses Redis ([release notes](https://docs.goauthentik.io/releases/2025.10/)). Pin the Helm chart and the image digest. 2026.8.x and 2026.11.x are the supported lines; the latest stable at retrieval is 2026.8.7.
- **Patch fast.** Recent advisories include a fail-open authentication bug and a secret-disclosure bug reachable by any signed-in user. Public sign-up makes both reachable by anyone.
- **Keep the admin interface off the public path.** Erich is the only administrator. Pangolin can block paths, the hardening guide documents blocking API paths at the proxy, and both are defence in depth: path matching at a proxy has failed before.
- **Public accounts must not be trusted for their email.** The Authentik OAuth source never reads an upstream `email_verified` value, GitHub's address is chosen without checking `verified`, and Entra's `mail` is a directory attribute. Use `identifier` matching, key on `sub`, and consider discarding the upstream email altogether.
- **Admin MFA is not free with a social sign-in.** Authentik cannot see an upstream provider's MFA. Section 4.9 designs a dedicated admin account with WebAuthn required by a group-scoped stage, an `amr` check and a forced fresh sign-in at Approve. Feasibility is read from the code and needs a lab run, with a fallback decision for Erich.
- **Never connect this instance to Pangolin or to any other system as an identity provider.** That is how public accounts would reach other services.
- **A separate instance still needs its own hardening.** Enrollment flows and recovery flows stay live at their URLs even when unlinked ([hardening guide](https://docs.goauthentik.io/security/security-hardening/)).

## >_ 1. Deployment on the k3s cluster

| Item | Finding | Source |
| --- | --- | --- |
| Components | Server and worker (Helm chart); a PostgreSQL database. **Redis is gone**: caching, tasks and WebSocket moved to PostgreSQL in 2025.10, which "is expected" to use about 50% more database connections | [2025.10 notes](https://docs.goauthentik.io/releases/2025.10/) |
| Install method | Kubernetes with Helm; chart values set `authentik.secret_key`, the database password and the ingress. The bundled PostgreSQL "is intended for demonstration and test environments"; use a separate one such as CloudNativePG | [Kubernetes install](https://docs.goauthentik.io/install-config/install/kubernetes/) |
| PostgreSQL | Versions 14 to 18, UTF8 encoding | [configuration](https://docs.goauthentik.io/install-config/configuration/configuration/#postgresql-settings) |
| Sizing | Docker docs say a host with at least 2 CPU cores and 2 GB RAM. The chart ships with no resource values (`resources: {}`) and a commented example of 100m CPU and 512Mi per server and worker. One replica of each by default. **Our starting point is an estimate to measure:** requests 100m/512Mi each for server and worker, and a memory limit equal to the request; raise after the load test | [Docker requirements](https://docs.goauthentik.io/install-config/install/docker-compose/), [chart values](https://github.com/goauthentik/helm/blob/main/charts/authentik/values.yaml) |
| Supported versions | 2026.8.x and 2026.11.x. Latest stable: 2026.8.7 (2026-11-25, chart `authentik-2026.8.7`). 2026.11.0 is at release candidate 3 (2026-11-29). 2026.5.x is no longer listed as supported | [policy](https://github.com/goauthentik/authentik/blob/b7ca3be/SECURITY.md), [releases](https://github.com/goauthentik/authentik/releases) |

**Version pinning (Proposed).** Pin the chart version in the private GitOps repository and the image by digest (the chart's image tag defaults to empty, so set it). Never track `latest`. Start on 2026.8.7 and move to 2026.11.x after its first patch release.

**Upgrade rules.** Authentik "does not support downgrading", so back up the database first; do not skip a major release (finish the latest patch of each line, then the next); read the release notes before each upgrade ([Upgrade](https://docs.goauthentik.io/install-config/upgrade/)). The helm command is a plain chart upgrade; migrations run on start. After an upgrade, refresh PostgreSQL statistics if the admin pages slow down (same page). Outposts are not used here.

**Patch cadence (Proposed policy, not a vendor claim).** Public sign-up raises the stakes, and the advisories show why:

| Advisory | What it allowed | Fixed in |
| --- | --- | --- |
| [CVE-2026-40166](https://docs.goauthentik.io/security/cves/CVE-2026-40166/) | Any non-admin with a token could read a confidential provider's client secret | 2025.12.5, 2026.2.3 |
| [GHSA-jw8g-8f5p-9pwm](https://docs.goauthentik.io/security/cves/GHSA-jw8g-8f5p-9pwm/) | Flow stages skipped when a policy errors, so anyone who knew a username or email could sign in without password or second factor | 2026.5.9, 2026.8.7 |
| [GHSA-h6c5-mpvq-j4jc](https://docs.goauthentik.io/security/cves/GHSA-h6c5-mpvq-j4jc/) | Privilege escalation through delegated group and user management | 2026.2.7, 2026.5.7, 2026.8.2 |

Watch the releases feed (GitHub "Releases" or the atom feed) and the in-product update notification, which Authentik checks hourly ([Upgrade](https://docs.goauthentik.io/install-config/upgrade/#get-notified-about-new-releases)). Proposed: apply a security patch release to staging the day it appears and to production within 72 hours, record it in the GitOps pull request, and never delegate administration (the third advisory only affects delegated admins).

**Hardening settings from the guide** ([hardening](https://docs.goauthentik.io/security/security-hardening/)): set `AUTHENTIK_OUTPOSTS__DISABLE_EMBEDDED_OUTPOST=true` (no proxy providers here); narrow `AUTHENTIK_LISTEN__TRUSTED_PROXY_CIDRS`, which by default trusts every private range, to the pod network of the Newt connectors, or a client can spoof its IP ([reverse proxy](https://docs.goauthentik.io/install-config/reverse-proxy/)); set the PostgreSQL SSL mode to `verify-full` where possible (default `disable`); keep the log level at `info` and error reporting off; hold the secret key in SOPS.

**First start.** The default install shows an initial-setup page where the first visitor sets the `akadmin` password. On a public hostname that is a race. Use the automated install variable `AUTHENTIK_BOOTSTRAP_PASSWORD_HASH` (read on first start only, set on the worker) and `AUTHENTIK_WEB__BASE_URL` ([automated install](https://docs.goauthentik.io/install-config/automated-install/)); the claim that this closes the race is our reading of that page (Unverified; confirm in the lab).

**Backups.** The database "is the most important" part: without it Authentik cannot be restored. Use PostgreSQL-native backup, keep copies off the database host, and also back up `/data` (uploaded files and backgrounds) unless S3 is used ([Backup and restore](https://docs.goauthentik.io/sys-mgmt/ops/backup-restore/)). With CloudNativePG, use the same Barman Cloud plugin route as StackWatch's database ([05 section 3](05-hosting-and-delivery.md)). Prove a restore into a scratch namespace before launch. Keep configuration as **blueprints** in Git: any `.yaml` in `/blueprints` is applied automatically, and the `!Env` tag reads values from the environment ([blueprints](https://docs.goauthentik.io/customize/blueprints/)), so a rebuilt instance returns to a known state.

## >_ 2. Hostname, Pangolin and admin access

**Hostname (Proposed).** `login.stackwatch.dautel.io`. **Erich needs to create the public DNS record** for it. Add a Pangolin HTTP resource that targets the Authentik server Service in its namespace, TLS at Pangolin, and **Pangolin authentication off**: public users must reach the sign-in pages, and Pangolin's own login stands between visitors and the resource by default ([authentication](https://docs.pangolin.net/manage/resources/public/authentication)). Set `AUTHENTIK_WEB__BASE_URL` to this hostname; the StackWatch app discovers its issuer on it. Authentik needs the original host, scheme and client address in `X-Forwarded-*` headers from a trusted proxy ([reverse proxy](https://docs.goauthentik.io/install-config/reverse-proxy/)). That Pangolin and Newt set them is Unverified; test it.

**The admin is Erich only.** One superuser, created at bootstrap, with a long local password and WebAuthn; the hardening guide says to require phishing-resistant MFA on every superuser account, to use roles instead of superuser groups, and to disable impersonation if unused. No admin account is ever enrolled through a source, and no other superusers or delegated roles exist.

**Keeping the admin interface and API off the public path.** What the docs support, strongest first:

| Layer | What | Status |
| --- | --- | --- |
| 1. Separate admin route | Reach the admin interface by a route that is not the public resource: `kubectl port-forward` to the server Service, or a second Pangolin resource with Pangolin login on. The public resource then needs no admin path at all | Proposed |
| 2. Pangolin block rules | Rules can "Block Access" and the docs suggest it "for blocking admin paths"; they match path segments with wildcards, top to bottom ([rules](https://docs.pangolin.net/manage/access-control/rules)). Block `if/admin/*` and the API paths the hardening guide lists for expressions, property mappings, prompts, blueprints and CAPTCHA stages ([guide](https://docs.goauthentik.io/security/security-hardening/#restricting-configuration-changes)) | Documented feature; exact patterns Unverified |
| 3. Authentik permissions | The admin interface is for superusers; the API checks object permissions. Prove in the lab that an enrolled test account cannot open the admin interface or list users | Unverified |
| 4. Client-IP policy | An expression policy can compare `ak_client_ip` with `ip_network(...)` ([reference](https://docs.goauthentik.io/customize/policies/types/expression/reference/)). Bound to a stage of the admin's sign-in, it could refuse superusers from outside the admin network. How to scope it to superusers only is Unverified | Option |

**Path rules are not a complete control.** Proxy path matching has gone wrong in Authentik's own world: advisories describe unauthenticated access through [path normalization differences](https://docs.goauthentik.io/security/cves/GHSA-55mc-jpww-xm3p/) with an nginx front end. Pangolin's normalization of `//`, `/./` and encoded segments is not documented on the page we read. Test those forms against the rules. An allow-list is stronger than a deny-list ("allow" the sign-in, OIDC and static paths, then deny everything else), but the paths change between releases and the flow executor uses API paths; derive the list from a recorded sign-in and re-check at every upgrade. We recommend the deny-list plus layer 1 now.

**Rate limits.** Authentik's own docs point to the reverse proxy for rate limiting ([Identification stage](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/identification/)). We found no rate-limit setting in the Pangolin docs we read (Unverified); Pangolin rules do match country, region, CIDR and ASN.

## >_ 3. Isolation from other systems

- **Own namespace**, restricted Pod Security labels, and default-deny NetworkPolicy with the rules in [05 section 7](05-hosting-and-delivery.md). The chart exposes `securityContext` settings (`runAsNonRoot`, `readOnlyRootFilesystem` appear as commented examples) and a per-workload `automountServiceAccountToken` ([values](https://github.com/goauthentik/helm/blob/main/charts/authentik/values.yaml)); set them. Whether the images run with a read-only root is Unverified.
- **Own PostgreSQL**: a dedicated CloudNativePG cluster in the namespace. No shared database, role or backup bucket path with any other system. The operator is a cluster-wide component and the only shared piece.
- **No shared secrets.** Its own SOPS age key and secret key; the client secrets for the three sources and the StackWatch provider are created for this instance only.
- **No trust relationship.** Do not add the other identity provider as a source here, and do not add this one as a provider anywhere. In particular, **never register this instance as an identity provider in Pangolin.** Pangolin supports OIDC providers with *Auto Provision Users*, which creates a Pangolin user and assigns roles on first sign-in; with it off, a user must be created first ([add an IdP](https://docs.pangolin.net/manage/identity-providers/add-an-idp), [auto provisioning](https://docs.pangolin.net/manage/identity-providers/auto-provisioning)). If this instance were added with a fixed role or fallback policy, every public account would be provisioned. Check the Pangolin identity-provider list for any entry that points here before launch.
- **No cluster integration.** No outposts, no service-account token in the pods, no Kubernetes integration.
- **Single application.** Only StackWatch lives here. A rule for the future: adding any other application to this instance needs its own review. The docs say an application with no bindings is open to everyone ("When nothing is bound, everyone has access", [Manage applications](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#use-bindings-to-control-access)), so StackWatch still carries explicit bindings.

## >_ 4. Configuration inside the instance

### 4.1 The StackWatch provider and application

| Setting | Value | Basis |
| --- | --- | --- |
| Provider, client type | OAuth2/OpenID, **Confidential** (the default) | [code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/providers/oauth2/models.py#L229) |
| Redirect URIs | Exactly one, exact match: `https://stackwatch.dautel.io/auth/callback`. No regex. Never leave it empty: Authentik then saves the first redirect URI used | [Redirect URIs](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#redirect-uris) |
| Grant types | Authorization code only (all are selected by default; untick the rest; labels Unverified) | [grant types](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#oauth-20-flows-and-grant-types) |
| Signing key | A certificate-key pair, so tokens are signed with RS256 and published at JWKS; with none, Authentik signs with HS256 using the client secret | [signing](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#signing-and-encryption) |
| Subject mode | The default **hashed user ID**. The app keys on `sub`, never on email or username | [code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/providers/oauth2/models.py#L314) |
| Scopes | Provider carries `openid`, `email` and the custom `profile` mapping below. Remove `entitlements`, `offline_access` and `bound_key`. The app requests `openid profile email` explicitly; with none requested Authentik treats it as all | [scopes](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#default-and-special-scopes) |
| `offline_access` | Not mapped, so no refresh token is issued. Add only if StackWatch needs it | [docs](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#authorization-code) |
| Lifetimes | Defaults in code: authorization code `minutes=1`, access token `hours=1`, refresh token `days=30`. Proposed: keep the code at one minute; access token `minutes=5` (the app holds its own session) | [code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/providers/oauth2/models.py#L279) |
| ID token claims | "Include claims in id_token" on (default), so no user-info call is needed | same file |
| Authorization flow | Implicit consent: it is our own app | [blueprint](https://github.com/goauthentik/authentik/blob/b7ca3be/blueprints/default/flow-default-provider-authorization-implicit-consent.yaml) |
| PKCE | The app sends S256 PKCE anyway; whether Authentik can require it is Unverified | [provider docs](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/) |
| Application bindings | Positive group bindings for `stackwatch-users` and `stackwatch-admins`, engine mode `Any` | [bindings](https://docs.goauthentik.io/customize/policies/bindings/) |

**Groups claim limited to StackWatch groups.** The default `profile` mapping returns every group the account belongs to ([blueprint](https://github.com/goauthentik/authentik/blob/b7ca3be/blueprints/system/providers-oauth2.yaml)). Replace it on this provider with a scope mapping named `profile`:

```python
return {
    "name": request.user.name,
    "preferred_username": request.user.username,
    "groups": [g.name for g in request.user.groups.all()
               if g.name in ("stackwatch-users", "stackwatch-admins")],
}
```

The app treats `stackwatch-admins` as admin and nothing else. Erich's StackWatch admin account is the dedicated Internal account of section 4.9 (item 1): he creates it by hand, links it to one social identity, and adds it to that group by hand.

**Email scope.** `email_verified` has defaulted to false since Authentik 2025.10, because Authentik "has no single authoritative source for email verification" ([provider docs](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#email-scope-verification)). The app must not require it to be true.

### 4.2 The three sources

Create the sources with their own credentials, slugs such as `google`, `github` and `entra`. The callback is `https://login.stackwatch.dautel.io/source/oauth/callback/<slug>/` (GitHub's guide shows it without the trailing slash).

| | Google | GitHub | Microsoft Entra ID |
| --- | --- | --- | --- |
| Console | Cloud console OAuth client, type Web application; consent screen user type **External**, app name, support email, authorized domain `dautel.io` ([guide](https://docs.goauthentik.io/users-sources/sources/social-logins/google/cloud/)) | Developer settings, a new **OAuth app** with the callback ([guide](https://docs.goauthentik.io/users-sources/sources/social-logins/github/)) | App registration, platform Web, the callback, delegated `openid`, `email`, `profile`, `User.Read`; Authentik does not rotate the secret, so diarise its expiry ([guide](https://docs.goauthentik.io/users-sources/sources/social-logins/entra-id/oauth/)) |
| Stable ID | `sub`; Google says never to use `email` as the identifier ([docs](https://developers.google.com/identity/openid-connect/openid-connect)) | Account ID from the profile response (field Unverified) | Graph `id` ([code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/sources/oauth/types/entra_id.py)) |
| Email stored | Google `email` | Primary address, **`verified` never read** ([code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/sources/oauth/types/github.py)) | Graph `mail`, else first of `otherMails` (same file as above) |

**Source settings on all three:** user matching mode **`identifier`** (the default), group matching `identifier`, no group property mappings, enrollment flow = the flow in 4.3, authentication flow = the default source authentication flow. The code defines five modes; the `email_link` and `username_link` labels warn of "security implications" ([code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/core/models.py#L923)). The overview page in the docs source says linking by email address is only safe when the identity provider verifies email addresses ([source file at the commit](https://github.com/goauthentik/authentik/blob/b7ca3be/website/docs/users-sources/sources/social-logins/index.mdx); we did not re-check the published page's wording, so treat the wording as Unverified there). The `email_link` label in the code carries the same warning, and a search of the OAuth source, core and flow code found no read of an upstream `email_verified` value. So no source can be trusted for linking. Leave **Allow users to change email** at its default (off) ([settings](https://docs.goauthentik.io/sys-mgmt/settings/)).

**Google.** In Testing status the app is limited to 100 test users, so move the consent screen to **In production** before launch ([Google](https://support.google.com/cloud/answer/15549945)). Whether Google requires branding verification for basic scopes is Unverified.

**GitHub gap (unverified primary email).** Authentik asks for `read:user` and `user:email`. The profile call only returns an email if it is public; otherwise Authentik calls the emails endpoint (which needs `user:email`) and takes the entry marked `primary`, ignoring `verified` ([GitHub REST](https://docs.github.com/en/rest/users/emails)). Closing it, either way: (a) treat the stored address as unverified everywhere and have the app verify its own; or (b) request only `read:user`, by replacing the default scopes with `*read:user` ([OAuth source docs](https://docs.goauthentik.io/users-sources/sources/protocols/oauth/)); the code returns an empty list when the emails call fails, so no address is stored. Whether the app registration then still works as expected is Unverified.

**Entra gap (`/common` and mutable `mail`).** The audience chosen at registration and the endpoint tenant decide who can sign in: `common` allows work, school and personal accounts, `organizations` work or school only, `consumers` personal only, or a tenant ID alone ([Microsoft](https://learn.microsoft.com/en-us/entra/identity-platform/v2-protocols), [account types](https://learn.microsoft.com/en-us/entra/identity-platform/supported-accounts-validation)). Authentik's guide gives `common` URLs for multi-tenant apps; the others are the same URLs with the word changed (editable per the code; Unverified). `mail` is a directory attribute that the tenant controls, so a hostile tenant can set any value. With `identifier` matching and the app keying on `sub` it cannot be used to take over another account. Microsoft's guidance on not using the email claim for identity exists ([page](https://learn.microsoft.com/en-us/entra/identity-platform/migrate-off-email-claim-authorization)); it was located by search and not fetched, so we do not quote it. Microsoft advises multi-tenant apps to key on tenant plus object ID (same caveat); Authentik keys on `id` alone (code). Do **not** enable `GroupMember.Read.All`: Authentik would create a group per upstream group and break the one-group rule. Personal accounts may carry no `mail`; test one.

**Discarding upstream email (Proposed).** A source property mapping can drop a value: setting an attribute to `None` discards it ([property mappings](https://docs.goauthentik.io/users-sources/sources/property-mappings/)). A mapping that returns `{"email": None}` on all three sources means Authentik holds no upstream address, and the app collects and verifies the address it will alert. This removes the whole class of email trust bugs at the cost of one extra step for users.

### 4.3 Enrollment flow and the one group

Authentik's default source enrollment flow is a username prompt (only when the upstream gave none), User Write with `always_create`, and User Login, restricted by a policy to flows that came from a source ([blueprint](https://github.com/goauthentik/authentik/blob/b7ca3be/blueprints/default/flow-default-source-enrollment.yaml)). Build `stackwatch-source-enrollment` the same way (Proposed): designation Enrollment, authentication none, the `ak_is_sso_flow` policy, then a **CAPTCHA stage** (4.5), then User Write with user type **External**, **Create users group = `stackwatch-users`** and a path such as `stackwatch/<source>` ([User write](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/user_write/)), then User Login. Set the brand's default application to StackWatch: external users cannot open the dashboard and otherwise get an access-denied page ([External users](https://docs.goauthentik.io/users-sources/user/account-types/external-users/)). "Exactly one group" holds when `stackwatch-users` has no parent group and no roles, no property mapping creates groups and nothing else adds one. Prove it by enrolling a test account per source and reading its groups. Generated usernames (a policy that sets `sw-<random>`) avoid collisions and keep work addresses out of usernames (Unverified; the flow-context keys are [documented](https://docs.goauthentik.io/customize/policies/types/expression/managing_flow_context_keys/)).

### 4.4 Recovery

Social-only accounts have no password to recover. Leave the identification stage's recovery flow and the brand's recovery flow **empty**, select **no user fields** so the stage shows only the sources (it then acts as "a source-only entry point"), and delete or policy-block the default recovery flow, since unlinked flows stay live ([Identification stage](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/identification/), [hardening](https://docs.goauthentik.io/security/security-hardening/#account-enumeration)). A user who loses a Google, GitHub or Microsoft account recovers it there, not here.

### 4.5 Sign-up abuse: rate limits and CAPTCHA

Abuse here means mass account creation. The cost to an attacker is the upstream account itself. The options, in order of effort:

| Control | Notes |
| --- | --- |
| CAPTCHA stage in the enrollment flow | Supported: reCAPTCHA (v2, v3, Enterprise), hCaptcha, Cloudflare Turnstile and Cap ([docs](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/captcha/)). Each loads a provider script, a privacy and CSP cost. Embedded in the identification stage it may not run when a source button is used (Unverified), so bind it in the enrollment flow, before User Write |
| Reputation policy | Counts failed logins ([docs](https://docs.goauthentik.io/customize/policies/types/reputation/)); little signal for social-only sign-in |
| Pangolin rules | Country, region, CIDR, ASN and path matching; no rate-limit setting found (Unverified) |
| Create users as inactive | Documented option; needs an activation step and so SMTP and a verification flow |
| Notifications | Rules on `login_failed` and `suspicious_request` ([hardening](https://docs.goauthentik.io/security/security-hardening/#brute-force-resistance)), plus a monthly count of new accounts |

### 4.6 SMTP

Authentik needs email for administrator alerts and release notices, and for any email stage ([Email](https://docs.goauthentik.io/install-config/email/)). Configure `AUTHENTIK_EMAIL__HOST`, port, username, password, sender and exactly one of `USE_TLS` (STARTTLS, often port 587) or `USE_SSL` (often port 465). The docs warn that some hosting providers block outbound SMTP ports. With app-side verification, Authentik sends only admin alerts and nothing to the public, so SMTP is not on the launch path. If enrollment verification moves into Authentik, SMTP and an email stage become required ([verify email addresses](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/verify-email-address/)).

| Provider type | Fit |
| --- | --- |
| A transactional email service (for example Amazon SES, Postmark or Mailgun; not evaluated or priced here) | Best deliverability; verified sending domain; SMTP submission over 587 |
| A mail host already used for the domain | Lowest effort; check its sending limits and that SMTP submission is allowed |
| A self-hosted relay | Most control; most work; outbound port blocks and reputation are common problems |

Whatever is chosen needs SPF, DKIM and DMARC records on the sender's domain (Erich's DNS) and an egress rule for the submission port ([05](05-hosting-and-delivery.md)).

### 4.7 Brand and login styling

A brand applies to a domain and sets title, logo, favicon, flow background, custom CSS, default flows and attributes ([Branding](https://docs.goauthentik.io/customize/branding/)). Create one for `login.stackwatch.dautel.io`, with default authentication flow = a dedicated flow whose identification stage lists the three sources only, no recovery flow, and the unenrollment flow of 4.8. The custom CSS accepts `--ak-color-*` variables ([Custom CSS](https://docs.goauthentik.io/customize/branding/custom-css/)). Map the Dautel Design System Mocha tokens (from the design system's `dautel.css`):

```css
:root {
  --ak-color-surface: #1e1e2e;       /* ink */
  --ak-color-surface-muted: #11111b; /* surface */
  --ak-color-text: #cdd6f4;
  --ak-color-text-muted: #a6adc8;
  --ak-color-primary: #89b4fa;       /* blue */
  --ak-color-link: #89b4fa;
  --ak-color-border: #45475a;        /* rule */
}
```

Set the brand attribute `settings.theme.base` to dark. Use the StackWatch name in the mono face as the logo, with no Dautel mark, as [08](08-ux-and-design-system.md) concludes. `dautel.css` imports Google Fonts, which leaks every visit to a third party and needs a CSP exception, so self-host the fonts or use system fonts here. Authentik sets no CSP of its own; set one at the proxy ([hardening](https://docs.goauthentik.io/security/security-hardening/#content-security-policy-csp)). Check contrast of the primary button against the Mocha tokens (not measured here).

### 4.8 Self-service deletion

Create an unenrollment flow with a confirmation prompt, required sign-in and a User Delete stage, which removes the account without asking ([stage](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/user_delete/); the example blueprint "is done without any warning", [flows](https://docs.goauthentik.io/add-secure-apps/flows-stages/flow/flows/#user-deletion)). External users cannot reach the settings page, so the app links to the flow ([External users](https://docs.goauthentik.io/users-sources/user/account-types/external-users/)). The app deletes its own data first, then sends the user to the flow; we found no deletion notice from Authentik to a relying app (Unverified). A later sign-up with the same upstream account is a new person.

### 4.9 Admin MFA for the Agents page

The admin can approve a change that ends in a deployment, so the sign-in must be strong and recent. A plain social sign-in gives the app no such assurance: Authentik cannot see whether Google, GitHub or Microsoft used MFA, and the ID token carries an `amr` list only for password, passwordless WebAuthn, smart-card and MFA-device logins ([code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/providers/oauth2/id_token.py)). The only `acr` value advertised is the default one ([code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/providers/oauth2/views/provider.py)), so `acr` offers no levels. Proposed design:

1. **A dedicated admin account**, Internal, not a superuser, in `stackwatch-admins`, created by hand by Erich, separate from the instance administrator. A user who is signed in can link a source under connected services (Unverified: the Authentik [social logins overview](https://docs.goauthentik.io/users-sources/sources/social-logins/) and the [sources](https://docs.goauthentik.io/users-sources/sources/) and [manage users](https://docs.goauthentik.io/users-sources/user/user_basic_operations/) pages do not say it, so confirm in the lab run), so the account is linked to one social identity once.
2. **WebAuthn required for that group.** Bind an Authenticator Validation stage (WebAuthn device class only, not-configured action **Deny**, user verification **Required**, per the [hardening guide](https://docs.goauthentik.io/security/security-hardening/#multi-factor-authentication)) to the source authentication flow, with a group binding on the stage binding so it runs only for `stackwatch-admins` ([run a stage only for some users](https://docs.goauthentik.io/add-secure-apps/bindings-overview/#common-examples)). In the code the validation stage records the MFA device in the login context, which adds the MFA entry to `amr`, even when the login method was a source ([stage](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/stages/authenticator_validate/stage.py)). Read from code, not run. Keep the stage's **last validation threshold** at its default, `seconds=0` ([model](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/stages/authenticator_validate/models.py), line 72). A value above 0 lets an MFA cookie skip WebAuthn, which would weaken the fresh sign-in at Approve ([stage](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/stages/authenticator_validate/stage.py), line 240).
3. **StackWatch enforces it on the server.** Creating an `/agents` session needs the group claim and the MFA entry in `amr`. Approve needs a fresh sign-in: the app sends the authorization request with `prompt=login`, which Authentik honours by re-authenticating ([code](https://github.com/goauthentik/authentik/blob/b7ca3be/authentik/providers/oauth2/views/authorize.py)), then checks `auth_time` is within a window Erich sets. Do not rely on `max_age=N`: the code treats `max_age=0` as a forced re-login and passes other values only to policies.
4. **Fallback form:** a passwordless WebAuthn account through the identification stage's passwordless-flow link ([stage docs](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/identification/)). It yields a WebAuthn `amr` entry but shows a passkey link on the public page (Unverified).

**Not assured until the lab proves it:** that the validation stage runs in a source authentication flow; the literal `amr` strings; and that `prompt=login` re-runs the stage after a social sign-in. **If it cannot be assured, it is a security-risk decision for Erich:** (a) accept an unverifiable upstream MFA and keep Approve; (b) disable Approve, so the Agents page only proposes and Erich applies the change as a normal pull request (recommended until proven); (c) build a second factor inside StackWatch.

## >_ 5. Before public enrollment opens

1. Pin the chart and image digest on the latest patch of a supported line; list every advisory fixed since (section 1); record the version.
2. Create the dedicated namespace, database and secrets; prove the NetworkPolicy set blocks everything but the allowed paths ([05 section 7](05-hosting-and-delivery.md)); restore a backup into a scratch namespace.
3. Bootstrap the admin with the bootstrap hash; confirm the initial-setup page is not available to a visitor; add WebAuthn; confirm there is one superuser.
4. Create the DNS record and the Pangolin resource with Pangolin login off; confirm the forwarded headers and the trusted-proxy range.
5. Block the admin paths; test the normalization variants; confirm an enrolled test account cannot open the admin interface or list users.
6. Create the provider and application exactly as 4.1; one redirect URI, RS256, the custom `profile` mapping, no `offline_access`.
7. Create the three sources with `identifier` matching and no group mappings; Google in production; the Entra audience and the GitHub scopes as decided.
8. Build the enrollment flow with CAPTCHA; enroll one test account per source; confirm External, exactly `stackwatch-users`, no roles.
9. Leave no recovery flow reachable; no other enrollment or invitation flow exists; the login flow shows only the three sources.
10. Check Pangolin lists no identity provider that points at this instance.
11. App checks: keys on `sub`, explicit scopes, PKCE, email unverified and verified by the app, admin from the group claim, deletion works end to end.
12. Prove admin MFA (section 4.9): the dedicated admin account signs in with WebAuthn, the ID token carries the group and the MFA entry, and Approve forces a fresh sign-in. If it fails, take decision (b) before launch.
13. Set notification rules, the SMTP decision, and the secret expiry dates.
14. Rehearse closing sign-up (disable the sources and the enrollment flow) and deleting a test account.
15. Erich's approval is recorded before the DNS record goes live; update the privacy notice.

## >_ Decisions for Erich

1. **Entra tenant.** (a) `common`: work, school and personal accounts (widest; recommended with `identifier` matching and the app verifying email); (b) `organizations`: work or school only; (c) `consumers`; (d) one tenant. Trade-off: reach versus abuse from throwaway tenants.
2. **Upstream email.** (a) Discard it on all three sources and let the app collect and verify (recommended); (b) keep it as an unverified hint.
3. **Admin route.** (a) A separate admin route plus a Pangolin deny-list on the public hostname (recommended); (b) an allow-list of public paths (stronger, brittle); (c) admin only by port-forward.
4. **CAPTCHA at launch.** None, or one of the four providers (a third-party script on the sign-up page).
5. **SMTP provider** and the sender domain, or none until the app needs it.
6. **Patch commitment.** Accept the 72-hour policy and who applies it.
7. **DNS.** Create `login.stackwatch.dautel.io`.
8. **Admin MFA.** (a) The dedicated admin account with a group-scoped WebAuthn stage, claim checks and a fresh sign-in at Approve (recommended, once the lab proves it); (b) if it cannot be proven, disable Approve and apply changes by normal pull request; (c) accept upstream MFA you cannot verify, a security-risk acceptance.

## >_ Open questions

1. Do Pangolin and Newt set the forwarded host, scheme and client address headers, and in what range do they arrive?
2. Do Pangolin path rules resist `//`, `/./` and encoded variants?
3. Can a CAPTCHA be forced on a source sign-in, or only on the enrollment flow?
4. Does the bootstrap hash fully close the first-visitor setup race?
5. Do the Authentik images run with a read-only root filesystem?
6. Which GitHub field does Authentik key a connection on, and does a `read:user`-only source behave?
7. Do Entra personal accounts return `mail`, and what username results?
8. Does Google require branding verification for an app using only basic scopes?
9. Can Authentik require PKCE on a confidential provider?
10. Does Authentik tell a relying app when a user is deleted?
11. Does the validation stage run in a source flow, what are the literal `amr` strings, and does `prompt=login` re-run it after a social sign-in?

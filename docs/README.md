# StackWatch documentation

**Architecture:** [architecture.md](architecture.md) (approved by Erich on 2026-12-02, P09 step 7) settles the cross-note conflicts below, including conflict 2 (verify a site by DNS TXT record before any scan), and recommends on each decision. Erich decided the open items on the same day; the sprint plan records which. The conflicts section on this page is updated after review.

**Sprint plan:** [sprint-plan.md](sprint-plan.md) (P09 step 9) turns the architecture's work packages into ten two-week sprints, with phase 0 and phase 1 broken into stories.

## >_ Research notes

This folder holds the research an AI agent team wrote for StackWatch before the architecture step. The notes were retrieved on 2026-12-01.

**Status: draft.** The notes are under quality review. A first review round returned findings, the authors have revised their notes since, and the revisions are awaiting re-review. The decisions they raise are still open unless this page says otherwise. Nothing described in them is built. Where a note says it tested something, it says what it ran; otherwise treat its claims as research, not as verified behaviour.

## >_ The notes

| Note | Topic | Written by | What it decides or recommends |
| --- | --- | --- | --- |
| [01-data-sources.md](research/01-data-sources.md) | CISA KEV, OSV.dev, endoflife.date and the MDN HTTP Observatory | Back-end and API engineer (AI agent) | KEV and OSV do not join cleanly, so KEV needs its own matcher. Show source and license per advisory. Verify site ownership before a header scan. |
| [02-matching-and-data-model.md](research/02-matching-and-data-model.md) | Identifying software, parsing pasted files, version matching, data model | Data engineer (AI agent) | Keep our own product IDs with one mapping table per source. Match locally against bulk OSV data. Product-level KEV alerts for v1. |
| [03-rust-web-stack.md](research/03-rust-web-stack.md) | Rust crates and build for the web app | Software solutions architect (AI agent) | Keep the proposed stack with six adjustments, including a musl-native builder, openidconnect without default features and htmx 2.0.11. |
| [04-identity.md](research/04-identity.md) | Shared-instance identity design | Platform and DevOps engineer, other runtime (superseded draft) | **Superseded on 2026-12-01.** Not planned. See [04-identity-setup.md](research/04-identity-setup.md). |
| [04-identity-setup.md](research/04-identity-setup.md) | A dedicated Authentik instance for public users | Platform and DevOps engineer (AI agent) | Run a separate instance with Google, GitHub and Microsoft Entra ID sign-in. Key accounts on `sub`, treat upstream email as untrusted and keep the admin interface off the public path. |
| [05-hosting-and-delivery.md](research/05-hosting-and-delivery.md) | Cluster isolation, database, build and promotion | Platform and DevOps engineer (AI agent) | Dedicated namespace with default-deny network policy, CloudNativePG, images pinned by digest and promoted by pull request. |
| [06-security-and-privacy.md](research/06-security-and-privacy.md) | Threat model, controls and privacy | Security and compliance specialist (AI agent) | Target OWASP ASVS 5.0 Level 2, scope every query by tenant with row-level security as a second wall, and keep only parsed names and versions from pasted files. |
| [07-agent-console.md](research/07-agent-console.md) | The admin-only Agents page | Senior AI agent engineer (AI agent) | Call the Claude API from the server with plain HTTP, relay streams with server-sent events, and open pull requests through a repository-scoped GitHub App. |
| [08-ux-and-design-system.md](research/08-ux-and-design-system.md) | Interface, accessibility and the Dautel Design System | UX/UI designer (AI agent) | Catppuccin Mocha by default with a Mocha, Latte and match-my-device switch, no Dautel mark, and fonts shipped with the app. |
| [09-pwa.md](research/09-pwa.md) | Installable web app, offline state and push | Mobile developer (AI agent) | A PWA, not a native app. Email alerts first, web push as an opt-in extra. |
| [10-testing-and-ci.md](research/10-testing-and-ci.md) | Test strategy and continuous integration | QA and test automation engineer (AI agent) | Test from unit level up, never call live services in CI, and gate merges on one aggregate job. Run a SHA-256 smoke test before building the pipeline. |

## >_ Decisions for Erich

Every note ends with its own list of decisions. This table merges them from the current notes. A row that cites several notes is a decision more than one note raised. Recommendations are the notes' own, not yet reviewed.

Left out: the decisions in 04-identity.md (superseded), and what is already decided: a separate Authentik instance for public users, Rust, k3s hosting, a SHA-256 repository, the Dautel Design System (Catppuccin Mocha by default, which also settles the theme of the installed app), Google, GitHub and Microsoft Entra ID sign-in with no Apple, and the public hostname stackwatch.dautel.io. Also settled: `main` requires a reviewed pull request (one approval, including a code owner), so no note's option to commit straight to `main` stands.

There are **47** decisions in the tables below.

### Identity

| Decision | Options | Recommendation | Source |
| --- | --- | --- | --- |
| Microsoft Entra tenant | `common` (work, school and personal accounts), `organizations`, `consumers`, or one tenant | `common`, with identifier matching and the app verifying email. The trade-off is reach against abuse from throwaway tenants. | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |
| Upstream email | Discard it on all three sources and let the app collect and verify it, or keep it as an unverified hint | Discard it | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |
| Admin route | A separate admin route plus a proxy deny-list on the public hostname, an allow-list of public paths, or admin only by port-forward | Separate admin route plus deny-list | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |
| Admin MFA for the Agents page | Admin MFA gates the v1 Agents admin session (the `stackwatch-admins` group and the WebAuthn MFA entry in `amr`) and Approve later. It is verified at deployment: Erich decided on 2026-12-02 to run the phase 0 checks against the actual deployment, not a lab. If MFA is not assured there, Erich decides a fallback: (a) passwordless WebAuthn for the admin account; (b) Pangolin sign-in with enforced MFA plus a written risk acceptance, which accepting is Erich's decision; (c) the Agents page out of v1. | Verify at deployment. If it is not assured, fallback (a) is recommended; Erich decides | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |
| CAPTCHA at launch | None, or one of four providers (a third-party script on the sign-up page) | No recommendation stated | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |
| Mail for the identity instance itself (admin alerts; verification and recovery only if they move into Authentik) | A transactional email service, a mail host already used for the domain, a self-hosted relay, or none until needed | No provider recommended. The note says SMTP is not on the launch path while verification stays in the app, and that any choice needs SPF, DKIM and DMARC records and an egress rule. | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |
| Patch commitment for the identity instance | Accept the 72-hour policy and name who applies it | Accept the 72-hour policy | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |
| New public hostname `login.stackwatch.dautel.io` and its DNS record | Approve the proposed name for the identity instance, or choose another | The note proposes this name. It is a new public name on Erich's domain, so it needs approval before anyone creates the record. | [04-identity-setup](research/04-identity-setup.md#_-decisions-for-erich) |

### Data

| Decision | Options | Recommendation | Source |
| --- | --- | --- | --- |
| How precise KEV alerts are | A. Product-level only for v1, evaluating the version only where a CVE joins to an OSV record. B. Add NVD CVE data for version applicability. | A | [02-matching](research/02-matching-and-data-model.md#_-decisions-for-erich) |
| Malicious-package alerts | Ship OSV `MAL-` reports as a fourth alert class, or leave them out | Ship them and update the README when they work. The class's rank and wording are for the architect. | [02-matching](research/02-matching-and-data-model.md#_-decisions-for-erich) |
| What we keep from pasted files (a privacy decision) | Only parsed names, image names and version strings, or the raw file for re-parsing | Keep only parsed names and versions. Send no user package names to any third party. State this in the privacy policy. | [02-matching](research/02-matching-and-data-model.md#_-decisions-for-erich), [06-security](research/06-security-and-privacy.md#_-decisions-for-erich) |
| Data licenses | Show source and license on each advisory with an "About our data" page and exclude the non-commercial sources, or show only an OSV link | Show source and license, ingest only chosen ecosystems, exclude Chainguard and Wolfi, and have an attorney review the CC-BY and CC-BY-SA terms before launch | [01-data-sources](research/01-data-sources.md#_-decisions-for-erich), [02-matching](research/02-matching-and-data-model.md#_-decisions-for-erich) |

### Security and privacy

| Decision | Options | Recommendation | Source |
| --- | --- | --- | --- |
| Which websites a user can scan for header grades | Verify ownership first (DNS TXT record or a file at a well-known path), allow any public hostname with quotas, self-host the Observatory, or allow one-off scans of any public host and verify only for monitoring and alerts | Differs by note. See [open conflict 2](#_-cross-note-conflicts). | [01-data-sources](research/01-data-sources.md#_-decisions-for-erich), [06-security](research/06-security-and-privacy.md#_-decisions-for-erich) |
| Tenant isolation depth | Query scoping plus forced row-level security, or query scoping only | Both | [06-security](research/06-security-and-privacy.md#_-decisions-for-erich) |
| Security target | OWASP ASVS Level 2 plus selected Level 3 controls for the Agents page, or Level 1 at launch and Level 2 later | Level 2 plus selected Level 3 | [06-security](research/06-security-and-privacy.md#_-decisions-for-erich) |
| Privacy posture for EU and UK users (a privacy decision) | Don't target them but give every user GDPR-grade rights, full GDPR compliance with an Article 27 representative, or block EU and UK sign-ups | Don't target them, give everyone GDPR-grade rights, and confirm with an attorney | [06-security](research/06-security-and-privacy.md#_-decisions-for-erich) |
| Third-party data flows (a privacy decision) | Match feeds locally and send only hostnames to MDN, or query OSV and the other APIs per user | Match locally. The OSV query mode itself is an open architecture question, see [open conflict 1](#_-cross-note-conflicts). | [06-security](research/06-security-and-privacy.md#_-decisions-for-erich) |
| Accept RUSTSEC-2023-0071 as a documented exception (a security risk decision) | Accept it with a review date of 2027-03-01, replace openidconnect with hand-rolled OIDC on `jsonwebtoken` 12.0.0, or wait for an upstream release | Accept it. The vulnerable code path signs or decrypts with private keys, which StackWatch never does. | [03-rust-web-stack](research/03-rust-web-stack.md#_-decisions-for-erich) |

### Product and UX

| Decision | Options | Recommendation | Source |
| --- | --- | --- | --- |
| License of `dautel.css` in a public repository | A. MIT with the StackWatch repo, reserving the Dautel name and logos. B. A separate, more restrictive license. C. Keep it out and write a StackWatch stylesheet from the same token values. | A. Also confirm who holds the copyright, and whether the public brand repository should get a license file. | [08-ux](research/08-ux-and-design-system.md#_-decisions-for-erich) |
| Fonts | Ship Manrope and JetBrains Mono woff2 files with corrected OFL notices, or link to Google Fonts | Ship them, with no Nerd Font files. Linking breaks the strict CSP and sends visitor IPs to a third party. | [08-ux](research/08-ux-and-design-system.md#_-decisions-for-erich) |
| A warning color | Add a `--caution` token from Catppuccin yellow for "End of life soon", or use no new hue | Add `--caution`, as an outline or icon with words in the text color | [08-ux](research/08-ux-and-design-system.md#_-decisions-for-erich) |
| Extend `danger` to security findings | Allow it for ranks 1 to 4 with words, or use another treatment | Allow it | [08-ux](research/08-ux-and-design-system.md#_-decisions-for-erich) |
| Latte `--on-accent` | Override to `#ffffff` for Latte, or hide filled buttons in Latte | Override | [08-ux](research/08-ux-and-design-system.md#_-decisions-for-erich) |
| Theme switch scope | Mocha, Latte and match-my-device, Mocha only, or all four Catppuccin flavors | Mocha, Latte and match-my-device | [08-ux](research/08-ux-and-design-system.md#_-decisions-for-erich) |
| Alert channels | Email only, push only, or email first with push as an opt-in | Email first, push opt-in | [09-pwa](research/09-pwa.md#_-decisions-for-erich) |
| StackWatch's alert email: who sends it | Our own SMTP with SPF, DKIM and DMARC, or a free transactional provider. A provider adds a third-party account and credential and sends alert data to a vendor. | A free transactional provider for v1, with sending isolated behind one interface. This recommendation is 09's. 06 makes no provider recommendation and leaves the choice as its open question 2; it limits alert mail (a daily cap per account, bursts rolled into a digest) and notes that CAN-SPAM treats alerts as transactional messages. | [09-pwa](research/09-pwa.md#_-decisions-for-erich), [06-security](research/06-security-and-privacy.md#_-decisions-for-erich) |
| Native app | None, or a later Android TWA | None. Revisit only on the triggers the note lists. | [09-pwa](research/09-pwa.md#_-decisions-for-erich) |

### Delivery

| Decision | Options | Recommendation | Source |
| --- | --- | --- | --- |
| htmx version | 2.0.11 (npm `latest`) or 4.0.2 (npm `next`) | 2.0.11 now, revisit in 2027 | [03-rust-web-stack](research/03-rust-web-stack.md#_-decisions-for-erich) |
| Runtime base image | Distroless `static-debian13:nonroot`, Chainguard `static`, or `scratch` | Distroless, pinned by digest | [03-rust-web-stack](research/03-rust-web-stack.md#_-decisions-for-erich) |
| Builder approach | The Alpine Rust image, or a musl cross toolchain on a glibc runner | The Alpine image | [03-rust-web-stack](research/03-rust-web-stack.md#_-decisions-for-erich) |
| Egress for the app | Internet-only HTTPS excluding all private ranges, add an egress proxy now, or move to Cilium | Internet-only now and a proxy before wide promotion. Accept the residual risk in writing. | [05-hosting](research/05-hosting-and-delivery.md#_-decisions-for-erich) |
| Egress for the identity instance | The same rule as the app, or put it behind the hostname proxy first | The same rule to start. Choose again after the proxy is built. | [05-hosting](research/05-hosting-and-delivery.md#_-decisions-for-erich) |
| Database | CloudNativePG with one instance, or a StatefulSet with scripted backups. Name the object store for backups. | CloudNativePG, if the operator is already in the cluster | [05-hosting](research/05-hosting-and-delivery.md#_-decisions-for-erich) |
| Promotion credential | A GitHub App on the GitOps repository only, or a deploy key if that is already the established release path, with the pull request opened by a token | The GitHub App | [05-hosting](research/05-hosting-and-delivery.md#_-decisions-for-erich) |
| GHCR visibility | A public package with no pull secret, or private with an encrypted pull secret | Public | [05-hosting](research/05-hosting-and-delivery.md#_-decisions-for-erich) |
| SHA-256 smoke run | Run the smoke workflow before building the pipeline, build first and fix failures as they appear, or move to a SHA-1 repository | Run the smoke test first | [05-hosting](research/05-hosting-and-delivery.md#_-decisions-for-erich), [10-testing](research/10-testing-and-ci.md#_-decisions-for-erich) |
| Mock OIDC provider for tests | The navikt mock-oauth2-server container, or oauth2-mock-server in Node | The navikt container | [10-testing](research/10-testing-and-ci.md#_-decisions-for-erich) |
| Required checks | One `ci-gate` aggregate job, or list each job | The aggregate job | [10-testing](research/10-testing-and-ci.md#_-decisions-for-erich) |
| Pinning policy | Require actions pinned to a full SHA now plus zizmor, or rely on review only | Require pinning now | [10-testing](research/10-testing-and-ci.md#_-decisions-for-erich) |
| Live-source drift job | A daily, non-blocking job that opens an issue on failure, or none | The daily job | [10-testing](research/10-testing-and-ci.md#_-decisions-for-erich) |

### Agents page

| Decision | Options | Recommendation | Source |
| --- | --- | --- | --- |
| Approve to production (the architect sets the path at step 3, and Erich decides) | (a) Keep both human merges: the agent pull request, then the promotion pull request, which is the production approval. (b) Let an agent change ride an automated promotion, merging the promotion PR when CI passes and the attestation verifies. Option (b) removes Erich's approval of final deployments. | (a). Approve proposes and the promotion merge ships. | [05-hosting](research/05-hosting-and-delivery.md#_-decisions-for-erich), [07-agent-console](research/07-agent-console.md#_-decisions-for-erich) |
| Where agent definitions come from | A. A Secret rendered by the delivery pipeline. B. A runtime fetch with a read-only token. C. Delegate to an existing agent harness. | A | [07-agent-console](research/07-agent-console.md#_-decisions-for-erich) |
| What Approve does on GitHub | Open the pull request on Approve, or open a draft when the proposal is made and mark it ready on Approve | Open on Approve, so nothing reaches GitHub without an approval | [07-agent-console](research/07-agent-console.md#_-decisions-for-erich) |
| How an approved pull request merges | Erich reviews and merges by hand, or Approve also turns on auto-merge, which merges once he approves on GitHub | Merge by hand until a required status checks rule exists. Auto-merge is off in the repository settings (`allow_auto_merge: false`, read live); turning it on is a separate, recorded settings change, and only after that rule exists. The `main` ruleset already requires a reviewed pull request with a code-owner approval, so there is no direct-commit option. | [07-agent-console](research/07-agent-console.md#_-decisions-for-erich) |
| GitHub credential for the page | A fine-grained personal access token or a GitHub App | A GitHub App for this repository only, with Contents and Pull requests write and no Workflows | [07-agent-console](research/07-agent-console.md#_-decisions-for-erich) |
| Spend limit (a financial decision) | A monthly limit on a dedicated StackWatch workspace | A dedicated workspace with a limit you set, plus an app-level daily budget | [07-agent-console](research/07-agent-console.md#_-decisions-for-erich) |
| Models | Each agent's own model, or one cheaper model for all chats | Each agent's own model, mapped to pinned model IDs | [07-agent-console](research/07-agent-console.md#_-decisions-for-erich) |

## >_ Cross-note conflicts

Six conflicts are still open. We report what each note says and who decides. We don't resolve them here. "Architect" means `dio-software-solutions-architect` at step 3. "Erich" means the matching row in the decisions table.

1. **OSV query mode (architect, and Erich through the third-party data flows decision).**
   - [01-data-sources.md](research/01-data-sources.md) sets out per-query API against local matching on bulk data as a privacy and cost trade-off and leaves it open.
   - [02-matching-and-data-model.md](research/02-matching-and-data-model.md) and [06-security-and-privacy.md](research/06-security-and-privacy.md) both recommend local matching.
2. **Who can be scanned for header grades (Erich).**
   - [01-data-sources.md](research/01-data-sources.md) recommends verifying ownership first, for launch.
   - [06-security-and-privacy.md](research/06-security-and-privacy.md) recommends allowing one-off scans of any public host and verifying only for monitoring and alerts.
   - [08-ux-and-design-system.md](research/08-ux-and-design-system.md) lists it as an open question.
3. **Logout response and `Clear-Site-Data` (architect).**
   - [03-rust-web-stack.md](research/03-rust-web-stack.md) logs out with a `303` redirect to the identity provider's end-session URL and sets no `Clear-Site-Data` header.
   - [06-security-and-privacy.md](research/06-security-and-privacy.md) and [09-pwa.md](research/09-pwa.md) both answer with a `200` page that sends `Clear-Site-Data: "cache", "storage"`, then send the user on to the end-session URL. 09 notes it could not confirm that browsers honour the header on a redirect, so whether it can ride on the redirect is still open.
4. **Status for non-admins on `/agents` (architect).**
   - [07-agent-console.md](research/07-agent-console.md) and [08-ux-and-design-system.md](research/08-ux-and-design-system.md) both propose `404`, so the page doesn't reveal that it exists. 08 marks it as "404 is proposed; the architect decides".
   - [10-testing-and-ci.md](research/10-testing-and-ci.md) tests for `403`.
   - The architect decides between `404` and `403`. Until then, 07, 08 and 10 disagree.
5. **Tenant model (architect).**
   - [02-matching-and-data-model.md](research/02-matching-and-data-model.md) gives each stack either an owner user or a team, exactly one of the two.
   - [06-security-and-privacy.md](research/06-security-and-privacy.md) says every stack belongs to a team, with a personal team for each user's own stacks.
6. **Account deletion (architect).**
   - [02-matching-and-data-model.md](research/02-matching-and-data-model.md) keeps a `deleted_at` column on the user.
   - [06-security-and-privacy.md](research/06-security-and-privacy.md) has deletion remove the user, memberships and personal team, and leaves open how the Authentik account is removed.
   - [04-identity-setup.md](research/04-identity-setup.md) designs an unenrollment flow that deletes the Authentik account, and asks whether Authentik tells the app when a user is deleted.
   - [08-ux-and-design-system.md](research/08-ux-and-design-system.md) says "You cannot undo it" and lists retention after deletion as open.

### Resolved in QA loop 1

These were conflicts in the first review round. We checked each against the current notes.

- **One CSP.** The policy in [03](research/03-rust-web-stack.md) and the policy in [06](research/06-security-and-privacy.md) now list the same directives.
- **htmx config.** [03](research/03-rust-web-stack.md), [06](research/06-security-and-privacy.md) and [08](research/08-ux-and-design-system.md) agree on `allowEval`, `allowScriptTags`, `includeIndicatorStyles` and `historyCacheSize`. [09](research/09-pwa.md) lists a subset of them and doesn't contradict the rest.
- **Agents page meaning.** [08](research/08-ux-and-design-system.md) (item 11, Admin Agents page) now follows [07](research/07-agent-console.md): the page lists agents, chats, shows a proposed change and offers Approve, which opens a pull request. [05](research/05-hosting-and-delivery.md) and [06](research/06-security-and-privacy.md) agree that Approve never commits to `main`.
- **GitHub credential.** [07](research/07-agent-console.md) uses a GitHub App on this repository, and [05](research/05-hosting-and-delivery.md) uses a separate GitHub App on the GitOps repository. They are two credentials, not one.
- **Approve-to-deploy path.** [05](research/05-hosting-and-delivery.md) and [07](research/07-agent-console.md) now recommend the same two human merges and both hand the choice to the architect and Erich. It is a decision row.
- **Upstream email trust.** [02](research/02-matching-and-data-model.md), [04](research/04-identity-setup.md), [06](research/06-security-and-privacy.md) and [08](research/08-ux-and-design-system.md) agree: don't trust or link by upstream email, and verify email inside StackWatch.
- **Admin MFA.** [06](research/06-security-and-privacy.md) checks MFA from identity claims and defers the design to [04](research/04-identity-setup.md), which sets it out. It is a decision row.
- **KEV wording and rank.** [02](research/02-matching-and-data-model.md) and [08](research/08-ux-and-design-system.md) agree on product-level wording for most KEV alerts.
- **Malicious-package class.** [02](research/02-matching-and-data-model.md) and [08](research/08-ux-and-design-system.md) agree on a fourth class. Its rank and the README wording are left to the architect.
- **Mail streams.** The identity instance's mail ([04](research/04-identity-setup.md)) and StackWatch's alert email ([06](research/06-security-and-privacy.md), [09](research/09-pwa.md)) are now separate decision rows.
- **npm semver crate.** [03](research/03-rust-web-stack.md) now takes `nodejs-semver` from [02](research/02-matching-and-data-model.md).
- **SHA-256.** Not a conflict. [05](research/05-hosting-and-delivery.md) points to [10](research/10-testing-and-ci.md) and both recommend the smoke test first.
- **Fit with decisions.** No note outside the superseded 04-identity.md still describes a shared identity instance. We searched the notes for that wording; we didn't recheck every claim.

## >_ Related

The [StackWatch README](../README.md) describes the product and its current status.

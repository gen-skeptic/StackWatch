# StackWatch user flows and screen specs

Written 2026-12-02 for P09 step 4 by DIO's UX/UI designer, an AI agent. Draft for QA at step 5 and Erich's sign-off at step 7. It follows [the architecture](architecture.md) (revision 4) where it differs from [the UX note](research/08-ux-and-design-system.md). The clickable pages are in [prototype/](prototype/README.md); each spec below links to its page. Nothing is built, and no usability test has been run with real users yet: the flows are designed from the architecture and the notes, not observed.

## >_ Who and what

| Person | Task they came for | Where the prototype serves it |
| --- | --- | --- |
| Owner of a small firm or a homelabber | "Tell me when software I run becomes a problem, without learning SBOM tools" | Add or import, findings, alerts |
| Developer | "Check my lockfile and keep the team informed" | Paste lockfile, reconciliation, teams |
| Team admin (DIO) | "Talk to an agent, review a proposed change" | Admin Agents pages |

Design rules used everywhere: status by word, mark and shape (never color alone); "No known issues" never means safe; nothing saved before a preview and confirm; destructive acts have their own page; every control works as a plain link or form; copy says "we", sentence case, no emoji, absolute dates.

## >_ Flows

### First run: sign-up to first summary

```mermaid
flowchart TD
  L["Landing"] --> SI["Sign in or create an account"]
  SI --> IDH["StackWatch sign-in service"]
  IDH -->|"GitHub, Google or Microsoft"| OB["Alert address form"]
  IDH -->|"Create an account with email"| REG["Email, password and confirmation"]
  REG --> CHECK["Check your inbox"]
  CHECK -->|"Verify sign-in email"| OB
  OB -->|"address entered"| SENT["Check your email"]
  OB -->|"skip"| STU["Stacks, unverified: 1 stack, 50 items, no alerts"]
  SENT -->|"link, within 24 h"| VER["Address verified"]
  SENT -->|"link expired or used"| EXP["This link does not work: send a new one"]
  VER --> SE["Stacks: empty"]
  STU --> SE
  SE --> NEW["Create a stack"] --> ADD["Add or import"]
  ADD --> PRE["Preview: nothing saved yet"]
  PRE -->|"confirm"| DONE["14 items added"]
  DONE --> CHK["Checking sources"]
  CHK --> BASE["First check finished: one summary, no per-finding alerts"]
  PRE -->|"cannot read file"| ERR["Parse error, text kept"] --> ADD
```

### Returning with email and password

```mermaid
flowchart TD
  IDH["StackWatch sign-in service"] --> SI["Sign in with email"]
  SI -->|"Authenticated"| RETURN["Return to StackWatch"]
  SI -->|"Forgot password"| REQ["Request a reset link"]
  REQ --> CHECK["Check your inbox"]
  CHECK -->|"Valid reset link"| RESET["Choose a new password"] --> SI
```

### Find, understand, acknowledge

```mermaid
flowchart TD
  S["Stacks list"] --> D["Stack detail: highest status first"]
  D -->|"filter (GET)"| D
  D -->|"item link"| F["Finding detail: basis, source, dates, fix"]
  F -->|"Acknowledge"| A["Acknowledge form"]
  A -->|"rank 1 or 2 and no note"| AE["Error: add a note"] --> A
  A -->|"saved"| FA["Finding detail: acknowledged, quiet"]
  F -->|"Partly checked: add your lockfile"| ADD["Add or import"]
  F -->|"Not matched"| ED["Edit item"]
```

### Add, import and re-import

```mermaid
flowchart TD
  ADD["Add or import"] -->|"search"| R["Matches list"] --> V["Version"] --> P1["Preview 1 item"]
  R -->|"none"| NM["No matches: add as typed"] --> V
  ADD -->|"paste or upload"| PP["Preview: items, match, ranges, secrets ignored"]
  ADD -->|"upload over 10 MiB or wrong type"| UE["Upload error: nothing saved"] --> ADD
  ADD -->|"paste, same source as before"| RC["Compare: added, updated, removed, unchanged, hand-added kept"]
  P1 --> OK["Items added"]
  PP --> OK
  RC -->|"apply"| OK2["Changes applied"]
  OK --> CH["Checking sources"]
```

### Teams and invites (link only)

```mermaid
flowchart TD
  T["Teams"] --> PT["Personal team: only you"]
  PT --> NT["Create a shared team"] --> TDET["Team detail"]
  PT --> MV["Move a stack to a team: confirm who can see it"]
  TDET --> IC["Invite link created: shown once"]
  IC -->|"send link"| IA["Invitee: join page"]
  IA -->|"signed out"| SO["Sign in, then back to the invite"] --> IA
  IA -->|"bad link"| IV["This invite link does not work"]
  TDET -->|"revoke"| TR["Invite revoked"]
  TDET --> CR["Change role, or transfer ownership (owners only)"]
  CR -->|"last owner lowers own role"| CRE["Error: a team needs one owner"]
  CR -->|"non-owner"| CRF["403: only owners can change roles"]
  TDET --> RM["Remove member: confirm"]
  TDET --> LV["Leave: confirm"] -->|"last owner"| LB["You cannot leave yet"] --> CR
  TDET --> DT["Delete team: confirm"]
```

### Site ownership and grade (pending Erich's D13)

```mermaid
flowchart TD
  SL["Sites"] --> SA["Add a site: hostname"]
  SA -->|"invalid or refused: one message"| SAE["We could not verify this site"]
  SA --> SV["Add the DNS TXT record"]
  SV -->|"Check the record"| SC["Scanning"]
  SV -->|"not found"| SVF["We could not verify this site"]
  SC --> SD["Grade, score, test counts"]
  SC -->|"no answer"| SF["We could not grade"]
  SD -->|"monthly record check fails"| LA["Ownership lapsed: scans stopped"] --> SV
```

### Account: sign out, export, delete

```mermaid
flowchart TD
  AC["Account"] -->|"Sign out / Sign out everywhere"| LO["Logout page 200: data cleared"] --> IDE["Identity host end-session"] --> SOUT["You signed out"]
  AC --> EX["Download my data"]
  AC --> DEL["Delete account: what is deleted, checkbox"]
  DEL -->|"owns a team with members"| BL["Blocked: transfer ownership or delete the team"] --> CR2["Change role"]
  DEL -->|"Delete account"| RE["Identity host: sign in again"]
  RE -->|"within 5 minutes"| RT["Back: confirm"] --> HO["Deletion page 200: data deleted"] --> UN["Identity host unenrollment"] --> GONE["Account deleted"]
  RE -->|"cancelled"| RF["We could not confirm it is you"] --> DEL
  RT -->|"sign-in too old"| TO["Sign in again"] --> RE
```

### Admin Agents (v1: no Approve)

```mermaid
flowchart TD
  PX["Proxy login (Pangolin)"] --> AS["Admin sign-in: security key"]
  AS --> AL["Agents list"]
  AS -->|"not an admin"| NF["404: same as any unknown page"]
  AL --> CH["Chat: Waiting, Thinking, Writing, Done, Stopped"]
  CH -->|"spend limit"| PA["Console paused"]
  CH -->|"agent proposes a change"| PR["Proposed change: diff, blocked paths, Approval is off"]
  PR -->|"admin applies it as a pull request on GitHub"| GH["Review and merge outside the app"]
```

### Status words, errors and where they land

| Condition | Response | Page |
| --- | --- | --- |
| Unknown path, another team's resource, any agents route for a non-admin | 404, identical body | [404.html](prototype/404.html) |
| Can see, may not change (Viewer edits) | 403 | [forbidden.html](prototype/forbidden.html) |
| Server fault | 500-style | [error.html](prototype/error.html) |
| No network (service worker) | Cached offline page | [offline.html](prototype/offline.html) |
| Source stale | "Partly checked", mint withheld, last good time shown | [stack-detail-sourcedown.html](prototype/stack-detail-sourcedown.html) |
| htmx request fails | In-page notice, "No connection. Your change was not saved." No queued writes | specified, not drawn (JavaScript only) |

## >_ Wireframes

Text wireframes of the screens with the most structure. Boxes are regions; the prototype is the visual reference.

### Stack detail

```text
[skip link]
[header: >_ StackWatch          Stack  Sites  Alerts  Team  Account]
Stacks / Sample web shop
>_ Sample web shop
Personal. 11 items.   [Add or import] [Items] [Move to a team]
+-- panel -------------------------------------------------------+
| 1 malicious package, 2 actively exploited, 1 known vuln ...    |
| 1 item has no known issues. 4 could not be fully checked.      |
+----------------------------------------------------------------+
>_ Data freshness      CISA KEV | OSV.dev | endoflife.date  (time, window)
>_ Items               [Status v] [Source v] [Apply filter]
+-- scroll region (focusable, labelled) --------------------------+
| Item                 Version  Status chip            Source  Last checked |
| name (link)+type     1.0.3    [x] Malicious package  OSV     2 Dec 2026  |
| ...highest rank first, unknowns last                           |
+----------------------------------------------------------------+
[footer: Help | About our data]
```

### Add or import

```text
>_ Add or import software
+-- Add software -----------+  +-- Paste a file ------------------+
| Software name [_______]   |  | textarea (16 rows)               |
| [Search]                  |  | hint: secrets ignored, not kept  |
+---------------------------+  | [Preview items]                  |
  (stacked on a phone)         +----------------------------------+
```

### Finding detail

```text
Stacks / Sample web shop / example-web-framework
>_ example-web-framework 4.2.1
npm package, locked version.   [!] Actively exploited
How we matched it: ...
+-- panel: Actively exploited: SAMPLE-KEV-0001 ------------------+
| chip | Why it is shown | Source (link) | Dates | Fixed in | License | What to do |
| [Acknowledge]                                                   |
+-----------------------------------------------------------------+
+-- panel: Known vulnerability: 2 advisories --------------------+
```

### Teams

```text
>_ Sample ops team
Members table: Name | Role (word) | Joined | Action (Remove link)
[Leave this team] [Delete this team]
>_ Invite someone   Role [Editor v]  [Create invite link]
>_ Pending invites  Role | Created | Expires | Created by | [Revoke]
```

### Alert settings

```text
>_ Alert settings        status message (saved / test sent)
Alerts go to n****@example.com (verified).  Change it
[panel: what an alert email says + sample emails]
fieldset Tell me when: 5 checkboxes
End-of-life lead time [90 days v]
fieldset How to send:  (o) Immediately  ( ) Once a day
[Save settings]     [Send a test alert]
>_ Recent alerts  table, or "No alerts sent yet."
```

### Admin chat

```text
[header: >_ StackWatch [Admin]            Agents]
>_ Chat with Sample agent A       Model claude-example-model-1
transcript (ordered list)
status: Done   (role=status; reply text is not a live region)
Message [textarea]  [Send]  ([Stop] while writing)
```

## >_ Screen specs

Routes are proposals for the build; the architecture names only `/login`, `/auth/callback`, `/logout`, `/stack`, `/onboarding/email`, `/manifest.webmanifest` and `/sw.js`.

### Public and sign-in

| Screen | Page | Spec |
| --- | --- | --- |
| Landing | [index.html](prototype/index.html) | Hero from note 08, one primary action "Sign in or create an account". How it works (3 steps), status explainer, sources with last successful sync (real times or none), what we store. No counters, no customer logos. States: signed out only. After sign-in the landing is replaced by Stacks |
| Sign in | [StackWatch entry](prototype/sign-in.html), [identity chooser](prototype/identity-host.html) | The app opens its Authentik sign-in service. The chooser offers GitHub, Google, Microsoft, email account creation and returning email sign-in |
| Email account | [Create](prototype/identity-email-sign-up.html), [check your inbox](prototype/identity-email-check.html), [sign in](prototype/identity-email-sign-in.html) | Request email, password and confirmation at the identity host. Verify the sign-in address before granting app access. Verify the alert address separately in StackWatch |
| Password recovery | [Request](prototype/identity-email-recover.html), [check your inbox](prototype/identity-email-recovery-check.html), [reset](prototype/identity-email-reset.html) | Show the same confirmation for any submitted address. Eligible local users receive a single-use reset link, set a new password and sign in again |
| Alert address | [form](prototype/onboarding-email.html), [error](prototype/onboarding-email-error.html), [sent](prototype/onboarding-email-sent.html), [verified](prototype/verify-email.html), [expired](prototype/verify-email-expired.html) | `autocomplete="email"`. Link works once, 24 hours. Skip allowed with quotas (one stack, 50 items, no sites, no alerts). Expired and used links share one message |
| Help, About our data | [help.html](prototype/help.html), [about-data.html](prototype/about-data.html) | Status table, sources with freshness windows, limits, what we store, what leaves StackWatch. Help link sits in the footer of every page (3.2.6) |

### Stacks and findings

| Screen | Page | Spec |
| --- | --- | --- |
| Stacks list | [stacks.html](prototype/stacks.html) | Table: Stack, Team, Items, worst status, last checked. States: [empty](prototype/stacks-empty.html), [unverified](prototype/stacks-unverified.html) (quota notice). [Sites before verification](prototype/sites-unverified.html): no sites until the address is verified (architecture quota) |
| New stack | [stack-new.html](prototype/stack-new.html) | Name unique inside a team; team select |
| Stack detail | [stack-detail.html](prototype/stack-detail.html) | Real count line, freshness per source, GET filter, table sorted by rank, "Partly checked: add your lockfile" for ranges, acknowledged tag. No live updates; "New findings. Refresh" in the status region. States: [first-check baseline](prototype/stack-detail-baseline.html), [source down](prototype/stack-detail-sourcedown.html), [clean](prototype/stack-detail-clean.html), [empty](prototype/stack-detail-empty.html), [checking](prototype/stack-detail-checking.html) |
| Items | [stack-items.html](prototype/stack-items.html), [edit](prototype/stack-item-edit.html) | Version type (Pinned, Locked, Range), match state. "We could not match 1 item" notice. Edit or remove |
| Finding detail | [finding-detail.html](prototype/finding-detail.html) and 10 more | One panel per finding: source link, ID, dates the source gives, fixed version, license, what to do. KEV has two bases, worded differently: [version-evaluated](prototype/finding-detail.html) and [product-level](prototype/finding-product.html). Name-only guesses never make a finding: [possible match](prototype/finding-possible.html) |
| Acknowledge | [form](prototype/finding-ack.html), [error](prototype/finding-ack-error.html), [done](prototype/finding-detail-acknowledged.html) | Note required for ranks 1 and 2 (malicious, exploited), optional otherwise. Keeps the finding visible; tells the user so. Remove acknowledgement available |

Status chips (ranks from note 08, words fixed): 1 Malicious package, 2 Actively exploited, 3 Known vulnerability, 4 End of life, 5 End of life in N days, 6 No known issues, 7 Not matched, Partly checked, Not checked yet, Possible match please confirm. Each carries its word, a mark and a shape; filled for 1 and 2, outlined for 3 to 5, mint outline and dot for 6, dashed for 7. Rank 5 uses `--quiet` until decision D21.

### Add and import

| Screen | Page | Spec |
| --- | --- | --- |
| Add or import | [stack-add.html](prototype/stack-add.html) | Two panels, stacked on a phone. Paste, or a plain file input (`package.json`, `package-lock.json`, `docker-compose.yml`, up to 10 MiB). Warns that secrets are ignored and not kept |
| Upload errors | [too large](prototype/stack-import-upload-toolarge.html), [wrong type](prototype/stack-import-upload-type.html) | Error summary with link, "Error" word on the field, nothing saved |
| Search path | [matches](prototype/stack-add-search.html), [none](prototype/stack-add-nomatch.html), [version](prototype/stack-add-version.html), [preview](prototype/stack-add-preview.html) | Results are a plain list of links, count in a status line; no combobox |
| Paste preview | [stack-import-preview.html](prototype/stack-import-preview.html) | Parsed items, match state, range warning ("10 of 14 versions are ranges"), "ignored: environment values and secrets", first-import notice (one summary, not one alert per finding). Confirm "Add 14 items" |
| Re-import | [stack-import-reconcile.html](prototype/stack-import-reconcile.html), [applied](prototype/stack-reconcile-done.html) | Added, updated (keeps item and acknowledgement), removed (findings close), unchanged count; hand-added items kept. Nested duplicates are separate items |
| Parse error | [stack-import-error.html](prototype/stack-import-error.html) | Error summary with link, "Error" word, entered text kept, nothing saved |

### Teams, invites, move

| Screen | Page | Spec |
| --- | --- | --- |
| Teams | [teams.html](prototype/teams.html), [personal](prototype/team-personal.html), [new](prototype/team-new.html) | A personal team takes no members, so its empty state offers "Create a shared team", then "Move a stack" |
| Team detail | [team-detail.html](prototype/team-detail.html), [revoked](prototype/team-detail-revoked.html) | Members with role as a word; link-only invite by role; pending invites with Revoke |
| Invite | [created](prototype/invite-created.html), [accept](prototype/invite-accept.html), [signed out](prototype/invite-accept-signed-out.html), [invalid](prototype/invite-invalid.html) | Link shown once (we keep a hash). Same message for expired, used, revoked |
| Change role | [team-role.html](prototype/team-role.html), [last owner](prototype/team-role-lastowner.html), [non-owner](prototype/team-role-forbidden.html) | Owners only. Choosing Owner transfers ownership; the last owner cannot lower their own role. Linked from team detail, "You cannot leave yet" and "Delete account: blocked" |
| Confirmations | [remove](prototype/member-remove.html), [leave](prototype/team-leave.html), [last owner](prototype/team-leave-blocked.html), [delete team](prototype/team-delete.html), [move stack](prototype/stack-move.html) | Own pages, not dialogs (3.3.4) |
| Forbidden | [forbidden.html](prototype/forbidden.html) | 403 for a Viewer who tries to change something |

### Sites (pending Erich's D13)

| Screen | Page | Spec |
| --- | --- | --- |
| Sites | [sites.html](prototype/sites.html), [empty](prototype/sites-empty.html) | Ownership state in words, grade as letter plus band word |
| Add and verify | [add](prototype/site-add.html), [error](prototype/site-add-error.html), [DNS TXT](prototype/site-verify.html), [not verified](prototype/site-verify-failed.html) | Record name `_stackwatch-verify.<host>`, never a file. One message, "We could not verify this site.", for every failure |
| Scan | [scanning](prototype/site-scanning.html), [result](prototype/site-detail.html), [failed](prototype/site-scan-failed.html), [lapsed](prototype/site-lapsed.html) | Grade letter, score, tests passed and failed, band word, notice when a grade changed because MDN changed its scoring |

### Alerts

| Screen | Page | Spec |
| --- | --- | --- |
| Alert settings | [alerts.html](prototype/alerts.html) | Five topic checkboxes in a fieldset, lead time, immediate or once a day (13:00 UTC), test alert, history. Email only; no push in v1. States: [saved](prototype/alerts-saved.html), [test sent](prototype/alerts-test-sent.html), [no alerts yet](prototype/alerts-empty.html), [unverified](prototype/alerts-unverified.html) |
| Sample emails | [alert-email-sample.html](prototype/alert-email-sample.html) | Verification, immediate, daily summary, first-check summary, test. Link-only: count, highest status, sign-in link; never software, versions, stacks or advisories; never an all-clear |

### Account

| Screen | Page | Spec |
| --- | --- | --- |
| Account | [account.html](prototype/account.html) | Editable display name; alert address with "Verified" and date; appearance (match my device, Mocha, Latte); Sign out; Sign out everywhere; data export; Delete account |
| Export | [account-export.html](prototype/account-export.html) | JSON download (stub) |
| Logout | [hand-off](prototype/logout-handoff.html), [signed out](prototype/signed-out.html) | 200 page, then identity host end-session, then landing |
| Delete | [delete](prototype/account-delete.html), [blocked](prototype/account-delete-blocked.html), [return](prototype/account-delete-return.html), [too old](prototype/account-delete-tooold.html), [failed](prototype/account-delete-reauth-failed.html), [hand-off](prototype/deletion-handoff.html), [deleted](prototype/account-deleted.html) | Lists exactly what is deleted, one checkbox, danger button. Fresh sign-in within 5 minutes. Copy about the audit record (N4), backups (D33) and the identity record (N3) is pending Erich |

### Admin Agents (own host, N2)

| Screen | Page | Spec |
| --- | --- | --- |
| Sign-in | [agents-sign-in.html](prototype/agents-sign-in.html) | Security-key step. A non-admin gets the plain 404 |
| Agent list | [agents-list.html](prototype/agents-list.html), [empty](prototype/agents-list-empty.html) | Name, pinned model ID (mono), personality line, Chat link. Never shows definitions or user data. States "Approval is not part of v1" |
| Chat | [done](prototype/agents-chat.html), [writing](prototype/agents-chat-writing.html), [paused](prototype/agents-chat-paused.html), [GitHub limit](prototype/agents-chat-ghlimit.html) | One labelled textarea, Send, status words in `role="status"`, native Stop. Paused replaces the form with a notice; no disabled buttons |
| Proposed change | [agents-proposal.html](prototype/agents-proposal.html) | Summary, diff hash (8 characters), files with Modified, New or Deleted, diff with `+` and `-` gutter and a quiet bar, blocked paths with the rule. "Approval is off. Apply this change as a pull request." No Approve, no Reject |

### Errors and offline

[404](prototype/404.html) (header does not depend on the session so every 404 is byte-identical), [error](prototype/error.html), [offline](prototype/offline.html) (names no user, shows no findings, Retry).

## >_ Ambiguities for the architect and Erich

Each is a place where the architecture, the notes or the brief did not settle a UX question. "Decider" is who should settle it. The prototype shows the choice in the "We did" column.

| # | Question | Decider | We did |
| --- | --- | --- | --- |
| 1 | Note 08 shows "Only you can see this stack. Invite someone" for a team of one. The architecture says a personal team cannot take members | Architect | The empty state offers "Create a shared team" and "Move a stack" instead |
| 2 | Note 08 lists pass or fail rows per header test and fix guidance. The architecture stores only grade, score, test counts and `details_url`, and defers per-test results | Architect | Result shows letter, score, counts, band word and a link to the full results; no per-test rows |
| 3 | The brief says the Agents page is "list and chat only". The architecture's v1 scope adds proposals and their review. Note 08 keeps Reject beside Approve | Architect (scope); `dio-ceo` (brief) | Built the proposal review page, no Approve and no Reject (neither is in the architecture's v1) |
| 4 | Conflict between the architecture's baseline summary (finding lifecycle, about line 407: a per-status breakdown such as "2 actively exploited, 5 known vulnerabilities") and N5 (an email carries only a count and the highest status) | Architect | In-app summary shows the breakdown; the email shows count and highest status only |
| 5 | Invite lifetime is not stated | Architect | Sample copy uses 7 days. The build needs a number |
| 6 | What the JSON export holds for shared teams (other members' data, acknowledgement notes). A privacy question | Erich | Copy says "stacks, items, findings and sites in teams you belong to"; flagged on the page |
| 7 | Does "Sign out everywhere" use the same 200 page and identity end-session as a plain sign-out? | Architect | Yes, same page |
| 8 | Is an invalid invite a 404 or a message page? | Architect | A message page ("This invite link does not work"); the architecture's 404 rule covers resources, not tokens |
| 9 | Item edit and remove screens are not described | Architect | Added an edit page with Remove (no extra confirm, since items can be added back) |
| 10 | Alert history, Help contact route and privacy and terms pages are not in the screen list | Architect (screens); attorney (privacy and terms) | Alert history shown on the alert page; Help has no contact detail; privacy text sits in About our data until the attorney's pages exist |
| 11 | The agents host has no name yet (N2); in a prototype its pages need links | Erich | Relative links; the host is never named |
| 12 | The daily digest time is 13:00 UTC. User time zones are not modeled | Architect | Shown in UTC |
| 13 | Note 08 says the mobile nav becomes a `details` menu. A `details` element cannot be forced open at desktop width without script | UX designer | Five short links wrap onto two rows on a phone, no menu |
| 14 | Before the address is verified the architecture allows one stack, 50 items, no sites and no alerts. What the Sites page shows then was not drawn | Architect | Drawn: [sites-unverified.html](prototype/sites-unverified.html), "Sites are off", linked from the unverified stacks notice |
| 15 | The hero says "tells you when something becomes dangerous" while alerts are best effort and source data can lag. A public claim | Erich | Kept note 08's line with "it cannot say your software is safe" under it; a visible Prototype flag sits on the hero |
| 16 | Where non-admins see the Agents link or page | Architect | Never. Admin pages have their own header and no link from the public header |
| 17 | Stack rename and delete are not described, and note 06 audits stack deletion. Neither screen is drawn | Architect | Not drawn. Needs screens, a confirmation page and the audit event |

## >_ Every prototype page

### Public pages

| Page | What it shows |
| --- | --- |
| [about-data.html](prototype/about-data.html) | Sources, freshness windows, license stub, limits, what we store, what leaves StackWatch. |
| [help.html](prototype/help.html) | Help: status words, adding software, contact (open). Footer link on every page. |
| [index.html](prototype/index.html) | Landing page, signed out. Hero, how it works, statuses, sources, what we store. |
| [screen-map.html](prototype/screen-map.html) | Index of every prototype page by group. |

### Sign-in and alert address

| Page | What it shows |
| --- | --- |
| [identity-host-reauth.html](prototype/identity-host-reauth.html) | Identity host step-up before account deletion. |
| [identity-host.html](prototype/identity-host.html) | Choose GitHub, Google, Microsoft or email and password. |
| [identity-email-sign-up.html](prototype/identity-email-sign-up.html) | Create an email and password account. |
| [identity-email-check.html](prototype/identity-email-check.html) | Check the sign-in inbox to finish creating an account. |
| [identity-email-sign-in.html](prototype/identity-email-sign-in.html) | Sign in with email and password. |
| [identity-email-recover.html](prototype/identity-email-recover.html) | Request a password reset. |
| [identity-email-recovery-check.html](prototype/identity-email-recovery-check.html) | Confirmation after requesting a reset link. |
| [identity-email-reset.html](prototype/identity-email-reset.html) | Set a new password and return to sign-in. |
| [onboarding-email-error.html](prototype/onboarding-email-error.html) | Alert address entry, with a validation error and the entered value kept. |
| [onboarding-email-sent.html](prototype/onboarding-email-sent.html) | Alert address entered; waiting for the verification link. |
| [onboarding-email.html](prototype/onboarding-email.html) | Alert address entry. First screen after a first sign-in. |
| [sign-in.html](prototype/sign-in.html) | StackWatch entry with one action to open the identity host. |
| [verify-email-expired.html](prototype/verify-email-expired.html) | Verification link opened: expired or used. Same message for both causes. |
| [verify-email.html](prototype/verify-email.html) | Verification link opened: success. |

### Stacks and findings

| Page | What it shows |
| --- | --- |
| [finding-ack-error.html](prototype/finding-ack-error.html) | Acknowledge form; note required for ranks 1 and 2; error state. |
| [finding-ack.html](prototype/finding-ack.html) | Acknowledge form; note required for ranks 1 and 2. |
| [finding-clean.html](prototype/finding-clean.html) | Finding detail: no known issues, with the checked date and the limit of the claim. |
| [finding-detail-acknowledged.html](prototype/finding-detail-acknowledged.html) | Finding detail after acknowledging: quiet tag, note, remove link, status message. |
| [finding-detail.html](prototype/finding-detail.html) | Finding detail: version-matched KEV plus a known vulnerability; Acknowledge buttons. |
| [finding-eol.html](prototype/finding-eol.html) | Finding detail: end of life, acknowledged. |
| [finding-eolsoon.html](prototype/finding-eolsoon.html) | Finding detail: end of life soon (rank 5). |
| [finding-malware.html](prototype/finding-malware.html) | Finding detail: malicious package (rank 1). |
| [finding-notchecked.html](prototype/finding-notchecked.html) | Finding detail: ecosystem not supported yet. |
| [finding-notmatched.html](prototype/finding-notmatched.html) | Finding detail: not matched, with Edit item. |
| [finding-partly.html](prototype/finding-partly.html) | Finding detail: range version, 'Partly checked: add your lockfile'. |
| [finding-possible.html](prototype/finding-possible.html) | Finding detail: name-only guess is never a finding; asks the user to confirm. |
| [finding-product.html](prototype/finding-product.html) | Finding detail: product-level KEV, worded as product-level. |
| [finding-vuln.html](prototype/finding-vuln.html) | Finding detail: known vulnerability (rank 3), note optional on acknowledge. |
| [stack-detail-baseline.html](prototype/stack-detail-baseline.html) | Baseline-summary state after the first check: one summary, no per-finding alerts. |
| [stack-detail-checking.html](prototype/stack-detail-checking.html) | Loading state after an import: Checking sources text, Check again link, no live update. |
| [stack-detail-clean.html](prototype/stack-detail-clean.html) | Clean state. Mint chip only after a fresh, complete check; the copy says what it does not mean. |
| [stack-detail-empty.html](prototype/stack-detail-empty.html) | Stack with no items: empty state with two paths. |
| [stack-detail-sourcedown.html](prototype/stack-detail-sourcedown.html) | Source-down error state: stale OSV, mint withheld, last good check shown. |
| [stack-detail.html](prototype/stack-detail.html) | Findings list: all seven ranks, ack tag, Partly checked, filter form, freshness. |
| [stack-item-edit.html](prototype/stack-item-edit.html) | Edit or remove one item. Remove has no extra confirmation: it can be added back. |
| [stack-items.html](prototype/stack-items.html) | Item list with match state, version type and edit links. 'Nothing matched' notice. |
| [stack-new.html](prototype/stack-new.html) | Name a new stack and choose its team. |
| [stacks-empty.html](prototype/stacks-empty.html) | Empty state: no stacks yet. |
| [stacks-unverified.html](prototype/stacks-unverified.html) | Stacks list, before the alert address is verified (quota notice). |
| [stacks.html](prototype/stacks.html) | Stacks list. Home page after sign-in. |

### Add and import

| Page | What it shows |
| --- | --- |
| [stack-add-nomatch.html](prototype/stack-add-nomatch.html) | Search with no results: says so, offers 'Add it as typed'. |
| [stack-add-preview.html](prototype/stack-add-preview.html) | Single-item preview for the search path; confirm step. |
| [stack-add-search.html](prototype/stack-add-search.html) | Search results as a plain list of links under the field, with a status line count. |
| [stack-add-version.html](prototype/stack-add-version.html) | Version entry after picking a match. |
| [stack-add.html](prototype/stack-add.html) | Two paths side by side (stacked on mobile): search by name, or paste a file. |
| [stack-import-done.html](prototype/stack-import-done.html) | Confirmation after the first import: status message, what happens next. |
| [stack-import-error.html](prototype/stack-import-error.html) | Parse failure: error summary, field error, entered text kept, nothing saved. |
| [stack-import-preview.html](prototype/stack-import-preview.html) | First-import preview: parsed items, match state, range warning, secrets ignored, baseline note, confirm. |
| [stack-import-reconcile.html](prototype/stack-import-reconcile.html) | Re-import reconciliation outcome: added, updated (keeps acknowledgement), removed, unchanged, hand-added kept. |
| [stack-import-upload-toolarge.html](prototype/stack-import-upload-toolarge.html) | Upload error: over 10 MiB. |
| [stack-import-upload-type.html](prototype/stack-import-upload-type.html) | Upload error: unsupported type. |
| [stack-reconcile-done.html](prototype/stack-reconcile-done.html) | Confirmation after a re-import. |

### Teams and invites

| Page | What it shows |
| --- | --- |
| [invite-accept-signed-out.html](prototype/invite-accept-signed-out.html) | Invitee opens an invite while signed out. |
| [invite-accept.html](prototype/invite-accept.html) | Invitee opens a live invite while signed in. |
| [invite-created.html](prototype/invite-created.html) | Link-only invite shown once; no email field. |
| [invite-invalid.html](prototype/invite-invalid.html) | Invite expired, used or revoked: one message for all. |
| [member-remove.html](prototype/member-remove.html) | Confirmation page for removing a member (3.3.4). |
| [stack-move.html](prototype/stack-move.html) | Confirm moving a stack into a shared team (how sharing works). |
| [stack-moved.html](prototype/stack-moved.html) | Status message after moving a stack. |
| [team-delete.html](prototype/team-delete.html) | Confirmation page for deleting a team; a precondition of account deletion. |
| [team-detail-revoked.html](prototype/team-detail-revoked.html) | Shared team: members, roles as words, link-only invite form, pending invites with Revoke (revoked status). |
| [team-detail.html](prototype/team-detail.html) | Shared team: members, roles as words, link-only invite form, pending invites with Revoke. |
| [team-leave-blocked.html](prototype/team-leave-blocked.html) | Last owner cannot leave or be demoted. |
| [team-leave.html](prototype/team-leave.html) | Confirmation page for leaving a team. |
| [team-new.html](prototype/team-new.html) | Name a new shared team. |
| [team-personal.html](prototype/team-personal.html) | Team of one. Differs from 08's 'Invite someone': architecture says a personal team cannot take members. |
| [team-role-forbidden.html](prototype/team-role-forbidden.html) | 403: a non-owner tries to change a role. |
| [team-role-lastowner.html](prototype/team-role-lastowner.html) | Error: last owner cannot be demoted. |
| [team-role.html](prototype/team-role.html) | Change a member's role, including making an Owner (ownership transfer). Owners only. |
| [teams.html](prototype/teams.html) | Teams list: personal team and shared teams. |

### Sites

| Page | What it shows |
| --- | --- |
| [site-add-error.html](prototype/site-add-error.html) | Hostname entry; every validation failure shows the same message. |
| [site-add.html](prototype/site-add.html) | Hostname entry. |
| [site-detail.html](prototype/site-detail.html) | Result: grade letter, score, test counts, band word, algorithm-change notice. Per-test rows are deferred in the architecture. |
| [site-lapsed.html](prototype/site-lapsed.html) | Lapsed verification: scans stopped, says so. |
| [site-scan-failed.html](prototype/site-scan-failed.html) | Scan failed error state. |
| [site-scanning.html](prototype/site-scanning.html) | Loading state: Scanning text and a Check again link (no polling without JavaScript). |
| [site-verify-failed.html](prototype/site-verify-failed.html) | DNS TXT ownership instructions; failed check (one generic message). |
| [site-verify.html](prototype/site-verify.html) | DNS TXT ownership instructions. |
| [sites-empty.html](prototype/sites-empty.html) | Empty state: no sites. |
| [sites-unverified.html](prototype/sites-unverified.html) | Sites before the alert address is verified: no sites until verified (architecture quota). |
| [sites.html](prototype/sites.html) | Sites list: ownership state, grade word, last scan. |

### Alerts

| Page | What it shows |
| --- | --- |
| [alert-email-sample.html](prototype/alert-email-sample.html) | Link-only sample emails: verification, immediate, digest, baseline, test. |
| [alerts-empty.html](prototype/alerts-empty.html) | No alerts yet empty state. |
| [alerts-saved.html](prototype/alerts-saved.html) | Status message after saving. |
| [alerts-test-sent.html](prototype/alerts-test-sent.html) | Status message after a test alert. |
| [alerts-unverified.html](prototype/alerts-unverified.html) | No verified address: alerts off, settings hidden. |
| [alerts.html](prototype/alerts.html) | Alert settings: five topic checkboxes, lead time, delivery, test alert, history. |

### Account

| Page | What it shows |
| --- | --- |
| [account-delete-blocked.html](prototype/account-delete-blocked.html) | Precondition: owns a shared team with other members. |
| [account-delete-reauth-failed.html](prototype/account-delete-reauth-failed.html) | Error: fresh sign-in cancelled or failed; nothing deleted. |
| [account-delete-return.html](prototype/account-delete-return.html) | Back from the fresh sign-in: status message, same page. |
| [account-delete-tooold.html](prototype/account-delete-tooold.html) | Error: fresh sign-in older than 5 minutes. |
| [account-delete.html](prototype/account-delete.html) | Delete account page: exactly what is deleted, one checkbox, danger button that sends the user to a fresh sign-in. |
| [account-deleted.html](prototype/account-deleted.html) | Landing after unenrollment: status message. |
| [account-export.html](prototype/account-export.html) | Data export page: describes the JSON export. |
| [account.html](prototype/account.html) | Profile, verified alert address (word and date), appearance, sign out, sign out everywhere, export, delete. |
| [deletion-handoff.html](prototype/deletion-handoff.html) | The 200 deletion hand-off page, then on to the identity instance's unenrollment flow. |
| [logout-handoff.html](prototype/logout-handoff.html) | The 200 logout page: Clear-Site-Data, then Continue to the identity host's end-session. Also used by Sign out everywhere. |
| [signed-out.html](prototype/signed-out.html) | Landing after the identity host's end-session (post_logout_redirect_uri). |

### Admin: Agents

| Page | What it shows |
| --- | --- |
| [agents-chat-ghlimit.html](prototype/agents-chat-ghlimit.html) | GitHub anonymous read limit reached. |
| [agents-chat-paused.html](prototype/agents-chat-paused.html) | Spend limit hit: form replaced by a notice, no disabled button. |
| [agents-chat-writing.html](prototype/agents-chat-writing.html) | Writing state with a native Stop button (JavaScript only). |
| [agents-chat.html](prototype/agents-chat.html) | Chat transcript, one labelled textarea, Send, status words (Done). |
| [agents-list-empty.html](prototype/agents-list-empty.html) | Empty state: no agents. |
| [agents-list.html](prototype/agents-list.html) | Admin agent list: Name, Model (mono), Personality, Chat link. States 'Approval is not part of v1'. |
| [agents-proposal.html](prototype/agents-proposal.html) | Proposal review: summary, files with status words, diff with gutter marks, a blocked path; no Approve, no Reject. |
| [agents-sign-in.html](prototype/agents-sign-in.html) | Second sign-in step for admins (security key); first is the proxy login. |

### Errors and offline

| Page | What it shows |
| --- | --- |
| [404.html](prototype/404.html) | 404. Same page for an unknown path, another team's stack and any agents route on the public host. Session-independent header so it can be byte-identical. |
| [error.html](prototype/error.html) | Server error page; says nothing was changed; request ID for support. |
| [forbidden.html](prototype/forbidden.html) | 403: a resource you can see but may not change (viewer editing). |
| [offline.html](prototype/offline.html) | Offline page cached by the service worker: names no user, shows no findings. |

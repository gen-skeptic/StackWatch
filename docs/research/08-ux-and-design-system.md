# StackWatch UX and design system research

Retrieved 2026-12-01. Research draft for review, prepared by an AI agent. Read-only research: official standards, project docs and the Dautel Design System files. Nothing here is built yet.

Source tags in brackets are listed under "Sources". "CALC" means we computed the figure on 2026-12-01 from the stylesheet's token values with the WCAG relative-luminance formula.

## >_ Summary

- Use the Dautel Design System as it is: Catppuccin Mocha by default, product name set in mono, no Dautel mark [DS-BRAND rule 6].
- Offer a theme switch limited to Mocha and Latte, plus "match my device". Frappé and Macchiato fail more pairings (see contrast table) and add little.
- `dautel.css` covers tokens, buttons, panels, one form and the focus ring. StackWatch must add tables, status chips, notices, navigation, responsive rules and a danger button, built only from the same tokens.
- Seven status states (including malicious package) need words, Lucide icons and a non-color shape cue. Mint is reserved for "healthy" and is only shown after a fresh, complete check.
- Three findings in `dautel.css` matter for an accessible, CSP-strict app: a Google Fonts `@import`, `--rule` field borders at 1.6 to 1.8:1, and Latte filled buttons at 4.34:1 (details below).
- Licensing is mostly clear (SIL OFL fonts, ISC/MIT icons, MIT palette). The open point is the license of `dautel.css` itself: the public mirror has none [GH-API].

## >_ How the design system maps onto StackWatch

### Theme and switch

- Default `data-theme="mocha"`. Theme policy for software products is Catppuccin, Mocha unless there is a reason [DS-MIRROR].
- Switch: a settings form with three radio options ("Match my device", "Dark (Mocha)", "Light (Latte)"). It works without JavaScript: POST saves a preference cookie and the server renders `<html data-theme>`.
- "Match my device" renders no explicit theme. A StackWatch stylesheet then applies the Latte token block under `@media (prefers-color-scheme: light)`. Generate that block from `dautel.css` at build time so values cannot drift. Also set `<meta name="color-scheme" content="dark light">`.
- Why Latte: it is the only light option, and light mode matters for some users. Why not more: Frappé fails muted text on `surface-strong` (4.26:1) and danger on `surface-strong` (3.57:1) [CALC].
- Never use the `dautel` theme or logo files in StackWatch [DS-MIRROR, DS-BRAND rule 6].

### Elements to tokens and classes

| Screen element | Use |
| --- | --- |
| Page ground, bands | `body` on `--ink`; alternate bands `--ink-soft`; `.container` for width |
| Product name | StackWatch in mono (`--font-mono`, weight 620), `--text`; no logo file |
| Navigation | `.nav` type; current page `aria-current="page"` with a 2px `--blue` underline; Agents link in `--blue` (blue means Agents) |
| Page title | New `.page-title`: mono 620, clamp(1.5rem, 2.4vw, 2.25rem), with `>_` in `--blue` and `aria-hidden`. The stock `h1` goes up to 6.5rem and is for the landing hero only |
| Landing hero | `h1` or `.display` with one `<em>` phrase in mono `--blue` [DS-BRAND type]; `.lead` for the strapline |
| Section titles | `.section-heading h2` with `<span aria-hidden="true">&gt;_</span>` [DS-CSS] |
| Primary action | `.button.button-primary`, one per view |
| Secondary action | `.button.button-small` (blue outline). Avoid `.button-secondary`: mint is reserved for "healthy" here |
| Contact/help link | `.button-contact` (peach) only for "Contact us" [DS-BRAND color] |
| Destructive action | New `.button-danger`: outline `--danger`, label states the act ("Delete account"), hover fills; Latte keeps label in `--text` |
| Containers | `.panel`; `.panel-cut` only for non-interactive feature blocks (landing, empty state) |
| Forms | New `.form` built from `.contact-form` rules, field border `--quiet`; errors with `.form-status.is-error` plus an icon and the word "Error" |
| Tables | New `.table`: `--rule` row hairlines, header in `.label` + `--muted`, sentence case |
| Status | New `.status` chip (next section), based on the `.topology-status` shape: `radius-sm`, 1px border |
| Notices | New `.notice` (info, error): icon + word + `--text` copy |
| Icons | Lucide, `stroke-width: var(--stroke-icon)`, `currentColor`, `aria-hidden="true"` |
| Empty states | `.panel` with `.dot-grid` (decorative), one heading, one action |
| Focus | Global `:focus-visible` (2px `--blue`, 4px offset) [DS-CSS] |

### What `dautel.css` covers and what StackWatch adds

- Covers: five themes of role tokens, type classes, base styles, buttons, `.section-heading`, `.panel`, `.panel-cut`, `.topology-node`, `.topology-status`, `.contact-form`, `.dot-grid`, the focus ring, and a global reduced-motion rule that removes transitions, animations and smooth scrolling [DS-CSS].
- Adds (StackWatch stylesheet, tokens only): header, nav, footer and skip link; `.page-title`; `.table`; `.status`; `.notice`; `.button-danger`; `.form` with checkbox, radio, select and fieldset styles; htmx indicator rules; responsive breakpoints; `@media (forced-colors: active)` borders for chips and panels (our recommendation).
- Review findings to fix in StackWatch's copy of the stylesheet:
  1. `@import` of Google Fonts at line 1. Delete it and self-host `fonts/web/` [DS-BRAND step 8]. It also needs `font-src` and `style-src` exceptions that a strict CSP should not have.
  2. Field borders use `--rule`: 1.58 to 1.80:1 on `--ink` in every theme [CALC], below the 3:1 of 1.4.11 [W22]. BRAND says `--rule` must not be a control's only boundary [DS-BRAND]. Use `--quiet` (3.49 to 4.44:1 on `--ink`) [CALC].
  3. Latte filled buttons: `--on-accent` on blue is 4.34:1, under 4.5:1 for 13px text [CALC]. Override `--on-accent: #ffffff` in Latte: 4.91:1 on blue, 5.43:1 on danger [CALC]. White is not a Catppuccin color, so this is a decision (below).
  4. `clip-path` on `.panel-cut` and `.topology-node` clips the focus outline of the element and of children near its corners. Do not make a clipped element clickable; pad content 12px from the corners.
  5. `.topology-node > i` hard-codes a mint dot. Do not reuse it for states other than healthy.
  6. `.form-status` is 0.65rem (10.4px) and `.topology-status` 0.72rem (11.5px). Use `.label` (12px) as the minimum for anything a user must read.
  7. No width breakpoints exist. The two-column form grid and 54px/1fr/auto node grid break reflow at 320px; add them.
  8. `p` is always `--muted`; `--muted` on `--surface-strong` is 4.05:1 in Latte and 4.26:1 in Frappé [CALC]. Keep prose on `--ink`, `--ink-soft` or `--surface`.

## >_ Status and severity semantics

Brand rules in force: mint is live or healthy only; danger is for errors and always paired with a word; peach is contact only; `quiet` is for icons and large text; one accent per element [DS-BRAND]. The brand has no warning hue. We therefore make every state distinguishable by word, Lucide icon and shape, so color only reinforces (1.4.1) [W22].

| State (rank) | Word on the chip | Lucide icon | Treatment | Shown when |
| --- | --- | --- | --- | --- |
| 1 Malicious package | Malicious package | `package-x` | Filled `--danger`, `--on-accent` text | An OSV `MAL-` report names the package (and the version, where the report gives one) [R02 findings, item 5] |
| 2 Actively exploited | Actively exploited, with a basis line (below) | `flame` | Filled `--danger`, `--on-accent` text | A CISA KEV entry applies [CISA-KEV, R02] |
| 3 Known vulnerability | Known vulnerability, with advisory count | `bug` | 1px `--danger` outline, `--text` words | OSV.dev lists advisories affecting the version [OSV] |
| 4 End of life | End of life, with date | `calendar-x` | 1px `--danger` outline, `--text` words | The release's end-of-support date has passed [EOLD] |
| 5 End of life soon | End of life in N days, with date | `calendar-clock` | 1px outline in `--caution` if approved, else `--quiet`; `--text` words | Date falls within the user's lead time (default 90 days, adjustable) |
| 6 No known issues | No known issues, checked date | `shield-check` | 1px `--mint` outline, 8px mint dot, `--text` words | Every source that applies to the item was checked within its freshness window and returned nothing |
| 7 Unknown | Not matched, Partly checked or Not checked | `circle-question-mark` | Dashed 1px `--quiet` outline, `--text` words | No match, only some sources checked, or a source is stale or failed |

Rules:

- An item shows its highest-ranked state; the detail page lists every finding.
- Never write "secure", "safe" or "protected". The mint state says only that sources list nothing.
- Name the match basis on every finding. KEV carries a CVE ID plus a free-text vendor and product, so most KEV alerts are product-level [R02]. Rank 2 therefore has two bases: "Your version is affected" (the KEV CVE joined to an OSV record and the version was evaluated) and "This product is in CISA's exploited list. Check your version against the vendor advisory" (product-level, through a curated product mapping). Never write "your version matches" for the second.
- A name-only guess at a KEV or end-of-life product never produces a finding. It shows as rank 7 with the words "Possible match, please confirm" [R02: name-only matching is unsafe].
- Malicious package is placed first because a listed package may already be running in the user's builds. Its rank, and the README wording for a fourth alert class, are open for the architect [R02, open question on malicious-package alerts].
- Words stay in `--text` in every theme. Accent colors go on borders, fills and icons. This respects the Latte caveat: Latte green and peach are under 3:1 on its base (mint 2.96:1, peach 2.64:1), so they are outlines and icons beside words only [DS-BRAND, CALC].
- Latte danger text on `--ink` is 4.80:1 but 4.10:1 on `--surface` [CALC]; keeping words in `--text` avoids the problem. A filled danger chip with white `--on-accent` is 5.43:1 [CALC].
- Lucide names checked against the repository on 2026-12-01: `package-x`, `flame`, `bug`, `calendar-x`, `calendar-clock`, `shield-check` exist. The icon formerly named `circle-help` is `circle-question-mark` on the main branch [LUCIDE]. Pin the icon set version.
- Site header grades follow the MDN scale (A+ to F, score bands such as A at 90 to 99, F at 0 to 24) [MDN-OBS]. The letter is the information; bands for words are ours: A range "Strong" (mint outline), B and C "Needs work" (neutral), D and F "Weak" (danger outline).
- Emails and alerts reuse the same words in plain text, so meaning survives without styles.

## >_ Key flows and screens

Global frame: skip link, header (product name, nav: Stack, Sites, Alerts, Team, Account; Agents for admins), `<main id="main" tabindex="-1">`, footer with a Help link in the same place on every page (3.2.6) [W22]. Mobile: nav becomes a native `<details>` menu, no JavaScript.

1. **First visit, signed out.** Hero: "Tell it what software you run. It tells you when something becomes dangerous." Primary "Sign in or create an account". Below: "Where the data comes from" with the four sources and, only if real, the time of each source's last successful sync. No counters, no logos of customers.
2. **Sign up or sign in.** One page, three equal outline buttons: "Continue with Google", "Continue with GitHub", "Continue with Microsoft". One line says what we store. Plain links, so it works without JavaScript. If the identity design discards the upstream email, a one-time step then asks for the address we will alert and verifies it with a link or code [R04]. No password or cognitive test (3.3.8) [W22].
3. **Empty stack.** `.panel` with two paths side by side (stacked on mobile): "Add software" form and "Paste a file". Both lead to the same preview.
4. **Add items or paste a file.** Add: name field with a results list beneath (links or buttons, not an ARIA combobox), then version. Paste: textarea, file type auto-detected (`package.json`, `docker-compose.yml`), then a preview table of parsed items with match state per row and "Add 14 items" to confirm. Nothing is saved before confirm. Warn that environment values and secrets are not needed, and ignore them server-side.
5. **Findings list (stack overview).** `h1` "Your stack", real count line ("2 actively exploited, 5 known vulnerabilities"), GET filter form (status, source), then a `<table>`: Item, Version, Status chip, Source, Last checked. Sorted by rank. Wide tables sit in a labelled, focusable scroll region.
6. **Finding detail.** Item and version, status chip, match basis, then one panel per finding: source link, identifier, dates the source gives, fixed version if OSV gives one, what to do. "Acknowledge" keeps the finding visible but quiet; it needs a note for ranks 1 and 2.
7. **Alert settings.** A fieldset per topic: which states trigger (five checkboxes: malicious package, actively exploited, known vulnerability, end of life soon, end of life), end-of-life lead time (select), delivery (immediate or daily digest), channel list (email goes to the address we verified, see Account). "Send a test alert". Save returns a status message.
8. **Team sharing and invites.** Members table (name, role as a word), invite form (email, role), pending invites with "Revoke". Removing a member or leaving goes to a confirmation page.
9. **Site header grades.** Add a site (owned sites only; verification method is open). Result: large grade letter in mono, score, pass or fail rows with the word "Pass" or "Fail", fix guidance linking to MDN. A scan in progress shows "Scanning example.com" and polls; no JavaScript shows a "Check again" link.
10. **Account and deletion.** Profile (a display name the user can edit, and the email address StackWatch verified itself, shown with the word "Verified" and the date; the sign-in provider's email is not shown or trusted [R04]; changing it repeats the verification), appearance, data export, "Delete account" on its own page: lists exactly what is deleted, teams you own must be transferred or deleted first, one checkbox and a danger button. Required by 3.3.4 for data deletion [W22]. After deletion, the landing page shows a status message.
11. **Admin Agents page (admin only).** Source: the agent console design [R07]. Blue identity (blue means Agents), an "Admin" label in the nav, `noindex`. Every `/agents` route, including the stream and approve endpoints, returns 404 to everyone else (404 is proposed; the architect decides), and the nav link is not rendered for them [R07].
    - *Agent list:* a `<table>` of Name, Model (the pinned model ID in mono), Personality (one or two lines of the definition's own summary) and a "Chat" link. The definitions are private [R07]: the page shows these three fields only, never knowledge files.
    - *Chat:* the agent's page has a transcript, one labelled textarea and "Send" (a plain form POST). Streaming status is a `role="status"` line with five words: "Waiting", "Thinking", "Writing", "Done", "Stopped", plus "Console paused" when the spend limit is hit [R07, cost controls]. A "Stop" button is native. Reply text is not a live region: announcing every delta floods a screen reader [MDN-LIVE], so the text grows silently and only the status words are announced. Without JavaScript the server finishes the reply and returns the full page.
    - *Proposed change review:* when an agent proposes a change, a panel shows summary, files changed and the diff. Each file is an `h3` with a status word (Modified, New, Deleted) and counts ("3 lines added, 1 removed"). Diff lines carry `+` or `-` in a gutter and a 2px `--quiet` left bar; no mint or danger, because mint means healthy and danger means error. Blocked paths from the allow-list are listed with the word "Blocked" and the rule [R07, path allow-list]. Proposal state words: Pending review, Pull request opened, Rejected, Out of date, Failed.
    - *Approve:* "Approve and open pull request" is the one primary button; "Reject" sits beside it as `.button-small`. The form carries the diff hash the admin saw and the page shows its first 8 characters [R07, audit log]. If the proposal or the base commit changed, a `.notice` says "This proposal is out of date" and Approve is replaced by "Ask the agent to propose again".
    - *Re-authentication at Approve:* Approve needs a fresh sign-in, so the button does not submit the proposal directly. It is a plain link or form POST that sends the admin to the sign-in host, then returns to the same proposal page with the diff hash unchanged [R04, section 4.9; R05, step 1]. Copy above the button: "Approving needs a fresh sign-in. We will ask for your security key, then bring you back to this proposal." Button label stays "Approve and open pull request"; a `.notice` after return says "You signed in again. Review the diff hash, then approve." If the sign-in is older than the window, Approve is refused with "Your sign-in is too old to approve. Sign in again." and the same link. If the fresh sign-in fails or is cancelled: "We could not confirm it is you. Nothing was approved." Nothing is stored as approved until the server checks the fresh sign-in time.
    - *Approve turned off:* if the admin MFA cannot be proven (R04 decision option (b)), Approve is not rendered. The primary button is replaced by a `.notice` that says "Approval is off. Apply this change as a pull request." with the diff available to copy or download; Reject stays. The proposal states still apply, and the page never offers a disabled button, because a disabled control is dropped from the tab order and gives no reason.
    - *After Approve:* a status message with the link: "Pull request opened: nothing is deployed until it is reviewed and merged on GitHub." `main` requires a reviewed pull request, so the repository owner reviews and merges there. The copy must never say "deployed" or "committed" on Approve.

## >_ Accessible htmx patterns

Principle: every htmx interaction enhances a real link or form. With `hx-boost`, links and forms still work without JavaScript and the server can return a full page or a fragment based on the `HX-Request` header [HTMX-DOCS].

**Configuration** (meta tag `htmx-config`, JSON content) [HTMX-DOCS]:

- `"includeIndicatorStyles": false`: htmx loads its indicator styles itself, which a strict CSP can block; write `.htmx-indicator` and `.htmx-request` rules in our stylesheet. If kept on, `inlineStyleNonce` exists. Verify in the pinned version.
- `"allowEval": false` (disables `hx-on:` and event filters) and `"allowScriptTags": false`. Do not use `hx-on`.
- `"historyCacheSize": 0` so page HTML is not stored in `localStorage` on shared computers. Also disable `historyRestoreAsHxRequest`, as the docs recommend.
- Vendor htmx and serve it from our origin; `script-src 'self'`; no inline scripts or `style` attributes in templates.

**Focus after swaps**

- htmx keeps focus across a swap for inputs that have an `id`, without scrolling to them [HTMX-SWAP]. Give every control a stable `id` and swap the region around it, not the control.
- If the focused control disappears (for example an "Acknowledge" button), move focus to a logical target. htmx documents no such feature, so ship a small same-origin script that listens to `htmx:afterSwap` and focuses the element marked `data-focus-after-swap` (it needs `tabindex="-1"`). Events are documented [HTMX-REF].
- After a boosted navigation, focus the page `h1` (`tabindex="-1"`) on `htmx:afterSettle`, and keep unique `<title>` text: htmx updates the title unless `ignoreTitle` is set [HTMX-SWAP]. Boosted swaps scroll to top by default (`show:top`) [HTMX-SWAP].
- Validation errors: htmx does not swap 4xx and 5xx by default [HTMX-DOCS]. Configure `responseHandling` so 422 swaps, then focus the error summary (`role="alert"`, links to fields). Keep entered values (3.3.7) [W22].
- `htmx:responseError` and `htmx:sendError` fire on failures [HTMX-DOCS]: show an inline `.notice` with a retry link; never fail silently.

**Live regions** [MDN-LIVE]

- One empty `<div id="status" role="status">` in the layout, present in the initial HTML, updated with out-of-band swaps. Registering a region and filling it in the same step may not announce.
- `role="alert"` only for errors; do not add `aria-live="assertive"` to it (double speaking on iOS VoiceOver).
- Announce results as short plain text ("6 matches", "Saved", "14 items added"). Live content is read as plain text; links in it are not conveyed.
- Do not live-update the findings table. Show "New findings. Refresh" in the status region instead.

**Loading states**

- `hx-disabled-elt="this"` on submit buttons to stop double submits [HTMX-DOCS]. A visible text indicator ("Checking sources") is shown while `htmx-request` is present; a spinner alone is not enough.
- Polling (scans) stops when the result arrives, and shows text, so it satisfies pause, stop or hide (2.2.2) [W22].

**Keyboard**

- Triggers only on native `a`, `button`, `form`, `input`; never `hx-get` on a `div`. Search uses `keyup changed delay:300ms` and still submits on Enter.
- No hover-only reveals, drag and drop or timed toasts. Destructive confirmations are separate pages, not `hx-confirm` dialogs, so they can be styled and tested.

**Motion** [MDN-PRM, DS-CSS]

- `dautel.css` removes transitions and animations under `prefers-reduced-motion: reduce`, which covers `htmx-swapping` and `htmx-added` fades. Keep it loaded.
- Avoid scaling and panning (vestibular triggers). Do not enable `transition:true` (View Transitions) without a reduced-motion guard. Keep `scrollBehavior` at its `instant` default [HTMX-DOCS].

**If JavaScript fails or is blocked**

- Every `hx-*` element has a working `href` or `action`; the server answers full pages without `HX-Request`; POST then redirect then GET.
- Test each flow in the matrix: JavaScript off, htmx blocked, slow network, keyboard only, screen reader, 320px, 200% zoom, reduced motion.
- `hx-push-url` pages must render in full when loaded directly [HTMX-DOCS].

## >_ WCAG 2.1 AA checklist (with WCAG 2.2 AA additions)

Target: WCAG 2.1 AA, and 2.2 AA where it costs little. 4.1.1 Parsing is removed in 2.2 but still valid HTML is required for 2.1 [W22].

| SC | Check for StackWatch |
| --- | --- |
| 1.1.1 | Icons are `aria-hidden`; every chip, grade and state has a text word |
| 1.3.1 | Real `<table>` with `th scope`, `fieldset` and `legend` for alert toggles, ordered headings |
| 1.3.5 | `autocomplete` on account fields; invite email is not autofilled |
| 1.4.1 | Status by word, icon and shape, never color alone |
| 1.4.3 | 4.5:1 text. Text only on `--ink`, `--ink-soft`, `--surface`; `--quiet` never for text; Latte accent colors never for text |
| 1.4.4, 1.4.12 | `rem` units, no fixed heights on text, works at 200% and with user text spacing |
| 1.4.10 | Reflow at 320 CSS px, tables scroll in their own region |
| 1.4.11 | Fields, focus ring, chip borders and grade letter at 3:1 or better |
| 1.4.13 | No tooltips or hover content |
| 2.1.1, 2.1.2 | Everything works by keyboard, no traps, no custom widgets without a pattern |
| 2.2.1, 2.2.2 | No timeouts or auto-dismissing toasts; polling is stoppable |
| 2.4.1, 2.4.2 | Skip link; unique `<title>` per view, including after boosted swaps |
| 2.4.3, 2.4.6, 2.4.7 | Focus order follows DOM; clear labels; blue ring on every control |
| 2.4.11 (2.2) | No sticky header or footer hides focus; set `scroll-padding-top` if a header sticks |
| 2.5.3 | Visible button text is in its accessible name |
| 2.5.7, 2.5.8 (2.2) | No dragging. Targets 24 by 24 CSS px minimum [U-2.5.8]; buttons are 42 to 50px |
| 3.1.1 | `<html lang="en">` |
| 3.2.1 to 3.2.4, 3.2.6 | No context change on focus or input; consistent nav, labels and Help position |
| 3.3.1 to 3.3.3 | Errors named, in text, with a fix; focus the error summary |
| 3.3.4 | Account deletion, team removal and file import have a review or confirm step |
| 3.3.7, 3.3.8 (2.2) | Do not ask twice for entered data; sign-in by OAuth providers, no puzzles |
| 4.1.2, 4.1.3 | Native controls first; status messages use `role="status"` or `role="alert"` [U-4.1.3] |

### Contrast per theme (ratios from CALC)

| Theme | text on ink | muted on ink | quiet on ink | blue on ink | danger on ink | on-accent on blue | muted on surface-strong |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Mocha | 11.34 | 7.37 | 4.44 | 7.79 | 7.08 | 8.91 | 5.65 |
| Macchiato | 9.92 | 6.62 | 4.14 | 6.57 | 5.96 | 7.77 | 5.03 |
| Frappé | 8.06 | 5.55 | 3.65 | 5.34 | 4.65 | 6.51 | 4.26 (fails) |
| Latte | 7.06 | 5.53 | 3.49 | 4.34 | 4.80 | 4.34 (fails) | 4.05 (fails) |

- Mocha passes 4.5:1 on every text pairing we checked. Its mint (11.03), lavender and peach also pass on `--ink`.
- Latte mint is 2.96:1 and peach 2.64:1 on `--ink`: fills, outlines and icons beside words only [DS-BRAND].
- Latte blue on `--surface` is 3.71:1 and on `--surface-strong` 3.18:1: acceptable for the focus ring (3:1), not for text [CALC].
- Every ratio above should be re-run by a script in CI against the shipped stylesheet.

## >_ Copy tone and empty states

- Company voice: plain, confident, specific; "we" for the team; imperative for actions; sentence case; no emoji, exclamation marks or "Oops" [DS-BRAND].
- Status is real or absent. No invented counts, no "trusted by", no "protected". Say when data was checked. Dates are absolute and in `<time datetime>`.
- Errors say what happened and what to do next. Never blame the user.

| Screen | Heading and body | Action |
| --- | --- | --- |
| Empty stack | "Your stack is empty." "List the software you run. We check it against CISA KEV, OSV.dev and endoflife.date." | Add software; Paste a file |
| No findings | "No known issues in your stack." "We checked 12 items on 1 Dec 2026. The sources list nothing for your versions. That does not mean your software is safe." | View items |
| Nothing matched | "We could not match 3 items." "Check the name and version, or pick the product from the list." | Edit items |
| Source down | "We could not reach OSV.dev." "Last successful check: 30 Nov 2026. Results may be out of date." | Check again |
| No sites | "No sites yet." "Add a website you own to grade its security headers." | Add a site |
| Team of one | "Only you can see this stack." | Invite someone |
| No alerts yet | "No alerts sent yet." "We email you when something in your stack changes status." | Alert settings |
| Scan failed | "We could not grade example.com." "The site did not answer. Check the address and try again." | Try again |
| Delete account | "This deletes your stack, alerts and team memberships. You cannot undo it." | Delete account (danger) |
| No agents | "No agents registered." | none |

## >_ Licensing

Not legal advice. All points are for Erich's decision where marked.

| Asset | License and source | In a public repo? | Conditions |
| --- | --- | --- | --- |
| `dautel.css` and BRAND text | Own work. The public repo `gen-skeptic/dautel_brand` has no license file; GitHub reports it public with no license [GH-API]. The brief said the source is private | Owner can publish. Others have no rights without a license | Decide license; confirm holder (individual or company) |
| Catppuccin palette values | MIT, copyright Catppuccin [CATP] | Yes | Keep the MIT notice |
| Manrope, JetBrains Mono (woff2 from Fontsource 5.2.6) | SIL OFL 1.1 [DS-FONTS] | Yes. OFL fonts can sit beside MIT software; fonts stay OFL; do not sell them alone [OFL-FAQ] | Ship OFL text and copyright. Bundled notices read "Google Inc."; upstream reads "The Manrope Project Authors" (2018, googlefonts/manrope) and "The JetBrains Mono Project Authors" (2020) [UPSTREAM-OFL]. Replace them |
| Reserved Font Names | None found on the first lines of upstream notices | Fine | Subsetting and woff2 conversion are modifications; allowed when no RFN is declared [OFL-FAQ] |
| JetBrainsMono Nerd Font TTFs (16 files) | OFL for the font; the added glyph sets carry other licenses [NF] | Not needed | Do not commit. Web builds use the woff2 files; BRAND says not to rely on Nerd glyphs for meaning |
| Lucide icons | ISC (Lucide contributors) and MIT (Feather-derived) [LUCIDE] | Yes | Keep both notices in a `THIRD_PARTY_NOTICES` file |
| Dautel logos and favicon | Not licensed for reuse | Do not include | StackWatch uses no mark [DS-BRAND rule 6] |

## >_ Sources

- DS-BRAND, DS-CSS, DS-MIRROR, DS-FONTS: Dautel Design System files `BRAND.md`, `dautel.css`, `MIRROR.md`, `fonts/web/LICENSE-*`, read 2026-12-01 from the design system mirror.
- GH-API: `gh repo view` and contents API for gen-skeptic/dautel_brand, 2026-12-01 (public, no license; its `dautel.css` is identical to the mirror).
- W22: WCAG 2.2, https://www.w3.org/TR/WCAG22/ (new criteria list, 1.4.1, 1.4.3, 1.4.11, 2.4.7, 2.4.11; other criteria cited from the same Recommendation).
- U-4.1.3: https://www.w3.org/WAI/WCAG22/Understanding/status-messages.html. U-2.5.8: https://www.w3.org/WAI/WCAG22/Understanding/target-size-minimum.html.
- HTMX-DOCS: https://htmx.org/docs/. HTMX-SWAP: https://htmx.org/attributes/hx-swap/. HTMX-REF: https://htmx.org/reference/.
- MDN-LIVE: https://developer.mozilla.org/en-US/docs/Web/Accessibility/ARIA/Guides/Live_regions. MDN-PRM: https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/At-rules/@media/prefers-reduced-motion. MDN-OBS: https://developer.mozilla.org/en-US/observatory/docs/tests_and_scoring.
- R02, R04, R05, R07: sibling research notes `02-matching-and-data-model.md`, `04-identity-setup.md` (section on discarding upstream email, proposed; section 4.9 on admin MFA), `05-hosting-and-delivery.md` (release path, step 1) and `07-agent-console.md`, read 2026-12-01.
- CISA-KEV, OSV, EOLD: the three data sources named in the repository README.
- LUCIDE: https://github.com/lucide-icons/lucide (LICENSE and icons directory). CATP: https://github.com/catppuccin/catppuccin (LICENSE). NF: https://github.com/ryanoasis/nerd-fonts (LICENSE). OFL-FAQ: https://openfontlicense.org/ofl-faq/. UPSTREAM-OFL: OFL.txt in the Manrope, JetBrains Mono and Fontsource repositories.

## >_ Decisions for Erich

1. **License of `dautel.css` in a public repo.** A) License the stylesheet and tokens MIT with the StackWatch repo; reserve the Dautel name and logos in a short notice. B) Publish it under a separate, more restrictive license. C) Keep it out of the public repo and write a StackWatch stylesheet from the same token values. Recommendation: A. Also confirm who holds the copyright (you or a company), and whether the public `dautel_brand` repo should get a license file too.
2. **Fonts.** A) Ship the Manrope and JetBrains Mono woff2 files with corrected OFL notices. B) Link to Google Fonts. Recommendation: A, with no Nerd Font files; B breaks the strict CSP and sends visitor IPs to a third party.
3. **A warning color.** A) Add one StackWatch token `--caution` from Catppuccin yellow, only for "End of life soon" (outline or icon, words in `--text`; Latte yellow is 2.31:1, so also outline-only there). B) No new hue; use `--quiet` plus icon and word. Recommendation: A.
4. **Extend `danger` to security findings.** The brand says danger is for errors. A) Allow it for ranks 1 to 4 with words. B) Use another treatment. Recommendation: A.
5. **Latte `--on-accent`.** A) Override to `#ffffff` for Latte (4.91:1 on blue). B) Hide filled buttons in Latte. Recommendation: A.
6. **Theme switch scope.** A) Mocha and Latte plus match-my-device. B) Mocha only. C) All four Catppuccin flavors. Recommendation: A.

## >_ Open questions

- Which alert channels ship at launch (email only, webhook, others)?
- How is site ownership verified before a header scan, and may we scan unverified sites?
- Do Google, GitHub and Microsoft sign-in branding guidelines require their logos on the buttons? Text-only buttons are assumed.
- Data retention after account deletion, including backups. The deletion copy must match it.
- Agents page: should the transcript be kept after the session (the audit log keeps usage, not text [R07])? How large a diff can the review panel show before it links to GitHub?
- Does the class accept "Approve opens a pull request" as the approve action [R07, open question 3]? The page copy depends on it.
- Malicious package: rank, alert wording and README change, for the architect to settle [R02].
- Freshness window per source, and how fuzzy product matches are scored. Both drive when mint may appear.
- Do the pinned htmx version's `responseHandling`, meta config and focus behavior match the docs read here? Check at build.
- StackWatch needs its own icon and favicon for the PWA work, with no Dautel mark. Who designs it?

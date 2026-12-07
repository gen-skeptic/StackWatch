# StackWatch clickable prototype

Static HTML for P09 step 4 (user flows, wireframes, clickable prototype). It matches [the architecture](../architecture.md) (revision 4) and the copy in [the UX research note](../research/08-ux-and-design-system.md). Flows and per-screen specs are in [ux-flows.md](../ux-flows.md). Nothing here is the product: nothing is saved, sent or checked.

## >_ How to open it

1. Open `docs/prototype/index.html` in a browser (double-click, or `xdg-open docs/prototype/index.html`). No build step, server, CDN or tracking.
2. Follow the links, or open [screen-map.html](screen-map.html), which lists every page by flow, including each state.
3. Optional: `python3 -m http.server -d docs/prototype 8000` if you prefer `http://localhost:8000`.

It works without JavaScript. The only script, `assets/prototype.js`, lets you preview themes with the "Theme" links in the grey prototype bar (`?theme=auto|mocha|latte`). Without it the page follows your device's light or dark setting.

## >_ What is in the folder

| Path | What |
| --- | --- |
| `*.html` | One page per screen or state. Header, footer, skip link and Help link are the same everywhere |
| `assets/stackwatch-prototype.css` | The only stylesheet. Token names from the Dautel Design System; values are the Catppuccin Mocha and Latte palettes |
| `assets/THIRD-PARTY-NOTICES.md` | Full Catppuccin MIT license text (copyright and permission notice) |
| `assets/prototype.js` | Theme preview only. No storage beyond `sessionStorage`, no network |
| `screen-map.html` | Index of all pages by flow |

## >_ How to read a page

- The grey, dashed **prototype bar** under the header says what that page stubs ("Stub ...") and links the screen map. It is not part of the product.
- A dashed **Prototype flag** box inside the page marks copy that depends on a decision still with Erich (D13 sites, N5 link-only email, N2 agents host, N3, N4, D33, D12, D17). If the decision changes, that copy changes.
- Pages named `...-error`, `...-empty`, `...-checking`, `...-baseline`, `...-sourcedown`, `...-saved` and similar are single states of one screen.

## >_ Screen map

| Flow | Entry page | Pages |
| --- | --- | --- |
| Public | [index.html](index.html) | landing, help, about our data, screen map |
| Sign in and alert address | [sign-in.html](sign-in.html) | identity chooser, email signup and verification, email sign-in and recovery, step-up, alert address form and verification |
| Stacks and findings | [stacks.html](stacks.html) | stacks list (+ empty, unverified), new stack, stack detail (normal, first-check baseline, source down, clean, empty, checking), items list and edit, 11 finding detail pages, acknowledge (+ error, acknowledged) |
| Add and import | [stack-add.html](stack-add.html) | search, no match, version, single-item preview, paste or upload preview (first import), re-import reconciliation, parse error, upload errors (too large, wrong type), done pages |
| Teams and invites | [teams.html](teams.html) | teams list, personal team (empty), new team, team detail (+ revoked), change role and ownership transfer (+ last owner, non-owner errors), invite link created, accept (signed in, signed out), invalid link, remove member, leave (+ last owner), delete team, move stack, 403 viewer page |
| Sites | [sites.html](sites.html) | sites list (+ empty, + off before the address is verified), add (+ error), DNS TXT instructions (+ failed), scanning, result, scan failed, ownership lapsed. All flagged "pending Erich's D13" |
| Alerts | [alerts.html](alerts.html) | settings (+ saved, test sent, empty history, unverified), sample emails (verification, immediate, digest, baseline, test) |
| Account | [account.html](account.html) | profile, alert address, appearance, sign out, sign out everywhere, export, logout hand-off page, signed-out, delete account (normal, blocked, return from fresh sign-in, too old, failed), deletion hand-off page, account deleted |
| Admin: Agents | [agents-sign-in.html](agents-sign-in.html) | admin sign-in, agent list (+ empty), chat (done, writing, console paused, GitHub limit), proposed change review. No Approve button anywhere |
| Errors and offline | [404.html](404.html) | 404, 500-style error, offline page |

The full page list with one line per page is in the table at the end of [ux-flows.md](../ux-flows.md).

## >_ Flows

The five main paths, in prototype pages. Mermaid diagrams are in [ux-flows.md](../ux-flows.md).

1. **First run.** Open [the sign-in chooser](identity-host.html) from [StackWatch sign-in](sign-in.html). Continue with GitHub, Google or Microsoft, or [create an email account](identity-email-sign-up.html) and simulate opening the verification link. Both routes lead to [alert address setup](onboarding-email.html) before the first stack. Returning users can [sign in with email](identity-email-sign-in.html) or [try password recovery](identity-email-recover.html).
2. **Fix a finding.** stack-detail, finding-detail, finding-ack, finding-detail-acknowledged. Re-import: stack-add, stack-import-reconcile, stack-reconcile-done.
3. **Share a stack.** teams, team-personal, team-new, stack-move, team-detail, invite-created, invite-accept.
4. **Own a site.** sites, site-add, site-verify, site-scanning, site-detail.
5. **Leave.** account, logout-handoff, signed-out. Delete: account-delete, identity-host-reauth, account-delete-return, deletion-handoff, account-deleted.

## >_ What each kind of page stubs

| Stub | Where | Real behavior |
| --- | --- | --- |
| Forms submit by GET to a static page | every form | The product POSTs with CSRF checks and redirects to a GET |
| Identity host pages | `identity-host*.html` and `identity-email-*.html` | Authentik at login.stackwatch.dautel.io handles sign-in, verification and recovery. The prototype uses read-only sample fields and local navigation links |
| Sample values and fake IDs | sync times, advisory IDs, tokens, names | Real data; sample times are labelled "sample value" |
| Source links | finding pages | Go to the source record; here they go to About our data |
| Status chip marks `[x] [!] [+] [-] [~] [?]` | status chips | Lucide icons (not vendored here), each with the word and a shape |
| Check again / polling | checking, scanning | htmx polls and stops on the result; without JavaScript it is a plain link |
| Logout and deletion hand-off | `logout-handoff.html`, `deletion-handoff.html` | A 200 page with `Clear-Site-Data`, then `/static/logout.js`, then the identity host. A `noscript` meta refresh and a Continue link do the same |
| Copy, search-as-you-type, theme cookie | invite link, add software, appearance | Small htmx or script enhancements on a working link or form |
| Selecting a theme | `?theme=` links | A cookie saved by the server, rendered as `data-theme` |

## >_ Licensing and assets

- **No `dautel.css`, no font files, no logo, no icon set are copied.** The license of `dautel.css` in a public repository is still open (decision D19), and the Dautel logos are not licensed for reuse. `stackwatch-prototype.css` is written for this prototype, uses the design system's token names and the Catppuccin palette values, and uses system font stacks. Swapping in `dautel.css` and `fonts/web/` later is a one-line change once D19 and D20 are decided.
- **Catppuccin palette values:** MIT, Copyright (c) 2021 Catppuccin (https://github.com/catppuccin/catppuccin). The full license text is in [assets/THIRD-PARTY-NOTICES.md](assets/THIRD-PARTY-NOTICES.md), and the stylesheet header points to it.
- **Fonts:** the design system's Manrope and JetBrains Mono web fonts are SIL OFL 1.1 and may sit beside MIT code, but their bundled notices read "Google Inc." where upstream reads the project authors (see note 08). We do not ship them until D20 is decided. If they are installed on your machine, the stylesheet uses them.
- **Icons:** Lucide (ISC and MIT) is not vendored; chips use text marks.

## >_ Accessibility intent (WCAG 2.1 AA)

Landmarks (`header`, `nav`, `main`, `footer`, `aside`); one `h1` per page and ordered headings; skip link; labelled controls; errors in a `role="alert"` summary with links, a word "Error" and kept input; status messages with `role="status"`; focus ring from the tokens on every control; tables as real tables in focusable, labelled scroll regions; status by word plus mark plus shape; reduced motion honored; no inline script or style; works at 320 px. Contrast uses the design-system tokens, checked with the WCAG formula on 2026-12-02: Mocha text on ink 11.3:1, muted 7.4:1; Latte text on ink 7.1:1, muted 4.7 to 5.5:1; filled buttons 8.9:1 (Mocha) and 4.9:1 (Latte, white on-accent, decision D23); field borders use `--field-border`: `--quiet` in Mocha (4.8:1 on ink-soft) and `--muted` in Latte (4.7:1 on surface), because Latte `--quiet` is 2.99:1 on surface. Blue text is avoided on Latte (4.3:1 on ink): blue appears as borders, fills, the prompt glyph and large hero text only. Not yet done: screen reader runs, 200% zoom pass, automated axe scan. Those belong to QA at step 5 and 13.

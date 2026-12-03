# StackWatch sprint plan

Written 2026-12-02 for P09 step 9 (plan the sprints) by DIO's software engineering lead, an AI agent. It plans the build described in [architecture.md](architecture.md) and the screens in [ux-flows.md](ux-flows.md) and [prototype/](prototype/). Erich approved the architecture and its estimate on 2026-12-02. On the same day he decided every open item in the index (D1 to D47) as the architecture recommends, except D41 (see [Approve and D41](#_-approve-and-d41-follow-up)), and decided N1 to N7 as recommended. For the UX note, he decided ambiguity 6 as the prototype shows it and ambiguity 15 with a new landing headline.

**Status: draft for the build team and Erich.** Sprints 1 to 7 (phase 0 and phase 1) are planned story by story. Sprints 8 to 10 (phases 2 and 3) are listed as stories with hours so the totals reconcile, but they are an outline: we re-plan them at the end of sprint 6. Nothing here is built.

## >_ Summary

- **Ten sprints of two weeks each**, starting the day this plan is accepted. At the likely estimate the build ends in sprint 10, about 20 weeks later. The 112 hours of contingency that remain are held outside the sprints as two reserve sprints (11 and 12), so the planning figure ends about week 24.
- **Phase 0 spans sprints 1 and 2 and closes at deployment verification.** Sprint 1 (30 hours) holds the SHA-256 smoke run, the CI gates and the first two skeleton stories. Sprint 2 (77 hours) writes the deployment handoff (SW-015 to SW-019) and the verification checks that go in it (SW-005 to SW-009), next to the back-end, schema and UI stories. Erich's infrastructure agent then deploys from the handoff and runs the checks, early in sprint 3; the phase 0 exit is that deployment verification exit. Phase 1 (MVP on staging) takes sprints 2 to 7. Phase 2 takes sprints 8 and 9. Sprint 10 is launch preparation.
- **The stories add up to 645 likely hours**, the architecture's table: 586 hours of work packages plus 59 hours of coordination (WP18). A further 17 hours of fixes that the architecture absorbed into contingency are shown separately, so the load of the busiest sprints is 81 and 85 hours.
- **Erich is the critical path.** Every pull request waits for his code-owner review (N6: two fixed windows a week). We plan about 10 pull requests a sprint so four windows can clear them.
- **Erich's tasks**, with CEO decisions where marked (DNS records, hostnames, vendor choices, risk acceptances, approvals) are listed by sprint below. Four values are still to come from him: the D46 spend limit, the N1 staging hostname, the N2 Agents hostname and the D33 backup store names. Each is placed at the sprint that needs it and blocks nothing earlier.

## >_ How we plan

**Sprint length: two weeks (ten working days).** One week is too short: a story needs a build, a code review (P09 step 11), testing (step 12) and then Erich's review, and Erich reviews twice a week, so a one-week sprint holds two windows and one miss costs half the sprint. Four weeks hides slipping for too long, and the first sprints hold deployment checks that change the plan. Two weeks gives four review windows and a demo, and it lets us re-plan after each phase 0 and phase 1 surprise.

**Capacity: 85 build-team hours a sprint.** The hour is the architecture's: one hour of build-team effort to produce, test, document and peer-review the work, by an AI agent or a person, excluding Erich's own time. We have no velocity history yet (the knowledge folder for this role holds none), so 85 is a planning figure, not a measurement. We derived it from the review flow rather than from team size: the architecture expects 70 to 90 pull requests over the build, and 645 hours over about 80 pull requests is about 8 hours a story. Four review windows can clear about 10 to 12 such pull requests a sprint, which is about 85 hours. We re-baseline after sprint 2 and again after sprint 4, using hours delivered, and change the plan if the figure moves by more than 15%.

**The calendar.** Sprints run Thursday to Wednesday. Dates below assume sprint 1 starts on Thursday 2026-12-03 and are indicative. Sprints 2 and 3 fall over the holidays (see risk R9).

**Review windows (N6).** Two fixed windows a week, proposed for Tuesday and Friday, 45 to 60 minutes each. Erich confirms the days in sprint 1. A pull request goes to a window only if it reached "ready for owner" at least 24 hours before it, which means the code review (step 11), testing (step 12) and any flagged gates are recorded. The fourth window of each sprint is also the sprint demo (step 15), run by the client success manager with the software engineering lead, and the sprint report (done, risks, debt). The day after it is the retrospective and the next sprint's planning. A story that misses the last cutoff rolls to the next sprint; we don't merge around the window.

**Hours and contingency.** Sprint totals use the architecture's likely hours. Contingency is not scheduled. When a story overruns, the owner role records a contingency draw on its task card (story, hours, reason), and we report draws in each sprint report. Reserve sprints 11 and 12 hold what the draws need. The architecture says the deployment checks and Rust and Authentik being new to DIO are the main reasons to expect draws.

## >_ Roles in this plan

Owner roles are DIO agent roles: platform and DevOps engineer, back-end and API engineer, full-stack developer, data engineer, QA and test automation engineer, senior AI agent engineer, mobile developer, technical writer, UX/UI designer, security and compliance specialist. The software engineering lead sets standards, plans sprints and does the step 11 code review, and the quality reviewer does the final gate. No agent reviews work it wrote or passes its own work.

## >_ Deployment: who does what

**Decision (Erich, 2026-12-02): deployment by his infrastructure agent from a DIO handoff; checks against the actual deployment, site deactivated during repairs** (see the deployment model in [architecture.md](architecture.md)). This plan follows from it:

- **The DIO team never deploys or touches Erich's cluster, VPS or Pangolin.** The platform and DevOps engineer writes the **deployment handoff file**: specs for the namespaces and policy, the database, SOPS, the three Deployments, Authentik and the routes, plus a **verification section** that holds every check with its steps and its pass criterion. The handoff holds public hostnames only; cluster names, addresses, keys and secret values stay with Erich and his agent (R12).
- **Erich gives the handoff to his infrastructure agent**, which deploys it, runs the verification section and returns the results (Erich task E4). DIO reads the results against the section and writes them up in the runbook. A failed check goes back to the handoff as a fix; Erich's agent repairs while the site is deactivated.
- **No lab.** SW-005 to SW-009 are therefore deployment checks, not sprint 1 lab work. The DIO owner role is the platform and DevOps engineer, who writes the checks; Erich's infrastructure agent runs them. SW-015 to SW-019 are handoff-writing stories.
- **How a handoff story is accepted.** Step 11 reviews the handoff text. Step 12 (the QA and test automation engineer) checks that every acceptance statement has a test and a pass criterion in the verification section, so the acceptance can be verified from the handoff alone. The story is finally verified by the result Erich's agent returns at deployment verification. The CI-based items in the definition of done apply to code stories only.
- **The phase 0 exit** becomes the deployment verification exit (Erich task E6), reached early in sprint 3 when the results come back.

## >_ Branching, pull requests and gates

- **`main` is protected.** A reviewed pull request with one approval that includes the code owner (Erich) is required; no direct commits and no force pushes. Auto-merge stays off (D44). Once SW-002 merges, Erich adds `ci-gate` as a required status check; that is a recorded settings change. He also turns on GitHub secret scanning and push protection (E3).
- **Short-lived branches.** One branch per story, named `<type>/<story-id>-<slug>` (for example `feat/SW-011-middleware`), open for no more than two working days, merged by squash. Pull requests are small: aim for under 400 changed lines excluding generated files and fixtures, one story each. A story of more than 12 hours, such as SW-039, goes as two pull requests.
- **Conventional commits.** `feat`, `fix`, `docs`, `test`, `ci`, `chore`, `refactor`; the story ID goes in the pull request title.
- **Pull request template.** The repository's template asks for the task card ID, sources, the QA record and how it was checked. Every pull request fills it in; agent work does not merge without a QA record.
- **Where the P09 gates fall.** Steps 9 to 15 repeat every sprint.

| P09 step | Who | When in the sprint |
| --- | --- | --- |
| 9 Plan the sprint | Software engineering lead | Day 1; the plan is the task cards for that sprint's stories |
| 10 Build with tests as pull requests | Builder roles | Days 1 to 11, one pull request per story |
| 11 Code review, at least one other engineer | Software engineering lead, plus a second engineer role on the same area | On every pull request, before it goes to Erich |
| 12 Automated and exploratory testing against the acceptance criteria | QA and test automation engineer | On every pull request, in the same pass; defects return to step 10 |
| 13 Design QA of built screens | UX/UI designer | Stories with gate 13 in the tables: before the pull request goes to Erich |
| 14 Security review | Security and compliance specialist | Stories with gate 14: before the pull request goes to Erich. Every sprint also gets a sweep of its unflagged stories; every phase exit gets a full review |
| Owner review and merge | Erich, in a window | After steps 11 to 14 pass |
| 15 Sprint demo; feedback becomes change requests through P29 | Client success manager, with the software engineering lead presenting; Erich gives feedback | The fourth window |
| 16 User and admin docs, release notes, runbook draft | Technical writer | Sprint 10 (SW-081); runbook lines accumulate in each story's pull request |
| 17 Assemble and sign the release handoff package | Software engineering lead | Sprint 10 (SW-082); a trial package at the phase 1 exit |
| 18 Final gate | Quality reviewer | Sprint 10, after step 17 |

- **Independent testing.** The QA and test automation engineer owns SW-001, SW-044, SW-053, SW-075 and SW-079 and also does step 12. For those stories the software engineering lead does step 12 instead, and the UX/UI designer does it for the accessibility parts of SW-079. No role passes its own work.
- **Definition of done for a story.**
  1. Acceptance tests listed for the story are written, run in CI and pass; any test from the architecture's testing approach that the story touches is in.
  2. `ci-gate` is green (fmt, clippy, tests, deny, image and workflow lint once they exist); no live service is called in CI.
  3. Steps 11 and 12 (and 13 or 14 where flagged) are recorded as QA records linked from the pull request, with no open blocker or major finding.
  4. No secret, token, personal address or internal hostname is in code, tests, fixtures, commits or logs; configuration names are listed in the configuration contract.
  5. Migrations are expand-then-contract with a rollback note; new endpoints have health, logs and metrics where the architecture asks for them.
  6. Docs a user or operator needs for the story are in the pull request (runbook lines, README status only for what works).
  7. Erich has merged it.
- **Release path.** Builders and the DIO team don't deploy. A merge to `main` builds and attests an image, and the promotion pull request on the private GitOps repository carries only its digest (SW-023, specified in the handoff). Erich merges it and Flux deploys; the setup is his infrastructure agent's work from our handoff. Staging follows P10; production needs Erich's approval.

## >_ Phase gates

| Phase | Sprints | Exit (from the architecture) | Stories that prove it |
| --- | --- | --- | --- |
| 0. Foundations | 1 and 2, closing at deployment verification (early in sprint 3) | SHA-256 smoke run green or the D36 exit rule triggered (sprint 1). Deployment verification exit, from the results Erich's infrastructure agent returns after it deploys our handoff: network policy enforcement proven; login host resolves to its public address; egress IP audit done; forwarded headers, path rules and logout variant tested; admin MFA result known; monitoring and log store confirmed | SW-001; SW-015 to SW-019 (the handoff) and SW-005 to SW-009 (its checks) |
| 1. MVP on staging | 2 to 7 | Sign in, build and re-import a stack, get correct findings and link-only alerts, delete the account, on staging; operator alerts reach Erich and the dead-man's switch works; rollback test and restore drill pass | SW-032 to SW-035, SW-041, SW-048 to SW-060, SW-062, SW-065, SW-066 |
| 2. Complete v1 | 8 and 9 | All v1 scope on staging with the test suite green | SW-070 to SW-079 |
| 3. Launch | 10 | Attorney-reviewed policy and terms; P42 approvals; Erich's production approval; DNS records live | SW-080 to SW-082, then P09 steps 14 and 18 and P10 |

Two phase 1 stories that the exit does not need, SW-061 (export) and SW-063 (About our data), are scheduled in sprint 8 so sprints 6 and 7 stay within capacity. SW-061 exports stacks, items and findings; SW-077 adds sites to the export when they land in sprint 9.

## >_ Hours reconcile with the estimate

All hours are likely hours. WP2 and WP14 are split across phases by us: the architecture gives each package one figure, so we set 10 hours of WP2 and 6 hours of WP14 as phase 0 work (the deployment checks SW-005 to SW-009, written in sprint 2 with the handoff) and the rest as phase 1. WP18 (59 hours of coordination, reviews and rework) is about 10% of the work package hours overall. It is spread as the coordination row below shows: 3 hours in sprint 1 and 6 hours in most other sprints, with the most (8 hours) in sprint 7 for the phase 1 exit review and the trial step 17 package.

| Work package | Table | S1 | S2 | S3 | S4 | S5 | S6 | S7 | S8 | S9 | S10 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| WP0 | 14 | 14 |  |  |  |  |  |  |  |  |  |
| WP1 | 27 | 13 | 14 |  |  |  |  |  |  |  |  |
| WP2 | 33 |  | 19 | 9 |  |  |  | 5 |  |  |  |
| WP3 | 29 |  |  |  | 20 | 9 |  |  |  |  |  |
| WP4 | 32 |  | 9 | 23 |  |  |  |  |  |  |  |
| WP5 | 37 |  | 9 | 14 | 4 | 10 |  |  |  |  |  |
| WP6 | 53 |  |  | 8 | 29 | 16 |  |  |  |  |  |
| WP7 | 60 |  |  |  |  | 18 | 39 | 3 |  |  |  |
| WP8 | 44 |  |  |  |  | 18 | 14 | 12 |  |  |  |
| WP9 | 26 |  |  |  | 8 |  | 8 | 10 |  |  |  |
| WP10 | 24 |  |  |  |  |  |  |  |  | 24 |  |
| WP11 | 19 |  |  |  |  |  |  | 13 | 6 |  |  |
| WP12 | 12 |  |  |  |  |  |  |  |  | 12 |  |
| WP13 | 50 |  |  |  |  |  |  |  | 50 |  |  |
| WP14 | 60 |  | 20 | 14 | 6 |  | 8 | 12 |  |  |  |
| WP15 | 32 |  |  |  |  |  |  |  | 9 | 23 |  |
| WP16 | 20 |  |  |  |  |  |  |  |  |  | 20 |
| WP17 | 14 |  |  |  |  |  |  | 14 |  |  |  |
| **Work package hours** | **586** | **27** | **71** | **68** | **67** | **71** | **69** | **69** | **65** | **59** | **20** |
| WP18 coordination | 59 | 3 | 6 | 6 | 6 | 6 | 6 | 8 | 6 | 6 | 6 |
| **Sprint total** | **645** | **30** | **77** | **74** | **73** | **77** | **75** | **77** | **71** | **65** | **26** |
| Pre-committed contingency draws (not in 645) | 17 |  |  | 1 | 1 | 1 | 6 | 8 |  |  |  |
| **Sprint load with draws** | **662** | **30** | **77** | **75** | **74** | **78** | **81** | **85** | **71** | **65** | **26** |

**Contingency, kept apart.** The architecture's planning figure is 774 hours: 645 likely plus 20%. Of that 129, 17 hours were already used when the architecture absorbed fixes from review loops 2 and 4 without changing the table, leaving 112. We attach those 17 hours to the stories they belong to (our split between WP7 and WP8 is a judgement):

| Pre-committed draw | Hours | Story |
| --- | ---: | --- |
| `security definer` hardening and its tests | 1 | SW-027 (sprint 3) |
| `SessionStore` wrapper | 1 | SW-033 (sprint 4) |
| Audit-record rewrite on deletion | 1 | SW-042 (sprint 5) |
| Item identity per version or tag and its reconciliation | 3 | SW-050 two, SW-055 one (sprint 6) |
| Generation check and per-finding baseline rule | 3 | SW-051 one, SW-052 two (sprint 6) |
| Orphan-check CronJob, role and view (3), and its safeguards and tests (3) | 6 | SW-064 (sprint 7) |
| Encrypted off-site copy | 2 | SW-065 (sprint 7) |
| **Total** | **17** | |

That leaves **112 hours** (17% of the likely total) unscheduled: reserve sprints 11 and 12. Sprints 6 and 7 are the tightest (81 and 85 of 85 hours with the draws). If either overruns, scope moves into the reserve sprints, never a QA gate. We would not drop WP17 first: SW-049 needs the seeded KEV map, and without it the phase 1 exit of "correct findings" is weaker.

## >_ Sprint 1: phase 0, pipeline and skeleton

**Goal.** Prove the pipeline before building on it: the SHA-256 smoke run, the CI gates, and the first two skeleton stories. The identity and cluster checks are not here: with no lab they run against the actual deployment (sprint 2 writes them, deployment verification runs them early in sprint 3).

**Dates (indicative).** Thu 2026-12-03 to Wed 2026-12-16. **Hours.** 27 work package hours plus 3 coordination = 30 of 85. **Stories.** 6.

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-001 | WP0 | SHA-256 smoke run: checkout, push, pull request, Actions, attestation, GHCR push, bot flows. Apply the D36 exit rule | 4 | QA and test automation engineer | D36 smoke run result recorded; workaround estimate in hours | - |
| SW-002 | WP0 | Minimal Cargo workspace, fmt, clippy and test workflows, one `ci-gate` aggregate job | 4 | Platform and DevOps engineer | `ci-gate` fails when any job fails | - |
| SW-003 | WP0 | cargo-deny with the RUSTSEC-2023-0071 exception (review date 2027-03-01); image and workflow lint | 3 | Platform and DevOps engineer | deny gate red on a planted advisory, green with the exception | 14 |
| SW-004 | WP0 | zizmor, CodeQL, full-SHA pinning check (D39) | 3 | Platform and DevOps engineer | unpinned action fails CI | 14 |
| SW-010 | WP1 | Workspace layout, configuration, three roles (`serve`, `worker`, `agents`), `app(state) -> Router` shape with injected clock and base URLs | 6 | Back-end and API engineer | router tests run through `oneshot` | - |
| SW-011 | WP1 | Middleware stack, security headers and CSP, one authorization layer, 404 rule, error pages | 7 | Back-end and API engineer | 404 for an unseen resource is byte-identical to an unknown path; router matrix harness (anonymous, user A, user B, admin) | 14 |

**Dependencies.** SW-001 runs first, on day 1. SW-002 to SW-004 wait for SW-001's result (a red smoke run changes them). SW-010 and SW-011 need the workspace from SW-002. SW-010 and SW-011 moved here from sprint 2 because SW-001 came back green (stay on SHA-256, 0 workaround hours; see the smoke run record in `docs/runbook/`); they were the pull-forward the first draft of this plan held back.

**The D36 exit rule.** If the workarounds SW-001 finds would cost more than about 8 hours in total, work on the pipeline stops and Erich decides on option (c), a SHA-1 repository. SW-002 to SW-004 and everything after wait for his answer. (SW-001's result is in: no workaround was needed.)

**Pull-forward.** Sprint 1 carries 55 hours less than capacity, because the deployment checks left it. If the review windows allow, the back-end and API engineer may start SW-012 to SW-014 (14 hours) in sprint 1; they come out of sprint 2.

**Exit criteria.** The D36 decision recorded; `ci-gate` merged and made required (E3); the app skeleton and middleware (SW-010, SW-011) merged; a go call for sprint 2. The identity and cluster checks are not an exit of this sprint: the phase 0 exit is the deployment verification exit (see Deployment: who does what).

**Erich's review windows.** Four. Expected queue: six pull requests, mostly workflows, scripts and the first Rust code. Window 4 is the demo and the sprint review.

## >_ Sprint 2: deployment handoff, deployment checks, schemas and UI

**Goal.** Write the deployment handoff for Erich's infrastructure agent, with the verification section that holds the phase 0 checks, and build the back-end schemas and the stylesheet. Nothing in this sprint is deployed by DIO.

**Dates (indicative).** Thu 2026-12-17 to Wed 2026-12-30. **Hours.** 71 work package hours plus 6 coordination = 77 of 85. **Stories.** 15.

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-012 | WP1 | Rate-limit key extractor, `/healthz`, `/metrics` on the internal port | 5 | Back-end and API engineer | key extractor unit tests for forwarded headers | - |
| SW-013 | WP1 | `migrate` subcommand with `set_ignore_missing(true)`, `/readyz` schema-at-least check, `#[sqlx::test]` harness | 5 | Back-end and API engineer | readiness fails on an older schema, passes on a newer one | - |
| SW-014 | WP1 | Structured JSON logs with no tokens, cookies, addresses or paste content | 4 | Back-end and API engineer | no raw paste text in logs | 14 |
| SW-015 | WP14 | Deployment handoff section: `stackwatch` and `stackwatch-identity` namespaces, restricted Pod Security, default-deny, ingress rules | 5 | Platform and DevOps engineer | The handoff specifies default-deny ingress and egress per namespace, restricted Pod Security, and each allowed flow; its verification section gives the enforcement test (SW-008) repeated on the real policies, with the expected refusal as the pass criterion. Verified by Erich's agent's results at deployment verification | 14 |
| SW-016 | WP14 | Deployment handoff section: app database (CloudNativePG, one instance), role secrets by name, dedicated Newt connector and the web route | 4 | Platform and DevOps engineer | The handoff specifies one role secret per database role and the network rule that admits only the app pods, with a test and pass criterion for each: the database accepts only its own role secrets; a pod outside the namespace cannot reach it. Verified by Erich's agent's results at deployment verification | - |
| SW-017 | WP14 | Deployment handoff section: SOPS with one age key per namespace; private GitOps repository skeleton | 3 | Platform and DevOps engineer | The handoff specifies where each key is created (by Erich's agent; no key or secret value passes to DIO), the repository layout and the test that secrets decrypt in cluster only, with its pass criterion. Verified by Erich's agent's results at deployment verification | 14 |
| SW-018 | WP14 | Deployment handoff section: three Deployment specs with probes, resources and ports | 2 | Platform and DevOps engineer | The handoff states non-root, read-only root and no service-account token for each Deployment and gives the in-cluster test and pass criterion. Verified by Erich's agent's results at deployment verification, once the image path exists (the in-cluster proof with SW-022 and SW-023, sprint 3) | - |
| SW-019 | WP2 | Deployment handoff section: Authentik deploy in its own namespace with its own database, secret key (by name) and blueprint skeleton | 9 | Platform and DevOps engineer | The handoff specifies the instance, its database, the blueprints and that the admin interface is not on the public path, with the health check and the path test and their pass criteria. Verified by Erich's agent's results at deployment verification. Needs Erich to confirm where Authentik runs (architecture open question) before the section is written | 14 |
| SW-005 | WP2 | Deployment check, in the handoff's verification section: Pangolin forwarded headers and path normalisation on the actual Authentik deployment | 4 | Platform and DevOps engineer (writes the checks; Erich's infrastructure agent runs them) | The check has its steps and pass criterion in the handoff; result returned by Erich's agent at deployment verification and written up in the runbook (forwarded headers, path rules) | - |
| SW-006 | WP2 | Deployment check: admin MFA (group-scoped WebAuthn, claim checks) and logout with `client_id` | 3 | Platform and DevOps engineer (writes the checks; Erich's infrastructure agent runs them) | Steps and pass criterion in the handoff; admin MFA result and logout variant returned by Erich's agent. If MFA is not assured, Erich decides the D4 fallback | 14 |
| SW-007 | WP2 | Deployment check: orphan-check token scope, generated usernames, no upstream email stored, which API field carries `sub` | 3 | Platform and DevOps engineer (writes the checks; Erich's infrastructure agent runs them) | Steps and pass criterion in the handoff; result in the runbook. N3 is decided (a); Erich re-decides only if the result shows the token can't be scoped | 14 |
| SW-008 | WP14 | Deployment check: prerequisites inventory (operator, cert-manager, Prometheus, Alertmanager, log store), run first before anything is deployed; then cluster policy enforcement in a scratch namespace the agent creates and removes, and Newt labels | 3 | Platform and DevOps engineer (writes the checks; Erich's infrastructure agent runs them) | Steps and pass criterion in the handoff; inventory, enforcement result and monitoring and log store confirmation returned by Erich's agent | - |
| SW-009 | WP14 | Deployment check: login host resolves to its public address from pods; address pinned; egress IP audit written up | 3 | Platform and DevOps engineer (writes the checks; Erich's infrastructure agent runs them) | Steps and pass criterion in the handoff; the pinned address and the egress IP audit returned by Erich's agent and written up (input to E15) | 14 |
| SW-020 | WP5 | Schemas (`app`, `catalog`, `ops`, `sessions`, `agents`), roles, `TEMP` revoked, migration baseline | 9 | Back-end and API engineer | no application role can create a temporary table | 14 |
| SW-021 | WP4 | Stylesheet additions, fonts, base layout, navigation (no Dautel mark) | 9 | Full-stack developer | fonts load from the app; no third-party request | 13 |

**Dependencies.** Sprint 1's exit. SW-016 needs SW-015; SW-019 needs SW-015, the login host route and Erich's confirmation of where Authentik runs. SW-005 to SW-009 are written into the handoff's verification section alongside SW-015 to SW-019 and run after the handoff is delivered, not in this sprint. They need the DNS record for the login host (E1) and Erich's infrastructure agent (E4). SW-013 and SW-020 need a database: use CI's service container (nothing in this sprint depends on a live cluster). SW-008's prerequisites inventory runs before anything else is deployed; if the cluster lacks the operator, cert-manager, Prometheus with Alertmanager or a log store, WP14 grows by 8 to 16 hours (operator) or 12 to 24 hours (monitoring and logs) and we replan sprint 3 on its day 1.

**Exit criteria.** The deployment handoff is delivered to Erich (E4): namespaces and policy, database, SOPS and GitOps skeleton, Deployment specs and the Authentik section, each with its test and pass criterion, and the verification section holds SW-005 to SW-009; it has passed steps 11, 12 and 14 as a document. In code: SW-012 to SW-014 and SW-020 merged against a database in CI, and the stylesheet and layout render in Mocha. The identity instance being up, default-deny holding and the Deployment settings in the cluster are **not** sprint 2 exits: they are proved by Erich's infrastructure agent's results at deployment verification in sprint 3.

**Review windows.** Four, with the holiday risk (R9). Window 4 is the handoff delivery.

## >_ Sprint 3: release path, sign-in sources, tenancy and UI

**Deployment verification.** Early in this sprint Erich's infrastructure agent deploys the handoff and runs its verification section (E4). Erich reviews the results as the phase 0 exit (E6), and we write them up in the runbook; no sprint 3 hours are added for the run, which is Erich's agent's work. A failed check returns to the handoff as a fix; the site stays deactivated while his agent repairs. SW-024 and SW-025 wait for this result.

**Goal.** A release path from merge to digest to promotion pull request; the three sign-in sources working; forced row-level security and its functions; the UI components.

**Dates (indicative).** Thu 2026-12-31 to Wed 2027-01-13. **Hours.** 68 work package hours plus 6 coordination = 74 of 85; 75 with the pre-committed draw. **Stories.** 10.

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-022 | WP14 | Dockerfile (Alpine Rust builder, static-binary check, distroless runtime by digest), release workflow, SBOM, scan, attestation | 7 | Platform and DevOps engineer | image identified by digest; static-binary check passes | 14 |
| SW-023 | WP14 | Promotion through a GitHub App on the GitOps repository; migrate Job per digest; Flux migrations Kustomization before the app | 7 | Platform and DevOps engineer | a promotion pull request carries only the digest; in-cluster proof (SW-018), run by Erich's agent at deployment verification: the three roles start in the cluster from that one image, non-root, read-only root, no service-account token | 14 |
| SW-024 | WP2 | Google, GitHub and Microsoft Entra ID sources, enrollment, brand | 5 | Platform and DevOps engineer | sign-in works for each source; upstream email discarded | 14 |
| SW-025 | WP2 | Path blocks on the login host, unenrollment flow, separate admin route | 4 | Platform and DevOps engineer | admin and API paths blocked, including normalisation variants | 14 |
| SW-026 | WP5 | Forced RLS, `app.user_id`, repository functions that require a `TeamId` | 7 | Back-end and API engineer | RLS denies when `app.user_id` is unset; cross-user test for every `app` table | 14 |
| SW-027 | WP5 | Named `security definer` functions with pinned `search_path` and tests | 7 | Back-end and API engineer | a shadowing temporary table changes no function result; `PUBLIC` cannot execute them | 14 |
| SW-028 | WP4 | Theme switch (Mocha, Latte, match my device), Latte `--on-accent`, `--caution` token | 6 | Full-stack developer | axe scan in both themes; token-contrast unit test | 13 |
| SW-029 | WP4 | Components and the landing page, with the headline "Get notified on all your vulnerabilities in real time from one place." (Erich, 2026-12-03) | 11 | Full-stack developer | keyboard path and visible focus on every component | 13 |
| SW-030 | WP4 | htmx 2.0.11 vendored with the agreed config, focus script | 6 | Full-stack developer | htmx history cache off; `allowEval` and `allowScriptTags` off; focus moves after a swap | 13 |
| SW-031 | WP6 | Scheduler with advisory locks, `job_run`, shared HTTP client, last-good snapshot framework | 8 | Data engineer | a failed fetch never closes a finding or produces a clean state | - |

**Dependencies.** SW-022 needs SW-002 to SW-004; SW-023 needs the GitHub App (E10); SW-024 needs the three provider registrations (E9) and the deployment verification result for SW-005 to SW-007 (E6); SW-025 needs the same result; SW-026 and SW-027 need SW-020; SW-031 needs SW-020.

**Exit criteria.** An image built by CI is identified by digest and promoted by pull request to the GitOps repository; the three roles start in the cluster from that image, non-root, with a read-only root and no service-account token (the proof SW-018 leaves for this sprint, from Erich's agent's results); the identity instance signs a test user in from each source; tenant isolation tests pass for every `app` table; the UI components exist in both themes.

## >_ Sprint 4: sign-in, staging and first ingests

**Goal.** Sign-in and sign-out on staging, the first three source ingests, the mail interface, and the staging environment.

**Dates (indicative).** Thu 2027-01-14 to Wed 2027-01-27. **Hours.** 67 work package hours plus 6 coordination = 73 of 85; 74 with the pre-committed draw. **Stories.** 9.

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-032 | WP3 | OIDC client (`openidconnect`, no default features), PKCE, state, nonce, callback | 8 | Back-end and API engineer | forged callback, replayed state and wrong nonce rejected; RS256 only | 14 |
| SW-033 | WP3 | Sessions, `SessionStore` wrapper that keeps `session_owner` in step, store ID lifecycle check | 8 | Back-end and API engineer | session ID cycled at sign-in and step-up | 14 |
| SW-034 | WP3 | Logout `200` page with `Clear-Site-Data: "cache", "storage"`, then the end-session URL with `client_id` | 4 | Back-end and API engineer | header present and no `"cookies"` | 14 |
| SW-035 | WP14 | Staging namespace, its database and routes behind Pangolin login | 6 | Platform and DevOps engineer | staging sign-in works for the admin and the tester group | 14 |
| SW-036 | WP6 | CISA KEV ingest with validation and fixtures | 8 | Data engineer | a snapshot 10% smaller than the last good one is refused; a removed ID raises an alert and closes nothing | - |
| SW-037 | WP6 | endoflife.date ingest with the vendored OpenAPI file | 7 | Data engineer | conditional fetch; same-host redirects only | - |
| SW-038 | WP9 | Notification preferences, outbox, `Mailer` interface over `lettre` | 8 | Back-end and API engineer | outbox is unique per alert, recipient and channel | - |
| SW-039 | WP6 | OSV bootstrap: stream `all.zip` to scratch, per-record upsert, `vuln_group` by union-find | 14 | Data engineer | bulk-data size and runtime measured before sizing; two PRs | - |
| SW-040 | WP5 | 5,000-item performance check on the RLS helper functions | 4 | Back-end and API engineer | findings page within target at 5,000 items, else the `team_id` copy fallback | - |

**Dependencies.** SW-032 to SW-034 need SW-024 and the sessions schema from SW-020. SW-035 needs the staging hostname (E13) and the risk acceptance (E15).

**Exit criteria.** A user signs in and out on staging through the dedicated identity instance; KEV, endoflife.date and an OSV bootstrap run on staging data and the OSV size is measured; the performance check passes or the fallback is chosen.

## >_ Sprint 5: teams, incremental sync, evaluators and parsers

**Goal.** Teams and invites, email verification, incremental sync, the evaluators and the first parsers.

**Dates (indicative).** Thu 2027-01-28 to Wed 2027-02-10. **Hours.** 71 work package hours plus 6 coordination = 77 of 85; 78 with the pre-committed draw. **Stories.** 8.

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-041 | WP3 | App-side email verification, idle and absolute timeouts, step-up | 9 | Back-end and API engineer | unverified accounts limited to one stack and 50 items, no alerts | 14 |
| SW-042 | WP5 | Teams, invites, roles UI, audit events, deletion rewrite of the audit record, isolation tests | 10 | Back-end and API engineer | no copy of the user ID in `audit_event` after deletion; invite single-use and hashed | 14 |
| SW-043 | WP6 | OSV incremental sync with the 2-hour overlap, and the weekly reconcile | 9 | Data engineer | watermark moves only after a clean run | - |
| SW-044 | WP6 | Daily drift workflow (non-blocking, opens an issue) | 7 | QA and test automation engineer | a changed source field opens an issue and fails no build | - |
| SW-045 | WP7 | Version evaluators: `semver`, `pep440_rs`, Go normalisation | 10 | Back-end and API engineer | property tests for version ordering | - |
| SW-046 | WP7 | OSV range evaluation and malicious-package (`MAL-`) matching | 8 | Back-end and API engineer | `cannot_evaluate` never reads as clean | - |
| SW-047 | WP8 | Catalog search and add by search | 8 | Full-stack developer | search by name and identifier | 13 |
| SW-048 | WP8 | `package.json` and `package-lock.json` (v1 to 3) parsers with budgets | 10 | Back-end and API engineer | nested duplicate gives two items; no raw paste text in logs; budgets reject bombs | 14 |

**Dependencies.** SW-041 needs the `Mailer` (SW-038); SW-042 needs SW-026 and SW-029; SW-046 needs SW-039 and SW-045; SW-048 needs SW-047.

**Exit criteria.** Email verification works on staging; teams and invites work with their isolation tests; incremental OSV sync with overlap and the weekly reconcile run; the first parsers read `package.json` and lockfiles within their budgets.

## >_ Sprint 6: matching, import and alerting

**Goal.** Matching, findings and the import flow, link-only alerts, and operator alerting.

**Dates (indicative).** Thu 2027-02-11 to Wed 2027-02-24. **Hours.** 69 work package hours plus 6 coordination = 75 of 85; 81 with the pre-committed draws. **Stories.** 8.

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-049 | WP7 | KEV join through aliases, product-level KEV through the curated map, end-of-life cycles | 10 | Data engineer | vendor and product must both agree; a name-only guess creates no finding | - |
| SW-050 | WP7 | Findings, dedupe, item identity per version or tag, lifecycle, `package_key` | 12 | Back-end and API engineer | removing a nested copy marks only that item removed | - |
| SW-051 | WP7 | Keyed match queue, generation check, serial consumer | 8 | Back-end and API engineer | a change enqueued during an evaluation is evaluated again | - |
| SW-052 | WP7 | Baseline rules, evaluator version, 10-minute summary job | 9 | Back-end and API engineer | first import, bootstrap advisory and evaluator change each send one summary and no per-finding email | - |
| SW-054 | WP8 | `docker-compose.yml` parser (`services.*.image` only) | 5 | Back-end and API engineer | two tags of one image give two items; property tests for the image-reference grammar; no interpolation beyond literal defaults | 14 |
| SW-055 | WP8 | Import preview and per-group reconciliation | 9 | Full-stack developer | re-import keeps item IDs and acknowledgements on a pure version change | 13 |
| SW-056 | WP9 | Link-only email templates, digest at 13:00 UTC, daily cap | 8 | Back-end and API engineer | alert emails contain no item names; never an all-clear email | 14 |
| SW-057 | WP14 | Operator alerting launch gate: rules, routing to Erich, dead-man's switch, outside uptime probe, log store | 8 | Platform and DevOps engineer | phase 1 exit: operator alerts reach Erich and the dead-man's switch works | 14 |

**Dependencies.** SW-049 needs SW-036, SW-037 and SW-046; SW-050 to SW-052 need SW-045 and SW-046; SW-055 needs SW-048, SW-050 and SW-054; SW-056 needs SW-038; SW-057 needs the heartbeat service and alert channel (E8).

**Exit criteria.** A stack imports and re-imports with the right reconciliation; findings are created and deduplicated; a first import gives one summary and no per-finding mail; the operator alerts reach Erich and the dead-man's switch works (a phase 1 exit item, proved here and re-proved in sprint 7).

## >_ Sprint 7: findings screens, deletion, backups and phase 1 exit

**Goal.** Findings screens, deletion, backups, the rollback test and the phase 1 exit on staging.

**Dates (indicative).** Thu 2027-02-25 to Wed 2027-03-10. **Hours.** 69 work package hours plus 8 coordination = 77 of 85; 85 with the pre-committed draws. **Stories.** 11.

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-053 | WP7 | OSV oracle in the daily workflow | 3 | QA and test automation engineer | a disagreement opens an issue | - |
| SW-058 | WP8 | Findings list and detail, acknowledge with a note, source and license on every advisory | 12 | Full-stack developer | acknowledgement stays while the finding applies | 13 |
| SW-059 | WP9 | Alert summaries, `dedupe_key` alerts, first-import and re-evaluation tests | 6 | Back-end and API engineer | an item added by hand alerts; an incremental advisory alerts; an advisory stored after a re-evaluation started alerts | - |
| SW-060 | WP9 | Mail provider integration, SPF, DKIM, DMARC, delivery test on staging | 4 | Platform and DevOps engineer | test alert reaches a real inbox with link-only content | 14 |
| SW-062 | WP11 | Account deletion, sign out everywhere, unenrollment hand-off | 6 | Back-end and API engineer | deletion ends every session through `session_owner`, including after a `cycle_id`; the deletion response carries `Clear-Site-Data: "cache", "storage"` and no `"cookies"` | 14 |
| SW-064 | WP11 | Orphan-check CronJob: breaker, dry runs, role and view, runbook entry | 7 | Back-end and API engineer | every orphan-check safeguard in the architecture's test list; staging overlay renders no CronJob or token Secret | 14 |
| SW-065 | WP14 | Primary backup store, encrypted off-site copy, restore drill | 8 | Platform and DevOps engineer | phase 1 exit: restore drill passes; off-site credential cannot delete or overwrite | 14 |
| SW-066 | WP14 | Rollback test, runbook, agents host route | 4 | Platform and DevOps engineer | phase 1 exit: deploy N+1, revert to N, smoke journeys pass | - |
| SW-067 | WP2 | Agents OIDC client, Authentik backups and restore | 5 | Platform and DevOps engineer | restore of Authentik `/data` proven in the drill | 14 |
| SW-068 | WP17 | Seed the curated KEV vendor and product map | 8 | Data engineer | every seed row reviewed; generic names flagged | - |
| SW-069 | WP17 | Review generic names; document the review process | 6 | Data engineer | review process written and used once | - |

**Dependencies.** SW-058 needs SW-050 and SW-055; SW-060 needs the provider account (E7), its P42 approval and the DNS records (E20); SW-064 needs the SW-007 result (E18 only if the token can't be scoped); SW-065 needs the store names (E16); SW-066 needs the Agents hostname (E21).

**Exit criteria.** The phase 1 exit in the table above, on staging, with a trial release handoff package assembled from the sprint's output, a full security review of phase 1 (P09 step 14) and a re-plan of phases 2 and 3 using measured velocity.

## >_ Sprints 8 to 10: outline

These sprints are broken into stories now so the hours reconcile; we re-plan them at the end of sprint 6 and again at the phase 1 exit.

### Sprint 8: Agents page and the end-to-end harness

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-061 | WP11 | Account data export (JSON) | 4 | Back-end and API engineer | export holds stacks, items, findings and sites in teams you belong to (UX ambiguity 6, decided as prototyped); sites are added by SW-077 in sprint 9 | 14 |
| SW-063 | WP11 | "About our data" page | 2 | Full-stack developer | source and license shown per advisory | 13 |
| SW-070 | WP13 | Definitions loader, own role and schema, admin gate | 10 | Senior AI agent engineer | `/agents` answers non-admins with 404 | 14 |
| SW-071 | WP13 | Claude client over plain HTTP, SSE relay, allow-listed model IDs | 12 | Senior AI agent engineer | unknown model ID refused | 14 |
| SW-072 | WP13 | Chat screens | 10 | Full-stack developer | SSE excluded from compression | 13 |
| SW-073 | WP13 | `propose_change`, path allow-list, proposal review (no Approve) | 10 | Senior AI agent engineer | agents path allow-list rejects `.github/**` and traversal | 14 |
| SW-074 | WP13 | Audit, daily budget, kill switch, prompt-injection evaluation set | 8 | Senior AI agent engineer | evaluation set passes before release | 14 |
| SW-075 | WP15 | Playwright harness with the navikt mock OIDC server | 9 | QA and test automation engineer | journeys run against the release binary; the `e2e-a11y` job is added to `ci-gate` (D38) | - |

Depends on the phase 1 exit, the Agents hostname (E21), the dedicated workspace and the D46 spend limit (E22). Exit: the Agents page works on staging with chat, proposals and their review, no Approve, and the prompt-injection evaluation set passes.

### Sprint 9: sites, PWA, end-to-end and accessibility

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-076 | WP10 | Hostname validation, fixed DoT or DoH resolver, DNS TXT verification | 12 | Back-end and API engineer | one error message for every failure | 14 |
| SW-077 | WP10 | Observatory client, scans, grades, and sites added to the account export | 12 | Back-end and API engineer | one scan per host per 60 seconds, one at a time | - |
| SW-078 | WP12 | Manifest, thin service worker, offline page, logout purge, installed sign-in check | 12 | Mobile developer | after logout: no registration, no caches, empty `localStorage` | 13 |
| SW-079 | WP15 | Journeys, axe in all themes, keyboard paths, manual pass | 23 | QA and test automation engineer | staging exit: suite green | 13 |

Depends on SW-075, the P42 approvals for MDN and the fixed DNS resolver, and real iOS and Android devices for SW-078. The risk about a Rust DNS-over-TLS or DNS-over-HTTPS crate sits in SW-076: if none fits, site grading waits rather than use the cluster resolver. Exit: all v1 scope on staging with the test suite green, the manual passes done (screen reader on three flows, 200% zoom, Latte in bright light, installed-PWA sign-in on iOS and Android, logout check in three browsers) and the staging exit (rollback test and restore drill) repeated on the final build.

### Sprint 10: launch preparation

| ID | WP | Story | h | Owner role | Acceptance tests it covers | Gates |
| --- | --- | --- | ---: | --- | --- | --- |
| SW-080 | WP16 | Fixes from the security review | 12 | Back-end and API engineer | no open blocker or major finding | 14 |
| SW-081 | WP16 | User and admin docs, README, release notes and runbook draft (P09 step 16) | 5 | Technical writer | docs match the built screens; runbook covers start, stop, common failures, rollback | - |
| SW-082 | WP16 | Assemble and sign the release handoff package (P09 step 17) | 3 | Software engineering lead | package complete per the release handoff list | - |

The sprint's build hours are low on purpose: launch is gated by work outside the build team. The full security review (step 14), the final gate (step 18) and the phase exit reviews can exceed the coordination hours of their sprints. Sprints 1 and 10 have spare capacity for that; any excess is recorded as a contingency draw. For the same reason sprint 7 gets the most WP18 hours (8), and sprint 10 gets 6, far more than its 20 build hours alone would give it. Attorney-reviewed privacy policy, terms and data licenses; the P42 approvals; the release handoff package (step 17) and the quality reviewer's final gate (step 18); then P10 (the platform and DevOps engineer owns the release package; Erich's infrastructure agent deploys), ending in Erich's production approval and live DNS. We ask the CEO to open the attorney task cards in sprint 6, because legal review is likely to take longer than one sprint.

## >_ Erich's tasks by sprint

These are Erich's tasks, and CEO decisions where marked **CEO part**: DNS records, hostnames, vendor and account choices, risk acceptances, repository settings and approvals. The platform and DevOps engineer prepares the exact record values or settings for each, and credentials reach the cluster through the SOPS process, never through chat, issues or pull requests. **Review windows:** two a week, every sprint, as above.

| # | Sprint | Needed by | Task | Unblocks |
| --- | --- | --- | --- | --- |
| E1 | 2 | Sprint 2, day 8 | Create the DNS record for `login.stackwatch.dautel.io` (D8 is approved), so it resolves when his agent deploys | SW-005, SW-009 at deployment verification, then the identity instance |
| E2 | 1 | Day 3 | Confirm the two weekly review windows (N6) | Every pull request |
| E3 | 1 | After SW-002 merges | Add `ci-gate` as a required status check on `main`; enable the code scanning, GitHub secret scanning and push protection settings. Recorded settings changes | Merge flow from sprint 2 |
| E4 | 2 | Sprint 2, window 4 (when the handoff is ready) | Erich gives the deployment handoff to his infrastructure agent, which deploys and runs the verification section with the site deactivated while repairs are made, and returns the results (pass or fail per check, with the evidence) to the DIO team. DIO needs no access to his cluster, VPS or Pangolin. Erich also confirms where Authentik runs before SW-019 is written | Deployment verification exit (phase 0 exit); SW-005 to SW-009; sprint 3 identity stories |
| E5 | 1 | Only if SW-001 trips the exit rule | Decide D36 option (c), a SHA-1 repository | Everything after SW-001 |
| E6 | 3 | Sprint 3, first window after the results return | Deployment verification exit review (the phase 0 exit): read the results, decide go or replan, decide the D4 fallback if admin MFA is not assured | SW-024, SW-025 and the rest of sprint 3 |
| E7 | 2 | Sprint 3, day 1 | Choose the mail provider (D26) and open its account; a privacy item that goes through P42 | SW-060 in sprint 7 |
| E8 | 2 | Sprint 4, day 1 | Choose the heartbeat and uptime service and the channel where operator alerts reach him | SW-057 |
| E9 | 3 | Sprint 3, day 6 | Register sign-in applications with Google, GitHub and Microsoft Entra ID using the login host's callback address | SW-024 |
| E10 | 3 | Sprint 3, day 6 | Create the GitHub App for promotion on the GitOps repository only (D34) and install it | SW-023 |
| E11 | 3 | After first image push | Make the GHCR package public (D35) | SW-022 |
| E12 | 3 | Sprint 4, day 1 | P42 decisions for the vendors whose data flows start in phase 1: the mail provider, the heartbeat and uptime service, and the log store, where they are third parties. **CEO part:** under P42 step 5, free tools that touch no client data. **Erich part:** paid tools, tools that touch client data, and the mail provider as a privacy item | Staging |
| E13 | 3 | Sprint 4, day 1 | **Name the staging hostname (N1)** and create its DNS record | SW-035 |
| E14 | 3 | Sprint 4, day 1 | Decide the retention periods (Erich, as a privacy matter). **Settled:** backups keep deleted data 30 days (D33); the audit record after deletion is kept 13 months (N4). **Open, with the architecture's proposal:** security logs 30 days; logs and alert history (resolved findings, alerts and notifications) 13 months; `source_run` 90 days; removed items 13 months; expired sessions purged daily. The catalog keeps current state only (no period) | Log store and worker clean-up configuration |
| E15 | 4 | Sprint 4, day 8 | Sign the written acceptance of the residual egress risk (N7), using the egress IP audit from SW-009 | Staging go-live |
| E16 | 5 | End of sprint 5 | **Name the primary backup store and the off-site provider (D33)** | SW-065 |
| E17 | 6 | Sprint 6, day 1 | P42 decisions. **Erich part:** the off-site store (once named, a privacy item) and the Anthropic workspace (paid). **CEO part:** MDN and the fixed DNS resolver, if free and touching no client data under P42 step 5; otherwise Erich | Sprints 7 to 9 |
| E18 | 6 | Sprint 7, day 1 | Only if SW-007 shows the orphan-check token can't be scoped to `stackwatch/` External users: re-decide N3 (it is decided as option (a)) | SW-064 |
| E19 | 6 | Sprint 7, day 1 | Re-decide the RUSTSEC-2023-0071 exception (D18), whose review date is 2027-03-01 and falls in sprint 7 | `deny.toml` |
| E20 | 6 | Sprint 7, day 1 | Create the SPF, DKIM and DMARC DNS records for the sender domain | SW-060 |
| E21 | 6 | Sprint 7, day 1 | **Name the Agents hostname (N2)** and create its DNS record | SW-066, sprint 8 |
| E22 | 7 | Sprint 8, day 1 | **Set the monthly spend limit (D46)**, create the dedicated Anthropic workspace and hand the key over through SOPS | SW-071 |
| E23 | 7 | Window 4 | Phase 1 exit review: see an operator alert arrive, confirm the dead-man's switch, review the rollback and restore results | Phase 2 |
| E24 | 9 | Sprint 9, week 1 | Test the installed app on a real iPhone and Android phone, or name a tester | SW-078 |
| E25 | 7 | Sprint 7, day 1 | Decide the legal operator and the minimum age (13 or 18) with the attorney's advice (privacy decisions); a minimum age may need a control at sign-up | Policy and terms |
| E26 | 10 | After step 18 | Production approval under P10; create the production DNS records for `stackwatch.dautel.io` | Launch |

Names and numbers marked in bold are the four values still to be supplied by Erich.

## >_ Risks for the first two sprints

| # | Risk | Effect | Mitigation | Owner role |
| --- | --- | --- | --- | --- |
| R1 | The SHA-256 smoke run finds a broken step in CI or a bot | Pipeline gaps; sprint 1 pipeline stories stall | Run it first; the D36 exit rule (about 8 hours) sends the decision to Erich | QA and test automation engineer |
| R2 | A deployment check fails (admin MFA, token scope, path normalisation, usernames) | Approve stays out, N3 changes, or the identity design needs rework | Results come back at deployment verification (early in sprint 3) and are written up then; each failure has a fallback already in the architecture (D4 fallback that Erich decides, N3 option choice); replan on sprint 3 day 1, with SW-024 and SW-025 waiting for the result | Platform and DevOps engineer |
| R3 | The cluster lacks the CloudNativePG operator, cert-manager, monitoring or a log store | WP14 grows by 8 to 16 hours (operator) or 12 to 24 hours (monitoring and logs) | The prerequisites inventory in the handoff (SW-008) is the first thing Erich's agent runs, before any deployment; the draw comes from contingency | Platform and DevOps engineer |
| R4 | Network policy enforcement is not what we assume | Default-deny gives false comfort | Enforcement test (SW-008) run by Erich's agent at deployment verification, repeated on the real policies (SW-015) | Platform and DevOps engineer |
| R5 | The egress IP audit finds services that trust the home address | Compromised pod could reach them | Remove entries or give StackWatch its own egress; the result goes into E15 | Platform and DevOps engineer; Erich (accept) |
| R6 | A DNS record or hostname arrives late | Deployment checks, login host and staging wait | E1 in sprint 2, E13 in sprint 3; the plan shows each at the sprint that needs it | Software engineering lead; Erich |
| R7 | Review windows slip or queues grow | Stories sit; pull requests age past two days | Two windows a week, small pull requests, a 24-hour cutoff; if the queue holds up the build for more than a week, raise N6 again | Software engineering lead; Erich |
| R8 | Rust and Authentik are new to DIO | Slower reviews, more rework in sprints 2 and 3 | Strict CI gates from sprint 1; second-engineer review on the first Rust stories; contingency draws reported each sprint | Software engineering lead |
| R9 | Sprints 2 and 3 run over the holidays | Fewer review windows; reduced availability | Erich names the windows he can keep by day 3 of sprint 1; stories that miss a window roll over, and sprint 4 is the first to be replanned | Software engineering lead; Erich |
| R10 | Sprint 2 runs five workstreams at once (skeleton, namespaces, identity, schemas, UI) | One role is overloaded; integration surprises | The DevOps stories are 39 hours (the handoff sections 23 and the checks 16) and the back-end stories 23; WP4 is independent of the rest; sprint 2 has a mid-sprint check at window 2 | Software engineering lead |
| R11 | Reviews in WP18 are too thin for steps 11 to 14 | Gate steps get squeezed, QA loops lengthen | 59 hours is about 10% of the work; we track review hours and report them; extra review time comes out of contingency | Software engineering lead |
| R12 | Secrets or internal names leak into a public repository | Security and privacy incident | Public hostnames only (`stackwatch.dautel.io`, `login.stackwatch.dautel.io`); GitHub secret scanning and push protection (E3); cluster names, addresses and unnamed hostnames only in the private GitOps repository | Security and compliance specialist |
| R13 | Erich's infrastructure agent is the only one who can run the checks and repair a failure, and DIO can't see the cluster | Deployment verification slips, results are ambiguous, or the identity stories wait | Each check has steps, expected output and a pass criterion in the handoff so a result reads pass or fail; E4 is placed at the handoff's delivery; sprint 3 is replanned at day 1 on the result; Erich names a date for the results with E4 | Platform and DevOps engineer; Erich |

## >_ Approve and D41 follow-up

Erich decided D41 as option (b): an agent change rides an automated promotion when CI passes. It applies **only after v1**. Approve is not built in v1 (no GitHub App, no key, no Approve button), so this plan does not change. Before any Approve work starts, we owe the following; none of it is scheduled, and none costs hours in this plan.

1. **Update the architecture.** The "Approve-to-production path (D41)" section, the D41 row in the decisions table, the deferred-items row for Approve, and the statements in the hosting and agent notes that describe two human merges all still describe option (a).
2. **Update the DIO operating manual through P45.** The decision rights give final deployments to customers to Erich; option (b) removes his separate approval for agent changes. The manual's decision rights and P10 must say that this is a standing approval he has given, what it covers, and what stops it.
3. **Settle the scope of (b).** We read it as agent changes only, so human-authored changes still go through two merges. Erich or the architect should confirm.
4. **The other gates still stand.** D4 (admin MFA, verified at deployment; fallback as Erich decides), D45 (the GitHub App) and a security review of the automated path.

Owners: the software solutions architect for item 1, the continuous improvement coordinator for item 2 (P45), the CTO and principal architect for item 4's review, and Erich for item 3. This is recorded as follow-up F1; it opens as a story only when Erich asks for Approve.

## >_ Open items from planning

- **Item edit and remove, and stack rename and delete, have no story.** [ux-flows.md](ux-flows.md) ambiguities 9 and 17 say neither is specified and neither is fully drawn, and the WP8 estimate does not name them. They touch the audit events in SW-042 and the removed state in SW-050, so the architect settles the behaviour and hours before sprint 5 starts, not only before SW-058. Until then they are unplanned and any hours come from contingency.
- **Invite lifetime has no number** (ambiguity 5; the prototype shows seven days). The architect sets it before SW-042 (sprint 5).
- **Other ambiguities in ux-flows.md** keep the prototype's settlement unless their decider changes it. Deciders: the architect for 1, 2, 4, 5, 7, 8, 9, 12, 14, 16 and 17; the architect and the CEO for 3; the attorney for the privacy and terms pages in 10 (the architect for its screens); Erich for 11, which is the Agents hostname (E21); the UX/UI designer for 13. Erich decided 6 as the prototype shows it ("stacks, items, findings and sites in teams you belong to") and 15 with the landing headline "Get notified on all your vulnerabilities in real time from one place." (Erich, 2026-12-03) (in SW-029).
- **P42 timing.** The architecture says vendor approvals are needed "before staging". We schedule the phase 1 vendors at sprint 4, day 1 (E12) and the rest at sprint 6 (E17), each before its first data flow. Whether "before staging" means every vendor before the staging environment exists is the CTO's reading to confirm; if it does, E12 and E17 move to sprint 3.
- **Capacity of 85 hours a sprint is unmeasured.** See How we plan.
- **WP18 carries every review step** (11 to 14 and 18) and the rework, but the estimate does not say how it divides. We gave sprint 7 the most (8 h) and sprint 10 more than its build hours would give it (6 h), and we track it.
- **Assumptions.** The architecture's estimate assumes the cluster already runs Flux, Pangolin with Newt, the CloudNativePG operator, cert-manager, Prometheus with Alertmanager and a log store; the prerequisites inventory in the handoff (SW-008) has Erich's infrastructure agent confirm it before anything is deployed. The architecture does not say that a private GitOps repository exists or that Erich registers the three sign-in applications and the GitHub App; we assume both.

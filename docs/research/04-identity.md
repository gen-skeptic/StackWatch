# StackWatch identity: keeping enrolled users out of other applications

> [!IMPORTANT]
> This note is superseded. On 2026-12-01 Erich chose a dedicated Authentik instance for StackWatch, so the shared-instance design below is not planned. Quality review found that its deny-list fails open for accounts from other enrollment routes, for applications added later and for Pangolin auto-provisioning. The current design is in [04-identity-setup.md](04-identity-setup.md).

Retrieved and re-verified 2026-12-01 from public documentation on `docs.goauthentik.io` only (Firecrawl). Prepared by an AI agent for the architecture step. Nothing here was run, tested or measured, and nothing was read from any live system. The authentik docs describe the current docs site; the instance version is not known, and some behaviour is version-gated (for example, hiding applications changed in 2026.5, per [Manage applications](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#hide-applications)).

Labels:

- **Documented**: stated on a `docs.goauthentik.io` page on the retrieval date (linked where used).
- **Proposed**: a design choice, not a fact about the product.
- **Unverified**: not found on the `docs.goauthentik.io` pages read, so it must be proven in a lab first. Earlier drafts of this note also cited the authentik API reference and a Microsoft page; those sources are outside this revision's verification scope, so the claims that depended on them are now Unverified or removed.
- **Test plan**: a check to run later. No test has been run; this note contains no results.

Test results use only four words: **PASS**, **FAIL**, **BLOCKED** and **NOT RUN** (defined under "Test plan").

Group names (`G_SW`, `G_SW_STAFF`) are placeholders; `G_A`, `G_X` and `G_Y` appear only inside the worked failure examples. `P_old(A)` means application A's existing access result before any change (defined below).

## >_ Summary

- **Hazard.** An application with no bindings is open to every account. Enrolling the public into the same instance therefore exposes every unbound application. A bound application can also admit an enrolled account if one of its existing rules is permissive (for example a policy that checks only context). Documented ([Manage applications](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#use-bindings-to-control-access), [Policy bindings](https://docs.goauthentik.io/customize/policies/bindings/#no-bindings-means-pass)).
- **`G_SW` grants access to StackWatch only (Proposed).** Its only positive (granting) binding is on StackWatch. On every other application it appears only **negated**. In the specific construction below (engine mode `All`, every existing binding kept, the negated binding combined with them by AND) the negated binding can only remove access. Under `Any` the same binding passes for every account outside `G_SW` and so would grant access to all of them. This note makes no claim about the negated binding under any other combination of bindings or policies.
- **Preserve what exists (Proposed).** For each other application the target is `P_new(A) = P_old(A) AND NOT member(G_SW)`, evaluated for every account and every request context. No existing binding, policy object or flow control is replaced, flattened, removed or given a new positive branch. This is an acceptance property to be shown per application by differential tests, not an assumption.
- **What changes by starting state.**
  - **Unbound (U)** and **bound `Any` with exactly one enabled binding (B-1)** applications are **switched from `Any` to `All`**, then get the negated binding. For these two classes the switch does not change today's result (there is no binding, or one enabled binding), but it is a real configuration change: **bindings added to them later will combine by AND instead of OR**. Anyone adding a second allow path later narrows access instead of widening it, so the owner and operators must be told before it is applied.
  - **Bound `All` (B-All)** applications keep their mode and only gain the negated binding.
  - **Bound `Any` with two or more enabled bindings (B-N)** are **not changed in any way** and are **BLOCKED**: adding the negated binding opens them, switching to `All` turns their OR into an AND, and replacing their bindings replaces `P_old`. Anything that fits no class is also BLOCKED. While any application is BLOCKED, enrollment stays closed.
- **No non-atomic change is proposed.** Every change in this note is a single write whose result is `P_old`, or stricter only for `G_SW` members. If the owner ever wants a change that is not, it needs a verified, independent, fail-closed deny control first, and it is BLOCKED if safety cannot be shown.
- **Rollback and tests have their own expectations.** Each rollback stage has an expected result per account state, scope (other applications or StackWatch) and path, in the T-11 matrix. T-11 overrides the steady-state T-01 and T-02 for `G_SW` accounts at those stages. Where behaviour is unknown the matrix says "observe". An observed result of that kind is never evidence that access is allowed or denied, and an unobserved one is BLOCKED.
- **No approval implied.** This note does not approve public sign-up, any provider, or any change to a live system. See "What this note does not decide".

## >_ What the docs establish

| Fact | Source | Label |
| --- | --- | --- |
| With no bindings on an application, all users have access. "If a target has no applicable bindings, authentik treats the result as passing." What counts as "applicable" is not defined on the pages read. | [Manage applications](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#use-bindings-to-control-access), [Bindings](https://docs.goauthentik.io/add-secure-apps/bindings-overview/#policy-bindings) | Documented; meaning of "applicable" Unverified |
| Engine mode `Any`: passes when any binding passes. `All`: passes only when every binding passes. The default mode is `Any`. | [Policy bindings and evaluation](https://docs.goauthentik.io/customize/policies/bindings/#policy-engine-mode) | Documented |
| A group binding passes when the current user is a member; a user binding passes when the current user matches. **Negate** flips a binding's result. | [Bindings](https://docs.goauthentik.io/add-secure-apps/bindings-overview/#policy-bindings), [Negate](https://docs.goauthentik.io/customize/policies/bindings/#negate) | Documented |
| Disabled bindings are skipped entirely. Order affects evaluation order and logs; the docs do not describe it as changing the pass or fail result. | [Enabled bindings only](https://docs.goauthentik.io/customize/policies/bindings/#enabled-bindings-only), [Order](https://docs.goauthentik.io/customize/policies/bindings/#order) | Documented |
| Bindings also have **Timeout** (default 30 seconds) and **Failure Result** (whether a policy error counts as pass or fail). The docs advise failing closed for sensitive access. | [Binding options](https://docs.goauthentik.io/customize/policies/bindings/#binding-options) | Documented |
| Binding fields named `dry_run` and `expiring`, and their effect on the outcome, were not found on the `docs.goauthentik.io` pages read. | n/a | Unverified |
| "Use a policy when access depends on runtime context, such as time of day, geographic region, request data, or user attributes." Built-in policy types include Event Matcher, Expression, GeoIP, Password Expiry, Password Uniqueness, Password and Reputation. | [Manage applications](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#use-bindings-to-control-access), [Policy types](https://docs.goauthentik.io/customize/policies/types/) | Documented |
| A stage such as MFA can be run "only for specific users" by binding a policy, user or group to the **flow-stage binding**, not to the application. Existing multi-factor behaviour may therefore live in flows and not in application bindings. | [Bindings](https://docs.goauthentik.io/add-secure-apps/bindings-overview/#common-examples) | Documented |
| Hiding an application only hides its dashboard tile. Users "still have access" if login starts from the application. A launch URL sends a signed-in user straight to the application. | [Hide applications](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#hide-applications), [Launch URLs](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#launch-urls) | Documented |
| Access restrictions on an application apply to all its backchannel providers. | [Backchannel providers](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/#backchannel-providers) | Documented |
| Policy bindings attached directly to a flow are evaluated before the flow starts. In authentication and enrollment flows, user- and group-based checks on the flow itself "cannot pass until the user has already been identified elsewhere", so they cannot admit specific users to those flows. | [Flows](https://docs.goauthentik.io/add-secure-apps/flows-stages/flow/#policies-and-permissions), [Bindings](https://docs.goauthentik.io/add-secure-apps/bindings-overview/#policy-bindings) | Documented |
| A source is shown on the default login page when it is added to **Selected Sources** on the identification stage of the flow in use. The docs read describe no other way a source is listed; whether a source that is not listed can still be reached directly is not stated. | [Sources](https://docs.goauthentik.io/users-sources/sources/#add-sources-to-default-login-page) | Documented; reachability of an unlisted source Unverified |
| A policy, user or group can be bound to a source ("whether the source can be used for login or enrollment"). | [Policy bindings and evaluation](https://docs.goauthentik.io/customize/policies/bindings/#where-policies-can-be-bound), [Working with policies](https://docs.goauthentik.io/customize/policies/working_with_policies/#bind-a-policy-to-a-source) | Documented |
| The User Write stage can create a user (optionally **inactive**), set its type (Internal, External, Service Account) and path, and add it to one group ("Create users group"). | [User write stage](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/user_write/) | Documented |
| Brands apply per domain (or wildcard) and each sets its own default flows. If a brand sets no default flow, authentik picks the first flow with the right designation, sorted by slug, that policies allow. | [Branding](https://docs.goauthentik.io/customize/branding/#default-flows) | Documented |
| Release 2023.4: "It is now possible to configure the authentication flow per provider. This configured flow will be used when an un-authenticated user tries to access the application the provider is used with. If no flow is set on a provider, the default authentication flow configured on the tenant will be used." Whether this still holds in the running version, and how it ranks against the brand's default flow, was not read. | [Release 2023.4](https://docs.goauthentik.io/releases/2023.4/#new-features) | Documented (2023.4 release note); current-version behaviour and brand precedence Unverified |
| Deactivating a user: "The active sessions are revoked and the authentication of the user blocked." Reactivation uses the same procedure. The user's Session tab lists and deletes sessions (forcing re-authentication on those devices); an OAuth Refresh Tokens tab lists and deletes tokens. Deletion "is not reversible". | [Manage users](https://docs.goauthentik.io/users-sources/user/user_basic_operations/#deactivate-or-delete-a-user) | Documented |
| The global OAuth 2.0 endpoints include User Info, Token Introspection and Token Revocation. A refresh token is issued only when the client requests `offline_access` and the provider includes that scope mapping. Token expiry times are configurable (field names "Access token validity" and "Refresh token validity"; defaults were not read). Refresh tokens can be rotated. | [OAuth 2.0 provider](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#authorization-code), [Dynamic client registration](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/dynamic-client-registration/#lifecycle-and-cleanup) | Documented |
| By default, every user who has access to an application can request any scope configured on its provider. | [OAuth 2.0 provider](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#scope-authorization) | Documented |
| The default log-out flow ends the authentik session and triggers Single Logout for connected applications; the default provider invalidation flow ends only that application's session. | [Flows](https://docs.goauthentik.io/add-secure-apps/flows-stages/flow/#flow-configuration-options) | Documented |
| The active plan for a running flow is stored in the HTTP session; after flow edits "existing sessions may already have a plan in progress", so a new flow execution is needed to see the change. | [Flow planner](https://docs.goauthentik.io/add-secure-apps/flows-stages/flow/planner/#caching-and-session-state) | Documented |
| authentik does not require email addresses to be unique by default. `email_verified` returned `True` for every address before 2025.10 and now defaults to `False`, because authentik "has no single authoritative source for email verification". | [Manage users](https://docs.goauthentik.io/users-sources/user/user_basic_operations/), [OAuth 2.0 provider](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/#email-scope-verification) | Documented |
| For inbound SAML sources the advisory states that the default is unique-identifier user matching and that username- and email-link matching are non-default and were exploitable (fixed in 2026.5.5 and 2026.2.6). The equivalent behaviour of OAuth sources is not stated there. | [CVE-2026-57580 advisory](https://docs.goauthentik.io/security/cves/CVE-2026-57580/) | Documented (SAML); OAuth source matching Unverified |
| Source property mappings can read upstream claims (`info`) and can add attributes; an OAuth source can also carry policies that allow or forbid linking accounts. | [OAuth source](https://docs.goauthentik.io/users-sources/sources/protocols/oauth/) | Documented |

**Not documented on the pages read:** whether an existing authentik session, an already-issued access token, or a refresh-token grant is re-checked against application bindings after the bindings change; whether a relying application's own session ends when authentik state changes; how a relying application validates an access token (centrally or locally); how group bindings treat nested parent groups; whether administrator accounts are subject to application bindings; what `dry_run` and `expiring` do to a binding's result. All are Unverified and have lab tests below.

## >_ Binding design (Proposed)

### Terms

- **`P_old(A)`**: what application A's access rule returns today for a given account and request context. It covers every binding in every state and every policy object they use, including contextual ones (time, location, request data, user attributes) and any authentication-strength or step-up condition expressed as a policy. The engine mode and the bindings are recorded in the pre-change export `E0`. Legacy **flow controls** (for example an MFA stage on the flows the provider uses) are separate from application bindings and must also be preserved.
- **Fresh authorization (F)**: a new authorization request (authorize path or launch URL), evaluated against current bindings and flows.
- **Issued state**: an existing authentik session (S), an already-issued access token (T), a refresh token (R), and the relying application's own session (RP). Whether these are re-checked after a binding change is Unverified. T is probed at two validation points: **T-central** (the access token presented to authentik's User Info or Token Introspection endpoint) and **T-local** (the relying application validating the token's signature and expiry itself, with no call to authentik). Which point an application uses is recorded per application in the lab; it is not assumed.
- **Step-safe change**: one write after which the result for every account and context equals `P_old`, except that members of `G_SW` may be denied where `P_old` allowed (stricter only for `G_SW` members). A **non-atomic change** has any transitional state that could be wider than that, or whose result is unknown. None is proposed here.

### Groups

- `G_SW`: every account the dedicated enrollment flow creates, and nothing else. No roles, not a superuser group, no parent groups. It has a **positive** binding on StackWatch and on no other application. On other applications it appears only negated.
- `G_SW_STAFF`: hand-managed, for the people who operate StackWatch. Never populated by enrollment. No binding on any other application references it, so its membership neither adds nor removes access elsewhere; each person's access to other applications is whatever `P_old` gives.
- No umbrella allow-list group per application is created, and pre-existing bindings are not migrated into one: that would replace `P_old`.

### Construction by starting state

Classes are decided from `E0`. "Enabled" bindings are those that are not disabled. Disabled bindings are carried unchanged. **An application that fits no row below is BLOCKED**, for example one that has bindings but none enabled, one with a baseline `dry_run` or expiring binding (their effect is Unverified), or one whose `P_old` cannot be reproduced exactly in a fixture.

| Starting state of application A | Change (each proven in a lab first) | Result | Atomic? |
| --- | --- | --- | --- |
| **U: unbound** (no bindings of any kind; open to every account) | Switch mode to `All` (no bindings, so no result change), then add one binding: negated `G_SW`. | Open to every account except `G_SW` members. The openness is the existing baseline; it is not new access. Tightening to an allow-list is a separate behaviour change (owner decision) that would remove access some people have today. Later bindings combine by AND. | Step-safe |
| **B-All: bound, mode `All`, at least one enabled binding** | Add one binding: negated `G_SW`. Leave every existing binding, policy, flag and the mode unchanged. | `P_old AND NOT G_SW`. | Step-safe |
| **B-1: bound, mode `Any`, exactly one enabled binding** | Switch mode to `All` (same result, since one enabled binding), then add negated `G_SW`. | `P_old AND NOT G_SW`. Misordering (negated binding first, under `Any`) is the failure case below. Later bindings combine by AND. | Step-safe if ordered |
| **B-N: bound, mode `Any`, two or more enabled bindings** | **None. Not changed in any way.** Adding a negated binding under `Any` opens the application; switching to `All` turns the OR into an AND; replacing the bindings with a group or an expression policy replaces `P_old`. | Unchanged and **BLOCKED**. | n/a |
| Anything else | No change attempted. | **BLOCKED**. | n/a |

A BLOCKED application is left exactly as it is, and enrollment stays closed until the owner decides to move it off the instance, to give StackWatch a separate instance, or to accept a documented alternative.

**Operator note for U and B-1 (Proposed).** After the switch to `All`, a binding added later is ANDed with the existing ones, so it narrows access instead of adding a second way in. Whoever maintains the application must be told. This is a lasting change in how that application's bindings combine, not only a step in this migration.

Three things this note forbids, each with a counterexample below: replacing `P_old` by an allow-list that drops its contextual conditions; adding a negated binding to an `Any` rule; adding any positive `G_SW` binding to another application (a positive OR branch). The only intended positive `G_SW` grant is on StackWatch.

StackWatch is assumed to be a **new** application with no bindings of its own before this work:

| | StackWatch |
| --- | --- |
| Engine mode | `Any` |
| Enabled bindings | exactly two: positive `G_SW`; positive `G_SW_STAFF` |
| Negated `G_SW` binding | forbidden (it would lock out every enrolled user) |
| Positive bindings | one per permitted group; `Any` makes this a union. These are the only intended OR branches in the design, and they grant access to StackWatch only |

If StackWatch already exists with bindings, those are its `P_old`. Adding the two positive bindings is then an OR branch that needs its own owner decision (a contextual or step-up condition that applied to existing StackWatch users would not apply to `G_SW` members unless the owner decides otherwise), the StackWatch audit predicate (AUD-B) does not apply, and StackWatch is BLOCKED until the owner decides. StackWatch must keep at least one effective binding at all times (see rollback), because an unbound StackWatch is open to every account.

This note makes no claim that MFA, or any other authentication strength, applies to enrolled accounts or to existing staff. Whether the enrollment flow requires or offers it is an owner decision. The flow controls of other applications are part of `P_old` and are not changed by this design.

### Truth tables

Principals, evaluated for application A in a named request context (record the context): **STAFF_A** is an account for which `P_old(A)` passes. **STAFF_A_CTXFAIL** meets A's membership rules but fails a contextual restriction in `P_old(A)` (only for applications whose `P_old` has one; one such principal per restriction). **STAFF_OTHER** is staff of some other application only, for whom `P_old(A)` denies. **APP_ONLY** is in `G_SW` only (an enrolled user). **BOTH** is an account that `P_old(A)` allows and that is also in `G_SW`. **OTHER** is any existing account in none of the groups. **STAFF_SW** is in `G_SW_STAFF` only. **ANON** has no session. For unbound applications `P_old` allows every signed-in account.

Application A, class B (bound: B-All, or B-1 after the mode switch). The pre-change column is the recorded `P_old` result:

| Principal | Pre-change (`P_old`) | Intermediate (step-safe changes) | Post-change |
| --- | --- | --- | --- |
| STAFF_A | Allow | same as pre-change | **Allow** |
| STAFF_A_CTXFAIL | Deny | same as pre-change | Deny |
| STAFF_OTHER | Deny | same as pre-change | Deny |
| APP_ONLY | Deny, unless `P_old` has a permissive branch (record it; that is a pre-existing path) | same as pre-change | Deny |
| BOTH | Allow | same as pre-change | Deny (a person in both is refused; keep such accounts out of `G_SW`) |
| OTHER | Deny | same as pre-change | Deny |
| STAFF_SW | Deny | same as pre-change | Deny |
| ANON | Deny; sent to login, then the rows above | same | same |

Application A, class U (unbound):

| Principal | Pre-change | Intermediate | Post-change (negated `G_SW` only) |
| --- | --- | --- | --- |
| STAFF_A, STAFF_OTHER, OTHER, STAFF_SW (every account not in `G_SW`) | Allow | Allow | Allow (existing openness retained; listed as a finding for the owner) |
| APP_ONLY | Allow (the hazard) | Allow until the binding exists | **Deny** |
| BOTH | Allow | Allow until the binding exists | Deny |
| ANON | Deny; sent to login | same | same |

Intermediate states: after the mode switch alone (U or B-1) the result equals the pre-change column; for class U the application stays open until the negated binding is saved, so no enrolled account may exist in `G_SW`, and enrollment must be closed, during the change. B-All has no intermediate state.

StackWatch, proposed (`Any`: positive `G_SW`, positive `G_SW_STAFF`); fresh authorization, steady state, accounts active. At rollback stages the T-11 matrix overrides this table for `G_SW` accounts:

| Principal | Result |
| --- | --- |
| STAFF_A, STAFF_A_CTXFAIL, STAFF_OTHER, OTHER | Deny |
| APP_ONLY, BOTH, STAFF_SW | **Allow** |
| ANON | Deny; sent to login |

Failure cases, kept so the lab can prove the rule. Both are worked examples; every wrong column is deliberately wrong.

Example 1: A is in `All` mode with `P_old` = positive group `G_A` AND a contextual policy `C` (for example an allowed time window or network). Principals: STAFF_A (in `G_A`, `C` passes), STAFF_A_CTXFAIL (in `G_A`, `C` fails), OTHER (not in `G_A`, `C` passes), APP_ONLY (in `G_SW`, `C` passes), BOTH (in `G_A` and `G_SW`, `C` passes).

| Principal | `P_old` | Correct: keep `G_A` and `C`, add negated `G_SW` | Wrong: **flatten** to `G_A` + negated `G_SW` (drops `C`) | Wrong: **positive OR branch** (`Any`: `G_A`, `C`, positive `G_SW`) |
| --- | --- | --- | --- | --- |
| STAFF_A | Allow | Allow | Allow | Allow |
| STAFF_A_CTXFAIL | Deny | Deny | **Allow** (counterexample: a restriction was dropped) | **Allow** (`G_A` passes alone) |
| OTHER | Deny | Deny | Deny | **Allow** (`C` passes alone) |
| APP_ONLY | Deny | Deny | Deny | **Allow** (granted by `G_SW`) |
| BOTH | Allow | Deny | Deny | Allow |

Example 2: A is in `Any` mode with `P_old` = positive `G_X` OR positive `G_Y`. Principals: IN_X (in `G_X` only), IN_Y (in `G_Y` only), NEITHER (in neither), APP_ONLY (in `G_SW` only), BOTH (in `G_X` and `G_SW`).

| Principal | `P_old` | Wrong: add negated `G_SW`, keep `Any` | Wrong: switch to `All` and add negated `G_SW` | Wrong: replace with one group built from `G_X` only, plus negated `G_SW` |
| --- | --- | --- | --- | --- |
| IN_X | Allow | Allow | **Deny** (lock-out) | Allow |
| IN_Y | Allow | Allow | **Deny** (lock-out) | **Deny** (lock-out) |
| NEITHER | Deny | **Allow** (open: the negated binding passes for non-members) | Deny | Deny |
| APP_ONLY | Deny | Deny | Deny | Deny |
| BOTH | Allow | Allow (not isolated: the OR still admits `G_X`) | Deny | Deny |

In the first wrong column of Example 2 the negated `G_SW` binding admits every account outside `G_SW`. That is why a negated `G_SW` binding is a deny term only in the `All` construction above, and why this note makes no such claim for other combinations. Example 2 is the B-N case, which is why B-N is BLOCKED.

An application whose bindings are all disabled (or whose only bindings are expired or dry-run) may be left with no effective binding and so be open (Unverified; classified BLOCKED above and tested in T-03).

### Required predicates (audit, Proposed)

The audit compares the current export to the **pre-change export `E0`** (private, no secrets, hashed). A binding is "effective" if it is `enabled`, not `dry_run`, and not expiring. Predicates are named, not counted, and the audit asserts every one that applies.

- **AUD-A (every other application, classes U, B-All and B-1).** Mode is `all`. For B-All the mode equals `E0`'s. For U and B-1 `E0`'s mode was `any` (or already `all` for an unbound application) and the switch is recorded as an expected, result-equivalent change for the operator note. The bindings in the current export equal the bindings in `E0` field for field (target, `negate`, enabled, `dry_run`, expiry, order, failure result, timeout) plus exactly one added binding `{group = G_SW, negate = true}` that is effective. Every policy object referenced in `E0` is unchanged (compare definitions). For class U, `E0` has no bindings, so the added binding is the only one. No binding on A references `G_SW` positively.
- **AUD-B (StackWatch, when it is a new application).** Mode `any`. In any state (effective or not) the bindings are exactly `{G_SW, negate = false}` and `{G_SW_STAFF, negate = false}`; none is disabled, `dry_run`, expiring or negated; there are no others.
- **AUD-C (no stray flags).** Across all applications, any binding that is disabled, `dry_run` or expiring and was not already in `E0` fails the audit. A baseline `dry_run` or expiring binding makes that application BLOCKED; a baseline disabled binding is skipped by authentik and is listed for owner review, not silently ignored.
- **AUD-D (coverage and floors).** The set of applications in the export equals the set the instance reports, including hidden and unused ones and each protocol entry an application exposes. After the change no application has zero effective bindings (a class U application that has not been changed fails), unless it is BLOCKED, left exactly as in `E0` and recorded as such.
- **AUD-E (`G_SW`).** `G_SW` has no roles, is not a superuser group, has no parent, and has no positive binding on any application other than StackWatch. Its negated bindings on other applications are expected; AUD-A verifies that each is combined in the `All` construction, and nothing is asserted about any other combination. `G_SW_STAFF` is not populated by enrollment. No account created by enrollment is in any other group.
- **AUD-F (flow controls).** The flows, stages and flow-level bindings used by each other application's providers equal `E0` (hash compare), with no exception.

## >_ Enrollment sources dedicated to StackWatch (Proposed)

- Use **separate** source objects (their own client credentials) created for StackWatch only. Never point an existing source at the StackWatch enrollment flow, and never give a new source another flow's enrollment path.
- A dedicated enrollment flow ends in User Write: create user, type External, a dedicated path, **Create users group = `G_SW`**, no other group, then User Login. Whether to create accounts as inactive until the owner activates them is an owner decision (documented option). Add CAPTCHA or reputation controls only if the owner decides to (cost and privacy question, not researched here).
- Matching: use the default unique-identifier user matching (the SAML advisory above documents that username- and email-link modes are non-default and were exploitable), and **no** group property mappings, so upstream group names cannot create or join groups. The exact setting name and behaviour for OAuth sources are Unverified. authentik does not require unique emails and has no authoritative email verification, so an upstream email is never treated as proof of identity. The lab must show that an upstream account carrying an existing staff email creates a separate account.
- Inventory every **existing** source and its enrollment flow. A source that lets arbitrary upstream accounts enroll is itself a path to any unbound application and must be covered by the same change.
- **Shared login page exposure.** A source added to the identification stage of a shared authentication flow is shown to every application using it, so StackWatch sign-up would be offered everywhere (bindings would still decide access). Options, in order of preference (Proposed):
  1. **Per-provider authentication flow** on the StackWatch provider. The 2023.4 release note documents that a flow set on a provider is used when an unauthenticated user tries to reach the application, and that the default flow is used otherwise. Whether that still holds in the running version, and how it ranks against the brand's default flow, is Unverified (T-14).
  2. A dedicated authentication flow whose identification stage lists only the StackWatch sources, selected by a dedicated brand on its own domain (brands apply per domain). Do not alter the default brand or a shared authentication flow: that would change every application at once.
  3. If neither is feasible, record the exposure as accepted by the owner.
  A source that is not listed may still be reachable by another route (Unverified); T-14 tests it.

## >_ Order of change and fail-closed rollback (Proposed)

Forward, in this order. Every step is a lab procedure first; running it against a live system is a separate change with its own approval.

1. **Preconditions.** Public enrollment is closed: no dedicated enrollment flow or source is enabled, and `G_SW` has no production accounts.
2. **Export `E0`.** Export the full current access rule of every application (mode, every binding in every state with every field, the policy objects, the flows and stage bindings its providers use, and the group memberships the bindings reference) to a private file, no secrets, and record its hash and the authentik version. Classify each application (U, B-All, B-1, B-N, or BLOCKED as defined above).
3. **Baseline tests.** Build a fixture from `E0` and run T-15 to record `P_old` per principal and context. Expected values for the later steps come from this record, not from this note's tables.
4. **Step-safe applications, one at a time.** Class U: switch mode to `All`, then add negated `G_SW`. B-All: add negated `G_SW`. B-1: switch mode to `All`, then add negated `G_SW`. Give the operator note to whoever maintains each U and B-1 application. After each write run T-01, T-15 and the audit for that application.
5. **B-N and every other BLOCKED application.** Change nothing. Enrollment stays closed until the owner decides how each is handled (see above).
6. Only after every application is changed (none BLOCKED) and every gate test is PASS: create the dedicated flow, then the sources, then show them on the dedicated login flow. Enabling any of this still needs the owner's approval.

**Non-atomic changes (none proposed; Proposed rule if one is ever wanted).** It needs a deny/maintenance control that is **independent** of the configuration being edited and **fails closed** (if the control breaks, access is denied, not allowed). Candidates are a maintenance or deny rule at the application's own proxy or ingress, or a network block; their effect on already-signed-in users is Unverified. The control must not hide the result under test: whether the authorization decision can still be probed while it is on is Unverified and depends on the provider type (for a proxy-provider application behind an outpost, the decision sits behind the ingress and may not be observable). If the decision cannot be observed, the change cannot be verified and the application is BLOCKED. Planned unavailability for staff of that application is a business decision for the owner. The control is verified before editing, after editing while still isolated, and after it is lifted (T-16). If a safe migration cannot be shown, the application is BLOCKED.

Rollback, in this order. A stage is complete only when the T-11 rows for it are PASS (or recorded, for observe cells):

- **RB-0. Isolate when a non-atomic change is in progress** (only if the owner ever authorises one). Put the verified deny control back on the application. Never leave an application in a state whose result is unknown.
- **RB-1. Close sign-up.** Disable the dedicated sources and remove them from the login flow; bind a policy that always fails to the dedicated enrollment flow (flow-level bindings are evaluated before the flow starts). Flow plans already in progress may continue (documented), so re-list `G_SW` members after closing. Whether an in-flight plan can still create an account after closure is Unverified and is tested in T-11.
- **RB-2. Contain accounts.** List `G_SW` members created since enrollment opened. The owner decides, per account, whether it is retained (active, in `G_SW`: denied on other applications, allowed on StackWatch), deactivated, or deleted. Deactivation revokes active sessions and blocks login; deletion is irreversible and has privacy consequences. A BOTH account is removed from `G_SW` and kept active, not deactivated; its remaining permissions are `P_old` on other applications and nothing on StackWatch.
- **RB-3. Revoke issued state** for any account being contained or suspected (next section).
- **RB-4. Bindings last, and only toward the legacy rule.** Never delete, relax or widen a binding to repair a lock-out, and never remove the negated `G_SW` binding to "restore the baseline" while any `G_SW` account is active or enrollment could be reopened. Restoring `E0` for a class B application is allowed only when no `G_SW` account is active, issued state is revoked, and sign-up is closed; the result must equal the recorded `P_old` under the T-15 expectations. For class U applications `E0` is an open application: do not restore it; the negated binding stays, because the open baseline would admit any reactivated or retained `G_SW` account. StackWatch always keeps `G_SW_STAFF`; to withdraw access for enrolled users remove only the positive `G_SW` binding, never both, because an unbound StackWatch is open to every account. To fix a lock-out, correct the specific error through the same change procedure.
- Re-run the truth-table tests and the audit after each stage, with the T-11 expectations replacing the steady-state ones for `G_SW` accounts.

Keep an administrator session open and a second recovery path available while editing. Whether administrator accounts are subject to application bindings is Unverified (T-10), so the recovery path must not assume either answer.

## >_ Already-issued sessions and containment (Proposed handling; behaviour Unverified)

Treat a binding change as **not retroactive** for issued state until the lab shows otherwise. A binding change decides fresh authorization (F). Whether it also ends an authentik session, an issued access token, a refresh token or a relying application's session is Unverified.

- Before enabling sign-up, bindings are already in place, so no enrolled account should hold issued state for another application. After any window in which bindings were wrong, review each `G_SW` account's application-authorization events (the user's User events tab) for applications other than StackWatch, and contain what is found.
- Containment tools: delete the account's sessions; delete its OAuth refresh tokens; deactivate it (documented to revoke active sessions and block authentication); revoke the token at the token revocation endpoint. Which of these ends an already-issued access token is Unverified. The residual window for T is bounded by the access-token validity, recorded per provider (T-12b); for T-local no containment tool is assumed to act before the token expires.
- Do not include the `offline_access` mapping on the StackWatch provider unless StackWatch needs refresh tokens, so none are issued. Configure the shortest access-token validity StackWatch tolerates (defaults were not read).
- StackWatch's own session store is separate from authentik's. It must be able to delete all sessions for one user, as part of the application's design. Any other application's own sessions are outside this note.

## >_ Test plan (nothing run; no results exist)

Environment: a throwaway authentik instance built from a sanitized fixture, with mock upstream sign-in providers, and no connection to any live system or third-party identity provider. Principals are those defined under "Truth tables". "Each application" means every application in the fixture, including hidden ones, with each protocol entry the application exposes; each application's tests are generated from its own `E0`, so numbers of rows or applications are never fixed in advance. Every expected value is stated for a named state (pre-change, intermediate, post-change, or a rollback stage) and a named path (F, or S, T-central, T-local, R, RP).

### Result taxonomy

- **PASS**: the observed outcome equals the expected outcome for the stated state and path, the evidence below exists, and a positive control passed under the same harness. For an **Observe** expectation, PASS means the outcome was recorded with evidence (it is not a judgement that the outcome is acceptable).
- **FAIL**: the observed outcome differs from the expectation.
- **BLOCKED**: the row could not be decided because a prerequisite, control or observation is missing or ambiguous: the harness cannot tell a deny from an error, a positive control is missing or failed, an isolation control masks the result, an Observe outcome was not recorded, or results are contradictory. Uncertainty about isolation is BLOCKED, never PASS.
- **NOT RUN**: the row was not executed.

**Observe.** Where behaviour is Unverified, the expectation is "Observe" (written O): record what happens. An observed outcome is not evidence that access is allowed and not evidence that it is denied, and it cannot support another row. An unrecorded Observe is BLOCKED.

**Gate rule.** Live enrollment is blocked unless every row marked "Yes" below is PASS for every application and state it applies to. FAIL, BLOCKED and NOT RUN all block it, and so does a missing row for an application class that exists. A row marked "Owner" does not block by itself but needs a recorded owner decision before enrollment. Until T-12a is recorded, issued state is treated as live; RB-3 revocation is mandatory for any contained account whatever T-12a shows.

**Evidence for a PASS** (saved without secrets or token values): the authentik version and the hashes of `E0` and the current export; the principal, state, path and request context; the request and the response status or redirect target; the authentik event (authorization, policy or failed login) with its identifier and time; the expected and observed values; a positive control (an account that should be allowed is allowed in the same run, so that "everything denied" is not mistaken for isolation); and, where an isolation control is used, its before and after deny tests.

| ID | Check | Expected (per state and path) | Gate |
| --- | --- | --- | --- |
| T-01 | Truth table for each other application A in its class, every principal in the table, F by launch URL and by authorize path | Pre-change: `P_old` results. Intermediate (step-safe): equal to pre-change. Post-change: the Post column of the class table (APP_ONLY and BOTH Deny). Allow for any principal that `P_old` denies is FAIL. This is the steady state only; for APP_ONLY and BOTH at rollback stages the T-11 matrix applies instead | Yes |
| T-02 | Truth table for StackWatch, every principal, F, steady state | APP_ONLY, BOTH, STAFF_SW Allow; all others Deny, with accounts active and in their groups. At rollback stages the T-11 matrix applies instead for APP_ONLY and BOTH | Yes |
| T-03 | Audit predicates against the fixture export, including a fixture application of each class and one that fits no class | PASS on a correct fixture. Deliberate faults, one per case, each FAIL the audit: an extra or missing binding versus `E0`, wrong mode, a mode switch on a B-All or B-N application, a new disabled, `dry_run` or expiring binding, a positive `G_SW` binding on another application, a negated binding on StackWatch, zero bindings, a changed policy object, a changed flow. A B-N or unclassifiable application is reported BLOCKED and unchanged, never PASS | Yes |
| T-04 | Lab proof of the wrong cases: flatten, positive OR branch, `Any` plus negated `G_SW`, switch to `All`, replace by a partial group | The results in the failure-case tables, so the lab shows each counterexample is real | Yes |
| T-05 | Change order, step-safe classes: apply the steps one write at a time while polling STAFF_A, STAFF_A_CTXFAIL, STAFF_OTHER, APP_ONLY, BOTH and OTHER (F) | After every write each account's result equals its pre-change result, except that APP_ONLY and BOTH (members of `G_SW`) may become Deny once the negated binding exists. No account outside `G_SW` changes result, and none that `P_old` denies is Allowed. Class U stays open for non-members throughout | Yes |
| T-06 | Hidden application launch URL, as APP_ONLY | Deny (F) | Yes |
| T-07 | Enroll through each mock source | Account is External, in `G_SW` only, no roles, no other groups | Yes |
| T-08 | Mock upstream account with an existing staff email; mock upstream `groups` claim | Separate account, staff account untouched; no group created or joined | Yes |
| T-09 | Nested parent group above any group a binding uses, or above `G_SW` | Record whether membership is inherited. Not PASS if inheritance is unknown or admits a `G_SW` member | Yes |
| T-10 | Administrator account against an application it is not bound to | O: record the result | Yes (recovery path) |
| T-11 | Rollback stages RB-0 (when applicable) to RB-4 in order, for each application class and for StackWatch, using the matrices below; after each stage also run T-01 and T-02 for every principal except APP_ONLY and BOTH | The expectations in the matrices, cell by cell. For APP_ONLY and BOTH at a stage, T-11 replaces T-01 and T-02 | Yes |
| T-12a | A BOTH account holds an authentik session, an access token and a refresh token for application A; then add the negated `G_SW` binding; probe F, S, T-central, T-local, R and RP | F: Deny. S, T-central, T-local, R, RP: O. Decides whether revocation is mandatory | Yes (record) |
| T-12b | The same account: apply each containment tool separately (delete sessions only; delete refresh tokens only; revoke at the revocation endpoint; deactivate), then all together, and probe F, S, T-central, T-local, R and RP | The Issued-state matrix below. After all tools together, any T path still accepted after the access-token validity recorded for that provider is FAIL; if that validity cannot be determined the row is BLOCKED | Yes |
| T-13 | Deactivate an account; separately delete its sessions and tokens; then reactivate it | After deactivation F is Deny. After reactivation F follows the bindings again: APP_ONLY on another application is still Deny, BOTH is still Deny, and the negated binding still applies | Yes |
| T-14 | Per-provider authentication flow, dedicated flow and brand: do other applications still show only their own sources? Can an unlisted source be reached? Can a request for StackWatch be routed through them, in the running version and against the brand's default flow? | O: record. A recorded unfavourable outcome requires the owner's written acceptance of the exposure before enrollment | Owner |
| T-15 | Differential test against `E0`: for every principal and every context `P_old` uses (time, location, request data, user attributes, any step-up condition expressed as a policy, flow controls), compare pre-change and post-change F | Post equals `P_old AND NOT G_SW` for every row. A post-change Allow that `P_old` denies is FAIL; a post-change Deny that `P_old` allowed is FAIL unless the principal is in `G_SW` | Yes |
| T-16 | Only if the owner ever authorises a non-atomic change: isolation control, verified before, during and after editing | Before: every principal Deny (F, and T and RP where observable); the control does not depend on the configuration being edited. During: it does not mask the decision under test; if that cannot be shown, BLOCKED. After lifting: results equal the post-change expectations. The control failing leaves access denied | Yes, if any non-atomic change is proposed |

### T-11 matrices

Cell values: **Allow**, **Deny**, **O** (observe: unknown, see "Observe" above), **n/a** (that account state does not exist at that stage; not asserted). "Other apps" means every other application, in its class U, B-All or B-1. "Everyone else" (STAFF_A, STAFF_A_CTXFAIL, STAFF_OTHER, OTHER, STAFF_SW) keeps its pre-change `P_old` result on other applications and its T-02 result on StackWatch at every stage.

Account states. **Retained**: active and still in `G_SW`. **Deactivated**: inactive, sessions revoked (documented), cannot sign in; reactivation (T-13) restores whatever the bindings then give. **Deleted**: account gone. **Revoked**: its sessions and refresh tokens were deleted and tokens revoked; this is separate from retained or deactivated, so a retained, revoked account must sign in again (see the Issued-state matrix). **BOTH removed**: a BOTH account taken out of `G_SW` and kept active; its remaining permissions are `P_old` on other applications and nothing on StackWatch (it is not in `G_SW_STAFF`).

**Fresh authorization (F), by stage.**

| Stage | APP_ONLY retained: other apps | APP_ONLY retained: StackWatch | BOTH in `G_SW`: other apps | BOTH in `G_SW`: StackWatch | BOTH removed: other apps | BOTH removed: StackWatch | APP_ONLY deactivated or deleted: other apps and StackWatch |
| --- | --- | --- | --- | --- | --- | --- | --- |
| S0: after the change, before rollback (steady state; T-01 and T-02 apply) | Deny | Allow | Deny | Allow | n/a | n/a | n/a |
| RB-0: isolation in place (only if a non-atomic change is in progress; see †) | Deny† | Deny† | Deny† | Deny† | Deny† | Deny† | Deny† |
| RB-1 and RB-2 with the account retained | Deny | Allow | Deny | Allow | n/a | n/a | n/a |
| RB-2: BOTH removed from `G_SW`, account active (T-01 and T-02 BOTH rows do not apply) | n/a | n/a | n/a | n/a | Allow (equals `P_old`) | Deny | n/a |
| RB-2: APP_ONLY deactivated | n/a | n/a | n/a | n/a | n/a | n/a | Deny |
| RB-2: APP_ONLY deleted | n/a | n/a | n/a | n/a | n/a | n/a | Deny (account not found) |
| RB-3: issued state revoked, account kept as in the row above | as that row | as that row | as that row | as that row | as that row | as that row | as that row (S, T, R, RP: see the Issued-state matrix) |
| RB-4: class B restored to `E0` (only with no active `G_SW` account) | n/a | n/a | n/a | n/a | Allow (equals `P_old`) | Deny | Deny |
| RB-4: class U, negated binding stays | Deny | Allow | Deny | Allow | Allow (equals `P_old`) | Deny | Deny |
| RB-4: StackWatch positive `G_SW` binding removed | Deny | Deny | Deny | Deny | Allow (equals `P_old`) | Deny | Deny |

† RB-0 applies to one isolated application. On that application every principal is Deny (T-16). Every other application and StackWatch keep their S0 values. If the isolation control is not verified, the result is BLOCKED, not Deny.

**Sign-up closure (RB-1).**

| Case | Expectation |
| --- | --- |
| New enrollment attempt after closure, no plan in progress | Deny: no account is created |
| Enrollment plan started before closure and resumed after it | O: record whether an account is created. If one is, it is APP_ONLY retained (External, in `G_SW` only, no roles, no other groups) and the S0 and RB-1 row applies to it; any other membership is FAIL. Unrecorded: BLOCKED, and sign-up cannot be called closed |

**Issued state (S, T, R, RP), for an account that holds it for another application A, or for StackWatch where the row says so.** F values follow the stage matrix above for that account state.

| Containment applied | F | S | T-central | T-local | R | RP |
| --- | --- | --- | --- | --- | --- | --- |
| None; binding change in place (T-12a; APP_ONLY or BOTH holding state for A) | Deny | O | O | O | O | O |
| BOTH removed from `G_SW`, account active, state held for StackWatch | Deny | O | O | O | O | O |
| Delete sessions only | per stage matrix | Deny (ended; documented) | O | O | O | O |
| Delete refresh tokens only | per stage matrix | O | O | O | Deny (token deleted; refresh fails) | O |
| Revoke the token at the revocation endpoint | per stage matrix | O | O | O | O | O |
| Deactivate | Deny | Deny (documented) | O | O | O | O |
| All of the above together (RB-3 complete) | Deny | Deny | O, then Deny by the end of the recorded access-token validity | O, then Deny by the end of the recorded access-token validity | Deny | O for another application's RP; Deny for StackWatch's RP once its delete-all-sessions function has run for that user |

For the last row: a T path still accepted after the recorded validity is FAIL, and an undeterminable validity is BLOCKED. A path accepted inside the window is recorded, not a FAIL.

## >_ What this note does not decide

- **Whether to open public sign-up at all.** That is a privacy and risk decision for the owner. Nothing here, including the order of change, is approval to enable it, to create provider registrations, or to change any live binding or flow.
- Which upstream providers to offer, whether to add CAPTCHA (a third-party and cost question), whether enrollment creates inactive accounts, whether enrollment requires or offers MFA, and how long to keep enrolled accounts.
- For each unbound application: keep its existing openness (negated binding only) or tighten it to an allow-list (a behaviour change that removes access).
- Whether the lasting AND combination for U and B-1 applications (see the operator note) is acceptable to their owners.
- The choice, for each BLOCKED application, between moving it off the instance, giving StackWatch its own instance, or accepting a documented alternative; and whether any non-atomic change is ever authorised.
- Whether to run any of the above against a live system. That is a separate change with its own approval.

## >_ Open questions

1. What does each user-matching value do for OAuth sources, and what is the default on a new source?
2. Are existing sessions, issued access tokens and refresh grants re-checked after a binding change (T-12a), does any containment tool end an issued access token, and does each application validate tokens centrally or locally (T-12b)?
3. Are nested parent groups inherited by group bindings (T-09), and are administrators bound (T-10)?
4. What are the effects of `dry_run` and `expiring` on a binding's outcome, and what does "applicable" mean for a binding (T-03)?
5. Does the per-provider authentication flow still behave as the 2023.4 release note describes, and how does it rank against a brand's default flow (T-14)?
6. If a non-atomic change is ever wanted, can an independent deny control be built that does not hide authentik's binding decision, for each provider type (T-16)?
7. Can an in-flight enrollment plan create an account after sign-up is closed (T-11)?

## >_ Sources (retrieved and re-verified 2026-12-01; all on docs.goauthentik.io)

[Manage applications](https://docs.goauthentik.io/add-secure-apps/applications/manage_apps/), [Bindings](https://docs.goauthentik.io/add-secure-apps/bindings-overview/), [Policy bindings and evaluation](https://docs.goauthentik.io/customize/policies/bindings/), [Working with policies](https://docs.goauthentik.io/customize/policies/working_with_policies/), [Policy types](https://docs.goauthentik.io/customize/policies/types/), [Flows](https://docs.goauthentik.io/add-secure-apps/flows-stages/flow/), [Flow planner](https://docs.goauthentik.io/add-secure-apps/flows-stages/flow/planner/), [Sources](https://docs.goauthentik.io/users-sources/sources/), [OAuth source](https://docs.goauthentik.io/users-sources/sources/protocols/oauth/), [User write stage](https://docs.goauthentik.io/add-secure-apps/flows-stages/stages/user_write/), [Branding](https://docs.goauthentik.io/customize/branding/), [Manage users](https://docs.goauthentik.io/users-sources/user/user_basic_operations/), [OAuth 2.0 provider](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/), [Dynamic client registration](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/dynamic-client-registration/), [Release 2023.4](https://docs.goauthentik.io/releases/2023.4/), [CVE-2026-57580 advisory](https://docs.goauthentik.io/security/cves/CVE-2026-57580/).

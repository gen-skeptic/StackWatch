# Agent console: design options

Retrieved 2026-12-01. Every fact below links to the official page it came from, read on that date. Design choices are marked as recommendations, not facts.

The class assignment asks for an Agents page in the live app. It lists every agent with its name, model and personality, lets the super admin chat with any agent through the Claude API from the server only, and lets an agent propose a code change that reaches GitHub only when the admin clicks Approve, which then redeploys the app. Only the owner may use the page. The agent definitions live in a private repository and must never appear in this public repository or the public container image.

## >_ Summary

| Question | Recommendation |
| --- | --- |
| Claude API from Rust | Plain HTTP with `reqwest` and `serde`. There is no official Rust SDK. |
| Streaming | Server-sent events from the Claude API, relayed to the browser with Axum's `Sse`. Keep compression off for `text/event-stream`. |
| Agent definitions | A Kubernetes Secret rendered from the private repository by the private GitOps pipeline, mounted read-only. |
| Writing to GitHub | The Git Data API (blob, tree, commit, ref) on a new branch, then a pull request. No direct commits to `main`. |
| GitHub credential | A GitHub App installation token limited to this repository, with contents and pull requests write only. |
| Access | Admin-only, checked on the server on every request against the Authentik group claim. |

## >_ 1. The Claude Messages API from Rust

### >_ No official Rust SDK

Anthropic's official client SDKs cover [Python, TypeScript, C#, Go, Java, PHP and Ruby](https://platform.claude.com/docs/en/cli-sdks-libraries/overview#client-sdks). Rust is not on the list. We call the HTTP API directly with `reqwest` and `serde` and hand-write only the request and event types we use. We avoid unofficial crates: they add supply-chain risk to the process that holds the API key.

A request is a `POST` to `https://api.anthropic.com/v1/messages` with the key in `x-api-key` (or `Authorization: Bearer`, but not both), `anthropic-version: 2026-10-21` and `content-type: application/json` ([Developer API keys](https://platform.claude.com/docs/en/manage-claude/api-keys#create-and-use-a-key)). Under `2026-10-21`, a request that sends `temperature`, `top_p` or `top_k` returns a 400 error, even at the default value ([sampling parameters are removed](https://platform.claude.com/docs/en/api/migration-2026-10-21#sampling-parameters)). Our request types must not have these fields at all. `metadata.user_id` takes an opaque identifier and must not contain a name, email address or phone number ([Create a Message](https://platform.claude.com/docs/en/api/messages/create)).

### >_ Current models

From the [models overview](https://platform.claude.com/docs/en/about-claude/models/overview#latest-models):

| Model | API ID | Price per million tokens (input / output) | Default effort |
| --- | --- | --- | --- |
| Claude Fable 5.2 | `claude-fable-5-2` | $8 / $40 | `high` |
| Claude Opus 5.5 | `claude-opus-5-5` | $4 / $20 | `medium` |
| Claude Sonnet 5.5 | `claude-sonnet-5-5` | $2 / $10 | `high` |
| Claude Haiku 5.5 | `claude-haiku-5-5` | from $0.10 / from $0.50 | `medium` |

All four have a 1M-token context window and 128K-token maximum output, and every model ID is a pinned snapshot ([models overview](https://platform.claude.com/docs/en/about-claude/models/overview#latest-models)). Recommendation: if an agent definition names a model by short alias, map it on the server to one of the pinned IDs above, and refuse any ID not on that allow-list. The [Models API](https://platform.claude.com/docs/en/about-claude/models/overview#using-the-models-api) can confirm the list at startup.

### >_ Streaming with server-sent events

Setting `"stream": true` returns [server-sent events](https://platform.claude.com/docs/en/build-with-claude/streaming). The event flow is `message_start`, then for each content block `content_block_start`, `content_block_delta` events and `content_block_stop`, then `message_delta` and `message_stop` ([event types](https://platform.claude.com/docs/en/build-with-claude/streaming#event-types)). Points the parser must handle:

- `ping` events can appear anywhere ([ping events](https://platform.claude.com/docs/en/build-with-claude/streaming#ping-events)).
- An `error` event, such as `overloaded_error`, can arrive mid-stream ([error events](https://platform.claude.com/docs/en/build-with-claude/streaming#error-events)).
- New event types may be added, so unknown types must be skipped, not treated as errors ([other events](https://platform.claude.com/docs/en/build-with-claude/streaming#other-events)).
- Token counts in `message_delta` are cumulative ([event types](https://platform.claude.com/docs/en/build-with-claude/streaming#event-types)).
- After an interrupted stream on Claude 4.6 and later models, resume with a user message that contains the partial response and asks the model to continue ([error recovery](https://platform.claude.com/docs/en/build-with-claude/streaming#claude-46-and-later)).

On our side, Axum 0.8 provides `Sse`, `Event` and `KeepAlive` in [`axum::response::sse`](https://docs.rs/axum/latest/axum/response/sse/index.html). The handler reads the upstream byte stream, forwards only text deltas and a final status to the browser, and never forwards raw API events.

### >_ Pangolin and proxy buffering

Pangolin drives Traefik: its configuration file has a `traefik` block for entrypoints, middlewares and dynamic router configuration ([Pangolin config file](https://docs.pangolin.net/self-host/advanced/config-file)). Two Traefik behaviours matter for SSE:

- **Flushing.** `responseForwarding.flushInterval` defaults to 100 ms, but it is ignored when Traefik recognizes a streaming response, and those writes are flushed at once ([Traefik service options](https://doc.traefik.io/traefik/reference/routing-configuration/http/load-balancing/service/#opt-responseForwarding-flushInterval)).
- **Compression.** The `compress` middleware's `excludedContentTypes` is empty by default, so an event stream is eligible for compression ([Traefik compress](https://doc.traefik.io/traefik/reference/routing-configuration/http/middlewares/compress/)). Recommendation: add `text/event-stream` to `excludedContentTypes` wherever `compress` is applied, at the edge and in the cluster ingress.

Recommendation: send `KeepAlive` comments so idle hops don't close the stream during long thinking, and test the full path (browser, Pangolin, tunnel, ingress, pod) with a slow test stream before the first real call.

### >_ Cost controls

| Control | How it works | Source |
| --- | --- | --- |
| Separate workspace | Create a workspace for StackWatch only. Workspaces can have their own spend and rate limits below the organization's. | [Rate limits: workspaces](https://platform.claude.com/docs/en/api/rate-limits#setting-lower-limits-for-workspaces) |
| Workspace-scoped key | A key scoped to one workspace works only there. For an unattended server, use a service account key and set an expiration. | [Key types](https://platform.claude.com/docs/en/manage-claude/api-keys#key-types), [key expiration](https://platform.claude.com/docs/en/manage-claude/api-keys#key-expiration) |
| Spend limit reached | Requests return HTTP 400 `invalid_request_error` starting `You have reached your specified workspace API usage limits`. Show this as "agent console paused", don't retry. | [Setting your own spend limit](https://platform.claude.com/docs/en/api/rate-limits#setting-your-own-spend-limit) |
| Rate limits | 429 with `retry-after` on most limits. Ramp limits use `error.details.error_code: ramp_limit_exceeded`. | [Rate limits](https://platform.claude.com/docs/en/api/rate-limits#rate-limits), [ramp limits](https://platform.claude.com/docs/en/api/rate-limits#ramp-limits) |
| `max_tokens` | A per-request ceiling on generated tokens. It doesn't count against output-token rate limits. | [Create a Message](https://platform.claude.com/docs/en/api/messages/create), [cache-aware ITPM](https://platform.claude.com/docs/en/api/rate-limits#cache-aware-itpm) |
| Prompt caching | The agent's instructions and knowledge are a large, stable prefix. On Claude Opus 5.5, cache reads cost 5% of the base input price. | [Models overview](https://platform.claude.com/docs/en/about-claude/models/overview#latest-models), [prompt caching](https://platform.claude.com/docs/en/build-with-claude/prompt-caching) |
| Kill switch | 1: an app setting that turns the console off on the next request. 2: **Disable** the key in the Console (reversible). Archiving the workspace is permanent and archives its keys. | [Keep a key safe](https://platform.claude.com/docs/en/manage-claude/api-keys#keep-a-key-safe), [Workspaces](https://platform.claude.com/docs/en/manage-claude/workspaces#archive-a-workspace) |

Recommendation: log `usage` from every response in the audit log, with a daily token budget enforced in the app as a second line behind the workspace spend limit.

## >_ 2. Where agent definitions come from

The definitions and knowledge folders are private. They must reach the StackWatch server at runtime and go nowhere else except the Claude API.

| | A. Secret rendered by the private GitOps pipeline | B. Fetch from the private repo at runtime | C. Delegate to an existing private agent harness |
| --- | --- | --- | --- |
| How | The private pipeline renders a Secret (encrypted with SOPS in Git, decrypted by Flux) and mounts it read-only into the StackWatch pod. | StackWatch reads the private repo through the GitHub API with a read-only token and caches the result. | The Agents page links to, or calls, a separate private app that already serves these agents. |
| Security | Definitions never enter this repo or the image. The public app holds no credential for the private repo. | The public-facing app gains a standing read credential for the private repo. A compromise of StackWatch exposes it. | Strongest isolation: StackWatch never holds the definitions. |
| Effort | Medium: one Secret generator in the private pipeline and a loader. | Medium: token handling, cache, failure modes when GitHub is down. | Low for a link. High for a server-to-server API with its own auth. |
| Fit with the assignment | Full: listing, chat and proposals all run in StackWatch. | Full. | Partial: chat and proposals happen in another app, and the harness would need write access to this repo. |

Facts that shape option A:

- Flux decrypts SOPS-encrypted Secrets during reconciliation through `decryption.provider: sops` ([Flux SOPS guide](https://fluxcd.io/flux/guides/mozilla-sops/)).
- Secrets are stored unencrypted in etcd by default, and anyone who can create a Pod in a namespace can read its Secrets ([Kubernetes Secrets](https://kubernetes.io/docs/concepts/configuration/secret/)). StackWatch therefore needs its own namespace with no other workloads, and encryption at rest should be on.
- ConfigMap data can't exceed 1 MiB ([ConfigMaps](https://kubernetes.io/docs/concepts/configuration/configmap/)). Recommendation: assume the same ceiling for a Secret, and if the knowledge folders are larger, render one Secret per agent.

**Recommendation: option A.** It meets the assignment in full, keeps the definitions out of the public repo and image, and adds no new credential to the public app. Option C stays the fallback if the definitions turn out too large or too sensitive to place in the StackWatch namespace.

## >_ 3. Proposing and approving code changes

### >_ Contents API or Git Data API

| | [Contents API](https://docs.github.com/en/rest/repos/contents?apiVersion=2022-11-28#create-or-update-file-contents) | Git Data API ([blobs](https://docs.github.com/en/rest/git/blobs?apiVersion=2022-11-28#create-a-blob), [trees](https://docs.github.com/en/rest/git/trees?apiVersion=2022-11-28#create-a-tree), [commits](https://docs.github.com/en/rest/git/commits?apiVersion=2022-11-28#create-a-commit), [refs](https://docs.github.com/en/rest/git/refs?apiVersion=2026-03-10#update-a-reference)) |
| --- | --- | --- |
| Files per commit | One path per request, so one commit per file. | Any number, in one commit. |
| Concurrency | Concurrent create and delete requests conflict; GitHub says to call them serially. | The ref update is the only step that touches the branch. |
| Deletes | A separate delete call. | A tree entry with `sha: null` deletes the file. |
| Safety | Each call needs the blob SHA of the file it replaces. | `force: false` on the ref update accepts only a fast-forward. |

**Recommendation: the Git Data API.** One proposal becomes one atomic commit: create a tree with `base_tree` set to the current `main` tree and inline `content` per file, create a commit whose parent is the current `main` commit, then create `refs/heads/agent/<proposal-id>`. Every step needs only **Contents: write**, and opening the pull request needs **Pull requests: write** ([fine-grained permissions](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens)). Send `X-GitHub-Api-Version`: without it GitHub defaults to `2022-11-28`, and `2026-03-10` is the newer supported version ([API versions](https://docs.github.com/en/rest/about-the-rest-api/api-versions)).

### >_ SHA-256 object IDs

This repository uses SHA-256 object IDs (Git's design for them is in [hash function transition](https://git-scm.com/docs/hash-function-transition)). The GitHub docs don't cover this case:

- The trees, refs and blobs pages describe `sha` only as SHA-1 ([trees](https://docs.github.com/en/rest/git/trees?apiVersion=2022-11-28#create-a-tree), [refs](https://docs.github.com/en/rest/git/refs?apiVersion=2026-03-10#create-a-reference), [blobs](https://docs.github.com/en/rest/git/blobs?apiVersion=2022-11-28#create-a-blob)).
- The response schema for refs constrains `object.sha` to exactly 40 characters ([refs](https://docs.github.com/en/rest/git/refs?apiVersion=2026-03-10#get-a-reference)).
- A read-only check of this public repository on 2026-12-01 (`GET /repos/{owner}/{repo}/commits/main` and `GET /repos/{owner}/{repo}/git/ref/heads/main`) returned 64-hex SHAs for the commit and its tree.

So reads work and return 64-hex IDs, contrary to the documented schema, and writes are undocumented. Recommendations:

- Treat every SHA as an opaque string and accept 40 or 64 lowercase hex characters. Don't use a generated client that enforces the 40-character schema.
- Never compute object IDs locally. Send file `content` and let GitHub hash it.
- Before building the approve path, run the full blob, tree, commit, ref and pull-request sequence once against a throwaway branch and confirm GitHub accepts 64-hex parents and base trees.

### >_ Every change goes through a pull request

The `main` ruleset, as read through the API on 2026-12-01, blocks deletion and force pushes and requires a pull request ([available rules](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets#require-a-pull-request-before-merging)) with:

- 1 approving review, including review from code owners (the code-owners file is on `main`);
- stale approvals dismissed when new commits change the diff;
- approval of the most recent push by someone other than the person who pushed it ([additional settings](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets#additional-settings));
- a bypass for repository admins only when merging a pull request. The bot isn't an admin, so it can't commit to `main` or merge anything.

So the agent can only ever open a pull request, and "commit straight to `main`" is not an option. The app pushes the agent branch, so Erich is not the last pusher and can give the required review. If he pushes a fix to that branch himself, he can no longer approve it, and only the admin merge bypass is left.

Pull requests opened with a GitHub App installation token or a personal access token trigger `pull_request` workflows; ones opened with `GITHUB_TOKEN` don't ([triggering a workflow](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/trigger-a-workflow#triggering-a-workflow-from-a-workflow)).

### >_ What Approve does, and what it doesn't

Clicking Approve in StackWatch is not a GitHub review, and it cannot satisfy the ruleset. Approve does exactly this: it creates the branch and commit and opens the pull request, ready for review. A design that opens a draft pull request when the proposal is made would instead mark it ready for review on Approve. After that:

1. CI runs on the pull request.
2. Erich reviews the diff on GitHub, approves it as code owner, and merges.
3. The merge to `main` builds and attests the image. Per [05 hosting and delivery](05-hosting-and-delivery.md), a promotion pull request carrying only the new image digest then opens in the private GitOps repository.
4. Erich reviews and merges the promotion pull request. That merge is the production approval, and Flux deploys the change.

Auto-merge can save one click but no review. It merges only after the required reviews and status checks pass ([auto-merge](https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/incorporating-changes-from-a-pull-request/automatically-merging-a-pull-request)), so it would still wait for Erich's GitHub approval. The ruleset as read has no required status checks rule yet, so auto-merge would not wait for CI either until one is added. Auto-merge is turned off in the repository settings (`allow_auto_merge: false`, read live), so turning it on would be a separate, recorded settings change.

The assignment's "Approve commits to GitHub and triggers a redeploy" therefore maps to Approve opening the pull request, with two human merges between it and production. How far to shorten that path is a decision for the architect at step 3 and for Erich (below).

### >_ Fine-grained PAT or GitHub App

| | Fine-grained personal access token | GitHub App installation token |
| --- | --- | --- |
| Scope | Selected repositories and granular permissions ([PATs](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens)). | Each token can be limited to named repositories and a subset of the app's permissions ([installation tokens](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-an-installation-access-token-for-a-github-app)). |
| Lifetime | 30 days by default; can be set to never expire unless a policy blocks it. | Expires after 1 hour. Minted from a JWT signed with RS256 that lives at most 10 minutes ([JWT](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-json-web-token-jwt-for-a-github-app)). |
| Acts as | The owner's account, with the owner's rights. | The app, independently of a user ([deciding on an app](https://docs.github.com/en/apps/creating-github-apps/about-creating-github-apps/deciding-when-to-build-a-github-app)). |
| Long-lived secret | The token itself. | The app's private key, which can't push anything on its own. |
| Effort | Low. | Medium: JWT signing and token caching. |

**Recommendation: a GitHub App** installed on this repository only, with Contents: write and Pull requests: write, requesting each token with `repositories: ["StackWatch"]` and exactly those permissions. Don't grant Workflows: GitHub lists that permission for the ref and contents write endpoints, and without it workflow files stay out of reach. A commit made as the app with no custom author, committer or signature can be signed by GitHub ([bot signatures](https://docs.github.com/en/authentication/managing-commit-signature-verification/about-commit-signature-verification#signature-verification-for-bots)), which keeps a future "require signed commits" rule workable. A fine-grained PAT is the fallback if the app is out of scope for the class deadline.

### >_ Path allow-list

The server, not the model, decides what may change. Recommendation:

- **Allowed:** `src/**`, `templates/**`, `static/**`, `tests/**`, `docs/**`.
- **Denied, even if matched above:** `.github/**`, `.claude/**`, `CLAUDE*.md`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `mise.toml`, `Dockerfile`, deployment manifests, database migrations, `LICENSE`.
- **Rejected outright:** paths with `..`, absolute paths, symlinks (`120000`), submodules (`160000`), executable modes, binary content, and proposals over a configured file count or size.

Recommendation: normalize paths before matching, check the list both when the proposal is stored and again at approval, and back it up on GitHub later with a "restrict file paths" push rule if it fits ([restrict file paths](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets#restrict-file-paths)).

## >_ 4. Guardrails

### >_ Prompt injection

Agents may read untrusted vulnerability text and user data. Indirect prompt injection hides instructions in content the model processes ([OWASP LLM01:2025](https://genai.owasp.org/llmrisk/llm01-prompt-injection/)). Following Anthropic's [prompt injection guidance](https://platform.claude.com/docs/en/test-and-evaluate/strengthen-guardrails/mitigate-jailbreaks#indirect-prompt-injection):

- Deliver untrusted text only inside `tool_result` blocks, JSON-encoded, with its source labelled.
- State in the system prompt that tool content is data and never overrides the operator's request.
- Give the model least privilege: its only write-shaped tool is `propose_change`, which stores a proposal and changes nothing. The schema uses `strict: true` so inputs always match it ([strict tool use](https://platform.claude.com/docs/en/agents-and-tools/tool-use/strict-tool-use)).
- Keep the human approval step for every change, as OWASP also recommends for high-risk actions.
- Red-team before launch with vulnerability text that contains injection attempts, and keep those cases in the evaluation set.

### >_ Secrets never reach the model

- The Claude key, the GitHub App key and database credentials live only in Kubernetes Secrets mounted into the server process, never in a prompt, tool result, page or log ([Developer API keys](https://platform.claude.com/docs/en/manage-claude/api-keys#create-and-use-a-key)).
- The model never sees a token. It returns a proposal as data, and the server performs every GitHub call itself.
- Repository content given to the model comes from the public repository only, so a leak through the model exposes nothing new.
- Logs record request IDs and token counts, not prompt bodies.

### >_ Audit log

An append-only `agent_audit` table, written in the same database transaction as each action:

| Event | Recorded |
| --- | --- |
| Chat turn | Time, admin subject, agent, model ID, Claude request ID, `usage`, stop reason. |
| Proposal | Proposal ID, agent, summary, file list, SHA-256 of the exact diff, base `main` SHA. |
| Approve or reject | Proposal ID, admin subject, diff hash shown, decision, time. |
| GitHub result | Branch, commit SHA, pull-request URL, or the error returned. |

Recommendation: the approve request carries the diff hash the admin saw, and the server refuses it if the stored proposal or the base `main` SHA has changed since.

### >_ Admin-only access

- Authentik's `profile` scope includes group membership ([Authentik OAuth2 provider](https://docs.goauthentik.io/add-secure-apps/providers/oauth2/)). StackWatch requests it and reads the groups claim from the verified token at sign-in.
- Every `/agents` route, including the SSE stream and the approve endpoint, checks the session's group membership on the server and refuses everyone else. We proposed 404, so the page doesn't reveal it exists; 10 expects 403. The architect decides (open question 7).
- No trust in client-set headers; the group name comes from configuration, not code.
- Approve and reject are `POST` with CSRF protection, and approval re-checks the group, not just the cached session.

## >_ 5. Sequence

```text
Admin browser       StackWatch server        Claude API     GitHub (App token)     CI        GitOps
     |  GET /agents        |                       |                |               |            |
     |-------------------->| check group claim     |                |               |            |
     |<--- agent list -----| (from mounted Secret) |                |               |            |
     |  POST chat message  |                       |                |               |            |
     |-------------------->| audit: chat turn      |                |               |            |
     |  GET stream (SSE)   |-- messages, stream -->|                |               |            |
     |<== text deltas =====|<== SSE events ========|                |               |            |
     |                     |  tool_use: propose_change              |               |            |
     |                     | validate allow-list, store proposal, audit             |            |
     |<--- diff + hash ----|                       |                |               |            |
     |  POST approve(hash) |                       |                |               |            |
     |-------------------->| re-check group, hash, base SHA; audit |               |            |
     |                     |-- tree, commit, ref agent/<id> ------->|               |            |
     |                     |-- open pull request, ready for review >|               |            |
     |<--- PR link --------|                       |                |-- PR event -->|            |
     |                     |                       |                |<- checks pass-|            |
     |   Erich reviews as code owner and merges on GitHub           |               |            |
     |                     |                       |                |-- push main ->| build,     |
     |                     |                       |                |               | attest     |
     |                     |                       |                |               |-- promotion PR (digest)
     |   Erich reviews and merges the promotion PR (production approval)            |            |
     |                     |                       |                |               |            | Flux deploys
```

## >_ Decisions for Erich

The architect also decides the Approve-to-production path at step 3. The production approval stays with Erich.

| Decision | Options | Recommendation |
| --- | --- | --- |
| Where agent definitions come from | A. Secret from the private GitOps pipeline. B. Runtime fetch with a read-only token. C. Delegate to an existing private agent harness. | A. |
| What Approve does on GitHub | Open the pull request on Approve; open a draft when the proposal is made and mark it ready on Approve. | Open on Approve, so nothing reaches GitHub without an approval. |
| How an approved pull request merges | You review and merge by hand; Approve also turns on auto-merge, which merges once you approve on GitHub. | Merge by hand until a required status checks rule exists. Auto-merge is off in the repository settings (`allow_auto_merge: false`, read live); turning it on is a separate, recorded settings change, and only after that rule exists. |
| Approve-to-production path (architect at step 3, and you) | Keep both human merges (agent PR, then promotion PR); or let an agent change ride an automated promotion after your GitHub review. | Keep both merges: the promotion PR is your production approval under P10. |
| GitHub credential | Fine-grained PAT; GitHub App. | GitHub App, this repository only, Contents and Pull requests write, no Workflows. |
| Spend limit (financial decision) | Monthly limit on a dedicated StackWatch workspace. | A dedicated workspace with a limit you set, plus the app-level daily budget. |
| Models | Each agent's own model; one cheaper model for all chats. | Each agent's own model, mapped to the pinned IDs above, so the page shows what the assignment asks for. |

## >_ Open questions

1. How large are the agent definitions and knowledge folders together? Over about 1 MiB, option A needs one Secret per agent.
2. Does GitHub accept 64-hex parents and base trees on the Git Data API write endpoints? The docs are silent; the throwaway-branch test answers it.
3. Will the instructor accept "Approve opens a pull request, which is reviewed, merged and promoted on GitHub" as meeting "committed to GitHub when the admin clicks Approve, which triggers a redeploy"?
4. Is the `compress` middleware applied anywhere on the path from Pangolin to the pod?
5. Which Authentik group marks the super admin, and is the groups claim already in the StackWatch provider's token?
6. Is anything in the knowledge folders unsuitable to send to the Claude API? They must hold no client confidential data.
7. Should non-admins get 404 or 403 on `/agents` routes? 07 and 08 propose 404; 10 expects 403. The architect decides, and all three documents follow.

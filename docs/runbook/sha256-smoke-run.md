# SHA-256 smoke run

**Story:** SW-001 (WP0), P09 step 10, task card STACKWATCH-P09-10-SW-001. **Run on:** 2026-12-02. **Run by:** Felix (`dio-qa-test-automation-engineer`), an AI agent. **Branch:** `smoke/sha256`. **Pull request:** [#8](https://github.com/gen-skeptic/StackWatch/pull/8), draft, not merged.

## >_ Verdict

**Stay on SHA-256.** Six of the seven checks passed on the first run with no workaround. The seventh (the promotion GitHub App) can't be tested yet because the App doesn't exist (Erich task E10); that is not a failure. Workaround cost: **0 hours**, against an exit-rule threshold of about 8 hours (D36). Option (c), a SHA-1 repository, is not needed. SW-002 to SW-004 can start.

## >_ Results

| # | Check | Result | Evidence | Workaround | Hours |
| --- | --- | --- | --- | --- | ---: |
| 1 | Local clone, commit and push of a branch | Pass | Local git reports `sha256` object format; the commit ID is 64 hex (`3d5031420aaddcb63d23d32094263f88937bf2393788647873fbb9afab6af5c6`); `git push -u origin smoke/sha256` created the branch | None | 0 |
| 2 | Draft pull request to `main`, checks and PR UI | Pass | [PR #8](https://github.com/gen-skeptic/StackWatch/pull/8): opened as draft, `pull_request` run started, all checks reported on the PR (`gh pr checks 8`: three jobs and the CodeQL check, all pass). Merge state is "blocked", as expected for protected `main`. Left open; not merged | None | 0 |
| 3 | Actions on `push` and `pull_request`: checkout, Rust build, `build-push-action` with `context: .` | Pass | Push run [46985221394](https://github.com/gen-skeptic/StackWatch/actions/runs/46985221394) and pull request run [46985241973](https://github.com/gen-skeptic/StackWatch/actions/runs/46985241973), both success. `actions/checkout` v7.0.1 ran `git init --object-format=sha256`; `GITHUB_SHA` was 64 hex on both events; runner git 2.56.1; `rust-toolchain.toml` auto-installed rustc 1.100.1; `cargo build --locked` passed; `docker/build-push-action` v7.4.0 with `context: .` built the image; `docker/metadata-action` `type=sha` produced `sha-3d50314` and the 64-char `format=long` tag | None | 0 |
| 4 | Static image (distroless static nonroot, Alpine Rust builder, both by digest) pushed to GHCR with `GITHUB_TOKEN` | Pass | Push run above, job `image`. Pushed `ghcr.io/gen-skeptic/stackwatch-smoke` with tags `sha256-smoke`, `sha-3d50314` and the long `sha-` tag; image index digest `sha256:347e5babfe0dca32b21bad276e554bae7219dfa91c17d88c6f515c279e1b10cf`. Only `packages: write` on the job token; no other credential. Visibility left at the default; we did not change it (D35 is task E11) and could not read it, because `gh` lacks the `read:packages` scope | None | 0 |
| 5 | Build provenance attestation, verified | Pass | `actions/attest-build-provenance` v4.2.2 created and pushed the attestation for the digest above. `gh attestation verify oci://ghcr.io/gen-skeptic/stackwatch-smoke@sha256:347e5b… --repo gen-skeptic/StackWatch` exited 0; the certificate records `sourceRepositoryDigest` = the full 64-hex commit ID, ref `refs/heads/smoke/sha256`, trigger `push`, github-hosted runner | None | 0 |
| 6 | CodeQL on the SHA-256 checkout | Pass | Job `codeql` in both runs: `github/codeql-action` v4.39.5 (needs 4.36.0 or newer) `init` and `analyze` ran, SARIF exported and "Successfully uploaded results"; code scanning lists the analysis for the 64-hex commit (CodeQL 2.27.6). Language was `actions`; no Rust code was analysed | None | 0 |
| 7 | Bot flows that need a GitHub App (promotion App, D34) | Not testable in sprint 1 | The App doesn't exist yet (Erich task E10). Not a failure | n/a | 0 |

**Total workaround hours: 0.** The smoke run itself took about 1.5 hours of effort, inside the 4-hour timebox.

## >_ What this does not prove

- **Dependabot and dependency review** were not in this story and are still unproven on a SHA-256 repository (research note 10, section 6). Add `dependabot.yml` when SW-002 to SW-004 land and read the first Dependabot log.
- **The promotion App flow** (D34) waits for E10. Re-test it in sprint 3 when SW-023 starts, and record the result against D36.
- **Flux reading this repository** is not needed: the GitOps repository stays on SHA-1.
- **CodeQL for Rust** was not run, because the story asked only whether CodeQL runs on the checkout. SW-004 should run it on the real workspace.
- **GHCR visibility** was not read back, for the scope reason in check 4.

## >_ Pinned actions

Every action is pinned by full commit SHA, resolved from each action's own repository on 2026-12-02. The repository setting "require actions to be pinned" is on (`sha_pinning_required: true`), and the run passed under it.

| Action | Version | Commit |
| --- | --- | --- |
| `actions/checkout` | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` |
| `docker/setup-buildx-action` | v4.4.1 | `f87e5991a6d7451dcb8d9637bfbc97413f497069` |
| `docker/metadata-action` | v6.2.0 | `dc802804100637a589fabce1cb79ff13a1411302` |
| `docker/login-action` | v4.8.0 | `8aa5831fb8d48d8f76594c7ddde61ae58019f550` |
| `docker/build-push-action` | v7.4.0 | `c3c9e263c25d99ce0380d002d59b67737d91b0dc` |
| `actions/attest-build-provenance` | v4.2.2 | `4d101475d8b20a2381f78447822ac1eab6504dd8` |
| `github/codeql-action` (init, analyze) | v4.39.5 | `915412ff23e8b7659517e607487dbeae018f2934` |

Base images, by digest: `rust:1.100.1-alpine@sha256:18f976945a72e7862f00f6aa3b3c96e4abb0db4316dbb098498b0eb1b936c915` and `gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5`.

## >_ Things created, for clean-up

| Item | Name |
| --- | --- |
| Branch | `smoke/sha256` |
| Draft pull request | [#8](https://github.com/gen-skeptic/StackWatch/pull/8) (do not merge) |
| GHCR package | `ghcr.io/gen-skeptic/stackwatch-smoke`, tags `sha256-smoke`, `sha-3d50314`, and the long `sha-` tag; includes the attestation. Delete after review |
| Workflow | `.github/workflows/sha256-smoke.yml` |
| Throwaway files | `Dockerfile.smoke`, `smoke-crate/` |
| Workflow runs and one code scanning analysis | Runs 46985221394 and 46985241973; they age out or can be deleted |

Nothing here changes repository settings, rulesets, secrets or accounts. Close the pull request and delete the branch and package once Erich has read this result.

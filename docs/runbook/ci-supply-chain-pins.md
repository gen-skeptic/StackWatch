# CI supply-chain pins

**Owner:** platform and DevOps engineer. **Stories:** SW-003, SW-004, SW-022. **Decisions:** D18, D29, D30, D38, D39, Erich's R1(b). **Last reviewed:** 2026-12-03.

## >_ Rules

- **Full-SHA pins (D39).** Every action in `.github/workflows` is pinned to a full commit SHA with the version in a trailing comment. `.github/scripts/check-pinned-actions.sh`, zizmor and the repository setting all enforce it.
- **Release binaries.** actionlint and hadolint are downloaded from their releases, checked against a pinned SHA-256 and verified with `gh attestation verify` against the upstream release workflow. cargo-deny is checksum-only because its releases carry no attestation; that residual risk is accepted.
- **Cooldown.** Do not pin a new tool, action or CI image version until it has been published for at least 7 days. Record the release date in the pull request that changes the pin. cargo-deny 0.22.2 was pinned before this rule existed.
- **One gate.** `ci-gate` is the one required check. Every job in `ci.yml` must be in its `needs` list, there is no `continue-on-error`, and no second workflow file exists unless it is allow-listed with a reason in `.github/scripts/check-gate-needs.sh`.

## >_ Current pins and release dates

| Pin | Version | Released |
| --- | --- | --- |
| zizmor | 1.33.1 | 2026-11-22 |
| zizmor-action | v0.9.2 | 2026-11-24 |
| codeql-action | v4.39.5 | 2026-11-24 |
| actionlint | v1.7.12 | 2026-03-30 |
| hadolint | v2.15.1 | 2026-07-31 |
| cargo-deny | 0.22.2 | before the cooldown rule |
| PostgreSQL service image | 18.7-bookworm | [2026-11-24](https://hub.docker.com/v2/repositories/library/postgres/tags/18.7-bookworm/) |
| Rust builder image | 1.100.0-alpine3.24 | [2026-11-12 build, published by November 17](https://github.com/docker-library/repo-info/blob/457e598926c49f38a7d142e4a931842dbffe20ba/repos/rust/remote/1-alpine3.24.md) |
| Distroless runtime | static-debian13:nonroot | [2026-11-22 registry upload](https://gcr.io/v2/distroless/static-debian13/tags/list) |
| Trivy scanner image | 0.76.2 | [2026-11-05](https://github.com/aquasecurity/trivy/releases/tag/v0.76.2) |
| actions/upload-artifact | v7.0.2 | [2026-10-07](https://github.com/actions/upload-artifact/releases/tag/v7.0.2) |
| actions/download-artifact | v8.0.2 | [2026-10-07](https://github.com/actions/download-artifact/releases/tag/v8.0.2) |
| actions/attest | v4.2.2 | [2026-08-04](https://github.com/actions/attest/releases/tag/v4.2.2) |

## >_ Release image

The Alpine base supplies the build environment. Rustup installs and uses the compiler already pinned by `rust-toolchain.toml`. The build fails if the x86-64 musl executable has an ELF interpreter or shared library dependencies. The distroless image runs as UID and GID 65532 and takes one of the `serve`, `worker`, `agents` or `migrate` arguments.

The `image` job is part of `ci-gate`. It checks the running image as non-root with a read-only filesystem, produces CycloneDX SBOMs for the image and Cargo lockfile, and blocks on HIGH or CRITICAL image findings. After a push to protected `main`, CI retains the scanned image archive and its checksums for the release job.

The allow-listed `release.yml` consumes only a completed successful CI run from a push to this repository's `main`, with an explicit success for the required gate in that run attempt. It matches the CI head to the release workflow's GitHub SHA, so a stale completion cannot be signed as a newer revision. The job loads the exact scanned archive, pushes it to GHCR and checks the registry manifest by digest. It signs and verifies both build provenance and the exact CycloneDX image SBOM against that digest. The `stackwatch-release-` artifact contains `image-ref`, the signed image SBOM and its verification result, the separate Cargo lockfile SBOM, scan results and verified provenance. Use the digest in `image-ref` for promotion. Package visibility remains the owner's E11 step. Promotion and cluster verification are SW-023 and SW-018.

The release job uses the archive from the exact CI run attempt. A failed-jobs-only rerun can reuse an earlier image job, leaving that attempt without its own archive. If the archive is unavailable, use **Re-run all jobs** on the source CI run to produce a fresh matching archive and trigger release again.

For a local image check, run `docker build --platform linux/amd64 --provenance=false -t stackwatch:local .` and `docker run --rm --read-only --network none --cap-drop ALL --security-opt no-new-privileges stackwatch:local --version`.

## >_ Recovering after a GitHub Actions outage

1. Check [GitHub Status](https://www.githubstatus.com/) and the affected run's jobs. After Actions recovers, a run can still show **Queued** with zero jobs. Record its run URL and commit, along with the cancellation or retry error.
2. If GitHub accepts a retry, use **Re-run all jobs**. If it rejects retries and cancellation, merge a reviewed pull request through the usual branch checks to trigger a fresh push run on `main`. If the fresh run also stays queued with zero jobs, give [GitHub Support](https://support.github.com/) the affected run URLs and errors.
3. Confirm `ci-gate` passed on the current `main` commit and **Release image** succeeded for that same commit. Verify the provenance and SBOM attestations for the digest from `image-ref` before opening the promotion pull request.

## >_ Changing a pin

1. Check the release date is at least 7 days ago.
2. Update the version, the SHA or SHA-256, and the comment; for a binary, read the new checksum from the release page and run `gh attestation verify` locally first.
3. Run `bash .github/scripts/selftest.sh` and let CI prove the change.

# CI supply-chain pins

**Owner:** platform and DevOps engineer. **Story:** SW-003, SW-004. **Decisions:** D18, D38, D39, Erich's R1(b). **Last reviewed:** 2026-12-03.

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

## >_ Changing a pin

1. Check the release date is at least 7 days ago.
2. Update the version, the SHA or SHA-256, and the comment; for a binary, read the new checksum from the release page and run `gh attestation verify` locally first.
3. Run `bash .github/scripts/selftest.sh` and let CI prove the change.

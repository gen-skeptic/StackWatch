# Contributing to StackWatch

Thanks for helping. This guide covers how to propose a change and what a pull request needs before it can merge.

## Before you start

- **Bugs:** open an issue with the steps to reproduce, what you expected and what happened. Leave out personal data and secrets.
- **Features and larger changes:** open an issue first so the design can be agreed before you write code.
- **Security problems:** don't open an issue. Follow [SECURITY.md](SECURITY.md).

## Development setup

Follow the [Quick start](README.md#quick-start) to build StackWatch and run it against a local PostgreSQL. The [configuration runbook](docs/runbook/configuration.md) lists every setting.

## Making a change

1. Fork the repository and create a branch from `main`.
2. Keep each pull request to one change. Add or update tests for the behavior you change.
3. Run the same checks CI runs:

   ```sh
   cargo fmt --all --check
   cargo clippy --locked --workspace --all-targets -- -D warnings
   cargo test --locked --workspace
   cargo deny check advisories licenses bans sources
   ```

4. If you change the schema, add a new numbered migration in `migrations/` as a `.up.sql` and `.down.sql` pair. Never edit a migration that has already merged.
5. Open a pull request and fill in the template: what changed, why, and how you checked it.

## Standards

- **Security first.** Keep secrets, tokens, cookies, IP addresses and user content out of logs and error messages. Keep the content security policy strict: no inline scripts or styles, and no third-party assets.
- **Accessibility.** Pages must meet WCAG 2.1 AA in both themes. Status must always be written in words, never shown by color alone.
- **Dependencies.** New crates must pass `cargo-deny`. Pin new GitHub Actions to a full commit SHA.
- **Commits.** Write a short, imperative summary line, for example "Add npm lockfile v3 import".

## Review

Every pull request needs a passing `ci-gate` check and a review from a code owner before it merges. Reviewers may ask for changes. That's a normal part of the process.

## License

By contributing, you agree that your contributions are licensed under the [MIT License](LICENSE).

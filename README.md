<div align="center">

<h1><code>StackWatch</code></h1>

**Tell it what software you run. It tells you when something becomes dangerous.**

[![Status: in development](https://img.shields.io/badge/status-in_development-7f849c?style=flat-square&labelColor=1e1e2e)](#_-status)
[![Rust 1.100.1](https://img.shields.io/badge/rust-1.100.1-89b4fa?style=flat-square&labelColor=1e1e2e)](rust-toolchain.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-cba6f7?style=flat-square&labelColor=1e1e2e)](LICENSE)

**[What it does](#_-what-it-does)** · **[Where the data comes from](#_-where-the-data-comes-from)** · **[Sign-in](#_-sign-in)** · **[Status](#_-status)** · **[Develop](#_-develop)**

</div>

---

## >_ What it does

StackWatch is for small businesses, IT teams, homelabbers and developers who need to know when the software they depend on turns into a risk.

- **List your stack.** Add the products and packages you run, or paste a `package.json` or `docker-compose.yml`.
- **Get told when it matters.** StackWatch alerts you when something you run is being actively exploited, has a known vulnerability, or reaches end of life.
- **Check your sites.** Grade the security headers of the websites you own.
- **Work as a team.** Share a stack with the people who look after it.

## >_ Where the data comes from

StackWatch reads public, keyless sources and matches them against your stack.

| Source | What it tells you |
| --- | --- |
| [CISA Known Exploited Vulnerabilities](https://www.cisa.gov/known-exploited-vulnerabilities-catalog) | Vulnerabilities attackers are exploiting right now |
| [OSV.dev](https://osv.dev) | Known vulnerabilities in open-source packages, by ecosystem and version |
| [endoflife.date](https://endoflife.date) | Release and end-of-support dates for common products |
| [MDN HTTP Observatory](https://developer.mozilla.org/en-US/observatory) | How well a website's security headers protect its visitors |

## >_ Sign-in

People will sign up with Google, GitHub or Microsoft Entra ID. StackWatch will have its own Authentik instance, used only for its public accounts, so those accounts will be kept separate from every other service.

## >_ Status

StackWatch is in early development. This repository holds the toolchain setup, the CI gates and an application skeleton: one binary with `serve`, `worker` and `agents` roles that start, serve one placeholder route and stop on a signal. There are no product features yet. This section will change as features land, and it will only describe what actually works. The research notes behind the design are in [docs/README.md](docs/README.md).

## >_ Develop

StackWatch is written in Rust. The compiler version is pinned in [`rust-toolchain.toml`](rust-toolchain.toml), with the same version in [`mise.toml`](mise.toml):

- **With rustup:** run `rustup toolchain install` in the repository. It installs Rust 1.100.1 with `rustfmt`, `clippy` and the `x86_64-unknown-linux-musl` target.
- **With mise:** run `mise install` in the repository.

Build and test with `cargo test --locked --workspace`. Run a role with `cargo run -- serve`, `worker` or `agents`; each reads its settings from environment variables, listed in [docs/runbook/configuration.md](docs/runbook/configuration.md).

`cargo run -- migrate` applies the embedded migrations and exits. Use the `sw_migrator` login on a database bootstrapped as described in the [configuration runbook](docs/runbook/configuration.md).

For PostgreSQL integration tests, set `DATABASE_URL` to a fresh, disposable PostgreSQL instance with a test superuser. Set `STACKWATCH_TEST_ROLE_PASSWORD` to a throwaway seed for the fixture login passwords, then run:

```sh
psql -X "$DATABASE_URL" -v ON_ERROR_STOP=1 -f crates/stackwatch/tests/fixtures/database_roles.sql
cargo test --locked --lib --test database -- --ignored
```

Load the roles once per test instance. SQLx creates and drops separate databases for the tests.

## >_ License

[MIT](LICENSE)

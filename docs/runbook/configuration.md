# Configuration contract

**Owner:** back-end and API engineer. **Story:** SW-010. **Code:** `crates/stackwatch/src/config.rs`.

Every role reads environment variables once at startup and validates them. A bad or missing value stops the role with exit code 2 and a message that names each variable and the rule it broke, never the value. Blank values count as unset. Names only here; values come from the environment (Kubernetes Secrets in the cluster).

| Variable | `serve` | `worker` | `agents` | Secret | Rule |
| --- | --- | --- | --- | --- | --- |
| `STACKWATCH_DATABASE_URL` | required | required | required | yes | starts with `postgres://` or `postgresql://`; each role gets its own database role |
| `STACKWATCH_PUBLIC_BASE_URL` | required | not read | required | no | the role's own public origin: `http` or `https`, host, no credentials, path or query |
| `STACKWATCH_OIDC_ISSUER` | required | not read | required | no | same origin rule |
| `STACKWATCH_LISTEN_ADDR` | optional | optional | optional | no | socket address; defaults `0.0.0.0:8080` (`serve`), `0.0.0.0:9090` (`worker`), `0.0.0.0:8081` (`agents`) |

Later stories add their names here in the same pull request that reads them.

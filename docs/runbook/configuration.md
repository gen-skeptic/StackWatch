# Configuration contract

**Owner:** back-end and API engineer. **Stories:** SW-010, SW-012. **Code:** `crates/stackwatch/src/config.rs`.

Every role reads environment variables once at startup and validates them. A bad or missing value stops the role with exit code 2 and a message that names each variable and the rule it broke, never the value. Blank values count as unset. Names only here; values come from the environment (Kubernetes Secrets in the cluster).

| Variable | `serve` | `worker` | `agents` | Secret | Rule |
| --- | --- | --- | --- | --- | --- |
| `STACKWATCH_DATABASE_URL` | required | required | required | yes | starts with `postgres://` or `postgresql://`; each role gets its own database role |
| `STACKWATCH_PUBLIC_BASE_URL` | required | not read | required | no | the role's own public origin: `http` or `https`, host, no credentials, path, query or fragment; scheme and host are lowercased and a trailing slash is dropped |
| `STACKWATCH_OIDC_ISSUER` | required | not read | required | no | copy it exactly from the provider's discovery document (the `issuer` field), including case and trailing slash; it is kept exactly as given, because it is compared byte for byte with the `iss` claim: a path and trailing slash are allowed (Authentik: `https://<host>/application/o/<slug>/`); `https`, or `http` on loopback only; no credentials, query, fragment or whitespace |
| `STACKWATCH_LISTEN_ADDR` | optional | optional | optional | no | socket address; defaults `0.0.0.0:8080` (`serve`), `0.0.0.0:9090` (`worker`), `0.0.0.0:8081` (`agents`); the worker has no public listener, so this is its internal one |
| `STACKWATCH_INTERNAL_LISTEN_ADDR` | optional | not read | optional | no | socket address for `/healthz` and `/metrics` only; defaults `0.0.0.0:9091` (`serve`), `0.0.0.0:9092` (`agents`); must differ from `STACKWATCH_LISTEN_ADDR`. Never publish it through Pangolin; the network policy admits the monitoring namespace only |
| `STACKWATCH_TRUSTED_PROXIES` | optional | not read | optional | no | comma-separated IP addresses or CIDR ranges (`10.42.0.0/16, fd00:1::/64`) of the proxy hops whose `X-Forwarded-For` is believed. Default empty: trust nobody, so every visitor's rate-limit key is the proxy's address (one shared bucket) |

`STACKWATCH_DATABASE_URL` is validated but not connected until SW-013, so a dummy `postgres://` value works for local runs.

Later stories add their names here in the same pull request that reads them.

## >_ Client address and rate-limit key

`serve` and `agents` attribute each request to a client address (code: `crates/stackwatch/src/web/client_ip.rs`).

- If the TCP peer is **not** in `STACKWATCH_TRUSTED_PROXIES`, the peer address is used and every forwarded header is ignored.
- When the peer is trusted, the extractor reads `X-Forwarded-For` from the right. It skips trusted addresses, uses the first untrusted address it finds, and ignores entries to the left of that address.
- The extractor falls back to the peer address if the header is missing, all addresses are trusted, a header value cannot be read as text, or the scan encounters an invalid IP before finding the first untrusted address. Visitors then share the proxy's bucket.
- `X-Real-IP` and `Forwarded` are never read.

IPv4-mapped IPv6 peers and proxy ranges are matched as IPv4. For example, `::ffff:192.0.2.0/120` matches the same addresses as `192.0.2.0/24`.

DevOps: list exactly the proxy hops between the visitor and the pod (the Newt connector pods and, if the SW-005 deployment check shows Pangolin's own address in the header, that address). Do not list a wide range such as `0.0.0.0/0`. Leave it empty until the SW-005 deployment check confirms the hops and verifies that the proxy chain sets or appends the observed client address.

## >_ Internal listener

`/healthz` (liveness: the process answers, nothing else is checked) and `/metrics` (Prometheus text) are served only on the internal listener. `/readyz` joins them in SW-013. Every role reports `stackwatch_build_info{role,version}`. The `serve` and `agents` roles also report `stackwatch_http_requests_total{class}` for responses from their public listener.

On SIGTERM or Ctrl+C, the role stops accepting connections on its listeners and gives in-flight requests up to 25 seconds to finish (`DRAIN_DEADLINE` in `roles/mod.rs`). Process exit closes any connections still open. Keep `terminationGracePeriodSeconds` above that (the Kubernetes default of 30 works).

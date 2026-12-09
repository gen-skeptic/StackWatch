# Configuration contract

**Owner:** back-end and API engineer. **Stories:** SW-010, SW-012, SW-013, SW-014. **Code:** `crates/stackwatch/src/config.rs`, `crates/stackwatch/src/logging.rs`.

Every role reads environment variables once at startup and validates them. A bad or missing value stops the role with exit code 2 and a message that names each variable and the rule it broke, never the value. Blank values count as unset. Names only here; values come from the environment (Kubernetes Secrets in the cluster).

| Variable | `serve` | `worker` | `agents` | Secret | Rule |
| --- | --- | --- | --- | --- | --- |
| `STACKWATCH_DATABASE_URL` | required | required | required | yes | valid `postgres://` or `postgresql://` connection URL; each role gets its own database role |
| `STACKWATCH_PUBLIC_BASE_URL` | required | not read | required | no | the role's own public origin: `http` or `https`, host, no credentials, path, query or fragment; scheme and host are lowercased and a trailing slash is dropped |
| `STACKWATCH_OIDC_ISSUER` | required | not read | required | no | copy it exactly from the provider's discovery document (the `issuer` field), including case and trailing slash; it is kept exactly as given, because it is compared byte for byte with the `iss` claim: a path and trailing slash are allowed (Authentik: `https://<host>/application/o/<slug>/`); `https`, or `http` on loopback only; no credentials, query, fragment or whitespace |
| `STACKWATCH_OIDC_CLIENT_ID` | optional pair | not read | not read | no | confidential Authentik client ID for this web origin |
| `STACKWATCH_OIDC_CLIENT_SECRET` | optional pair | not read | not read | yes | store the confidential client secret in the web role's Kubernetes Secret |
| `STACKWATCH_LISTEN_ADDR` | optional | optional | optional | no | socket address; defaults `0.0.0.0:8080` (`serve`), `0.0.0.0:9090` (`worker`), `0.0.0.0:8081` (`agents`); the worker has no public listener, so this is its internal one |
| `STACKWATCH_INTERNAL_LISTEN_ADDR` | optional | not read | optional | no | socket address for `/healthz`, `/readyz` and `/metrics` only; defaults `0.0.0.0:9091` (`serve`), `0.0.0.0:9092` (`agents`); must differ from `STACKWATCH_LISTEN_ADDR`. Never publish it through Pangolin; the network policy admits the monitoring namespace only |
| `STACKWATCH_TRUSTED_PROXIES` | optional | not read | optional | no | comma-separated IP addresses or CIDR ranges (`10.42.0.0/16, fd00:1::/64`) of the proxy hops whose `X-Forwarded-For` is believed. Default empty: trust nobody, so every visitor's rate-limit key is the proxy's address (one shared bucket) |

Later stories add their names here in the same pull request that reads them.

## >_ Web sign-in

With both client variables set, `serve` requires an HTTPS public origin and shows the sign-in action. Register the exact redirect URL by appending `/auth/callback` to `STACKWATCH_PUBLIC_BASE_URL`. The confidential provider advertises authorization code with S256 PKCE and uses an RSA signing key with RS256. The discovery, token and key endpoints share the configured issuer origin. Configure only `openid` and the approved `profile` mapping for this client. Keep passwords, upstream tokens and sign-in email in Authentik. Map each environment to its own client and restrict staging admission at the provider.

App sign-out revokes the session and clears browser cache and storage. The sign-out page continues to the provider's bare end-session endpoint when discovery supplies one on the issuer origin. Set a dedicated Authentik invalidation flow that signs the user out and returns them to the fixed StackWatch home URL. Verify the return route through the browser. StackWatch discards the ID token after sign-in.

The web process allows eight sign-in starts per client address and 60 per replica in a rolling minute. Requests above either limit receive HTTP 429 with `Retry-After`. Verify the proxy chain before exposing sign-in so the trusted proxy rules attribute each request to its client. Requests without a known address share a single limit.

With sign-in enabled, the web role purges expired sessions and inventory previews on startup and every 24 hours. Preview confirmations expire after ten minutes. A temporary cleanup failure records the `session_cleanup_failed` event without database details and retries after five minutes.

Signed-in users land on `/stack`. Until the alert address is verified, the workspace allows one new stack and 50 saved versions. The Web role stores parsed previews in PostgreSQL and applies them using a one-time confirmation token tied to the current session and stack. Supported uploads and pasted input include Docker Compose, Kubernetes workload manifests, npm manifests, and npm lockfiles. The import preview displays the reconciliation details. Existing manually added entries are retained. Simple workspace forms have a 4 KiB limit and a five-second transfer deadline. A rolling minute allows 120 write attempts per account, 240 per validated address and 600 per Web replica. Requests with no validated address share a limit.

## >_ Worker integrations

Set `STACKWATCH_MONITORING_ENABLED=true` on Worker to enable catalog polling and matching. Set the same flag on Web to enable **Run check now** for stack owners and editors. The button queues the stack's saved software for evaluation against the local catalog, with a five-minute cooldown per stack. Mount a writable scratch volume of at least 512 MiB for `STACKWATCH_MONITORING_SCRATCH_DIR`. The Worker reads published data from `storage.googleapis.com`, `www.cisa.gov`, and `endoflife.date`.

Set `STACKWATCH_SMTP_RELAY`, `STACKWATCH_SMTP_USERNAME`, `STACKWATCH_SMTP_PASSWORD`, `STACKWATCH_SMTP_SENDER` and `STACKWATCH_WEB_ORIGIN` together to enable mail. Keep the SMTP username and password in Secrets. The mailer uses authenticated implicit TLS on TCP 465, and notification links use the HTTPS Web origin. Verify the alert delivery channel in staging against the approved SMTP relay.

Set `STACKWATCH_SITE_GRADING_ENABLED=true` on Web and Worker after allowing the Worker's fixed public DNS resolver and HTTP Observatory endpoints. Web displays the DNS setup instructions even when checks are disabled.

For an installation with restricted egress, set `STACKWATCH_WORKER_HTTPS_PROXY` on Worker to the HTTP origin of a trusted CONNECT proxy. Allow only TCP 443 to the providers used by enabled features. Catalog refresh uses `storage.googleapis.com`, `www.cisa.gov` and `endoflife.date`. Site verification and grading use `cloudflare-dns.com` and `observatory-api.mdn.mozilla.net`. Finding explanations use `openrouter.ai`. The clients validate each provider's TLS certificate through the tunnel.

To enable **Explain finding**, apply the finding explanation migration and give Web and Worker the same `STACKWATCH_AI_JOB_KEY` from a Kubernetes Secret. Use 32 cryptographically random bytes encoded as URL-safe base64 without padding. This key encrypts individual members' OpenRouter credentials while their requests are queued. Omit it from both roles to disable the feature. Coordinate any rotation across both roles and allow running requests to finish before rotating. A queued request encrypted by the old key will require a fresh submission.

Each member enters an OpenRouter API key and a model ID on a finding. StackWatch sends the advisory identifier or public release cycle, finding category, public data source and the published title when available. The Worker clears the encrypted key from the live queue on claim and makes a single attempt. OpenRouter charges, if any, go to the member's account. Members can check status on the finding page and verify recommendations against the linked source.

Explanations and stack recommendations allow up to 10,000 output tokens, including reasoning, and wait up to 240 seconds. Match review also allows 10,000 output tokens. Apply migration 24 before deploying these budgets and the expanded result storage. Completed prose from a token-limited response is labeled incomplete. A response with only reasoning reports that the output budget was exhausted. The running job lease is 300 seconds. Requests make one provider call.

The same key configuration enables stack recommendations and match review. A stack recommendation sends aggregate check counts. Match review sends the selected software's reported name and version plus locally identified catalog candidates. The preview must still match the data when submitted. The Worker asks Ministral 3B to select a candidate or return no match, caps the completion at 10,000 tokens, and leaves the saved observation intact. The shared job queue limits a member to one active request across all three actions.

Set `STACKWATCH_ARCH_REPOSITORY_ENABLED=true` on Worker and allow HTTPS to `geo.mirror.pkgbuild.com` through its scoped proxy to enable Arch repository version comparisons. The Worker downloads bulk public metadata for the official x86-64 core, extra and multilib repositories. The app shows newer repository versions for matching names from Arch device imports. These comparisons use public repository versions and leave package advisory coverage separate.

Scrape each role's internal `/metrics` endpoint. Worker metrics cover source freshness and availability, match-queue age and depth, SMTP send failures, and the most recent orphan-check outcome. The Web and Agents roles report OIDC discovery failures. Configure routing, the external heartbeat and uptime checks, and the backup and restore rehearsal in GitOps before production rollout.

## >_ Deletion and orphan checks

Set `STACKWATCH_AUDIT_PEPPER` and `STACKWATCH_UNENROLL_PATH` on Web together after verifying the configured Authentik flow. The pepper is a Secret. Closing an account requires fresh authentication and confirms the closed session before referring the user to Authentik.

Run `stackwatch orphan-check` with the `sw_orphan` database URL, exact `STACKWATCH_OIDC_ISSUER`, `STACKWATCH_ORPHAN_TOKEN`, verified `STACKWATCH_ORPHAN_SUBJECT_FIELD`, `STACKWATCH_ORPHAN_EXCLUDED_GROUPS` (two comma-separated UUIDs), and `STACKWATCH_IMAGE_REVISION`. Use dry-run until the Authentik permission boundary, subject mapping, identity count and candidate guards are verified. Apply mode is enabled only by the explicitly configured `STACKWATCH_ORPHAN_APPLY=true`.

## >_ Agents configuration

Use the separate administrator OIDC client and the `sw_agents` database URL. Set `STACKWATCH_AGENT_DEFINITIONS` to a mounted read-only JSON file, `STACKWATCH_AGENT_MODELS` to the comma-separated pinned model IDs, `STACKWATCH_AGENT_DAILY_TOKENS` to the approved limit, and `STACKWATCH_ANTHROPIC_API_KEY` to the scoped workspace credential. Each definition includes `slug`, `name`, `model`, `description`, `system` and allowed repository path prefixes in `paths`. Disabling the settings closes Agents access. Only reviewed public repository text is available as chat context. The service records proposals for review.

## >_ Migration Job

`stackwatch migrate` reads only `STACKWATCH_DATABASE_URL` and exits after applying the embedded migrations. Give this command the `sw_migrator` database URL. Exit code 0 means the schema is current for the binary. Exit code 1 means connection or migration failure. Invalid configuration exits with code 2.

The migration connection has a five-second connection deadline. Its PostgreSQL session limits each lock wait to five seconds, including the SQLx migration lock, and each statement to 30 seconds. Timeout failures log a fixed reason with no connection or statement details. Set a Kubernetes Job deadline and bounded retries to cap the overall run, including reconnects and backoff.

The database TLS client uses rustls with AWS-LC and the container's trust store. For a private CA, configure `sslmode=verify-full` and point the URL's `sslrootcert` parameter at the mounted CA certificate.

Run the image's Job before rolling out its serving roles. For an application rollback, rerun the previous image's Job and roll out that image. Later successful migrations stay in place. The older Job still validates the checksums it knows and rejects any partially applied migration.

The workspace introduces additive migration 6. Roll back the application image with migration 6 still applied so saved inventory remains available when the workspace image returns.

Provision `sw_migrator`, `sw_web`, `sw_worker` and `sw_agents` outside StackWatch before running the Job. The dedicated database belongs to `sw_migrator`, which has `BYPASSRLS` and can create objects in `public` without superuser, `CREATEDB` or `CREATEROLE`. Run the first migration as this role so it owns `public._sqlx_migrations`.

The schema baseline (SW-020) gives the three serving roles `USAGE` on `public` and `SELECT (version, success)` on the ledger for readiness. It revokes database `TEMP` from `PUBLIC` and removes the default `PUBLIC` execute privilege on new functions owned by `sw_migrator`. Leave database `TEMP` and schema creation ungranted for runtime logins. Provision the production-only `sw_orphan` login separately when needed. It has no access to the ledger.

## >_ Client address and rate-limit key

`serve` and `agents` attribute each request to a client address (code: `crates/stackwatch/src/web/client_ip.rs`).

- If the TCP peer is **not** in `STACKWATCH_TRUSTED_PROXIES`, the peer address is used and every forwarded header is ignored.
- When the peer is trusted, the extractor reads `X-Forwarded-For` from the right. It skips trusted addresses, uses the first untrusted address it finds, and ignores entries to the left of that address.
- The extractor falls back to the peer address if the header is missing, all addresses are trusted, a header value cannot be read as text, or the scan encounters an invalid IP before finding the first untrusted address. Visitors then share the proxy's bucket.
- `X-Real-IP` and `Forwarded` are never read.

IPv4-mapped IPv6 peers and proxy ranges are matched as IPv4. For example, `::ffff:192.0.2.0/120` matches the same addresses as `192.0.2.0/24`.

DevOps: list exactly the proxy hops between the visitor and the pod (the Newt connector pods and, if the SW-005 deployment check shows Pangolin's own address in the header, that address). Do not list a wide range such as `0.0.0.0/0`. Leave it empty until the SW-005 deployment check confirms the hops and verifies that the proxy chain sets or appends the observed client address.

## >_ Internal listener

`/healthz`, `/readyz` and `/metrics` are served only on the internal listener. `/healthz` checks that the process answers. `/readyz` returns 200 if PostgreSQL records every migration the binary requires as successful, including when newer successful migrations are present. It returns 503 if the database or ledger is unavailable, a required migration is missing, or any migration is marked unsuccessful. The check has a one-second deadline, with a 900 ms PostgreSQL statement deadline on its read-only pool.

Every serving role reports `stackwatch_build_info{role,version}`. The `serve` and `agents` roles also report `stackwatch_http_requests_total{class}` for responses from their public listener.

On SIGTERM or Ctrl+C, the role stops accepting connections on its listeners and gives in-flight requests up to 25 seconds to finish (`DRAIN_DEADLINE` in `roles/mod.rs`). Process exit closes any connections still open. Keep `terminationGracePeriodSeconds` above that (the Kubernetes default of 30 works).

## >_ Application logs

All four commands write one JSON object per application event to stdout. Each event has a UTC timestamp, a level, an event name and the role. Serving roles emit `listening` after binding every listener, and `stopping` and `stopped` during graceful shutdown. The one-shot job reports `migrations_applied` on success or `migration_failed` on failure. The `configuration_invalid` event names the variables and rules that failed validation.

`request_completed` covers responses on the public and internal listeners. It includes the HTTP status, elapsed milliseconds until the response is ready, and a server-generated `request_id` used only in the application. StackWatch sends no request ID header. The application event filter is fixed. `RUST_LOG` cannot enable dependency logs, and `RUST_BACKTRACE` cannot add panic text or backtraces.

A background thread writes stdout from a queue of up to 1,024 events. A full queue drops each newly submitted event, including lifecycle events. Shutdown waits up to 250 ms for the writer to flush, then exits with any remaining events discarded. An unavailable sink also discards events. HTTP requests and shutdown continue while stdout is stalled.

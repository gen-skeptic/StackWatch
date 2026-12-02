# Hosting and delivery for StackWatch

Retrieved 2026-12-01. Author: Viktor (`dio-platform-devops-engineer`, AI agent). Task card STACKWATCH-P09-R05-hosting. Feeds architecture (P09 step 3).

This note is generic on purpose: no hostnames, addresses, identifiers or names of other services. Nothing here was run, applied or measured, and no cluster, account or private repository was read. "Verified" means read in official docs, source or a public API response today. "Unverified" means no source found, so a lab test must prove it. Versions are the latest at retrieval.

## >_ Summary

- **Isolation is feasible on k3s without changing the CNI.** k3s ships an embedded network policy controller, so a dedicated namespace with default-deny ingress and egress will be enforced, provided the cluster still uses it (see section 1).
- **Plain NetworkPolicy cannot allow a hostname.** It only matches labels and IP ranges. The four data sources sit behind third-party networks, so a strict per-host egress list needs an egress proxy or Cilium. We recommend a two-step plan: internet-only egress that excludes every private range now, a hostname-allowing proxy later.
- **The Rust image is a good fit for the restricted Pod Security Standard.** Read-only root filesystem and no service-account token are extra hardening, not part of that standard.
- **CloudNativePG is the better database option, but its backup path has changed.** Built-in object-store backup is deprecated and is removed from 1.32.0. Use the Barman Cloud plugin, which needs cert-manager.
- **SHA-256 git is no longer a blocker for checkout.** `actions/checkout` v6.0.3 and later detect it. The testing note [10-testing-and-ci.md](10-testing-and-ci.md) (section 6) holds the full action-by-action table; this note adds three data points and does not repeat it.
- **The identity provider is a separate Authentik instance with its own namespace and database, and NetworkPolicy keeps it away from everything else** (section 7).
- **A deploy key alone cannot open the promotion pull request.** It authenticates git over SSH. A GitHub App token is the documented recommendation (section 6).

## >_ 1. Namespace isolation and NetworkPolicy

### What enforces it

| Question | Answer | Source | Status |
| --- | --- | --- | --- |
| Does k3s enforce NetworkPolicy by default? | Yes. "K3s includes an embedded network policy controller", built on kube-router's netpol library. `--disable-network-policy` turns it off. | [k3s networking services](https://docs.k3s.io/networking/networking-services#network-policy-controller) | Verified |
| Is it still on in this cluster? | Not known. If the cluster runs another CNI, k3s advises setting `--disable-network-policy` to avoid conflicts. | [k3s basic network options](https://docs.k3s.io/networking/basic-network-options) | Unverified: check first |
| Does a policy do anything without a controller? | No. "Creating a NetworkPolicy resource without a controller that implements it will have no effect." | [Kubernetes: Network Policies](https://kubernetes.io/docs/concepts/services-networking/network-policies/) | Verified |
| Can vanilla NetworkPolicy allow a hostname? | **No.** A peer is a `podSelector`, a `namespaceSelector` or an `ipBlock` (CIDR). The API has no FQDN field. | same page | Verified |
| What can a policy not stop? | Traffic to and from the node a pod runs on is always allowed, and pods cannot block access from their resident node. | same page, "What you can't do" | Verified |
| Is anything logged when a policy blocks? | The API cannot log blocked connections. | same page | Verified |

The last two matter: a compromised pod can still reach its own node's listeners, and a dropped connection leaves no log. Pair the policies with node firewalling and with application-level logging of failed outbound calls.

**Lab test to run before relying on it (not run).** Apply a default-deny policy in a scratch namespace, then show that a pod cannot reach a second pod and cannot reach a public address. If both still succeed, the controller is not enforcing.

### Policy set (Proposed)

One namespace, labelled for the restricted standard (section 2). Label values below are placeholders.

```yaml
# 1. Deny everything for every pod, both directions.
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: { name: default-deny-all }
spec: { podSelector: {}, policyTypes: [Ingress, Egress] }
---
# 2. Ingress only from the Newt connector pods, only to the app port.
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: { name: allow-ingress-from-newt }
spec:
  podSelector: { matchLabels: { app.kubernetes.io/name: stackwatch } }
  policyTypes: [Ingress]
  ingress:
    - from:
        - namespaceSelector: { matchLabels: { kubernetes.io/metadata.name: <newt-namespace> } }
          podSelector: { matchLabels: { app.kubernetes.io/name: <newt-pod-label> } }
      ports: [{ protocol: TCP, port: 8080 }]
---
# 3. DNS to the cluster resolver only.
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: { name: allow-egress-dns }
spec:
  podSelector: {}
  policyTypes: [Egress]
  egress:
    - to:
        - namespaceSelector: { matchLabels: { kubernetes.io/metadata.name: kube-system } }
          podSelector: { matchLabels: { k8s-app: kube-dns } }
      ports: [{ protocol: UDP, port: 53 }, { protocol: TCP, port: 53 }]
---
# 4. PostgreSQL inside the namespace, and the public HTTPS destinations.
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: { name: allow-egress-app }
spec:
  podSelector: { matchLabels: { app.kubernetes.io/name: stackwatch } }
  policyTypes: [Egress]
  egress:
    - to: [{ podSelector: { matchLabels: { cnpg.io/cluster: <db-cluster> } } }]
      ports: [{ protocol: TCP, port: 5432 }]
    - to:
        - ipBlock:
            cidr: 0.0.0.0/0
            except: [10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10, 169.254.0.0/16]
      ports: [{ protocol: TCP, port: 443 }]
```

The DNS block follows the Kubernetes docs example. Confirm the resolver pod label on the target cluster, and that the database pod label (`cnpg.io/cluster`) matches the operator version; neither was checked. Add `::/0` with the IPv6 private ranges (`fc00::/7`, `fe80::/10`) excluded if the cluster is dual-stack.

**Database pods need their own rules.** CloudNativePG documents that the operator must reach every cluster pod on ports 8000 and 5432, and that pods must reach each other ([networking](https://cloudnative-pg.io/documentation/current/networking/)). With default-deny in the database namespace, add an ingress rule from the operator namespace, and from the app pods on 5432.

### The egress problem, stated plainly

The app must reach: DNS; PostgreSQL; the public sign-in host of the dedicated identity instance; the four data sources over HTTPS; the GitHub API and the Anthropic API (admin Agents page). Only some have addresses you can list.

| Destination | Can we list its addresses? | Source |
| --- | --- | --- |
| DNS, PostgreSQL | Yes, by label inside the cluster | section above |
| Sign-in host (the dedicated identity instance, section 7) | Probably one fixed public address, the front door that serves it; allow it as a /32 once confirmed | Unverified: confirm the address is static |
| Anthropic API | Yes. Anthropic publishes fixed inbound ranges and says they "will not change without notice". | [IP addresses](https://platform.claude.com/docs/en/api/ip-addresses) |
| GitHub API | Partly. `GET /meta` lists ranges, but "you must always query the API directly to get the latest values", so a static copy goes stale. | [REST meta](https://docs.github.com/en/rest/meta/meta) |
| The four data sources | **Unknown.** We did not find a published address list for any of them, and public sites commonly sit behind shared edge networks. | Unverified |

### Options

| Option | How | Cost and risk | Realistic? |
| --- | --- | --- | --- |
| **A. CIDR allow lists** | `ipBlock` for each published range; a small job refreshes the GitHub ranges | Breaks silently when a source moves. Fails closed, so a feed goes stale and the alerting itself fails | For the sign-in host, Anthropic, GitHub: yes. For the four sources: no |
| **B. Egress proxy** | A small forward proxy in its own namespace with a hostname allow list. The app sets `HTTPS_PROXY`. The app policy allows egress only to the proxy; the proxy policy allows 443 out | One more component to patch and monitor, and it holds the trust. The Rust client's proxy module reads `NO_PROXY` from the environment ([reqwest source](https://github.com/seanmonstar/reqwest/blob/master/src/proxy.rs)); that `HTTPS_PROXY` is honoured by default is not confirmed here | **Yes**, and the only route to a hostname list on the current CNI |
| **C. Cilium** | `toFQDNs` rules, `matchName` per host, plus a DNS rule ([Cilium DNS policy guide](https://docs.cilium.io/en/stable/security/dns/)) | Needs Cilium as the CNI. On k3s that means starting with `--flannel-backend=none` and `--disable-network-policy` ([k3s](https://docs.k3s.io/networking/basic-network-options)), a cluster-wide change that touches every other app | Only if Cilium is already the CNI. Otherwise no |

**Recommendation.** Step 1 (now): the policy set above. Egress is HTTPS to the public internet only, with the cluster, the LAN and other private ranges excluded, so a compromised pod cannot reach other services in the cluster or on the network. That is the large win, and it needs no extra component. Step 2 (when affordable): add option B to turn "any public host" into "these hosts". Option A for the sign-in host, Anthropic and GitHub can replace the generic rule as soon as the ranges are known, but the generic rule stays for the four feeds until B exists.

**Residual risk to accept in writing:** until B exists, a compromised pod could send data to any public HTTPS host. Section 2 and the application's own hardening limit what it could send.

## >_ 2. Pod hardening

The restricted Pod Security Standard requires: only the listed volume types (no `hostPath`); `allowPrivilegeEscalation: false`; `runAsNonRoot: true`; `runAsUser` not 0; a seccomp profile of `RuntimeDefault` or `Localhost`; and containers that drop `ALL` capabilities (only `NET_BIND_SERVICE` may be added back) ([Pod Security Standards](https://kubernetes.io/docs/concepts/security/pod-security-standards/)). The pages we read do not list `readOnlyRootFilesystem` or `automountServiceAccountToken` as controls of any profile (searched the page text; Verified for the text read).

| Control | Setting | In the standard? |
| --- | --- | --- |
| Enforce at namespace level | `pod-security.kubernetes.io/enforce: restricted` label on the namespace, plus `audit` and `warn` | Mechanism |
| Non-root, no escalation, caps dropped, seccomp | Pod and container `securityContext` as below | Yes |
| Read-only root filesystem | `readOnlyRootFilesystem: true`; give `/tmp` an `emptyDir` if needed | No, extra |
| No API token in the pod | `automountServiceAccountToken: false` on the ServiceAccount and the pod; "the Pod spec takes precedence" ([Kubernetes docs](https://kubernetes.io/docs/tasks/configure-pod-container/configure-service-account/)) | No, extra |
| Resource limits | Requests and limits on every container | No, extra |

```yaml
spec:
  automountServiceAccountToken: false
  securityContext:
    runAsNonRoot: true
    runAsUser: 10001
    seccompProfile: { type: RuntimeDefault }
  containers:
    - name: stackwatch
      securityContext:
        allowPrivilegeEscalation: false
        readOnlyRootFilesystem: true
        capabilities: { drop: ["ALL"] }
```

The repository already targets `x86_64-unknown-linux-musl` ([README](../../README.md)), so a static binary in a minimal image with no shell is possible. A read-only filesystem then costs nothing. Setting `automountServiceAccountToken: false` also means the app cannot call the Kubernetes API even if compromised, and the app has no reason to.

## >_ 3. PostgreSQL: CloudNativePG or a StatefulSet

| | CloudNativePG operator | Single StatefulSet |
| --- | --- | --- |
| Backups | Physical backup plus WAL archiving. Native object-store backup is deprecated from 1.26 and is removed from 1.32.0 (per the docs, 1.31 will be the last minor release with it; 1.31 is at release candidate 1 at retrieval). The supported path is the Barman Cloud plugin, or volume snapshots if the storage class supports them ([backup](https://cloudnative-pg.io/documentation/current/backup/)) | We write and test it ourselves. CloudNativePG's own docs call `pg_dump` logical backups "not suitable for business continuity" (same page) |
| Restore | Declarative recovery into a new cluster | Manual procedure |
| Upgrades, failover | Handled by the operator; a one-instance cluster still gets managed restarts | Manual |
| Blast radius | A cluster-wide operator and its CRDs, shared by every database in the cluster | Contained in the namespace |
| Dependencies | The plugin needs CloudNativePG 1.30 or later and cert-manager ([plugin install](https://github.com/cloudnative-pg/plugin-barman-cloud/blob/main/web/docs/installation.mdx)); the plugin must sit in the operator's namespace | None |
| Current releases | CloudNativePG v1.30.2 (2026-11-17); plugin v0.16.0 (2026-11-09) ([releases](https://github.com/cloudnative-pg/cloudnative-pg/releases)) | n/a |

**Recommendation.** Use CloudNativePG with a single instance if the operator already runs in the cluster; adding a cluster-wide operator for one small app is not worth it otherwise. In that case, use a StatefulSet only if backups to object storage are also scripted, and prove a restore before launch either way. The restore drill is part of the release handoff, not an extra.

Backups mean egress from the database pods to an object store. That store is a decision (Erich, below) because it changes the namespace policies, and the backup itself must be encrypted and kept in a different failure domain from the node disks. Which object store the cluster already has is unknown.

## >_ 4. Secrets: SOPS with age in Flux

Verified from the [Flux SOPS guide](https://fluxcd.io/flux/guides/mozilla-sops/):

- age is recommended over OpenPGP. Generate a key with `age-keygen`; store the private key in a Kubernetes Secret whose key name ends in `.agekey`.
- Encrypt only the secret values: `--encrypted-regex '^(data|stringData)$'`, so the file stays reviewable.
- The Flux `Kustomization` sets `decryption.provider: sops` and a `secretRef` to the key Secret.

Rules for StackWatch (Proposed):

- Secrets live only in the **private** GitOps repository. The public repository carries names, defaults and which environment needs what, never values.
- Secrets to provision, by name only: database credentials, the OIDC client secret, the session-signing key, the Anthropic API key, the GitHub App ID and private key for the Agents page (the App is installed on this repository only, with Contents and Pull requests write, per [07](07-agent-console.md)); the agent-definitions Secret (07, option A; one Secret per agent if the knowledge folders are large); and the web-push (VAPID) private key ([09](09-pwa.md)). The App's private key is the long-lived secret, so it lives only in the StackWatch namespace.
- Use a separate age key for this app, and a `.sops.yaml` rule that scopes it by path, so one leaked key does not open every app's secrets. Whether a `Kustomization` can read a key Secret from another namespace is Unverified; test it.
- The age private key is created by hand once, never committed, and backed up offline. Losing it loses every secret in the repository.
- Rotation: `sops updatekeys` after a key change, then rotate the secret values themselves.

## >_ 5. GitHub Actions on a SHA-256 repository

The full per-action table is in [10-testing-and-ci.md, section 6](10-testing-and-ci.md). We re-checked its main claims from primary sources and add three points.

| Check | Result today | Source |
| --- | --- | --- |
| Our repository reports `sha256` | `{"hash_algorithm":"sha256"}` from the public endpoint; the default-branch commit ID is 64 hex | [REST docs](https://docs.github.com/en/rest/repos/repos#get-the-hash-algorithm-for-a-repository) (called anonymously) |
| `actions/checkout` supports it | Yes, from v6.0.3 (2026-06-02, "Fix checkout init for SHA-256 repositories"). The code reads a 40- or 64-hex commit, else calls the hash-algorithm endpoint, then runs `git init --object-format=sha256`. Latest is v7.0.1. Issue #1843 stays open | [changelog](https://github.com/actions/checkout/blob/main/CHANGELOG.md), [source](https://github.com/actions/checkout/blob/main/src/github-api-helper.ts), [#1843](https://github.com/actions/checkout/issues/1843) | 
| `docker/metadata-action` | No 40-character assumption found. `type=sha` is the first 7 characters by default; `DOCKER_METADATA_SHORT_SHA_LENGTH` changes it. The revision label carries the full value | [source](https://github.com/docker/metadata-action/blob/master/src/meta.ts) (read, not run) |
| BuildKit git context | **New:** BuildKit's current `master` source sets a SHA-256 flag when the checksum is 64 characters and passes `--object-format=sha256`. We do not know which released BuildKit includes this, so do not depend on it. Use `context: .` as the testing note ([10-testing-and-ci.md](10-testing-and-ci.md)) recommends | [source.go](https://github.com/moby/buildkit/blob/master/source/git/source.go) |
| Attestation | `gitCommit` is copied from the OIDC `sha` claim as a string, with no length check seen | [provenance.ts](https://github.com/actions/toolkit/blob/main/packages/attest/src/provenance.ts) (read, not run) |

**Verified:** checkout support, the repository's hash algorithm. **Read in source, not run:** metadata-action, BuildKit master, attestation. **Unverified:** Dependabot, dependency review, SARIF upload (the testing note's list, [10-testing-and-ci.md](10-testing-and-ci.md)). One smoke run (the testing note's workflow) settles all of these; run it before the release pipeline is built.

Two cautions. The image digest (`sha256:…`) and the git object format (`sha256`) share a name and nothing else; a 64-hex git ID is not an image digest. And never use `GIT_DEFAULT_HASH=sha256` as a workaround: the testing note ([10-testing-and-ci.md](10-testing-and-ci.md)) records that it broke SHA-1 submodules.

The private GitOps repository is separate, and the Flux source controller never clones this one. Whether Flux can read a SHA-256 repository is Unverified, and the git library it relies on has open SHA-256 issues ([go-git #706](https://github.com/go-git/go-git/issues/706)). Keep the GitOps repository on SHA-1.

## >_ 6. Image delivery and promotion

```
build (GitHub Actions) -> image in GHCR, by digest -> attestation
   -> promotion PR in the private GitOps repo (digest only) -> review -> merge
   -> Flux applies -> Newt pods carry traffic -> Pangolin serves the public URL
```

**Build and publish.** Build with `context: .`, push to GHCR and capture the digest from the build step. Attest with `actions/attest` (v4.2.2; `actions/attest-build-provenance` is now a wrapper), passing the image name and digest with `push-to-registry: true`. The job needs `id-token: write`, `attestations: write` and `packages: write`. A public repository signs with the public Sigstore instance ([README](https://github.com/actions/attest-build-provenance/blob/main/README.md)), so the signing record is public; this is fine for a public product. Verify before promoting with `gh attestation verify` ([docs](https://cli.github.com/manual/gh_attestation_verify)).

**Registry visibility.** "When you first publish a package, the default visibility is private." A linked package inherits the repository's permissions, and public images can be pulled anonymously ([GHCR docs](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry)). Make the package public once so the cluster needs no pull secret; if Erich prefers private, add a SOPS-encrypted pull secret.

**Promotion pull request.** The workflow runs in a public repository and must write to a private one.

| Credential | What the docs say | Fit |
| --- | --- | --- |
| Deploy key | "An SSH key that grants access to a single repository"; read-only unless write is chosen; no expiry; usually no passphrase; tied to the repository, not a person ([docs](https://docs.github.com/en/authentication/connecting-to-github-with-ssh/managing-deploy-keys)). The page describes SSH use only, so opening a **pull request** (an API call) needs another token. Unverified: whether it can be limited to non-default branches | Fits if an existing release path already uses one, but it pushes a branch and cannot open the PR |
| GitHub App | GitHub: "we recommend using a GitHub App instead"; installation tokens are scoped and expire after one hour (same page). `actions/create-github-app-token` v3.4.0 mints it in the workflow | Best fit: one repository, `contents` and `pull requests` write only |

**Recommendation.** A GitHub App installed on the GitOps repository only. If an existing release path already uses a deploy key, that is a decision for Erich (below). Either way:

- Run the promotion job only on `push` to the default branch or a release tag, never on a pull request. "Secrets are not passed to the runner when a workflow is triggered from a forked repository" ([docs](https://docs.github.com/en/actions/how-tos/security-for-github-actions/security-guides/using-secrets-in-github-actions)), but do not rely on that alone. Put the credential in a protected environment with a required reviewer (environment rules not re-checked here).
- The PR changes one thing: the image digest. The GitOps repository's CI should reject any other change, check `^sha256:[0-9a-f]{64}$`, and check the image repository against an allow list.
- Pin by digest in Flux's manifests. Kustomize's `images:` transformer takes a `digest` field ([docs](https://kubectl.docs.kubernetes.io/references/kustomize/kustomization/images/)); a tag-only reference is rejected in review. A human merges the promotion PR; see "Where the human approvals sit" below.
- **Rollback** is reverting the PR. Flux then applies the previous digest. Migrations must be backward compatible (release handoff item 6), or a revert cannot be safe.
- Flux does not verify attestations on its own. Whether to add admission-time verification is not researched here.

**Where the human approvals sit.** Three points, in order. This note owns the second half of the path; the first half is in [07](07-agent-console.md) and is not redesigned here.

| Step | Who decides | What it decides | Where |
| --- | --- | --- | --- |
| 1. Admin **Approve** on the Agents page | The StackWatch admin, signed in with MFA and a fresh sign-in ([04-identity-setup.md](04-identity-setup.md), section 4.9) | Opens a code pull request on a branch; never commits to `main` | StackWatch app, public repository |
| 2. Code pull request | Required CI checks, then Erich's code-owner approval and merge; the live ruleset requires that approval on every pull request (repository admins can bypass it when merging; see [07-agent-console.md](07-agent-console.md)), and auto-merge is off at the repository level ([07-agent-console.md](07-agent-console.md)) | Code reaches `main`, which starts the build, the attestation and the promotion job | Public repository |
| 3. Promotion pull request | **A human merge by Erich** (recommended) | The new image digest reaches Flux: this is the production deployment approval | Private GitOps repository |

Which of these three counts as "approval to deploy" is open. Step 2 needs Erich's code-owner approval unless a repository admin uses the merge bypass, so Approve alone cannot reach production. If step 3 were automatic, his GitHub review of the agent's pull request would become the last human gate before production, as 07-agent-console.md describes, and his separate approval of the final deployment would be gone. We recommend a human merge at step 3, so Approve means "propose" and the merge means "ship". The end-to-end Approve-to-production path is a decision for the architect at step 3 and for Erich (decision 7).

## >_ 7. The identity instance: workloads, namespace and NetworkPolicy

Sign-in runs on a **separate Authentik instance** used only for StackWatch's public users ([04-identity-setup.md](04-identity-setup.md)). It must be reachable by StackWatch's users and by nothing else in the cluster.

| Workload | Port | Needs to reach | Reached by |
| --- | --- | --- | --- |
| Authentik server | 9000 (HTTP) | PostgreSQL; the upstream sign-in providers (Google, GitHub, Microsoft) over HTTPS; a CAPTCHA provider if one is chosen | The Newt connector pods only |
| Authentik worker | none | PostgreSQL; the SMTP provider; Authentik's release check (an outbound connection, which `AUTHENTIK_DISABLE_UPDATE_CHECK` turns off, [upgrade docs](https://docs.goauthentik.io/install-config/upgrade/)) | Nothing |
| PostgreSQL (its own CloudNativePG cluster) | 5432, 8000 | The object store for backups | Server, worker and the operator namespace |

No Redis runs: Authentik dropped it in 2025.10 ([release notes](https://docs.goauthentik.io/releases/2025.10/)). It has its own namespace with the same restricted labels and pod settings as section 2, no service-account token, its own age key (section 4), and no outposts. The port (9000) and the absence of Redis come from the Helm install docs and release notes; the chart's service names are not read here.

```yaml
# In <identity-namespace>: default deny, then four allowances.
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: { name: default-deny-all }
spec: { podSelector: {}, policyTypes: [Ingress, Egress] }
---
# Ingress to the server only from Newt (same shape as section 1, port 9000).
# Ingress to PostgreSQL from server and worker pods and the operator namespace (5432, 8000).
# Egress to DNS (as in section 1).
# Egress for server and worker to PostgreSQL pods in the namespace (5432).
---
# Egress to the public internet, HTTPS and SMTP submission, private ranges excluded.
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata: { name: allow-egress-public }
spec:
  podSelector: { matchLabels: { app.kubernetes.io/name: authentik } }
  policyTypes: [Egress]
  egress:
    - to:
        - ipBlock:
            cidr: 0.0.0.0/0
            except: [10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10, 169.254.0.0/16]
      ports: [{ protocol: TCP, port: 443 }, { protocol: TCP, port: 587 }]
```

**How StackWatch reaches it (Proposed).** Through the public sign-in host, which the app needs anyway for the browser redirect and for discovery. The app's egress rule is the single front-door address on 443 (section 1), and no rule connects the two namespaces. A direct in-cluster path would need a second policy pair and an issuer that still matches the public host; whether the app can fetch discovery that way is Unverified, so we do not use it first.

**Keeping it away from everything else.** Default-deny blocks every other namespace from reaching it and it from reaching them; the only shared pieces are the CloudNativePG operator (which needs 5432 and 8000 into the database pods, [CloudNativePG networking](https://cloudnative-pg.io/documentation/current/networking/)) and the Newt pods. The private-range exclusion keeps a compromised pod off the LAN and off the other services. Remember the limits in section 1: traffic to the node is always allowed and nothing is logged.

**Egress here is the best case for a hostname allow-list.** Its destinations are few and stable: three sign-in providers, one optional CAPTCHA provider, one mail provider and the release check. The egress proxy (option B in section 1) is easier to justify for this namespace than for StackWatch. That Authentik honours a proxy setting is Unverified.

## >_ Decisions for Erich

1. **Egress, step 1.** (a) Internet-only HTTPS excluding all private ranges (recommended); (b) add the egress proxy now; (c) move to Cilium. Recommendation: (a) now, (b) before the product is promoted widely. You should also accept in writing the residual risk named in section 1.
2. **Database.** (a) CloudNativePG, one instance, if the operator is already in the cluster (recommended); (b) a StatefulSet with scripted backups. Name the object store for backups.
3. **Promotion credential.** (a) GitHub App on the GitOps repository only (recommended); (b) a deploy key, if that is already the established release path, with the PR opened by a token. Tell us which.
4. **GHCR visibility.** (a) Public package, no pull secret (recommended); (b) private with an encrypted pull secret.
5. **Identity instance egress.** (a) Same step-1 rule as the app (recommended to start); (b) put its egress behind the hostname proxy first, since its destinations are few. Choose after the proxy is built.
6. **SHA-256 smoke run first.** Run the smoke workflow from [10-testing-and-ci.md](10-testing-and-ci.md) before building the pipeline (recommended), or build first and fix failures as they appear.
7. **Approve to production.** (a) Human merge of the promotion pull request (recommended; Approve proposes, the merge ships); (b) automate the promotion PR when CI passes and the attestation verifies, so Erich's GitHub review of the agent's pull request becomes the last human gate (as in [07-agent-console.md](07-agent-console.md)). (b) removes his separate approval of the final deployment and needs his explicit decision. The architect sets the path at step 3.

## >_ Open questions

1. Is the embedded network policy controller the one enforcing in this cluster, or has another CNI replaced it?
2. Which namespace and labels do the Newt connector pods carry, and are they shared with other workloads?
3. Is the CloudNativePG operator already installed, and which version? Is cert-manager?
4. Which object store can hold the database backups, and where does it live relative to the node disks?
5. Does the public front door that serves the sign-in host have a fixed address we can allow?
6. Can a Flux `Kustomization` read a decryption key Secret from another namespace? Is a separate age key per app practical?
7. Do the four data sources publish address ranges, or must the proxy route handle them?
8. Is the egress proxy a component the cluster already runs?
9. Does the app honour `HTTPS_PROXY` through its HTTP client by default, and does Authentik?
10. Is the CloudNativePG operator allowed to manage a second database in a separate namespace on this cluster?

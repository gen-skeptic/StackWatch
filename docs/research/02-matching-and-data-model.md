# Matching and data model

Retrieved 2026-12-01. This note feeds the architecture step. The APIs themselves are covered in [01-data-sources.md](01-data-sources.md); here we cover how StackWatch identifies software, parses what users give us, decides whether a version is affected, and stores the result.

Counts marked *measured* are ours: read-only downloads on 2026-12-01 of the [OSV exports](https://google.github.io/osv.dev/data/), the [CISA KEV feed](https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json) and the [endoflife.date v1 API](https://endoflife.date/api/v1/products/full), counted with throwaway scripts that aren't in this repo. The [method appendix](#_-method-appendix) says how to repeat each count. They are a snapshot, not a promise.

## >_ Summary

- **No identifier spans all sources.** KEV carries no CPE, purl or version, only a CVE ID, a free-text `vendorProject` and `product`, and dates ([feed](https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json), 1,810 entries, catalog 2026.11.30). We keep our own product ID and one mapping table per source.
- **KEV joins to OSV for a minority.** Only 141 of the 1,810 KEV CVEs appear in an OSV record for npm, PyPI, Go, crates.io, Maven, Packagist, RubyGems or NuGet (*measured*). Most KEV alerts will be product-level, and we must say so rather than claim the user's version is affected.
- **endoflife.date is the best crosswalk.** Its v1 API lists purl, CPE and Repology identifiers per product: 211 of 490 products have a purl, 293 a CPE, 83 a Docker image purl (*measured*).
- **Name-only fuzzy matching is unsafe.** Four of the first 25 name hits we listed paired a KEV product with the wrong endoflife.date product (see below).
- **Match locally against bulk OSV data.** It keeps users' package names off third-party servers, supports "which items does this new advisory hit", and avoids OSV's ID-only batch responses.
- **Version checks start with npm, PyPI, Go and crates.io.** Their OSV ranges map to crates we can verify. Maven, NuGet, RubyGems and Packagist need comparators we don't yet have.
- **Alert de-duplication hangs on CVE aliases.** One finding per stack item, kind and advisory group, whichever database (GHSA, PYSEC, CVE) reported it.
- **A manifest is not a version.** `package.json` gives ranges, Docker tags are not versions, and a digest gives no version at all. We label every match with its confidence.

## >_ Identifying software

| System | Example | Identifies | Carries a version? | Source |
| --- | --- | --- | --- | --- |
| purl | `pkg:npm/%40angular/animation@12.3.1` | A package in a registry or ecosystem | Yes, after `@` | [purl spec](https://github.com/package-url/purl-spec/blob/main/docs/specification/standard/Clause-5-Package-URL-Specification.md), [ECMA-427](https://ecma-international.org/publications-and-standards/standards/ecma-427/) |
| CPE 2.3 | `cpe:2.3:a:f5:nginx:*:*:*:*:*:*:*:*` | Vendor and product (part, vendor, product, version, update, edition, language, sw_edition, target_sw, target_hw, other) | Yes, one attribute | [NISTIR 7695](https://nvlpubs.nist.gov/nistpubs/Legacy/IR/nistir7695.pdf) |
| KEV | `Microsoft` / `Windows` | A vendor product as CISA names it, not a CPE | No | [KEV feed](https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json) |
| OSV package | `npm` + `lodash`; `Maven` + `group:artifact` | A package; `ecosystem` defines how `name` is read | Via `affected` ranges | [OSV schema](https://ossf.github.io/osv-schema/) |
| OSV or CVE ID | `GHSA-jfh8-c2jp-5v3q`, `CVE-2021-44228` | An advisory | n/a | [OSV schema](https://ossf.github.io/osv-schema/) |
| endoflife.date slug | `nginx`, `nodejs` | A product with release cycles (`22`, `1.31`) | Cycle names | [API v1](https://endoflife.date/api/v1/products/full) |

How they relate:

- **KEV to CVE.** KEV's only hard key is `cveID`. Other fields: vendor, product, name, dates, ransomware flag, notes, CWEs. The product is exactly "Multiple Products" in 20 of 759 distinct vendor and product pairs, and 35 pairs contain "multiple" (*measured*), so those pairs can't map to one item.
- **OSV to CVE.** `aliases` are symmetric and transitive, but only "if they affect a software component identically" ([schema](https://ossf.github.io/osv-schema/)). We saw it work: `GHSA-jfh8-c2jp-5v3q` lists `CVE-2021-44228` and the reverse ([OSV API](https://api.osv.dev/v1/vulns/GHSA-jfh8-c2jp-5v3q)). But that CVE's own OSV record has only GIT ranges and no package, so the join gives an ID, not a version answer.
- **OSV scale.** The eight ecosystems above hold 296,232 records. 225,163 of npm's 233,387 are `MAL-` malicious-package reports (*measured*, from the [npm export](https://osv-vulnerabilities.storage.googleapis.com/npm/all.zip)).
- **endoflife.date to everything.** Each product lists identifiers, for example `nginx` has `pkg:generic/nginx`, `pkg:docker`-style and distro purls, `cpe:2.3:a:f5:nginx` and a Repology name. The purl name is not always the slug (`nodejs` uses `pkg:generic/node`).
- **OSV and images.** Querying OSV for `pkg:oci/nginx@1.20` returned no vulnerabilities (*measured*), so image names can't be matched in OSV directly.

### Proposal: one canonical product, many identifiers

- `product` is the thing a user tracks. Its canonical key is a versionless, qualifier-free purl, lowercased by each type's rules: `pkg:npm/lodash` for registry packages, `pkg:generic/<name>` for products with no registry. The key never holds a version.
- `product_identifier` maps each source's own name to a product:

| Scheme | Namespace and value | How we fill it |
| --- | --- | --- |
| `osv` | ecosystem + package name | OSV's own `affected.package.purl` when present (we saw `pkg:maven/org.apache.logging.log4j/log4j-core`); otherwise derived. PyPI names are normalised per [PEP 503](https://packaging.python.org/en/latest/specifications/name-normalization/). |
| `kev` | vendor + product, as written | Curated. Many KEV pairs can point at one product (Windows has 175 KEV entries). A reviewed "no match" is stored explicitly. |
| `eol` | slug | From endoflife.date. |
| `cpe_vp` | vendor + product | The first five CPE components from endoflife.date identifiers. Used to corroborate KEV vendors, not to match versions. |
| `docker_repo` | normalised registry + repository | Seeded from endoflife.date `pkg:docker` identifiers, plus manual entries. |
| `repology` | name | Stored for later. |

### The fuzzy-name problem

Matching a KEV product to endoflife.date by normalised product name alone hit 78 of 759 pairs (*measured*). Wrong hits in the first 25 we listed: Drupal and WordPress "Core" matched API Platform (CPE product `core`), Android "Framework" matched Nuxt (`framework`), and Cisco "IOS" matched Apple iOS. Rules we propose:

1. Vendor and product must both agree. A product name alone never matches.
2. Generic names (`Core`, `Framework`, `Server`, `Multiple Products`) always go to a human.
3. Automated matches are only suggestions. A curated row (reviewer, date) is what the matcher trusts.
4. For products a user types by hand, we search rather than match: trigram search ([`pg_trgm`](https://www.postgresql.org/docs/current/pgtrgm.html)) over names and aliases, and the user picks. No candidate means the item stays `unmatched`, raises no alerts, and says so. It is re-tried when the catalog grows.

## >_ Parsing user input

All parsing is pure: no network, no file includes, no environment reads.

### package.json

| Spec form | Example | Treatment |
| --- | --- | --- |
| Exact version | `"4.17.15"` | Pinned: `version_resolved` set |
| Range | `"^4.17.0"`, `"~7.5.0"` | `version_spec` only, resolution `range` |
| Tag | `"latest"` | Unresolved |
| Alias | `"npm:lodash@4.17.15"` | Identity from the alias target |
| Git, URL, `user/repo`, `file:`, `link:` | `git+https://…`, `file:../x` | Listed as "not matched"; no registry identity |

Forms are from the [npm docs](https://github.com/npm/cli/blob/latest/docs/lib/content/configuring-npm/package-json.md). Reading `dependencies`, `devDependencies`, `optionalDependencies` and `peerDependencies` gives ranges, not what is installed. We do not call the registry to resolve them. A range alone never says "affected"; we ask for the lockfile.

### package-lock.json

- Formats: `lockfileVersion` 1 (npm 5 and 6), 2 (npm 7 and 8), 3 (npm 9 and later). Read `packages` when present, else the legacy `dependencies` ([lockfile docs](https://github.com/npm/cli/blob/latest/docs/lib/content/configuring-npm/package-lock-json.md)).
- Keys in `packages` are install paths, with `""` for the root. The package name is the part after the last `node_modules/`.
- We verified two behaviours by generating a lockfile with npm 11.20.0 in a scratch folder. An alias `"my-lodash": "npm:lodash@4.17.15"` is stored under `node_modules/my-lodash` with `name: "lodash"`, so use `name` when present. And `^22.0.0` resolved to 22.20.7 today, with transitive packages (for example `lru-cache`) appearing only in the lockfile.
- Skip entries with `link: true` and entries whose `resolved` is not a registry URL. Map `dev` and `optional` flags to a `scope` column. Yarn and pnpm lockfiles come later.

### docker-compose.yml

- Read `services.*.image` only. Services with `build` and no `image` are listed as "built locally". We don't follow `include` or `extends`; we warn that other files weren't read ([Compose spec](https://github.com/compose-spec/compose-spec/blob/main/spec.md)).
- Interpolation: resolve only an inline literal default (`${TAG:-1.2}`). A bare `${TAG}` is unresolved. `$$` is a literal dollar ([interpolation](https://github.com/compose-spec/compose-spec/blob/main/12-interpolation.md)). Anchors and `<<` merges resolve before interpolation ([fragments](https://github.com/compose-spec/compose-spec/blob/main/10-fragments.md)), so the YAML parser must expand them under a budget.
- Grammar: `name[:tag][@digest]`; tag `[\w][\w.-]{0,127}`; digest `algorithm:hex` of at least 32 hex characters; repository name at most 255 characters ([distribution/reference](https://github.com/distribution/reference/blob/main/reference.go)). Normalise a missing registry to `docker.io` and a single-component name to `library/…` ([normalize.go](https://github.com/distribution/reference/blob/main/normalize.go)).

| Image | Outcome |
| --- | --- |
| `postgres:16.4-bookworm` | `docker.io/library/postgres` maps to PostgreSQL through `pkg:docker/library/postgres`. Leading numeric tag part gives version `16.4`; `-bookworm` is kept as a note. |
| `node:22-alpine` | Node.js, release cycle `22`. End-of-life is checkable; vulnerability matching is not, because the patch level is unknown. |
| `nginx`, `nginx:latest` | Product known, version unknown. `latest` means whatever was pulled, not the newest release. |
| `nginx@sha256:…` | Product known, version impossible without reading registry metadata. We don't call registries named in user files (credentials, internal hosts). |
| `ghcr.io/acme/app:1.2.3` | No catalog identity. Stored raw, no alerts, shown as unmatched. |

Two limits we state in the product: coverage is partial (only 83 of 490 endoflife.date products have a Docker identifier, *measured*), and we can't see packages inside an image.

### Safe parsing limits

The numbers are our proposed starting points, not from a source. Tune them with real input.

| Control | Proposal |
| --- | --- |
| Size | 256 KiB for `package.json` and compose; 10 MiB for a lockfile |
| Items per import | 5,000 |
| JSON | `serde_json`, whose recursion limit is 128 ([source](https://github.com/serde-rs/json/blob/master/src/de.rs)); never disable it |
| YAML | A parser with explicit budgets for depth, nodes and alias expansion; reject multiple documents and custom tags |
| Strings | Names at most 214 characters ([npm](https://github.com/npm/cli/blob/latest/docs/lib/content/configuring-npm/package-json.md)); repository 255 and tag 128 (grammar above); versions at most 128 |
| Encoding | UTF-8 only; reject NUL bytes |
| Execution | Parse on a blocking thread with a timeout; per-user import rate limit |
| Storage | Keep parsed name and spec pairs, a SHA-256 of the input, counts and warnings. Never keep the raw file. |

## >_ Version semantics

OSV's rules ([schema](https://ossf.github.io/osv-schema/)): a version is affected if it appears in `versions` or falls inside any range of an `affected` entry whose package matches. Per range, events are processed in sorted order: `introduced` makes a version ≥ it vulnerable, `fixed` makes ≥ it safe, `last_affected` makes > it safe. `introduced: "0"` sorts before everything; a missing `limit` means no ceiling. Range types:

| Type | Ordering | Notes |
| --- | --- | --- |
| `SEMVER` | Strict SemVer 2.0 | Ranges must not overlap |
| `ECOSYSTEM` | The ecosystem's own rules | The spec says these should come with an explicit `versions` list |
| `GIT` | Commit graph | Needs the repository; doesn't replace `versions` |

What the data looks like (*measured*; non-withdrawn, non-`MAL-` `affected` entries from the [per-ecosystem exports](https://google.github.io/osv.dev/data/)):

| Ecosystem | Entries | With SEMVER | With ECOSYSTEM | ECOSYSTEM entries that list `versions` | No `fixed` or `last_affected` |
| --- | --- | --- | --- | --- | --- |
| npm | 11,347 | 10,764 | 439 | 391 | 505 |
| Go | 15,270 | 15,106 | 140 | 81 | 2,558 |
| crates.io | 4,296 | 4,088 | 205 | 194 | 519 |
| PyPI | 20,005 | 139 | 19,750 | 19,081 | 184 |
| Maven | 13,597 | 113 | 13,418 | 11,741 | 110 |
| Packagist | 13,857 | 89 | 13,119 | 11,200 | 73 |
| RubyGems | 2,143 | 93 | 2,035 | 1,988 | 11 |
| NuGet | 8,315 | 125 | 8,136 | 7,495 | 13 |

An entry can carry both types. Our reading:

- npm, Go and crates.io are SEMVER and fit the `semver` crate. PyPI needs PEP 440 ordering.
- Matching a version string against the `versions` list works without a comparator for most ECOSYSTEM entries, but open-ended entries (unfixed bugs, the ones that matter most) won't list releases published after the advisory. Use `versions` as a cross-check, not the method.
- **Proposed v1 scope:** npm, PyPI, Go, crates.io. For the others, show "not checked yet" instead of silence.
- Evaluate by ordering (`≥ introduced`, `< fixed`, `≤ last_affected`), never by range-satisfaction helpers.
- The evaluator returns `affected`, `not_affected` or `cannot_evaluate`. An unparseable user version (`1.x`, `latest`) is `cannot_evaluate`, never "not affected". GIT-only records are skipped, as with the CVE record above.
- **Oracle for tests:** [`/v1/query`](https://google.github.io/osv.dev/api/) evaluates a package and version server-side. A nightly job compares it with our evaluator on a sample of public packages; any disagreement fails the build.

## >_ Ingestion and de-duplication

| Source | Bootstrap | Incremental | Size (*measured*) |
| --- | --- | --- | --- |
| OSV | Per-ecosystem `all.zip` | `modified_id.csv`, newest first, read until the first known timestamp, then fetch `<ECOSYSTEM>/<ID>.json` ([data docs](https://google.github.io/osv.dev/data/)) | npm zip 223 MB (its `modified_id.csv` is 8.9 MB, so stream it and stop early), PyPI 38 MB, Go 13 MB, crates.io 4 MB |
| KEV | One JSON file | Re-fetch, diff on `cveID`, keep `catalogVersion` | 1.9 MB |
| endoflife.date | `/api/v1/products/full` | Re-fetch with ETag; upsert products and releases | 3.1 MB |

**Why bulk, not per-query.** The OSV batch endpoint returns only IDs and `modified` (we saw this on a four-query batch), so each hit needs a second call. Per-query lookups send users' package names, possibly private ones, to a third party. And "a new advisory arrived, who is affected?" is a reverse lookup that per-package queries can't do. The API also states only that it currently has no limits ([API docs](https://google.github.io/osv.dev/api/)), which isn't a contract.

**Matching path.** Both triggers use one function. A new or changed stack item looks up `(ecosystem, name)` and evaluates; a new or changed advisory finds items by the same key and evaluates. Matching runs in Rust, not SQL. Work comes off a queue with `FOR UPDATE SKIP LOCKED`.

**Idempotency.** Upsert OSV records on `id` with a `modified` guard. One transaction per record. The watermark per ecosystem moves only after a clean run. Withdrawn records stay, and their findings close with reason `withdrawn`.

**Licences.** OSV says each upstream database keeps its own licence (CC0, CC-BY 4.0, CC-BY-SA 4.0, Apache 2.0, MIT, BSD) and that Chainguard and Wolfi data is CC-BY-NC-ND 4.0 with a separate commercial licence ([data docs](https://google.github.io/osv.dev/data/)). We ingest only the ecosystems we choose, record the ID prefix as the source for attribution, and exclude Chainguard and Wolfi.

**De-duplication, three layers.**

1. *Advisory group.* Union-find over `id` and `aliases` ties `GHSA-…`, `PYSEC-…` and `CVE-…` into one `vuln_group`, canonical ID the CVE when there is one. KEV joins on `cveID` to a group member. Merges are transactional.
2. *Finding.* Unique per `(stack_item, kind, subject_key)`, where kind is `kev`, `vuln`, `eol` or `malware`, and the subject is the group (or the EOL cycle). The same bug reported three ways is one finding.
3. *Alert.* One row per state change with a unique `dedupe_key`: `opened`, `escalated_to_kev`, `eol_reached`, `resolved`, `reopened`. A vulnerability that later enters KEV upgrades its finding and sends one "now actively exploited" alert, not a second finding. Notifications are unique per alert, recipient and channel, so a retry can't double-send.

## >_ Proposed PostgreSQL data model

Catalog tables use `bigint` identity keys. User-owned tables use `uuid` keys, which stay non-guessable in URLs.

| Area | Table | Key columns |
| --- | --- | --- |
| People | `app_user` | `idp_issuer`, `idp_subject` (unique pair), display name, email (not a key), `deleted_at` |
| | `team`, `team_member` | role `owner`, `editor` or `viewer`; unique `(team_id, user_id)` |
| Stacks | `stack` | `owner_user_id` or `team_id`, exactly one set |
| | `stack_item` | `stack_id`, nullable `product_id`, `raw_name`, `version_spec`, `version_resolved`, `resolution` (`pinned`, `locked`, `range`, `unknown`), `scope`, `source`, `import_id` |
| | `stack_import` | `stack_id`, kind, input SHA-256, counts, warnings (no raw content) |
| | `site`, `site_scan` | `stack_id`, hostname; Observatory grade and time |
| Catalog | `product`, `product_identifier` | canonical purl; scheme, namespace, value, confidence (`curated`, `declared`, `suggested`), reviewer, date; unique `(scheme, namespace, value)` |
| Source records | `source_run` | source, fetched time, ETag, content hash, record count, error |
| | `osv_vuln`, `osv_alias`, `osv_affected` | id, `modified`, `withdrawn`, summary, severity; `(vuln_id, alias)`; ecosystem, package, `ranges` jsonb, `versions` text[] |
| | `kev_entry` | `cve_id`, vendor, product, dates, ransomware flag, `catalog_version`, `removed_at` |
| | `eol_product`, `eol_release` | slug; `(slug, cycle)`, `is_eol`, `eol_from` nullable, `is_lts`, `is_maintained`, latest |
| Matching | `vuln_group`, `vuln_group_member` | canonical ID; any ID to group |
| | `finding` | `stack_item_id`, `kind`, `subject_key`, `state`, `confidence` (`version_matched`, `range_overlap`, `product_only`), evidence jsonb, `first_seen_at`, `resolved_at` |
| | `alert`, `notification` | `finding_id`, `event`, unique `dedupe_key`; alert, recipient, channel, status, attempts |

Notes:

- Don't store OSV `details` text; link to `osv.dev/<id>`. It keeps the database small and the licences simple. Keep the OSV `id` as a plain `text` column: GIT range hashes in OSV are 40 hex characters, so never size a column to our repository's SHA-256 IDs.
- `eol_from` is nullable: 553 of the 9,493 endoflife.date releases are `isEol` with no date (*measured*), so model `is_eol` separately.
- Match an item to an EOL cycle by the longest cycle name equal to, or a dotted prefix of, the version (`16.4` to `16`).

```sql
create table stack (
  id uuid primary key,
  owner_user_id uuid references app_user(id) on delete cascade,
  team_id       uuid references team(id)     on delete cascade,
  name text not null check (char_length(name) between 1 and 80),
  check (num_nonnulls(owner_user_id, team_id) = 1)
);
create unique index on stack_item
  (stack_id, coalesce(product_id::text, raw_name), coalesce(version_resolved, version_spec, ''), scope);
create unique index on finding (stack_item_id, kind, subject_key);

alter table stack enable row level security;
alter table stack force row level security;
create policy stack_scope on stack using (
  owner_user_id = nullif(current_setting('app.user_id', true), '')::uuid
  or team_id in (select team_id from team_member
                 where user_id = nullif(current_setting('app.user_id', true), '')::uuid));
```

**Scoping rules.** Every user-owned row reaches an owner or team through `stack_id`. Queries filter by scope in code, and row-level security backs that up. The app role must neither own the tables nor hold `BYPASSRLS`, because owners and such roles bypass policies unless forced, and no policy means no rows ([PostgreSQL docs](https://www.postgresql.org/docs/current/ddl-rowsecurity.html)). Set `app.user_id` with `set_config(…, true)` inside each SQLx transaction so a pooled connection can't carry it over. The PostgreSQL docs warn that policies using sub-selects can leak through races; for child tables use a `security definer` helper, and test it. Add a cross-user test for every user-owned table.

**Retention (proposals).** Catalog and source records: current state only, no history. `source_run`: 90 days. Resolved findings, alerts and notifications: 13 months. Import metadata: as long as the stack exists. Account deletion removes the user's stacks, items, findings and alerts through cascade after a grace period. Team stacks transfer or delete on the last owner's exit.

## >_ Rust crates

All checked on crates.io on 2026-12-01 ([API](https://crates.io/api/v1/crates/packageurl)), with the repository's last push from GitHub.

| Need | Crate | Version (released) | Repo last push | Verdict |
| --- | --- | --- | --- | --- |
| purl | [`packageurl`](https://crates.io/crates/packageurl) | 0.7.1 (2026-09-21), MIT | 2026-11-24 | Use. Minimum Rust 1.87. |
| purl | [`purl`](https://crates.io/crates/purl) | 0.1.6 (2025-03-13), MIT | 2026-12-01 | Alternative; typed package types, older release. |
| SemVer | [`semver`](https://crates.io/crates/semver) | 1.0.28 (2026-04-04), MIT or Apache-2.0 | 2026-06-24 | Use for SEMVER ordering. |
| npm ranges | [`nodejs-semver`](https://crates.io/crates/nodejs-semver) | 8.0.0 (2026-11-29), Apache-2.0 | 2026-11-29 | Use for `package.json` ranges; two days old, so pin and read the changelog. |
| npm ranges | [`node-semver`](https://crates.io/crates/node-semver) | 2.2.0 (2025-02-07) | 2025-02-07 | Skip; stale. |
| PEP 440 | [`pep440_rs`](https://crates.io/crates/pep440_rs) | 0.7.3 (2024-12-04) | 2026-10-20 | Use with a watch; no release for two years. [`uv-pep440`](https://crates.io/crates/uv-pep440) is "an internal component crate of uv", so unstable. |
| Maven order | [`maven-version`](https://crates.io/crates/maven-version) | 0.1.0 (2026-09-23) | no repository listed | Skip; 625 downloads. Port Maven's ordering ourselves later. |
| JSON | [`serde_json`](https://crates.io/crates/serde_json) | 1.0.154 (2026-10-11) | 2026-11-16 | Use. |
| YAML | [`serde-saphyr`](https://crates.io/crates/serde-saphyr) | 2.2.0 stable; 3.0.0-rc.1 published 2026-11-18 | 2026-11-30 | Use 2.2.0. README claims fuzz-testing, no `unsafe`, configurable budgets ([README](https://github.com/bourumir-wyngs/serde-saphyr)). |
| YAML | [`saphyr`](https://crates.io/crates/saphyr) | 0.4.1 (2026-11-25) | 2026-12-01 | Fallback; low level. |
| YAML | [`serde_yaml`](https://crates.io/crates/serde_yaml) | 0.9.34+deprecated | archived 2024-03-25 | Avoid. |
| YAML | [`serde_yaml_ng`](https://crates.io/crates/serde_yaml_ng) | 0.10.0 (2024-05-26) | 2025-09-14 | Maintained fork; no budgets. |
| Image refs | [`oci-client`](https://crates.io/crates/oci-client) | 0.18.0 (2026-09-18) | 2026-11-27 | Has a `Reference` parser but is a registry client; write our own from the grammar and property-test it. |
| CPE | [`cpe`](https://crates.io/crates/cpe) | 0.1.5 (2024-09-06) | 2024-09-06 | Skip; we only split five fields. |
| OSV types | [`osv`](https://crates.io/crates/osv) | 0.3.0 (2026-04-02) | 2026-09-22 | Optional; our own tolerant serde structs are safer. |

We are a security product, so run `cargo audit` and `cargo deny` in CI. A generic comparator such as `version-compare` is not safe for vulnerability decisions.

## >_ Risks to decisions already made

None reopens a decision; each is a note for design.

- **Sign-in.** Key users on Authentik's `iss` plus `sub`. Never link or find accounts by email. Microsoft states `email` and `preferred_username` are not unique and can be controlled by tenant administrators, so they are display-only ([Microsoft Learn](https://learn.microsoft.com/en-us/entra/identity-platform/claims-validation)). Linking Google, GitHub and Entra identities by email would be an account-takeover path.
- **SHA-256 repository.** It doesn't touch matching. We haven't tested whether CI, dependency bots or hosting tools handle SHA-256 repositories; check before relying on them.
- **Public repository.** The curated product maps are public data, so they may be committed. User data and imports never are.

## >_ Method appendix

All runs were on 2026-12-01 with `curl` and Python 3 (standard library only) from a scratch folder, read-only, no keys. Re-running later gives different numbers because the sources change.

| Count | How to repeat it |
| --- | --- |
| KEV size, pairs, "Multiple Products" | Fetch the [KEV feed](https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json) (1,810 entries, catalog 2026.11.30). Build the set of `(vendorProject, product)` pairs: 759. Count pairs where `product == "Multiple Products"`: 20. Count pairs where `"multiple" in product.lower()`: 35. |
| OSV records, `MAL-` share | Download `https://osv-vulnerabilities.storage.googleapis.com/<ECOSYSTEM>/all.zip` for npm, PyPI, Go, crates.io, Maven, Packagist, RubyGems and NuGet. Count files per zip (296,232 in total). Count npm files whose name starts with `MAL-`: 225,163 of 233,387. |
| KEV CVEs with an OSV package record: 141 | For each OSV file, take `{id} ∪ aliases`, keep the `CVE-` IDs, and intersect with KEV `cveID` across the eight zips. |
| Range table | Skip records with `withdrawn` or an ID starting `MAL-`. For each `affected` entry: SEMVER or ECOSYSTEM if any `ranges[].type` matches; "lists `versions`" if the array is non-empty; "no `fixed` or `last_affected`" if any non-GIT range has neither event. |
| endoflife.date counts | Fetch `/api/v1/products/full` (490 products, schema 1.2.1, generated 2026-12-01T16:56Z). Count products with an identifier of type `purl` (211), `cpe` (293) and a `purl` starting `pkg:docker/` (83). Count releases with `isEol` true and `eolFrom` null (553 of 9,493). |
| Name-match test: 78 hits | Lowercase and strip non-alphanumerics from each KEV product, and from each endoflife.date `name`, `label`, alias and CPE product. Count KEV pairs with at least one equal key (78). The four wrong hits are among the first 25 pairs in that list, in the order Python's `Counter` iterates the KEV entries. |
| OSV queries | `POST https://api.osv.dev/v1/query` with `{"package":{"purl":"pkg:oci/nginx@1.20"}}` returned no `vulns`. `POST /v1/querybatch` with four queries returned only `id` and `modified` per hit. |
| Lockfile behaviour | In an empty folder, a `package.json` with `"my-lodash": "npm:lodash@4.17.15"` and `"@types/node": "^22.0.0"`; run `npm install --package-lock-only --ignore-scripts` with npm 11.20.0; read `package-lock.json`. |
| Crates | `GET https://crates.io/api/v1/crates/<name>` and `…/versions` with a descriptive User-Agent, plus `gh api repos/<owner>/<repo>` for archive state and last push. |

## >_ Decisions for Erich

1. **How precise should KEV alerts be?**
   - *A (recommended):* product-level only for v1. The alert says "this product has an actively exploited vulnerability; check your version against the vendor advisory". Where a CVE joins to an OSV record, we evaluate the version.
   - *B:* add NVD CVE data for version applicability. Keyless access allows 5 requests per rolling 30 seconds ([NVD](https://nvd.nist.gov/developers/start-here)), about 3 hours for one pass over 1,810 CVEs (our arithmetic). NVD asks for a visible attribution notice, and its CPE data still won't cover every product.
2. **Malicious-package alerts.** The README promises three alert types. OSV's `MAL-` reports are most of npm's records. *Recommended:* ship them as a fourth class and update the README when they work.
3. **What we keep from pasted files.** *Recommended:* parsed names and specs only, no raw files, and no user package names sent to any third party. Private package names are still sensitive, so the privacy policy should say this.
4. **Data licences.** *Recommended:* ingest only chosen ecosystems, show attribution per source, exclude Chainguard and Wolfi, and have the attorney review CC-BY and CC-BY-SA terms before launch.

## >_ Open questions

- Does Go need version normalisation (`v` prefix, pseudo-versions) before comparing with OSV? We haven't verified it.
- Does `packageurl` normalise per type, including npm scope encoding and PyPI names? We checked that it exists and is maintained, not its behaviour.
- Does every npm lockfile alias carry `name`? We tested one case. Yarn and pnpm lockfile formats are unresearched.
- Do KEV entries ever get removed, and what should a removal do to open findings?
- Is `modified_id.csv` updated only after the record file is written? The docs don't say.
- How do we compare Maven, NuGet, RubyGems and Packagist versions: port, crate or hybrid?
- How should non-numeric endoflife.date cycles (codenames, rolling releases) map to versions?
- Are the proposed parsing limits and retention periods right? They need real input and a legal view.
- Do the rate limits and cadences in [01-data-sources.md](01-data-sources.md) agree with the cadences assumed here?

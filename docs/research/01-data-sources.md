# StackWatch data sources

Retrieved 2026-12-01. Task card STACKWATCH-P09-R01-data-sources, feeding step 3 (architecture).

We read the official documentation for each source and checked claims with real requests from a client with no account or key. Most were reads; two had side effects: the limit probe and the scan (see [Requests made](#_-requests-made)). "Observed" means we saw it in a live response on 2026-12-01; "documented" means the source says so. Sizes, counts and timings are single observations, not guarantees. Every request sent a `StackWatch-research/0.1` User-Agent with the repository URL.

## >_ Requests made

Every live request, all on 2026-12-01. No account, key or credential was used.

| Method and endpoint | Host or subject | Notes |
| --- | --- | --- |
| GET, HEAD (also `If-None-Match`, `If-Modified-Since`, `Accept-Encoding: gzip`) | KEV JSON feed, schema, CSV and license on `www.cisa.gov` | Conditional and header checks. |
| POST `/v1/query` | OSV: `lodash`, `time` (purl), a commit hash, no-version, a bad ecosystem, malformed JSON | Queries only; OSV documents no storage of queries. |
| POST `/v1/querybatch` | OSV: a 4-query sample, then two **limit probes** of 1000 and 1001 queries for non-existent npm packages | The probe found the cap. It is one deliberate burst of two large requests, not a documented test. |
| GET `/v1/vulns/{id}` | OSV: two known IDs, one missing ID, 30 random KEV CVE IDs (0.3 s apart) | The sample behind the KEV and OSV join estimate. Bucket files on `storage.googleapis.com` were read by GET, HEAD and `Range` only; no archive was downloaded. |
| GET (and `If-None-Match`) | endoflife.date `/api/v1`: index, products, `products/full`, one product, releases, identifiers, tags, an alias and a missing product | Spec file read too. |
| GET | Observatory: `/api/v2/analyze?host=mdn.dev` (a cached result), three invalid or missing hosts, `/recommendation_matrix`; also documentation and source pages on GitHub, MDN and OSV, one fetched through a third-party scraping service | The invalid hosts were rejected before any scan. |
| **POST `/api/v2/scan?host=mdn.dev`** | Observatory, host `mdn.dev` (the documented example, run by MDN) | The last scan was about 2.5 hours old, outside the 60-second cooldown, so this probably started a fresh scan. **Scans leave a public record in that host's history** ([FAQ][obs-faq]). We did not read the body or time it. |

## >_ Summary

| | CISA KEV | OSV.dev | endoflife.date | MDN HTTP Observatory |
| --- | --- | --- | --- | --- |
| Answers | Is this CVE exploited now? | Which advisories hit this package and version? | Is this release supported? | How good are this site's headers? |
| Match key | `cveID`, plus free-text `vendorProject` and `product` | Ecosystem, package name, version (or purl) | Product slug, release cycle; purl, CPE and repology identifiers | Hostname |
| Rate limit | None stated | None stated ([FAQ][osv-faq]) | 429 exists, no numbers ([spec][eol-spec]) | One fresh scan per host per 60 seconds ([FAQ][obs-faq]) |
| Data license | CC0 1.0 ([license][kev-license]) | Per source, mostly CC-BY 4.0 ([data][osv-data]) | MIT; descriptions CC BY-SA 3.0 ([README][eol-readme]) | Not stated for scan results |
| Biggest risk | Most entries are commercial products with no package identity | Per-source attribution duties | API v1 still labelled Beta | Scan history is public; anyone can scan any domain |

Two findings change the architecture:

1. **KEV and OSV do not join cleanly.** In a seeded random sample of 30 KEV entries, 7 had an OSV record when looked up by CVE ID, and only 1 of those named a package ([OSV lookup][osv-vulns], small sample, treat as an estimate). The rest are products such as Microsoft, Cisco and Ivanti software. KEV matching for "products" needs its own matcher.
2. **endoflife.date v1 renamed the lifecycle fields.** The old `eol`, `support`, `lts` and `latest` are now `isEol`/`eolFrom`, `isEoas`/`eoasFrom`, `isLts`/`ltsFrom` and a `latest` object ([changelog][eol-changelog]).

## >_ CISA KEV

### Facts

| Item | Finding | Source |
| --- | --- | --- |
| Feed | `https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json`, newest first. Observed 1,907,769 bytes, 208,785 gzipped. CSV and a JSON Schema sit beside it. | [KEV page][kev-page] |
| Catalog fields | `title`, `catalogVersion` (observed `2026.11.30`), `dateReleased` (observed `2026-11-30T19:44:39.2733Z`), `count` (observed 1810), `vulnerabilities`. | [schema][kev-schema] |
| Entry fields | `cveID`, `vendorProject`, `product`, `vulnerabilityName`, `dateAdded`, `shortDescription`, `requiredAction`, `dueDate`, `knownRansomwareCampaignUse` (`Known` or `Unknown`), `notes`, `cwes`, and `forensicTriage` (`Yes` or `No`, observed on all 1810 entries). | [schema][kev-schema], [feed][kev-feed] |
| Identity | CVE ID plus vendor and product names. There is no CPE and no package or ecosystem. 304 distinct `vendorProject` values observed. | [feed][kev-feed] |
| Update cadence | No published schedule. In the 90 days to 2026-12-01 we counted 123 additions across 45 distinct dates. CISA also runs an email subscription for updates. | [feed][kev-feed], [KEV page][kev-page] |
| Change detection | Served: `ETag`, `Last-Modified`, `Cache-Control: max-age` (about 22 minutes observed). A conditional request with `If-Modified-Since` returned 304. `If-None-Match` with the served ETag returned 200 (twice, with and without gzip), so rely on `Last-Modified`, `catalogVersion` and `dateReleased`. | [feed][kev-feed] |
| License | CC0 1.0. Linked third-party pages keep their own terms. Do not imply CISA or DHS endorsement or use their logo or seal. | [license][kev-license] |

`dueDate` is a federal deadline set under BOD 26-04, not a general patch deadline. Show it as "CISA due date".

### Sample request

```sh
curl -sS -A "StackWatch/0.1 (+https://github.com/gen-skeptic/StackWatch)" -H "Accept-Encoding: gzip" \
  -H "If-Modified-Since: Mon, 30 Nov 2026 19:44:39 GMT" \
  https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json
```

Observed: `HTTP/2 304` when unchanged. Without the condition, trimmed:

```json
{
  "catalogVersion": "2026.11.30", "dateReleased": "2026-11-30T19:44:39.2733Z", "count": 1810,
  "vulnerabilities": [
    {
      "cveID": "CVE-2026-125160", "vendorProject": "TYPO3", "product": "TYPO3 CMS",
      "vulnerabilityName": "TYPO3 CMS Information Disclosure Vulnerability", "dateAdded": "2026-11-30",
      "dueDate": "2026-12-14", "knownRansomwareCampaignUse": "Unknown", "forensicTriage": "No",
      "shortDescription": "...", "requiredAction": "...",
      "notes": "https://news.typo3.com/security/advisory/typo3-core-sa-2026-029 ; ...", "cwes": ["CWE-209"]
    }
  ]
}
```

The schema's CVE pattern allows 4 to 19 digits in the number part ([schema][kev-schema]).

### Recommended cadence and handling

- **Poll** every 30 to 60 minutes with a conditional GET (`If-Modified-Since`). The server's own `max-age` is about 22 minutes, so polling faster gains nothing. Recommendation, not a documented requirement.
- **Diff by `cveID`.** Store the whole entry and compare it on every fetch, because `requiredAction` and `dueDate` can change after the first listing. Alert on new IDs; update silently on edits.
- **Validate before swapping in a snapshot.** Parse against the published schema, check `count` equals the array length, and refuse a snapshot that is much smaller than the last good one. Keep the last good snapshot and raise an operator alert.
- **A fetch failure never closes an alert.** Treat an ID that disappears from KEV as a flag for a human, not an automatic close.

### Matching to a stack

`cveID` is the only precise key. For a package that OSV knows, intersect OSV `aliases` (CVE IDs) with the KEV ID set. For "products" a user types in, we need a curated alias table from KEV `vendorProject` and `product` to StackWatch product slugs, built with fuzzy matching and human review. 89 of 1810 entries have `product` of `Multiple Products` or empty (observed), and many entries cover a vendor's whole product line, so alerts from name matches must say "may affect" and show the version note from `shortDescription`.

## >_ OSV.dev

### Facts

| Item | Finding | Source |
| --- | --- | --- |
| Endpoints | `POST https://api.osv.dev/v1/query`, `POST /v1/querybatch`, `GET /v1/vulns/{id}`. Three experimental endpoints exist; we do not need them. | [API][osv-api] |
| Query by | Package (`name` plus `ecosystem`, or `purl`) with optional `version`; or `commit`; or ecosystem `GIT` with a repository URL and tag. Use a top-level `version` or a versioned purl, never both (400). | [query][osv-query] |
| No version | A query without `version` returns every record for the package (10 for `lodash` on npm, observed). | [live query][osv-query] |
| Case rules | Ecosystem and field names are case-sensitive: `PyPI`, not `pypi` (observed 400 `invalid ecosystem`). Package names match exactly, except PyPI (PEP 503 normalization), NuGet (case-insensitive) and crates.io (case-insensitive, `-` equals `_`). | [query][osv-query] |
| Batch | Returns only `id` and `modified` per vulnerability, in input order. Observed hard cap, found with a deliberate probe (see [Requests made](#_-requests-made)): 1000 queries per request, 1001 returns 400 `too many queries`. The cap is not in the docs. An empty result is `{}`, with no `vulns` key. | [querybatch][osv-batch] |
| Pagination | `/v1/query` pages above 1,000 vulnerabilities or after 20 seconds; `querybatch` pages above 1,000 per query or 3,000 in total. Follow `next_page_token` until it is absent, and tolerate a page holding only a token. | [query][osv-query], [querybatch][osv-batch] |
| Rate limit | "No. Currently there is not a limit on the API." Response size: 32 MiB on HTTP/1.1, none on HTTP/2, so use HTTP/2. | [FAQ][osv-faq] |
| SLOs | Availability 99.9% over 7 days. `GET /v1/vulns/{id}` P95 at most 500 ms; `query` P95 at most 1 s; `querybatch` P95 at most 6 s. Data no more than 15 minutes stale 99.5% of the time. | [FAQ][osv-faq] |
| Withdrawn records | Excluded from POST queries, still returned by `GET /v1/vulns/{id}`, still in the exports with a `withdrawn` field. | [FAQ][osv-faq] |
| CVE link | `aliases` lists related IDs both ways: `GHSA-35jh-r3h4-6jhm` has alias `CVE-2021-23337`, and `GET /v1/vulns/CVE-2020-8203` returns a record whose alias is `GHSA-p6mc-m468-83gw`. Any change to `aliases` bumps `modified`. | [GHSA][osv-ghsa], [CVE][osv-cve], [FAQ][osv-faq] |
| Ecosystems | npm, PyPI, Go, crates.io, Maven, NuGet, RubyGems, Packagist, Hex, Pub, GitHub Actions, Linux, Debian, Ubuntu, Alpine, Android, OSS-Fuzz, Git and others (48 names in `ecosystems.txt`). No generic Docker image ecosystem is listed; the only Docker source is Docker Hardened Images. | [data][osv-data], [ecosystems.txt][osv-eco] |

### Bulk exports

All files are public over HTTPS at `https://storage.googleapis.com/osv-vulnerabilities/` ([data][osv-data]).

| File | Observed size (2026-12-01) | Last modified |
| --- | --- | --- |
| `all.zip` (every ecosystem) | 3,107,509,986 bytes | 18:49 UTC |
| `npm/all.zip` | 222,929,886 bytes | 18:48 UTC |
| `PyPI/all.zip` | 38,384,614 bytes | 17:48 UTC |
| `crates.io/all.zip` | 4,043,086 bytes | 17:18 UTC |
| `modified_id.csv` (all ecosystems) | 168,904,461 bytes | 18:48 UTC |
| `npm/modified_id.csv` | 8,850,808 bytes | 18:48 UTC |

`modified_id.csv` lists `<iso modified date>,<id>` newest first, so a client reads from the top and stops at the last timestamp it has seen ([data][osv-data]). A `Range` request returned `206` (observed), so the top of the file can be fetched without downloading it all. The objects carry `Cache-Control: public, max-age=3600` (observed), so expect up to an hour of lag through caches.

### Query mode: privacy against cost (decision for the architect, step 3)

Two ways to match a stack. This note does not pick one.

| | Per-query API | Local matching on bulk data |
| --- | --- | --- |
| Privacy | Every tracked package name and version, possibly private ones, goes to a third-party API with our IP address. | Stack lists never leave us. Only public files are downloaded. |
| Work and cost | The server does version-range matching; one `lodash` query returned 27,426 bytes in 0.2 s (observed). | Large first download (sizes above), storage, and our own version-range matcher for each range type and ecosystem. |
| Reverse lookup ("who is hit by this new advisory?") | Needs extra work. | Direct. |

[02-matching-and-data-model](02-matching-and-data-model.md) and [06-security-and-privacy](06-security-and-privacy.md) both recommend local matching on bulk data, to keep users' package names off third-party servers. Either mode works with the `modified_id.csv` change feed, which downloads the same public data for everyone. The sections below assume per-query mode where they mention `querybatch`; they hold only if the architect chooses it.

### Sample request

```sh
curl -sS -A "StackWatch/0.1 (+https://github.com/gen-skeptic/StackWatch)" \
  -H "Content-Type: application/json" \
  -d '{"queries":[{"package":{"name":"lodash","ecosystem":"npm"},"version":"4.17.15"}]}' \
  https://api.osv.dev/v1/querybatch
```

Observed response (5 hits, trimmed to 2):

```json
{"results":[{"vulns":[{"id":"GHSA-29mw-wpgm-hmr9","modified":"2025-09-29T21:12:31.102523Z"},
  {"id":"GHSA-35jh-r3h4-6jhm","modified":"2026-10-17T02:55:38.085813Z"}, ...]}]}
```

`GET https://api.osv.dev/v1/vulns/GHSA-35jh-r3h4-6jhm`, trimmed: `aliases: ["CVE-2021-23337"]`, `severity: [{"type":"CVSS_V3","score":"CVSS:3.1/AV:N/AC:L/PR:H/UI:N/S:U/C:H/I:H/A:H"}]`, `affected[0].ranges[0].events: [{"introduced":"0"},{"fixed":"4.17.21"}]`.

### License and terms

There is no single OSV data license. Each source keeps its own, listed on the [data page][osv-data]: GitHub Advisory Database, PyPI and Go vulndb are CC-BY 4.0 (attribution required); RustSec is CC0 1.0; Ubuntu is CC-BY-SA 4.0 (share-alike); Chainguard and Wolfi are CC-BY-NC-ND 4.0 or "Chainguard License for Commercial Scanners". We found no separate API terms or usage policy beyond the [FAQ][osv-faq]. See Decisions for Erich.

### Handling

- **Cadence:** hourly check of the per-ecosystem change feed in either mode. In per-query mode also query on stack change, fetch `GET /v1/vulns/{id}` once per `id` and `modified` pair, and run a weekly full re-query as reconciliation (recommendation).
- **Retry:** 5xx and network errors, exponential backoff with jitter, up to 5 tries; 400 is our bug, never retry; 404 on `/vulns/{id}` means not imported or quality-failed ([FAQ][osv-faq]), cache the miss briefly.
- **Partial failure:** a failed check marks those packages "unchecked", never "clean"; no green state for a stack not fully checked.

## >_ endoflife.date

### Facts

| Item | Finding | Source |
| --- | --- | --- |
| Version | API v1, schema `1.2.1`, base `https://endoflife.date/api/v1`. The README says the API "is currently in Beta, and breaking changes can happen", while the spec promises backward compatibility within `/api/v1`. | [spec][eol-spec], [README][eol-readme] |
| Endpoints | All GET: `/products`, `/products/full`, `/products/{product}`, `/products/{product}/releases/{release}`, `/products/{product}/releases/latest`, `/categories[/{category}]`, `/tags[/{tag}]`, `/identifiers[/{type}]`. | [spec][eol-spec] |
| Size | 490 products (observed), 87,844 bytes as a list. `/products/full` is 3,078,211 bytes raw, 325,416 gzipped. | [products][eol-products], [full][eol-full] |
| Release fields | `name`, `codename`, `label`, `releaseDate`, `isLts`, `ltsFrom`, `isEoas`, `eoasFrom`, `isEol`, `eolFrom`, `isDiscontinued`, `discontinuedFrom`, `isEoes`, `eoesFrom`, `isMaintained`, `latest` (`name`, `date`, `link`), `custom`. Phase fields are absent when a product has no such phase; dates are null when unknown. | [spec][eol-spec] |
| Product fields | `name`, `label`, `aliases`, `category`, `tags`, `versionCommand`, `identifiers` (type `purl`, `cpe` or `repology`), `labels`, `links`, `releases`. Responses carry `schema_version`, `generated_at` and, on a product, `last_modified`. | [spec][eol-spec], [Node.js][eol-node] |
| Identifiers | 999 purl and 510 CPE entries (observed). purl entries by type: 176 `github`, 171 `rpm`, 152 `docker`, 83 `deb`, 77 `maven`, 56 `apk`, 56 `oci`, 31 `npm`. Examples: `pkg:docker/library/postgres`, `pkg:npm/express`, `pkg:pypi/django`. | [purl list][eol-purl] |
| Change detection | `ETag` served; `Cache-Control: public,max-age=0,must-revalidate`; conditional GET with the ETag returned 304 (observed). `generated_at` was the same on every endpoint, so the site is rebuilt as a whole. | [products][eol-products] |
| Errors | 404 returns an HTML page, not JSON. 429 may carry `Retry-After`. 502 and 503 can come from the host (Netlify). | [spec][eol-spec] |
| Rate limit | A 429 is documented "to prevent abuse of the API and ensure fair usage", but no numbers are published. | [spec][eol-spec] |
| License | Repository MIT. Product descriptions are adapted from Wikipedia under CC BY-SA 3.0; we do not need them. No separate API terms found. | [README][eol-readme] |
| Redirects and v0 | `GET /products/node` returned `301` to `/products/nodejs/`; clients must follow redirects. v0 (`/api/nodejs.json`) still returns 200 but is to be removed "at least one year after" v1. Do not use v0. | [spec][eol-spec], [changelog][eol-changelog] |

`isEol` and `isMaintained` are computed when the site is built (the response carries `generated_at`). We infer they can go stale between builds. Store `eolFrom` and compute "is EOL today" ourselves at alert time.

### Sample request

```sh
curl -sS -A "StackWatch/0.1 (+https://github.com/gen-skeptic/StackWatch)" \
  -H "Accept-Encoding: gzip" https://endoflife.date/api/v1/products/postgresql/releases/16
```

Observed response, trimmed:

```json
{ "schema_version": "1.2.1", "generated_at": "2026-12-01T16:56:04+00:00",
  "result": { "name": "16", "label": "16", "releaseDate": "2023-09-14", "isLts": false, "ltsFrom": null,
    "isEol": false, "eolFrom": "2028-11-09", "isMaintained": true,
    "latest": { "name": "16.16", "date": "2026-11-09", "link": "https://www.postgresql.org/docs/release/16.16/" } } }
```

### Cadence and handling

- **Poll** `/products/full` every 6 hours with `If-None-Match` (a 304 costs almost nothing), and keep a local copy so user pages never call the API. Recommendation.
- **Match** user products through `identifiers` (purl for packages and Docker images, CPE for vendor products), then the product slug and `aliases`. A null `eolFrom` means "no date published", not "supported". Parse the release cycle from the user's version (`16.4` matches cycle `16`; naming varies by product, so keep a per-product cycle rule).
- **Failure:** on 404 for a product, mark "not tracked" in the UI, never "safe". On 429 honor `Retry-After`. Tolerate new fields and new enum values, as the spec requires ([spec][eol-spec]).

## >_ MDN HTTP Observatory

### Facts

| Item | Finding | Source |
| --- | --- | --- |
| Base | `https://observatory-api.mdn.mozilla.net/api/v2`. The v1 API was shut down on 2024-10-31. | [README][obs-readme] |
| Scan | `POST /scan?host=<hostname>` returns `id`, `details_url`, `algorithm_version`, `scanned_at`, `error`, `grade`, `score`, `status_code`, `tests_failed`, `tests_passed`, `tests_quantity`. Only the host is accepted. Live `algorithm_version` was 6 with 12 tests (the README shows 4 and 10); max score 145, A+ at 100 or more. | [README][obs-readme], [tests][obs-scoring2], [live][obs-live] |
| Full report | `GET /analyze?host=<hostname>` (about 3.6 s for a cached result, observed) returns `scan` (adds `response_headers`), `tests` (per test: `expectation`, `result`, `pass`, `score_modifier`, `score_description`, `recommendation`, `data`) and `history`. It is in the server source but not in the README, so treat it as unstable. `POST /analyze` also exists. | [source][obs-analyze] |
| Cooldown | "A site can only be scanned and a new result returned every 60 seconds"; inside that window a cached result comes back. No rescan parameter. | [README][obs-readme], [FAQ][obs-faq] |
| Cache for GET | `GET /analyze` returns the latest scan up to 24 hours old and rescans if older (source default 86,400 s, matching the FAQ). | [config][obs-config], [FAQ][obs-faq] |
| Errors | 422 `invalid-hostname-ip` for an IP, 422 `invalid-hostname`, 422 for unresolvable or unreachable hosts or an unexpected HTTP status, 400 for a missing `host`, 500 on their side. | [README][obs-readme], [live][obs-live] |
| Scope | "designed for scanning websites, not API endpoints". Scans come from Mozilla's servers, so private or internal hosts cannot be scanned. | [FAQ][obs-faq] |
| Terms | "Anyone can choose to scan any domain, and the scan history for each domain is public." No user data is stored per scan. No ownership check and no consent rule. No published per-client rate limit. General terms are Mozilla's website terms. Code is MPL-2.0 and self-hostable with PostgreSQL. | [FAQ][obs-faq], [terms][mozilla-terms] |

Scanning a site you do not own is allowed by the service, but it is a public act: the grade and history are visible to anyone, and the target's server receives the scanner's requests. This is a StackWatch policy question, not a technical limit. See Decisions for Erich.

### Sample request

```sh
curl -sS -A "StackWatch/0.1 (+https://github.com/gen-skeptic/StackWatch)" \
  "https://observatory-api.mdn.mozilla.net/api/v2/analyze?host=mdn.dev"
```

Observed response, trimmed (a cached scan from 2026-12-01 16:27 UTC):

```json
{
  "scan": { "id": 138375817, "algorithm_version": 6, "scanned_at": "2026-12-01T16:27:03.501Z", "error": null,
            "grade": "A+", "score": 115, "status_code": 200, "tests_failed": 0, "tests_passed": 12, "tests_quantity": 12 },
  "tests": { "strict-transport-security": { "pass": true, "result": "hsts-preloaded", "score_modifier": 5 } },
  "history": [ { "id": 9967303, "scanned_at": "2019-02-11T23:24:51.577Z", "grade": "B+", "score": 80 } ]
}
```

### Cadence and handling

- **Scan on demand and on a schedule:** when a user adds a site, then weekly. Never more than once per 60 seconds per host. Keep our own cache of the last result and show its `scanned_at`.
- **Prefer `POST /scan`** (documented). Read details through `GET /analyze` only with a fallback. Store `grade`, `score`, `algorithm_version` and per-test `result` and `pass`; link to `details_url` for the rest.
- **Algorithm changes move grades.** Store `algorithm_version` with every result and mark a grade change caused by a version change, so users do not read it as a regression.
- **Failure:** 422 means "could not scan", show the `message`, do not retry blindly. 5xx: backoff with jitter, then show the last result with its age. A slow scan must run in a background job with a timeout, not in the request.
- **Abuse limits are ours:** per-user and per-day quotas, hostnames only (the service rejects IPs), and reject names that resolve to private addresses before sending them on.

## >_ Polite client rules for all four

| Rule | Detail |
| --- | --- |
| User-Agent | `StackWatch/<version> (+https://github.com/gen-skeptic/StackWatch)`, no personal contact details. |
| Conditional requests | `If-Modified-Since` for KEV, `If-None-Match` for endoflife.date, `Range` on OSV change feeds; gzip always, HTTP/2 for OSV. |
| Backoff | Exponential with jitter, honor `Retry-After`, a circuit breaker per source, never retry 4xx except 429. |
| Concurrency | One scheduled worker per source and a small fixed cap per host, since none publish a limit. Never fetch per page view. |
| Last good copy | Every source keeps a validated snapshot; the UI shows data age and "unchecked", never a false all-clear. |

## >_ Decisions for Erich

These have ethical or legal-risk weight, so they are yours.

**1. Which websites can a user scan?** The service lets anyone scan any domain and publishes the history, so our policy is the only guard.

- **A. Verify ownership first** (DNS TXT record or a file at a well-known path). Matches the README wording "websites you own"; adds a setup step.
- **B. Allow any public hostname, with quotas.** Simple, but we would send public scans of third-party sites on a user's behalf.
- **C. Self-host the MPL-2.0 Observatory.** Private history and our own limits, but a database and a service to run.

Recommendation: A for launch. Revisit C only if public history becomes a customer complaint.

This overlaps the Observatory decision in [06-security-and-privacy](06-security-and-privacy.md), which allows unverified one-off scans and verifies only for monitoring and alerts. The two will be consolidated into one decision in [docs/README.md](../README.md), so answer it there.

**2. How do we handle OSV and KEV data licenses?** Most sources need attribution and one is non-commercial.

- **A. Show source and license on each advisory,** add an "About our data" page, exclude Chainguard and Wolfi entries. Meets CC-BY duties and avoids the NC-ND source.
- **B. Show only an OSV link.** Less work, but does not credit CC-BY sources.

Recommendation: A. It is cheap now and expensive to retrofit. A licensed attorney should confirm the CC-BY-SA (Ubuntu) share-alike effect before we redistribute any advisory text.

## >_ Open questions

1. **OSV query mode (architect, step 3).** Per-query API or local matching on bulk data; see the privacy and cost table. [02](02-matching-and-data-model.md) and [06](06-security-and-privacy.md) recommend local matching. Owner: `dio-software-solutions-architect`.
2. **KEV product matching.** Do we accept a curated alias table (vendor and product text to our product slugs) for non-package products, with "may affect" wording? Owner: `dio-software-solutions-architect`.
3. **OSV batch cap.** 1000 queries per batch was observed with one probe, not documented. Do we pin to 500 for headroom?
4. **endoflife.date Beta status.** Do we vendor the OpenAPI spec and run a contract test in CI, given the README's warning?
5. **Observatory `GET /analyze`.** It is not in the README. Do we depend on it, or use only `POST /scan` and link to `details_url`? Fresh-scan latency and any hidden per-IP limit were not measured (see Requests made).
6. **Docker images.** OSV has no Docker image ecosystem. For v1, do we give `docker-compose.yml` images EOL alerts only (via `pkg:docker` purls)?
7. **Version parsing.** Cycle matching differs per product (`16.4`, `v16`, `2026.11`). Who owns the per-product rules?

[kev-page]: https://www.cisa.gov/known-exploited-vulnerabilities-catalog
[kev-feed]: https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json
[kev-schema]: https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities_schema.json
[kev-license]: https://www.cisa.gov/sites/default/files/licenses/kev/license.txt
[osv-api]: https://google.github.io/osv.dev/api/
[osv-query]: https://google.github.io/osv.dev/post-v1-query/
[osv-batch]: https://google.github.io/osv.dev/post-v1-querybatch/
[osv-vulns]: https://google.github.io/osv.dev/get-v1-vulns/
[osv-faq]: https://google.github.io/osv.dev/faq/
[osv-data]: https://google.github.io/osv.dev/data/
[osv-eco]: https://storage.googleapis.com/osv-vulnerabilities/ecosystems.txt
[osv-ghsa]: https://api.osv.dev/v1/vulns/GHSA-35jh-r3h4-6jhm
[osv-cve]: https://api.osv.dev/v1/vulns/CVE-2020-8203
[eol-spec]: https://endoflife.date/docs/api/v1/openapi.yml
[eol-readme]: https://github.com/endoflife-date/endoflife.date/blob/master/README.md
[eol-changelog]: https://github.com/endoflife-date/endoflife.date/blob/master/CHANGELOG_API.md
[eol-products]: https://endoflife.date/api/v1/products
[eol-full]: https://endoflife.date/api/v1/products/full
[eol-node]: https://endoflife.date/api/v1/products/nodejs
[eol-purl]: https://endoflife.date/api/v1/identifiers/purl
[obs-readme]: https://github.com/mdn/mdn-http-observatory/blob/main/README.md
[obs-faq]: https://developer.mozilla.org/en-US/observatory/docs/faq
[obs-analyze]: https://github.com/mdn/mdn-http-observatory/blob/main/src/api/v2/analyze/index.js
[obs-scoring2]: https://developer.mozilla.org/en-US/observatory/docs/tests_and_scoring
[obs-config]: https://github.com/mdn/mdn-http-observatory/blob/main/src/config.js
[obs-live]: https://observatory-api.mdn.mozilla.net/api/v2/analyze?host=mdn.dev
[mozilla-terms]: https://www.mozilla.org/about/legal/terms/mozilla

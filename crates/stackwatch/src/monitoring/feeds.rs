//! Fetch and validate the public datasets before their transactions begin.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use reqwest::header::{self, HeaderMap};
use reqwest::{Response, StatusCode, Url};
use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::{Date, Month, OffsetDateTime};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use zip::ZipArchive;

use super::{Ecosystem, Error, Result};

const JSON_LIMIT: usize = 32 * 1024 * 1024;
const OSV_INDEX_LIMIT: usize = 4 * 1024 * 1024;
// The npm archive already exceeded 212 MiB in the source survey.
const OSV_ARCHIVE_LIMIT: usize = 384 * 1024 * 1024;
const OSV_RECORD_LIMIT: usize = 2 * 1024 * 1024;
const OSV_EXPANDED_LIMIT: usize = 1536 * 1024 * 1024;
// The npm feed exceeded 234,000 entries in the December 2026 bootstrap.
const OSV_ENTRY_LIMIT: usize = 300_000;
const MAX_INCREMENTAL_RECORDS: usize = 1024;

pub(super) struct Client {
    http: reqwest::Client,
    scratch: PathBuf,
    osv: Url,
    kev: Url,
    eol: Url,
}

impl Client {
    pub(super) fn production(scratch: PathBuf) -> Result<Self> {
        let builder =
            crate::worker_egress::configure(reqwest::Client::builder()).map_err(|_| Error::Http)?;
        Self::new(
            scratch,
            "https://storage.googleapis.com/osv-vulnerabilities/",
            "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json",
            "https://endoflife.date/api/v1/products/full",
            builder,
        )
    }

    fn new(
        scratch: PathBuf,
        osv: &str,
        kev: &str,
        eol: &str,
        builder: reqwest::ClientBuilder,
    ) -> Result<Self> {
        let osv = Url::parse(osv).map_err(|_| Error::Invalid)?;
        let kev = Url::parse(kev).map_err(|_| Error::Invalid)?;
        let eol = Url::parse(eol).map_err(|_| Error::Invalid)?;
        let eol_origin = eol.origin();
        let http = builder
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() <= 3
                    && attempt.url().origin() == eol_origin
                    && attempt
                        .previous()
                        .iter()
                        .all(|url| url.origin() == eol_origin)
                {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(180))
            .user_agent(concat!(
                "StackWatch/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/gen-skeptic/StackWatch)"
            ))
            .build()
            .map_err(|_| Error::Http)?;
        Ok(Self {
            http,
            scratch,
            osv,
            kev,
            eol,
        })
    }

    async fn get(&self, url: Url, header: Option<(header::HeaderName, &str)>) -> Result<Response> {
        let request = self.http.get(url);
        let request = match header {
            Some((name, value)) => request.header(name, value),
            None => request,
        };
        request.send().await.map_err(|_| Error::Http)
    }

    pub(super) async fn kev(
        &self,
        last_modified: Option<&str>,
    ) -> Result<Snapshot<Vec<KevRecord>>> {
        let response = self
            .get(
                self.kev.clone(),
                last_modified.map(|value| (header::IF_MODIFIED_SINCE, value)),
            )
            .await?;
        if response.status() == StatusCode::NOT_MODIFIED && last_modified.is_some() {
            return Ok(Snapshot::Unchanged);
        }
        expect_ok(&response)?;
        let stamp = validator(response.headers(), header::LAST_MODIFIED);
        let snapshot: KevFeed = json(&bounded_body(response, JSON_LIMIT).await?)?;
        if snapshot.entries.is_empty() || snapshot.entries.len() != snapshot.count {
            return Err(Error::Invalid);
        }
        let mut ids = HashSet::new();
        let mut records = Vec::with_capacity(snapshot.count);
        for entry in snapshot.entries {
            if !is_cve(&entry.cve_id)
                || !ids.insert(entry.cve_id.clone())
                || !bounded_text(&entry.vendor_project, 240)
                || !bounded_text(&entry.product, 240)
                || !bounded_text(&entry.vulnerability_name, 500)
            {
                return Err(Error::Invalid);
            }
            records.push(KevRecord {
                cve_id: entry.cve_id,
                vendor: entry.vendor_project,
                product: entry.product,
                title: entry.vulnerability_name,
                added_on: parse_date(&entry.date_added).ok_or(Error::Invalid)?,
            });
        }
        Ok(Snapshot::Changed {
            records,
            validator: stamp,
        })
    }

    pub(super) async fn eol(&self, etag: Option<&str>) -> Result<Snapshot<Vec<EolProduct>>> {
        let response = self
            .get(
                self.eol.clone(),
                etag.map(|value| (header::IF_NONE_MATCH, value)),
            )
            .await?;
        if response.status() == StatusCode::NOT_MODIFIED && etag.is_some() {
            return Ok(Snapshot::Unchanged);
        }
        expect_ok(&response)?;
        let stamp = validator(response.headers(), header::ETAG);
        let response: EolFeed = json(&bounded_body(response, JSON_LIMIT).await?)?;
        if !response.schema_version.starts_with("1.") || response.result.is_empty() {
            return Err(Error::Invalid);
        }
        let mut products = HashSet::new();
        for product in &response.result {
            if !slug(&product.key)
                || !bounded_text(&product.name, 240)
                || !products.insert(&product.key)
            {
                return Err(Error::Invalid);
            }
            let mut cycles = HashSet::new();
            for release in &product.releases {
                if !bounded_text(&release.cycle, 80)
                    || !cycles.insert(&release.cycle)
                    || !valid_date(release.eol_from.as_deref())
                    || !valid_date(release.released_on.as_deref())
                {
                    return Err(Error::Invalid);
                }
            }
        }
        Ok(Snapshot::Changed {
            records: response.result,
            validator: stamp,
        })
    }

    fn osv_url(&self, ecosystem: Ecosystem, record: &str) -> Result<Url> {
        self.osv
            .join(&format!("{}/{}", ecosystem.osv_name(), record))
            .map_err(|_| Error::Invalid)
    }

    pub(super) async fn osv_full(&self, ecosystem: Ecosystem) -> Result<OsvArchive> {
        let mut response = self.get(self.osv_url(ecosystem, "all.zip")?, None).await?;
        expect_ok(&response)?;
        if response
            .content_length()
            .is_some_and(|len| len > OSV_ARCHIVE_LIMIT as u64)
        {
            return Err(Error::Limit);
        }
        let file = tempfile::tempfile_in(&self.scratch).map_err(|_| Error::Io)?;
        let mut file = tokio::fs::File::from_std(file);
        let mut written = 0;
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Http)? {
            written += chunk.len();
            if written > OSV_ARCHIVE_LIMIT {
                return Err(Error::Limit);
            }
            file.write_all(&chunk).await.map_err(|_| Error::Io)?;
        }
        file.flush().await.map_err(|_| Error::Io)?;
        let file = file.into_std().await;
        tokio::task::spawn_blocking(move || OsvArchive::validate(file, ecosystem))
            .await
            .map_err(|_| Error::Io)?
    }

    /// A partial response that cannot reach the overlap requires a full refresh.
    pub(super) async fn osv_incremental(
        &self,
        ecosystem: Ecosystem,
        watermark: OffsetDateTime,
    ) -> Result<Option<Vec<OsvRecord>>> {
        let url = self.osv_url(ecosystem, "modified_id.csv")?;
        let range = format!("bytes=0-{}", OSV_INDEX_LIMIT - 1);
        let response = self.get(url, Some((header::RANGE, &range))).await?;
        let complete = match response.status() {
            StatusCode::OK => true,
            StatusCode::PARTIAL_CONTENT => entire_range(response.headers())?,
            _ => return Err(Error::Status),
        };
        let bytes = match bounded_body(response, OSV_INDEX_LIMIT).await {
            Err(Error::Limit) => return Ok(None),
            result => result?,
        };
        let after = watermark - time::Duration::hours(2);
        let Some(entries) = index_entries(&bytes, after, complete)? else {
            return Ok(None);
        };
        let mut records = Vec::new();
        for (id, index_modified) in entries {
            let url = self.osv_url(ecosystem, &format!("{id}.json"))?;
            let response = self.get(url, None).await?;
            expect_ok(&response)?;
            let record: OsvInput = json(&bounded_body(response, OSV_RECORD_LIMIT).await?)?;
            if record.id != id || timestamp(&record.modified)? < index_modified {
                // OSV's list can lead the individual records. Retry the same window.
                return Err(Error::Invalid);
            }
            if let Some(record) = record.normalized(ecosystem)? {
                records.push(record);
            }
        }
        Ok(Some(records))
    }
}

fn expect_ok(response: &Response) -> Result<()> {
    if response.status() != StatusCode::OK {
        return Err(Error::Status);
    }
    Ok(())
}

async fn bounded_body(mut response: Response, limit: usize) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(Error::Limit);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Http)? {
        if chunk.len() > limit - body.len() {
            return Err(Error::Limit);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn validator(headers: &HeaderMap, name: header::HeaderName) -> Option<String> {
    headers
        .get(name)?
        .to_str()
        .ok()
        .filter(|value| bounded_text(value, 512))
        .map(str::to_owned)
}

fn entire_range(headers: &HeaderMap) -> Result<bool> {
    let range = headers
        .get(header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes 0-"))
        .ok_or(Error::Invalid)?;
    let (last, total) = range.split_once('/').ok_or(Error::Invalid)?;
    let last: usize = last.parse().map_err(|_| Error::Invalid)?;
    let total: usize = total.parse().map_err(|_| Error::Invalid)?;
    if last >= total || last >= OSV_INDEX_LIMIT {
        return Err(Error::Invalid);
    }
    Ok(last + 1 == total)
}

fn index_entries(
    bytes: &[u8],
    after: OffsetDateTime,
    complete: bool,
) -> Result<Option<BTreeMap<String, OffsetDateTime>>> {
    let bytes = if complete {
        bytes
    } else {
        let last_line = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .ok_or(Error::Invalid)?;
        &bytes[..last_line]
    };
    let csv = std::str::from_utf8(bytes).map_err(|_| Error::Invalid)?;
    if csv.is_empty() {
        return Err(Error::Invalid);
    }
    let mut entries = BTreeMap::new();
    let mut prior = None;
    for entry in csv.lines() {
        let (modified, id) = entry.split_once(',').ok_or(Error::Invalid)?;
        let modified = timestamp(modified)?;
        if prior.is_some_and(|previous| modified > previous) || !advisory_id(id) {
            return Err(Error::Invalid);
        }
        if modified < after {
            return Ok(Some(entries));
        }
        if entries.len() == MAX_INCREMENTAL_RECORDS {
            return Ok(None);
        }
        entries.entry(id.to_owned()).or_insert(modified);
        prior = Some(modified);
    }
    Ok(complete.then_some(entries))
}

/// A full export in which every record has passed validation.
///
/// The npm export holds over 200,000 records, which take hundreds of megabytes
/// once parsed. They stay in the scratch file and are parsed again, a batch at
/// a time, while they are published.
pub(super) struct OsvArchive {
    archive: ZipArchive<File>,
    ecosystem: Ecosystem,
    pub(super) ids: Vec<String>,
    pub(super) watermark: OffsetDateTime,
}

impl OsvArchive {
    fn validate(file: File, ecosystem: Ecosystem) -> Result<Self> {
        let mut archive = ZipArchive::new(file).map_err(|_| Error::Invalid)?;
        if archive.is_empty() || archive.len() > OSV_ENTRY_LIMIT {
            return Err(Error::Limit);
        }
        let mut expanded = 0usize;
        let mut seen = HashSet::new();
        let mut ids = Vec::new();
        let mut watermark = None;
        for index in 0..archive.len() {
            let Some(data) = archive_entry(&mut archive, index)? else {
                continue;
            };
            expanded += data.len();
            if expanded > OSV_EXPANDED_LIMIT {
                return Err(Error::Limit);
            }
            let record: OsvInput = json(&data)?;
            if !seen.insert(record.id.clone()) {
                return Err(Error::Invalid);
            }
            if let Some(record) = record.normalized(ecosystem)? {
                watermark = watermark.max(Some(record.modified));
                ids.push(record.id);
            }
        }
        Ok(Self {
            archive,
            ecosystem,
            ids,
            watermark: watermark.ok_or(Error::Invalid)?,
        })
    }

    /// Parses the records on a blocking thread. At most one finished batch
    /// waits for the receiver, and dropping the receiver stops the thread.
    pub(super) fn batches(mut self, size: usize) -> mpsc::Receiver<Result<Vec<OsvRecord>>> {
        let (sender, receiver) = mpsc::channel(1);
        tokio::task::spawn_blocking(move || {
            let mut batch = Vec::with_capacity(size);
            for index in 0..self.archive.len() {
                match self.record(index) {
                    Ok(Some(record)) => batch.push(record),
                    Ok(None) => continue,
                    Err(error) => {
                        let _ = sender.blocking_send(Err(error));
                        return;
                    }
                }
                if batch.len() == size {
                    let full = std::mem::replace(&mut batch, Vec::with_capacity(size));
                    if sender.blocking_send(Ok(full)).is_err() {
                        return;
                    }
                }
            }
            if !batch.is_empty() {
                let _ = sender.blocking_send(Ok(batch));
            }
        });
        receiver
    }

    fn record(&mut self, index: usize) -> Result<Option<OsvRecord>> {
        match archive_entry(&mut self.archive, index)? {
            Some(data) => json::<OsvInput>(&data)?.normalized(self.ecosystem),
            None => Ok(None),
        }
    }
}

/// The bytes of one JSON record, or `None` for any other kind of entry.
fn archive_entry(archive: &mut ZipArchive<File>, index: usize) -> Result<Option<Vec<u8>>> {
    let entry = archive.by_index(index).map_err(|_| Error::Invalid)?;
    if !entry.is_file() || !entry.name().map_err(|_| Error::Invalid)?.ends_with(".json") {
        return Ok(None);
    }
    if entry.size() > OSV_RECORD_LIMIT as u64 {
        return Err(Error::Limit);
    }
    let mut data = Vec::new();
    entry
        .take(OSV_RECORD_LIMIT as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::Io)?;
    if data.len() > OSV_RECORD_LIMIT {
        return Err(Error::Limit);
    }
    Ok(Some(data))
}

fn json<T: serde::de::DeserializeOwned>(data: &[u8]) -> Result<T> {
    serde_json::from_slice(data).map_err(|_| Error::Invalid)
}

fn advisory_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

pub(super) fn is_cve(value: &str) -> bool {
    let Some((year, serial)) = value
        .strip_prefix("CVE-")
        .and_then(|tail| tail.split_once('-'))
    else {
        return false;
    };
    year.len() == 4
        && (4..=12).contains(&serial.len())
        && year
            .bytes()
            .chain(serial.bytes())
            .all(|byte| byte.is_ascii_digit())
}

fn slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 120
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_' | b'.')
        })
}

fn bounded_text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

fn timestamp(value: &str) -> Result<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339).map_err(|_| Error::Invalid)
}

pub(super) fn parse_date(value: &str) -> Option<Date> {
    if value.len() != 10 || value.as_bytes()[4] != b'-' || value.as_bytes()[7] != b'-' {
        return None;
    }
    let year = value.get(..4)?.parse().ok()?;
    let month = Month::try_from(value.get(5..7)?.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(year, month, value.get(8..)?.parse().ok()?).ok()
}

fn valid_date(value: Option<&str>) -> bool {
    value.is_none_or(|value| parse_date(value).is_some())
}

fn source_license(id: &str) -> Option<&'static str> {
    let (prefix, _) = id.split_once('-')?;
    match prefix {
        "GHSA" | "PYSEC" | "PSF" | "GO" | "CVE" | "OSV" => Some("CC BY 4.0"),
        "RUSTSEC" => Some("CC0 1.0"),
        "MAL" => Some("Apache-2.0"),
        _ => None,
    }
}

pub(super) fn normalize_package(ecosystem: Ecosystem, name: &str) -> Option<String> {
    if !bounded_text(name, 512) {
        return None;
    }
    // The Go feed contains a repository URL where OSV expects a module path.
    // Preserve the module identity so that a go.mod import can match it.
    let name = match name.strip_prefix("https://") {
        Some(path) if ecosystem == Ecosystem::Go => go_repository_module(path)?,
        _ => name,
    };
    if !name.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'/' | b'@' | b'~' | b'+')
    }) {
        return None;
    }
    if ecosystem != Ecosystem::Pypi {
        return Some(name.to_owned());
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return None;
    }
    let mut normalized = String::with_capacity(name.len());
    for byte in name.bytes() {
        if matches!(byte, b'-' | b'_' | b'.') {
            if !normalized.ends_with('-') {
                normalized.push('-');
            }
        } else {
            normalized.push(char::from(byte.to_ascii_lowercase()));
        }
    }
    Some(normalized)
}

fn go_repository_module(path: &str) -> Option<&str> {
    let (domain, module) = path.split_once('/')?;
    let valid_domain = domain.contains('.')
        && domain.len() <= 253
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        });
    let valid_module = module.split('/').all(|part| {
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with('.')
            && part.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~')
            })
    });
    (valid_domain && valid_module).then_some(path)
}

#[derive(Deserialize)]
struct OsvInput {
    id: String,
    modified: String,
    published: Option<String>,
    withdrawn: Option<String>,
    summary: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    affected: Vec<OsvAffected>,
}

impl OsvInput {
    fn normalized(self, ecosystem: Ecosystem) -> Result<Option<OsvRecord>> {
        if !advisory_id(&self.id) {
            return Err(Error::Invalid);
        }
        let Some(license) = source_license(&self.id) else {
            return Ok(None);
        };
        if self.aliases.len() > 512
            || self.affected.len() > 2048
            || self.aliases.iter().any(|alias| !advisory_id(alias))
        {
            return Err(Error::Limit);
        }
        let mut affected = BTreeMap::<String, PackageConditions>::new();
        for entry in self.affected {
            let Some(package) = entry.package else {
                continue;
            };
            if package.ecosystem != ecosystem.osv_name() {
                continue;
            }
            // This advisory also lists its Maven artifact under npm. Its npm
            // package entry remains eligible for matching.
            if ecosystem == Ecosystem::Npm
                && self.id == "GHSA-282f-qqgm-c34q"
                && package.name == "org.webjars.npm:json-pointer"
            {
                continue;
            }
            let key = if package.name == "*" {
                package.name.clone()
            } else {
                normalize_package(ecosystem, &package.name).ok_or(Error::Invalid)?
            };
            if !entry.conditions.bounded() {
                return Err(Error::Limit);
            }
            affected
                .entry(key)
                .or_insert_with(|| PackageConditions {
                    name: package.name,
                    conditions: Vec::new(),
                })
                .conditions
                .push(entry.conditions);
        }
        let mut aliases = self.aliases;
        aliases.push(self.id.clone());
        aliases.sort_unstable();
        aliases.dedup();
        Ok(Some(OsvRecord {
            modified: timestamp(&self.modified)?,
            published: self.published.as_deref().map(timestamp).transpose()?,
            withdrawn: self.withdrawn.as_deref().map(timestamp).transpose()?,
            title: self
                .summary
                .filter(|summary| bounded_text(summary, 500))
                .unwrap_or_else(|| self.id.clone()),
            id: self.id,
            aliases,
            license,
            affected,
        }))
    }
}

#[derive(Deserialize)]
struct OsvAffected {
    package: Option<OsvPackage>,
    #[serde(flatten)]
    conditions: Conditions,
}

#[derive(Deserialize)]
struct OsvPackage {
    ecosystem: String,
    name: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Conditions {
    #[serde(default)]
    pub(super) ranges: Vec<Range>,
    #[serde(default)]
    pub(super) versions: Vec<String>,
}

impl Conditions {
    fn bounded(&self) -> bool {
        self.ranges.len() <= 128
            && self.versions.len() <= 25_000
            && self
                .versions
                .iter()
                .all(|version| bounded_text(version, 256))
            && self.ranges.iter().all(|range| {
                range.events.len() <= 2048 && range.events.iter().all(|event| event.bounded())
            })
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Range {
    #[serde(rename = "type")]
    pub(super) kind: String,
    pub(super) events: Vec<Event>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Event {
    pub(super) introduced: Option<String>,
    pub(super) fixed: Option<String>,
    pub(super) last_affected: Option<String>,
    pub(super) limit: Option<String>,
}

impl Event {
    fn bounded(&self) -> bool {
        [
            &self.introduced,
            &self.fixed,
            &self.last_affected,
            &self.limit,
        ]
        .into_iter()
        .flatten()
        .all(|version| bounded_text(version, 256))
    }
}

pub(super) struct PackageConditions {
    pub(super) name: String,
    pub(super) conditions: Vec<Conditions>,
}

pub(super) struct OsvRecord {
    pub(super) id: String,
    pub(super) modified: OffsetDateTime,
    pub(super) published: Option<OffsetDateTime>,
    pub(super) withdrawn: Option<OffsetDateTime>,
    pub(super) title: String,
    pub(super) aliases: Vec<String>,
    pub(super) license: &'static str,
    pub(super) affected: BTreeMap<String, PackageConditions>,
}

#[derive(Deserialize)]
struct KevFeed {
    count: usize,
    #[serde(rename = "vulnerabilities")]
    entries: Vec<KevEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct KevEntry {
    #[serde(rename = "cveID")]
    cve_id: String,
    vendor_project: String,
    product: String,
    vulnerability_name: String,
    date_added: String,
}

pub(super) struct KevRecord {
    pub(super) cve_id: String,
    pub(super) vendor: String,
    pub(super) product: String,
    pub(super) title: String,
    pub(super) added_on: Date,
}

#[derive(Deserialize)]
struct EolFeed {
    schema_version: String,
    result: Vec<EolProduct>,
}

#[derive(Deserialize)]
pub(super) struct EolProduct {
    #[serde(rename = "name")]
    pub(super) key: String,
    #[serde(rename = "label")]
    pub(super) name: String,
    #[serde(default)]
    pub(super) identifiers: Vec<Identifier>,
    #[serde(default)]
    pub(super) releases: Vec<EolRelease>,
}

#[derive(Deserialize)]
pub(super) struct Identifier {
    #[serde(rename = "type")]
    pub(super) scheme: String,
    pub(super) id: String,
}

#[derive(Deserialize)]
pub(super) struct EolRelease {
    #[serde(rename = "name")]
    pub(super) cycle: String,
    #[serde(rename = "eolFrom")]
    pub(super) eol_from: Option<String>,
    #[serde(rename = "isEol")]
    pub(super) is_eol: Option<bool>,
    #[serde(rename = "releaseDate")]
    pub(super) released_on: Option<String>,
}

pub(super) fn docker_identifier(id: &str) -> Option<String> {
    let id = id.strip_prefix("pkg:docker/")?;
    if id.len() > 240
        || id
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        || !id.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'.' | b'/' | b'_' | b'-')
        })
    {
        return None;
    }
    match id.split_once('/') {
        Some((host, _)) if host.contains('.') || host == "localhost" => Some(id.to_owned()),
        Some(_) => Some(format!("docker.io/{id}")),
        None => Some(format!("docker.io/library/{id}")),
    }
}

pub(super) enum Snapshot<T> {
    Unchanged,
    Changed {
        records: T,
        validator: Option<String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    const FIXTURE_OSV: &str = r#"{
        "id":"GHSA-example","modified":"2026-12-01T12:00:00Z","aliases":["CVE-2026-99999"],
        "affected":[{"package":{"ecosystem":"PyPI","name":"Example__Library"},
                     "ranges":[{"type":"ECOSYSTEM","events":[{"introduced":"0"},{"fixed":"1.2.0"}]}]}]
    }"#;

    #[test]
    fn go_repository_url_matches_the_module_path() {
        let record: OsvInput = json(
            br#"{
                "id":"GHSA-example","modified":"2026-12-01T12:00:00Z",
                "affected":[{"package":{"ecosystem":"Go","name":"https://github.com/example/module"},
                             "versions":["v1.0.0"]}]
            }"#,
        )
        .unwrap();
        let record = record.normalized(Ecosystem::Go).unwrap().unwrap();
        assert!(record.affected.contains_key("github.com/example/module"));
        for malformed in [
            "http://github.com/example/module",
            "https://user@github.com/example/module",
            "https://github.com:443/example/module",
            "https://github.com/example//module",
            "https://github.com/example/../module",
            "https://github.com/example/module?query",
        ] {
            assert!(normalize_package(Ecosystem::Go, malformed).is_none());
        }
        assert!(normalize_package(Ecosystem::Npm, "https://github.com/example/module").is_none());
    }

    #[test]
    fn known_mislabelled_maven_coordinate_keeps_the_npm_package() {
        let fixture = r#"{
            "id":"GHSA-282f-qqgm-c34q","modified":"2026-12-01T12:00:00Z",
            "affected":[{"package":{"ecosystem":"npm","name":"jsonpointer"},"versions":["1.0.0"]},
                        {"package":{"ecosystem":"npm","name":"org.webjars.npm:json-pointer"}}]
        }"#;
        let record: OsvInput = json(fixture.as_bytes()).unwrap();
        let record = record.normalized(Ecosystem::Npm).unwrap().unwrap();
        assert_eq!(record.affected.len(), 1);
        assert!(record.affected.contains_key("jsonpointer"));

        let unrelated = fixture.replace("GHSA-282f-qqgm-c34q", "GHSA-example");
        let record: OsvInput = json(unrelated.as_bytes()).unwrap();
        assert!(matches!(
            record.normalized(Ecosystem::Npm),
            Err(Error::Invalid)
        ));
    }

    fn export(entries: &[(&str, &str)]) -> File {
        let mut zip = zip::ZipWriter::new(tempfile::tempfile().unwrap());
        for (name, body) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap()
    }

    #[tokio::test]
    async fn validated_exports_are_read_back_in_order_and_in_batches() {
        let record = |id: &str, day: u8| {
            format!(r#"{{"id":"{id}","modified":"2026-12-{day:02}T12:00:00Z"}}"#)
        };
        let (one, two, three) = (
            record("GHSA-one", 1),
            record("GHSA-two", 3),
            record("GHSA-three", 2),
        );
        let unlicensed = record("OTHER-four", 9);
        let archive = OsvArchive::validate(
            export(&[
                ("GHSA-one.json", &one),
                ("notes.txt", "not a record"),
                ("GHSA-two.json", &two),
                ("OTHER-four.json", &unlicensed),
                ("GHSA-three.json", &three),
            ]),
            Ecosystem::Npm,
        )
        .unwrap();
        assert_eq!(archive.ids, ["GHSA-one", "GHSA-two", "GHSA-three"]);
        assert_eq!(
            archive.watermark,
            timestamp("2026-12-03T12:00:00Z").unwrap()
        );

        let mut batches = archive.batches(2);
        let mut read = Vec::new();
        while let Some(batch) = batches.recv().await {
            let ids: Vec<_> = batch.unwrap().into_iter().map(|record| record.id).collect();
            read.push(ids);
        }
        assert_eq!(read, [vec!["GHSA-one", "GHSA-two"], vec!["GHSA-three"]]);
    }

    #[test]
    fn one_bad_or_repeated_record_rejects_the_whole_export() {
        let good = r#"{"id":"GHSA-one","modified":"2026-12-01T12:00:00Z"}"#;
        for bad in [good, "{", r#"{"id":"GHSA-two","modified":"yesterday"}"#] {
            assert!(matches!(
                OsvArchive::validate(
                    export(&[("GHSA-one.json", good), ("GHSA-two.json", bad)]),
                    Ecosystem::Npm
                ),
                Err(Error::Invalid)
            ));
        }
    }

    #[tokio::test]
    async fn reads_bounded_zip_and_normalizes_package_names() {
        let file = export(&[("GHSA-example.json", FIXTURE_OSV)]);
        let archive = OsvArchive::validate(file, Ecosystem::Pypi).unwrap();
        let parsed = archive.batches(8).recv().await.unwrap().unwrap();
        assert_eq!(parsed[0].affected.keys().next().unwrap(), "example-library");
        assert_eq!(parsed[0].aliases, ["CVE-2026-99999", "GHSA-example"]);
        assert_eq!(
            docker_identifier("pkg:docker/library/postgres").as_deref(),
            Some("docker.io/library/postgres")
        );
        assert_eq!(
            docker_identifier("pkg:docker/ghcr.io/example/image").as_deref(),
            Some("ghcr.io/example/image")
        );
        assert_eq!(docker_identifier("pkg:docker/example/../outside"), None);
    }

    #[test]
    fn partial_index_requires_reaching_the_overlap() {
        let recent = b"2026-12-01T12:01:00Z,GHSA-example\n2026-12-01T12:00:00Z,GHSA-other\n2026-12";
        let after = timestamp("2026-12-01T10:00:00Z").unwrap();
        assert!(index_entries(recent, after, false).unwrap().is_none());
        let covered =
            b"2026-12-01T12:01:00Z,GHSA-example\n2026-12-01T09:59:00Z,GHSA-other\n2026-12";
        assert_eq!(
            index_entries(covered, after, false).unwrap().unwrap().len(),
            1
        );
        let invalid = b"2026-12-01T12:01:00Z,../other";
        assert!(index_entries(invalid, after, true).is_err());
    }

    #[tokio::test]
    async fn kev_conditionals_and_bad_counts_are_distinct() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            for (status, json) in [
                ("304 Not Modified", ""),
                (
                    "200 OK",
                    r#"{"count":2,"vulnerabilities":[{"cveID":"CVE-2026-99999","vendorProject":"Example","product":"Product","vulnerabilityName":"Sample title","dateAdded":"2026-12-01"}]}"#,
                ),
                (
                    "200 OK",
                    r#"{"count":1,"vulnerabilities":[{"cveID":"CVE-2026-99999","vendorProject":"Example","product":"Product","vulnerabilityName":"Sample title","dateAdded":"2026-12-01"}]}"#,
                ),
            ] {
                let (mut connection, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buf = [0; 512];
                while !request.ends_with(b"\r\n\r\n") {
                    let count = connection.read(&mut buf).await.unwrap();
                    assert!(count > 0);
                    request.extend_from_slice(&buf[..count]);
                }
                if status.starts_with("304") {
                    assert!(
                        String::from_utf8(request)
                            .unwrap()
                            .to_ascii_lowercase()
                            .contains("if-modified-since:")
                    );
                }
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nLast-Modified: Tue, 01 Dec 2026 12:00:00 GMT\r\nConnection: close\r\n\r\n{json}",
                    json.len()
                );
                connection.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let base = format!("http://{addr}/");
        let client = Client::new(
            std::env::temp_dir(),
            &base,
            &base,
            &base,
            reqwest::Client::builder().no_proxy(),
        )
        .unwrap();
        assert!(matches!(
            client.kev(Some("Tue, 01 Dec 2026 12:00:00 GMT")).await,
            Ok(Snapshot::Unchanged)
        ));
        assert!(matches!(client.kev(None).await, Err(Error::Invalid)));
        match client.kev(None).await.unwrap() {
            Snapshot::Changed { records, validator } => {
                assert_eq!(records[0].cve_id, "CVE-2026-99999");
                assert!(validator.is_some());
            }
            Snapshot::Unchanged => panic!("fixture served a full snapshot"),
        }
        fixture.await.unwrap();
    }
}

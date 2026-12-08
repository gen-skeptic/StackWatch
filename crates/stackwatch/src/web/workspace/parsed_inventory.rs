//! Bounded, local parsing. Only inventory fields leave these functions.

use std::collections::BTreeMap;

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_saphyr::{Budget, DuplicateKeyPolicy, Options};
use url::Url;

use crate::database::tenant::inventory::ParsedItem;

mod device;
mod sbom;

pub(super) const PASTE_MAX: usize = 256 * 1024;
pub(super) const UPLOAD_MAX: usize = 10 * 1024 * 1024;
pub(super) const ITEM_LIMIT: usize = 5_000;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ImportKind {
    Package,
    Lockfile,
    Compose,
    Kubernetes,
    Device,
    Sbom,
}

impl ImportKind {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Package => "package",
            Self::Lockfile => "lockfile",
            Self::Compose => "compose",
            Self::Kubernetes => "kubernetes",
            Self::Device => "device",
            Self::Sbom => "sbom",
        }
    }

    pub(super) fn accepts_filename(self, name: &str) -> bool {
        match self {
            Self::Package => name.eq_ignore_ascii_case("package.json"),
            Self::Lockfile => name.eq_ignore_ascii_case("package-lock.json"),
            Self::Compose => name.rsplit_once('.').is_some_and(|(_, extension)| {
                extension.eq_ignore_ascii_case("yaml") || extension.eq_ignore_ascii_case("yml")
            }),
            Self::Kubernetes => name.rsplit_once('.').is_some_and(|(_, extension)| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "yaml" | "yml" | "json"
                )
            }),
            Self::Device | Self::Sbom => name
                .rsplit_once('.')
                .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("json")),
        }
    }
}

pub(super) struct ParsedImport {
    pub items: Vec<ParsedItem>,
    pub warnings: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ParseError {
    Size,
    Encoding,
    Syntax,
    ItemLimit,
    UnsupportedOnly,
    SbomComplexity,
    UnsupportedSbom,
}

impl ParseError {
    pub(super) fn message(&self) -> &'static str {
        match self {
            Self::Size => "The input exceeds the size limit for this file type.",
            Self::Encoding => "Provide a UTF-8 text file without null characters.",
            Self::Syntax => "We could not read this file. Check its format and try again.",
            Self::ItemLimit => "This import lists more than 5,000 distinct software entries.",
            Self::UnsupportedOnly => {
                "The file had no software entries that could be read. Check the selected format."
            }
            Self::SbomComplexity => {
                "This SBOM has too many nested sections or records. Split it into smaller files."
            }
            Self::UnsupportedSbom => {
                "This SBOM contains no supported versioned package URLs. Use package URLs for npm, PyPI, Go modules, or crates.io."
            }
        }
    }
}

type OwnedIdentity = (String, String, String, String, String);

#[derive(Default)]
struct Inventory {
    items: BTreeMap<OwnedIdentity, ParsedItem>,
    warnings: usize,
}

impl Inventory {
    fn record(&mut self, item: Option<ParsedItem>) -> Result<(), ParseError> {
        if let Some(item) = item {
            let ((kind, ecosystem, key, scope), version) = item.identity();
            self.items.insert(
                (
                    kind.into(),
                    ecosystem.into(),
                    key.into(),
                    scope.into(),
                    version.into(),
                ),
                item,
            );
            if self.items.len() > ITEM_LIMIT {
                return Err(ParseError::ItemLimit);
            }
        } else {
            self.warnings += 1;
        }
        Ok(())
    }
}

pub(super) fn parse(kind: ImportKind, bytes: &[u8]) -> Result<ParsedImport, ParseError> {
    let limit = match kind {
        ImportKind::Lockfile | ImportKind::Kubernetes | ImportKind::Device | ImportKind::Sbom => {
            UPLOAD_MAX
        }
        ImportKind::Package | ImportKind::Compose => PASTE_MAX,
    };
    if bytes.len() > limit {
        return Err(ParseError::Size);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ParseError::Encoding)?;
    if text.contains('\0') {
        return Err(ParseError::Encoding);
    }
    let mut inventory = Inventory::default();
    match kind {
        ImportKind::Package => package(text, &mut inventory)?,
        ImportKind::Lockfile => lockfile(text, &mut inventory)?,
        ImportKind::Compose => compose(text, &mut inventory)?,
        ImportKind::Kubernetes => kubernetes(text, &mut inventory)?,
        ImportKind::Device => device::parse(text, &mut inventory)?,
        ImportKind::Sbom => sbom::parse(text, &mut inventory)?,
    }
    if inventory.items.is_empty() && inventory.warnings > 0 {
        return Err(ParseError::UnsupportedOnly);
    }
    Ok(ParsedImport {
        items: inventory.items.into_values().collect(),
        warnings: inventory.warnings,
    })
}

fn load_json(text: &str) -> Result<Value, ParseError> {
    let value: Value = serde_json::from_str(text).map_err(|_| ParseError::Syntax)?;
    if !value.is_object() {
        return Err(ParseError::Syntax);
    }
    Ok(value)
}

fn package(text: &str, inventory: &mut Inventory) -> Result<(), ParseError> {
    let document = load_json(text)?;
    for (field, scope) in [
        ("dependencies", "runtime"),
        ("devDependencies", "dev"),
        ("optionalDependencies", "optional"),
        ("peerDependencies", "peer"),
    ] {
        if let Some(entries) = document.get(field) {
            let entries = entries.as_object().ok_or(ParseError::Syntax)?;
            for (name, spec) in entries {
                let spec = spec.as_str().ok_or(ParseError::Syntax)?;
                inventory.record(package_item(name, spec, scope))?;
            }
        }
    }
    Ok(())
}

fn lockfile(text: &str, inventory: &mut Inventory) -> Result<(), ParseError> {
    let document = load_json(text)?;
    let version = document["lockfileVersion"]
        .as_u64()
        .ok_or(ParseError::Syntax)?;
    if !matches!(version, 1..=3) {
        return Err(ParseError::Syntax);
    }
    if let Some(packages) = document.get("packages") {
        let entries = packages.as_object().ok_or(ParseError::Syntax)?;
        for (path, data) in entries {
            let install_name = path
                .rsplit_once("/node_modules/")
                .map(|(_, name)| name)
                .or_else(|| path.strip_prefix("node_modules/"));
            if let Some(name) = install_name {
                inventory.record(locked_item(name, data))?;
            }
        }
    } else if let Some(dependencies) = document.get("dependencies") {
        let first = dependencies.as_object().ok_or(ParseError::Syntax)?;
        let mut pending = vec![first.iter()];
        while let Some(iter) = pending.last_mut() {
            if let Some((name, data)) = iter.next() {
                inventory.record(locked_item(name, data))?;
                if let Some(nested) = data.get("dependencies") {
                    let nested = nested.as_object().ok_or(ParseError::Syntax)?;
                    pending.push(nested.iter());
                }
            } else {
                pending.pop();
            }
        }
    } else if version != 1 {
        return Err(ParseError::Syntax);
    }
    Ok(())
}

fn package_item(name: &str, spec: &str, scope: &str) -> Option<ParsedItem> {
    let name = npm_name(name)?;
    let (name, spec) = match spec.strip_prefix("npm:") {
        Some(alias) => {
            let (target, spec) = alias.rsplit_once('@')?;
            (npm_name(target)?, spec)
        }
        None => (name, spec),
    };
    let spec = spec.trim();
    if !safe_version(spec) {
        // URLs and local references may contain credentials or private paths.
        // Keep the dependency's name and a fixed label, never that reference.
        return Some(unmatched_npm(name, scope));
    }
    let resolution = if semver::Version::parse(spec).is_ok() {
        "pinned"
    } else if spec.as_bytes()[0].is_ascii_alphabetic() && !spec.contains(['*', ' ', '|']) {
        "unknown"
    } else {
        "range"
    };
    Some(npm_item(name, spec, scope, resolution))
}

fn locked_item(install_name: &str, data: &Value) -> Option<ParsedItem> {
    if data["link"].as_bool() == Some(true)
        || data
            .get("resolved")
            .is_some_and(|value| !value.as_str().is_some_and(public_registry_tarball))
    {
        return None;
    }
    let mut name = data["name"].as_str().unwrap_or(install_name);
    let mut version = data["version"].as_str()?;
    if let Some(alias) = version.strip_prefix("npm:") {
        (name, version) = alias.rsplit_once('@')?;
    }
    let name = npm_name(name)?;
    if version.len() > 128 || semver::Version::parse(version).is_err() {
        return None;
    }
    let scope = match (data["dev"].as_bool(), data["optional"].as_bool()) {
        (Some(true), Some(true)) => "dev-optional",
        (Some(true), _) => "dev",
        (_, Some(true)) => "optional",
        _ => "runtime",
    };
    Some(npm_item(name, version, scope, "locked"))
}

fn public_registry_tarball(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && matches!(
                url.host_str(),
                Some("registry.npmjs.org" | "registry.npmjs.com")
            )
            && url.path().ends_with(".tgz")
    })
}

fn npm_item(name: String, version: &str, scope: &str, resolution: &str) -> ParsedItem {
    ParsedItem {
        kind: "package".into(),
        ecosystem: "npm".into(),
        package_key: Some(name.clone()),
        product_id: None,
        item_key: name.clone(),
        raw_name: name,
        version_spec: version.into(),
        version_resolved: matches!(resolution, "pinned" | "locked").then(|| version.into()),
        resolution: resolution.into(),
        scope: scope.into(),
    }
}

fn unmatched_npm(name: String, scope: &str) -> ParsedItem {
    ParsedItem {
        kind: "product".into(),
        ecosystem: String::new(),
        package_key: None,
        product_id: None,
        item_key: format!("npm-unmatched:{name}"),
        raw_name: name,
        version_spec: "External reference".into(),
        version_resolved: None,
        resolution: "unknown".into(),
        scope: scope.into(),
    }
}

pub(super) fn npm_name(name: &str) -> Option<String> {
    fn part(value: &str) -> bool {
        let mut bytes = value.bytes();
        bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
            && bytes.all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }
    let valid = match name.strip_prefix('@') {
        Some(scoped) => scoped
            .split_once('/')
            .is_some_and(|(scope, package)| part(scope) && part(package)),
        None => part(name),
    };
    (valid && name.len() <= 214).then(|| name.to_ascii_lowercase())
}

fn safe_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 128
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._+^~<>=*| ".contains(&b))
}

#[derive(Deserialize)]
struct ComposeDocument {
    services: BTreeMap<String, ComposeService>,
    include: Option<IgnoredAny>,
}

#[derive(Deserialize)]
struct ComposeService {
    image: Option<String>,
    extends: Option<IgnoredAny>,
}

fn yaml_options(multi_document: bool) -> Options {
    let mut budget = Budget::default();
    budget.max_depth = 32;
    budget.flow_nesting_limit = 32;
    budget.max_nodes = if multi_document { 120_000 } else { 20_000 };
    budget.max_events = if multi_document { 300_000 } else { 50_000 };
    budget.max_aliases = 64;
    budget.max_anchors = 64;
    budget.max_recorded_anchor_events = 10_000;
    budget.max_recorded_anchor_bytes = PASTE_MAX;
    budget.max_total_scalar_bytes = if multi_document {
        UPLOAD_MAX
    } else {
        2 * PASTE_MAX
    };
    budget.max_inclusion_depth = 0;
    budget.max_documents = if multi_document { 128 } else { 1 };
    budget.max_merge_keys = 64;
    let mut options = Options::default();
    options.budget = Some(budget);
    options.duplicate_keys = DuplicateKeyPolicy::Error;
    options.reject_unsupported_tags = true;
    options
}

fn compose(text: &str, inventory: &mut Inventory) -> Result<(), ParseError> {
    let document: ComposeDocument = serde_saphyr::from_str_with_options(text, yaml_options(false))
        .map_err(|_| ParseError::Syntax)?;
    if document.include.is_some() {
        inventory.warnings += 1;
    }
    for service in document.services.into_values() {
        if service.extends.is_some() {
            inventory.warnings += 1;
        }
        inventory.record(service.image.as_deref().and_then(docker_item))?;
    }
    Ok(())
}

fn kubernetes(text: &str, inventory: &mut Inventory) -> Result<(), ParseError> {
    let documents: Vec<Value> = serde_saphyr::from_multiple_with_options(text, yaml_options(true))
        .map_err(|_| ParseError::Syntax)?;
    if documents.is_empty() {
        return Err(ParseError::Syntax);
    }
    let mut pending: Vec<_> = documents.iter().collect();
    while let Some(resource) = pending.pop() {
        let kind = resource["kind"]
            .as_str()
            .filter(|kind| !kind.is_empty())
            .ok_or(ParseError::Syntax)?;
        let path = match kind {
            "List"
            | "PodList"
            | "DeploymentList"
            | "StatefulSetList"
            | "DaemonSetList"
            | "ReplicaSetList"
            | "JobList"
            | "CronJobList"
            | "ReplicationControllerList" => {
                pending.extend(resource["items"].as_array().ok_or(ParseError::Syntax)?);
                continue;
            }
            "Pod" => "/spec",
            "Deployment"
            | "StatefulSet"
            | "DaemonSet"
            | "ReplicaSet"
            | "Job"
            | "ReplicationController" => "/spec/template/spec",
            "CronJob" => "/spec/jobTemplate/spec/template/spec",
            _ => {
                inventory.warnings += 1;
                continue;
            }
        };
        let spec = resource
            .pointer(path)
            .and_then(Value::as_object)
            .ok_or(ParseError::Syntax)?;
        let containers = spec
            .get("containers")
            .and_then(Value::as_array)
            .filter(|c| !c.is_empty())
            .ok_or(ParseError::Syntax)?;
        for container in containers {
            kube_image(container, inventory)?;
        }
        for key in ["initContainers", "ephemeralContainers"] {
            if let Some(entries) = spec.get(key) {
                for container in entries.as_array().ok_or(ParseError::Syntax)? {
                    kube_image(container, inventory)?;
                }
            }
        }
    }
    Ok(())
}

fn kube_image(container: &Value, inventory: &mut Inventory) -> Result<(), ParseError> {
    let image = container["image"]
        .as_str()
        .filter(|image| !image.is_empty())
        .ok_or(ParseError::Syntax)?;
    inventory.record(docker_item(image))
}

fn literal_defaults(image: &str) -> Option<String> {
    if image.len() > 1024 {
        return None;
    }
    let mut remaining = image;
    let mut output = String::new();
    while let Some((before, expansion)) = remaining.split_once("${") {
        let (expression, after) = expansion.split_once('}')?;
        let (name, value) = expression.split_once(":-")?;
        let mut name = name.bytes();
        if before.contains('$')
            || value.contains(['$', '{', '}'])
            || !name
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !name.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return None;
        }
        output.push_str(before);
        output.push_str(value);
        remaining = after;
    }
    if remaining.contains('$') {
        return None;
    }
    output.push_str(remaining);
    Some(output)
}

fn docker_item(image: &str) -> Option<ParsedItem> {
    let image = literal_defaults(image)?;
    let (reference, digest) = image
        .split_once('@')
        .map_or((image.as_str(), None), |(name, digest)| {
            (name, Some(digest))
        });
    if let Some(digest) = digest {
        let hash = digest.strip_prefix("sha256:")?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    let last_component = reference.rsplit('/').next()?;
    let (repository, tag) = if let Some((_, tag)) = last_component.rsplit_once(':') {
        let repository = &reference[..reference.len().checked_sub(tag.len() + 1)?];
        if !docker_tag(tag) {
            return None;
        }
        (repository, Some(tag))
    } else {
        (reference, None)
    };
    let repository = docker_repository(repository)?;
    let (version, resolved) = match (tag, digest) {
        (_, Some(value)) => (value, None),
        (Some(value), None) if value != "latest" => (value, docker_numeric_version(value)),
        _ => ("latest", None),
    };
    Some(ParsedItem {
        kind: "product".into(),
        ecosystem: String::new(),
        package_key: None,
        product_id: None,
        item_key: repository.clone(),
        raw_name: repository,
        version_spec: version.into(),
        version_resolved: resolved.map(str::to_owned),
        resolution: if resolved.is_some() {
            "pinned"
        } else {
            "unknown"
        }
        .into(),
        scope: "runtime".into(),
    })
}

fn docker_tag(tag: &str) -> bool {
    let mut bytes = tag.bytes();
    tag.len() <= 128
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn docker_numeric_version(tag: &str) -> Option<&str> {
    let base = tag.split_once('-').map_or(tag, |(prefix, _)| prefix);
    base.split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        .then_some(base)
}

fn docker_repository(repository: &str) -> Option<String> {
    fn component(part: &str) -> bool {
        let edge = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        let bytes = part.as_bytes();
        bytes.first().is_some_and(edge)
            && bytes.last().is_some_and(edge)
            && bytes.split(edge).filter(|run| !run.is_empty()).all(|run| {
                run == b"." || run == b"_" || run == b"__" || run.iter().all(|b| *b == b'-')
            })
    }
    fn port(value: &str) -> bool {
        !value.is_empty()
            && value.bytes().all(|b| b.is_ascii_digit())
            && value.parse::<u16>().is_ok_and(|port| port > 0)
    }
    let first = repository.split('/').next()?;
    let has_registry =
        repository.contains('/') && (first.contains(['.', ':']) || first == "localhost");
    let (registry, path) = if has_registry {
        let (registry, path) = repository.split_once('/')?;
        let registry = if let Some((address, suffix)) = registry
            .strip_prefix('[')
            .and_then(|value| value.split_once(']'))
        {
            let address = address.parse::<std::net::Ipv6Addr>().ok()?;
            if !suffix.is_empty() && !suffix.strip_prefix(':').is_some_and(port) {
                return None;
            }
            format!("[{address}]{suffix}")
        } else {
            let (host, suffix) = registry
                .split_once(':')
                .map_or((registry, None), |(host, port)| (host, Some(port)));
            let host = host.to_ascii_lowercase();
            if !host.split('.').all(component)
                || host.contains('_')
                || suffix.is_some_and(|value| !port(value))
            {
                return None;
            }
            let host = if host == "index.docker.io" {
                "docker.io"
            } else {
                &host
            };
            suffix.map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
        };
        (registry, path)
    } else {
        ("docker.io".into(), repository)
    };
    if !path.split('/').all(component) {
        return None;
    }
    let normalized = if registry == "docker.io" && !path.contains('/') {
        format!("{registry}/library/{path}")
    } else {
        format!("{registry}/{path}")
    };
    (normalized.len() <= 255).then_some(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_classifies_ranges_and_removes_external_references() {
        let raw = br#"{"dependencies":{"other":"npm:@scope/real@^1.2.3","fixed":"1.2.3","local":"https://example.invalid/a"},"devDependencies":{"fixed":"1.2.3"}}"#;
        let result = parse(ImportKind::Package, raw).unwrap();
        assert_eq!(result.items.len(), 4);
        assert!(result.items.iter().any(|i| i.item_key == "@scope/real"
            && i.resolution == "range"
            && i.version_resolved.is_none()));
        assert_eq!(
            result
                .items
                .iter()
                .filter(|i| i.item_key == "fixed")
                .count(),
            2
        );
        assert!(
            !serde_json::to_string(&result.items)
                .unwrap()
                .contains("example.invalid")
        );
    }

    #[test]
    fn lockfile_formats_deduplicate_locations_and_keep_nested_versions() {
        let old = br#"{"lockfileVersion":1,"dependencies":{"lib":{"version":"1.2.3","dependencies":{"lib":{"version":"2.3.4"}}}}}"#;
        let current = br#"{"lockfileVersion":3,"packages":{"":{"name":"app"},"node_modules/lib":{"version":"1.2.3"},"node_modules/pkg/node_modules/lib":{"version":"2.3.4"},"node_modules/other/node_modules/lib":{"version":"1.2.3"},"node_modules/ignored":{"link":true,"version":"3.1.0"}}}"#;
        let v2 = std::str::from_utf8(current)
            .unwrap()
            .replace("\"lockfileVersion\":3", "\"lockfileVersion\":2");
        for source in [old.as_slice(), current.as_slice(), v2.as_bytes()] {
            let result = parse(ImportKind::Lockfile, source).unwrap();
            assert_eq!(result.items.len(), 2);
            assert_eq!(result.items[0].version_key(), "1.2.3");
            assert_eq!(result.items[1].version_key(), "2.3.4");
        }
    }

    #[test]
    fn compose_keeps_distinct_tags_and_only_literal_defaults() {
        let raw = b"services:\n  old: {image: postgres:15}\n  new: {image: 'postgres:${TAG:-16}'}\n  local: {image: 'private.internal:${NEEDS_CONFIG}', environment: {TOKEN: secret-example}}";
        let result = parse(ImportKind::Compose, raw).unwrap();
        assert_eq!(result.items.len(), 2);
        assert_eq!(result.items[0].item_key, "docker.io/library/postgres");
        assert_eq!(result.items[0].version_key(), "15");
        assert_eq!(result.items[1].version_key(), "16");
        assert_eq!(result.warnings, 1);
        assert!(
            !serde_json::to_string(&result.items)
                .unwrap()
                .contains("secret-example")
        );
    }

    #[test]
    fn parser_rejects_disallowed_documents_and_limits() {
        assert_eq!(
            parse(ImportKind::Compose, b"services: {}\n---\nservices: {}").err(),
            Some(ParseError::Syntax)
        );
        assert_eq!(
            parse(ImportKind::Compose, b"services: !include synthetic.yml").err(),
            Some(ParseError::Syntax)
        );
        assert_eq!(
            parse(ImportKind::Package, b"\0").err(),
            Some(ParseError::Encoding)
        );
        assert_eq!(
            parse(ImportKind::Package, &vec![b' '; PASTE_MAX + 1]).err(),
            Some(ParseError::Size)
        );
    }

    #[test]
    fn kubernetes_reads_workload_pod_specs_and_ignores_secret_documents() {
        let yaml = br#"
apiVersion: v1
kind: Secret
stringData: {example: 'private-value'}
---
kind: Deployment
spec:
  template:
    spec:
      initContainers: [{image: busybox:1.36}]
      containers: [{image: nginx:1.26}]
---
kind: CronJob
spec:
  jobTemplate:
    spec:
      template:
        spec:
          containers: [{image: postgres:16}]
"#;
        let parsed = parse(ImportKind::Kubernetes, yaml).unwrap();
        assert_eq!(parsed.items.len(), 3);
        assert_eq!(parsed.warnings, 1);
        assert!(
            !serde_json::to_string(&parsed.items)
                .unwrap()
                .contains("private-value")
        );
        let json = br#"{"kind":"List","items":[{"kind":"Pod","spec":{"containers":[{"image":"nginx:1.26"}]}}]}"#;
        assert_eq!(parse(ImportKind::Kubernetes, json).unwrap().items.len(), 1);
        let malformed = b"kind: Deployment\nspec:\n  template: {spec: {}}";
        assert_eq!(
            parse(ImportKind::Kubernetes, malformed).err(),
            Some(ParseError::Syntax)
        );
    }
}

use serde::Deserialize;

use super::{Inventory, ParseError, ParsedItem, docker_item};

#[derive(Deserialize)]
struct Device {
    id: String,
    name: String,
    coverage: Option<String>,
    os: Os,
    packages: Vec<NativePackage>,
    versions: Vec<SoftwareVersion>,
    workloads: Vec<Workload>,
}

#[derive(Deserialize)]
struct Os {
    name: Option<String>,
    version: Option<String>,
    kernel: Option<String>,
}

#[derive(Deserialize)]
struct NativePackage {
    name: String,
    version: String,
    manager: Option<String>,
    source: Option<String>,
    arch: Option<String>,
    architecture: Option<String>,
}

#[derive(Deserialize)]
struct SoftwareVersion {
    name: String,
    version: String,
    source: Option<String>,
}

#[derive(Deserialize)]
struct Workload {
    image: String,
    observation: Option<String>,
}

pub(super) fn parse(text: &str, inventory: &mut Inventory) -> Result<(), ParseError> {
    if !text.trim_start().starts_with('{') {
        return Err(ParseError::Syntax);
    }
    let device: Device = serde_json::from_str(text).map_err(|_| ParseError::Syntax)?;
    if token(&device.id, 96, b"-_.").is_none() || observed_text(&device.name, 255).is_none() {
        return Err(ParseError::Syntax);
    }
    if device.coverage.as_deref().is_some_and(is_historical) {
        return Err(ParseError::UnsupportedOnly);
    }

    if let Some(name) = device
        .os
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        let release = device.os.version.as_deref().unwrap_or_default();
        let key = format!("device:{}:os", device.id);
        let item = if release.trim().is_empty() {
            observed_text(name, 255)
                .map(|name| product(key, name, "Version unreported", "os", false))
        } else {
            observed_product(key, name, release, "os")
        };
        inventory.record(item)?;
    }
    if let Some(kernel) = device
        .os
        .kernel
        .as_deref()
        .filter(|kernel| !kernel.trim().is_empty())
    {
        inventory.record(observed_product(
            format!("device:{}:kernel", device.id),
            "Kernel",
            kernel,
            "kernel",
        ))?;
    }
    for package in device.packages {
        inventory.record(package.into_item())?;
    }
    for software in device.versions {
        if software.source.as_deref().is_some_and(is_historical) {
            inventory.record(None)?;
            continue;
        }
        inventory.record(observed_product(
            format!(
                "device:{}:software:{}",
                device.id,
                software.name.trim().to_ascii_lowercase()
            ),
            &software.name,
            &software.version,
            "software",
        ))?;
    }
    for workload in device.workloads {
        if workload.image.contains('$')
            || workload.observation.as_deref().is_some_and(is_historical)
        {
            inventory.record(None)?;
        } else {
            inventory.record(docker_item(&workload.image))?;
        }
    }
    if inventory.items.is_empty() {
        return Err(ParseError::UnsupportedOnly);
    }
    Ok(())
}

impl NativePackage {
    fn into_item(self) -> Option<ParsedItem> {
        let name = token(&self.name, 255, b"+.-_:")?;
        let suffix = match name.split_once(':') {
            Some((_, architecture)) => Some(token(architecture, 32, b"-_.")?),
            None => None,
        };
        let version = token(&self.version, 128, b"+:.-_~")?;
        let ecosystem = match self.manager.as_deref().or(self.source.as_deref()) {
            Some("pacman") => "pacman",
            Some("dpkg") => "dpkg",
            Some("snap") => "snap",
            _ => "native",
        };
        let scope = self
            .architecture
            .as_deref()
            .or(self.arch.as_deref())
            .and_then(|value| token(value, 32, b"-_."))
            .or(suffix)
            .unwrap_or("installed");
        Some(ParsedItem {
            kind: "package".into(),
            ecosystem: ecosystem.into(),
            package_key: Some(name.into()),
            product_id: None,
            item_key: name.into(),
            raw_name: name.into(),
            version_spec: version.into(),
            version_resolved: Some(version.into()),
            resolution: "locked".into(),
            scope: scope.into(),
        })
    }
}

fn token<'a>(value: &'a str, limit: usize, punctuation: &[u8]) -> Option<&'a str> {
    let value = value.trim();
    (value.len() <= limit
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || punctuation.contains(&byte)))
    .then_some(value)
}

fn observed_text(value: &str, limit: usize) -> Option<&str> {
    let value = value.trim();
    if let Some((reference, revision)) = value.split_once('@') {
        let (algorithm, hash) = revision.split_once(':')?;
        let length = match algorithm {
            "sha1" => 40,
            "sha256" => 64,
            _ => return None,
        };
        return (value.len() <= limit
            && token(reference, limit, b"-/_.").is_some()
            && hash.len() == length
            && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(value);
    }
    let runtime_version = value.split_once("://").is_some_and(|(runtime, version)| {
        matches!(runtime, "containerd" | "docker" | "cri-o")
            && token(version, limit, b"+:.-_~").is_some()
    });
    if value.contains("://") && !runtime_version {
        return None;
    }
    token(value, limit, b" -._+/,:()~")
}

fn is_historical(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.contains("historical") || value.contains("runbook")
}

fn observed_product(key: String, name: &str, version: &str, scope: &str) -> Option<ParsedItem> {
    let name = observed_text(name, 255)?;
    let version = observed_text(version, 128)?;
    Some(product(key, name, version, scope, true))
}

fn product(key: String, name: &str, version: &str, scope: &str, reported: bool) -> ParsedItem {
    ParsedItem {
        kind: "product".into(),
        ecosystem: String::new(),
        package_key: None,
        product_id: None,
        item_key: key,
        raw_name: name.into(),
        version_spec: version.into(),
        version_resolved: reported.then(|| version.into()),
        resolution: if reported { "pinned" } else { "unknown" }.into(),
        scope: scope.into(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::{ITEM_LIMIT, ImportKind, ParseError, UPLOAD_MAX, parse};

    #[test]
    fn records_device_software_without_inventing_package_ecosystems_or_releases() {
        let raw = br#"{
            "id":"lab-device", "name":"Lab device", "coverage":"live",
            "os":{"name":"Arch Linux","version":"", "kernel":"6.7.4-arch1-1", "arch":"x86_64"},
            "packages":[
                {"name":"kernel-tools", "version":"1:2.0-1", "manager":"pacman"},
                {"name":"sample:amd64", "version":"1.0~rc1-2", "source":"dpkg"},
                {"name":"sample", "version":"1.0~rc1-2", "source":"dpkg", "arch":"arm64"},
                {"name":"sample", "version":"1.0~rc1-2", "source":"dpkg", "arch":"arm64"},
                {"name":"sample", "version":"2.0", "source":"snap"},
                {"name":"standalone", "version":"2026.1", "manager":"unknown"}
            ],
            "versions":[
                {"name":"Tool example","version":"tool version 1.2.3 (debug)", "source":"live SSH version query"},
                {"name":"Old tool","version":"0.1", "source":"Older platform runbook"},
                {"name":"Runtime","version":"containerd://2.2.3-k3s1"},
                {"name":"Git source","version":"main@sha1:1111111111111111111111111111111111111111"},
                {"name":"Invalid Tool","version":"https://fixture.invalid/?token=private-url-fixture"}
            ],
            "workloads":[{"image":"nginx:1.26"}, {"image":"postgres:15","observation":"historical"}],
            "declared_workloads":[{"image":"busybox:latest"}],
            "historical_workloads":[{"image":"alpine:latest"}],
            "notes":["private-note-fixture"], "serial_number":"private-serial-fixture"
        }"#;
        let result = parse(ImportKind::Device, raw).unwrap();
        assert_eq!(result.items.len(), 11);
        assert_eq!(result.warnings, 3);
        for (key, name, version) in [
            ("device:lab-device:os", "Arch Linux", "Version unreported"),
            ("device:lab-device:kernel", "Kernel", "6.7.4-arch1-1"),
            (
                "device:lab-device:software:tool example",
                "Tool example",
                "tool version 1.2.3 (debug)",
            ),
            (
                "device:lab-device:software:runtime",
                "Runtime",
                "containerd://2.2.3-k3s1",
            ),
            (
                "device:lab-device:software:git source",
                "Git source",
                "main@sha1:1111111111111111111111111111111111111111",
            ),
            ("docker.io/library/nginx", "docker.io/library/nginx", "1.26"),
        ] {
            assert!(result.items.iter().any(|item| item.item_key == key
                && item.raw_name == name
                && item.version_key() == version
                && item.product_id.is_none()));
        }
        let packages: Vec<_> = result
            .items
            .iter()
            .filter(|item| item.kind == "package")
            .map(|item| {
                (
                    item.ecosystem.as_str(),
                    item.raw_name.as_str(),
                    item.version_key(),
                    item.scope.as_str(),
                )
            })
            .collect();
        assert_eq!(
            packages,
            [
                ("dpkg", "sample", "1.0~rc1-2", "arm64"),
                ("dpkg", "sample:amd64", "1.0~rc1-2", "amd64"),
                ("native", "standalone", "2026.1", "installed"),
                ("pacman", "kernel-tools", "1:2.0-1", "installed"),
                ("snap", "sample", "2.0", "installed"),
            ]
        );
        let exported = serde_json::to_string(&result.items).unwrap();
        for excluded in [
            "private-note-fixture",
            "private-serial-fixture",
            "private-url-fixture",
            "busybox",
            "alpine",
            "postgres",
            "Old tool",
        ] {
            assert!(!exported.contains(excluded));
        }
    }

    #[test]
    fn rejects_other_documents_empty_snapshots_and_inventory_beyond_limits() {
        assert!(ImportKind::Device.accepts_filename("lab-device.JSON"));
        assert!(!ImportKind::Device.accepts_filename("lab-device.yml"));
        for raw in [
            br#"{"packages": {"lab": "1.2.3"}}"#.as_slice(),
            br#"["test","Test",null,{},[],[],[]]"#.as_slice(),
        ] {
            assert_eq!(
                parse(ImportKind::Device, raw).err(),
                Some(ParseError::Syntax)
            );
        }
        let blank =
            br#"{"id":"lab","name":"Lab","os":{},"packages":[],"versions":[],"workloads":[]}"#;
        assert_eq!(
            parse(ImportKind::Device, blank).err(),
            Some(ParseError::UnsupportedOnly)
        );
        let large = json!({
            "id":"lab","name":"Lab","os":{},"versions":[],"workloads":[],
            "packages": (0..=ITEM_LIMIT).map(|number| json!({"name":format!("package-{number}"),"version":"1.0"})).collect::<Vec<_>>(),
        });
        assert_eq!(
            parse(ImportKind::Device, &serde_json::to_vec(&large).unwrap()).err(),
            Some(ParseError::ItemLimit)
        );
        assert_eq!(
            parse(ImportKind::Device, &vec![b' '; UPLOAD_MAX + 1]).err(),
            Some(ParseError::Size)
        );
    }
}

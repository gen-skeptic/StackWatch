//! Read package identities from SBOMs without retaining producer metadata.

use percent_encoding::percent_decode_str;
use serde::Deserialize;

use crate::monitoring::checked_package_identity;

use super::{Inventory, ParseError, ParsedItem, npm_name};

const MAX_NESTING: usize = 48;
const MAX_CONTAINERS: usize = 50_000;
const MAX_PURL_BYTES: usize = 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    bom_format: Option<String>,
    spec_version: Option<String>,
    spdx_version: Option<String>,
    metadata: Option<Metadata>,
    #[serde(default)]
    components: Vec<Component>,
    #[serde(default)]
    packages: Vec<SpdxPackage>,
}

#[derive(Deserialize)]
struct Metadata {
    component: Option<Component>,
}

#[derive(Deserialize)]
struct Component {
    purl: Option<String>,
    version: Option<String>,
    #[serde(default)]
    components: Vec<Component>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpdxPackage {
    version_info: Option<String>,
    #[serde(default)]
    external_refs: Vec<SpdxReference>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpdxReference {
    reference_category: String,
    reference_type: String,
    reference_locator: String,
}

pub(super) fn parse(text: &str, inventory: &mut Inventory) -> Result<(), ParseError> {
    if !text.trim_start().starts_with('{') {
        return Err(ParseError::Syntax);
    }
    check_complexity(text)?;
    let document: Document = serde_json::from_str(text).map_err(|_| ParseError::Syntax)?;
    match (
        document.bom_format.as_deref(),
        document.spdx_version.as_deref(),
    ) {
        (Some("CycloneDX"), None)
            if document
                .spec_version
                .as_deref()
                .is_some_and(|version| major(version, "1.")) =>
        {
            let mut components = document.components;
            if let Some(root) = document.metadata.and_then(|metadata| metadata.component) {
                components.push(root);
            }
            while let Some(component) = components.pop() {
                inventory.record(
                    component
                        .purl
                        .as_deref()
                        .and_then(|purl| package_item(purl, component.version.as_deref())),
                )?;
                components.extend(component.components);
            }
        }
        (None, Some(version)) if major(version, "SPDX-2.") => {
            for package in document.packages {
                inventory.record(spdx_item(&package))?;
            }
        }
        _ => return Err(ParseError::Syntax),
    }
    if inventory.items.is_empty() {
        return Err(ParseError::UnsupportedSbom);
    }
    Ok(())
}

fn major(version: &str, prefix: &str) -> bool {
    version.strip_prefix(prefix).is_some_and(|minor| {
        (1..=2).contains(&minor.len()) && minor.bytes().all(|byte| byte.is_ascii_digit())
    })
}

// Bound allocations before deserializing nested component and reference lists.
// The JSON parser still validates the full document, including ignored fields.
fn check_complexity(text: &str) -> Result<(), ParseError> {
    let mut quoted = false;
    let mut escaped = false;
    let mut nesting = 0_usize;
    let mut containers = 0;
    for byte in text.bytes() {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'{' | b'[' => {
                nesting += 1;
                containers += 1;
                if nesting > MAX_NESTING || containers > MAX_CONTAINERS {
                    return Err(ParseError::SbomComplexity);
                }
            }
            b'}' | b']' => nesting = nesting.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

fn spdx_item(package: &SpdxPackage) -> Option<ParsedItem> {
    let mut purls = package.external_refs.iter().filter_map(|reference| {
        (matches!(
            reference.reference_category.as_str(),
            "PACKAGE-MANAGER" | "PACKAGE_MANAGER"
        ) && reference.reference_type == "purl")
            .then_some(reference.reference_locator.as_str())
    });
    let purl = purls.next()?;
    if purls.any(|other| other != purl) {
        return None;
    }
    package_item(purl, package.version_info.as_deref())
}

fn package_item(purl: &str, reported_version: Option<&str>) -> Option<ParsedItem> {
    // Qualified identities can refer to other registries or to part of a package.
    if purl.len() > MAX_PURL_BYTES || purl.contains(['?', '#']) {
        return None;
    }
    let (kind, identity) = purl.strip_prefix("pkg:")?.split_once('/')?;
    let (path, version) = identity.rsplit_once('@')?;
    let version = percent_decode_str(version).decode_utf8().ok()?;
    if !(1..=128).contains(&version.len())
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._+!".contains(&byte))
        || reported_version.is_some_and(|reported| reported != version)
    {
        return None;
    }
    let parts = path
        .split('/')
        .map(|part| {
            let part = percent_decode_str(part).decode_utf8().ok()?;
            (!part.is_empty() && !part.contains('/')).then_some(part)
        })
        .collect::<Option<Vec<_>>>()?;
    let name = parts.join("/");
    if name.len() > 255 {
        return None;
    }
    let ecosystem = match kind {
        "npm" => {
            npm_name(&name)?;
            "npm"
        }
        "pypi" if parts.len() == 1 && valid_simple_name(&name, b"-_.") => "pypi",
        "cargo" if parts.len() == 1 && valid_simple_name(&name, b"-_") => "crates.io",
        "golang" if valid_go_path(&name) => "go",
        _ => return None,
    };
    let name = checked_package_identity(ecosystem, &name, &version)?;
    let version = version.into_owned();
    Some(ParsedItem {
        kind: "package".into(),
        ecosystem: ecosystem.into(),
        package_key: Some(name.clone()),
        product_id: None,
        item_key: name.clone(),
        raw_name: name,
        version_spec: version.clone(),
        version_resolved: Some(version),
        resolution: "locked".into(),
        scope: "runtime".into(),
    })
}

fn valid_simple_name(name: &str, punctuation: &[u8]) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || punctuation.contains(&byte))
}

fn valid_go_path(path: &str) -> bool {
    path.split_once('/').is_some_and(|(domain, module)| {
        domain.contains('.')
            && domain.split('.').all(|label| {
                valid_simple_name(label, b"-")
                    && !label.bytes().any(|byte| byte.is_ascii_uppercase())
            })
            && module
                .split('/')
                .all(|part| valid_simple_name(part, b"-._~"))
    })
}

#[cfg(test)]
mod tests {
    use super::super::{ImportKind, parse};
    use super::{MAX_CONTAINERS, MAX_NESTING, ParseError, check_complexity, package_item};

    #[test]
    fn cyclonedx_imports_nested_exact_packages_and_ignores_metadata() {
        let input = br#"{
          "bomFormat":"CycloneDX", "specVersion":"1.6",
          "metadata":{"component":{"name":"ignored name","purl":"pkg:cargo/fixture_app@1.0.0"}},
          "components":[
            {"name":"discarded-component-label","version":"1.2.3","purl":"pkg:npm/%40fixture/ui@1.2.3",
             "description":"synthetic-secret",
             "components":[{"purl":"pkg:golang/github.com/example/Fixture/v2@v2.3.4%2Bincompatible"}]},
            {"purl":"pkg:npm/%40fixture/ui@1.2.3"},
            {"purl":"pkg:pypi/Fixture__Library@2%211.0rc2%2Bvendor.5"},
            {"name":"curl","version":"1.0","purl":"pkg:deb/debian/curl@1.0?distro=bookworm"},
            {"name":"invented","version":"2.0.0"}
          ]
        }"#;
        let result = parse(ImportKind::Sbom, input).unwrap();
        assert_eq!(result.warnings, 2);
        let identities = result
            .items
            .iter()
            .map(|item| {
                assert_eq!(item.kind, "package");
                assert_eq!(item.resolution, "locked");
                assert_eq!(
                    item.version_resolved.as_deref(),
                    Some(item.version_spec.as_str())
                );
                (
                    item.ecosystem.as_str(),
                    item.raw_name.as_str(),
                    item.version_spec.as_str(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            identities,
            [
                ("crates.io", "fixture_app", "1.0.0"),
                ("go", "github.com/example/Fixture/v2", "v2.3.4+incompatible"),
                ("npm", "@fixture/ui", "1.2.3"),
                ("pypi", "fixture-library", "2!1.0rc2+vendor.5"),
            ]
        );
        let stored = serde_json::to_string(&result.items).unwrap();
        for discarded in [
            "synthetic-secret",
            "discarded-component-label",
            "bookworm",
            "invented",
        ] {
            assert!(!stored.contains(discarded));
        }
    }

    #[test]
    fn spdx_imports_package_manager_purls_and_skips_conflicting_ids() {
        let input = br#"{
          "spdxVersion":"SPDX-2.3",
          "packages":[
            {"name":"wrong display name","versionInfo":"3.2.1","externalRefs":[
              {"referenceCategory":"SECURITY","referenceType":"cpe23Type","referenceLocator":"cpe:2.3:a:supplier:fixture:3.2.1"},
              {"referenceCategory":"PACKAGE-MANAGER","referenceType":"purl","referenceLocator":"pkg:cargo/fixture@3.2.1"}
            ]},
            {"externalRefs":[
              {"referenceCategory":"PACKAGE_MANAGER","referenceType":"purl","referenceLocator":"pkg:npm/fixture@1.0.0"},
              {"referenceCategory":"PACKAGE_MANAGER","referenceType":"purl","referenceLocator":"pkg:npm/fixture@2.0.0"}
            ]},
            {"versionInfo":"1.0.0","externalRefs":[
              {"referenceCategory":"PACKAGE-MANAGER","referenceType":"purl","referenceLocator":"pkg:npm/fixture@2.0.0"}
            ]}
          ]
        }"#;
        let result = parse(ImportKind::Sbom, input).unwrap();
        assert_eq!(result.warnings, 2);
        assert_eq!(result.items.len(), 1);
        assert_eq!(result.items[0].ecosystem, "crates.io");
        assert_eq!(result.items[0].package_key.as_deref(), Some("fixture"));
    }

    #[test]
    fn does_not_infer_or_rewrite_ambiguous_package_identity() {
        for purl in [
            "pkg:npm/fixture",
            "pkg:npm/fixture@^1.2.3",
            "pkg:npm/%40fixture%2Fui@1.2.3",
            "pkg:npm/%40fixture/ui@1.2.3#file",
            "pkg:npm/fixture@1.2.3?repository_url=https%3A%2F%2Fprivate.example",
            "pkg:npm/fixture@1.2.3%0A",
            "pkg:pypi/fixture%XX@2.0",
            "pkg:pypi/fixture@2.0%20",
            "pkg:golang/github.com/Fixture@234fd47e07d1004f0aed9c",
            "pkg:golang/local/mod@v1.2.3",
            "pkg:golang/github.com/fixture//mod@v1.2.3",
            "pkg:cargo/custom/fixture@1.2.3",
            "pkg:deb/debian/fixture@1.2.3",
            "pkg:oci/fixture@sha256:0123",
        ] {
            assert!(package_item(purl, None).is_none(), "{purl}");
        }
        assert_eq!(
            package_item("pkg:npm/LegacyCase@1.0.0", None)
                .unwrap()
                .item_key,
            "LegacyCase"
        );
    }

    #[test]
    fn bounds_the_tree_and_requires_a_supported_package() {
        let too_nested = "[".repeat(MAX_NESTING + 1);
        assert_eq!(
            check_complexity(&too_nested),
            Err(ParseError::SbomComplexity)
        );
        let too_many = format!("[{}{{}}]", "{},".repeat(MAX_CONTAINERS));
        assert_eq!(check_complexity(&too_many), Err(ParseError::SbomComplexity));
        assert!(
            check_complexity(&format!(r#"{{"text":"{}"}}"#, "[".repeat(MAX_NESTING + 1))).is_ok()
        );
        assert_eq!(
            parse(
                ImportKind::Sbom,
                br#"{"bomFormat":"CycloneDX","specVersion":"1.6","components":[]}"#
            )
            .err(),
            Some(ParseError::UnsupportedSbom)
        );
        for unsupported in [
            br#"{"bomFormat":"CycloneDX","specVersion":"2.0"}"#.as_slice(),
            br#"{"spdxVersion":"SPDX-3.0"}"#,
            br#"{"bomFormat":"CycloneDX","specVersion":"1.6","spdxVersion":"SPDX-2.3"}"#,
            br#"["CycloneDX","1.6",null,null,[],[]]"#,
        ] {
            assert_eq!(
                parse(ImportKind::Sbom, unsupported).err(),
                Some(ParseError::Syntax)
            );
        }
        assert!(ImportKind::Sbom.accepts_filename("packages.SPDX.JSON"));
        assert!(!ImportKind::Sbom.accepts_filename("bom.xml"));
    }
}

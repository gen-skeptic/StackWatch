//! Recognize upstream release series in versions reported by the device importer.

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Release<'a> {
    pub(super) product: &'static str,
    pub(super) version: &'a str,
}

pub(super) fn identify<'a>(scope: &str, name: &str, observed: &'a str) -> Option<Release<'a>> {
    let observed = observed.trim();
    let (product, version) = match (scope, name.to_ascii_lowercase().as_str()) {
        ("kernel", "kernel") => ("linux", arch_kernel(observed)?),
        ("software", "firefox" | "mozilla firefox") => {
            ("firefox", without_prefix(observed, "Mozilla Firefox "))
        }
        ("software", "flux" | "flux cli") => (
            "flux",
            without_prefix(without_prefix(observed, "flux version "), "v"),
        ),
        ("software", "git") => ("git", without_prefix(observed, "git version ")),
        ("software", "go" | "golang") => ("go", go_release(observed)?),
        ("software", "node.js" | "nodejs") => ("nodejs", without_prefix(observed, "v")),
        ("software", "openssl") => ("openssl", openssl_release(observed)?),
        ("software", "podman") => ("podman", without_prefix(observed, "podman version ")),
        _ => return None,
    };
    numeric_version(version).then_some(Release { product, version })
}

fn without_prefix<'a>(value: &'a str, prefix: &str) -> &'a str {
    value.strip_prefix(prefix).unwrap_or(value)
}

fn numeric_part(value: &str) -> bool {
    (1..=8).contains(&value.len())
        && (value.len() == 1 || !value.starts_with('0'))
        && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn numeric_version(version: &str) -> bool {
    let mut components = version.split('.');
    let count = components.clone().count();
    (2..=3).contains(&count) && components.all(numeric_part)
}

fn arch_kernel(observed: &str) -> Option<&str> {
    let (version, suffix) = observed.split_once("-arch")?;
    let (build, release) = suffix.split_once('-')?;
    [build, release]
        .into_iter()
        .all(numeric_part)
        .then_some(version)
}

fn go_release(observed: &str) -> Option<&str> {
    let Some(command) = observed.strip_prefix("go version go") else {
        return Some(without_prefix(observed, "go"));
    };
    let (version, platform) = command.split_once(' ')?;
    let (os, arch) = platform.split_once('/')?;
    if ![os, arch].iter().all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    }) {
        return None;
    }
    // The reported toolchain's experiment changes the build, not its release series.
    Some(version.strip_suffix("-X:nodwarf5").unwrap_or(version))
}

fn openssl_release(observed: &str) -> Option<&str> {
    let Some(command) = observed.strip_prefix("OpenSSL ") else {
        return Some(observed);
    };
    let Some((version, details)) = command.split_once(' ') else {
        return Some(command);
    };
    let (date, library) = details
        .split_once(" (Library: OpenSSL ")
        .map_or((details, None), |(date, library)| (date, Some(library)));
    if !release_date(date) {
        return None;
    }
    if let Some(library) = library {
        let (library_version, library_date) = library.strip_suffix(')')?.split_once(' ')?;
        if library_version != version || !release_date(library_date) {
            return None;
        }
    }
    Some(version)
}

fn release_date(value: &str) -> bool {
    let mut parts = value.split_ascii_whitespace();
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some(day), Some(month), Some(year), None)
            if (1..=2).contains(&day.len())
                && day.parse::<u8>().is_ok_and(|day| (1..=31).contains(&day))
                && matches!(month, "Jan" | "Feb" | "Mar" | "Apr" | "May" | "Jun" | "Jul" | "Aug" | "Sep" | "Oct" | "Nov" | "Dec")
                && year.len() == 4 && year.bytes().all(|byte| byte.is_ascii_digit())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_the_reported_device_versions() {
        for (scope, name, observed, product, version) in [
            (
                "software",
                "Firefox",
                "Mozilla Firefox 160.0.1",
                "firefox",
                "160.0.1",
            ),
            (
                "software",
                "Flux CLI",
                "flux version 2.9.4",
                "flux",
                "2.9.4",
            ),
            ("software", "Git", "git version 2.56.1", "git", "2.56.1"),
            (
                "software",
                "Go",
                "go version go1.27.4-X:nodwarf5 linux/amd64",
                "go",
                "1.27.4",
            ),
            ("kernel", "Kernel", "7.3.5-arch1-1", "linux", "7.3.5"),
            ("software", "Node.js", "v26.13.1", "nodejs", "26.13.1"),
            (
                "software",
                "OpenSSL",
                "OpenSSL 4.1.0 23 Oct 2026 (Library: OpenSSL 4.1.0 23 Oct 2026)",
                "openssl",
                "4.1.0",
            ),
            (
                "software",
                "Podman",
                "podman version 6.2.0",
                "podman",
                "6.2.0",
            ),
        ] {
            assert_eq!(
                identify(scope, name, observed),
                Some(Release { product, version })
            );
        }
    }

    #[test]
    fn preserves_ambiguity_instead_of_guessing_a_release() {
        for (scope, name, observed) in [
            ("os", "Arch Linux", "Version unreported"),
            ("software", "Chromium", "Chromium 158.0.8127.36 Arch Linux"),
            ("software", "GitHub CLI", "gh version 2.105.0 (2026-11-18)"),
            ("software", "Herdr", "herdr 0.9.5"),
            ("kernel", "Kernel", "23.2.0"),
            ("kernel", "Kernel", "7.3.5-rc1-arch1-1"),
            ("kernel", "Kernel", "7.3.5-arch1-1-debug"),
            ("software", "Kernel", "7.3.5-arch1-1"),
            ("software", "Firefox", "Mozilla Firefox 160.0esr"),
            ("software", "Firefox Developer Edition", "160.0.1"),
            ("software", "Git", "git version 2.56.1.rc0"),
            ("software", "Git", "git version 2.056.1"),
            ("software", "Go", "go version go1.27rc1 linux/amd64"),
            ("software", "Go", "go version go1.27.4-X:nodwarf5"),
            ("software", "Node.js", "v26.13.1-preview"),
            ("software", "OpenSSL", "OpenSSL 4.1.0 alpha 23 Oct 2026"),
            (
                "software",
                "OpenSSL",
                "OpenSSL 4.1.0 23 Oct 2026 (Library: OpenSSL 3.6.0 1 Aug 2025)",
            ),
            ("software", "OpenSSL", "LibreSSL 4.1.0"),
        ] {
            assert_eq!(
                identify(scope, name, observed),
                None,
                "{scope} {name} {observed}"
            );
        }
    }
}

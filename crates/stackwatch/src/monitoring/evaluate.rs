//! Evaluate OSV's explicit versions and ordering events without remote lookups.

use std::cmp::Ordering;

use super::Ecosystem;
use super::feeds::{Conditions, Event, Range};

pub(super) fn docker_cycle(product: &str, repository: &str, tag: &str) -> Option<&'static str> {
    include_str!("eol-overrides.csv").lines().find_map(|line| {
        let mut fields = line.split(',');
        if fields.next()? == product && fields.next()? == repository && fields.next()? == tag {
            fields.next()
        } else {
            None
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Evaluation {
    Affected,
    NotAffected,
    CannotEvaluate,
}

pub(super) enum Version {
    Semantic(semver::Version),
    Pep440(pep440_rs::Version),
}

impl Version {
    pub(super) fn parse(ecosystem: Ecosystem, version: &str) -> Option<Self> {
        match ecosystem {
            Ecosystem::Pypi => version.parse().ok().map(Self::Pep440),
            Ecosystem::Go => version.strip_prefix('v')?.parse().ok().map(Self::Semantic),
            Ecosystem::Npm | Ecosystem::Crates => version.parse().ok().map(Self::Semantic),
        }
    }

    fn boundary(ecosystem: Ecosystem, version: &str) -> Option<Self> {
        if ecosystem == Ecosystem::Go {
            return version
                .strip_prefix('v')
                .unwrap_or(version)
                .parse()
                .ok()
                .map(Self::Semantic);
        }
        Self::parse(ecosystem, version)
    }

    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Semantic(left), Self::Semantic(right)) => left.cmp_precedence(right),
            (Self::Pep440(left), Self::Pep440(right)) => left.cmp(right),
            _ => unreachable!("an ecosystem uses one version ordering"),
        }
    }
}

pub(super) fn evaluate(
    ecosystem: Ecosystem,
    exact_version: &str,
    conditions: &[Conditions],
    malware: bool,
) -> Evaluation {
    let Some(version) = Version::parse(ecosystem, exact_version) else {
        return Evaluation::CannotEvaluate;
    };
    let mut undecidable = false;
    for condition in conditions {
        if condition.versions.is_empty() && condition.ranges.is_empty() {
            if malware {
                return Evaluation::Affected;
            }
            undecidable = true;
            continue;
        }
        for listed in &condition.versions {
            let equivalent = Version::boundary(ecosystem, listed)
                .is_some_and(|candidate| candidate.cmp(&version).is_eq());
            if listed == exact_version || equivalent {
                return Evaluation::Affected;
            }
        }
        for range in &condition.ranges {
            match in_range(ecosystem, &version, range) {
                Some(true) => return Evaluation::Affected,
                Some(false) => {}
                None => undecidable = true,
            }
        }
    }
    if undecidable || conditions.is_empty() {
        Evaluation::CannotEvaluate
    } else {
        Evaluation::NotAffected
    }
}

#[derive(Debug, Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Boundary {
    Introduced,
    Fixed,
    LastAffected,
    Limit,
}

fn event_parts(event: &Event) -> Option<(Boundary, &str)> {
    let values = [
        (Boundary::Introduced, event.introduced.as_deref()),
        (Boundary::Fixed, event.fixed.as_deref()),
        (Boundary::LastAffected, event.last_affected.as_deref()),
        (Boundary::Limit, event.limit.as_deref()),
    ];
    let mut given = values
        .into_iter()
        .filter_map(|(kind, value)| Some((kind, value?)));
    let event = given.next()?;
    given.next().is_none().then_some(event)
}

fn in_range(ecosystem: Ecosystem, version: &Version, range: &Range) -> Option<bool> {
    match range.kind.as_str() {
        "SEMVER" if ecosystem != Ecosystem::Pypi => {}
        "ECOSYSTEM" => {}
        _ => return None,
    }

    let mut events = Vec::new();
    let mut has_limit = false;
    let mut within_limit = false;
    let mut fixed = false;
    let mut last_affected = false;
    for event in &range.events {
        let (kind, text) = event_parts(event)?;
        if kind == Boundary::Limit {
            has_limit = true;
            within_limit |=
                text == "*" || version.cmp(&Version::boundary(ecosystem, text)?).is_lt();
            continue;
        }
        fixed |= kind == Boundary::Fixed;
        last_affected |= kind == Boundary::LastAffected;
        let boundary = if kind == Boundary::Introduced && text == "0" {
            None
        } else {
            Some(Version::boundary(ecosystem, text)?)
        };
        events.push((boundary, kind));
    }
    if fixed && last_affected {
        return None;
    }
    events.sort_by(|(left, left_kind), (right, right_kind)| {
        let ordering = match (left, right) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(left), Some(right)) => left.cmp(right),
        };
        ordering.then(left_kind.cmp(right_kind))
    });
    if events.first()?.1 != Boundary::Introduced {
        return None;
    }
    if has_limit && !within_limit {
        return Some(false);
    }
    let mut affected = false;
    for (boundary, kind) in events {
        let ordering = boundary
            .as_ref()
            .map_or(Ordering::Greater, |boundary| version.cmp(boundary));
        match kind {
            Boundary::Introduced if ordering.is_ge() => affected = true,
            Boundary::Fixed if ordering.is_ge() => affected = false,
            Boundary::LastAffected if ordering.is_gt() => affected = false,
            _ => {}
        }
    }
    Some(affected)
}

/// Longest exact or dotted cycle prefix. A prerelease suffix is not a match.
pub(super) fn cycle_matches(version: &str, cycle: &str) -> bool {
    version == cycle
        || version
            .strip_prefix(cycle)
            .is_some_and(|rest| rest.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_cycle_overrides_match_only_the_reviewed_image_and_tag() {
        assert_eq!(
            docker_cycle("ubuntu", "docker.io/library/ubuntu", "noble"),
            Some("24.04")
        );
        assert_eq!(
            docker_cycle("ubuntu", "example.test/library/ubuntu", "noble"),
            None
        );
        assert_eq!(
            docker_cycle("ubuntu", "docker.io/library/ubuntu", "latest"),
            None
        );
    }

    fn terms(json: &str) -> Vec<Conditions> {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn boundaries_follow_the_ecosystem_and_keep_unknowns_distinct() {
        let range = terms(
            r#"[{"ranges":[{"type":"SEMVER","events":[{"fixed":"2.0.0"},{"introduced":"0"}]}]}]"#,
        );
        assert_eq!(
            evaluate(Ecosystem::Npm, "1.9.0", &range, false),
            Evaluation::Affected
        );
        assert_eq!(
            evaluate(Ecosystem::Npm, "2.0.0", &range, false),
            Evaluation::NotAffected
        );
        assert_eq!(
            evaluate(Ecosystem::Npm, "^1.1.0", &range, false),
            Evaluation::CannotEvaluate
        );

        let range = terms(
            r#"[{"ranges":[{"type":"ECOSYSTEM","events":[{"introduced":"1!1.0a1"},{"last_affected":"1!1.0"}]}]}]"#,
        );
        assert_eq!(
            evaluate(Ecosystem::Pypi, "1!1.0", &range, false),
            Evaluation::Affected
        );
        assert_eq!(
            evaluate(Ecosystem::Pypi, "1!1.0.post1", &range, false),
            Evaluation::NotAffected
        );
        assert_eq!(
            evaluate(Ecosystem::Pypi, "2.0", &range, false),
            Evaluation::NotAffected
        );

        let range = terms(
            r#"[{"ranges":[{"type":"SEMVER","events":[{"introduced":"1.2.0"},{"limit":"1.3.0"}]}]}]"#,
        );
        assert_eq!(
            evaluate(
                Ecosystem::Go,
                "v1.2.3-0.20251201000000-abcdef123456+incompatible",
                &range,
                false
            ),
            Evaluation::Affected
        );
        assert_eq!(
            evaluate(Ecosystem::Go, "v1.3.0+incompatible", &range, false),
            Evaluation::NotAffected
        );
    }

    #[test]
    fn git_ranges_malformed_events_and_package_level_malware_are_conservative() {
        let unknown = terms(r#"[{"ranges":[{"type":"GIT","events":[{"introduced":"0"}]}]}]"#);
        assert_eq!(
            evaluate(Ecosystem::Crates, "1.0.0", &unknown, false),
            Evaluation::CannotEvaluate
        );
        let explicit = terms(
            r#"[{"versions":["1.0.0"],"ranges":[{"type":"GIT","events":[{"introduced":"0"}]}]}]"#,
        );
        assert_eq!(
            evaluate(Ecosystem::Crates, "1.0.0", &explicit, false),
            Evaluation::Affected
        );
        let bad = terms(
            r#"[{"ranges":[{"type":"SEMVER","events":[{"introduced":"0","fixed":"2.0.0"}]}]}]"#,
        );
        assert_eq!(
            evaluate(Ecosystem::Crates, "1.0.0", &bad, false),
            Evaluation::CannotEvaluate
        );
        let package = terms("[{}]");
        assert_eq!(
            evaluate(Ecosystem::Npm, "1.0.0", &package, true),
            Evaluation::Affected
        );
        assert_eq!(
            evaluate(Ecosystem::Npm, "1.0.0", &package, false),
            Evaluation::CannotEvaluate
        );
    }

    #[test]
    fn release_cycles_never_guess_a_partial_number() {
        assert!(cycle_matches("15.2.1", "15"));
        assert!(cycle_matches("15.2.1", "15.2"));
        assert!(cycle_matches("2026", "2026"));
        assert!(!cycle_matches("150.2", "15"));
        assert!(!cycle_matches("15-beta", "15"));
    }
}

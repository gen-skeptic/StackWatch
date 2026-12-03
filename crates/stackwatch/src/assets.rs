//! Static assets, compiled into the binary so the container needs no files
//! on disk. Served under `/assets/`. Everything is first-party: the strict CSP
//! (SW-011) allows `'self'` for style and font only.

use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

struct Asset {
    path: &'static str,
    content_type: &'static str,
    cache_control: &'static str,
    body: &'static [u8],
}

const REVALIDATE: &str = "public, max-age=3600";
const FONT_CACHE: &str = "public, max-age=31536000, immutable";

macro_rules! asset {
    ($path:literal, $ct:literal, $cache:expr) => {
        Asset {
            path: $path,
            content_type: $ct,
            cache_control: $cache,
            body: include_bytes!(concat!("../assets/", $path)),
        }
    };
}

static ASSETS: &[Asset] = &[
    asset!("stackwatch.css", "text/css; charset=utf-8", REVALIDATE),
    asset!(
        "THIRD-PARTY-NOTICES.txt",
        "text/plain; charset=utf-8",
        REVALIDATE
    ),
    asset!(
        "fonts/manrope-latin-wght-normal.woff2",
        "font/woff2",
        FONT_CACHE
    ),
    asset!(
        "fonts/manrope-latin-ext-wght-normal.woff2",
        "font/woff2",
        FONT_CACHE
    ),
    asset!(
        "fonts/jetbrains-mono-latin-wght-normal.woff2",
        "font/woff2",
        FONT_CACHE
    ),
    asset!(
        "fonts/jetbrains-mono-latin-ext-wght-normal.woff2",
        "font/woff2",
        FONT_CACHE
    ),
    asset!(
        "fonts/OFL-manrope.txt",
        "text/plain; charset=utf-8",
        REVALIDATE
    ),
    asset!(
        "fonts/OFL-jetbrains-mono.txt",
        "text/plain; charset=utf-8",
        REVALIDATE
    ),
];

/// `GET /assets/{*path}`.
pub async fn serve_asset(Path(path): Path<String>) -> Response {
    match ASSETS.iter().find(|a| a.path == path) {
        Some(a) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(a.content_type),
                ),
                (
                    header::CACHE_CONTROL,
                    HeaderValue::from_static(a.cache_control),
                ),
            ],
            a.body,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
pub(crate) fn css() -> &'static str {
    std::str::from_utf8(ASSETS[0].body).unwrap()
}

#[cfg(test)]
mod tests {
    use super::css;

    /// The hex tokens of the theme block that follows `selector`.
    fn tokens(selector: &str) -> Vec<(String, String)> {
        let start = css().find(selector).expect("theme block") + selector.len();
        let block = &css()[start..];
        let block = &block[..block.find('}').unwrap()];
        block
            .split(';')
            .filter_map(|decl| {
                let decl = decl.rsplit("*/").next()?;
                let (name, value) = decl.split_once(':')?;
                let value = value.split("/*").next()?.trim();
                (value.starts_with('#') || value.starts_with("var("))
                    .then(|| (name.trim().to_owned(), value.to_owned()))
            })
            .collect()
    }

    fn channel(c: u8) -> f64 {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(hex: &str) -> f64 {
        let n = u32::from_str_radix(&hex[1..], 16).unwrap();
        0.2126 * channel((n >> 16) as u8)
            + 0.7152 * channel((n >> 8) as u8)
            + 0.0722 * channel(n as u8)
    }

    fn ratio(a: &str, b: &str) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn token_pairs_meet_wcag_aa_in_both_themes() {
        for selector in ["[data-theme=\"mocha\"] {", "[data-theme=\"latte\"] {"] {
            let t = tokens(selector);
            let v = |n: &str| {
                let raw = &t
                    .iter()
                    .find(|(k, _)| k == n)
                    .unwrap_or_else(|| panic!("{n}"))
                    .1;
                match raw.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) {
                    Some(other) => t.iter().find(|(k, _)| k == other).unwrap().1.clone(),
                    None => raw.clone(),
                }
            };
            for fg in ["--text", "--muted"] {
                for bg in ["--ink", "--ink-soft", "--surface"] {
                    let r = ratio(&v(fg), &v(bg));
                    assert!(r >= 4.5, "{selector} {fg} on {bg}: {r:.2}");
                }
            }
            for bg in ["--blue", "--danger"] {
                let r = ratio(&v("--on-accent"), &v(bg));
                assert!(r >= 4.5, "{selector} --on-accent on {bg}: {r:.2}");
            }
            let r = ratio(&v("--blue"), &v("--ink"));
            assert!(r >= 3.0, "{selector} focus ring: {r:.2}");
            let r = ratio(&v("--field-border"), &v("--ink-soft"));
            assert!(r >= 3.0, "{selector} field border: {r:.2}");
        }
    }

    #[test]
    fn stylesheet_has_no_remote_references_and_a_visible_focus_ring() {
        let css = css();
        assert!(!css.contains("@import"));
        assert!(!css.contains("http://") && !css.contains("https://"));
        assert!(css.contains(":focus-visible { outline: var(--stroke-focus) solid var(--blue)"));
        assert!(css.contains("prefers-reduced-motion: reduce"));
    }
}

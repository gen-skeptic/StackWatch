//! Static assets, compiled into the binary so the container needs no files
//! on disk. Served under `/static/` with same-origin style and font URLs.

use axum::extract::{Path, rejection::PathRejection};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

pub(crate) const ROUTE: &str = "/static/{*path}";

struct Asset {
    path: &'static str,
    content_type: &'static str,
    body: &'static [u8],
}

const CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

// The suffix is the first 16 hex digits of the file's SHA-256. When changing
// an asset, update its served name and references (including the CSS font URLs).
pub(crate) const STYLESHEET_FILE: &str = "stackwatch-e419e6d13cf00b51.css";

macro_rules! asset {
    ($path:expr, $source:literal, $content_type:literal) => {
        Asset {
            path: $path,
            content_type: $content_type,
            body: include_bytes!(concat!("../assets/", $source)),
        }
    };
}

static ASSETS: &[Asset] = &[
    asset!(STYLESHEET_FILE, "stackwatch.css", "text/css; charset=utf-8"),
    asset!(
        "THIRD-PARTY-NOTICES-af6a488de1494c37.txt",
        "THIRD-PARTY-NOTICES.txt",
        "text/plain; charset=utf-8"
    ),
    asset!(
        "fonts/OFL-jetbrains-mono-bb1c26eb6fe1839e.txt",
        "fonts/OFL-jetbrains-mono.txt",
        "text/plain; charset=utf-8"
    ),
    asset!(
        "fonts/OFL-manrope-d6a309fcfb963d32.txt",
        "fonts/OFL-manrope.txt",
        "text/plain; charset=utf-8"
    ),
    asset!(
        "fonts/jetbrains-mono-latin-ext-wght-normal-79bfdab9ba467e26.woff2",
        "fonts/jetbrains-mono-latin-ext-wght-normal.woff2",
        "font/woff2"
    ),
    asset!(
        "fonts/jetbrains-mono-latin-wght-normal-18be452724bfdc23.woff2",
        "fonts/jetbrains-mono-latin-wght-normal.woff2",
        "font/woff2"
    ),
    asset!(
        "fonts/manrope-latin-ext-wght-normal-3911b66d9f2e005a.woff2",
        "fonts/manrope-latin-ext-wght-normal.woff2",
        "font/woff2"
    ),
    asset!(
        "fonts/manrope-latin-wght-normal-a30ddcd349703aff.woff2",
        "fonts/manrope-latin-wght-normal.woff2",
        "font/woff2"
    ),
];

/// `GET /static/{*path}`.
pub async fn serve_asset(
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, StatusCode> {
    let Path(path) = path.map_err(|_| StatusCode::NOT_FOUND)?;
    let asset = ASSETS
        .iter()
        .find(|asset| asset.path == path)
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static(asset.content_type),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static(CACHE_CONTROL),
            ),
        ],
        asset.body,
    )
        .into_response())
}

#[cfg(test)]
fn css() -> &'static str {
    std::str::from_utf8(ASSETS[0].body).unwrap()
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode, header};

    use super::{ASSETS, CACHE_CONTROL, STYLESHEET_FILE, css};
    use crate::roles::serve;
    use crate::roles::testing::public_state;
    use crate::web::stack::HardenedRouter;
    use crate::web::testing::{Actor, send};

    async fn get_raw(
        router: &HardenedRouter,
        path: &str,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let reply = send(router, Actor::Anonymous, Method::GET, path).await;
        (reply.status, reply.headers, reply.body)
    }

    /// The declarations of the theme block that follows `selector`.
    fn declarations(selector: &str) -> Vec<(&str, &str)> {
        let start = css().find(selector).expect("theme block") + selector.len();
        let block = &css()[start..];
        let block = &block[..block.find('}').unwrap()];
        block
            .split(';')
            .filter_map(|decl| {
                let decl = decl.rsplit("*/").next()?;
                let (name, value) = decl.split_once(':')?;
                Some((name.trim(), value.split("/*").next()?.trim()))
            })
            .collect()
    }

    #[test]
    fn device_light_and_explicit_latte_have_the_same_declarations() {
        let mut device_light =
            declarations("@media (prefers-color-scheme: light) {\n  :root:not([data-theme]) {");
        let mut latte = declarations("[data-theme=\"latte\"] {");
        device_light.sort_unstable();
        latte.sort_unstable();
        assert_eq!(device_light, latte);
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
            let t = declarations(selector);
            let v = |n: &str| {
                let raw = t
                    .iter()
                    .find(|(k, _)| *k == n)
                    .unwrap_or_else(|| panic!("{n}"))
                    .1;
                match raw.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) {
                    Some(other) => t.iter().find(|(k, _)| *k == other).unwrap().1,
                    None => raw,
                }
            };
            for fg in ["--text", "--muted"] {
                for bg in ["--ink", "--ink-soft", "--surface"] {
                    let r = ratio(v(fg), v(bg));
                    assert!(r >= 4.5, "{selector} {fg} on {bg}: {r:.2}");
                }
            }
            for bg in ["--blue", "--danger"] {
                let r = ratio(v("--on-accent"), v(bg));
                assert!(r >= 4.5, "{selector} --on-accent on {bg}: {r:.2}");
            }
            let r = ratio(v("--blue"), v("--ink"));
            assert!(r >= 3.0, "{selector} focus ring: {r:.2}");
            let r = ratio(v("--field-border"), v("--ink-soft"));
            assert!(r >= 3.0, "{selector} field border: {r:.2}");
        }
    }

    #[tokio::test]
    async fn static_assets_have_the_expected_types_and_immutable_cache() {
        let router = serve::app(public_state());
        let (status, headers, body) = get_raw(&router, &format!("/static/{STYLESHEET_FILE}")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_TYPE], "text/css; charset=utf-8");
        assert_eq!(headers[header::CACHE_CONTROL], CACHE_CONTROL);
        assert_eq!(body, css().as_bytes());

        let mut count = 0;
        for part in css().split("url(").skip(1) {
            let path = part.split(')').next().unwrap();
            assert!(path.starts_with("fonts/") && !path.contains("//"), "{path}");
            let (status, headers, body) = get_raw(&router, &format!("/static/{path}")).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert_eq!(headers[header::CONTENT_TYPE], "font/woff2");
            assert_eq!(headers[header::CACHE_CONTROL], CACHE_CONTROL);
            assert!(body.starts_with(b"wOF2"), "{path} is not woff2");
            count += 1;
        }
        assert_eq!(count, 4);

        for asset in ASSETS.iter().filter(|asset| asset.path.ends_with(".txt")) {
            let (status, headers, body) =
                get_raw(&router, &format!("/static/{}", asset.path)).await;
            assert_eq!(status, StatusCode::OK, "{}", asset.path);
            assert_eq!(headers[header::CONTENT_TYPE], "text/plain; charset=utf-8");
            assert_eq!(headers[header::CACHE_CONTROL], CACHE_CONTROL);
            assert!(String::from_utf8(body).unwrap().contains("Authors"));
        }
    }

    #[test]
    fn licence_references_use_the_served_asset_names() {
        let notices = ASSETS
            .iter()
            .find(|asset| asset.path.starts_with("THIRD-PARTY-NOTICES-"))
            .unwrap();
        assert!(css().contains(&format!("/static/{}", notices.path)));

        let body = std::str::from_utf8(notices.body).unwrap();
        for licence in ASSETS
            .iter()
            .filter(|asset| asset.path.starts_with("fonts/OFL-"))
        {
            assert!(body.contains(&format!("/static/{}", licence.path)));
        }
    }

    #[tokio::test]
    async fn missing_assets_match_the_public_not_found_response() {
        let router = serve::app(public_state());
        let unknown = get_raw(&router, "/unmatched").await;
        assert_eq!(unknown.0, StatusCode::NOT_FOUND);
        assert_eq!(unknown.1[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(unknown.1[header::CACHE_CONTROL], "no-store");
        let html = std::str::from_utf8(&unknown.2).unwrap();
        assert!(html.contains(r#"<meta name="robots" content="noindex">"#));
        assert!(html.contains(r#"<nav class="site-nav" aria-label="Main">"#));
        assert!(html.contains("Page not found"));
        for path in [
            "/static/",
            "/static/nope.css",
            "/static/stackwatch.css",
            "/static/../Cargo.toml",
        ] {
            assert_eq!(get_raw(&router, path).await, unknown, "{path}");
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

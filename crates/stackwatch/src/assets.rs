//! Static assets, compiled into the binary so the container needs no files
//! on disk. Served under `/static/` with same-origin style and font URLs.

use axum::extract::{Path, rejection::PathRejection};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

pub(crate) const ROUTE: &str = "/static/{*path}";

struct Asset {
    path: &'static str,
    content_type: &'static str,
    body: &'static [u8],
    /// The same bytes, compressed by build.rs. Only text large enough to gain.
    gzip: Option<&'static [u8]>,
}

const CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

// The suffix is the first 16 hex digits of the served bytes' SHA-256.
// build.rs names the stylesheet and experience script. Update the served names and
// references of the checked-in assets (fonts and notices) if they change.
pub(crate) const STYLESHEET_FILE: &str = env!("STACKWATCH_STYLESHEET_FILE");
pub(crate) const EXPERIENCE_SCRIPT_FILE: &str = env!("STACKWATCH_EXPERIENCE_FILE");
pub(crate) const LOGOUT_SCRIPT_FILE: &str = "logout-33a2bb94451d6985.js";
pub(crate) const INSTALL_SCRIPT_FILE: &str = "install-aaca24d3c871d06a.js";
pub(crate) const CHAT_SCRIPT_FILE: &str = "agent-chat-380ed60c7103a4c6.js";
pub(crate) const ICON_SVG_FILE: &str = "stackwatch-icon-025e39a377723d2d.svg";
pub(crate) const LOGO_DARK_FILE: &str = "stackwatch-logo-c6631092d83bb21f.png";
pub(crate) const LOGO_LIGHT_FILE: &str = "stackwatch-logo-light-8f322a544605c334.png";
pub(crate) const ICON_32_FILE: &str = "stackwatch-icon-32-deb42766e908cc40.png";
pub(crate) const ICON_180_FILE: &str = "stackwatch-icon-180-596717030134793f.png";
// These three are also named in assets/manifest.webmanifest; a test keeps them in step.
pub(crate) const ICON_192_FILE: &str = "stackwatch-icon-192-d8de939e0132c0aa.png";
pub(crate) const ICON_512_FILE: &str = "stackwatch-icon-512-0d84d18e969b78f4.png";
pub(crate) const ICON_MASKABLE_FILE: &str = "stackwatch-icon-maskable-512-0c520abba179fe23.png";

macro_rules! asset {
    ($path:expr, $source:literal, $content_type:literal) => {
        Asset {
            path: $path,
            content_type: $content_type,
            body: include_bytes!(concat!("../assets/", $source)),
            gzip: None,
        }
    };
    ($path:expr, $source:literal, $content_type:literal, gzip) => {
        Asset {
            gzip: Some(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/",
                $source,
                ".gz"
            ))),
            ..asset!($path, $source, $content_type)
        }
    };
}

static ASSETS: &[Asset] = &[
    Asset {
        path: STYLESHEET_FILE,
        content_type: "text/css; charset=utf-8",
        body: include_bytes!(concat!(env!("OUT_DIR"), "/stackwatch.css")),
        gzip: Some(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/stackwatch.css.gz"
        ))),
    },
    asset!(
        EXPERIENCE_SCRIPT_FILE,
        "experience.js",
        "text/javascript; charset=utf-8",
        gzip
    ),
    asset!(
        LOGOUT_SCRIPT_FILE,
        "logout.js",
        "text/javascript; charset=utf-8"
    ),
    asset!(
        INSTALL_SCRIPT_FILE,
        "install.js",
        "text/javascript; charset=utf-8"
    ),
    asset!(
        CHAT_SCRIPT_FILE,
        "agent-chat.js",
        "text/javascript; charset=utf-8",
        gzip
    ),
    asset!(ICON_SVG_FILE, "stackwatch-icon.svg", "image/svg+xml"),
    asset!(LOGO_DARK_FILE, "stackwatch-logo.png", "image/png"),
    asset!(LOGO_LIGHT_FILE, "stackwatch-logo-light.png", "image/png"),
    asset!(ICON_32_FILE, "stackwatch-icon-32.png", "image/png"),
    asset!(ICON_180_FILE, "stackwatch-icon-180.png", "image/png"),
    asset!(ICON_192_FILE, "stackwatch-icon-192.png", "image/png"),
    asset!(ICON_512_FILE, "stackwatch-icon-512.png", "image/png"),
    asset!(
        ICON_MASKABLE_FILE,
        "stackwatch-icon-maskable-512.png",
        "image/png"
    ),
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

/// The assets the service worker precaches: the stylesheet and fonts, plus the
/// favicon and touch icon so the offline page keeps its icon.
pub(crate) fn offline_style_paths() -> impl Iterator<Item = String> {
    ASSETS.iter().filter_map(|asset| match asset.content_type {
        "text/css; charset=utf-8" | "font/woff2" => Some(format!("/static/{}", asset.path)),
        _ if [ICON_SVG_FILE, ICON_32_FILE, ICON_180_FILE].contains(&asset.path) => {
            Some(format!("/static/{}", asset.path))
        }
        _ => None,
    })
}

/// `GET /favicon.ico`: the 32 px PNG, for browsers that ask for it by default.
/// The URL is not content-hashed, so it is cached for a day, not for a year.
pub async fn favicon() -> Response {
    let icon = ASSETS
        .iter()
        .find(|asset| asset.path == ICON_32_FILE)
        .expect("the 32 px icon is embedded");
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/png")),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400"),
            ),
        ],
        icon.body,
    )
        .into_response()
}

/// Whether the client lists gzip in `Accept-Encoding` without refusing it (`q=0`).
fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|coding| {
            let mut parts = coding.split(';').map(str::trim);
            parts
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("gzip"))
                && !parts.any(|parameter| {
                    parameter.split_once('=').is_some_and(|(name, weight)| {
                        name.trim().eq_ignore_ascii_case("q")
                            && weight.trim().parse::<f32>().is_ok_and(|q| q <= 0.0)
                    })
                })
        })
}

/// `GET /static/{*path}`.
///
/// Only these fixed public files are compressed. Pages are not, because they carry
/// CSRF tokens beside user-supplied text, which compressed sizes could leak.
pub async fn serve_asset(
    path: Result<Path<String>, PathRejection>,
    request_headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let Path(path) = path.map_err(|_| StatusCode::NOT_FOUND)?;
    let asset = ASSETS
        .iter()
        .find(|asset| asset.path == path)
        .ok_or(StatusCode::NOT_FOUND)?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(asset.content_type),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL),
    );
    let mut body = asset.body;
    if let Some(gzip) = asset.gzip {
        headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        if accepts_gzip(&request_headers) {
            headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            body = gzip;
        }
    }
    Ok((headers, body).into_response())
}

#[cfg(test)]
fn css() -> &'static str {
    std::str::from_utf8(ASSETS[0].body).unwrap()
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode, header};

    use super::{ASSETS, CACHE_CONTROL, STYLESHEET_FILE, css};
    use crate::roles::testing::public_state;
    use crate::roles::{agents, serve};
    use crate::web::testing::{Actor, assert_identical, send};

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
        let device_light =
            declarations("@media (prefers-color-scheme: light) {\n  :root:not([data-theme]) {");
        let latte = declarations("[data-theme=\"latte\"] {");
        assert_eq!(device_light, latte);
    }

    #[test]
    fn approved_latte_foreground_and_caution_tokens_are_present() {
        let latte = declarations("[data-theme=\"latte\"] {");
        assert!(latte.contains(&("--on-accent", "#ffffff")));
        assert!(latte.contains(&("--caution", "#df8e1d")));

        let mocha = declarations("[data-theme=\"mocha\"] {");
        assert!(mocha.contains(&("--caution", "#f9e2af")));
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
    async fn static_assets_have_the_same_immutable_responses_on_both_origins() {
        let serve = serve::app(public_state());
        let agents = agents::app(public_state());
        for asset in ASSETS {
            let path = format!("/static/{}", asset.path);
            let public = send(&serve, Actor::Anonymous, Method::GET, &path).await;
            let agents_origin = send(&agents, Actor::Anonymous, Method::GET, &path).await;
            assert_identical(&public, &agents_origin, &path);
            assert_eq!(public.status, StatusCode::OK, "{path}");
            assert_eq!(
                public.headers[header::CONTENT_TYPE],
                asset.content_type,
                "{path}"
            );
            assert_eq!(
                public.headers[header::CACHE_CONTROL],
                CACHE_CONTROL,
                "{path}"
            );
            assert_eq!(
                public.headers[header::X_CONTENT_TYPE_OPTIONS],
                "nosniff",
                "{path}"
            );
            assert_eq!(public.body, asset.body, "{path}");
        }
    }

    fn find(path: &str) -> &'static super::Asset {
        ASSETS.iter().find(|asset| asset.path == path).unwrap()
    }

    fn png_size(bytes: &[u8]) -> (u32, u32) {
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&bytes[12..16], b"IHDR");
        let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
        (word(16), word(20))
    }

    #[test]
    fn brand_images_have_content_hashed_names_and_the_expected_dimensions() {
        use sha2::{Digest, Sha256};
        for (path, ext, content_type, size) in [
            (super::ICON_SVG_FILE, "svg", "image/svg+xml", None),
            (super::ICON_32_FILE, "png", "image/png", Some((32, 32))),
            (super::ICON_180_FILE, "png", "image/png", Some((180, 180))),
            (super::ICON_192_FILE, "png", "image/png", Some((192, 192))),
            (super::ICON_512_FILE, "png", "image/png", Some((512, 512))),
            (super::LOGO_DARK_FILE, "png", "image/png", Some((1168, 272))),
            (
                super::LOGO_LIGHT_FILE,
                "png",
                "image/png",
                Some((1168, 272)),
            ),
        ] {
            let asset = find(path);
            assert_eq!(asset.content_type, content_type, "{path}");
            let digest = Sha256::digest(asset.body);
            let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
            assert!(path.ends_with(&format!("-{hex}.{ext}")), "{path} vs {hex}");
            if let Some(size) = size {
                assert_eq!(png_size(asset.body), size, "{path}");
            }
        }
        let svg = std::str::from_utf8(find(super::ICON_SVG_FILE).body).unwrap();
        assert!(svg.starts_with("<svg") && svg.contains("viewBox=\"0 0 112 112\""));
    }

    #[tokio::test]
    async fn manifest_icons_resolve_to_png_icons_of_the_declared_size() {
        let manifest: serde_json::Value =
            serde_json::from_str(include_str!("../assets/manifest.webmanifest")).unwrap();
        let icons = manifest["icons"].as_array().unwrap();
        assert_eq!(icons.len(), 3);
        let serve = serve::app(public_state());
        for icon in icons {
            let src = icon["src"].as_str().unwrap();
            assert!(src.starts_with("/static/"), "{src}");
            let purpose = icon["purpose"].as_str().unwrap();
            assert!(purpose == "any" || purpose == "maskable", "{src}");
            let reply = send(&serve, Actor::Anonymous, Method::GET, src).await;
            assert_eq!(reply.status, StatusCode::OK, "{src}");
            assert_eq!(reply.headers[header::CONTENT_TYPE], "image/png", "{src}");
            assert_eq!(reply.headers[header::CACHE_CONTROL], CACHE_CONTROL, "{src}");
            let side: u32 = icon["sizes"]
                .as_str()
                .unwrap()
                .split('x')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            assert_eq!(png_size(&reply.body), (side, side), "{src}");
        }
    }

    #[tokio::test]
    async fn every_page_links_the_icons_and_each_link_resolves() {
        let serve = serve::app(public_state());
        let expected = [
            format!("/static/{}", super::ICON_SVG_FILE),
            format!("/static/{}", super::ICON_32_FILE),
            format!("/static/{}", super::ICON_180_FILE),
        ];
        for page in ["/", "/offline", "/unmatched"] {
            let reply = send(&serve, Actor::Anonymous, Method::GET, page).await;
            let html = std::str::from_utf8(&reply.body).unwrap();
            assert!(
                html.contains(&format!(
                    r#"<img class="brand-mark" src="/static/{}""#,
                    super::ICON_SVG_FILE
                )),
                "{page} should show the StackWatch mark"
            );
            assert!(
                !html.contains("http://") && !html.contains("https://"),
                "{page}"
            );
            let mut hrefs = Vec::new();
            for tag in html.split("<link ").skip(1) {
                let tag = &tag[..tag.find('>').unwrap()];
                let attr = |name: &str| {
                    tag.split(&format!(" {name}=\""))
                        .nth(1)
                        .or_else(|| tag.strip_prefix(&format!("{name}=\"")))
                        .map(|rest| rest.split('"').next().unwrap().to_owned())
                };
                let (rel, href) = (attr("rel").unwrap(), attr("href").unwrap());
                assert!(href.starts_with('/') && !href.starts_with("//"), "{href}");
                if rel != "icon" && rel != "apple-touch-icon" {
                    continue;
                }
                let icon = send(&serve, Actor::Anonymous, Method::GET, &href).await;
                assert_eq!(icon.status, StatusCode::OK, "{href}");
                if let Some(kind) = attr("type") {
                    assert_eq!(icon.headers[header::CONTENT_TYPE], kind.as_str(), "{href}");
                }
                if let Some(sizes) = attr("sizes") {
                    let side: u32 = sizes.split('x').next().unwrap().parse().unwrap();
                    assert_eq!(png_size(&icon.body), (side, side), "{href}");
                }
                hrefs.push(href);
            }
            hrefs.sort();
            let mut want = expected.to_vec();
            want.sort();
            assert_eq!(hrefs, want, "{page}");
        }
    }

    #[test]
    fn offline_precache_includes_the_stylesheet_first_and_the_two_page_icons() {
        let paths: Vec<_> = super::offline_style_paths().collect();
        assert_eq!(paths[0], format!("/static/{STYLESHEET_FILE}"));
        for icon in [
            super::ICON_SVG_FILE,
            super::ICON_32_FILE,
            super::ICON_180_FILE,
        ] {
            assert!(paths.contains(&format!("/static/{icon}")), "{icon}");
        }
        for icon in [super::ICON_192_FILE, super::ICON_512_FILE] {
            assert!(!paths.contains(&format!("/static/{icon}")), "{icon}");
        }
    }

    #[test]
    fn stylesheet_urls_refer_to_bundled_woff2_fonts() {
        assert_eq!(ASSETS[0].content_type, "text/css; charset=utf-8");
        let mut count = 0;
        for part in css().split("url(").skip(1) {
            let path = part.split(')').next().unwrap();
            assert!(path.starts_with("fonts/") && !path.contains("//"), "{path}");
            let font = ASSETS.iter().find(|asset| asset.path == path).unwrap();
            assert_eq!(font.content_type, "font/woff2");
            assert!(font.body.starts_with(b"wOF2"), "{path} is not woff2");
            count += 1;
        }
        assert_eq!(count, 4);
    }

    #[test]
    fn licence_references_use_the_served_asset_names() {
        let notices = ASSETS
            .iter()
            .find(|asset| asset.path.starts_with("THIRD-PARTY-NOTICES-"))
            .unwrap();
        assert!(css().contains(&format!("/static/{}", notices.path)));

        assert_eq!(notices.content_type, "text/plain; charset=utf-8");
        let body = std::str::from_utf8(notices.body).unwrap();
        for licence in ASSETS
            .iter()
            .filter(|asset| asset.path.starts_with("fonts/OFL-"))
        {
            assert!(body.contains(&format!("/static/{}", licence.path)));
            assert_eq!(licence.content_type, "text/plain; charset=utf-8");
        }
    }

    #[tokio::test]
    async fn missing_assets_match_the_public_not_found_response() {
        let serve = serve::app(public_state());
        let agents = agents::app(public_state());
        let unknown = send(&serve, Actor::Anonymous, Method::GET, "/unmatched").await;
        assert_eq!(unknown.status, StatusCode::NOT_FOUND);
        assert_eq!(
            unknown.headers[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(unknown.headers[header::CACHE_CONTROL], "no-store");
        let html = std::str::from_utf8(&unknown.body).unwrap();
        assert!(html.contains(r#"<meta name="robots" content="noindex">"#));
        assert!(html.contains(r#"<a class="brand" href="/">"#));
        assert!(html.contains("Page not found"));
        assert!(html.contains(&format!(
            r#"<link rel="stylesheet" href="/static/{STYLESHEET_FILE}">"#
        )));

        for router in [&serve, &agents] {
            for path in [
                "/static/",
                "/static/nope.css",
                "/static/stackwatch.css",
                "/static/../Cargo.toml",
            ] {
                let reply = send(router, Actor::Anonymous, Method::GET, path).await;
                assert_identical(&reply, &unknown, path);
            }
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

    #[test]
    fn compressed_assets_unpack_to_the_served_bytes() {
        use std::io::Read;

        for asset in ASSETS {
            let Some(gzip) = asset.gzip else { continue };
            let mut unpacked = Vec::new();
            flate2::read::GzDecoder::new(gzip)
                .read_to_end(&mut unpacked)
                .unwrap();
            assert_eq!(unpacked, asset.body, "{}", asset.path);
            assert!(gzip.len() * 2 < asset.body.len(), "{}", asset.path);
        }
    }

    #[tokio::test]
    async fn assets_are_compressed_only_for_clients_that_accept_it() {
        use axum::extract::Path;
        use axum::http::{HeaderMap, HeaderValue};

        async fn encoding(path: &str, accept: Option<&'static str>) -> (bool, bool) {
            let mut headers = HeaderMap::new();
            if let Some(accept) = accept {
                headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(accept));
            }
            let response = super::serve_asset(Ok(Path(path.to_owned())), headers)
                .await
                .unwrap();
            let headers = response.headers();
            (
                headers
                    .get(header::CONTENT_ENCODING)
                    .is_some_and(|value| value == "gzip"),
                headers.contains_key(header::VARY),
            )
        }

        for accept in ["gzip, deflate, br, zstd", "br;q=1.0, GZIP;q=0.5"] {
            assert_eq!(encoding(STYLESHEET_FILE, Some(accept)).await, (true, true));
        }
        for accept in [None, Some("br"), Some("identity"), Some("gzip;q=0")] {
            assert_eq!(encoding(STYLESHEET_FILE, accept).await, (false, true));
        }
        // Images are already compressed.
        assert_eq!(
            encoding(super::LOGO_DARK_FILE, Some("gzip")).await,
            (false, false)
        );
    }
}

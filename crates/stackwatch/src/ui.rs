//! Base layout context and template rendering shared by every page.

use std::fmt;

use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

/// A theme the user picked (D24). `None` in [`Layout::theme`] means "match my
/// device": no `data-theme` attribute, and the stylesheet follows
/// `prefers-color-scheme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Mocha,
    Latte,
}

impl fmt::Display for Theme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Theme::Mocha => "mocha",
            Theme::Latte => "latte",
        })
    }
}

/// Which header the page shows. The public header depends on no session, so
/// 404 pages can be byte-identical (ux-flows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Public,
    Account,
    Admin,
}

pub struct NavItem {
    pub label: &'static str,
    pub href: &'static str,
    pub current: bool,
    pub agents: bool,
}

pub struct Layout {
    pub title: &'static str,
    pub theme: Option<Theme>,
    pub nav: Nav,
    /// `href` of the nav item to mark `aria-current="page"`.
    pub current: &'static str,
}

impl Layout {
    pub fn public(title: &'static str, current: &'static str) -> Self {
        Layout {
            title,
            theme: None,
            nav: Nav::Public,
            current,
        }
    }

    pub fn is_admin(&self) -> bool {
        self.nav == Nav::Admin
    }

    pub fn home_href(&self) -> &'static str {
        match self.nav {
            Nav::Public => "/",
            Nav::Account => "/stacks",
            Nav::Admin => "/agents",
        }
    }

    pub fn nav_items(&self) -> Vec<NavItem> {
        let links: &[(&'static str, &'static str)] = match self.nav {
            Nav::Public => &[("About our data", "/about-data"), ("Sign in", "/sign-in")],
            Nav::Account => &[
                ("Stack", "/stacks"),
                ("Sites", "/sites"),
                ("Alerts", "/alerts"),
                ("Team", "/teams"),
                ("Account", "/account"),
            ],
            Nav::Admin => &[("Agents", "/agents")],
        };
        links
            .iter()
            .map(|&(label, href)| NavItem {
                label,
                href,
                current: href == self.current,
                agents: self.nav == Nav::Admin,
            })
            .collect()
    }
}

/// Renders a template to an HTML response; a render failure is a 500 with no detail.
pub fn render<T: Template>(template: &T) -> Response {
    match template.render() {
        Ok(body) => Html(body).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Template)]
#[template(path = "landing.html")]
pub struct Landing {
    pub layout: Layout,
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;

    use super::*;
    use crate::roles::serve;
    use crate::roles::testing::{get, get_raw, public_state};

    async fn landing_html() -> String {
        let (status, body) = get(serve::app(public_state()).into_router(), "/").await;
        assert_eq!(status, StatusCode::OK);
        body
    }

    #[tokio::test]
    async fn landing_uses_the_base_layout_with_landmarks_and_skip_link() {
        let html = landing_html().await;
        assert!(html.starts_with("<!doctype html>"));
        assert!(
            html.contains(r#"<html lang="en">"#),
            "no data-theme: match device"
        );
        assert!(html.contains(r##"<a class="skip-link" href="#main">"##));
        assert!(html.contains("<header class=\"site-header\">"));
        assert!(html.contains(r#"<nav class="site-nav" aria-label="Main">"#));
        assert!(html.contains(r#"<main id="main" tabindex="-1""#));
        assert!(html.contains(r#"<nav aria-label="Footer">"#));
        assert!(html.contains("<footer"));
        assert!(html.contains(
            "Get notified on all your <em>vulnerabilities</em> in real time from one place."
        ));
        assert!(html.contains(r#"<link rel="stylesheet" href="/assets/stackwatch.css">"#));
        assert!(!html.to_lowercase().contains("dautel"), "no Dautel mark");
    }

    #[tokio::test]
    async fn page_is_csp_clean_and_makes_no_third_party_request() {
        let html = landing_html().await;
        let lower = html.to_lowercase();
        assert!(!lower.contains("<style"), "inline style element");
        assert!(!lower.contains(" style="), "inline style attribute");
        assert!(!lower.contains("<script"), "script");
        assert!(!lower.contains(" onclick=") && !lower.contains(" onload="));
        // Every src and href is a path on this host or a fragment.
        for attr in ["src=\"", "href=\""] {
            for part in html.split(attr).skip(1) {
                let value = part.split('"').next().unwrap();
                assert!(value.starts_with('/') || value.starts_with('#'), "{value}");
            }
        }
    }

    #[test]
    fn explicit_theme_sets_data_theme() {
        let mut layout = Layout::public("t", "/");
        layout.theme = Some(Theme::Mocha);
        let html = Landing { layout }.render().unwrap();
        assert!(html.contains(r#"<html lang="en" data-theme="mocha">"#));
    }

    #[test]
    fn current_nav_item_is_marked_and_admin_header_is_separate() {
        let html = Landing {
            layout: Layout::public("t", "/sign-in"),
        }
        .render()
        .unwrap();
        assert!(html.contains(r#"<a href="/sign-in" aria-current="page">Sign in</a>"#));
        assert!(!html.contains(r#"href="/about-data" aria-current"#));
        assert!(!html.contains("Agents"));
        let admin = Layout {
            nav: Nav::Admin,
            ..Layout::public("t", "/agents")
        };
        let html = Landing { layout: admin }.render().unwrap();
        assert!(html.contains(r#"<span class="admin-tag">Admin</span>"#));
        assert!(html.contains(r#"class="nav-agents" aria-current="page">Agents"#));
    }

    #[tokio::test]
    async fn stylesheet_font_urls_are_served_from_the_app() {
        let css = crate::assets::css();
        let mut count = 0;
        for part in css.split("url(").skip(1) {
            let rel = part.split(')').next().unwrap();
            assert!(
                !rel.contains("//") && !rel.starts_with('/'),
                "remote url {rel}"
            );
            let (status, headers, bytes) = get_raw(
                serve::app(public_state()).into_router(),
                &format!("/assets/{rel}"),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{rel}");
            assert_eq!(headers["content-type"], "font/woff2");
            assert_eq!(&bytes[..4], b"wOF2", "{rel} is not woff2");
            count += 1;
        }
        assert_eq!(count, 4);
    }

    #[tokio::test]
    async fn stylesheet_and_notices_are_served_and_unknown_assets_404() {
        let (status, headers, _) = get_raw(
            serve::app(public_state()).into_router(),
            "/assets/stackwatch.css",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers["content-type"], "text/css; charset=utf-8");
        for path in [
            "/assets/THIRD-PARTY-NOTICES.txt",
            "/assets/fonts/OFL-manrope.txt",
            "/assets/fonts/OFL-jetbrains-mono.txt",
        ] {
            let (status, _, body) = get_raw(serve::app(public_state()).into_router(), path).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert!(
                String::from_utf8(body).unwrap().contains("Authors"),
                "{path}"
            );
        }
        let (status, _, _) =
            get_raw(serve::app(public_state()).into_router(), "/assets/nope.css").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, _) = get_raw(
            serve::app(public_state()).into_router(),
            "/assets/../Cargo.toml",
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

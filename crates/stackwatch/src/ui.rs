//! Base layout context and template rendering shared by every page.

use std::fmt;

use askama::Template;
use axum::http::{HeaderValue, StatusCode, header};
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
    pub noindex: bool,
    /// `href` of the nav item to mark `aria-current="page"`.
    pub current: &'static str,
    pub installable: bool,
}

impl Layout {
    pub fn public(title: &'static str, current: &'static str) -> Self {
        Layout {
            title,
            theme: None,
            nav: Nav::Public,
            noindex: false,
            current,
            installable: false,
        }
    }

    pub fn signed_in(title: &'static str, current: &'static str) -> Self {
        Self {
            nav: Nav::Account,
            noindex: true,
            installable: true,
            ..Self::public(title, current)
        }
    }

    pub fn stylesheet_file(&self) -> &'static str {
        crate::assets::STYLESHEET_FILE
    }

    pub fn experience_script(&self) -> &'static str {
        crate::assets::EXPERIENCE_SCRIPT_FILE
    }

    pub fn install_script(&self) -> &'static str {
        crate::assets::INSTALL_SCRIPT_FILE
    }

    pub fn icon_svg(&self) -> &'static str {
        crate::assets::ICON_SVG_FILE
    }

    pub fn logo_dark(&self) -> &'static str {
        crate::assets::LOGO_DARK_FILE
    }

    pub fn logo_light(&self) -> &'static str {
        crate::assets::LOGO_LIGHT_FILE
    }

    pub fn icon_32(&self) -> &'static str {
        crate::assets::ICON_32_FILE
    }

    pub fn icon_180(&self) -> &'static str {
        crate::assets::ICON_180_FILE
    }

    pub fn is_admin(&self) -> bool {
        self.nav == Nav::Admin
    }

    pub fn home_href(&self) -> &'static str {
        match self.nav {
            Nav::Public => "/",
            Nav::Account => "/stack",
            Nav::Admin => "/agents",
        }
    }

    pub fn nav_items(&self) -> Vec<NavItem> {
        let links: &[(&'static str, &'static str)] = match self.nav {
            Nav::Public => &[],
            Nav::Account => &[
                ("Dashboard", "/dashboard"),
                ("Stack", "/stack"),
                ("Findings", "/findings"),
                ("Sites", "/sites"),
                ("Teams", "/teams"),
                ("Alerts", "/alerts"),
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

/// Renders HTML, optionally disabling caching. A render failure is a 500 with no detail.
pub fn render<T: Template>(template: &T, no_store: bool) -> Response {
    let mut response = match template.render() {
        Ok(body) => Html(body).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    if no_store {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// Error pages use the same public layout regardless of the request or session.
pub(crate) fn error_page(title: &'static str, message: &'static str) -> Response {
    let layout = Layout {
        noindex: true,
        ..Layout::public(title, "")
    };
    render(&ErrorPage { layout, message }, true)
}

#[derive(Template)]
#[template(path = "error.html")]
struct ErrorPage {
    layout: Layout,
    message: &'static str,
}

#[derive(Template)]
#[template(path = "landing.html")]
pub struct Landing {
    pub layout: Layout,
    pub signin_available: bool,
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};

    use super::*;
    use crate::roles::serve;
    use crate::roles::testing::public_state;
    use crate::web::testing::{Actor, send};

    async fn landing_html() -> String {
        let reply = send(
            &serve::app(public_state()),
            Actor::Anonymous,
            Method::GET,
            "/",
        )
        .await;
        assert_eq!(reply.status, StatusCode::OK);
        String::from_utf8(reply.body).unwrap()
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
        assert!(html.contains(r#"<nav class="actions" aria-label="On this page">"#));
        assert!(html.contains(r#"<main id="main" tabindex="-1""#));
        assert!(html.contains("<title>Software vulnerability monitoring | StackWatch</title>"));
        assert!(
            html.contains(
                r#"<h1 id="hero-title">Know what’s running <em>in your stack.</em></h1>"#
            )
        );
        assert!(html.contains("Sign-in is currently unavailable on this instance."));
        assert!(!html.contains("href=\"/login\""));
        for logo in [
            crate::assets::LOGO_DARK_FILE,
            crate::assets::LOGO_LIGHT_FILE,
        ] {
            assert!(html.contains(&format!(r#"src="/static/{logo}""#)));
        }
        assert!(html.contains("href=\"#how-it-works\""));
        assert!(html.contains("href=\"#data-sources\""));
        assert!(html.contains(&format!(
            r#"<link rel="stylesheet" href="/static/{}">"#,
            crate::assets::STYLESHEET_FILE
        )));
        assert!(!html.contains("noindex"));
        assert!(!html.to_lowercase().contains("dautel"), "no Dautel mark");
    }

    #[tokio::test]
    async fn page_is_csp_clean() {
        let html = landing_html().await;
        let lower = html.to_lowercase();
        assert!(!lower.contains("<style"), "inline style element");
        assert!(!lower.contains(" style="), "inline style attribute");
        let script = format!(
            r#"<script defer src="/static/{}"></script>"#,
            crate::assets::EXPERIENCE_SCRIPT_FILE
        );
        assert!(html.contains(&script));
        assert_eq!(lower.matches("<script").count(), 1);
        assert!(html.contains("data-demo-play hidden"));
        assert_eq!(html.matches("data-demo-source").count(), 2);
        assert!(!lower.contains(" onclick=") && !lower.contains(" onload="));
    }

    #[tokio::test]
    async fn public_pages_link_to_live_local_routes_and_fragments() {
        let router = serve::app(public_state());
        for (path, status) in [("/", StatusCode::OK), ("/missing", StatusCode::NOT_FOUND)] {
            let reply = send(&router, Actor::Anonymous, Method::GET, path).await;
            assert_eq!(reply.status, status);
            let html = String::from_utf8(reply.body).unwrap();
            for attr in ["src=\"", "href=\""] {
                for part in html.split(attr).skip(1) {
                    let value = part.split('"').next().unwrap();
                    if let Some(fragment) = value.strip_prefix('#') {
                        assert!(html.contains(&format!(r#"id="{fragment}""#)), "{value}");
                    } else {
                        assert!(
                            value.starts_with('/') && !value.starts_with("//"),
                            "{value}"
                        );
                        let target = send(&router, Actor::Anonymous, Method::GET, value).await;
                        assert!(
                            target.status.is_success(),
                            "{value} returned {}",
                            target.status
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn explicit_theme_sets_data_theme() {
        for (theme, value) in [(Theme::Mocha, "mocha"), (Theme::Latte, "latte")] {
            let mut layout = Layout::public("t", "/");
            layout.theme = Some(theme);
            let html = Landing {
                layout,
                signin_available: false,
            }
            .render()
            .unwrap();
            assert!(html.contains(&format!(r#"<html lang="en" data-theme="{value}">"#)));
        }
    }

    #[test]
    fn current_nav_item_is_marked_and_admin_header_is_separate() {
        let account = Layout {
            nav: Nav::Account,
            ..Layout::public("t", "/stack")
        };
        assert_eq!(account.home_href(), "/stack");
        let html = Landing {
            layout: account,
            signin_available: false,
        }
        .render()
        .unwrap();
        assert!(html.contains(r#"<a href="/stack" aria-current="page">Stack</a>"#));

        let admin = Layout {
            nav: Nav::Admin,
            ..Layout::public("t", "/agents")
        };
        let html = Landing {
            layout: admin,
            signin_available: false,
        }
        .render()
        .unwrap();
        assert!(html.contains(r#"<span class="admin-tag">Admin</span>"#));
        assert!(html.contains(r#"class="nav-agents" aria-current="page">Agents"#));
    }
}

//! Security headers on every response.
//!
//! The CSP is the one in docs/architecture.md: no inline script, no inline
//! style, no `unsafe-*`, no nonce (nothing needs one; htmx is vendored and
//! configured by a `<meta>` tag). `form-action` names the sign-in host
//! because Chrome applies it to redirects after a form POST. Sources are the
//! page's own origin; the only other origin is the OIDC issuer's.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, header};
use axum::middleware::Next;
use axum::response::Response;

use crate::config::BaseUrl;

const HSTS: &str = "max-age=31536000";
const REFERRER_POLICY: &str = "strict-origin-when-cross-origin";

pub(crate) fn same_origin(headers: &HeaderMap, base: &BaseUrl) -> bool {
    headers
        .get(header::ORIGIN)
        .and_then(|origin| origin.to_str().ok())
        == Some(base.as_str())
}

/// The origin (scheme and host) of an absolute URL, dropping any path.
fn origin_of(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |i| i + 3);
    match url[after_scheme..].find('/') {
        Some(i) => &url[..after_scheme + i],
        None => url,
    }
}

/// Builds the CSP for a role whose sign-in host is at `login_url` (the OIDC
/// issuer, for example `https://login.example.test/application/o/app/`; only
/// its origin is used). Wildcards and directive separators are rejected so
/// the additional `form-action` source can name only the configured origin.
pub fn content_security_policy(login_url: &str) -> HeaderValue {
    let login_origin = origin_of(login_url);
    let safe = login_origin.is_ascii()
        && !login_origin
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ';' | ',' | '\'' | '*'));
    let login_origin = if safe { login_origin } else { "" };
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
         font-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; \
         form-action 'self' {login_origin}; frame-ancestors 'none'; base-uri 'none'; \
         object-src 'none'"
    );
    let policy = policy.replace("'self' ;", "'self';");
    HeaderValue::from_str(&policy).expect("CSP is visible ASCII")
}

/// Sets the headers. CSP, HSTS, `nosniff` and COOP always override, so a
/// handler cannot weaken them by accident. `Referrer-Policy` is only a
/// default: logout and deletion pages set `no-referrer` themselves.
pub async fn security_headers(
    State(csp): State<HeaderValue>,
    req: Request,
    next: Next,
) -> Response {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    headers.insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static(HSTS),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert(HeaderValue::from_static(REFERRER_POLICY));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csp() -> String {
        content_security_policy("https://login.example.test")
            .to_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn csp_is_strict() {
        let csp = csp();
        for banned in [
            "unsafe-inline",
            "unsafe-eval",
            "nonce-",
            "sha256-",
            "*",
            "data:",
        ] {
            assert!(!csp.contains(banned), "{banned} in {csp}");
        }
        assert!(csp.starts_with("default-src 'none';"));
        assert!(csp.contains("script-src 'self';"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(csp.contains("object-src 'none'"));
        assert!(csp.contains("form-action 'self' https://login.example.test;"));
    }

    #[test]
    fn csp_uses_only_the_origin_of_the_issuer() {
        let csp = content_security_policy("https://login.example.test/application/o/app/");
        let csp = csp.to_str().unwrap();
        assert!(
            csp.contains("form-action 'self' https://login.example.test;"),
            "{csp}"
        );
        assert!(!csp.contains("/application"), "{csp}");
    }

    #[test]
    fn csp_refuses_an_origin_that_could_inject_directives() {
        for bad in ["https://x.test; script-src *", "https://x.test\n", "é"] {
            let csp = content_security_policy(bad);
            let csp = csp.to_str().unwrap();
            assert!(csp.contains("form-action 'self';"), "{csp}");
            assert!(!csp.contains("x.test"), "{csp}");
        }
    }

    #[test]
    fn csp_refuses_a_wildcard_issuer_origin() {
        let csp = content_security_policy("https://*.example.test/application/o/app/");
        let csp = csp.to_str().unwrap();
        assert!(csp.contains("form-action 'self';"), "{csp}");
        assert!(!csp.contains('*'), "{csp}");
    }
}

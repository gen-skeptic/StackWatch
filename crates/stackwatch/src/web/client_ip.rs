//! The client address, for rate limiting (and later, logs).
//!
//! Behind Pangolin and Newt the TCP peer is the proxy, not the visitor, so the
//! visitor's address has to come from `X-Forwarded-For`. That header is only
//! believable when the peer is a proxy we run. [`client_addr`] therefore:
//!
//! 1. returns the peer address when the peer is **not** in the configured
//!    trusted range (every forwarded header is ignored, so a visitor who
//!    reaches the pod directly cannot choose their own key);
//! 2. otherwise reads `X-Forwarded-For` **from the right**, skips entries that
//!    are themselves trusted proxies, and returns the first untrusted address.
//!    It ignores the entries to the left of that address;
//! 3. returns the peer address when the header is missing, contains only
//!    trusted addresses, contains a non-text header value, or has an invalid
//!    IP item encountered before finding the first untrusted address. The
//!    visitor then shares the proxy's bucket.
//!
//! `X-Real-IP`, `Forwarded` and `X-Forwarded-Host` are never read.
//! The SW-005 deployment check identifies the proxy hops and verifies that
//! they set or append the observed client address. List only the verified
//! hops between the visitor and the pod in the trusted ranges.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;

/// An address range: `10.42.0.0/16`, `fd00::/8`, or a single address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    addr: IpAddr,
    prefix: u8,
}

impl Cidr {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        let input = input.trim();
        let (addr, prefix) = match input.split_once('/') {
            Some((a, p)) => (a, Some(p)),
            None => (input, None),
        };
        let configured_addr: IpAddr = addr.parse().map_err(|_| "is not an IP address or range")?;
        let addr = configured_addr.to_canonical();
        let is_mapped = configured_addr.is_ipv6() && addr.is_ipv4();
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            None => max,
            Some(p) => p
                .parse::<u8>()
                .ok()
                // A mapped IPv6 prefix starts with the 96-bit IPv4-mapped prefix.
                .map(|p| if is_mapped && p >= 96 { p - 96 } else { p })
                .filter(|p| *p <= max)
                .ok_or("has an invalid prefix length")?,
        };
        Ok(Self {
            addr: mask(addr, prefix),
            prefix,
        })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        ip.is_ipv4() == self.addr.is_ipv4() && mask(ip, self.prefix) == self.addr
    }
}

fn mask(ip: IpAddr, prefix: u8) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => {
            let bits = u32::from(v4);
            let m = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            IpAddr::V4(Ipv4Addr::from(bits & m))
        }
        IpAddr::V6(v6) => {
            let bits = u128::from(v6);
            let m = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            IpAddr::V6(Ipv6Addr::from(bits & m))
        }
    }
}

/// The proxies whose forwarded headers we believe. Empty trusts nobody.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxies(Arc<[Cidr]>);

impl TrustedProxies {
    pub fn none() -> Self {
        Self::default()
    }

    /// Parses a comma-separated list. Blank entries are skipped.
    pub fn parse_list(input: &str) -> Result<Self, &'static str> {
        let ranges = input
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(Cidr::parse)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self(ranges.into()))
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|c| c.contains(ip))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The address a request is attributed to, in request extensions. This is the
/// rate-limit key for signed-out traffic (a per-user key joins it later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientAddr(pub IpAddr);

impl fmt::Display for ClientAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Works out the client address as described in the module docs.
pub fn client_addr(peer: IpAddr, headers: &HeaderMap, trusted: &TrustedProxies) -> IpAddr {
    let peer = peer.to_canonical();
    if !trusted.contains(peer) {
        return peer;
    }
    // Several header lines count as one list, in order.
    let mut entries: Vec<&str> = Vec::new();
    for value in headers.get_all("x-forwarded-for") {
        match value.to_str() {
            Ok(v) => entries.extend(v.split(',').map(str::trim)),
            Err(_) => return peer,
        }
    }
    for entry in entries.into_iter().rev() {
        match entry.parse::<IpAddr>() {
            Ok(ip) if trusted.contains(ip) => continue,
            Ok(ip) => return ip.to_canonical(),
            Err(_) => return peer,
        }
    }
    peer
}

/// Middleware: puts a [`ClientAddr`] in the request. Needs the server to be
/// built with connect info (`roles::serve_until` does that). Without a peer
/// address (tests that skip it) nothing is inserted.
pub async fn attach_client_addr(
    axum::extract::State(trusted): axum::extract::State<TrustedProxies>,
    mut req: Request,
    next: Next,
) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip());
    if let Some(peer) = peer {
        let addr = client_addr(peer, req.headers(), &trusted);
        req.extensions_mut().insert(ClientAddr(addr));
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn proxies() -> TrustedProxies {
        TrustedProxies::parse_list("10.42.0.0/16, fd00:1::/64").unwrap()
    }

    fn xff(values: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn untrusted_peer_cannot_set_its_own_address() {
        let h = xff(&["203.0.113.9"]);
        assert_eq!(
            client_addr(ip("198.51.100.7"), &h, &proxies()),
            ip("198.51.100.7")
        );
        // Also ignores X-Real-IP and Forwarded.
        let mut h = HeaderMap::new();
        h.insert("x-real-ip", HeaderValue::from_static("203.0.113.9"));
        h.insert("forwarded", HeaderValue::from_static("for=203.0.113.9"));
        assert_eq!(
            client_addr(ip("198.51.100.7"), &h, &proxies()),
            ip("198.51.100.7")
        );
    }

    #[test]
    fn no_trusted_range_means_the_peer_is_always_the_key() {
        let h = xff(&["203.0.113.9"]);
        assert_eq!(
            client_addr(ip("10.42.0.5"), &h, &TrustedProxies::none()),
            ip("10.42.0.5")
        );
    }

    #[test]
    fn trusted_peer_gives_the_address_the_proxy_added() {
        let h = xff(&["203.0.113.9"]);
        assert_eq!(
            client_addr(ip("10.42.0.5"), &h, &proxies()),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn a_spoofed_leftmost_entry_is_ignored() {
        // The visitor sent "1.2.3.4"; the proxy appended the real address.
        let h = xff(&["1.2.3.4, 203.0.113.9"]);
        assert_eq!(
            client_addr(ip("10.42.0.5"), &h, &proxies()),
            ip("203.0.113.9")
        );
        // Same across two header lines.
        let h = xff(&["1.2.3.4", "203.0.113.9"]);
        assert_eq!(
            client_addr(ip("10.42.0.5"), &h, &proxies()),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn trusted_hops_are_skipped_from_the_right() {
        let h = xff(&["203.0.113.9, 10.42.7.1, 10.42.0.3"]);
        assert_eq!(
            client_addr(ip("10.42.0.5"), &h, &proxies()),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn missing_or_all_trusted_header_falls_back_to_the_peer() {
        let peer = ip("10.42.0.5");
        assert_eq!(client_addr(peer, &HeaderMap::new(), &proxies()), peer);
        assert_eq!(client_addr(peer, &xff(&["10.42.7.1"]), &proxies()), peer);
        assert_eq!(client_addr(peer, &xff(&[""]), &proxies()), peer);
    }

    #[test]
    fn garbage_in_the_header_falls_back_to_the_peer() {
        let peer = ip("10.42.0.5");
        for bad in [
            "unknown",
            "203.0.113.9:4000",
            "203.0.113.9, nonsense",
            "<script>",
        ] {
            assert_eq!(client_addr(peer, &xff(&[bad]), &proxies()), peer, "{bad}");
        }
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            HeaderValue::from_bytes(b"\xff\xfe").unwrap(),
        );
        assert_eq!(client_addr(peer, &h, &proxies()), peer);
    }

    #[test]
    fn ipv6_and_mapped_addresses() {
        let h = xff(&["2001:db8::1"]);
        assert_eq!(
            client_addr(ip("fd00:1::9"), &h, &proxies()),
            ip("2001:db8::1")
        );
        // A v4 peer that arrives as ::ffff:10.42.0.5 is still the v4 proxy.
        assert_eq!(
            client_addr(ip("::ffff:10.42.0.5"), &xff(&["203.0.113.9"]), &proxies()),
            ip("203.0.113.9")
        );
        // A mapped client address is reported as plain v4, one key per person.
        assert_eq!(
            client_addr(ip("10.42.0.5"), &xff(&["::ffff:203.0.113.9"]), &proxies()),
            ip("203.0.113.9")
        );
    }

    #[test]
    fn cidr_parsing_and_membership() {
        let c = Cidr::parse("10.42.0.0/16").unwrap();
        assert!(c.contains(ip("10.42.255.255")));
        assert!(!c.contains(ip("10.43.0.0")));
        assert!(!c.contains(ip("fd00::1")));
        assert!(Cidr::parse("10.42.0.5").unwrap().contains(ip("10.42.0.5")));
        assert!(!Cidr::parse("10.42.0.5").unwrap().contains(ip("10.42.0.6")));
        assert!(Cidr::parse("0.0.0.0/0").unwrap().contains(ip("1.2.3.4")));
        for bad in [
            "",
            "10.42.0.0/33",
            "10.42.0.0/x",
            "fd00::/129",
            "host.example",
            "10.42.0/16",
        ] {
            assert!(Cidr::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ipv4_mapped_cidr_prefixes_match_the_equivalent_ipv4_range() {
        let subnet = Cidr::parse("::ffff:192.0.2.0/120").unwrap();
        assert_eq!(subnet, Cidr::parse("192.0.2.0/24").unwrap());
        assert!(subnet.contains(ip("::ffff:192.0.2.255")));
        assert!(!subnet.contains(ip("192.0.3.0")));

        let host = Cidr::parse("::ffff:192.0.2.5/128").unwrap();
        assert!(host.contains(ip("192.0.2.5")));
        assert!(!host.contains(ip("192.0.2.6")));
        assert_eq!(host, Cidr::parse("::ffff:192.0.2.5/32").unwrap());

        assert!(Cidr::parse("::ffff:192.0.2.0/95").is_err());
        assert!(Cidr::parse("::ffff:192.0.2.0/129").is_err());
    }

    #[test]
    fn list_parsing() {
        assert!(TrustedProxies::parse_list("").unwrap().is_empty());
        assert!(TrustedProxies::parse_list(" , ").unwrap().is_empty());
        assert!(TrustedProxies::parse_list("10.0.0.0/8,nope").is_err());
    }

    mod middleware {
        use axum::Router;
        use axum::body::Body;
        use axum::extract::Extension;
        use axum::middleware::from_fn_with_state;
        use axum::routing::get;
        use tower::ServiceExt;

        use super::*;

        async fn key(client: Option<Extension<ClientAddr>>) -> String {
            client.map_or_else(|| "none".to_owned(), |Extension(c)| c.to_string())
        }

        async fn key_for(peer: &str, forwarded: &str) -> String {
            let app = Router::new()
                .route("/", get(key))
                .layer(from_fn_with_state(proxies(), attach_client_addr));
            let mut req = Request::get("/")
                .header("x-forwarded-for", forwarded)
                .body(Body::empty())
                .unwrap();
            req.extensions_mut()
                .insert(ConnectInfo(SocketAddr::new(ip(peer), 4000)));
            let res = app.oneshot(req).await.unwrap();
            let bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
            String::from_utf8(bytes.to_vec()).unwrap()
        }

        #[tokio::test]
        async fn attaches_the_key_from_the_trusted_proxy_only() {
            assert_eq!(
                key_for("10.42.0.5", "1.2.3.4, 203.0.113.9").await,
                "203.0.113.9"
            );
            // Same header from an untrusted peer: the peer is the key.
            assert_eq!(
                key_for("198.51.100.7", "1.2.3.4, 203.0.113.9").await,
                "198.51.100.7"
            );
        }

        #[tokio::test]
        async fn without_a_peer_address_no_key_is_attached() {
            let app = Router::new()
                .route("/", get(key))
                .layer(from_fn_with_state(proxies(), attach_client_addr));
            let res = app
                .oneshot(Request::get("/").body(Body::empty()).unwrap())
                .await
                .unwrap();
            let bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
            assert_eq!(&bytes[..], b"none");
        }
    }
}

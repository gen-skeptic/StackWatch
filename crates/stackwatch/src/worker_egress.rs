//! Explicit HTTPS routing for the Worker's fixed upstreams.

use std::ffi::OsStr;
use std::fmt;

use reqwest::{ClientBuilder, Proxy, Url};

const HTTPS_PROXY: &str = "STACKWATCH_WORKER_HTTPS_PROXY";

#[derive(Debug)]
pub(crate) struct InvalidProxy;

impl fmt::Display for InvalidProxy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{HTTPS_PROXY} must be an HTTP proxy origin")
    }
}

impl std::error::Error for InvalidProxy {}

fn proxy(value: Option<&OsStr>) -> Result<Option<Proxy>, InvalidProxy> {
    let Some(value) = value else {
        return Ok(None);
    };
    let raw = value.to_str().ok_or(InvalidProxy)?;
    let url = Url::parse(raw).map_err(|_| InvalidProxy)?;
    let origin = raw.strip_suffix('/').unwrap_or(raw);
    if url.scheme() != "http"
        || url.port() == Some(0)
        || origin != url.origin().ascii_serialization()
    {
        return Err(InvalidProxy);
    }
    Proxy::https(url).map(Some).map_err(|_| InvalidProxy)
}

pub(crate) fn configure(builder: ClientBuilder) -> Result<ClientBuilder, InvalidProxy> {
    configure_with(builder, std::env::var_os(HTTPS_PROXY).as_deref())
}

pub(crate) fn validate() -> Result<(), InvalidProxy> {
    proxy(std::env::var_os(HTTPS_PROXY).as_deref()).map(|_| ())
}

fn configure_with(
    builder: ClientBuilder,
    value: Option<&OsStr>,
) -> Result<ClientBuilder, InvalidProxy> {
    let builder = builder.no_proxy();
    Ok(match proxy(value)? {
        Some(proxy) => builder.proxy(proxy),
        None => builder,
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn accepts_only_canonical_http_origins() {
        assert!(proxy(None).unwrap().is_none());
        for origin in [
            "http://stackwatch-worker-egress.stackwatch.svc.cluster.local:3128",
            "http://127.0.0.1:3128/",
            "http://[::1]:3128",
            "http://proxy.example",
        ] {
            assert!(proxy(Some(OsStr::new(origin))).unwrap().is_some());
        }
        for invalid in [
            "",
            "https://proxy.example",
            "http://user:password@proxy.example",
            "http://@proxy.example",
            "http://proxy.example/path",
            "http://proxy.example/path/..",
            "http://proxy.example?query",
            "http://proxy.example/#fragment",
            "http://proxy.example:0",
            "http://proxy.example//",
            " http://proxy.example",
            "http://proxy.example\n",
        ] {
            assert!(proxy(Some(OsStr::new(invalid))).is_err(), "{invalid:?}");
        }
    }

    #[tokio::test]
    async fn configured_proxy_is_used_for_https_only() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_url = format!("http://{}", listener.local_addr().unwrap());
        let origin = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream = origin.local_addr().unwrap();
        let fixture = tokio::spawn(async move {
            let (connection, _) = listener.accept().await.unwrap();
            let mut request = BufReader::new(connection);
            let mut line = String::new();
            request.read_line(&mut line).await.unwrap();
            assert_eq!(line, format!("CONNECT {upstream} HTTP/1.1\r\n"));
            request
                .get_mut()
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();

            let (connection, _) = origin.accept().await.unwrap();
            let mut request = BufReader::new(connection);
            line.clear();
            request.read_line(&mut line).await.unwrap();
            assert_eq!(line, "GET / HTTP/1.1\r\n");
            request
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
        });
        let client = configure_with(
            reqwest::Client::builder().timeout(Duration::from_secs(2)),
            Some(OsStr::new(&proxy_url)),
        )
        .unwrap()
        .build()
        .unwrap();
        let error = client
            .get(format!("https://{upstream}/"))
            .send()
            .await
            .unwrap_err();
        assert!(error.is_connect());
        assert_eq!(
            client
                .get(format!("http://{upstream}/"))
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        fixture.await.unwrap();
    }
}

use askama::Template;
use axum::http::header;
use axum::response::{IntoResponse, Response};

use crate::ui::{self, Layout};

pub(crate) async fn manifest() -> Response {
    asset(
        "application/manifest+json",
        include_bytes!("../../assets/manifest.webmanifest"),
    )
}

pub(crate) async fn service_worker() -> Response {
    let paths: Vec<_> = crate::assets::offline_style_paths().collect();
    let paths = serde_json::to_string(&paths).expect("static asset paths are serializable");
    let script = include_str!("../../assets/sw.js").replace("/* OFFLINE_STYLES */ []", &paths);
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        script,
    )
        .into_response()
}

pub(crate) async fn icon_192() -> Response {
    asset(
        "image/png",
        include_bytes!("../../assets/install-icon-192.png"),
    )
}

pub(crate) async fn icon_512() -> Response {
    asset(
        "image/png",
        include_bytes!("../../assets/install-icon-512.png"),
    )
}

fn asset(content_type: &'static str, bytes: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        bytes,
    )
        .into_response()
}

#[derive(Template)]
#[template(path = "offline.html")]
struct OfflinePage {
    layout: Layout,
}

pub(crate) async fn offline() -> Response {
    ui::render(
        &OfflinePage {
            layout: Layout {
                noindex: true,
                ..Layout::public("Offline", "")
            },
        },
        false,
    )
}

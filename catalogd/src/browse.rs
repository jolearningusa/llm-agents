//! Read-only static browse page.
//!
//! Spec: `docs/specs/catalogd.md`, section "Browse page".
//! The HTML, CSS and built script are embedded in the binary. The request
//! path is never used to read a file.

use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::Response,
};

const INDEX_HTML: &str = include_str!("../browse/index.html");
const APP_JS: &str = include_str!("../browse/dist/app.js");
const APP_CSS: &str = include_str!("../browse/app.css");

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

pub async fn browse_index() -> Response {
    respond(StatusCode::OK, "text/html; charset=utf-8", INDEX_HTML)
}

pub async fn browse_asset(axum::extract::Path(asset): axum::extract::Path<String>) -> Response {
    match asset.as_str() {
        "app.js" => respond(StatusCode::OK, "text/javascript; charset=utf-8", APP_JS),
        "app.css" => respond(StatusCode::OK, "text/css; charset=utf-8", APP_CSS),
        _ => respond(
            StatusCode::NOT_FOUND,
            "application/json",
            r#"{"error":"not found"}"#,
        ),
    }
}

fn respond(status: StatusCode, content_type: &'static str, body: &'static str) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    response
}

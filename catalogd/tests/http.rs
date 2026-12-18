//! HTTP tests for slice C0, run against the router in-process.

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use catalogd::{Config, market_index_path, router};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn config_for(dir: &std::path::Path) -> Config {
    Config {
        addr: "127.0.0.1:0".into(),
        catalog_dir: dir.to_path_buf(),
    }
}

async fn get(config: &Config, uri: &str) -> (StatusCode, Option<String>, String) {
    let response = router(config)
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned());
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn healthz_reports_ok() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _, body) = get(&config_for(dir.path()), "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, r#"{"status":"ok"}"#);
}

#[tokio::test]
async fn serves_the_market_index_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let index = market_index_path(dir.path());
    std::fs::create_dir_all(index.parent().unwrap()).unwrap();
    let json = r#"{"format":1,"plugins":[]}"#;
    std::fs::write(&index, json).unwrap();

    let (status, content_type, body) = get(&config_for(dir.path()), "/index.json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("application/json"));
    assert_eq!(body, json);
}

#[tokio::test]
async fn missing_index_is_404_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _, body) = get(&config_for(dir.path()), "/index.json").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("catalog index not found"));
}

#[tokio::test]
async fn unknown_routes_are_404() {
    let dir = tempfile::tempdir().unwrap();
    let (status, _, _) = get(&config_for(dir.path()), "/sources").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

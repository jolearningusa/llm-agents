//! `catalogd`: the Agent OS catalog service.
//!
//! Spec: `docs/specs/catalogd.md` in this repository. Slice C0 serves only
//! `GET /healthz` and the DSH harness-plugin market index (`GET /index.json`);
//! later slices add the bearer-token API in the spec.

use std::path::{Path, PathBuf};

use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::json;

/// Runtime settings, read from the environment by [`Config::from_env`].
#[derive(Clone, Debug)]
pub struct Config {
    /// Address to listen on (`CATALOGD_ADDR`, default `0.0.0.0:8075`).
    pub addr: String,
    /// The server catalog folder, `<data>/catalog` on the host
    /// (`CATALOGD_CATALOG_DIR`, default `/data/catalog`).
    pub catalog_dir: PathBuf,
}

impl Config {
    pub const DEFAULT_ADDR: &'static str = "0.0.0.0:8075";
    pub const DEFAULT_CATALOG_DIR: &'static str = "/data/catalog";

    /// Builds the config from a variable lookup, so tests need not touch the
    /// process environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            addr: lookup("CATALOGD_ADDR").unwrap_or_else(|| Self::DEFAULT_ADDR.to_owned()),
            catalog_dir: lookup("CATALOGD_CATALOG_DIR")
                .unwrap_or_else(|| Self::DEFAULT_CATALOG_DIR.to_owned())
                .into(),
        }
    }

    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }
}

#[derive(Clone)]
struct AppState {
    catalog_dir: PathBuf,
}

/// The HTTP routes of `catalogd`.
pub fn router(config: &Config) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/index.json", get(market_index))
        .with_state(AppState {
            catalog_dir: config.catalog_dir.clone(),
        })
}

async fn healthz() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok" }))
}

/// Path of the generated DSH market index inside the catalog checkout.
pub fn market_index_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir.join("repo").join("catalog").join("index.json")
}

async fn market_index(State(state): State<AppState>) -> Response {
    let path = market_index_path(&state.catalog_dir);
    match tokio::fs::read(&path).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "catalog index not found" })),
        )
            .into_response(),
        Err(err) => {
            // Content-free log: the error kind only, never file contents.
            tracing::error!(kind = ?err.kind(), "reading market index failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults() {
        let config = Config::from_lookup(|_| None);
        assert_eq!(config.addr, "0.0.0.0:8075");
        assert_eq!(config.catalog_dir, PathBuf::from("/data/catalog"));
    }

    #[test]
    fn config_from_variables() {
        let config = Config::from_lookup(|key| match key {
            "CATALOGD_ADDR" => Some("127.0.0.1:9000".into()),
            "CATALOGD_CATALOG_DIR" => Some("/tmp/cat".into()),
            _ => None,
        });
        assert_eq!(config.addr, "127.0.0.1:9000");
        assert_eq!(config.catalog_dir, PathBuf::from("/tmp/cat"));
    }

    #[test]
    fn index_path_is_inside_the_checkout() {
        assert_eq!(
            market_index_path(Path::new("/data/catalog")),
            PathBuf::from("/data/catalog/repo/catalog/index.json")
        );
    }
}

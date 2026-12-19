//! `catalogd`: the Agent OS catalog service.
//!
//! Spec: `docs/specs/catalogd.md` in this repository.
//! - Slice C0: `GET /healthz` and `GET /index.json` (DSH market index).
//! - Slice C1a: `CATALOGD_TOKEN` bearer auth, gate identity headers,
//!   `CatalogEntry` v2 unified schema + v1 compatibility, Zone 1 + Zone 2
//!   loading and deduplication, `GET /entries`, `GET /entries/{*id}`, and
//!   `GET /registries`.
//! - Browse page: `GET /browse` serves a read-only static page that calls
//!   those read APIs. The page adds no admin action.

#![forbid(unsafe_code)]

pub mod auth;
mod browse;
pub mod catalog;
pub mod schema;

use std::path::{Path, PathBuf};

use axum::{
    Json, Router,
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    auth::authenticate,
    catalog::{EntryQuery, RegistryListResponse, load_unified_catalog},
};

/// Runtime settings, read from the environment by [`Config::from_env`].
#[derive(Clone, Debug)]
pub struct Config {
    /// Address to listen on (`CATALOGD_ADDR`, default `0.0.0.0:8075`).
    pub addr: String,
    /// The server catalog folder, `<data>/catalog` on the host
    /// (`CATALOGD_CATALOG_DIR`, default `/data/catalog`).
    pub catalog_dir: PathBuf,
    /// Bearer token required for every route except `/healthz` and `/index.json`
    /// (`CATALOGD_TOKEN`). Empty or unset fails closed on protected routes.
    pub token: Option<String>,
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
            token: lookup("CATALOGD_TOKEN").filter(|t| !t.is_empty()),
        }
    }

    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }
}

#[derive(Clone)]
struct AppState {
    catalog_dir: PathBuf,
    token: Option<String>,
}

/// The HTTP routes of `catalogd`.
pub fn router(config: &Config) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/index.json", get(market_index))
        .route("/browse", get(browse::browse_index))
        .route("/browse/", get(browse::browse_index))
        .route("/browse/{*asset}", get(browse::browse_asset))
        .route("/entries", get(list_entries))
        .route("/entries/{*id}", get(get_entry))
        .route("/registries", get(list_registries))
        .with_state(AppState {
            catalog_dir: config.catalog_dir.clone(),
            token: config.token.clone(),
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

#[derive(Debug, Default, Deserialize)]
struct EntriesQueryParams {
    kind: Option<String>,
    scope: Option<String>,
    lifecycle: Option<String>,
    trust: Option<String>,
    harness: Option<String>,
    hosting: Option<String>,
    source: Option<String>,
    q: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

async fn load_catalog_async(catalog_dir: PathBuf) -> Result<catalog::UnifiedCatalog, Response> {
    match tokio::task::spawn_blocking(move || load_unified_catalog(&catalog_dir)).await {
        Ok(Ok(cat)) => Ok(cat),
        Ok(Err(err)) => {
            tracing::error!(kind = ?err.kind, "loading unified catalog failed");
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response())
        }
        Err(_) => {
            tracing::error!("catalog loader task panicked");
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response())
        }
    }
}

async fn list_entries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<EntriesQueryParams>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(id) => id,
        Err(err) => return err.into_response(),
    };

    let cat = match load_catalog_async(state.catalog_dir).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };

    let query = EntryQuery {
        kind: params.kind,
        scope: params.scope,
        lifecycle: params.lifecycle,
        trust: params.trust,
        harness: params.harness,
        hosting: params.hosting,
        source: params.source,
        q: params.q,
        limit: params.limit,
        offset: params.offset,
    };

    match cat.query_entries(&caller, &query) {
        Ok(list) => (StatusCode::OK, Json(list)).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("invalid query parameter: {}", err.param) })),
        )
            .into_response(),
    }
}

async fn get_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };

    let cat = match load_catalog_async(state.catalog_dir).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };

    match cat.get_entry(&caller, &id) {
        Some(entry) => (StatusCode::OK, Json(entry.clone())).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "catalog entry not found" })),
        )
            .into_response(),
    }
}

async fn list_registries(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(err) = authenticate(&headers, state.token.as_deref()) {
        return err.into_response();
    }

    let cat = match load_catalog_async(state.catalog_dir).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };

    (
        StatusCode::OK,
        Json(RegistryListResponse {
            registries: cat.registries,
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults() {
        let config = Config::from_lookup(|_| None);
        assert_eq!(config.addr, "0.0.0.0:8075");
        assert_eq!(config.catalog_dir, PathBuf::from("/data/catalog"));
        assert_eq!(config.token, None);
    }

    #[test]
    fn config_from_variables() {
        let config = Config::from_lookup(|key| match key {
            "CATALOGD_ADDR" => Some("127.0.0.1:9000".into()),
            "CATALOGD_CATALOG_DIR" => Some("/tmp/cat".into()),
            "CATALOGD_TOKEN" => Some("secret-token".into()),
            _ => None,
        });
        assert_eq!(config.addr, "127.0.0.1:9000");
        assert_eq!(config.catalog_dir, PathBuf::from("/tmp/cat"));
        assert_eq!(config.token.as_deref(), Some("secret-token"));
    }

    #[test]
    fn empty_token_is_treated_as_unset() {
        let config = Config::from_lookup(|key| match key {
            "CATALOGD_TOKEN" => Some(String::new()),
            _ => None,
        });
        assert_eq!(config.token, None);
    }

    #[test]
    fn index_path_is_inside_the_checkout() {
        assert_eq!(
            market_index_path(Path::new("/data/catalog")),
            PathBuf::from("/data/catalog/repo/catalog/index.json")
        );
    }
}

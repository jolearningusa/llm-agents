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
//! - Slice C1b: per-person enable/disable, `.catalog-skills` links, and the
//!   non-admin install-request queue.

#![forbid(unsafe_code)]

pub mod auth;
mod browse;
pub mod catalog;
pub mod people;
pub mod requests;
pub mod schema;

use std::path::{Path, PathBuf};

use axum::{
    Json, Router,
    extract::{Path as AxumPath, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    auth::authenticate,
    catalog::{EntryQuery, RegistryListResponse, load_unified_catalog},
    people::{PeopleError, enabled_state, set_enabled},
    requests::{InstallRequestBody, RequestError, list_requests, submit_request},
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
    /// People homes (`CATALOGD_USERS_DIR`). When unset, enable/disable still
    /// writes `enabled.json` and skips `.catalog-skills` reconciliation.
    pub users_dir: Option<PathBuf>,
    /// Catalog path as seen inside a person's DSH container
    /// (`CATALOGD_MOUNT_ROOT`, default `/opt/agent-os/catalog`).
    pub mount_root: String,
}

impl Config {
    pub const DEFAULT_ADDR: &'static str = "0.0.0.0:8075";
    pub const DEFAULT_CATALOG_DIR: &'static str = "/data/catalog";
    pub const DEFAULT_MOUNT_ROOT: &'static str = "/opt/agent-os/catalog";

    /// Builds the config from a variable lookup, so tests need not touch the
    /// process environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            addr: lookup("CATALOGD_ADDR").unwrap_or_else(|| Self::DEFAULT_ADDR.to_owned()),
            catalog_dir: lookup("CATALOGD_CATALOG_DIR")
                .unwrap_or_else(|| Self::DEFAULT_CATALOG_DIR.to_owned())
                .into(),
            token: lookup("CATALOGD_TOKEN").filter(|t| !t.is_empty()),
            users_dir: lookup("CATALOGD_USERS_DIR")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
            mount_root: lookup("CATALOGD_MOUNT_ROOT")
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| Self::DEFAULT_MOUNT_ROOT.to_owned()),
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
    users_dir: Option<PathBuf>,
    mount_root: String,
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
        .route("/people/{id}/enable", post(enable_skill))
        .route("/people/{id}/disable", post(disable_skill))
        .route("/people/{id}/enabled", get(get_enabled))
        .route(
            "/people/{id}/skills/{name}",
            post(enable_skill_alias).delete(disable_skill_alias),
        )
        .route("/requests", post(create_request).get(get_requests))
        .with_state(AppState {
            catalog_dir: config.catalog_dir.clone(),
            token: config.token.clone(),
            users_dir: config.users_dir.clone(),
            mount_root: config.mount_root.clone(),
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

#[derive(Debug, Deserialize)]
struct EnableBody {
    name: String,
}

fn people_error(err: PeopleError) -> Response {
    match err {
        PeopleError::Forbidden => {
            (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response()
        }
        PeopleError::InvalidId => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid person id" })),
        )
            .into_response(),
        PeopleError::InvalidName => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid skill name" })),
        )
            .into_response(),
        PeopleError::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "catalog entry not found" })),
        )
            .into_response(),
        PeopleError::Unavailable(kind) => {
            tracing::error!(kind = ?kind, "person catalog state unavailable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response()
        }
    }
}

fn request_error(err: RequestError) -> Response {
    match err {
        RequestError::Forbidden => {
            (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response()
        }
        RequestError::Invalid => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid request" })),
        )
            .into_response(),
        RequestError::NotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "catalog entry not found" })),
        )
            .into_response(),
        RequestError::AlreadyInstalled => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "already installed" })),
        )
            .into_response(),
        RequestError::NotRequestable => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "entry is not requestable" })),
        )
            .into_response(),
        RequestError::Unavailable(kind) => {
            tracing::error!(kind = ?kind, "install request queue unavailable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response()
        }
    }
}

async fn enable_skill(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<EnableBody>,
) -> Response {
    set_skill_enabled(state, headers, id, body.name, true).await
}

async fn disable_skill(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<EnableBody>,
) -> Response {
    set_skill_enabled(state, headers, id, body.name, false).await
}

async fn enable_skill_alias(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((id, name)): AxumPath<(String, String)>,
) -> Response {
    set_skill_enabled(state, headers, id, name, true).await
}

async fn disable_skill_alias(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((id, name)): AxumPath<(String, String)>,
) -> Response {
    set_skill_enabled(state, headers, id, name, false).await
}

async fn set_skill_enabled(
    state: AppState,
    headers: HeaderMap,
    id: String,
    name: String,
    enable: bool,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let cat = match load_catalog_async(state.catalog_dir.clone()).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let catalog_dir = state.catalog_dir.clone();
    let users_dir = state.users_dir.clone();
    let mount_root = state.mount_root.clone();
    match tokio::task::spawn_blocking(move || {
        set_enabled(
            &catalog_dir,
            users_dir.as_deref(),
            &mount_root,
            &caller,
            &id,
            &name,
            enable,
            &cat,
        )
    })
    .await
    {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(err)) => people_error(err),
        Err(_) => {
            tracing::error!("enable/disable task panicked");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response()
        }
    }
}

async fn get_enabled(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let cat = match load_catalog_async(state.catalog_dir.clone()).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || enabled_state(&catalog_dir, &caller, &id, &cat)).await
    {
        Ok(Ok(state)) => (StatusCode::OK, Json(state)).into_response(),
        Ok(Err(err)) => people_error(err),
        Err(_) => {
            tracing::error!("enabled-state task panicked");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response()
        }
    }
}

async fn create_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<InstallRequestBody>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let cat = match load_catalog_async(state.catalog_dir.clone()).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || submit_request(&catalog_dir, &caller, &cat, &body))
        .await
    {
        Ok(Ok((req, created))) => {
            let status = if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (status, Json(req)).into_response()
        }
        Ok(Err(err)) => request_error(err),
        Err(_) => {
            tracing::error!("install-request task panicked");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response()
        }
    }
}

async fn get_requests(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || list_requests(&catalog_dir, &caller)).await {
        Ok(Ok(list)) => (StatusCode::OK, Json(list)).into_response(),
        Ok(Err(err)) => request_error(err),
        Err(_) => {
            tracing::error!("list-requests task panicked");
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
        assert_eq!(config.token, None);
        assert_eq!(config.users_dir, None);
        assert_eq!(config.mount_root, "/opt/agent-os/catalog");
    }

    #[test]
    fn config_from_variables() {
        let config = Config::from_lookup(|key| match key {
            "CATALOGD_ADDR" => Some("127.0.0.1:9000".into()),
            "CATALOGD_CATALOG_DIR" => Some("/tmp/cat".into()),
            "CATALOGD_TOKEN" => Some("secret-token".into()),
            "CATALOGD_USERS_DIR" => Some("/tmp/users".into()),
            "CATALOGD_MOUNT_ROOT" => Some("/opt/catalog".into()),
            _ => None,
        });
        assert_eq!(config.addr, "127.0.0.1:9000");
        assert_eq!(config.catalog_dir, PathBuf::from("/tmp/cat"));
        assert_eq!(config.token.as_deref(), Some("secret-token"));
        assert_eq!(config.users_dir, Some(PathBuf::from("/tmp/users")));
        assert_eq!(config.mount_root, "/opt/catalog");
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

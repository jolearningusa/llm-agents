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
//! - Slice C2: admin source registry, discovery sync, pinned install, updates,
//!   upgrade, and rollback.
//! - Slice C3: Path B team publishing with immutable revisions, quarantine of
//!   hooks/MCP, and the git-backed clash rule.

#![forbid(unsafe_code)]

pub mod auth;
mod browse;
pub mod catalog;
mod git;
pub mod people;
pub mod requests;
pub mod schema;
pub mod sources;
pub mod sync;
pub mod teams;
mod unpack;

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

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
    requests::{
        DenyBody, InstallRequestBody, RequestError, deny_request, list_requests, submit_request,
    },
    sources::{
        ApproveBody, InstallBody, RegisterSourceBody, Runtime, SourceError, UpgradeBody,
        approve_request, delete_source, install_plugin, list_source_plugins, list_sources,
        list_updates, refresh_id, register_source, require_admin, rollback_plugin, upgrade_plugin,
    },
    teams::{
        PublishBody, TeamError, VersionBody, approve_plugin, list_plugins, publish_plugin,
        rollback_plugin as rollback_team_plugin, unpublish_plugin,
    },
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
    /// Plugin unpacker (`CATALOGD_UNPACKER`).
    pub unpacker: PathBuf,
    /// How often sources and registries are refreshed (`CATALOGD_REFRESH_INTERVAL`).
    pub refresh_interval: Duration,
}

impl Config {
    pub const DEFAULT_ADDR: &'static str = "0.0.0.0:8075";
    pub const DEFAULT_CATALOG_DIR: &'static str = "/data/catalog";
    pub const DEFAULT_MOUNT_ROOT: &'static str = "/opt/agent-os/catalog";
    pub const DEFAULT_UNPACKER: &'static str = "/opt/agent-os/scripts/unpack_plugins.py";
    pub const DEFAULT_REFRESH_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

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
            unpacker: lookup("CATALOGD_UNPACKER")
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| Self::DEFAULT_UNPACKER.to_owned())
                .into(),
            refresh_interval: lookup("CATALOGD_REFRESH_INTERVAL")
                .as_deref()
                .and_then(parse_refresh_interval)
                .unwrap_or(Self::DEFAULT_REFRESH_INTERVAL),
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
    unpacker: PathBuf,
}

fn parse_refresh_interval(raw: &str) -> Option<Duration> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(hours) = raw.strip_suffix('h') {
        return hours
            .parse::<u64>()
            .ok()
            .map(|n| Duration::from_secs(n * 3600));
    }
    if let Some(mins) = raw.strip_suffix('m') {
        return mins
            .parse::<u64>()
            .ok()
            .map(|n| Duration::from_secs(n * 60));
    }
    if let Some(secs) = raw.strip_suffix('s') {
        return secs.parse::<u64>().ok().map(Duration::from_secs);
    }
    raw.parse::<u64>().ok().map(Duration::from_secs)
}

/// Periodic C2 refresh used by `main`. Failures are logged and skipped.
pub async fn refresh_loop(config: Config) {
    loop {
        sources::refresh_all(config.catalog_dir.clone()).await;
        tokio::time::sleep(config.refresh_interval).await;
    }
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
        .route("/requests/{id}/approve", post(approve_request_route))
        .route("/requests/{id}/deny", post(deny_request_route))
        .route("/sources", get(get_sources).post(post_source))
        .route("/sources/{id}", axum::routing::delete(delete_source_route))
        .route("/sources/{id}/refresh", post(refresh_source))
        .route("/sources/{id}/plugins", get(get_source_plugins))
        .route("/sources/{id}/install", post(install_source_plugin))
        .route("/updates", get(get_updates))
        .route("/plugins/{name}/upgrade", post(upgrade_installed))
        .route("/plugins/{name}/rollback", post(rollback_installed))
        .route(
            "/teams/{team}/plugins",
            get(get_team_plugins).post(post_team_plugin),
        )
        .route(
            "/teams/{team}/plugins/{name}",
            axum::routing::put(put_team_plugin).delete(delete_team_plugin),
        )
        .route(
            "/teams/{team}/plugins/{name}/rollback",
            post(rollback_team_plugin_route),
        )
        .route(
            "/teams/{team}/plugins/{name}/approve",
            post(approve_team_plugin_route),
        )
        .with_state(AppState {
            catalog_dir: config.catalog_dir.clone(),
            token: config.token.clone(),
            users_dir: config.users_dir.clone(),
            mount_root: config.mount_root.clone(),
            unpacker: config.unpacker.clone(),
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
        RequestError::AlreadyDecided => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "request already decided" })),
        )
            .into_response(),
        RequestError::RequestNotFound => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "request not found" })),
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

fn source_error(err: SourceError) -> Response {
    match err {
        SourceError::Forbidden => {
            (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response()
        }
        SourceError::Invalid => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid request" })),
        )
            .into_response(),
        SourceError::NotFound => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        SourceError::Duplicate => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "source already exists" })),
        )
            .into_response(),
        SourceError::Confirmation(payload) => (StatusCode::CONFLICT, Json(payload)).into_response(),
        SourceError::NotInstallable => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "not installable" })),
        )
            .into_response(),
        SourceError::NameTaken => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "name already installed" })),
        )
            .into_response(),
        SourceError::Request(err) => request_error(err),
        SourceError::UnpackFailed => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unpack failed" })),
        )
            .into_response(),
        SourceError::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "catalog unavailable" })),
        )
            .into_response(),
    }
}

async fn admin_caller(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<crate::auth::CallerIdentity, Response> {
    let caller =
        authenticate(headers, state.token.as_deref()).map_err(IntoResponse::into_response)?;
    require_admin(&caller).map_err(source_error)?;
    Ok(caller)
}

async fn get_sources(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = admin_caller(&state, &headers).await {
        return resp;
    }
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || list_sources(&catalog_dir)).await {
        Ok(Ok(file)) => (StatusCode::OK, Json(file)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn post_source(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterSourceBody>,
) -> Response {
    if let Err(resp) = admin_caller(&state, &headers).await {
        return resp;
    }
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || register_source(&catalog_dir, &body)).await {
        Ok(Ok(record)) => (StatusCode::CREATED, Json(record)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn delete_source_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(resp) = admin_caller(&state, &headers).await {
        return resp;
    }
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || delete_source(&catalog_dir, &id)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn refresh_source(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(resp) = admin_caller(&state, &headers).await {
        return resp;
    }
    let catalog_dir = state.catalog_dir.clone();
    let unpacker = state.unpacker.clone();
    let mount_root = state.mount_root.clone();
    let rt = Runtime {
        catalog_dir: &catalog_dir,
        unpacker: &unpacker,
        mount_root: &mount_root,
    };
    match refresh_id(&rt, &id).await {
        Ok(body) => (StatusCode::OK, Json(body)).into_response(),
        Err(err) => source_error(err),
    }
}

async fn get_source_plugins(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if let Err(resp) = admin_caller(&state, &headers).await {
        return resp;
    }
    let catalog_dir = state.catalog_dir.clone();
    let unpacker = state.unpacker.clone();
    let mount_root = state.mount_root.clone();
    match tokio::task::spawn_blocking(move || {
        let rt = Runtime {
            catalog_dir: &catalog_dir,
            unpacker: &unpacker,
            mount_root: &mount_root,
        };
        list_source_plugins(&rt, &id)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn install_source_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<InstallBody>,
) -> Response {
    let caller = match admin_caller(&state, &headers).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let catalog_dir = state.catalog_dir.clone();
    let unpacker = state.unpacker.clone();
    let mount_root = state.mount_root.clone();
    match tokio::task::spawn_blocking(move || {
        let rt = Runtime {
            catalog_dir: &catalog_dir,
            unpacker: &unpacker,
            mount_root: &mount_root,
        };
        install_plugin(&rt, &caller, &id, &body)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn approve_request_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ApproveBody>,
) -> Response {
    let caller = match admin_caller(&state, &headers).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match tokio::task::spawn_blocking(move || {
        let rt = Runtime {
            catalog_dir: &state.catalog_dir,
            unpacker: &state.unpacker,
            mount_root: &state.mount_root,
        };
        approve_request(&rt, &caller, &id, &body)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn deny_request_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<DenyBody>,
) -> Response {
    let caller = match admin_caller(&state, &headers).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    match tokio::task::spawn_blocking(move || deny_request(&state.catalog_dir, &caller, &id, &body))
        .await
    {
        Ok(Ok(req)) => (StatusCode::OK, Json(req)).into_response(),
        Ok(Err(err)) => request_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn get_updates(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(resp) = admin_caller(&state, &headers).await {
        return resp;
    }
    let catalog_dir = state.catalog_dir.clone();
    let unpacker = state.unpacker.clone();
    let mount_root = state.mount_root.clone();
    match tokio::task::spawn_blocking(move || {
        let rt = Runtime {
            catalog_dir: &catalog_dir,
            unpacker: &unpacker,
            mount_root: &mount_root,
        };
        list_updates(&rt)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn upgrade_installed(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<UpgradeBody>,
) -> Response {
    let caller = match admin_caller(&state, &headers).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let catalog_dir = state.catalog_dir.clone();
    let unpacker = state.unpacker.clone();
    let mount_root = state.mount_root.clone();
    match tokio::task::spawn_blocking(move || {
        let rt = Runtime {
            catalog_dir: &catalog_dir,
            unpacker: &unpacker,
            mount_root: &mount_root,
        };
        upgrade_plugin(&rt, &caller, &name, &body)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

async fn rollback_installed(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(name): AxumPath<String>,
) -> Response {
    let caller = match admin_caller(&state, &headers).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let catalog_dir = state.catalog_dir.clone();
    let unpacker = state.unpacker.clone();
    let mount_root = state.mount_root.clone();
    match tokio::task::spawn_blocking(move || {
        let rt = Runtime {
            catalog_dir: &catalog_dir,
            unpacker: &unpacker,
            mount_root: &mount_root,
        };
        rollback_plugin(&rt, &caller, &name)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => source_error(err),
        Err(_) => source_error(SourceError::Unavailable),
    }
}

fn team_error(err: TeamError) -> Response {
    match err {
        TeamError::Forbidden => {
            (StatusCode::FORBIDDEN, Json(json!({ "error": "forbidden" }))).into_response()
        }
        TeamError::NotFound => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
        }
        TeamError::Invalid => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid request" })),
        )
            .into_response(),
        TeamError::Exists => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "plugin already exists" })),
        )
            .into_response(),
        TeamError::Clash => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "name clashes with a git-backed entry" })),
        )
            .into_response(),
        TeamError::NotQuarantined => (
            StatusCode::CONFLICT,
            Json(json!({ "error": "revision is not quarantined" })),
        )
            .into_response(),
        TeamError::Unavailable => {
            tracing::error!("team plugin store unavailable");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "catalog unavailable" })),
            )
                .into_response()
        }
    }
}

async fn get_team_plugins(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(team): AxumPath<String>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || list_plugins(&catalog_dir, &caller, &team)).await {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => team_error(err),
        Err(_) => team_error(TeamError::Unavailable),
    }
}

async fn post_team_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath(team): AxumPath<String>,
    Json(body): Json<PublishBody>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || {
        publish_plugin(&catalog_dir, &caller, &team, &body, None)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::CREATED, Json(body)).into_response(),
        Ok(Err(err)) => team_error(err),
        Err(_) => team_error(TeamError::Unavailable),
    }
}

async fn put_team_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((team, name)): AxumPath<(String, String)>,
    Json(body): Json<PublishBody>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || {
        publish_plugin(&catalog_dir, &caller, &team, &body, Some(&name))
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => team_error(err),
        Err(_) => team_error(TeamError::Unavailable),
    }
}

async fn delete_team_plugin(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((team, name)): AxumPath<(String, String)>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || unpublish_plugin(&catalog_dir, &caller, &team, &name))
        .await
    {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(err)) => team_error(err),
        Err(_) => team_error(TeamError::Unavailable),
    }
}

async fn rollback_team_plugin_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((team, name)): AxumPath<(String, String)>,
    Json(body): Json<VersionBody>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let catalog_dir = state.catalog_dir.clone();
    match tokio::task::spawn_blocking(move || {
        rollback_team_plugin(&catalog_dir, &caller, &team, &name, &body)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => team_error(err),
        Err(_) => team_error(TeamError::Unavailable),
    }
}

async fn approve_team_plugin_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    AxumPath((team, name)): AxumPath<(String, String)>,
    body: Option<Json<VersionBody>>,
) -> Response {
    let caller = match authenticate(&headers, state.token.as_deref()) {
        Ok(c) => c,
        Err(err) => return err.into_response(),
    };
    let catalog_dir = state.catalog_dir.clone();
    let body = body.map(|Json(b)| b).unwrap_or_default();
    match tokio::task::spawn_blocking(move || {
        approve_plugin(&catalog_dir, &caller, &team, &name, &body)
    })
    .await
    {
        Ok(Ok(body)) => (StatusCode::OK, Json(body)).into_response(),
        Ok(Err(err)) => team_error(err),
        Err(_) => team_error(TeamError::Unavailable),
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
        assert_eq!(
            config.unpacker,
            PathBuf::from("/opt/agent-os/scripts/unpack_plugins.py")
        );
        assert_eq!(config.refresh_interval, Duration::from_secs(6 * 60 * 60));
    }

    #[test]
    fn config_from_variables() {
        let config = Config::from_lookup(|key| match key {
            "CATALOGD_ADDR" => Some("127.0.0.1:9000".into()),
            "CATALOGD_CATALOG_DIR" => Some("/tmp/cat".into()),
            "CATALOGD_TOKEN" => Some("secret-token".into()),
            "CATALOGD_USERS_DIR" => Some("/tmp/users".into()),
            "CATALOGD_MOUNT_ROOT" => Some("/opt/catalog".into()),
            "CATALOGD_UNPACKER" => Some("/tmp/unpack.py".into()),
            "CATALOGD_REFRESH_INTERVAL" => Some("30m".into()),
            _ => None,
        });
        assert_eq!(config.addr, "127.0.0.1:9000");
        assert_eq!(config.catalog_dir, PathBuf::from("/tmp/cat"));
        assert_eq!(config.token.as_deref(), Some("secret-token"));
        assert_eq!(config.users_dir, Some(PathBuf::from("/tmp/users")));
        assert_eq!(config.mount_root, "/opt/catalog");
        assert_eq!(config.unpacker, PathBuf::from("/tmp/unpack.py"));
        assert_eq!(config.refresh_interval, Duration::from_secs(30 * 60));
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

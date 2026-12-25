//! C2 source registry, pinned install, updates, upgrade, and rollback.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    auth::CallerIdentity,
    catalog::load_unified_catalog,
    git::{self, GitError},
    requests::{RequestError, mark_requests_installed, pending_request, rfc3339_now},
    schema::{
        CatalogEntry, DefaultFor, ItemKind, Lifecycle, Origin, RegistryConfig, SourceType,
        TrustTier, fill_compatibility, is_valid_kebab_name,
    },
    sync::{self, SyncError},
    unpack::{self, UnpackError},
};

/// Serializes installs within this process.
static INSTALL_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceRecord {
    pub id: String,
    pub url: String,
    #[serde(default = "default_ref")]
    pub r#ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default = "default_source_type")]
    pub source_type: SourceType,
    #[serde(default)]
    pub trust_ceiling: TrustTier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

fn default_ref() -> String {
    "main".to_owned()
}
fn default_scope() -> String {
    "platform".to_owned()
}
fn default_source_type() -> SourceType {
    SourceType::GitPlugins
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstallRecord {
    pub name: String,
    pub entry_id: String,
    pub source_id: String,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub installed_by: String,
    pub installed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_commit: Option<String>,
    #[serde(default)]
    pub kind: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SourcesFile {
    #[serde(default)]
    pub sources: Vec<SourceRecord>,
    #[serde(default)]
    pub installs: Vec<InstallRecord>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct InstalledFile {
    #[serde(default)]
    entries: Vec<CatalogEntry>,
}

#[derive(Debug, Deserialize)]
pub struct RegisterSourceBody {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub r#ref: Option<String>,
    #[serde(default)]
    pub subpath: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub source_type: Option<SourceType>,
    #[serde(default)]
    pub trust_ceiling: Option<TrustTier>,
    #[serde(default)]
    pub auth_env: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct InstallBody {
    #[serde(default)]
    pub plugin: Option<String>,
    #[serde(default)]
    pub entry_id: Option<String>,
    #[serde(default)]
    pub distribution_id: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub pinned_ref: Option<String>,
    #[serde(default)]
    pub default_for: Option<DefaultFor>,
    #[serde(default)]
    pub confirm_hooks: Option<bool>,
}

/// Body of `POST /requests/{id}/approve`.
#[derive(Debug, Default, Deserialize)]
pub struct ApproveBody {
    /// The commit the admin reviewed. Required with `confirm_hooks`.
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub confirm_hooks: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpgradeBody {
    pub commit: String,
    #[serde(default)]
    pub confirm_hooks: Option<bool>,
}

#[derive(Debug)]
pub enum SourceError {
    Forbidden,
    Invalid,
    NotFound,
    Duplicate,
    Confirmation(Value),
    /// The entry has no plugin or skill folder this server can install.
    NotInstallable,
    /// An installed plugin from another source already uses the name.
    NameTaken,
    Request(RequestError),
    UnpackFailed,
    Unavailable,
}

pub struct Runtime<'a> {
    pub catalog_dir: &'a Path,
    pub unpacker: &'a Path,
    pub mount_root: &'a str,
}

fn sources_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir.join("sources.json")
}

fn installed_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir.join("installed.json")
}

fn load_sources(catalog_dir: &Path) -> Result<SourcesFile, SourceError> {
    match fs::read(sources_path(catalog_dir)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
            tracing::warn!("sources.json is malformed");
            SourceError::Unavailable
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(SourcesFile::default()),
        Err(err) => {
            tracing::error!(kind = ?err.kind(), "reading sources.json failed");
            Err(SourceError::Unavailable)
        }
    }
}

fn save_json(path: &Path, tmp: &Path, value: &impl Serialize) -> Result<(), SourceError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| SourceError::Unavailable)?;
    }
    let body = serde_json::to_vec_pretty(value).map_err(|_| SourceError::Unavailable)?;
    fs::write(tmp, body).map_err(|_| SourceError::Unavailable)?;
    fs::rename(tmp, path).map_err(|_| SourceError::Unavailable)?;
    Ok(())
}

fn save_sources(catalog_dir: &Path, file: &SourcesFile) -> Result<(), SourceError> {
    save_json(
        &sources_path(catalog_dir),
        &catalog_dir.join("sources.json.tmp"),
        file,
    )
}

fn load_installed(catalog_dir: &Path) -> Result<InstalledFile, SourceError> {
    match fs::read(installed_path(catalog_dir)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| SourceError::Unavailable),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(InstalledFile::default()),
        Err(_) => Err(SourceError::Unavailable),
    }
}

fn save_installed(catalog_dir: &Path, file: &InstalledFile) -> Result<(), SourceError> {
    save_json(
        &installed_path(catalog_dir),
        &catalog_dir.join("installed.json.tmp"),
        file,
    )
}

pub fn require_admin(caller: &CallerIdentity) -> Result<&str, SourceError> {
    if !caller.is_admin {
        return Err(SourceError::Forbidden);
    }
    caller.user.as_deref().ok_or(SourceError::Forbidden)
}

fn valid_scope(scope: &str) -> bool {
    if scope == "platform" {
        return true;
    }
    scope.strip_prefix("team:").is_some_and(is_valid_kebab_name)
}

fn valid_auth_env(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('A'..='Z' | 'a'..='z' | '_'))
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 128
}

fn valid_subpath(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\0')
        && !path.split('/').any(|p| p == ".." || p == ".")
}

pub fn list_sources(catalog_dir: &Path) -> Result<SourcesFile, SourceError> {
    load_sources(catalog_dir)
}

pub fn register_source(
    catalog_dir: &Path,
    body: &RegisterSourceBody,
) -> Result<SourceRecord, SourceError> {
    if !is_valid_kebab_name(&body.id) {
        return Err(SourceError::Invalid);
    }
    if !git::is_allowed_url(&body.url) {
        return Err(SourceError::Invalid);
    }
    if let Some(sub) = body.subpath.as_deref()
        && !valid_subpath(sub)
    {
        return Err(SourceError::Invalid);
    }
    let scope = body.scope.clone().unwrap_or_else(default_scope);
    if !valid_scope(&scope) {
        return Err(SourceError::Invalid);
    }
    if let Some(env) = body.auth_env.as_deref()
        && !valid_auth_env(env)
    {
        return Err(SourceError::Invalid);
    }
    let registries = sync::load_registries(catalog_dir);
    if registries.iter().any(|r| r.id == body.id) {
        return Err(SourceError::Duplicate);
    }
    let mut file = load_sources(catalog_dir)?;
    if file.sources.iter().any(|s| s.id == body.id) {
        return Err(SourceError::Duplicate);
    }
    let record = SourceRecord {
        id: body.id.clone(),
        url: body.url.clone(),
        r#ref: body
            .r#ref
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(default_ref),
        subpath: body.subpath.clone().filter(|s| !s.is_empty()),
        scope,
        source_type: body.source_type.unwrap_or(SourceType::GitPlugins),
        trust_ceiling: body.trust_ceiling.unwrap_or(TrustTier::CommunityUnverified),
        auth_env: body.auth_env.clone().filter(|s| !s.is_empty()),
        last_fetched_at: None,
        last_commit: None,
        last_error: None,
    };
    tracing::info!(source = %record.id, "registered catalog source");
    file.sources.push(record.clone());
    save_sources(catalog_dir, &file)?;
    Ok(record)
}

pub fn delete_source(catalog_dir: &Path, id: &str) -> Result<(), SourceError> {
    if !is_valid_kebab_name(id) {
        return Err(SourceError::Invalid);
    }
    let mut file = load_sources(catalog_dir)?;
    let before = file.sources.len();
    file.sources.retain(|s| s.id != id);
    if file.sources.len() == before {
        return Err(SourceError::NotFound);
    }
    save_sources(catalog_dir, &file)?;
    let mirror = git::mirror_path(catalog_dir, id);
    if mirror.exists() {
        let _ = fs::remove_dir_all(&mirror);
    }
    tracing::info!(source = id, "removed catalog source");
    Ok(())
}

fn set_source_status(
    catalog_dir: &Path,
    id: &str,
    commit: Option<String>,
    error: Option<String>,
) -> Result<(), SourceError> {
    let mut file = load_sources(catalog_dir)?;
    if let Some(src) = file.sources.iter_mut().find(|s| s.id == id) {
        src.last_fetched_at = Some(rfc3339_now());
        if let Some(c) = commit {
            src.last_commit = Some(c);
        }
        src.last_error = error;
        save_sources(catalog_dir, &file)?;
    }
    Ok(())
}

pub async fn refresh_id(rt: &Runtime<'_>, id: &str) -> Result<Value, SourceError> {
    if !is_valid_kebab_name(id) {
        return Err(SourceError::Invalid);
    }
    let file = load_sources(rt.catalog_dir)?;
    if let Some(src) = file.sources.iter().find(|s| s.id == id).cloned() {
        let catalog_dir = rt.catalog_dir.to_path_buf();
        let result = tokio::task::spawn_blocking({
            let catalog_dir = catalog_dir.clone();
            let src = src.clone();
            move || {
                sync::sync_custom_git_source(
                    &catalog_dir,
                    &src.id,
                    &src.url,
                    &src.r#ref,
                    src.auth_env.as_deref(),
                    src.trust_ceiling,
                )
            }
        })
        .await
        .map_err(|_| SourceError::Unavailable)?;
        match result {
            Ok(commit) => {
                set_source_status(rt.catalog_dir, id, Some(commit.clone()), None)?;
                return Ok(json!({ "id": id, "commit": commit }));
            }
            Err(_) => {
                set_source_status(rt.catalog_dir, id, None, Some("fetch failed".to_owned()))?;
                return Err(SourceError::Unavailable);
            }
        }
    }

    let registries = sync::load_registries(rt.catalog_dir);
    if let Some(registry) = sync::find_registry(&registries, id) {
        match sync::sync_registry(rt.catalog_dir, registry).await {
            Ok(()) => return Ok(json!({ "id": id, "synced": true })),
            Err(SyncError::Unavailable | SyncError::Failed) => {
                return Err(SourceError::Unavailable);
            }
        }
    }
    Err(SourceError::NotFound)
}

pub async fn refresh_all(catalog_dir: PathBuf) {
    let file = load_sources(&catalog_dir).unwrap_or_default();
    for src in file.sources {
        let rt_unpacker = PathBuf::from("/");
        let rt = Runtime {
            catalog_dir: &catalog_dir,
            unpacker: &rt_unpacker,
            mount_root: "/",
        };
        if refresh_id(&rt, &src.id).await.is_err() {
            tracing::warn!(source = %src.id, "periodic source refresh failed");
        }
    }
    sync::sync_enabled_registries(&catalog_dir).await;
}

fn install_for<'a>(file: &'a SourcesFile, name: &str) -> Option<&'a InstallRecord> {
    file.installs.iter().find(|i| i.name == name)
}

pub fn list_source_plugins(rt: &Runtime<'_>, id: &str) -> Result<Value, SourceError> {
    if !is_valid_kebab_name(id) {
        return Err(SourceError::Invalid);
    }
    let file = load_sources(rt.catalog_dir)?;
    if let Some(src) = file.sources.iter().find(|s| s.id == id) {
        let mirror = git::mirror_path(rt.catalog_dir, id);
        if !mirror.join("HEAD").is_file() {
            git::ensure_mirror(rt.catalog_dir, id, &src.url, src.auth_env.as_deref())
                .map_err(|_: GitError| SourceError::Unavailable)?;
        }
        let commit = src
            .last_commit
            .clone()
            .or_else(|| git::resolve_ref(&mirror, &src.r#ref).ok())
            .ok_or(SourceError::Unavailable)?;
        let work = rt.catalog_dir.join(".browse-work").join(id);
        git::checkout_commit(&mirror, &commit, &work).map_err(|_| SourceError::Unavailable)?;
        let mut plugins = Vec::new();
        collect_browse_items(
            &work,
            &work,
            src.subpath.as_deref(),
            &commit,
            &file,
            &mut plugins,
        );
        let _ = fs::remove_dir_all(&work);
        return Ok(json!({ "plugins": plugins }));
    }

    if let Some(snapshot) = sync::read_snapshot(rt.catalog_dir, id) {
        let plugins: Vec<Value> = snapshot
            .entries
            .iter()
            .map(|entry| {
                let installed = install_for(&file, &entry.slug);
                json!({
                    "name": entry.slug,
                    "entry_id": entry.id,
                    "description": entry.description,
                    "contents": {
                        "skills": entry.components.skills,
                        "hooks": entry.components.hooks.count,
                        "mcp": entry.components.mcp_servers,
                    },
                    "latest_commit": entry.sources.first().and_then(|s| s.latest_ref.clone()),
                    "installed": installed.is_some(),
                    "pinned_commit": installed.map(|i| i.commit.clone()),
                })
            })
            .collect();
        return Ok(json!({ "plugins": plugins }));
    }

    let registries = sync::load_registries(rt.catalog_dir);
    if sync::find_registry(&registries, id).is_some() {
        return Ok(json!({ "plugins": [] }));
    }
    Err(SourceError::NotFound)
}

fn collect_browse_items(
    root: &Path,
    dir: &Path,
    subpath: Option<&str>,
    commit: &str,
    file: &SourcesFile,
    out: &mut Vec<Value>,
) {
    let start = match subpath {
        Some(sub) if !sub.is_empty() && dir == root => root.join(sub),
        _ => dir.to_path_buf(),
    };
    let Ok(read) = fs::read_dir(&start) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        let is_item = path.join(".claude-plugin").join("plugin.json").is_file()
            || path.join(".codex-plugin").join("plugin.json").is_file()
            || path.join("plugin.json").is_file()
            || path.join("SKILL.md").is_file();
        if is_item && is_valid_kebab_name(name) {
            let installed = install_for(file, name);
            out.push(json!({
                "name": name,
                "description": unpack::plugin_description(&path),
                "contents": unpack::summarize_plugin(&path),
                "latest_commit": commit,
                "installed": installed.is_some(),
                "pinned_commit": installed.map(|i| i.commit.clone()),
            }));
            continue;
        }
        collect_browse_items(root, &path, None, commit, file, out);
    }
}

fn pin_from_body(body: &InstallBody) -> Result<String, SourceError> {
    let pin = body
        .commit
        .as_deref()
        .or(body.pinned_ref.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(SourceError::Invalid)?;
    if !git::is_commit_sha(pin) {
        return Err(SourceError::Invalid);
    }
    Ok(pin.to_ascii_lowercase())
}

fn plugin_name_from_body(body: &InstallBody) -> Result<String, SourceError> {
    if let Some(plugin) = body
        .plugin
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !is_valid_kebab_name(plugin) {
            return Err(SourceError::Invalid);
        }
        return Ok(plugin.to_owned());
    }
    if let Some(entry_id) = body.entry_id.as_deref()
        && let Some(slug) = entry_id.rsplit('/').next()
        && is_valid_kebab_name(slug)
    {
        return Ok(slug.to_owned());
    }
    Err(SourceError::Invalid)
}

/// A checked-out commit with the plugin or skill found in it.
struct Checkout {
    work: PathBuf,
    plugin_dir: Option<PathBuf>,
    scope: String,
    entry_id: Option<String>,
}

fn checkout_custom(
    rt: &Runtime<'_>,
    src: &SourceRecord,
    name: &str,
    commit: &str,
) -> Result<Checkout, SourceError> {
    let mirror = git::ensure_mirror(rt.catalog_dir, &src.id, &src.url, src.auth_env.as_deref())
        .map_err(|_| SourceError::Unavailable)?;
    let work = rt.catalog_dir.join(".install-work").join(&src.id);
    git::checkout_commit(&mirror, commit, &work).map_err(|_| SourceError::NotFound)?;
    Ok(Checkout {
        plugin_dir: unpack::find_plugin_dir(&work, name, src.subpath.as_deref()),
        work,
        scope: src.scope.clone(),
        entry_id: None,
    })
}

/// Mirror folder of a plugin that a registry lists from another repo. Source
/// ids are kebab-case, so the dots keep it apart from every source's mirror.
fn external_mirror_id(registry_id: &str, name: &str) -> String {
    format!("ext.{registry_id}.{name}")
}

/// The git URL of a repo named in a registry. `owner/name` is GitHub. Only a
/// registry that is itself a local mirror may point at local repos.
fn external_repo_url(registry_url: &str, repo: &str) -> Option<String> {
    if repo.starts_with("https://") {
        return Some(repo.to_owned());
    }
    if repo.starts_with("file://") && registry_url.starts_with("file://") {
        return Some(repo.to_owned());
    }
    let ok = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['.', '-'])
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    match repo.split('/').collect::<Vec<_>>()[..] {
        [owner, name] if ok(owner) && ok(name) => {
            Some(format!("https://github.com/{owner}/{name}"))
        }
        _ => None,
    }
}

fn is_git_registry(registry: &RegistryConfig) -> bool {
    matches!(
        registry.source_type,
        SourceType::GitPlugins
            | SourceType::ClaudeMarketplaceGit
            | SourceType::OpenaiMarketplaceGit
            | SourceType::DockerMcpGit
    )
}

fn snapshot_entry(
    catalog_dir: &Path,
    registry_id: &str,
    name: &str,
    entry_id: Option<&str>,
) -> Option<CatalogEntry> {
    let entries = sync::read_snapshot(catalog_dir, registry_id)?.entries;
    entries
        .iter()
        .find(|e| Some(e.id.as_str()) == entry_id && e.slug == name)
        .or_else(|| entries.iter().find(|e| e.slug == name))
        .cloned()
}

/// Check out a registry item from the repo and folder its listing names.
fn checkout_registry(
    rt: &Runtime<'_>,
    registry: &RegistryConfig,
    name: &str,
    entry_id: Option<&str>,
    commit: &str,
) -> Result<Checkout, SourceError> {
    let entry = snapshot_entry(rt.catalog_dir, &registry.id, name, entry_id);
    let listed = entry.as_ref().and_then(|e| e.sources.first());
    let repo = listed
        .and_then(|s| s.repo.clone())
        .or_else(|| entry.as_ref().and_then(|e| e.canonical_repo.clone()));
    let external = match repo {
        Some(repo) if !is_git_registry(registry) || repo != registry.url => {
            Some(external_repo_url(&registry.url, &repo).ok_or(SourceError::Invalid)?)
        }
        None if !is_git_registry(registry) => return Err(SourceError::NotFound),
        _ => None,
    };
    let (mirror_id, mirror) = if let Some(url) = external {
        let id = external_mirror_id(&registry.id, name);
        git::set_origin(&git::mirror_path(rt.catalog_dir, &id), &url)
            .and_then(|()| git::ensure_mirror(rt.catalog_dir, &id, &url, None))
            .map(|mirror| (id, mirror))
    } else {
        git::ensure_mirror(
            rt.catalog_dir,
            &registry.id,
            &registry.url,
            registry.auth_env.as_deref(),
        )
        .map(|mirror| (registry.id.clone(), mirror))
    }
    .map_err(|_| SourceError::Unavailable)?;
    let work = rt.catalog_dir.join(".install-work").join(&mirror_id);
    git::checkout_commit(&mirror, commit, &work).map_err(|_| SourceError::NotFound)?;
    let plugin_dir = match listed {
        Some(source) => unpack::plugin_dir_at(&work, source.path.as_deref()),
        None => unpack::find_plugin_dir(&work, name, None),
    };
    Ok(Checkout {
        work,
        plugin_dir,
        scope: "platform".to_owned(),
        entry_id: entry.map(|e| e.id),
    })
}

fn upsert_installed_entry(
    catalog_dir: &Path,
    mut entry: CatalogEntry,
    scope: &str,
    default_for: DefaultFor,
    commit: &str,
    source_id: &str,
) -> Result<(), SourceError> {
    entry.lifecycle = Lifecycle::Installed;
    entry.scope = scope.to_owned();
    entry.default_for = default_for;
    if entry.origin == Origin::FirstParty {
        entry.origin = Origin::CustomGit;
    }
    for src in &mut entry.sources {
        src.pinned_ref = Some(commit.to_owned());
        src.registry_id = source_id.to_owned();
    }
    fill_compatibility(&mut entry);
    let mut file = load_installed(catalog_dir)?;
    file.entries
        .retain(|e| e.slug != entry.slug && e.id != entry.id);
    file.entries.push(entry);
    save_installed(catalog_dir, &file)
}

fn discovered_or_fallback(
    catalog_dir: &Path,
    source_id: &str,
    name: &str,
    entry_id: Option<&str>,
) -> CatalogEntry {
    if let Ok(catalog) = load_unified_catalog(catalog_dir) {
        if let Some(id) = entry_id
            && let Some(found) = catalog.entries.iter().find(|e| e.id == id)
        {
            return found.clone();
        }
        if let Some(found) = catalog.entries.iter().find(|e| e.slug == name) {
            return found.clone();
        }
    }
    if let Some(snapshot) = sync::read_snapshot(catalog_dir, source_id)
        && let Some(found) = snapshot.entries.iter().find(|e| e.slug == name)
    {
        return found.clone();
    }
    CatalogEntry {
        id: format!("plugin/{source_id}/{name}"),
        slug: name.to_owned(),
        name: Some(name.to_owned()),
        title: crate::schema::title_from_slug(name),
        description: String::new(),
        kind: ItemKind::Plugin,
        source: None,
        version: None,
        categories: Vec::new(),
        aliases: vec![name.to_owned()],
        canonical_repo: None,
        origin: Origin::CustomGit,
        scope: "platform".to_owned(),
        lifecycle: Lifecycle::Installed,
        default_for: DefaultFor::OptIn,
        trust_tier: TrustTier::CommunityUnverified,
        components: Default::default(),
        distributions: Vec::new(),
        sources: Vec::new(),
        security_signals: Default::default(),
        compatibility: Default::default(),
    }
}

pub fn install_plugin(
    rt: &Runtime<'_>,
    caller: &CallerIdentity,
    source_id: &str,
    body: &InstallBody,
) -> Result<Value, SourceError> {
    let admin = require_admin(caller)?.to_owned();
    // Installs share the staging folder and rewrite the same files.
    let _guard = INSTALL_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if !is_valid_kebab_name(source_id) {
        return Err(SourceError::Invalid);
    }
    let commit = pin_from_body(body)?;
    let name = plugin_name_from_body(body)?;

    let file = load_sources(rt.catalog_dir)?;
    let checkout = if let Some(src) = file.sources.iter().find(|s| s.id == source_id) {
        checkout_custom(rt, src, &name, &commit)?
    } else {
        let registries = sync::load_registries(rt.catalog_dir);
        let registry = sync::find_registry(&registries, source_id).ok_or(SourceError::NotFound)?;
        checkout_registry(rt, registry, &name, body.entry_id.as_deref(), &commit)?
    };
    let Checkout {
        work,
        plugin_dir,
        scope,
        entry_id,
    } = checkout;
    let entry_id = body.entry_id.clone().or(entry_id);

    let Some(plugin_dir) = plugin_dir else {
        let _ = fs::remove_dir_all(&work);
        return Err(SourceError::NotFound);
    };
    let (needs_confirm, review) = unpack::plugin_needs_confirm(&plugin_dir);
    if needs_confirm && body.confirm_hooks != Some(true) {
        let _ = fs::remove_dir_all(&work);
        let mut payload = json!({ "error": "confirmation required", "commit": commit });
        if let Some(obj) = review.as_object() {
            for (k, v) in obj {
                payload[k] = v.clone();
            }
        }
        return Err(SourceError::Confirmation(payload));
    }

    let default_for = body.default_for.unwrap_or(DefaultFor::OptIn);
    let mut everyone: Vec<String> = load_installed(rt.catalog_dir)?
        .entries
        .into_iter()
        .filter(|e| e.default_for == DefaultFor::Everyone && e.slug != name)
        .map(|e| e.slug)
        .collect();
    if default_for == DefaultFor::Everyone {
        everyone.push(name.clone());
    }
    match unpack::install_from_checkout(
        rt.catalog_dir,
        &plugin_dir,
        &name,
        rt.unpacker,
        rt.mount_root,
        &everyone,
    ) {
        Ok(()) => {}
        Err(UnpackError::MissingUnpacker) => {
            let _ = fs::remove_dir_all(&work);
            return Err(SourceError::Unavailable);
        }
        Err(UnpackError::Failed | UnpackError::Unsafe) => {
            let _ = fs::remove_dir_all(&work);
            return Err(SourceError::UnpackFailed);
        }
    }

    let kind = if plugin_dir.join("SKILL.md").is_file()
        && !plugin_dir
            .join(".claude-plugin")
            .join("plugin.json")
            .is_file()
        && !plugin_dir.join("plugin.json").is_file()
    {
        "skill"
    } else {
        "plugin"
    };
    let rel = plugin_dir
        .strip_prefix(&work)
        .ok()
        .map(|p| p.to_string_lossy().into_owned());
    let _ = fs::remove_dir_all(&work);

    let mut file = load_sources(rt.catalog_dir)?;
    let previous = file
        .installs
        .iter()
        .find(|i| i.name == name)
        .map(|i| i.commit.clone());
    file.installs.retain(|i| i.name != name);
    let record = InstallRecord {
        name: name.clone(),
        entry_id: entry_id
            .clone()
            .unwrap_or_else(|| format!("plugin/{source_id}/{name}")),
        source_id: source_id.to_owned(),
        commit: commit.clone(),
        path: rel,
        installed_by: admin.clone(),
        installed_at: rfc3339_now(),
        previous_commit: previous,
        kind: kind.to_owned(),
    };
    file.installs.push(record.clone());
    save_sources(rt.catalog_dir, &file)?;

    let mut entry = discovered_or_fallback(rt.catalog_dir, source_id, &name, entry_id.as_deref());
    if kind == "skill" {
        entry.kind = ItemKind::Skill;
    }
    upsert_installed_entry(
        rt.catalog_dir,
        entry.clone(),
        &scope,
        default_for,
        &commit,
        source_id,
    )?;
    let _ = mark_requests_installed(rt.catalog_dir, &entry.id, &admin);
    if let Some(eid) = body.entry_id.as_deref() {
        let _ = mark_requests_installed(rt.catalog_dir, eid, &admin);
    }
    tracing::info!(plugin = %name, commit = %commit, source = source_id, "pinned install");
    Ok(json!({
        "name": record.name,
        "entry_id": record.entry_id,
        "commit": record.commit,
        "source_id": record.source_id,
        "previous_commit": record.previous_commit,
    }))
}

/// The commit to install for a listed entry: the one its marketplace pins, or
/// the registry repo's current commit when the plugin lives in that repo.
fn listed_commit(
    rt: &Runtime<'_>,
    registry: &RegistryConfig,
    entry: &CatalogEntry,
) -> Result<String, SourceError> {
    let source = entry.sources.first().ok_or(SourceError::NotInstallable)?;
    if let Some(pin) = source.pinned_ref.as_deref() {
        return if git::is_commit_sha(pin) {
            Ok(pin.to_ascii_lowercase())
        } else {
            Err(SourceError::NotInstallable)
        };
    }
    if !is_git_registry(registry) || source.repo.as_deref() != Some(registry.url.as_str()) {
        return Err(SourceError::NotInstallable);
    }
    let mirror = git::ensure_mirror(
        rt.catalog_dir,
        &registry.id,
        &registry.url,
        registry.auth_env.as_deref(),
    )
    .map_err(|_| SourceError::Unavailable)?;
    git::resolve_ref(&mirror, registry.r#ref.as_deref().unwrap_or("main"))
        .map_err(|_| SourceError::Unavailable)
}

/// Approve a pending request: install the requested entry from the registry
/// that lists it. The install marks every pending request for it installed.
pub fn approve_request(
    rt: &Runtime<'_>,
    caller: &CallerIdentity,
    id: &str,
    body: &ApproveBody,
) -> Result<Value, SourceError> {
    let admin = require_admin(caller)?;
    if body.confirm_hooks == Some(true) && body.commit.is_none() {
        return Err(SourceError::Invalid);
    }
    let request = pending_request(rt.catalog_dir, id).map_err(SourceError::Request)?;
    let catalog = load_unified_catalog(rt.catalog_dir).map_err(|_| SourceError::Unavailable)?;
    let entry = catalog
        .entries
        .iter()
        .find(|e| e.id == request.entry_id)
        .ok_or(SourceError::Request(RequestError::NotFound))?;
    if entry.lifecycle == Lifecycle::Installed {
        mark_requests_installed(rt.catalog_dir, &entry.id, admin).map_err(SourceError::Request)?;
        return Ok(json!({ "name": entry.slug, "entry_id": entry.id }));
    }
    let listed = entry.sources.first().ok_or(SourceError::NotInstallable)?;
    let registries = sync::load_registries(rt.catalog_dir);
    let registry =
        sync::find_registry(&registries, &listed.registry_id).ok_or(SourceError::NotInstallable)?;
    let name = listed.registry_entry_id.as_str();
    if !matches!(entry.kind, ItemKind::Plugin | ItemKind::Skill) || !is_valid_kebab_name(name) {
        return Err(SourceError::NotInstallable);
    }
    if load_sources(rt.catalog_dir)?
        .installs
        .iter()
        .any(|i| i.name == name)
    {
        return Err(SourceError::NameTaken);
    }
    let commit = match body.commit.as_deref() {
        Some(commit) => commit.to_owned(),
        None => listed_commit(rt, registry, entry)?,
    };
    let install = InstallBody {
        plugin: Some(name.to_owned()),
        entry_id: Some(entry.id.clone()),
        distribution_id: None,
        commit: Some(commit),
        pinned_ref: None,
        default_for: None,
        confirm_hooks: body.confirm_hooks,
    };
    install_plugin(rt, caller, &registry.id, &install).map_err(|err| match err {
        SourceError::NotFound => SourceError::NotInstallable,
        other => other,
    })
}

pub fn list_updates(rt: &Runtime<'_>) -> Result<Value, SourceError> {
    let file = load_sources(rt.catalog_dir)?;
    let mut updates = Vec::new();
    for install in &file.installs {
        let is_custom = file.sources.iter().any(|s| s.id == install.source_id);
        let pinned = if is_custom {
            None
        } else {
            snapshot_entry(
                rt.catalog_dir,
                &install.source_id,
                &install.name,
                Some(&install.entry_id),
            )
            .and_then(|e| e.sources.into_iter().next())
            .and_then(|s| s.pinned_ref)
            .filter(|pin| git::is_commit_sha(pin))
        };
        let external = external_mirror_id(&install.source_id, &install.name);
        let is_external = !is_custom
            && git::mirror_path(rt.catalog_dir, &external)
                .join("HEAD")
                .is_file();
        let (mirror, rev) =
            if let Some(src) = file.sources.iter().find(|s| s.id == install.source_id) {
                (git::mirror_path(rt.catalog_dir, &src.id), src.r#ref.clone())
            } else if is_external {
                (
                    git::mirror_path(rt.catalog_dir, &external),
                    "HEAD".to_owned(),
                )
            } else {
                (
                    git::mirror_path(rt.catalog_dir, &install.source_id),
                    "main".to_owned(),
                )
            };
        if !mirror.join("HEAD").is_file() {
            continue;
        }
        // A marketplace that pins a commit decides which one is offered.
        let latest = match pinned {
            Some(pin) => pin,
            None => match git::latest_commit_for_path(&mirror, &rev, install.path.as_deref()) {
                Ok(sha) => sha,
                Err(_) => continue,
            },
        };
        if latest == install.commit {
            continue;
        }
        let subjects =
            git::log_subjects(&mirror, &install.commit, &latest, install.path.as_deref());
        let files = git::changed_files(&mirror, &install.commit, &latest, install.path.as_deref());
        let hooks_changed = files.iter().any(|f| {
            f.ends_with("hooks/hooks.json") || f.ends_with(".mcp.json") || f.contains("/hooks/")
        });
        updates.push(json!({
            "name": install.name,
            "source_id": install.source_id,
            "installed_commit": install.commit,
            "available_commit": latest,
            "subjects": subjects,
            "changed_files": files,
            "hooks_or_mcp_changed": hooks_changed,
        }));
    }
    Ok(json!({ "updates": updates }))
}

pub fn upgrade_plugin(
    rt: &Runtime<'_>,
    caller: &CallerIdentity,
    name: &str,
    body: &UpgradeBody,
) -> Result<Value, SourceError> {
    require_admin(caller)?;
    if !is_valid_kebab_name(name) {
        return Err(SourceError::Invalid);
    }
    if !git::is_commit_sha(&body.commit) {
        return Err(SourceError::Invalid);
    }
    let file = load_sources(rt.catalog_dir)?;
    let install = file
        .installs
        .iter()
        .find(|i| i.name == name)
        .cloned()
        .ok_or(SourceError::NotFound)?;
    let install_body = InstallBody {
        plugin: Some(name.to_owned()),
        entry_id: Some(install.entry_id.clone()),
        distribution_id: None,
        commit: Some(body.commit.clone()),
        pinned_ref: None,
        default_for: None,
        confirm_hooks: body.confirm_hooks,
    };
    install_plugin(rt, caller, &install.source_id, &install_body)
}

pub fn rollback_plugin(
    rt: &Runtime<'_>,
    caller: &CallerIdentity,
    name: &str,
) -> Result<Value, SourceError> {
    require_admin(caller)?;
    if !is_valid_kebab_name(name) {
        return Err(SourceError::Invalid);
    }
    let file = load_sources(rt.catalog_dir)?;
    let install = file
        .installs
        .iter()
        .find(|i| i.name == name)
        .cloned()
        .ok_or(SourceError::NotFound)?;
    let previous = install
        .previous_commit
        .clone()
        .ok_or(SourceError::Invalid)?;
    let body = InstallBody {
        plugin: Some(name.to_owned()),
        entry_id: Some(install.entry_id),
        distribution_id: None,
        commit: Some(previous),
        pinned_ref: None,
        default_for: None,
        confirm_hooks: Some(true),
    };
    install_plugin(rt, caller, &install.source_id, &body)
}

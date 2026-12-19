//! C3 Path B team publishing: immutable revisions, quarantine, and rollback.
//!
//! Spec: `docs/specs/catalogd.md` ("C3 team publishing").

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    auth::CallerIdentity,
    catalog::parse_skill_frontmatter,
    requests::rfc3339_now,
    schema::{
        AuthSpec, CatalogEntry, Components, DefaultFor, Distribution, EgressSpec, HookSummary,
        HostingMode, ItemKind, Lifecycle, Origin, SecuritySignals, Transport, TrustTier,
        fill_compatibility, is_valid_kebab_name, parse_catalog_file, title_from_slug,
    },
};

const MAX_FILE_BYTES: usize = 256 * 1024;
const MAX_FILES: usize = 64;

/// Failure while listing or mutating Path B team plugins.
#[derive(Debug)]
pub enum TeamError {
    Forbidden,
    NotFound,
    Invalid,
    Exists,
    Clash,
    NotQuarantined,
    Unavailable,
}

/// Body of `POST /teams/{team}/plugins` and `PUT .../{name}`.
#[derive(Clone, Debug, Deserialize)]
pub struct PublishBody {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub skill_md: Option<String>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub default_for: Option<String>,
}

/// Body of rollback and approve.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct VersionBody {
    #[serde(default)]
    pub version: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RevisionMeta {
    version: u32,
    published_by: String,
    published_at: String,
    content_sha256: String,
    kind: String,
    lifecycle: Lifecycle,
    default_for: DefaultFor,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PluginState {
    #[serde(default)]
    withdrawn: bool,
}

/// One revision in a list or mutation response.
#[derive(Clone, Debug, Serialize)]
pub struct RevisionView {
    pub version: u32,
    pub lifecycle: Lifecycle,
    pub published_by: String,
    pub published_at: String,
    pub content_sha256: String,
}

/// Plugin row for `GET /teams/{team}/plugins`.
#[derive(Clone, Debug, Serialize)]
pub struct PluginView {
    pub name: String,
    pub kind: String,
    pub active_version: Option<u32>,
    pub lifecycle: Lifecycle,
    pub default_for: DefaultFor,
    pub revisions: Vec<RevisionView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PluginListResponse {
    pub plugins: Vec<PluginView>,
}

/// Mutation response after publish, update, rollback, or approve.
#[derive(Clone, Debug, Serialize)]
pub struct PublishResponse {
    pub name: String,
    pub version: u32,
    pub kind: String,
    pub lifecycle: Lifecycle,
    pub default_for: DefaultFor,
    pub published_by: String,
    pub published_at: String,
    pub content_sha256: String,
    pub active_version: Option<u32>,
}

/// Loads Path B team plugins as Zone 3 catalog entries.
pub fn load_team_entries(canonical_root: &Path) -> Vec<CatalogEntry> {
    let teams_dir = canonical_root.join("teams");
    let Ok(read) = fs::read_dir(&teams_dir) else {
        return Vec::new();
    };
    let mut teams: Vec<PathBuf> = read.filter_map(Result::ok).map(|e| e.path()).collect();
    teams.sort();

    let mut entries = Vec::new();
    for team_dir in teams {
        let Some(team) = team_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !is_valid_kebab_name(team) || !team_dir.is_dir() {
            continue;
        }
        if !is_within(canonical_root, &team_dir) {
            tracing::warn!(team, "skipping team folder outside catalog root");
            continue;
        }
        let plugins = team_dir.join("plugins");
        let Ok(plugin_read) = fs::read_dir(&plugins) else {
            continue;
        };
        let mut plugin_dirs: Vec<PathBuf> = plugin_read
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect();
        plugin_dirs.sort();
        for plugin_dir in plugin_dirs {
            let Some(name) = plugin_dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_valid_kebab_name(name) || !plugin_dir.is_dir() {
                continue;
            }
            if !is_within(canonical_root, &plugin_dir) {
                continue;
            }
            if let Some(entry) = catalog_entry_for_plugin(canonical_root, team, name, &plugin_dir) {
                entries.push(entry);
            }
        }
    }
    entries
}

pub fn list_plugins(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    team: &str,
) -> Result<PluginListResponse, TeamError> {
    require_team_slug(team)?;
    if !caller.can_list_team(team) {
        return Err(TeamError::NotFound);
    }
    let plugins_dir = catalog_dir.join("teams").join(team).join("plugins");
    let mut plugins = Vec::new();
    if plugins_dir.is_dir() {
        let read = fs::read_dir(&plugins_dir).map_err(|_| TeamError::Unavailable)?;
        let mut dirs: Vec<PathBuf> = read.filter_map(Result::ok).map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !is_valid_kebab_name(name) || !dir.is_dir() {
                continue;
            }
            if let Some(view) = plugin_view(&dir, name)? {
                plugins.push(view);
            }
        }
    }
    Ok(PluginListResponse { plugins })
}

pub fn publish_plugin(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    team: &str,
    body: &PublishBody,
    update_name: Option<&str>,
) -> Result<PublishResponse, TeamError> {
    require_team_slug(team)?;
    require_writer(caller, team)?;
    let user = caller.user.as_deref().ok_or(TeamError::Forbidden)?;

    let name = match update_name {
        Some(path_name) => {
            require_plugin_slug(path_name)?;
            if let Some(body_name) = body.name.as_deref()
                && body_name != path_name
            {
                return Err(TeamError::Invalid);
            }
            path_name.to_owned()
        }
        None => {
            let name = body.name.as_deref().ok_or(TeamError::Invalid)?;
            require_plugin_slug(name)?;
            name.to_owned()
        }
    };

    let plugin_dir = plugin_path(catalog_dir, team, &name);
    let existing = list_versions(&plugin_dir)?;
    if update_name.is_none() {
        if !existing.is_empty() {
            return Err(TeamError::Exists);
        }
    } else if existing.is_empty() {
        return Err(TeamError::NotFound);
    }

    if git_backed_clash(catalog_dir, team, &name)? {
        return Err(TeamError::Clash);
    }

    let kind = parse_kind(body.kind.as_deref())?;
    let default_for = parse_default_for(body.default_for.as_deref())?;
    let files = collect_files(kind, &name, body)?;
    let quarantined = needs_quarantine(&files);
    let lifecycle = if quarantined {
        Lifecycle::Quarantined
    } else {
        Lifecycle::Installed
    };

    fs::create_dir_all(&plugin_dir).map_err(|_| TeamError::Unavailable)?;
    let version = existing.last().copied().unwrap_or(0) + 1;
    let hash = content_hash(&files);
    let meta = RevisionMeta {
        version,
        published_by: user.to_owned(),
        published_at: rfc3339_now(),
        content_sha256: hash,
        kind: kind.to_owned(),
        lifecycle,
        default_for,
    };

    write_revision(&plugin_dir, version, &files, &meta)?;
    if !quarantined {
        flip_active(&plugin_dir, version)?;
        write_state(&plugin_dir, false)?;
    }

    Ok(response_from_meta(
        &name,
        &meta,
        active_version(&plugin_dir),
    ))
}

pub fn unpublish_plugin(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    team: &str,
    name: &str,
) -> Result<(), TeamError> {
    require_team_slug(team)?;
    require_plugin_slug(name)?;
    require_writer(caller, team)?;
    if caller.user.is_none() {
        return Err(TeamError::Forbidden);
    }
    let plugin_dir = plugin_path(catalog_dir, team, name);
    if list_versions(&plugin_dir)?.is_empty() {
        return Err(TeamError::NotFound);
    }
    let active = plugin_dir.join("active");
    if active.exists() || active.symlink_metadata().is_ok() {
        fs::remove_file(&active).map_err(|_| TeamError::Unavailable)?;
    }
    write_state(&plugin_dir, true)?;
    Ok(())
}

pub fn rollback_plugin(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    team: &str,
    name: &str,
    body: &VersionBody,
) -> Result<PublishResponse, TeamError> {
    require_team_slug(team)?;
    require_plugin_slug(name)?;
    require_writer(caller, team)?;
    if caller.user.is_none() {
        return Err(TeamError::Forbidden);
    }
    let version = body.version.ok_or(TeamError::Invalid)?;
    let plugin_dir = plugin_path(catalog_dir, team, name);
    let meta = read_revision(&plugin_dir, version)?;
    if meta.lifecycle != Lifecycle::Installed {
        return Err(TeamError::Invalid);
    }
    flip_active(&plugin_dir, version)?;
    write_state(&plugin_dir, false)?;
    Ok(response_from_meta(name, &meta, Some(version)))
}

pub fn approve_plugin(
    catalog_dir: &Path,
    caller: &CallerIdentity,
    team: &str,
    name: &str,
    body: &VersionBody,
) -> Result<PublishResponse, TeamError> {
    require_team_slug(team)?;
    require_plugin_slug(name)?;
    if !caller.is_admin {
        return Err(TeamError::Forbidden);
    }
    if caller.user.is_none() {
        return Err(TeamError::Forbidden);
    }
    let plugin_dir = plugin_path(catalog_dir, team, name);
    let versions = list_versions(&plugin_dir)?;
    if versions.is_empty() {
        return Err(TeamError::NotFound);
    }
    let version = match body.version {
        Some(v) => v,
        None => latest_quarantined(&plugin_dir, &versions)?.ok_or(TeamError::NotFound)?,
    };
    let mut meta = read_revision(&plugin_dir, version)?;
    if meta.lifecycle == Lifecycle::Installed {
        return Err(TeamError::NotQuarantined);
    }
    if meta.lifecycle != Lifecycle::Quarantined {
        return Err(TeamError::NotFound);
    }
    meta.lifecycle = Lifecycle::Installed;
    write_revision_meta(&plugin_dir, version, &meta)?;
    flip_active(&plugin_dir, version)?;
    write_state(&plugin_dir, false)?;
    Ok(response_from_meta(name, &meta, Some(version)))
}

fn require_writer(caller: &CallerIdentity, team: &str) -> Result<(), TeamError> {
    if caller.user.is_none() {
        return Err(TeamError::Forbidden);
    }
    if caller.can_maintain_team(team) {
        return Ok(());
    }
    if caller.can_list_team(team) {
        return Err(TeamError::Forbidden);
    }
    Err(TeamError::NotFound)
}

fn require_team_slug(team: &str) -> Result<(), TeamError> {
    if is_valid_kebab_name(team) {
        Ok(())
    } else {
        Err(TeamError::Invalid)
    }
}

fn require_plugin_slug(name: &str) -> Result<(), TeamError> {
    if is_valid_kebab_name(name) {
        Ok(())
    } else {
        Err(TeamError::Invalid)
    }
}

fn parse_kind(raw: Option<&str>) -> Result<&'static str, TeamError> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("skill")
    {
        "skill" => Ok("skill"),
        "plugin" => Ok("plugin"),
        _ => Err(TeamError::Invalid),
    }
}

fn parse_default_for(raw: Option<&str>) -> Result<DefaultFor, TeamError> {
    match raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("opt-in")
    {
        "everyone" => Ok(DefaultFor::Everyone),
        "opt-in" => Ok(DefaultFor::OptIn),
        "none" => Ok(DefaultFor::None),
        _ => Err(TeamError::Invalid),
    }
}

fn collect_files(
    kind: &str,
    name: &str,
    body: &PublishBody,
) -> Result<BTreeMap<String, String>, TeamError> {
    if body.files.len() > MAX_FILES {
        return Err(TeamError::Invalid);
    }
    let mut files = BTreeMap::new();
    for (path, content) in &body.files {
        if !is_safe_rel_path(path) || path == "revision.json" {
            return Err(TeamError::Invalid);
        }
        if content.len() > MAX_FILE_BYTES {
            return Err(TeamError::Invalid);
        }
        files.insert(path.clone(), content.clone());
    }
    if kind == "skill" {
        let skill_md = body.skill_md.as_deref().ok_or(TeamError::Invalid)?;
        if skill_md.len() > MAX_FILE_BYTES {
            return Err(TeamError::Invalid);
        }
        let fm = parse_skill_frontmatter(skill_md);
        if fm.get("name").map(String::as_str) != Some(name) {
            return Err(TeamError::Invalid);
        }
        files.insert("SKILL.md".to_owned(), skill_md.to_owned());
    } else {
        if let Some(skill_md) = body.skill_md.as_deref() {
            if skill_md.len() > MAX_FILE_BYTES {
                return Err(TeamError::Invalid);
            }
            files.insert("SKILL.md".to_owned(), skill_md.to_owned());
        }
        if !has_plugin_manifest(&files) {
            return Err(TeamError::Invalid);
        }
    }
    if files.is_empty() {
        return Err(TeamError::Invalid);
    }
    Ok(files)
}

fn has_plugin_manifest(files: &BTreeMap<String, String>) -> bool {
    files.contains_key(".claude-plugin/plugin.json")
        || files.contains_key(".codex-plugin/plugin.json")
        || files.contains_key("plugin.json")
}

fn needs_quarantine(files: &BTreeMap<String, String>) -> bool {
    files.contains_key("hooks/hooks.json")
        || files.contains_key(".mcp.json")
        || files.contains_key("cordis.yml")
        || files.keys().any(|p| p.ends_with("/cordis.yml"))
}

fn is_safe_rel_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return false;
    }
    path.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn content_hash(files: &BTreeMap<String, String>) -> String {
    let mut hasher = Sha256::new();
    for (path, content) in files {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(content.as_bytes());
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn plugin_path(catalog_dir: &Path, team: &str, name: &str) -> PathBuf {
    catalog_dir
        .join("teams")
        .join(team)
        .join("plugins")
        .join(name)
}

fn list_versions(plugin_dir: &Path) -> Result<Vec<u32>, TeamError> {
    if !plugin_dir.is_dir() {
        return Ok(Vec::new());
    }
    let read = fs::read_dir(plugin_dir).map_err(|_| TeamError::Unavailable)?;
    let mut versions = Vec::new();
    for entry in read.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if let Some(num) = name.strip_prefix('v')
            && let Ok(version) = num.parse::<u32>()
            && version > 0
            && entry.path().is_dir()
        {
            versions.push(version);
        }
    }
    versions.sort_unstable();
    Ok(versions)
}

fn write_revision(
    plugin_dir: &Path,
    version: u32,
    files: &BTreeMap<String, String>,
    meta: &RevisionMeta,
) -> Result<(), TeamError> {
    let dest = plugin_dir.join(format!("v{version}"));
    if dest.exists() {
        return Err(TeamError::Exists);
    }
    let staging = plugin_dir.join(format!(
        ".staging-{}-{}",
        version,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&staging).map_err(|_| TeamError::Unavailable)?;
    let write_result = (|| {
        for (rel, content) in files {
            let path = staging.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|_| TeamError::Unavailable)?;
            }
            if !path.starts_with(&staging) {
                return Err(TeamError::Invalid);
            }
            fs::write(&path, content).map_err(|_| TeamError::Unavailable)?;
        }
        let meta_bytes = serde_json::to_vec_pretty(meta).map_err(|_| TeamError::Unavailable)?;
        fs::write(staging.join("revision.json"), meta_bytes).map_err(|_| TeamError::Unavailable)?;
        fs::rename(&staging, &dest).map_err(|_| TeamError::Unavailable)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    write_result
}

fn write_revision_meta(
    plugin_dir: &Path,
    version: u32,
    meta: &RevisionMeta,
) -> Result<(), TeamError> {
    let path = plugin_dir.join(format!("v{version}")).join("revision.json");
    let tmp = plugin_dir
        .join(format!("v{version}"))
        .join("revision.json.tmp");
    let bytes = serde_json::to_vec_pretty(meta).map_err(|_| TeamError::Unavailable)?;
    fs::write(&tmp, bytes).map_err(|_| TeamError::Unavailable)?;
    fs::rename(&tmp, &path).map_err(|_| TeamError::Unavailable)?;
    Ok(())
}

fn read_revision(plugin_dir: &Path, version: u32) -> Result<RevisionMeta, TeamError> {
    let path = plugin_dir.join(format!("v{version}")).join("revision.json");
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(TeamError::NotFound),
        Err(_) => return Err(TeamError::Unavailable),
    };
    serde_json::from_slice(&bytes).map_err(|_| TeamError::Unavailable)
}

fn flip_active(plugin_dir: &Path, version: u32) -> Result<(), TeamError> {
    let target = format!("v{version}");
    let tmp = plugin_dir.join(".active-tmp");
    if tmp.symlink_metadata().is_ok() {
        fs::remove_file(&tmp).map_err(|_| TeamError::Unavailable)?;
    }
    std::os::unix::fs::symlink(&target, &tmp).map_err(|_| TeamError::Unavailable)?;
    fs::rename(&tmp, plugin_dir.join("active")).map_err(|_| TeamError::Unavailable)?;
    Ok(())
}

fn active_version(plugin_dir: &Path) -> Option<u32> {
    let active = plugin_dir.join("active");
    let target = fs::read_link(&active).ok()?;
    let name = target.file_name()?.to_str()?;
    name.strip_prefix('v')?.parse().ok()
}

fn write_state(plugin_dir: &Path, withdrawn: bool) -> Result<(), TeamError> {
    let path = plugin_dir.join("state.json");
    let tmp = plugin_dir.join("state.json.tmp");
    let bytes = serde_json::to_vec_pretty(&PluginState { withdrawn })
        .map_err(|_| TeamError::Unavailable)?;
    fs::write(&tmp, bytes).map_err(|_| TeamError::Unavailable)?;
    fs::rename(&tmp, &path).map_err(|_| TeamError::Unavailable)?;
    Ok(())
}

fn read_state(plugin_dir: &Path) -> PluginState {
    fs::read(plugin_dir.join("state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn latest_quarantined(plugin_dir: &Path, versions: &[u32]) -> Result<Option<u32>, TeamError> {
    for version in versions.iter().rev() {
        let meta = read_revision(plugin_dir, *version)?;
        if meta.lifecycle == Lifecycle::Quarantined {
            return Ok(Some(*version));
        }
    }
    Ok(None)
}

fn plugin_view(plugin_dir: &Path, name: &str) -> Result<Option<PluginView>, TeamError> {
    let versions = list_versions(plugin_dir)?;
    if versions.is_empty() {
        return Ok(None);
    }
    let mut revisions = Vec::new();
    let mut latest = None;
    for version in &versions {
        let meta = read_revision(plugin_dir, *version)?;
        revisions.push(RevisionView {
            version: meta.version,
            lifecycle: meta.lifecycle,
            published_by: meta.published_by.clone(),
            published_at: meta.published_at.clone(),
            content_sha256: meta.content_sha256.clone(),
        });
        latest = Some(meta);
    }
    let latest = latest.ok_or(TeamError::Unavailable)?;
    let active = active_version(plugin_dir);
    let withdrawn = read_state(plugin_dir).withdrawn && active.is_none();
    let lifecycle = if withdrawn {
        Lifecycle::Withdrawn
    } else if let Some(v) = active {
        read_revision(plugin_dir, v)?.lifecycle
    } else if latest.lifecycle == Lifecycle::Quarantined {
        Lifecycle::Quarantined
    } else {
        latest.lifecycle
    };
    Ok(Some(PluginView {
        name: name.to_owned(),
        kind: latest.kind,
        active_version: active,
        lifecycle,
        default_for: latest.default_for,
        revisions,
    }))
}

fn response_from_meta(name: &str, meta: &RevisionMeta, active: Option<u32>) -> PublishResponse {
    PublishResponse {
        name: name.to_owned(),
        version: meta.version,
        kind: meta.kind.clone(),
        lifecycle: meta.lifecycle,
        default_for: meta.default_for,
        published_by: meta.published_by.clone(),
        published_at: meta.published_at.clone(),
        content_sha256: meta.content_sha256.clone(),
        active_version: active,
    }
}

fn git_backed_clash(catalog_dir: &Path, team: &str, name: &str) -> Result<bool, TeamError> {
    let path_a_skill = catalog_dir
        .join("teams")
        .join(team)
        .join("skills")
        .join(name)
        .join("SKILL.md");
    if path_a_skill.is_file() {
        return Ok(true);
    }

    let scope = format!("team:{team}");
    let catalog_json = catalog_dir
        .join("repo")
        .join("catalog")
        .join("catalog.json");
    if catalog_json.is_file()
        && let Ok(bytes) = fs::read(&catalog_json)
        && let Ok(entries) = parse_catalog_file(&bytes)
        && entries.iter().any(|e| {
            e.slug == name
                && e.scope == scope
                && e.origin != Origin::TeamManaged
                && e.lifecycle == Lifecycle::Installed
        })
    {
        return Ok(true);
    }

    let installed = catalog_dir.join("installed.json");
    if installed.is_file()
        && let Ok(bytes) = fs::read(&installed)
    {
        #[derive(Deserialize)]
        struct InstalledFile {
            #[serde(default)]
            entries: Vec<CatalogEntry>,
        }
        if let Ok(file) = serde_json::from_slice::<InstalledFile>(&bytes)
            && file
                .entries
                .iter()
                .any(|e| e.slug == name && e.scope == scope && e.origin != Origin::TeamManaged)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn catalog_entry_for_plugin(
    canonical_root: &Path,
    team: &str,
    name: &str,
    plugin_dir: &Path,
) -> Option<CatalogEntry> {
    let versions = list_versions(plugin_dir).ok()?;
    if versions.is_empty() {
        return None;
    }
    let active = active_version(plugin_dir);
    let withdrawn = read_state(plugin_dir).withdrawn && active.is_none();
    let (meta, lifecycle, source_rel) = if withdrawn {
        let latest = *versions.last()?;
        let meta = read_revision(plugin_dir, latest).ok()?;
        (
            meta,
            Lifecycle::Withdrawn,
            format!("teams/{team}/plugins/{name}/v{latest}"),
        )
    } else if let Some(version) = active {
        let rev_dir = plugin_dir.join(format!("v{version}"));
        if !is_within(canonical_root, &rev_dir) {
            return None;
        }
        let meta = read_revision(plugin_dir, version).ok()?;
        (
            meta,
            Lifecycle::Installed,
            format!("teams/{team}/plugins/{name}/active"),
        )
    } else {
        let latest = *versions.last()?;
        let meta = read_revision(plugin_dir, latest).ok()?;
        if meta.lifecycle != Lifecycle::Quarantined {
            return None;
        }
        (
            meta,
            Lifecycle::Quarantined,
            format!("teams/{team}/plugins/{name}/v{latest}"),
        )
    };

    let kind = if meta.kind == "plugin" {
        ItemKind::Plugin
    } else {
        ItemKind::Skill
    };
    let rev_dir = canonical_root.join(&source_rel);
    let description = fs::read_to_string(rev_dir.join("SKILL.md"))
        .ok()
        .and_then(|text| parse_skill_frontmatter(&text).get("description").cloned())
        .unwrap_or_default();
    let has_hooks = rev_dir.join("hooks").join("hooks.json").is_file();
    let has_mcp = rev_dir.join(".mcp.json").is_file();
    let mut skills = Vec::new();
    if kind == ItemKind::Skill || rev_dir.join("SKILL.md").is_file() {
        skills.push(name.to_owned());
    }
    let skills_dir = rev_dir.join("skills");
    if let Ok(read) = fs::read_dir(&skills_dir) {
        for skill in read.filter_map(Result::ok) {
            if let Some(slug) = skill.file_name().to_str()
                && is_valid_kebab_name(slug)
                && skill.path().join("SKILL.md").is_file()
            {
                skills.push(slug.to_owned());
            }
        }
    }
    skills.sort();
    skills.dedup();

    let mut entry = CatalogEntry {
        id: format!("team/{team}/{}/{name}", meta.kind),
        slug: name.to_owned(),
        name: Some(name.to_owned()),
        title: title_from_slug(name),
        description,
        kind,
        source: Some(source_rel),
        version: Some(meta.version.to_string()),
        categories: Vec::new(),
        aliases: vec![name.to_owned()],
        canonical_repo: None,
        origin: Origin::TeamManaged,
        scope: format!("team:{team}"),
        lifecycle,
        default_for: meta.default_for,
        trust_tier: TrustTier::TeamReviewed,
        components: Components {
            skills,
            hooks: HookSummary {
                format: if has_hooks {
                    "hooks.json".to_owned()
                } else {
                    "none".to_owned()
                },
                count: u32::from(has_hooks),
            },
            mcp_servers: if has_mcp {
                vec![name.to_owned()]
            } else {
                Vec::new()
            },
            ..Components::default()
        },
        distributions: vec![Distribution {
            id: "files".to_owned(),
            mode: HostingMode::StaticFiles,
            transport: Transport::None,
            runtime: serde_json::json!({ "format": "agentskills" }),
            auth: AuthSpec::default(),
            egress: EgressSpec {
                offline_capable: true,
                hosts: Vec::new(),
            },
        }],
        sources: Vec::new(),
        security_signals: SecuritySignals {
            has_hooks,
            has_executable_code: has_hooks || has_mcp,
            requires_network_egress: has_mcp,
            ..SecuritySignals::default()
        },
        compatibility: BTreeMap::new(),
    };
    fill_compatibility(&mut entry);
    Some(entry)
}

fn is_within(canonical_root: &Path, candidate: &Path) -> bool {
    match fs::canonicalize(candidate) {
        Ok(resolved) => resolved.starts_with(canonical_root),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_rel_path_rejects_escape() {
        assert!(is_safe_rel_path("SKILL.md"));
        assert!(is_safe_rel_path("refs/notes.md"));
        assert!(!is_safe_rel_path("../secret"));
        assert!(!is_safe_rel_path("/etc/passwd"));
        assert!(!is_safe_rel_path("foo/../../x"));
        assert!(!is_safe_rel_path(""));
    }

    #[test]
    fn quarantine_detects_hooks_mcp_and_harness() {
        let mut files = BTreeMap::new();
        files.insert("SKILL.md".into(), "x".into());
        assert!(!needs_quarantine(&files));
        files.insert("hooks/hooks.json".into(), "{}".into());
        assert!(needs_quarantine(&files));
        files.remove("hooks/hooks.json");
        files.insert(".mcp.json".into(), "{}".into());
        assert!(needs_quarantine(&files));
        files.remove(".mcp.json");
        files.insert("cordis.yml".into(), "name: x".into());
        assert!(needs_quarantine(&files));
    }
}

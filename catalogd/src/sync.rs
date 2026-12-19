//! Zone 2 registry sync adapters (C2). Snapshots are written under
//! `<catalog>/discovery/` and never mounted into people's containers.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use yaml_rust2::YamlLoader;

use crate::{
    git::{self, GitError},
    requests::rfc3339_now,
    schema::{
        AuthSpec, CatalogEntry, Components, DefaultFor, DiscoverySnapshot, Distribution,
        EgressSpec, HookSummary, HostingMode, ItemKind, Lifecycle, Origin, RegistriesFile,
        RegistryConfig, SecuritySignals, SourceProvenance, SourceType, Transport, TrustTier,
        UpstreamKind, fill_compatibility, is_valid_kebab_name, normalize_repo_url, title_from_slug,
    },
};

#[derive(Debug)]
pub enum SyncError {
    Unavailable,
    Failed,
}

pub fn registries_path(catalog_dir: &Path) -> PathBuf {
    catalog_dir
        .join("repo")
        .join("catalog")
        .join("registries.json")
}

pub fn load_registries(catalog_dir: &Path) -> Vec<RegistryConfig> {
    match fs::read(registries_path(catalog_dir)) {
        Ok(bytes) => serde_json::from_slice::<RegistriesFile>(&bytes)
            .map(|f| f.registries)
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn find_registry<'a>(registries: &'a [RegistryConfig], id: &str) -> Option<&'a RegistryConfig> {
    registries.iter().find(|r| r.id == id)
}

fn snapshot_path(catalog_dir: &Path, registry_id: &str) -> PathBuf {
    catalog_dir
        .join("discovery")
        .join(format!("{registry_id}.json"))
}

pub fn write_snapshot(
    catalog_dir: &Path,
    registry_id: &str,
    entries: Vec<CatalogEntry>,
) -> Result<(), SyncError> {
    let dir = catalog_dir.join("discovery");
    fs::create_dir_all(&dir).map_err(|_| SyncError::Unavailable)?;
    let snapshot = DiscoverySnapshot {
        registry_id: Some(registry_id.to_owned()),
        generated_at: Some(rfc3339_now()),
        entries,
    };
    let path = snapshot_path(catalog_dir, registry_id);
    let tmp = dir.join(format!("{registry_id}.json.tmp"));
    let body = serde_json::to_vec_pretty(&snapshot).map_err(|_| SyncError::Failed)?;
    fs::write(&tmp, body).map_err(|_| SyncError::Unavailable)?;
    fs::rename(&tmp, &path).map_err(|_| SyncError::Unavailable)?;
    tracing::info!(registry = registry_id, "wrote discovery snapshot");
    Ok(())
}

pub fn read_snapshot(catalog_dir: &Path, registry_id: &str) -> Option<DiscoverySnapshot> {
    let bytes = fs::read(snapshot_path(catalog_dir, registry_id)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn slugify(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut prev_hyphen = true;
    for c in raw.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_hyphen = false;
        } else if !prev_hyphen {
            out.push('-');
            prev_hyphen = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if is_valid_kebab_name(&trimmed) {
        Some(trimmed)
    } else {
        None
    }
}

struct DiscoveredSpec {
    slug: String,
    title: String,
    description: String,
    kind: ItemKind,
    origin: Origin,
    repo: Option<String>,
    path: Option<String>,
    pinned: Option<String>,
    listing_url: Option<String>,
}

fn discovered_entry(registry: &RegistryConfig, spec: DiscoveredSpec) -> CatalogEntry {
    let DiscoveredSpec {
        slug,
        title,
        description,
        kind,
        origin,
        repo,
        path,
        pinned,
        listing_url,
    } = spec;
    let origin_prefix = match origin {
        Origin::OfficialDirectory => "plugin",
        Origin::PublicRegistry => match kind {
            ItemKind::McpServer => "mcp",
            ItemKind::Skill => "skill",
            _ => "plugin",
        },
        _ => kind.as_str(),
    };
    let id = format!("{origin_prefix}/{}/{slug}", registry.id);
    let mut entry = CatalogEntry {
        id,
        slug: slug.to_owned(),
        name: Some(slug.to_owned()),
        title: if title.is_empty() {
            title_from_slug(&slug)
        } else {
            title
        },
        description,
        kind,
        source: path.clone(),
        version: None,
        categories: Vec::new(),
        aliases: vec![slug.to_owned()],
        canonical_repo: repo.as_deref().and_then(normalize_repo_url),
        origin,
        scope: "external".to_owned(),
        lifecycle: Lifecycle::Discovered,
        default_for: DefaultFor::None,
        trust_tier: registry.trust_ceiling,
        components: Components {
            skills: if kind == ItemKind::Skill {
                vec![slug.to_owned()]
            } else {
                Vec::new()
            },
            mcp_servers: if kind == ItemKind::McpServer {
                vec![slug.to_owned()]
            } else {
                Vec::new()
            },
            hooks: HookSummary::default(),
            ..Components::default()
        },
        distributions: vec![Distribution {
            id: "files".to_owned(),
            mode: if kind == ItemKind::McpServer {
                HostingMode::RemoteHttp
            } else {
                HostingMode::StaticFiles
            },
            transport: if kind == ItemKind::McpServer {
                Transport::StreamableHttp
            } else {
                Transport::None
            },
            runtime: json!({}),
            auth: AuthSpec::default(),
            egress: EgressSpec {
                offline_capable: kind != ItemKind::McpServer,
                hosts: Vec::new(),
            },
        }],
        sources: vec![SourceProvenance {
            registry_id: registry.id.clone(),
            registry_entry_id: slug.to_owned(),
            upstream_kind: if path.is_some() {
                UpstreamKind::GitSubdir
            } else {
                UpstreamKind::Git
            },
            repo,
            path,
            r#ref: registry.r#ref.clone(),
            pinned_ref: pinned.clone(),
            latest_ref: pinned,
            content_sha256: None,
            listing_url,
            fetched_at: Some(rfc3339_now()),
            attribution: None,
            license_policy: registry.license_policy.clone(),
        }],
        security_signals: SecuritySignals::default(),
        compatibility: BTreeMap::new(),
    };
    fill_compatibility(&mut entry);
    entry
}

fn walk_plugins(root: &Path, registry: &RegistryConfig, commit: &str) -> Vec<CatalogEntry> {
    let mut entries = Vec::new();
    walk_plugins_inner(root, root, registry, commit, &mut entries);
    entries
}

fn walk_plugins_inner(
    root: &Path,
    dir: &Path,
    registry: &RegistryConfig,
    commit: &str,
    entries: &mut Vec<CatalogEntry>,
) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = read.filter_map(Result::ok).map(|e| e.path()).collect();
    children.sort();
    for child in children {
        let Ok(meta) = fs::symlink_metadata(&child) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let name = child
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if name == ".git" || name.starts_with('.') {
            continue;
        }
        let is_plugin = child.join(".claude-plugin").join("plugin.json").is_file()
            || child.join(".codex-plugin").join("plugin.json").is_file()
            || child.join("plugin.json").is_file();
        let is_skill = child.join("SKILL.md").is_file();
        if (is_plugin || is_skill)
            && let Some(slug) = slugify(name)
        {
            let rel = child
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().into_owned());
            let desc = crate::unpack::plugin_description(&child);
            let kind = if is_plugin {
                ItemKind::Plugin
            } else {
                ItemKind::Skill
            };
            let mut entry = discovered_entry(
                registry,
                DiscoveredSpec {
                    slug: slug.clone(),
                    title: title_from_slug(&slug),
                    description: desc,
                    kind,
                    origin: Origin::CustomGit,
                    repo: Some(registry.url.clone()),
                    path: rel,
                    pinned: Some(commit.to_owned()),
                    listing_url: None,
                },
            );
            if child.join("hooks").join("hooks.json").is_file() {
                entry.security_signals.has_hooks = true;
                entry.components.hooks.count = 1;
                entry.components.hooks.format = "claude".to_owned();
            }
            if child.join(".mcp.json").is_file() {
                entry.components.mcp_servers.push(slug.clone());
            }
            if child.join("scripts").is_dir() {
                entry.security_signals.has_skill_scripts = true;
                entry.security_signals.has_executable_code = true;
            }
            fill_compatibility(&mut entry);
            entries.push(entry);
            continue;
        }
        walk_plugins_inner(root, &child, registry, commit, entries);
    }
}

fn checkout_registry_mirror(
    catalog_dir: &Path,
    registry: &RegistryConfig,
) -> Result<(PathBuf, String, PathBuf), SyncError> {
    let mirror = git::ensure_mirror(
        catalog_dir,
        &registry.id,
        &registry.url,
        registry.auth_env.as_deref(),
    )
    .map_err(|_: GitError| SyncError::Unavailable)?;
    let rev = registry.r#ref.as_deref().unwrap_or("main");
    let commit = git::resolve_ref(&mirror, rev).map_err(|_| SyncError::Unavailable)?;
    let work = catalog_dir.join(".sync-work").join(&registry.id);
    git::checkout_commit(&mirror, &commit, &work).map_err(|_| SyncError::Unavailable)?;
    Ok((mirror, commit, work))
}

fn parse_marketplace_plugins(
    registry: &RegistryConfig,
    manifest: &Value,
    origin: Origin,
) -> Vec<CatalogEntry> {
    let mut entries = Vec::new();
    let plugins = manifest
        .get("plugins")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let renames = manifest.get("renames").and_then(Value::as_object);
    for plugin in plugins {
        let name = plugin
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(slug) = slugify(name) else {
            continue;
        };
        let desc = plugin
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let source = plugin.get("source");
        let repo;
        let mut path = None;
        let mut pinned = None;
        match source {
            Some(Value::String(local)) => {
                path = Some(local.trim_start_matches("./").to_owned());
                repo = Some(registry.url.clone());
            }
            Some(Value::Object(map)) => {
                let kind = map.get("source").and_then(Value::as_str).unwrap_or("");
                match kind {
                    "url" | "github" | "git-subdir" => {
                        repo = map
                            .get("url")
                            .or_else(|| map.get("repo"))
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        path = map.get("path").and_then(Value::as_str).map(str::to_owned);
                        pinned = map.get("sha").and_then(Value::as_str).map(str::to_owned);
                    }
                    "local" => {
                        path = map
                            .get("path")
                            .and_then(Value::as_str)
                            .map(|p| p.trim_start_matches("./").to_owned());
                        repo = Some(registry.url.clone());
                    }
                    _ => {
                        repo = map
                            .get("url")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or_else(|| Some(registry.url.clone()));
                    }
                }
            }
            _ => {
                repo = Some(registry.url.clone());
            }
        }
        let mut entry = discovered_entry(
            registry,
            DiscoveredSpec {
                slug: slug.clone(),
                title: name.to_owned(),
                description: desc.to_owned(),
                kind: ItemKind::Plugin,
                origin,
                repo,
                path,
                pinned,
                listing_url: registry.homepage.clone(),
            },
        );
        if plugin.get("lspServers").is_some() {
            entry.components.lsp_servers.push("lsp".to_owned());
        }
        // Skill-bundle plugins (`strict: false`, e.g. anthropics/skills) list
        // their skill folders; record the names so the catalog shows them.
        if let Some(skills) = plugin.get("skills").and_then(Value::as_array) {
            entry.components.skills = skills
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|p| p.trim_end_matches('/').rsplit('/').next())
                .filter_map(slugify)
                .collect();
        }
        if let Some(map) = renames
            && let Some(Value::String(old)) = map.get(name)
            && let Some(alias) = slugify(old)
        {
            entry.aliases.push(alias);
        }
        fill_compatibility(&mut entry);
        entries.push(entry);
    }
    entries
}

fn sync_git_plugins(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    let (_mirror, commit, work) = checkout_registry_mirror(catalog_dir, registry)?;
    let entries = walk_plugins(&work, registry, &commit);
    let _ = fs::remove_dir_all(&work);
    write_snapshot(catalog_dir, &registry.id, entries)
}

fn sync_claude_marketplace(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    let (_mirror, commit, work) = checkout_registry_mirror(catalog_dir, registry)?;
    let manifest_path = registry
        .manifest_path
        .as_deref()
        .unwrap_or(".claude-plugin/marketplace.json");
    let mut entries = if let Ok(text) = fs::read_to_string(work.join(manifest_path)) {
        match serde_json::from_str::<Value>(&text) {
            Ok(manifest) => {
                parse_marketplace_plugins(registry, &manifest, Origin::OfficialDirectory)
            }
            Err(_) => Vec::new(),
        }
    } else {
        walk_plugins(&work, registry, &commit)
    };
    if entries.is_empty() {
        entries = walk_plugins(&work, registry, &commit);
    }
    let _ = fs::remove_dir_all(&work);
    write_snapshot(catalog_dir, &registry.id, entries)
}

fn sync_openai_marketplace(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    let (_mirror, commit, work) = checkout_registry_mirror(catalog_dir, registry)?;
    let manifest_path = registry
        .manifest_path
        .as_deref()
        .unwrap_or(".agents/plugins/marketplace.json");
    let mut entries = if let Ok(text) = fs::read_to_string(work.join(manifest_path)) {
        match serde_json::from_str::<Value>(&text) {
            Ok(manifest) => {
                parse_marketplace_plugins(registry, &manifest, Origin::OfficialDirectory)
            }
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let walked = walk_plugins(&work, registry, &commit);
    for entry in walked {
        if !entries.iter().any(|e| e.slug == entry.slug) {
            entries.push(entry);
        }
    }
    let _ = fs::remove_dir_all(&work);
    write_snapshot(catalog_dir, &registry.id, entries)
}

fn yaml_str<'a>(node: &'a yaml_rust2::Yaml, key: &str) -> Option<&'a str> {
    node[key].as_str()
}

fn sync_docker_mcp(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    let (_mirror, commit, work) = checkout_registry_mirror(catalog_dir, registry)?;
    let servers = work.join(registry.manifest_path.as_deref().unwrap_or("servers"));
    let mut entries = Vec::new();
    if let Ok(read) = fs::read_dir(&servers) {
        for entry in read.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let yaml_path = dir.join("server.yaml");
            let Ok(text) = fs::read_to_string(&yaml_path) else {
                continue;
            };
            let Ok(docs) = YamlLoader::load_from_str(&text) else {
                continue;
            };
            let Some(doc) = docs.first() else {
                continue;
            };
            let name = yaml_str(doc, "name")
                .or_else(|| dir.file_name().and_then(|n| n.to_str()))
                .unwrap_or_default();
            let Some(slug) = slugify(name) else {
                continue;
            };
            let desc = yaml_str(doc, "description").unwrap_or("");
            let source = &doc["source"];
            let repo = yaml_str(source, "project")
                .or_else(|| yaml_str(source, "url"))
                .map(str::to_owned);
            let pinned = yaml_str(source, "commit")
                .map(str::to_owned)
                .or_else(|| Some(commit.clone()));
            let image = yaml_str(doc, "image").map(str::to_owned);
            let mut catalog_entry = discovered_entry(
                registry,
                DiscoveredSpec {
                    slug: slug.clone(),
                    title: name.to_owned(),
                    description: desc.to_owned(),
                    kind: ItemKind::McpServer,
                    origin: Origin::OfficialDirectory,
                    repo,
                    path: Some(format!("servers/{slug}")),
                    pinned,
                    listing_url: registry.homepage.clone(),
                },
            );
            if let Some(image) = image {
                catalog_entry.distributions = vec![Distribution {
                    id: "docker-oci".to_owned(),
                    mode: HostingMode::ContainerOci,
                    transport: Transport::Stdio,
                    runtime: json!({ "image": image }),
                    auth: AuthSpec::default(),
                    egress: EgressSpec {
                        offline_capable: false,
                        hosts: Vec::new(),
                    },
                }];
            }
            fill_compatibility(&mut catalog_entry);
            entries.push(catalog_entry);
        }
    }
    let _ = fs::remove_dir_all(&work);
    write_snapshot(catalog_dir, &registry.id, entries)
}

async fn http_get_json(url: &str, auth_env: Option<&str>) -> Result<Value, SyncError> {
    let client = reqwest::Client::builder()
        .user_agent("catalogd")
        .build()
        .map_err(|_| SyncError::Failed)?;
    let mut req = client.get(url);
    if let Some(var) = auth_env {
        match std::env::var(var) {
            Ok(token) if !token.is_empty() => {
                req = req.bearer_auth(token);
            }
            _ => return Err(SyncError::Failed),
        }
    }
    let response = req.send().await.map_err(|_| SyncError::Unavailable)?;
    if !response.status().is_success() {
        tracing::warn!(
            status = response.status().as_u16(),
            "registry HTTP sync failed"
        );
        return Err(SyncError::Unavailable);
    }
    response
        .json::<Value>()
        .await
        .map_err(|_| SyncError::Failed)
}

/// Where the MCP Registry v0.1 API puts a server's status.
const MCP_REGISTRY_OFFICIAL_META: &str = "io.modelcontextprotocol.registry/official";

fn mcp_status_active(server: &Value) -> bool {
    let status = server
        .get("_meta")
        .and_then(|m| m.get(MCP_REGISTRY_OFFICIAL_META))
        .and_then(|m| m.get("status"))
        .and_then(Value::as_str)
        .or_else(|| server.get("status").and_then(Value::as_str))
        .or_else(|| {
            server
                .get("server")
                .and_then(|s| s.get("status"))
                .and_then(Value::as_str)
        })
        .unwrap_or("active");
    status.eq_ignore_ascii_case("active")
}

/// Servers asked for per MCP Registry page (the registry's maximum is 100).
const MCP_REGISTRY_PAGE_LIMIT: usize = 100;
/// Upper bound on pages per sync, so a registry that never stops returning a
/// cursor cannot keep the refresh loop busy forever (200 x 100 servers).
const MCP_REGISTRY_MAX_PAGES: usize = 200;

/// Percent-encodes a query value (RFC 3986 unreserved characters pass).
fn encode_query_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The first-page URL of an MCP Registry listing: `version=latest`,
/// `include_deleted=true` and the page size, unless the configured URL
/// already sets them.
fn mcp_registry_base_url(configured: &str) -> String {
    let mut url = configured.to_owned();
    let mut add = |param: &str| {
        let key = param.split('=').next().unwrap_or(param);
        if !url.contains(&format!("{key}=")) {
            url.push(if url.contains('?') { '&' } else { '?' });
            url.push_str(param);
        }
    };
    add("version=latest");
    add("include_deleted=true");
    add(&format!("limit={MCP_REGISTRY_PAGE_LIMIT}"));
    url
}

/// Fetches every page of an MCP Registry listing by following
/// `metadata.nextCursor`. A failed page fails the whole sync, so a partial
/// list never replaces the previous snapshot.
async fn fetch_mcp_registry_servers(registry: &RegistryConfig) -> Result<Vec<Value>, SyncError> {
    let base = mcp_registry_base_url(&registry.url);
    let mut servers = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MCP_REGISTRY_MAX_PAGES {
        let url = match &cursor {
            Some(c) => format!("{base}&cursor={}", encode_query_value(c)),
            None => base.clone(),
        };
        let body = http_get_json(&url, registry.auth_env.as_deref()).await?;
        if let Some(page) = body.get("servers").and_then(Value::as_array) {
            servers.extend(page.iter().cloned());
        }
        let next = body
            .get("metadata")
            .and_then(|m| m.get("nextCursor"))
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        match next {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            _ => return Ok(servers),
        }
    }
    tracing::warn!(
        registry = %registry.id,
        pages = MCP_REGISTRY_MAX_PAGES,
        "MCP Registry page cap reached; snapshot is partial"
    );
    Ok(servers)
}

async fn sync_mcp_registry(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    let servers = fetch_mcp_registry_servers(registry).await?;
    let mut entries = Vec::new();
    for server in servers {
        if !mcp_status_active(&server) {
            continue;
        }
        let inner = server.get("server").unwrap_or(&server);
        let name = inner
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // The whole reverse-DNS name: thousands of servers share a last
        // segment such as `mcp`, and the slug is the entry id.
        let Some(slug) = slugify(name) else {
            continue;
        };
        let desc = inner
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let repo = inner
            .get("repository")
            .and_then(|r| r.get("url"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let listing = inner
            .get("websiteUrl")
            .and_then(Value::as_str)
            .map(str::to_owned);
        entries.push(discovered_entry(
            registry,
            DiscoveredSpec {
                slug,
                title: name.to_owned(),
                description: desc.to_owned(),
                kind: ItemKind::McpServer,
                origin: Origin::PublicRegistry,
                repo,
                path: None,
                pinned: inner
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                listing_url: listing,
            },
        ));
    }
    write_snapshot(catalog_dir, &registry.id, entries)
}

async fn sync_skills_sh(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    let body = http_get_json(&registry.url, registry.auth_env.as_deref()).await?;
    let skills = body
        .get("skills")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| body.as_array().cloned())
        .unwrap_or_default();
    let mut entries = Vec::new();
    for skill in skills {
        if skill.get("isDuplicate").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let name = skill
            .get("name")
            .or_else(|| skill.get("slug"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(slug) = slugify(name) else {
            continue;
        };
        let desc = skill
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let repo = skill
            .get("repo")
            .or_else(|| skill.get("repository"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut entry = discovered_entry(
            registry,
            DiscoveredSpec {
                slug,
                title: name.to_owned(),
                description: desc.to_owned(),
                kind: ItemKind::Skill,
                origin: Origin::PublicRegistry,
                repo,
                path: skill.get("path").and_then(Value::as_str).map(str::to_owned),
                pinned: None,
                listing_url: skill.get("url").and_then(Value::as_str).map(str::to_owned),
            },
        );
        entry.trust_tier = TrustTier::CommunityUnverified;
        let has_scripts = skill.get("hasScripts").and_then(Value::as_bool) == Some(true)
            || skill
                .get("scripts")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
        if has_scripts {
            entry.security_signals.has_skill_scripts = true;
            entry.security_signals.has_executable_code = true;
        }
        fill_compatibility(&mut entry);
        entries.push(entry);
    }
    write_snapshot(catalog_dir, &registry.id, entries)
}

async fn sync_glama(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    if registry.auth_env.is_none() {
        return Err(SyncError::Failed);
    }
    let url = if registry.url.ends_with("/servers") {
        registry.url.clone()
    } else {
        format!("{}/servers", registry.url.trim_end_matches('/'))
    };
    let body = http_get_json(&url, registry.auth_env.as_deref()).await?;
    let servers = body
        .get("servers")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| body.as_array().cloned())
        .unwrap_or_default();
    let mut entries = Vec::new();
    for server in servers {
        let name = server
            .get("name")
            .or_else(|| server.get("slug"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(slug) = slugify(name) else {
            continue;
        };
        let desc = server
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let listing = server
            .get("url")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| Some(format!("https://glama.ai/mcp/servers/{slug}")));
        let mut entry = discovered_entry(
            registry,
            DiscoveredSpec {
                slug: slug.clone(),
                title: name.to_owned(),
                description: desc.to_owned(),
                kind: ItemKind::McpServer,
                origin: Origin::PublicRegistry,
                repo: server
                    .get("repository")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                path: None,
                pinned: None,
                listing_url: listing,
            },
        );
        if let Some(src) = entry.sources.first_mut() {
            src.attribution = Some(crate::schema::Attribution {
                required: true,
                provider: "Glama".to_owned(),
                url: "https://glama.ai/mcp".to_owned(),
            });
            src.license_policy = Some("display-only-no-git-redist".to_owned());
        }
        entries.push(entry);
    }
    write_snapshot(catalog_dir, &registry.id, entries)
}

/// Sync one registry. Disabled and `manual_only` registries are skipped.
pub async fn sync_registry(catalog_dir: &Path, registry: &RegistryConfig) -> Result<(), SyncError> {
    if !registry.enabled || registry.source_type == SourceType::ManualOnly {
        return Ok(());
    }
    tracing::info!(registry = %registry.id, adapter = ?registry.source_type, "syncing registry");
    match registry.source_type {
        SourceType::GitPlugins => {
            let catalog_dir = catalog_dir.to_path_buf();
            let registry = registry.clone();
            tokio::task::spawn_blocking(move || sync_git_plugins(&catalog_dir, &registry))
                .await
                .map_err(|_| SyncError::Failed)?
        }
        SourceType::ClaudeMarketplaceGit => {
            let catalog_dir = catalog_dir.to_path_buf();
            let registry = registry.clone();
            tokio::task::spawn_blocking(move || sync_claude_marketplace(&catalog_dir, &registry))
                .await
                .map_err(|_| SyncError::Failed)?
        }
        SourceType::OpenaiMarketplaceGit => {
            let catalog_dir = catalog_dir.to_path_buf();
            let registry = registry.clone();
            tokio::task::spawn_blocking(move || sync_openai_marketplace(&catalog_dir, &registry))
                .await
                .map_err(|_| SyncError::Failed)?
        }
        SourceType::DockerMcpGit => {
            let catalog_dir = catalog_dir.to_path_buf();
            let registry = registry.clone();
            tokio::task::spawn_blocking(move || sync_docker_mcp(&catalog_dir, &registry))
                .await
                .map_err(|_| SyncError::Failed)?
        }
        SourceType::McpRegistryHttp => sync_mcp_registry(catalog_dir, registry).await,
        SourceType::SkillsShHttp => sync_skills_sh(catalog_dir, registry).await,
        SourceType::GlamaHttp => sync_glama(catalog_dir, registry).await,
        SourceType::ManualOnly => Ok(()),
    }
}

pub async fn sync_enabled_registries(catalog_dir: &Path) {
    for registry in load_registries(catalog_dir) {
        if let Err(err) = sync_registry(catalog_dir, &registry).await {
            tracing::warn!(registry = %registry.id, "registry sync failed");
            let _ = err;
        }
    }
}

/// Custom-source discovery: walk a fetched git_plugins mirror into Zone 2.
pub fn sync_custom_git_source(
    catalog_dir: &Path,
    source_id: &str,
    url: &str,
    rev: &str,
    auth_env: Option<&str>,
    trust: TrustTier,
) -> Result<String, SyncError> {
    let mirror = git::ensure_mirror(catalog_dir, source_id, url, auth_env)
        .map_err(|_| SyncError::Unavailable)?;
    let commit = git::resolve_ref(&mirror, rev).map_err(|_| SyncError::Unavailable)?;
    let work = catalog_dir.join(".sync-work").join(source_id);
    git::checkout_commit(&mirror, &commit, &work).map_err(|_| SyncError::Unavailable)?;
    let registry = RegistryConfig {
        id: source_id.to_owned(),
        title: source_id.to_owned(),
        category: crate::schema::RegistryCategory::Custom,
        source_type: SourceType::GitPlugins,
        url: url.to_owned(),
        homepage: None,
        r#ref: Some(rev.to_owned()),
        manifest_path: None,
        auth_env: auth_env.map(str::to_owned),
        trust_ceiling: trust,
        enabled: true,
        sync_mode: crate::schema::SyncMode::Manual,
        attribution_required: false,
        license_policy: None,
        filters: None,
        notes: None,
    };
    let entries = walk_plugins(&work, &registry, &commit);
    let _ = fs::remove_dir_all(&work);
    write_snapshot(catalog_dir, source_id, entries)?;
    Ok(commit)
}

#[cfg(test)]
mod tests {
    use super::{encode_query_value, mcp_registry_base_url};

    #[test]
    fn mcp_registry_base_url_adds_missing_params_once() {
        assert_eq!(
            mcp_registry_base_url("https://r.example/v0.1/servers"),
            "https://r.example/v0.1/servers?version=latest&include_deleted=true&limit=100"
        );
        assert_eq!(
            mcp_registry_base_url("https://r.example/v0.1/servers?limit=20&version=latest"),
            "https://r.example/v0.1/servers?limit=20&version=latest&include_deleted=true"
        );
    }

    #[test]
    fn cursor_is_percent_encoded() {
        assert_eq!(
            encode_query_value("ai.acepath/stem-tutor:1.0.0"),
            "ai.acepath%2Fstem-tutor%3A1.0.0"
        );
        assert_eq!(encode_query_value("a b&c=d"), "a%20b%26c%3Dd");
    }
}

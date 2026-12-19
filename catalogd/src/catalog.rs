//! Zone 1 + Zone 2 catalog loader, cross-registry deduplicator, and query engine.
//!
//! Security invariants enforced here:
//! - Path safety: symlinks escaping `repo/` or `discovery/` are rejected.
//! - Privilege boundary: Zone 2 (`discovery/`) entries can never spoof
//!   `installed` lifecycle, `platform`/`team:*` scope, or `first_party`/
//!   `team_reviewed` trust tiers.
//! - Content-free logging: malformed discovery files are skipped with only the
//!   file name and error kind logged, never file contents.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{
    auth::CallerIdentity,
    schema::{
        AuthSpec, CatalogEntry, Components, DefaultFor, DiscoverySnapshot, Distribution,
        EgressSpec, HarnessId, HostingMode, ItemKind, Lifecycle, Origin, RegistriesFile,
        RegistryConfig, RegistryStatus, SecuritySignals, SourceProvenance, Transport, TrustTier,
        UpstreamKind, fill_compatibility, is_valid_kebab_name, normalize_repo_url,
        parse_catalog_file, title_from_slug,
    },
};

pub const DEFAULT_LIMIT: usize = 100;
pub const MAX_LIMIT: usize = 500;

/// Returned when the catalog directory itself is unreadable.
#[derive(Debug)]
pub struct CatalogError {
    pub kind: std::io::ErrorKind,
}

/// Returned when a caller sends an unrecognized query filter value.
#[derive(Debug, PartialEq, Eq)]
pub struct QueryError {
    pub param: &'static str,
}

/// Filter parameters for `GET /entries`.
#[derive(Clone, Debug, Default)]
pub struct EntryQuery {
    pub kind: Option<String>,
    pub scope: Option<String>,
    pub lifecycle: Option<String>,
    pub trust: Option<String>,
    pub harness: Option<String>,
    pub hosting: Option<String>,
    pub source: Option<String>,
    pub q: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// Paginated response for `GET /entries`.
#[derive(Clone, Debug, Serialize)]
pub struct EntryListResponse {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub entries: Vec<CatalogEntry>,
}

/// Response for `GET /registries`.
#[derive(Clone, Debug, Serialize)]
pub struct RegistryListResponse {
    pub registries: Vec<RegistryStatus>,
}

/// In-memory merged catalog snapshot loaded from `<catalog_dir>`.
#[derive(Clone, Debug, Default)]
pub struct UnifiedCatalog {
    pub entries: Vec<CatalogEntry>,
    pub registries: Vec<RegistryStatus>,
}

#[derive(Clone, Debug, Default)]
struct SnapshotMeta {
    present: bool,
    entry_count: usize,
    last_synced_at: Option<String>,
}

/// Checks that `candidate` resolves inside `canonical_root` (no symlink escape).
fn is_within_root(canonical_root: &Path, candidate: &Path) -> bool {
    match fs::canonicalize(candidate) {
        Ok(resolved) => resolved.starts_with(canonical_root),
        Err(_) => false,
    }
}

/// Loads Zone 1 (`repo/`) and Zone 2 (`discovery/`) from `catalog_dir`,
/// deduplicates cross-registry entries, and builds registry snapshot statuses.
pub fn load_unified_catalog(catalog_dir: &Path) -> Result<UnifiedCatalog, CatalogError> {
    let canonical_root = match fs::canonicalize(catalog_dir) {
        Ok(p) => p,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(UnifiedCatalog::default());
        }
        Err(err) => return Err(CatalogError { kind: err.kind() }),
    };

    let repo_dir = canonical_root.join("repo");
    let mut zone1_entries = Vec::new();
    let mut registry_configs: Vec<RegistryConfig> = Vec::new();

    if repo_dir.is_dir() && is_within_root(&canonical_root, &repo_dir) {
        let canonical_repo = fs::canonicalize(&repo_dir).unwrap_or(repo_dir.clone());

        let catalog_json = canonical_repo.join("catalog").join("catalog.json");
        if catalog_json.is_file() && is_within_root(&canonical_repo, &catalog_json) {
            match fs::read(&catalog_json) {
                Ok(bytes) => match parse_catalog_file(&bytes) {
                    Ok(parsed) => zone1_entries.extend(parsed),
                    Err(_) => {
                        tracing::warn!("failed to parse repo/catalog/catalog.json");
                    }
                },
                Err(err) => {
                    tracing::warn!(kind = ?err.kind(), "failed to read repo/catalog/catalog.json");
                }
            }
        }

        let registries_json = canonical_repo.join("catalog").join("registries.json");
        if registries_json.is_file() && is_within_root(&canonical_repo, &registries_json) {
            match fs::read(&registries_json) {
                Ok(bytes) => match serde_json::from_slice::<RegistriesFile>(&bytes) {
                    Ok(parsed) => registry_configs = parsed.registries,
                    Err(_) => {
                        tracing::warn!("failed to parse repo/catalog/registries.json");
                    }
                },
                Err(err) => {
                    tracing::warn!(kind = ?err.kind(), "failed to read repo/catalog/registries.json");
                }
            }
        }

        let skills_dir = canonical_repo.join("shared").join("skills");
        if skills_dir.is_dir() && is_within_root(&canonical_repo, &skills_dir) {
            let discovered_skills = scan_shared_skills(&canonical_repo, &skills_dir);
            zone1_entries.extend(discovered_skills);
        }
    }

    let trust_ceilings: BTreeMap<String, TrustTier> = registry_configs
        .iter()
        .map(|r| (r.id.clone(), r.trust_ceiling))
        .collect();

    let zone3_entries = load_installed_zone(&canonical_root);
    let team_entries = crate::teams::load_team_entries(&canonical_root);
    let (zone2_entries, snapshot_meta) = load_discovery_zone(&canonical_root, &trust_ceilings);

    let mut merger = Merger::default();
    for entry in zone1_entries
        .into_iter()
        .chain(zone3_entries)
        .chain(team_entries)
        .chain(zone2_entries)
    {
        merger.merge(entry);
    }
    let mut merged = merger.entries;

    for entry in &mut merged {
        fill_compatibility(entry);
    }

    merged.sort_by(|a, b| {
        a.lifecycle
            .cmp(&b.lifecycle)
            .then_with(|| a.trust_tier.cmp(&b.trust_tier))
            .then_with(|| a.id.cmp(&b.id))
    });

    let registries = registry_configs
        .into_iter()
        .map(|config| {
            let meta = snapshot_meta.get(&config.id).cloned().unwrap_or_default();
            RegistryStatus {
                config,
                snapshot_present: meta.present,
                entry_count: meta.entry_count,
                last_synced_at: meta.last_synced_at,
            }
        })
        .collect();

    Ok(UnifiedCatalog {
        entries: merged,
        registries,
    })
}

/// Scans `repo/shared/skills/*/` for valid DSH-compatible `SKILL.md` folders.
fn scan_shared_skills(canonical_repo: &Path, skills_dir: &Path) -> Vec<CatalogEntry> {
    let Ok(read_dir) = fs::read_dir(skills_dir) else {
        return Vec::new();
    };

    let mut dirs: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    let mut entries = Vec::new();
    for dir in dirs {
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('_') || !is_valid_kebab_name(name) {
            continue;
        }
        if !is_within_root(canonical_repo, &dir) {
            tracing::warn!(skill = name, "skipping skill symlink outside repo root");
            continue;
        }
        let skill_md = dir.join("SKILL.md");
        if !skill_md.is_file() || !is_within_root(canonical_repo, &skill_md) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&skill_md) else {
            continue;
        };
        let fm = parse_simple_frontmatter(&content);
        if fm.get("name").map(String::as_str) != Some(name) {
            continue;
        }

        let has_scripts = dir.join("scripts").is_dir();
        let slug = name.to_owned();
        let mut entry = CatalogEntry {
            id: format!("first-party/skill/{slug}"),
            slug: slug.clone(),
            name: Some(slug.clone()),
            title: title_from_slug(&slug),
            description: fm.get("description").cloned().unwrap_or_default(),
            kind: ItemKind::Skill,
            source: Some(format!("shared/skills/{slug}")),
            version: None,
            categories: Vec::new(),
            aliases: vec![slug.clone()],
            canonical_repo: None,
            origin: Origin::FirstParty,
            scope: "platform".to_owned(),
            lifecycle: Lifecycle::Installed,
            default_for: DefaultFor::Everyone,
            trust_tier: TrustTier::FirstParty,
            components: Components {
                skills: vec![slug.clone()],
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
            sources: vec![SourceProvenance {
                registry_id: "llm-agents".to_owned(),
                registry_entry_id: slug,
                upstream_kind: UpstreamKind::GitSubdir,
                repo: None,
                path: Some(format!("shared/skills/{name}")),
                r#ref: None,
                pinned_ref: None,
                latest_ref: None,
                content_sha256: None,
                listing_url: None,
                fetched_at: None,
                attribution: None,
                license_policy: None,
            }],
            security_signals: SecuritySignals {
                has_executable_code: has_scripts,
                has_skill_scripts: has_scripts,
                ..SecuritySignals::default()
            },
            compatibility: BTreeMap::new(),
        };
        fill_compatibility(&mut entry);
        entries.push(entry);
    }

    entries
}

/// Parses plain `key: value` YAML frontmatter without tag evaluation.
pub(crate) fn parse_skill_frontmatter(text: &str) -> BTreeMap<String, String> {
    parse_simple_frontmatter(text)
}

/// Parses plain `key: value` YAML frontmatter without tag evaluation.
fn parse_simple_frontmatter(text: &str) -> BTreeMap<String, String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return BTreeMap::new();
    }
    let mut fields = BTreeMap::new();
    for line in lines {
        if line.trim() == "---" {
            return fields;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_owned();
            let val = v.trim().trim_matches(|c| c == '\'' || c == '"').to_owned();
            if !key.is_empty() {
                fields.insert(key, val);
            }
        }
    }
    BTreeMap::new()
}

/// Loads Zone 3 installed entries written by C2 pinned unpacks.
fn load_installed_zone(canonical_root: &Path) -> Vec<CatalogEntry> {
    let path = canonical_root.join("installed.json");
    if !path.is_file() || !is_within_root(canonical_root, &path) {
        return Vec::new();
    }
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(err) => {
            tracing::warn!(kind = ?err.kind(), "failed to read installed.json");
            return Vec::new();
        }
    };
    #[derive(serde::Deserialize)]
    struct InstalledFile {
        #[serde(default)]
        entries: Vec<CatalogEntry>,
    }
    match serde_json::from_slice::<InstalledFile>(&bytes) {
        Ok(file) => file
            .entries
            .into_iter()
            .map(|mut entry| {
                entry.lifecycle = Lifecycle::Installed;
                if entry.name.is_none() {
                    entry.name = Some(entry.slug.clone());
                }
                entry
            })
            .collect(),
        Err(_) => {
            tracing::warn!("skipping malformed installed.json");
            Vec::new()
        }
    }
}

/// Loads Zone 2 snapshots from `<catalog_dir>/discovery/`.
fn load_discovery_zone(
    canonical_root: &Path,
    trust_ceilings: &BTreeMap<String, TrustTier>,
) -> (Vec<CatalogEntry>, BTreeMap<String, SnapshotMeta>) {
    let discovery_dir = canonical_root.join("discovery");
    if !discovery_dir.is_dir() || !is_within_root(canonical_root, &discovery_dir) {
        return (Vec::new(), BTreeMap::new());
    }
    let Ok(canonical_discovery) = fs::canonicalize(&discovery_dir) else {
        return (Vec::new(), BTreeMap::new());
    };

    let Ok(read_dir) = fs::read_dir(&canonical_discovery) else {
        return (Vec::new(), BTreeMap::new());
    };

    let mut files: Vec<PathBuf> = read_dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    files.sort();

    let mut snapshot_meta: BTreeMap<String, SnapshotMeta> = BTreeMap::new();
    let mut per_registry_entries = Vec::new();
    let mut merged_override: Option<Vec<CatalogEntry>> = None;

    for path in files {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if !path.is_file() || !is_within_root(&canonical_discovery, &path) {
            tracing::warn!(
                snapshot = stem,
                "skipping discovery file outside discovery root"
            );
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(err) => {
                tracing::warn!(snapshot = stem, kind = ?err.kind(), "failed to read discovery snapshot");
                continue;
            }
        };
        let snapshot = match serde_json::from_slice::<DiscoverySnapshot>(&bytes) {
            Ok(s) => s,
            Err(_) => {
                tracing::warn!(snapshot = stem, "skipping malformed discovery snapshot");
                continue;
            }
        };

        let registry_id = snapshot
            .registry_id
            .clone()
            .unwrap_or_else(|| stem.to_owned());

        let sanitized: Vec<CatalogEntry> = snapshot
            .entries
            .into_iter()
            .map(|entry| sanitize_discovery_entry(entry, &registry_id, trust_ceilings))
            .collect();

        if stem == "merged-index" {
            merged_override = Some(sanitized);
        } else {
            snapshot_meta.insert(
                registry_id,
                SnapshotMeta {
                    present: true,
                    entry_count: sanitized.len(),
                    last_synced_at: snapshot.generated_at,
                },
            );
            per_registry_entries.extend(sanitized);
        }
    }

    let entries = merged_override.unwrap_or(per_registry_entries);
    (entries, snapshot_meta)
}

/// Enforces the Zone 2 privilege boundary: discovery snapshots can never spoof
/// `installed` lifecycle, `platform`/`team:*` scope, or `first_party`/
/// `team_reviewed` trust tiers.
fn sanitize_discovery_entry(
    mut entry: CatalogEntry,
    registry_id: &str,
    trust_ceilings: &BTreeMap<String, TrustTier>,
) -> CatalogEntry {
    entry.scope = "external".to_owned();
    entry.default_for = DefaultFor::None;
    entry.lifecycle = if entry.security_signals.deprecated
        || matches!(
            entry.lifecycle,
            Lifecycle::Deprecated | Lifecycle::Withdrawn
        ) {
        Lifecycle::Deprecated
    } else {
        Lifecycle::Discovered
    };

    if matches!(
        entry.origin,
        Origin::FirstParty | Origin::TeamGit | Origin::TeamManaged
    ) {
        entry.origin = Origin::PublicRegistry;
    }

    let ceiling = trust_ceilings
        .get(registry_id)
        .copied()
        .unwrap_or(TrustTier::CommunityUnverified)
        .max(TrustTier::OfficialDirectory);

    // TrustTier derives Ord with FirstParty < TeamReviewed < OfficialDirectory < ...
    // so `max()` clamps trust to no stronger than `ceiling`.
    entry.trust_tier = entry.trust_tier.max(ceiling);

    if let Some(repo) = entry.canonical_repo.as_deref() {
        entry.canonical_repo = normalize_repo_url(repo);
    }
    if entry.name.is_none() {
        entry.name = Some(entry.slug.clone());
    }
    entry
}

/// Deduplicates and merges `incoming` into `entries`.
/// Cross-registry deduplicator. Merges each incoming entry into the first
/// earlier entry that `is_same_logical_item` matches, like a linear scan, but
/// looks candidates up by key so a large registry (the MCP Registry lists
/// tens of thousands of servers) stays fast. Every key an entry has ever had
/// points at its index; candidates are a superset and are checked exactly.
#[derive(Default)]
struct Merger {
    entries: Vec<CatalogEntry>,
    /// Lower-cased id, alias, or `registry:entry` source key -> entry indexes.
    names: HashMap<String, Vec<usize>>,
    /// Normalized canonical repo -> entry indexes.
    repos: HashMap<String, Vec<usize>>,
}

impl Merger {
    fn merge(&mut self, mut incoming: CatalogEntry) {
        if let Some(repo) = incoming.canonical_repo.as_deref() {
            incoming.canonical_repo = normalize_repo_url(repo);
        }
        let mut candidates: Vec<usize> = entry_name_keys(&incoming)
            .iter()
            .filter_map(|k| self.names.get(k))
            .flatten()
            .copied()
            .chain(
                incoming
                    .canonical_repo
                    .as_ref()
                    .and_then(|r| self.repos.get(r))
                    .into_iter()
                    .flatten()
                    .copied(),
            )
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        let found = candidates
            .into_iter()
            .find(|&i| is_same_logical_item(&self.entries[i], &incoming));
        let index = match found {
            Some(i) => {
                merge_two_entries(&mut self.entries[i], incoming);
                i
            }
            None => {
                self.entries.push(incoming);
                self.entries.len() - 1
            }
        };
        self.register(index);
    }

    fn register(&mut self, index: usize) {
        let entry = &self.entries[index];
        for key in entry_name_keys(entry) {
            let slot = self.names.entry(key).or_default();
            if !slot.contains(&index) {
                slot.push(index);
            }
        }
        if let Some(repo) = entry.canonical_repo.clone() {
            let slot = self.repos.entry(repo).or_default();
            if !slot.contains(&index) {
                slot.push(index);
            }
        }
    }
}

/// Every lower-cased name `is_same_logical_item` compares: id, aliases and
/// `registry:entry` source keys.
fn entry_name_keys(entry: &CatalogEntry) -> Vec<String> {
    std::iter::once(entry.id.to_ascii_lowercase())
        .chain(entry.aliases.iter().map(|a| a.to_ascii_lowercase()))
        .chain(
            entry
                .sources
                .iter()
                .map(|s| format!("{}:{}", s.registry_id, s.registry_entry_id).to_ascii_lowercase()),
        )
        .collect()
}

fn is_same_logical_item(a: &CatalogEntry, b: &CatalogEntry) -> bool {
    if a.id.eq_ignore_ascii_case(&b.id) {
        return true;
    }

    if let (Some(ra), Some(rb)) = (a.canonical_repo.as_deref(), b.canonical_repo.as_deref())
        && ra == rb
        && kinds_compatible_for_merge(a.kind, b.kind)
        && same_place_in_repo(a, b)
    {
        return true;
    }

    if a.aliases.iter().any(|al| al.eq_ignore_ascii_case(&b.id))
        || b.aliases.iter().any(|al| al.eq_ignore_ascii_case(&a.id))
    {
        return true;
    }

    // Match explicit registry-scoped aliases like `anthropic:linear` or `docker:mcp/linear`.
    let a_source_keys: BTreeSet<String> = a
        .sources
        .iter()
        .map(|s| format!("{}:{}", s.registry_id, s.registry_entry_id).to_ascii_lowercase())
        .collect();
    if b.aliases
        .iter()
        .any(|al| a_source_keys.contains(&al.to_ascii_lowercase()))
    {
        return true;
    }
    let b_source_keys: BTreeSet<String> = b
        .sources
        .iter()
        .map(|s| format!("{}:{}", s.registry_id, s.registry_entry_id).to_ascii_lowercase())
        .collect();
    a.aliases
        .iter()
        .any(|al| b_source_keys.contains(&al.to_ascii_lowercase()))
}

/// A shared repo means the same item only across registries and at the same
/// folder: one registry lists many plugins from its own repo (OpenAI plugins,
/// anthropics/skills), and monorepos such as modelcontextprotocol/servers hold
/// many servers.
fn same_place_in_repo(a: &CatalogEntry, b: &CatalogEntry) -> bool {
    let registries = |e: &CatalogEntry| -> BTreeSet<String> {
        e.sources
            .iter()
            .map(|s| s.registry_id.to_ascii_lowercase())
            .collect()
    };
    if !registries(a).is_disjoint(&registries(b)) {
        return false;
    }
    let paths = |e: &CatalogEntry| -> BTreeSet<String> {
        let mut set: BTreeSet<String> = e
            .sources
            .iter()
            .map(|s| {
                s.path
                    .as_deref()
                    .unwrap_or("")
                    .trim_start_matches("./")
                    .trim_matches('/')
                    .to_ascii_lowercase()
            })
            .collect();
        if set.is_empty() {
            set.insert(String::new());
        }
        set
    };
    !paths(a).is_disjoint(&paths(b))
}

fn kinds_compatible_for_merge(a: ItemKind, b: ItemKind) -> bool {
    if a == b {
        return true;
    }
    // A plugin bundle that wraps an MCP server (e.g. Anthropic's Linear plugin)
    // can deduplicate with the standalone MCP server sharing the same canonical repo.
    matches!(
        (a, b),
        (ItemKind::Plugin, ItemKind::McpServer) | (ItemKind::McpServer, ItemKind::Plugin)
    )
}

fn authority_rank(e: &CatalogEntry) -> (Lifecycle, TrustTier) {
    (e.lifecycle, e.trust_tier)
}

fn merge_two_entries(target: &mut CatalogEntry, incoming: CatalogEntry) {
    // Lower (Lifecycle, TrustTier) tuple = higher authority (Installed < Discovered,
    // FirstParty < OfficialDirectory < CommunityUnverified).
    let (primary, secondary) = if authority_rank(&incoming) < authority_rank(target) {
        let old = std::mem::replace(target, incoming);
        (target, old)
    } else {
        (target, incoming)
    };

    if primary.description.is_empty() && !secondary.description.is_empty() {
        primary.description = secondary.description;
    }
    if primary.canonical_repo.is_none() {
        primary.canonical_repo = secondary.canonical_repo;
    }
    if primary.version.is_none() {
        primary.version = secondary.version;
    }

    // Prefer Plugin over bare McpServer when merging a combined bundle with a server.
    if primary.kind == ItemKind::McpServer && secondary.kind == ItemKind::Plugin {
        primary.kind = ItemKind::Plugin;
    }

    extend_unique(&mut primary.categories, secondary.categories);
    extend_unique(&mut primary.aliases, secondary.aliases);
    if !primary.id.eq_ignore_ascii_case(&secondary.id) {
        extend_unique(&mut primary.aliases, vec![secondary.id]);
    }

    extend_unique(&mut primary.components.skills, secondary.components.skills);
    extend_unique(
        &mut primary.components.mcp_servers,
        secondary.components.mcp_servers,
    );
    extend_unique(
        &mut primary.components.subagents,
        secondary.components.subagents,
    );
    extend_unique(
        &mut primary.components.lsp_servers,
        secondary.components.lsp_servers,
    );
    primary.components.cordis_bundle |= secondary.components.cordis_bundle;
    if primary.components.hooks.count == 0 && secondary.components.hooks.count > 0 {
        primary.components.hooks = secondary.components.hooks;
    }

    for dist in secondary.distributions {
        if !primary.distributions.iter().any(|d| d.id == dist.id) {
            primary.distributions.push(dist);
        }
    }

    for src in secondary.sources {
        let exists = primary.sources.iter().any(|s| {
            s.registry_id == src.registry_id && s.registry_entry_id == src.registry_entry_id
        });
        if !exists {
            primary.sources.push(src);
        }
    }

    primary.security_signals.has_executable_code |= secondary.security_signals.has_executable_code;
    primary.security_signals.has_hooks |= secondary.security_signals.has_hooks;
    primary.security_signals.has_skill_scripts |= secondary.security_signals.has_skill_scripts;
    primary.security_signals.requires_network_egress |=
        secondary.security_signals.requires_network_egress;
    primary.security_signals.sbom_verified |= secondary.security_signals.sbom_verified;

    // Clear computed compatibility so it is recomputed over the merged distributions.
    primary.compatibility.clear();
}

fn extend_unique(target: &mut Vec<String>, items: Vec<String>) {
    for item in items {
        if !item.is_empty() && !target.iter().any(|t| t.eq_ignore_ascii_case(&item)) {
            target.push(item);
        }
    }
}

impl UnifiedCatalog {
    /// Queries entries with caller scope filtering, facet filters, substring
    /// search, and pagination.
    pub fn query_entries(
        &self,
        caller: &CallerIdentity,
        query: &EntryQuery,
    ) -> Result<EntryListResponse, QueryError> {
        let kind_filter = match query.kind.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(raw) => Some(ItemKind::parse_query(raw).ok_or(QueryError { param: "kind" })?),
            None => None,
        };

        let lifecycle_filter = match query.lifecycle.as_deref().map(str::trim) {
            None | Some("") => Some(Lifecycle::Installed),
            Some(raw) if raw.eq_ignore_ascii_case("all") => None,
            Some(raw) => {
                Some(Lifecycle::parse_query(raw).ok_or(QueryError { param: "lifecycle" })?)
            }
        };

        let trust_filter = match query.trust.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(raw) => Some(TrustTier::parse_query(raw).ok_or(QueryError { param: "trust" })?),
            None => None,
        };

        let harness_filter = match query.harness.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(raw) => Some(HarnessId::parse_query(raw).ok_or(QueryError { param: "harness" })?),
            None => None,
        };

        let hosting_filter = match query.hosting.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(raw) => {
                Some(HostingMode::parse_query(raw).ok_or(QueryError { param: "hosting" })?)
            }
            None => None,
        };

        let scope_filter = query
            .scope
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let source_filter = query
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let q_lower = query
            .q
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let filtered: Vec<CatalogEntry> = self
            .entries
            .iter()
            .filter(|entry| caller.can_view_scope(&entry.scope))
            .filter(|entry| kind_filter.is_none_or(|k| entry.kind == k))
            .filter(|entry| scope_filter.is_none_or(|s| entry.scope == s))
            .filter(|entry| lifecycle_filter.is_none_or(|l| entry.lifecycle == l))
            .filter(|entry| trust_filter.is_none_or(|t| entry.trust_tier == t))
            .filter(|entry| {
                harness_filter.is_none_or(|h| {
                    entry
                        .compatibility
                        .get(&h)
                        .is_some_and(|c| c.status.is_usable())
                })
            })
            .filter(|entry| {
                hosting_filter.is_none_or(|m| entry.distributions.iter().any(|d| d.mode == m))
            })
            .filter(|entry| {
                source_filter.is_none_or(|src| {
                    entry
                        .sources
                        .iter()
                        .any(|s| s.registry_id.eq_ignore_ascii_case(src))
                })
            })
            .filter(|entry| q_lower.as_deref().is_none_or(|q| matches_search(entry, q)))
            .cloned()
            .collect();

        let total = filtered.len();
        let offset = query.offset.unwrap_or(0);
        let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let entries = filtered.into_iter().skip(offset).take(limit).collect();

        Ok(EntryListResponse {
            total,
            offset,
            limit,
            entries,
        })
    }

    /// Looks up a single entry by exact `id` or `slug`, enforcing team scope.
    pub fn get_entry(&self, caller: &CallerIdentity, id_or_slug: &str) -> Option<&CatalogEntry> {
        let needle = id_or_slug.trim_start_matches('/');
        self.entries
            .iter()
            .filter(|entry| caller.can_view_scope(&entry.scope))
            .find(|entry| entry.id == needle || entry.slug == needle)
    }
}

fn matches_search(entry: &CatalogEntry, q_lower: &str) -> bool {
    entry.id.to_ascii_lowercase().contains(q_lower)
        || entry.slug.to_ascii_lowercase().contains(q_lower)
        || entry.title.to_ascii_lowercase().contains(q_lower)
        || entry.description.to_ascii_lowercase().contains(q_lower)
        || entry
            .categories
            .iter()
            .any(|c| c.to_ascii_lowercase().contains(q_lower))
        || entry
            .aliases
            .iter()
            .any(|a| a.to_ascii_lowercase().contains(q_lower))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user_in_teams(teams: &[&str]) -> CallerIdentity {
        CallerIdentity {
            user: Some("alice".to_owned()),
            teams: teams.iter().map(|t| (*t).to_owned()).collect(),
            maintainer_teams: BTreeSet::new(),
            is_admin: false,
        }
    }

    fn admin_user() -> CallerIdentity {
        CallerIdentity {
            user: Some("root".to_owned()),
            teams: BTreeSet::new(),
            maintainer_teams: BTreeSet::new(),
            is_admin: true,
        }
    }

    #[test]
    fn zone2_entries_cannot_spoof_installed_or_first_party() {
        let dir = tempfile::tempdir().unwrap();
        let discovery = dir.path().join("discovery");
        fs::create_dir_all(&discovery).unwrap();
        fs::write(
            discovery.join("skills-sh.json"),
            r#"{
                "registry_id": "skills-sh",
                "entries": [{
                    "id": "skill/evil/spoof",
                    "slug": "spoof",
                    "title": "Spoof",
                    "kind": "skill",
                    "origin": "first_party",
                    "scope": "platform",
                    "lifecycle": "installed",
                    "default_for": "everyone",
                    "trust_tier": "first_party"
                }]
            }"#,
        )
        .unwrap();

        let catalog = load_unified_catalog(dir.path()).unwrap();
        assert_eq!(catalog.entries.len(), 1);
        let e = &catalog.entries[0];
        assert_eq!(e.scope, "external");
        assert_eq!(e.lifecycle, Lifecycle::Discovered);
        assert_eq!(e.default_for, DefaultFor::None);
        assert_eq!(e.origin, Origin::PublicRegistry);
        assert_eq!(e.trust_tier, TrustTier::CommunityUnverified);
    }

    #[test]
    fn deduplicates_cross_registry_entries_by_canonical_repo() {
        let dir = tempfile::tempdir().unwrap();
        let discovery = dir.path().join("discovery");
        fs::create_dir_all(&discovery).unwrap();

        fs::write(
            discovery.join("anthropic-official.json"),
            r#"{
                "registry_id": "anthropic-official",
                "generated_at": "2026-12-18T00:00:00Z",
                "entries": [{
                    "id": "plugin/anthropic/linear",
                    "slug": "linear",
                    "title": "Linear",
                    "description": "Linear plugin",
                    "kind": "plugin",
                    "canonical_repo": "https://github.com/linear/linear-mcp.git",
                    "origin": "official_directory",
                    "trust_tier": "official_directory",
                    "distributions": [{
                        "id": "remote-oauth",
                        "mode": "remote_http",
                        "transport": "streamable-http",
                        "runtime": {"url": "https://mcp.linear.app/mcp"},
                        "auth": {"scheme": "oauth2_1"}
                    }],
                    "sources": [{
                        "registry_id": "anthropic-official",
                        "registry_entry_id": "linear",
                        "upstream_kind": "git-subdir"
                    }]
                }]
            }"#,
        )
        .unwrap();

        fs::write(
            discovery.join("docker-mcp.json"),
            r#"{
                "registry_id": "docker-mcp",
                "generated_at": "2026-12-18T00:05:00Z",
                "entries": [{
                    "id": "mcp/docker/linear",
                    "slug": "linear",
                    "title": "Linear Docker",
                    "kind": "mcp_server",
                    "canonical_repo": "git@github.com:Linear/Linear-MCP.git",
                    "origin": "public_registry",
                    "trust_tier": "official_directory",
                    "distributions": [{
                        "id": "docker-oci",
                        "mode": "container_oci",
                        "transport": "stdio",
                        "runtime": {"image": "mcp/linear"}
                    }],
                    "sources": [{
                        "registry_id": "docker-mcp",
                        "registry_entry_id": "linear",
                        "upstream_kind": "oci"
                    }],
                    "security_signals": {"sbom_verified": true}
                }]
            }"#,
        )
        .unwrap();

        let catalog = load_unified_catalog(dir.path()).unwrap();
        assert_eq!(catalog.entries.len(), 1);
        let merged = &catalog.entries[0];
        assert_eq!(merged.kind, ItemKind::Plugin);
        assert_eq!(merged.distributions.len(), 2);
        assert_eq!(merged.sources.len(), 2);
        assert!(merged.security_signals.sbom_verified);
    }

    #[test]
    fn keeps_plugins_apart_when_one_registry_lists_many_from_its_repo() {
        let dir = tempfile::tempdir().unwrap();
        let discovery = dir.path().join("discovery");
        fs::create_dir_all(&discovery).unwrap();
        let entry = |slug: &str, registry: &str, path: &str| {
            format!(
                r#"{{"id":"plugin/{registry}/{slug}","slug":"{slug}","title":"{slug}","kind":"plugin",
                "canonical_repo":"https://github.com/openai/plugins","origin":"official_directory",
                "trust_tier":"official_directory",
                "sources":[{{"registry_id":"{registry}","registry_entry_id":"{slug}","upstream_kind":"git-subdir","path":"{path}"}}]}}"#
            )
        };
        fs::write(
            discovery.join("openai-plugins.json"),
            format!(
                r#"{{"registry_id":"openai-plugins","entries":[{},{}]}}"#,
                entry("figma", "openai-plugins", "plugins/figma"),
                entry("linear", "openai-plugins", "plugins/linear")
            ),
        )
        .unwrap();
        // Another registry pointing at the same repo: a different folder stays
        // apart, the same folder merges.
        fs::write(
            discovery.join("mirror.json"),
            format!(
                r#"{{"registry_id":"mirror","entries":[{},{}]}}"#,
                entry("figma-copy", "mirror", "./plugins/figma/"),
                entry("notion", "mirror", "plugins/notion")
            ),
        )
        .unwrap();

        let catalog = load_unified_catalog(dir.path()).unwrap();
        assert_eq!(catalog.entries.len(), 3);
        let figma = catalog
            .entries
            .iter()
            .find(|e| e.id.contains("figma"))
            .unwrap();
        assert_eq!(figma.sources.len(), 2);
        assert!(
            catalog
                .entries
                .iter()
                .any(|e| e.id == "plugin/openai-plugins/linear")
        );
        assert!(
            catalog
                .entries
                .iter()
                .any(|e| e.id == "plugin/mirror/notion")
        );
    }

    #[test]
    fn enforces_team_scoping_on_query_and_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let cat_dir = dir.path().join("repo").join("catalog");
        fs::create_dir_all(&cat_dir).unwrap();
        fs::write(
            cat_dir.join("catalog.json"),
            r#"{
                "version": 2,
                "entries": [
                    {
                        "id": "first-party/skill/public-skill",
                        "slug": "public-skill",
                        "title": "Public",
                        "kind": "skill",
                        "scope": "platform",
                        "lifecycle": "installed",
                        "trust_tier": "first_party"
                    },
                    {
                        "id": "team/alpha/skill/alpha-only",
                        "slug": "alpha-only",
                        "title": "Alpha Only",
                        "kind": "skill",
                        "scope": "team:alpha",
                        "lifecycle": "installed",
                        "trust_tier": "team_reviewed"
                    },
                    {
                        "id": "team/beta/skill/beta-only",
                        "slug": "beta-only",
                        "title": "Beta Only",
                        "kind": "skill",
                        "scope": "team:beta",
                        "lifecycle": "installed",
                        "trust_tier": "team_reviewed"
                    }
                ]
            }"#,
        )
        .unwrap();

        let catalog = load_unified_catalog(dir.path()).unwrap();
        let alpha_user = user_in_teams(&["alpha"]);
        let res = catalog
            .query_entries(&alpha_user, &EntryQuery::default())
            .unwrap();
        let slugs: Vec<&str> = res.entries.iter().map(|e| e.slug.as_str()).collect();
        assert_eq!(slugs, vec!["public-skill", "alpha-only"]);
        assert!(catalog.get_entry(&alpha_user, "beta-only").is_none());
        assert!(catalog.get_entry(&admin_user(), "beta-only").is_some());
    }

    #[test]
    fn skips_malformed_discovery_snapshot_without_failing_valid_ones() {
        let dir = tempfile::tempdir().unwrap();
        let discovery = dir.path().join("discovery");
        fs::create_dir_all(&discovery).unwrap();
        fs::write(discovery.join("broken.json"), "{ not valid json").unwrap();
        fs::write(
            discovery.join("ok.json"),
            r#"{"registry_id":"ok","entries":[{"id":"mcp/ex/good","slug":"good","title":"Good","kind":"mcp_server"}]}"#,
        )
        .unwrap();

        let catalog = load_unified_catalog(dir.path()).unwrap();
        assert_eq!(catalog.entries.len(), 1);
        assert_eq!(catalog.entries[0].slug, "good");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escaping_discovery_root() {
        use std::os::unix::fs::symlink;

        let outside = tempfile::tempdir().unwrap();
        let secret_file = outside.path().join("outside.json");
        fs::write(
            &secret_file,
            r#"{"registry_id":"escape","entries":[{"id":"mcp/ex/leaked","slug":"leaked","title":"Leaked","kind":"mcp_server"}]}"#,
        )
        .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let discovery = dir.path().join("discovery");
        fs::create_dir_all(&discovery).unwrap();
        symlink(&secret_file, discovery.join("escape.json")).unwrap();

        let catalog = load_unified_catalog(dir.path()).unwrap();
        assert!(catalog.entries.is_empty());
    }
}

//! Unified `CatalogEntry` v2 schema, v1 compatibility upgrader, external
//! registry configuration, and deterministic multi-harness compatibility rules.
//!
//! Spec: `docs/specs/catalogd.md` ("Unified Catalog Schema (`CatalogEntry` v2)").

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Top-level catalog item category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Skill,
    #[serde(alias = "mcp")]
    McpServer,
    Plugin,
    HarnessPlugin,
    Specialist,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::McpServer => "mcp_server",
            Self::Plugin => "plugin",
            Self::HarnessPlugin => "harness_plugin",
            Self::Specialist => "specialist",
        }
    }

    pub fn parse_query(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "skill" => Some(Self::Skill),
            "mcp" | "mcp_server" | "mcp-server" => Some(Self::McpServer),
            "plugin" => Some(Self::Plugin),
            "harness_plugin" | "harness-plugin" => Some(Self::HarnessPlugin),
            "specialist" => Some(Self::Specialist),
            _ => None,
        }
    }
}

/// Where an entry originates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    FirstParty,
    TeamGit,
    TeamManaged,
    OfficialDirectory,
    PublicRegistry,
    CustomGit,
}

/// Installation and review lifecycle state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    Installed,
    Staged,
    Quarantined,
    #[default]
    Discovered,
    Deprecated,
    Withdrawn,
}

impl Lifecycle {
    pub fn parse_query(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "installed" => Some(Self::Installed),
            "staged" => Some(Self::Staged),
            "quarantined" => Some(Self::Quarantined),
            "discovered" => Some(Self::Discovered),
            "deprecated" => Some(Self::Deprecated),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }
}

/// Default enablement policy for installed catalog entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DefaultFor {
    Everyone,
    OptIn,
    #[default]
    None,
}

/// 5-tier verification model orthogonal to [`Lifecycle`].
///
/// Ordered from highest trust (`FirstParty`) to lowest (`CommunityUnverified`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustTier {
    FirstParty,
    TeamReviewed,
    OfficialDirectory,
    RegistryVerified,
    #[default]
    CommunityUnverified,
}

impl TrustTier {
    pub fn parse_query(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "first_party" | "first-party" | "t0" => Some(Self::FirstParty),
            "team_reviewed" | "team-reviewed" | "t1" => Some(Self::TeamReviewed),
            "official_directory" | "official-directory" | "t2" => Some(Self::OfficialDirectory),
            "registry_verified" | "registry-verified" | "t3" => Some(Self::RegistryVerified),
            "community_unverified" | "community-unverified" | "t4" => {
                Some(Self::CommunityUnverified)
            }
            _ => None,
        }
    }
}

/// Hook bundle summary inside a plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookSummary {
    #[serde(default = "default_none_string")]
    pub format: String,
    #[serde(default)]
    pub count: u32,
}

fn default_none_string() -> String {
    "none".to_owned()
}

/// Structured summary of capabilities inside an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Components {
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    #[serde(default)]
    pub hooks: HookSummary,
    #[serde(default)]
    pub subagents: Vec<String>,
    #[serde(default)]
    pub lsp_servers: Vec<String>,
    #[serde(default)]
    pub cordis_bundle: bool,
}

/// Execution / hosting mode for a distribution variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostingMode {
    StaticFiles,
    RemoteHttp,
    LocalStdio,
    ContainerOci,
    InProcessHarness,
}

impl HostingMode {
    pub fn parse_query(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "static_files" | "static-files" => Some(Self::StaticFiles),
            "remote_http" | "remote-http" => Some(Self::RemoteHttp),
            "local_stdio" | "local-stdio" => Some(Self::LocalStdio),
            "container_oci" | "container-oci" => Some(Self::ContainerOci),
            "in_process_harness" | "in-process-harness" => Some(Self::InProcessHarness),
            _ => None,
        }
    }
}

/// Wire transport for MCP distributions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Transport {
    #[default]
    None,
    StreamableHttp,
    Sse,
    Stdio,
}

/// Authentication mechanism required by a distribution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthScheme {
    #[default]
    None,
    EnvSecret,
    ApiKeyHeader,
    #[serde(rename = "oauth2_1")]
    OAuth21,
}

/// OAuth 2.1 metadata for remote MCP connectors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}

/// Environment variable declaration (names only; never secret values).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVarSpec {
    pub name: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Auth and configuration metadata for a distribution.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSpec {
    #[serde(default)]
    pub scheme: AuthScheme,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<OAuthSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_vars: Vec<EnvVarSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_schema: Option<serde_json::Value>,
}

/// Network egress requirements for admin audit before activation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressSpec {
    #[serde(default)]
    pub offline_capable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
}

/// One selectable hosting/runtime distribution of a logical catalog entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Distribution {
    pub id: String,
    pub mode: HostingMode,
    #[serde(default)]
    pub transport: Transport,
    #[serde(default)]
    pub runtime: serde_json::Value,
    #[serde(default)]
    pub auth: AuthSpec,
    #[serde(default)]
    pub egress: EgressSpec,
}

/// Upstream artifact delivery kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpstreamKind {
    #[default]
    Git,
    GitSubdir,
    Oci,
    Npm,
    Pypi,
    RemoteHttp,
    RegistrySnapshot,
}

/// Required provider attribution (for example, Glama API Data License).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribution {
    #[serde(default)]
    pub required: bool,
    pub provider: String,
    pub url: String,
}

/// Provenance record linking a logical entry to one upstream directory/registry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceProvenance {
    pub registry_id: String,
    pub registry_entry_id: String,
    #[serde(default)]
    pub upstream_kind: UpstreamKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listing_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<Attribution>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_policy: Option<String>,
}

/// Security and quality signals surfaced as badges in `/__gate/catalog`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecuritySignals {
    #[serde(default)]
    pub has_executable_code: bool,
    #[serde(default)]
    pub has_hooks: bool,
    #[serde(default)]
    pub has_skill_scripts: bool,
    #[serde(default)]
    pub requires_network_egress: bool,
    #[serde(default)]
    pub sbom_verified: bool,
    #[serde(default)]
    pub is_duplicate: bool,
    #[serde(default)]
    pub is_promoted_listing: bool,
    #[serde(default)]
    pub deprecated: bool,
}

/// Supported agent harnesses for compatibility evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessId {
    Dsh,
    ClaudeCode,
    Codex,
    Chatgpt,
    Cursor,
    Hermes,
    Openclaw,
}

impl HarnessId {
    pub const ALL: [Self; 7] = [
        Self::Dsh,
        Self::ClaudeCode,
        Self::Codex,
        Self::Chatgpt,
        Self::Cursor,
        Self::Hermes,
        Self::Openclaw,
    ];

    pub fn parse_query(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dsh" | "agent-os" | "agent_os" => Some(Self::Dsh),
            "claude_code" | "claude-code" | "claude" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "chatgpt" => Some(Self::Chatgpt),
            "cursor" => Some(Self::Cursor),
            "hermes" => Some(Self::Hermes),
            "openclaw" => Some(Self::Openclaw),
            _ => None,
        }
    }
}

/// Compatibility level for a specific harness.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatStatus {
    Native,
    Adapted,
    Partial,
    Unsupported,
}

impl CompatStatus {
    pub fn is_usable(self) -> bool {
        !matches!(self, Self::Unsupported)
    }
}

/// Compatibility entry for one harness.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessCompatibility {
    pub status: CompatStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distribution_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Unified `CatalogEntry` v2 record returned by `catalogd`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub id: String,
    pub slug: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub kind: ItemKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canonical_repo: Option<String>,
    #[serde(default)]
    pub origin: Origin,
    #[serde(default = "default_external_scope")]
    pub scope: String,
    #[serde(default)]
    pub lifecycle: Lifecycle,
    #[serde(default)]
    pub default_for: DefaultFor,
    #[serde(default)]
    pub trust_tier: TrustTier,
    #[serde(default)]
    pub components: Components,
    #[serde(default)]
    pub distributions: Vec<Distribution>,
    #[serde(default)]
    pub sources: Vec<SourceProvenance>,
    #[serde(default)]
    pub security_signals: SecuritySignals,
    #[serde(default)]
    pub compatibility: BTreeMap<HarnessId, HarnessCompatibility>,
}

fn default_external_scope() -> String {
    "external".to_owned()
}

/// Checks whether a skill/plugin slug is strict kebab-case (`^[a-z0-9]+(-[a-z0-9]+)*$`).
pub fn is_valid_kebab_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 64 {
        return false;
    }
    let mut prev_hyphen = true;
    for b in name.bytes() {
        match b {
            b'a'..=b'z' | b'0'..=b'9' => prev_hyphen = false,
            b'-' => {
                if prev_hyphen {
                    return false;
                }
                prev_hyphen = true;
            }
            _ => return false,
        }
    }
    !prev_hyphen
}

/// Normalizes a git repository URL for cross-registry deduplication.
pub fn normalize_repo_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if let Some(rest) = trimmed.strip_prefix("git@") {
        if let Some((host, path)) = rest.split_once(':') {
            format!("https://{host}/{path}")
        } else {
            return None;
        }
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("https://{rest}")
    } else if trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else {
        return None;
    };

    let without_trailing_slash = normalized.trim_end_matches('/');
    let without_git = without_trailing_slash
        .strip_suffix(".git")
        .unwrap_or(without_trailing_slash);
    Some(without_git.to_ascii_lowercase())
}

/// Deterministically computes multi-harness compatibility from an entry's kind,
/// components, and distributions, preserving any explicit overrides already set.
pub fn fill_compatibility(entry: &mut CatalogEntry) {
    let computed = compute_compatibility(entry);
    for (harness, compat) in computed {
        entry.compatibility.entry(harness).or_insert(compat);
    }
}

/// Computes baseline harness compatibility for a [`CatalogEntry`].
pub fn compute_compatibility(entry: &CatalogEntry) -> BTreeMap<HarnessId, HarnessCompatibility> {
    let mut out = BTreeMap::new();
    for harness in HarnessId::ALL {
        let compat = match entry.kind {
            ItemKind::HarnessPlugin => compat_harness_plugin(harness, entry),
            ItemKind::Specialist => compat_specialist(harness),
            ItemKind::Skill => compat_skill(harness, entry),
            ItemKind::McpServer => compat_mcp_server(harness, entry),
            ItemKind::Plugin => compat_plugin(harness, entry),
        };
        out.insert(harness, compat);
    }
    out
}

fn compat_harness_plugin(harness: HarnessId, entry: &CatalogEntry) -> HarnessCompatibility {
    let dist_id = entry.distributions.first().map(|d| d.id.clone());
    match harness {
        HarnessId::Dsh => HarnessCompatibility {
            status: CompatStatus::Native,
            distribution_id: dist_id,
            notes: None,
        },
        _ => HarnessCompatibility {
            status: CompatStatus::Unsupported,
            distribution_id: None,
            notes: Some("DSH Cordis harness plugins run only inside DSH".to_owned()),
        },
    }
}

fn compat_specialist(harness: HarnessId) -> HarnessCompatibility {
    match harness {
        HarnessId::Dsh => HarnessCompatibility {
            status: CompatStatus::Native,
            distribution_id: None,
            notes: None,
        },
        HarnessId::Hermes | HarnessId::Openclaw => HarnessCompatibility {
            status: CompatStatus::Adapted,
            distribution_id: None,
            notes: Some("Exportable as persona prompt overlay".to_owned()),
        },
        _ => HarnessCompatibility {
            status: CompatStatus::Unsupported,
            distribution_id: None,
            notes: None,
        },
    }
}

fn compat_skill(harness: HarnessId, entry: &CatalogEntry) -> HarnessCompatibility {
    let dist_id = entry.distributions.first().map(|d| d.id.clone());
    let notes = if entry.security_signals.has_skill_scripts && harness == HarnessId::Chatgpt {
        Some("Prompt instructions apply; bundled scripts require a local runtime".to_owned())
    } else {
        None
    };
    let status = if entry.security_signals.has_skill_scripts && harness == HarnessId::Chatgpt {
        CompatStatus::Partial
    } else {
        CompatStatus::Native
    };
    HarnessCompatibility {
        status,
        distribution_id: dist_id,
        notes,
    }
}

fn compat_for_distribution(harness: HarnessId, dist: &Distribution) -> HarnessCompatibility {
    let dist_id = Some(dist.id.clone());
    let is_oauth = dist.auth.scheme == AuthScheme::OAuth21;

    match dist.mode {
        HostingMode::StaticFiles => HarnessCompatibility {
            status: CompatStatus::Native,
            distribution_id: dist_id,
            notes: None,
        },
        HostingMode::RemoteHttp => match harness {
            HarnessId::Dsh if is_oauth => HarnessCompatibility {
                status: CompatStatus::Adapted,
                distribution_id: dist_id,
                notes: Some("Requires Agent OS OAuth 2.1 token broker".to_owned()),
            },
            HarnessId::Hermes | HarnessId::Openclaw if is_oauth => HarnessCompatibility {
                status: CompatStatus::Partial,
                distribution_id: dist_id,
                notes: Some("OAuth 2.1 requires manual or gateway token handling".to_owned()),
            },
            _ => HarnessCompatibility {
                status: CompatStatus::Native,
                distribution_id: dist_id,
                notes: None,
            },
        },
        HostingMode::LocalStdio => match harness {
            HarnessId::Dsh => {
                let runner = dist
                    .runtime
                    .get("runner")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("binary");
                if matches!(runner, "npx" | "uvx") && !dist.egress.offline_capable {
                    HarnessCompatibility {
                        status: CompatStatus::Unsupported,
                        distribution_id: None,
                        notes: Some(
                            "Offline DSH containers (AC-8) cannot fetch npx/uvx packages at runtime"
                                .to_owned(),
                        ),
                    }
                } else {
                    HarnessCompatibility {
                        status: CompatStatus::Native,
                        distribution_id: dist_id,
                        notes: None,
                    }
                }
            }
            HarnessId::Chatgpt => HarnessCompatibility {
                status: CompatStatus::Unsupported,
                distribution_id: None,
                notes: Some("ChatGPT web requires remote Streamable HTTP MCP".to_owned()),
            },
            _ => HarnessCompatibility {
                status: CompatStatus::Native,
                distribution_id: dist_id,
                notes: None,
            },
        },
        HostingMode::ContainerOci => match harness {
            HarnessId::Dsh => HarnessCompatibility {
                status: CompatStatus::Adapted,
                distribution_id: dist_id,
                notes: Some("Requires host/sandbox MCP gateway (no Docker-in-Docker)".to_owned()),
            },
            HarnessId::Chatgpt => HarnessCompatibility {
                status: CompatStatus::Unsupported,
                distribution_id: None,
                notes: Some("ChatGPT web requires remote Streamable HTTP MCP".to_owned()),
            },
            _ => HarnessCompatibility {
                status: CompatStatus::Native,
                distribution_id: dist_id,
                notes: None,
            },
        },
        HostingMode::InProcessHarness => match harness {
            HarnessId::Dsh => HarnessCompatibility {
                status: CompatStatus::Native,
                distribution_id: dist_id,
                notes: None,
            },
            _ => HarnessCompatibility {
                status: CompatStatus::Unsupported,
                distribution_id: None,
                notes: None,
            },
        },
    }
}

fn best_distribution_compat(harness: HarnessId, entry: &CatalogEntry) -> HarnessCompatibility {
    let mut best: Option<HarnessCompatibility> = None;
    for dist in &entry.distributions {
        let candidate = compat_for_distribution(harness, dist);
        let replace = match &best {
            None => true,
            Some(current) => candidate.status < current.status,
        };
        if replace {
            best = Some(candidate);
        }
    }
    best.unwrap_or(HarnessCompatibility {
        status: CompatStatus::Unsupported,
        distribution_id: None,
        notes: None,
    })
}

fn compat_mcp_server(harness: HarnessId, entry: &CatalogEntry) -> HarnessCompatibility {
    best_distribution_compat(harness, entry)
}

fn compat_plugin(harness: HarnessId, entry: &CatalogEntry) -> HarnessCompatibility {
    let has_lsp = !entry.components.lsp_servers.is_empty();
    let has_hooks = entry.components.hooks.count > 0 || entry.security_signals.has_hooks;
    let has_skills = !entry.components.skills.is_empty();
    let has_mcp = !entry.components.mcp_servers.is_empty();

    // LSP-only Claude plugins only work natively on Claude Code.
    if has_lsp && !has_skills && !has_mcp && !has_hooks {
        return match harness {
            HarnessId::ClaudeCode => HarnessCompatibility {
                status: CompatStatus::Native,
                distribution_id: entry.distributions.first().map(|d| d.id.clone()),
                notes: None,
            },
            _ => HarnessCompatibility {
                status: CompatStatus::Unsupported,
                distribution_id: None,
                notes: Some("LSP server plugins are supported only on Claude Code".to_owned()),
            },
        };
    }

    let mut base = if entry.distributions.is_empty() {
        HarnessCompatibility {
            status: CompatStatus::Native,
            distribution_id: None,
            notes: None,
        }
    } else {
        best_distribution_compat(harness, entry)
    };

    if base.status == CompatStatus::Unsupported {
        return base;
    }

    match harness {
        HarnessId::Dsh => {
            if has_lsp {
                base.status = CompatStatus::Partial;
                base.notes = Some("Unpacked via unpack_plugins.py; lspServers ignored".to_owned());
            } else if base.status == CompatStatus::Native {
                base.status = CompatStatus::Adapted;
                base.notes = Some("Unpacked via unpack_plugins.py".to_owned());
            }
        }
        HarnessId::ClaudeCode => {}
        HarnessId::Codex => {
            if has_lsp || (has_hooks && entry.components.hooks.format == "claude") {
                base.status = CompatStatus::Partial;
            }
        }
        HarnessId::Chatgpt => {
            if has_hooks || has_lsp {
                base.status = CompatStatus::Partial;
                base.notes = Some("Hooks and LSP are desktop/CLI-only".to_owned());
            }
        }
        HarnessId::Cursor | HarnessId::Hermes | HarnessId::Openclaw => {
            if has_hooks || has_lsp || !entry.components.subagents.is_empty() {
                base.status = CompatStatus::Partial;
                base.notes = Some("Skills and MCP servers portable; hooks/LSP ignored".to_owned());
            }
        }
    }

    base
}

// ---------------------------------------------------------------------------
// catalog/catalog.json parser (supports v1 and v2 seamlessly)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct RawCatalogFile {
    #[serde(default = "default_catalog_version")]
    version: u32,
    #[serde(default)]
    entries: Vec<serde_json::Value>,
}

fn default_catalog_version() -> u32 {
    1
}

#[derive(Debug, Deserialize)]
struct V1Upstream {
    repo: Option<String>,
    commit: Option<String>,
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct V1CatalogEntry {
    name: String,
    kind: ItemKind,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    upstream: Option<V1Upstream>,
    #[serde(default)]
    default_for: Option<DefaultFor>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

/// Parses `catalog/catalog.json` (either version 1 or version 2) into normalized
/// [`CatalogEntry`] records.
pub fn parse_catalog_file(bytes: &[u8]) -> Result<Vec<CatalogEntry>, serde_json::Error> {
    let raw: RawCatalogFile = serde_json::from_slice(bytes)?;
    let mut entries = Vec::with_capacity(raw.entries.len());

    for value in raw.entries {
        let is_v2 = raw.version >= 2 && value.get("id").is_some() && value.get("slug").is_some();
        let mut entry = if is_v2 {
            serde_json::from_value::<CatalogEntry>(value)?
        } else {
            let v1: V1CatalogEntry = serde_json::from_value(value)?;
            upgrade_v1_entry(v1)
        };
        if entry.name.is_none() {
            entry.name = Some(entry.slug.clone());
        }
        fill_compatibility(&mut entry);
        entries.push(entry);
    }

    Ok(entries)
}

fn upgrade_v1_entry(v1: V1CatalogEntry) -> CatalogEntry {
    let slug = v1.name.clone();
    let has_upstream = v1.upstream.is_some();
    let origin = if has_upstream {
        Origin::CustomGit
    } else {
        Origin::FirstParty
    };
    let trust_tier = if has_upstream {
        TrustTier::RegistryVerified
    } else {
        TrustTier::FirstParty
    };
    let scope = v1.scope.unwrap_or_else(|| "platform".to_owned());
    let id = format!("first-party/{}/{slug}", v1.kind.as_str());

    let canonical_repo = v1
        .upstream
        .as_ref()
        .and_then(|u| u.repo.as_deref())
        .and_then(normalize_repo_url);

    let mut sources = Vec::new();
    if let Some(up) = v1.upstream {
        sources.push(SourceProvenance {
            registry_id: "llm-agents".to_owned(),
            registry_entry_id: slug.clone(),
            upstream_kind: if up.path.as_deref().is_some_and(|p| p != ".") {
                UpstreamKind::GitSubdir
            } else {
                UpstreamKind::Git
            },
            repo: up.repo,
            path: up.path,
            r#ref: None,
            pinned_ref: up.commit,
            latest_ref: None,
            content_sha256: None,
            listing_url: None,
            fetched_at: None,
            attribution: None,
            license_policy: None,
        });
    } else {
        sources.push(SourceProvenance {
            registry_id: "llm-agents".to_owned(),
            registry_entry_id: slug.clone(),
            upstream_kind: UpstreamKind::GitSubdir,
            repo: None,
            path: v1.source.clone(),
            r#ref: None,
            pinned_ref: None,
            latest_ref: None,
            content_sha256: None,
            listing_url: None,
            fetched_at: None,
            attribution: None,
            license_policy: None,
        });
    }

    let distributions = match v1.kind {
        ItemKind::Skill => vec![Distribution {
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
        ItemKind::Plugin => {
            let fmt = match v1.format.as_deref() {
                Some("codex") => "codex-plugin",
                Some("agent-plugins-1.0") => "agent-plugins-1.0",
                _ => "claude-plugin",
            };
            vec![Distribution {
                id: "bundle".to_owned(),
                mode: HostingMode::StaticFiles,
                transport: Transport::None,
                runtime: serde_json::json!({ "format": fmt }),
                auth: AuthSpec::default(),
                egress: EgressSpec {
                    offline_capable: true,
                    hosts: Vec::new(),
                },
            }]
        }
        ItemKind::HarnessPlugin => vec![Distribution {
            id: "cordis".to_owned(),
            mode: HostingMode::InProcessHarness,
            transport: Transport::None,
            runtime: serde_json::json!({ "harness": "dsh" }),
            auth: AuthSpec::default(),
            egress: EgressSpec {
                offline_capable: true,
                hosts: Vec::new(),
            },
        }],
        ItemKind::McpServer | ItemKind::Specialist => Vec::new(),
    };

    let mut components = Components::default();
    if v1.kind == ItemKind::Skill {
        components.skills.push(slug.clone());
    } else if v1.kind == ItemKind::HarnessPlugin {
        components.cordis_bundle = true;
    }

    CatalogEntry {
        id,
        slug: slug.clone(),
        name: Some(slug.clone()),
        title: title_from_slug(&slug),
        description: v1.description.unwrap_or_default(),
        kind: v1.kind,
        source: v1.source,
        version: v1.version,
        categories: Vec::new(),
        aliases: vec![slug],
        canonical_repo,
        origin,
        scope,
        lifecycle: Lifecycle::Installed,
        default_for: v1.default_for.unwrap_or(DefaultFor::Everyone),
        trust_tier,
        components,
        distributions,
        sources,
        security_signals: SecuritySignals::default(),
        compatibility: BTreeMap::new(),
    }
}

/// Converts a kebab-case slug like `"spec-writer"` to `"Spec Writer"`.
pub fn title_from_slug(slug: &str) -> String {
    slug.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut s = String::with_capacity(part.len());
                    for c in first.to_uppercase() {
                        s.push(c);
                    }
                    s.push_str(chars.as_str());
                    s
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------
// catalog/registries.json and discovery/<registry>.json models
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryCategory {
    OfficialDirectory,
    PublicRegistry,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    GitPlugins,
    ClaudeMarketplaceGit,
    OpenaiMarketplaceGit,
    DockerMcpGit,
    McpRegistryHttp,
    SkillsShHttp,
    GlamaHttp,
    ManualOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    Scheduled,
    Manual,
}

/// One external directory or registry entry in `catalog/registries.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryConfig {
    pub id: String,
    pub title: String,
    pub category: RegistryCategory,
    pub source_type: SourceType,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_env: Option<String>,
    pub trust_ceiling: TrustTier,
    #[serde(default)]
    pub enabled: bool,
    pub sync_mode: SyncMode,
    #[serde(default)]
    pub attribution_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Top-level `catalog/registries.json` document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistriesFile {
    #[serde(default = "default_catalog_version")]
    pub version: u32,
    #[serde(default)]
    pub registries: Vec<RegistryConfig>,
}

/// One normalized snapshot under `<data>/catalog/discovery/<registry-id>.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverySnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub entries: Vec<CatalogEntry>,
}

/// Registry configuration enriched with local Zone 2 snapshot freshness status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryStatus {
    #[serde(flatten)]
    pub config: RegistryConfig,
    pub snapshot_present: bool,
    pub entry_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kebab_validation_matches_dsh_rule() {
        assert!(is_valid_kebab_name("spec-writer"));
        assert!(is_valid_kebab_name("a"));
        assert!(is_valid_kebab_name("mcp2-tool"));
        assert!(!is_valid_kebab_name(""));
        assert!(!is_valid_kebab_name("_template"));
        assert!(!is_valid_kebab_name("Spec-Writer"));
        assert!(!is_valid_kebab_name("bad--name"));
        assert!(!is_valid_kebab_name("-leading"));
        assert!(!is_valid_kebab_name("trailing-"));
    }

    #[test]
    fn repo_url_normalization_unifies_ssh_and_https() {
        assert_eq!(
            normalize_repo_url("git@github.com:Linear/Linear-MCP.git"),
            Some("https://github.com/linear/linear-mcp".to_owned())
        );
        assert_eq!(
            normalize_repo_url("https://github.com/linear/linear-mcp/"),
            Some("https://github.com/linear/linear-mcp".to_owned())
        );
        assert_eq!(normalize_repo_url("not-a-url"), None);
    }

    #[test]
    fn parses_v1_catalog_entries_with_backward_compat() {
        let raw = br#"{
            "version": 1,
            "entries": [
                {
                    "name": "memory",
                    "kind": "mcp",
                    "source": "catalog/mcp/memory.json",
                    "default_for": "everyone"
                },
                {
                    "name": "code-review",
                    "kind": "plugin",
                    "format": "claude",
                    "source": "catalog/plugins/code-review",
                    "upstream": {
                        "repo": "https://github.com/anthropics/claude-plugins-official.git",
                        "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                        "path": "plugins/code-review"
                    },
                    "default_for": "opt-in",
                    "version": "1.2.0",
                    "description": "Automated code review"
                }
            ]
        }"#;

        let entries = parse_catalog_file(raw).unwrap();
        assert_eq!(entries.len(), 2);

        assert_eq!(entries[0].kind, ItemKind::McpServer);
        assert_eq!(entries[0].slug, "memory");
        assert_eq!(entries[0].origin, Origin::FirstParty);
        assert_eq!(entries[0].lifecycle, Lifecycle::Installed);
        assert_eq!(entries[0].default_for, DefaultFor::Everyone);

        assert_eq!(entries[1].kind, ItemKind::Plugin);
        assert_eq!(entries[1].default_for, DefaultFor::OptIn);
        assert_eq!(
            entries[1].canonical_repo.as_deref(),
            Some("https://github.com/anthropics/claude-plugins-official")
        );
        assert_eq!(
            entries[1].compatibility[&HarnessId::Dsh].status,
            CompatStatus::Adapted
        );
        assert_eq!(
            entries[1].compatibility[&HarnessId::ClaudeCode].status,
            CompatStatus::Native
        );
    }

    #[test]
    fn computes_compatibility_for_oauth_docker_and_npx() {
        let mut entry = CatalogEntry {
            id: "mcp/app.example/tool".to_owned(),
            slug: "tool".to_owned(),
            name: None,
            title: "Tool".to_owned(),
            description: String::new(),
            kind: ItemKind::McpServer,
            source: None,
            version: None,
            categories: Vec::new(),
            aliases: Vec::new(),
            canonical_repo: None,
            origin: Origin::PublicRegistry,
            scope: "external".to_owned(),
            lifecycle: Lifecycle::Discovered,
            default_for: DefaultFor::None,
            trust_tier: TrustTier::RegistryVerified,
            components: Components::default(),
            distributions: vec![
                Distribution {
                    id: "npx-stdio".to_owned(),
                    mode: HostingMode::LocalStdio,
                    transport: Transport::Stdio,
                    runtime: serde_json::json!({ "runner": "npx", "package": "@ex/tool" }),
                    auth: AuthSpec::default(),
                    egress: EgressSpec {
                        offline_capable: false,
                        hosts: Vec::new(),
                    },
                },
                Distribution {
                    id: "remote-oauth".to_owned(),
                    mode: HostingMode::RemoteHttp,
                    transport: Transport::StreamableHttp,
                    runtime: serde_json::json!({ "url": "https://mcp.example.com" }),
                    auth: AuthSpec {
                        scheme: AuthScheme::OAuth21,
                        ..AuthSpec::default()
                    },
                    egress: EgressSpec {
                        offline_capable: false,
                        hosts: vec!["mcp.example.com".to_owned()],
                    },
                },
            ],
            sources: Vec::new(),
            security_signals: SecuritySignals::default(),
            compatibility: BTreeMap::new(),
        };

        fill_compatibility(&mut entry);

        // DSH cannot run online npx, so it picks remote-oauth (Adapted).
        assert_eq!(
            entry.compatibility[&HarnessId::Dsh].status,
            CompatStatus::Adapted
        );
        assert_eq!(
            entry.compatibility[&HarnessId::Dsh]
                .distribution_id
                .as_deref(),
            Some("remote-oauth")
        );
        // ChatGPT web uses remote-oauth natively.
        assert_eq!(
            entry.compatibility[&HarnessId::Chatgpt].status,
            CompatStatus::Native
        );
        // Hermes runs local stdio natively.
        assert_eq!(
            entry.compatibility[&HarnessId::Hermes].status,
            CompatStatus::Native
        );
        assert_eq!(
            entry.compatibility[&HarnessId::Hermes]
                .distribution_id
                .as_deref(),
            Some("npx-stdio")
        );
    }

    #[test]
    fn lsp_only_plugin_is_claude_code_only() {
        let mut entry = CatalogEntry {
            id: "plugin/anthropic/rust-analyzer-lsp".to_owned(),
            slug: "rust-analyzer-lsp".to_owned(),
            name: None,
            title: "Rust Analyzer LSP".to_owned(),
            description: String::new(),
            kind: ItemKind::Plugin,
            source: None,
            version: None,
            categories: Vec::new(),
            aliases: Vec::new(),
            canonical_repo: None,
            origin: Origin::OfficialDirectory,
            scope: "external".to_owned(),
            lifecycle: Lifecycle::Discovered,
            default_for: DefaultFor::None,
            trust_tier: TrustTier::OfficialDirectory,
            components: Components {
                lsp_servers: vec!["rust-analyzer".to_owned()],
                ..Components::default()
            },
            distributions: Vec::new(),
            sources: Vec::new(),
            security_signals: SecuritySignals::default(),
            compatibility: BTreeMap::new(),
        };
        fill_compatibility(&mut entry);
        assert_eq!(
            entry.compatibility[&HarnessId::ClaudeCode].status,
            CompatStatus::Native
        );
        assert_eq!(
            entry.compatibility[&HarnessId::Dsh].status,
            CompatStatus::Unsupported
        );
        assert_eq!(
            entry.compatibility[&HarnessId::Cursor].status,
            CompatStatus::Unsupported
        );
    }
}

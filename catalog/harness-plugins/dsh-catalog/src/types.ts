/** TypeScript types matching `catalogd` C1a unified catalog JSON responses and Cordis plugin contracts. */

export type ItemKind = 'skill' | 'mcp_server' | 'plugin' | 'harness_plugin' | 'specialist'

export type Lifecycle = 'discovered' | 'staged' | 'quarantined' | 'installed' | 'deprecated' | 'withdrawn'

export type TrustTier =
  | 'first_party'
  | 'team_reviewed'
  | 'official_directory'
  | 'registry_verified'
  | 'community_unverified'

export type HarnessId = 'dsh' | 'claude_code' | 'codex' | 'chatgpt' | 'cursor' | 'hermes' | 'openclaw'

export type HostingMode =
  | 'static_files'
  | 'remote_http'
  | 'local_stdio'
  | 'container_oci'
  | 'in_process_harness'

export interface CatalogDistribution {
  readonly id: string
  readonly mode: HostingMode
  readonly transport: 'none' | 'streamable-http' | 'sse' | 'stdio'
  readonly runtime?: Record<string, unknown>
  readonly auth?: Record<string, unknown>
  readonly egress?: {
    readonly offline_capable: boolean
    readonly hosts?: readonly string[]
  }
}

export interface CatalogSourceProvenance {
  readonly registry_id: string
  readonly registry_entry_id?: string
  readonly upstream_kind?: string
  readonly repo?: string
  readonly path?: string
  readonly ref?: string
  readonly pinned_ref?: string
  readonly latest_ref?: string
  readonly listing_url?: string
  readonly fetched_at?: string
  readonly attribution?: {
    readonly required: boolean
    readonly provider: string
    readonly url?: string
  } | null
}

export interface CatalogCompatibilityEntry {
  readonly status: 'native' | 'adapted' | 'partial' | 'unsupported'
  readonly distribution_id?: string | null
  readonly notes?: string | null
}

export interface CatalogSecuritySignals {
  readonly has_executable_code: boolean
  readonly has_hooks: boolean
  readonly has_skill_scripts: boolean
  readonly requires_network_egress: boolean
  readonly sbom_verified: boolean
  readonly is_duplicate: boolean
  readonly is_promoted_listing: boolean
  readonly deprecated: boolean
}

export interface CatalogEntry {
  readonly id: string
  readonly slug: string
  readonly name?: string
  readonly title: string
  readonly description?: string
  readonly kind: ItemKind
  readonly categories?: readonly string[]
  readonly aliases?: readonly string[]
  readonly canonical_repo?: string | null
  readonly origin: string
  readonly scope: string
  readonly lifecycle: Lifecycle
  readonly default_for?: string | null
  readonly trust_tier: TrustTier
  readonly components?: Record<string, unknown>
  readonly distributions: readonly CatalogDistribution[]
  readonly sources: readonly CatalogSourceProvenance[]
  readonly security_signals?: CatalogSecuritySignals
  readonly compatibility?: Partial<Record<HarnessId, CatalogCompatibilityEntry>>
}

export interface EntryListResponse {
  readonly total: number
  readonly offset: number
  readonly limit: number
  readonly entries: readonly CatalogEntry[]
}

export interface RegistryStatus {
  readonly id: string
  readonly title?: string
  readonly source_type: string
  readonly enabled: boolean
  readonly trust_ceiling?: TrustTier
  readonly snapshot_present?: boolean
  readonly entry_count?: number
  readonly last_synced_at?: string | null
}

export interface RegistryListResponse {
  readonly registries: readonly RegistryStatus[]
}

export interface EntrySearchQuery {
  readonly q?: string
  readonly kind?: ItemKind
  readonly scope?: string
  readonly lifecycle?: Lifecycle | 'all'
  readonly trust?: TrustTier
  readonly harness?: HarnessId
  readonly hosting?: HostingMode
  readonly source?: string
  readonly limit?: number
  readonly offset?: number
}

export interface ToggleSkillInput {
  readonly skill: string
  readonly enabled: boolean
  readonly user?: string
}

export interface ToggleSkillResult {
  readonly skill: string
  readonly enabled: boolean
  readonly status: 'updated'
}

export interface InstallRequestInput {
  readonly entryId: string
  readonly distributionId?: string
  readonly reason?: string
}

export interface InstallRequestResult {
  readonly requestId?: string
  readonly entryId: string
  readonly status: 'pending' | 'submitted'
}

export interface CatalogClientConfig {
  /** Base URL of `catalogd`, e.g. `http://catalogd:8075`. */
  readonly baseUrl: string
  /**
   * User-scoped bearer token provisioned by `userd` / gate for this user.
   * Never pass the admin `CATALOGD_TOKEN` into a DSH container.
   */
  readonly userToken?: string
  /** User identifier for user-scoped routes (`x-agent-os-user`, default `'me'`). */
  readonly userId?: string
  /** Optional non-admin team memberships (`x-agent-os-teams`). */
  readonly teams?: readonly string[]
  /** Per-request timeout in milliseconds (default 10000). */
  readonly timeoutMs?: number
}

/** Structural subset of `@deepseek-ai/cordis` Context used by this plugin. */
export interface CordisContext {
  inject(deps: readonly string[], callback: (ctx: CordisContext) => void): void
  effect?(callback: () => void | (() => void | Promise<void>)): void
  /**
   * Register a service on the current fiber. Cordis rejects assignment to an
   * unprovided name (`cannot set property "…" without provide`).
   */
  provide?(name: string, value?: unknown): () => void
  catalogClient?: CatalogService
  tools?: ToolRegistry
}

export interface CatalogService {
  healthz(signal?: AbortSignal): Promise<{ readonly status: string }>
  search(query?: EntrySearchQuery, signal?: AbortSignal): Promise<EntryListResponse>
  inspect(id: string, signal?: AbortSignal): Promise<CatalogEntry>
  listInstalled(
    query?: Omit<EntrySearchQuery, 'lifecycle'>,
    signal?: AbortSignal,
  ): Promise<EntryListResponse>
  listRegistries(signal?: AbortSignal): Promise<RegistryListResponse>
  toggleSkill(input: ToggleSkillInput, signal?: AbortSignal): Promise<ToggleSkillResult>
  requestInstall(input: InstallRequestInput, signal?: AbortSignal): Promise<InstallRequestResult>
}

export interface ToolExecutionContext {
  readonly signal: AbortSignal
}

export interface ToolDefinition<TArgs = Record<string, unknown>> {
  readonly name: string
  readonly host?: 'independent' | 'session'
  readonly description: string
  readonly parameters: Record<string, unknown>
  readonly output: {
    readonly schema: Record<string, unknown>
    readonly render: (args: TArgs, value: string) => readonly { readonly type: 'text'; readonly text: string }[]
  }
  readonly execute: (args: TArgs, exec: ToolExecutionContext) => Promise<string>
  readonly presentCall?: (args: TArgs) => {
    readonly card: string
    readonly title: string
    readonly kind: 'read' | 'write'
    readonly rawInput: TArgs
  }
}

export interface ToolRegistry {
  register<TArgs>(tool: ToolDefinition<TArgs>): void
}

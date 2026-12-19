/**
 * User-scoped HTTP client for `catalogd`.
 *
 * Security invariants:
 * - Never reads `process.env.CATALOGD_TOKEN` (admin token).
 * - Never sends `x-agent-os-role: admin`.
 * - Exposes only read-only catalog browsing/inspection and user-scoped actions
 *   (toggling own skills, submitting install requests for admin review).
 */

import type {
  CatalogClientConfig,
  CatalogEntry,
  CatalogService,
  EntryListResponse,
  EntrySearchQuery,
  InstallRequestInput,
  InstallRequestResult,
  RegistryListResponse,
  ToggleSkillInput,
  ToggleSkillResult,
} from './types.ts'

export type CatalogErrorCode =
  | 'CATALOG_INVALID_ARGS'
  | 'CATALOG_UNAUTHORIZED'
  | 'CATALOG_NOT_FOUND'
  | 'CATALOG_NOT_IMPLEMENTED'
  | 'CATALOG_UNAVAILABLE'
  | 'CATALOG_HTTP_ERROR'

export class CatalogClientError extends Error {
  readonly code: CatalogErrorCode
  readonly status?: number

  constructor(code: CatalogErrorCode, message: string, status?: number, options?: { cause?: unknown }) {
    super(message, options)
    this.name = 'CatalogClientError'
    this.code = code
    if (status !== undefined) this.status = status
  }
}

const DEFAULT_TIMEOUT_MS = 10_000
const KEBAB_NAME_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/

function validateBaseUrl(raw: string): string {
  let parsed: URL
  try {
    parsed = new URL(raw)
  } catch {
    throw new CatalogClientError('CATALOG_INVALID_ARGS', `Invalid catalogd baseUrl: ${raw}`)
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new CatalogClientError(
      'CATALOG_INVALID_ARGS',
      `catalogd baseUrl must use http or https protocol (got ${parsed.protocol})`,
    )
  }
  return parsed.origin + parsed.pathname.replace(/\/+$/, '')
}

export function validateEntryId(raw: string): string {
  const id = raw.trim()
  if (id.length === 0 || id.startsWith('/') || id.endsWith('/')) {
    throw new CatalogClientError('CATALOG_INVALID_ARGS', 'Catalog entry id must be a non-empty relative path')
  }
  if (/[?#\r\n\0]/.test(id)) {
    throw new CatalogClientError('CATALOG_INVALID_ARGS', 'Catalog entry id contains forbidden characters')
  }
  const segments = id.split('/')
  if (segments.some((seg) => seg === '' || seg === '.' || seg === '..')) {
    throw new CatalogClientError('CATALOG_INVALID_ARGS', 'Catalog entry id contains invalid path segments')
  }
  return segments.map(encodeURIComponent).join('/')
}

export function validateSkillName(raw: string): string {
  const skill = raw.trim()
  if (!KEBAB_NAME_RE.test(skill)) {
    throw new CatalogClientError(
      'CATALOG_INVALID_ARGS',
      'Skill name must be kebab-case ([a-z0-9]+(-[a-z0-9]+)*)',
    )
  }
  return skill
}

export class CatalogClient implements CatalogService {
  private readonly baseUrl: string
  private readonly userToken: string | undefined
  private readonly userId: string | undefined
  private readonly teams: readonly string[]
  private readonly timeoutMs: number
  private readonly fetchImpl: typeof fetch

  constructor(config: CatalogClientConfig, fetchImpl: typeof fetch = globalThis.fetch) {
    this.baseUrl = validateBaseUrl(config.baseUrl)
    this.userToken = config.userToken !== undefined && config.userToken.length > 0 ? config.userToken : undefined
    this.userId = config.userId?.trim() || undefined
    this.teams = (config.teams ?? []).map((t) => t.trim()).filter((t) => t.length > 0)
    this.timeoutMs = config.timeoutMs ?? DEFAULT_TIMEOUT_MS
    if (!Number.isInteger(this.timeoutMs) || this.timeoutMs < 1) {
      throw new CatalogClientError('CATALOG_INVALID_ARGS', 'timeoutMs must be a positive integer')
    }
    this.fetchImpl = fetchImpl
  }

  async healthz(signal?: AbortSignal): Promise<{ readonly status: string }> {
    return await this.requestJson<{ readonly status: string }>('GET', '/healthz', { auth: false, signal })
  }

  async search(query: EntrySearchQuery = {}, signal?: AbortSignal): Promise<EntryListResponse> {
    const params = new URLSearchParams()
    if (query.q !== undefined && query.q.trim() !== '') params.set('q', query.q.trim())
    if (query.kind !== undefined) params.set('kind', query.kind)
    if (query.scope !== undefined) params.set('scope', query.scope)
    if (query.lifecycle !== undefined) params.set('lifecycle', query.lifecycle)
    if (query.trust !== undefined) params.set('trust', query.trust)
    if (query.harness !== undefined) params.set('harness', query.harness)
    if (query.hosting !== undefined) params.set('hosting', query.hosting)
    if (query.source !== undefined) params.set('source', query.source)
    if (query.limit !== undefined) params.set('limit', String(query.limit))
    if (query.offset !== undefined) params.set('offset', String(query.offset))
    const qs = params.toString()
    const path = qs.length > 0 ? `/entries?${qs}` : '/entries'
    return await this.requestJson<EntryListResponse>('GET', path, { auth: true, signal })
  }

  async inspect(id: string, signal?: AbortSignal): Promise<CatalogEntry> {
    const encoded = validateEntryId(id)
    return await this.requestJson<CatalogEntry>('GET', `/entries/${encoded}`, { auth: true, signal })
  }

  async listInstalled(
    query: Omit<EntrySearchQuery, 'lifecycle'> = {},
    signal?: AbortSignal,
  ): Promise<EntryListResponse> {
    return await this.search({ ...query, lifecycle: 'installed' }, signal)
  }

  async listRegistries(signal?: AbortSignal): Promise<RegistryListResponse> {
    return await this.requestJson<RegistryListResponse>('GET', '/registries', { auth: true, signal })
  }

  async toggleSkill(input: ToggleSkillInput, signal?: AbortSignal): Promise<ToggleSkillResult> {
    const skill = validateSkillName(input.skill)
    const user = (input.user ?? this.userId ?? 'me').trim()
    if (user.length === 0 || /[/?#\r\n\0]/.test(user) || user === '.' || user === '..') {
      throw new CatalogClientError('CATALOG_INVALID_ARGS', 'Invalid user identifier for toggle_skill')
    }
    const action = input.enabled ? 'enable' : 'disable'
    const path = `/people/${encodeURIComponent(user)}/${action}`
    await this.requestAction('POST', path, {
      auth: true,
      body: { name: skill },
      signal,
      notImplementedHint: 'Per-person skill toggling is not yet enabled on this catalogd instance',
    })
    return { skill, enabled: input.enabled, status: 'updated' }
  }

  async requestInstall(input: InstallRequestInput, signal?: AbortSignal): Promise<InstallRequestResult> {
    validateEntryId(input.entryId)
    const payload: Record<string, string> = { entry_id: input.entryId.trim() }
    if (input.distributionId !== undefined && input.distributionId.trim() !== '') {
      payload.distribution_id = input.distributionId.trim()
    }
    if (input.reason !== undefined && input.reason.trim() !== '') {
      payload.reason = input.reason.trim()
    }
    const body = await this.requestAction<Record<string, unknown>>('POST', '/requests', {
      auth: true,
      body: payload,
      signal,
      notImplementedHint:
        'Install requests are not yet enabled on this catalogd instance; ask a server admin to install via /__gate/catalog',
    })
    const requestId = typeof body?.id === 'string' ? body.id : undefined
    return {
      ...(requestId !== undefined ? { requestId } : {}),
      entryId: input.entryId.trim(),
      status: body?.status === 'pending' ? 'pending' : 'submitted',
    }
  }

  private buildHeaders(includeAuth: boolean, hasJsonBody: boolean): Record<string, string> {
    const headers: Record<string, string> = { accept: 'application/json' }
    if (hasJsonBody) headers['content-type'] = 'application/json'
    if (includeAuth) {
      if (this.userToken !== undefined) {
        headers.authorization = `Bearer ${this.userToken}`
      }
      // Explicitly pin role to `user`: this plugin never requests admin privilege.
      headers['x-agent-os-role'] = 'user'
      if (this.userId !== undefined) {
        headers['x-agent-os-user'] = this.userId
      }
      if (this.teams.length > 0) {
        headers['x-agent-os-teams'] = this.teams.join(',')
      }
    }
    return headers
  }

  private combineSignal(signal?: AbortSignal): AbortSignal {
    const timeout = AbortSignal.timeout(this.timeoutMs)
    return signal !== undefined ? AbortSignal.any([signal, timeout]) : timeout
  }

  private async performFetch(
    method: string,
    path: string,
    options: { auth: boolean; body?: unknown; signal?: AbortSignal },
  ): Promise<Response> {
    const url = `${this.baseUrl}${path}`
    const hasBody = options.body !== undefined
    try {
      return await this.fetchImpl(url, {
        method,
        headers: this.buildHeaders(options.auth, hasBody),
        body: hasBody ? JSON.stringify(options.body) : undefined,
        redirect: 'error',
        signal: this.combineSignal(options.signal),
      })
    } catch (error) {
      if (options.signal?.aborted) throw error
      throw new CatalogClientError('CATALOG_UNAVAILABLE', `Failed to reach catalogd at ${this.baseUrl}`, undefined, {
        cause: error,
      })
    }
  }

  private async readErrorMessage(response: Response): Promise<string> {
    try {
      const data = (await response.json()) as { error?: unknown }
      if (typeof data?.error === 'string' && data.error.length > 0) return data.error
    } catch {
      // Ignore non-JSON error bodies.
    }
    return `HTTP ${String(response.status)}`
  }

  private async requestJson<T>(
    method: string,
    path: string,
    options: { auth: boolean; signal?: AbortSignal },
  ): Promise<T> {
    const response = await this.performFetch(method, path, options)
    if (response.ok) {
      return (await response.json()) as T
    }
    const detail = await this.readErrorMessage(response)
    throw this.mapError(response.status, detail)
  }

  private async requestAction<T = undefined>(
    method: string,
    path: string,
    options: { auth: boolean; body?: unknown; signal?: AbortSignal; notImplementedHint: string },
  ): Promise<T | undefined> {
    const response = await this.performFetch(method, path, options)
    if (response.ok) {
      if (response.status === 204) return undefined
      const contentType = response.headers.get('content-type') ?? ''
      if (contentType.includes('application/json')) {
        return (await response.json()) as T
      }
      return undefined
    }
    const detail = await this.readErrorMessage(response)
    // 405/501 still mean an older catalogd without C1b. A 404 is a missing
    // skill or entry now that the C1b routes exist.
    if (response.status === 405 || response.status === 501) {
      throw new CatalogClientError('CATALOG_NOT_IMPLEMENTED', options.notImplementedHint, response.status)
    }
    throw this.mapError(response.status, detail)
  }

  private mapError(status: number, detail: string): CatalogClientError {
    if (status === 401 || status === 403) {
      return new CatalogClientError('CATALOG_UNAUTHORIZED', `catalogd rejected request: ${detail}`, status)
    }
    if (status === 404) {
      return new CatalogClientError('CATALOG_NOT_FOUND', detail, status)
    }
    if (status === 400) {
      return new CatalogClientError('CATALOG_INVALID_ARGS', detail, status)
    }
    if (status === 503) {
      return new CatalogClientError('CATALOG_UNAVAILABLE', detail, status)
    }
    return new CatalogClientError('CATALOG_HTTP_ERROR', `catalogd error (${String(status)}): ${detail}`, status)
  }
}

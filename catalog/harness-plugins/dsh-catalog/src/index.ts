/**
 * Cordis host service for `@jolearningusa/dsh-catalog`.
 *
 * Registers `catalogClient` with `ctx.provide()` and backs it with
 * `CatalogClient` using only user-scoped credentials. Admin operations and
 * `CATALOGD_TOKEN` are intentionally absent.
 */

import { CatalogClient, CatalogClientError } from './client.ts'
import type {
  CatalogClientConfig,
  CatalogEntry,
  CatalogService,
  CordisContext,
  EntryListResponse,
  EntrySearchQuery,
  InstallRequestInput,
  InstallRequestResult,
  RegistryListResponse,
  ToggleSkillInput,
  ToggleSkillResult,
} from './types.ts'

export { CatalogClient, CatalogClientError } from './client.ts'
export type * from './types.ts'

export const name = 'catalogClient'

export const DEFAULT_CONFIG: CatalogClientConfig = {
  baseUrl: 'http://catalogd:8075',
  timeoutMs: 10_000,
}

export default class CatalogClientService implements CatalogService {
  static readonly name = 'catalogClient'

  private readonly client: CatalogClient
  private readonly lifetime = new AbortController()

  constructor(ctx: CordisContext, config: Partial<CatalogClientConfig> = {}) {
    this.client = new CatalogClient({
      ...DEFAULT_CONFIG,
      ...config,
      baseUrl: config.baseUrl ?? DEFAULT_CONFIG.baseUrl,
    })
    if (typeof ctx.provide !== 'function') {
      throw new Error('catalogClient requires ctx.provide()')
    }
    const unprovide = ctx.provide('catalogClient', this)
    ctx.effect?.(() => () => {
      this.lifetime.abort(new Error('catalogClient service disposed'))
      unprovide()
    })
  }

  private linkSignal(signal?: AbortSignal): AbortSignal {
    return signal !== undefined ? AbortSignal.any([this.lifetime.signal, signal]) : this.lifetime.signal
  }

  healthz(signal?: AbortSignal): Promise<{ readonly status: string }> {
    return this.client.healthz(this.linkSignal(signal))
  }

  search(query?: EntrySearchQuery, signal?: AbortSignal): Promise<EntryListResponse> {
    return this.client.search(query, this.linkSignal(signal))
  }

  inspect(id: string, signal?: AbortSignal): Promise<CatalogEntry> {
    return this.client.inspect(id, this.linkSignal(signal))
  }

  listInstalled(
    query?: Omit<EntrySearchQuery, 'lifecycle'>,
    signal?: AbortSignal,
  ): Promise<EntryListResponse> {
    return this.client.listInstalled(query, this.linkSignal(signal))
  }

  listRegistries(signal?: AbortSignal): Promise<RegistryListResponse> {
    return this.client.listRegistries(this.linkSignal(signal))
  }

  toggleSkill(input: ToggleSkillInput, signal?: AbortSignal): Promise<ToggleSkillResult> {
    return this.client.toggleSkill(input, this.linkSignal(signal))
  }

  requestInstall(input: InstallRequestInput, signal?: AbortSignal): Promise<InstallRequestResult> {
    return this.client.requestInstall(input, this.linkSignal(signal))
  }
}

export function apply(ctx: CordisContext, config: Partial<CatalogClientConfig> = {}): CatalogClientService {
  return new CatalogClientService(ctx, config)
}

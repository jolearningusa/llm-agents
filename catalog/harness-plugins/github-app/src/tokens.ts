import { TokenCache } from './cache.ts'
import { isPlaceholderClientId } from './config.ts'
import { refreshUserGrant } from './device-flow.ts'
import { GithubAppError, isGithubAppError } from './errors.ts'
import {
  createInstallationToken,
  getApp,
  getAuthenticatedUser,
  getRepoInstallation,
  githubJson,
  listAppInstallations,
} from './github.ts'
import { signAppJwt } from './jwt.ts'
import { log } from './log.ts'
import { assertRepoAllowed, cacheKey, parseRepository, routeConnection, type RepoRef } from './routing.ts'
import type {
  ConnectionConfig,
  ConnectionStatus,
  CredentialStore,
  FetchLike,
  MintedToken,
  PluginConfig,
  TokenRequest,
} from './types.ts'

export interface TokenServiceOptions {
  readonly config: PluginConfig
  readonly credentials: CredentialStore
  readonly fetch?: FetchLike
  readonly now?: () => number
  readonly cache?: TokenCache
}

export class TokenService {
  readonly config: PluginConfig
  readonly credentials: CredentialStore
  readonly cache: TokenCache
  private readonly fetchImpl: FetchLike
  private readonly now: () => number
  private readonly slugs = new Map<string, string>()

  constructor(options: TokenServiceOptions) {
    this.config = options.config
    this.credentials = options.credentials
    this.cache = options.cache ?? new TokenCache()
    this.fetchImpl = options.fetch ?? fetch
    this.now = options.now ?? Date.now
  }

  connection(id: string): ConnectionConfig {
    const found = this.config.connections.find((item) => item.id === id)
    if (found === undefined) {
      throw new GithubAppError('github-app/no-connection', `unknown connection ${id}`, 404)
    }
    return found
  }

  async mint(request: TokenRequest): Promise<MintedToken> {
    const started = this.now()
    const host = request.host.toLowerCase()
    let repo: RepoRef | undefined
    if (request.repository !== undefined && request.repository.trim() !== '') {
      repo = parseRepository(host, request.repository)
    }
    const connection = routeConnection(this.config, host, repo?.owner)
    if (repo !== undefined) assertRepoAllowed(connection, repo)
    try {
      const minted = await this.mintFor(connection, repo)
      log('token', {
        connection: connection.id,
        repository: repo?.fullName,
        mode: connection.mode,
        status: 200,
        ms: this.now() - started,
      })
      return minted
    } catch (error) {
      const status = isGithubAppError(error) ? error.status : 502
      log('token', {
        connection: connection.id,
        repository: repo?.fullName,
        mode: connection.mode,
        status,
        ms: this.now() - started,
      })
      throw error
    }
  }

  async status(): Promise<readonly ConnectionStatus[]> {
    const out: ConnectionStatus[] = []
    for (const connection of this.config.connections) {
      out.push(await this.statusOf(connection))
    }
    return out
  }

  async statusOf(connection: ConnectionConfig): Promise<ConnectionStatus> {
    try {
      if (connection.mode === 'user') {
        if (isPlaceholderClientId(connection.clientId)) {
          return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'unavailable' }
        }
        const grant = await this.credentials.readGrant(connection.id)
        if (grant === undefined) {
          return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'disconnected' }
        }
        return {
          id: connection.id,
          host: connection.host,
          mode: connection.mode,
          actor: grant.login,
          state: 'connected',
        }
      }
      if (connection.mode === 'app') {
        const actor = await this.appActor(connection)
        return { id: connection.id, host: connection.host, mode: connection.mode, actor, state: 'connected' }
      }
      const broker = await this.brokerStatus(connection)
      return broker
    } catch {
      return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'unavailable' }
    }
  }

  async check(connection: ConnectionConfig): Promise<ConnectionStatus> {
    if (connection.mode === 'user') {
      if (isPlaceholderClientId(connection.clientId)) {
        throw new GithubAppError('github-app/misconfigured', 'client ID not set', 401)
      }
      const grant = await this.validUserGrant(connection)
      if (grant === undefined) {
        return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'disconnected' }
      }
      const user = await getAuthenticatedUser(this.fetchImpl, connection.apiUrl, grant.accessToken)
      if (user.login !== grant.login) {
        await this.credentials.writeGrant(connection.id, { ...grant, login: user.login })
      }
      return {
        id: connection.id,
        host: connection.host,
        mode: connection.mode,
        actor: user.login,
        state: 'connected',
      }
    }
    if (connection.mode === 'app') {
      const actor = await this.appActor(connection)
      return { id: connection.id, host: connection.host, mode: connection.mode, actor, state: 'connected' }
    }
    return this.brokerStatus(connection)
  }

  clearConnectionCache(connectionId: string): void {
    this.cache.deletePrefix(`${connectionId}\0`)
  }

  private async mintFor(connection: ConnectionConfig, repo: RepoRef | undefined): Promise<MintedToken> {
    if (connection.mode === 'user') return this.mintUser(connection, repo)
    if (connection.mode === 'broker') return this.mintBroker(connection, repo)
    return this.mintApp(connection, repo)
  }

  private async mintUser(connection: ConnectionConfig, repo: RepoRef | undefined): Promise<MintedToken> {
    if (isPlaceholderClientId(connection.clientId)) {
      throw new GithubAppError('github-app/misconfigured', 'client ID not set', 401)
    }
    const grant = await this.validUserGrant(connection)
    if (grant === undefined) {
      throw new GithubAppError(
        'github-app/not-connected',
        'GitHub is not connected. Open the Plugins page and click Connect.',
        401,
      )
    }
    const key = cacheKey(connection.id, repo?.fullName, 'user')
    const cached = this.cache.get(key, this.now())
    if (cached !== undefined) return cached
    const minted: MintedToken = {
      token: grant.accessToken,
      expires_at: new Date(grant.expiresAt).toISOString(),
      actor: grant.login,
    }
    this.cache.set(key, minted, this.config.tokenTtlSafetyMs, this.now())
    return minted
  }

  private async validUserGrant(connection: ConnectionConfig) {
    const grant = await this.credentials.readGrant(connection.id)
    if (grant === undefined) return undefined
    const now = this.now()
    if (now < grant.expiresAt - this.config.tokenTtlSafetyMs) return grant
    try {
      const refreshed = await refreshUserGrant(this.fetchImpl, connection, grant, now)
      const user = await getAuthenticatedUser(this.fetchImpl, connection.apiUrl, refreshed.accessToken)
      const stored = { ...refreshed, login: user.login }
      await this.credentials.writeGrant(connection.id, stored)
      this.clearConnectionCache(connection.id)
      return stored
    } catch (error) {
      await this.credentials.deleteGrant(connection.id)
      this.clearConnectionCache(connection.id)
      if (isGithubAppError(error) && error.code === 'github-app/not-connected') throw error
      throw new GithubAppError('github-app/not-connected', 'reconnect on the Plugins page', 401)
    }
  }

  private async mintApp(connection: ConnectionConfig, repo: RepoRef | undefined): Promise<MintedToken> {
    const jwt = await this.appJwt(connection)
    const slug = await this.appSlug(connection, jwt)
    const actor = `${slug}[bot]`
    if (repo === undefined) {
      const installations = await listAppInstallations(this.fetchImpl, connection.apiUrl, jwt)
      if (installations.length !== 1) {
        throw new GithubAppError(
          'github-app/ambiguous-installation',
          `connection ${connection.id} does not route to exactly one installation`,
          409,
        )
      }
      const key = cacheKey(connection.id, undefined, 'app-wide')
      const cached = this.cache.get(key, this.now())
      if (cached !== undefined) return cached
      const created = await createInstallationToken(
        this.fetchImpl,
        connection.apiUrl,
        jwt,
        installations[0]!,
        undefined,
        connection.permissions,
      )
      const minted = { token: created.token, expires_at: created.expiresAt, actor }
      this.cache.set(key, minted, this.config.tokenTtlSafetyMs, this.now())
      return minted
    }
    const key = cacheKey(connection.id, repo.fullName, 'app')
    const cached = this.cache.get(key, this.now())
    if (cached !== undefined) return cached
    const installationId = await getRepoInstallation(
      this.fetchImpl,
      connection.apiUrl,
      jwt,
      repo.owner,
      repo.name,
      slug,
      connection.host,
    )
    const created = await createInstallationToken(
      this.fetchImpl,
      connection.apiUrl,
      jwt,
      installationId,
      [repo.name],
      connection.permissions,
    )
    const minted = { token: created.token, expires_at: created.expiresAt, actor }
    this.cache.set(key, minted, this.config.tokenTtlSafetyMs, this.now())
    return minted
  }

  private async mintBroker(connection: ConnectionConfig, repo: RepoRef | undefined): Promise<MintedToken> {
    const key = cacheKey(connection.id, repo?.fullName, 'broker')
    const cached = this.cache.get(key, this.now())
    if (cached !== undefined) return cached
    if (connection.brokerUrl === undefined || connection.brokerTokenRef === undefined) {
      throw new GithubAppError('github-app/misconfigured', 'broker URL or token reference missing', 401)
    }
    const bearer = await this.credentials.resolveRef(connection.brokerTokenRef)
    if (bearer === undefined) {
      throw new GithubAppError('github-app/misconfigured', 'broker token is not set', 401)
    }
    try {
      const { status, body } = await githubJson(this.fetchImpl, connection.brokerUrl, {
        method: 'POST',
        headers: {
          authorization: `Bearer ${bearer}`,
          'content-type': 'application/json',
          accept: 'application/json',
        },
        body: JSON.stringify({
          host: connection.host,
          repository: repo?.fullName,
          permissions: connection.permissions,
        }),
      })
      if (status !== 200 || typeof body !== 'object' || body === null) {
        throw new GithubAppError('github-app/upstream', `broker returned ${status}`, 502)
      }
      const record = body as { token?: unknown; expires_at?: unknown; actor?: unknown }
      if (typeof record.token !== 'string' || typeof record.expires_at !== 'string' || typeof record.actor !== 'string') {
        throw new GithubAppError('github-app/upstream', 'broker response was incomplete', 502)
      }
      const minted = { token: record.token, expires_at: record.expires_at, actor: record.actor }
      this.cache.set(key, minted, this.config.tokenTtlSafetyMs, this.now())
      return minted
    } catch (error) {
      const stale = this.cache.getUnexpired(key, this.now())
      if (stale !== undefined) return stale
      if (isGithubAppError(error)) throw error
      throw new GithubAppError('github-app/upstream', 'broker unreachable', 502)
    }
  }

  private async brokerStatus(connection: ConnectionConfig): Promise<ConnectionStatus> {
    if (connection.brokerUrl === undefined || connection.brokerTokenRef === undefined) {
      return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'unavailable' }
    }
    const bearer = await this.credentials.resolveRef(connection.brokerTokenRef)
    if (bearer === undefined) {
      return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'unavailable' }
    }
    const statusUrl = connection.brokerUrl.replace(/\/token\/?$/, '/status')
    try {
      const { status, body } = await githubJson(this.fetchImpl, statusUrl, {
        headers: { authorization: `Bearer ${bearer}`, accept: 'application/json' },
      })
      if (status !== 200) {
        return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'unavailable' }
      }
      const actor = typeof body === 'object' && body !== null && typeof (body as { actor?: unknown }).actor === 'string'
        ? (body as { actor: string }).actor
        : null
      return {
        id: connection.id,
        host: connection.host,
        mode: connection.mode,
        actor,
        state: actor === null ? 'unavailable' : 'connected',
      }
    } catch {
      return { id: connection.id, host: connection.host, mode: connection.mode, actor: null, state: 'unavailable' }
    }
  }

  private async appJwt(connection: ConnectionConfig): Promise<string> {
    if (connection.appId === undefined || connection.privateKeyRef === undefined) {
      throw new GithubAppError('github-app/misconfigured', 'private key not set', 401)
    }
    const pem = await this.credentials.resolveRef(connection.privateKeyRef)
    if (pem === undefined || pem.trim() === '') {
      throw new GithubAppError('github-app/misconfigured', 'private key not set', 401)
    }
    try {
      return signAppJwt(connection.appId, pem, this.now())
    } catch {
      throw new GithubAppError('github-app/misconfigured', 'private key rejected by GitHub', 401)
    }
  }

  private async appSlug(connection: ConnectionConfig, jwt: string): Promise<string> {
    const cached = this.slugs.get(connection.id)
    if (cached !== undefined) return cached
    if (connection.appSlug !== undefined) {
      this.slugs.set(connection.id, connection.appSlug)
      return connection.appSlug
    }
    const app = await getApp(this.fetchImpl, connection.apiUrl, jwt)
    this.slugs.set(connection.id, app.slug)
    return app.slug
  }

  private async appActor(connection: ConnectionConfig): Promise<string> {
    const jwt = await this.appJwt(connection)
    const slug = await this.appSlug(connection, jwt)
    return `${slug}[bot]`
  }
}

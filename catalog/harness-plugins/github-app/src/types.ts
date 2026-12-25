export const PACKAGE_NAME = '@jolearningusa/dsh-github-app'
export const CLIENT_ID_PLACEHOLDER = 'GITHUB_APP_CLIENT_ID'
export const DEFAULT_TOKEN_TTL_SAFETY_MS = 300_000
export const DEVICE_LOGIN_URL = 'https://github.com/login/device'

export type ConnectionMode = 'app' | 'user' | 'broker'

export type PermissionLevel = 'read' | 'write'

export interface ConnectionPermissions {
  readonly contents?: PermissionLevel
  readonly pull_requests?: PermissionLevel
  readonly metadata?: PermissionLevel
  readonly checks?: PermissionLevel
  readonly actions?: PermissionLevel
  readonly statuses?: PermissionLevel
  readonly issues?: PermissionLevel
  readonly workflows?: PermissionLevel
}

export interface ConnectionConfig {
  readonly id: string
  readonly host: string
  readonly apiUrl: string
  readonly loginUrl: string
  readonly mode: ConnectionMode
  readonly owners: readonly string[]
  readonly repos: readonly string[]
  readonly permissions: ConnectionPermissions
  readonly appId?: number
  readonly privateKeyRef?: string
  readonly clientId?: string
  readonly brokerUrl?: string
  readonly brokerTokenRef?: string
  readonly appSlug?: string
}

export interface PluginConfig {
  readonly connections: readonly ConnectionConfig[]
  readonly socketPath: string
  readonly tokenTtlSafetyMs: number
  readonly realGh?: string
}

export interface MintedToken {
  readonly token: string
  readonly expires_at: string
  readonly actor: string
}

export interface UserGrant {
  readonly accessToken: string
  readonly refreshToken?: string
  readonly expiresAt: number
  readonly refreshExpiresAt?: number
  readonly login: string
  readonly tokenType: string
}

export interface ConnectionStatus {
  readonly id: string
  readonly host: string
  readonly mode: ConnectionMode
  readonly actor: string | null
  readonly state: 'connected' | 'disconnected' | 'unavailable'
}

export interface TokenRequest {
  readonly host: string
  readonly repository?: string
}

export interface CredentialStore {
  resolveRef(name: string): Promise<string | undefined>
  readGrant(connectionId: string): Promise<UserGrant | undefined>
  writeGrant(connectionId: string, grant: UserGrant): Promise<void>
  deleteGrant(connectionId: string): Promise<void>
}

export interface FetchLike {
  (input: string, init?: RequestInit): Promise<Response>
}

/**
 * The part of DSH's Cordis context this plugin uses. Reading a service that is
 * neither in the plugin's `inject` nor in a `ctx.inject` scope throws.
 */
export interface CordisContext {
  inject(deps: readonly string[], callback: (ctx: CordisContext) => void): void
  effect(callback: () => () => void | Promise<void>, label?: string): void
  credentials: {
    resolve(ref: unknown): Promise<{ value: string } | undefined>
    readRecord(key: unknown): Promise<{ kind: string; payload?: unknown } | undefined>
    modifyRecord(
      key: unknown,
      mutate: (current: unknown) => Promise<unknown>,
    ): Promise<unknown>
    deleteRecord(key: unknown): Promise<void>
  }
  systemPrompt: {
    section(section: { name: string; order: number; text: string | (() => string) }): void
    getSectionOrder(name: string): number
  }
  shellEnv: {
    register(contributor: unknown): () => void
  }
  /** Only inside `ctx.inject(['authorization'], …)`. */
  authorization: {
    registerFlow(flow: unknown): () => void
  }
  /** Only inside `ctx.inject(['connectorAccounts'], …)`. */
  connectorAccounts: {
    register(registration: unknown): () => void
  }
}

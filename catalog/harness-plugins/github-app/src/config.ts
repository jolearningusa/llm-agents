import { homedir } from 'node:os'
import { join } from 'node:path'
import { GithubAppError } from './errors.ts'
import {
  CLIENT_ID_PLACEHOLDER,
  DEFAULT_TOKEN_TTL_SAFETY_MS,
  type ConnectionConfig,
  type ConnectionMode,
  type ConnectionPermissions,
  type PluginConfig,
} from './types.ts'

const CONNECTION_ID = /^[a-z][a-z0-9-]{0,39}$/
const HOST = /^[A-Za-z0-9.-]+$/
const OWNER = /^(\*|[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?)$/
const REPO = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/
const CREDENTIAL_REF = /^[A-Za-z_][A-Za-z0-9_]*$/
const SECRET_VALUE = /-----BEGIN [A-Z ]*PRIVATE KEY-----|\bghs_[A-Za-z0-9_]+\b|\bghu_[A-Za-z0-9_]+\b|\bghp_[A-Za-z0-9_]+\b|\bghr_[A-Za-z0-9_]+\b/

const DEFAULT_PERMISSIONS: ConnectionPermissions = {
  contents: 'write',
  pull_requests: 'write',
  metadata: 'read',
  checks: 'read',
  actions: 'read',
}

export const DEFAULT_USER_CONNECTION = {
  id: 'agent-os',
  host: 'github.com',
  mode: 'user' as const,
  owners: ['*'],
  clientId: CLIENT_ID_PLACEHOLDER,
}

export function defaultSocketPath(env: NodeJS.ProcessEnv = process.env): string {
  const home = env.DSH_HOME && env.DSH_HOME.trim() !== '' ? env.DSH_HOME : join(homedir(), '.dsh')
  return join(home, 'run', 'github-app.sock')
}

export function apiUrlFor(host: string, override?: string): string {
  if (override && override.trim() !== '') return override.replace(/\/$/, '')
  if (host === 'github.com') return 'https://api.github.com'
  return `https://${host}/api/v3`
}

export function loginUrlFor(host: string): string {
  if (host === 'github.com') return 'https://github.com'
  return `https://${host}`
}

export function isPlaceholderClientId(clientId: string | undefined): boolean {
  return clientId === undefined || clientId.trim() === '' || clientId === CLIENT_ID_PLACEHOLDER
}

function fail(message: string): never {
  throw new GithubAppError('github-app/invalid-config', message, 500)
}

function asRecord(value: unknown, label: string): Record<string, unknown> {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) fail(`${label} must be an object`)
  return value as Record<string, unknown>
}

function scanSecrets(value: unknown, path: string): void {
  if (typeof value === 'string') {
    if (SECRET_VALUE.test(value)) fail(`${path} looks like a key or token; store secrets in the credential store`)
    return
  }
  if (Array.isArray(value)) {
    value.forEach((item, index) => scanSecrets(item, `${path}[${index}]`))
    return
  }
  if (typeof value === 'object' && value !== null) {
    for (const [key, nested] of Object.entries(value)) scanSecrets(nested, `${path}.${key}`)
  }
}

function stringField(record: Record<string, unknown>, key: string, label: string, required: boolean): string | undefined {
  const value = record[key]
  if (value === undefined || value === null || value === '') {
    if (required) fail(`${label} is required`)
    return undefined
  }
  if (typeof value !== 'string') fail(`${label} must be a string`)
  return value
}

function parsePermissions(value: unknown): ConnectionPermissions {
  if (value === undefined) return DEFAULT_PERMISSIONS
  const record = asRecord(value, 'permissions')
  const out: Record<string, 'read' | 'write'> = {}
  for (const [key, level] of Object.entries(record)) {
    if (level !== 'read' && level !== 'write') fail(`permissions.${key} must be read or write`)
    out[key] = level
  }
  return { ...DEFAULT_PERMISSIONS, ...out }
}

function parseConnection(raw: unknown, index: number): ConnectionConfig {
  const record = asRecord(raw, `connections[${index}]`)
  const id = stringField(record, 'id', `connections[${index}].id`, true)!
  if (!CONNECTION_ID.test(id)) fail(`connections[${index}].id must match [a-z][a-z0-9-]{0,39}`)
  const host = (stringField(record, 'host', `connections[${index}].host`, false) ?? 'github.com').toLowerCase()
  if (!HOST.test(host)) fail(`connections[${index}].host is invalid`)
  const mode = (stringField(record, 'mode', `connections[${index}].mode`, true) ?? '') as ConnectionMode
  if (mode !== 'app' && mode !== 'user' && mode !== 'broker') {
    fail(`connections[${index}].mode must be app, user, or broker`)
  }
  const ownersRaw = record.owners
  if (!Array.isArray(ownersRaw) || ownersRaw.length === 0) fail(`connections[${index}].owners must be a non-empty array`)
  const owners = ownersRaw.map((owner, ownerIndex) => {
    if (typeof owner !== 'string' || !OWNER.test(owner)) fail(`connections[${index}].owners[${ownerIndex}] is invalid`)
    return owner
  })
  const reposRaw = record.repos ?? []
  if (!Array.isArray(reposRaw)) fail(`connections[${index}].repos must be an array`)
  const repos = reposRaw.map((repo, repoIndex) => {
    if (typeof repo !== 'string' || !REPO.test(repo)) fail(`connections[${index}].repos[${repoIndex}] must be owner/name`)
    return repo.toLowerCase()
  })
  const apiUrl = apiUrlFor(host, stringField(record, 'apiUrl', `connections[${index}].apiUrl`, false))
  const connection: ConnectionConfig = {
    id,
    host,
    apiUrl,
    loginUrl: loginUrlFor(host),
    mode,
    owners,
    repos,
    permissions: parsePermissions(record.permissions),
    appSlug: stringField(record, 'appSlug', `connections[${index}].appSlug`, false),
  }
  if (mode === 'app') {
    const appId = record.appId
    if (typeof appId !== 'number' || !Number.isInteger(appId) || appId <= 0) {
      fail(`connections[${index}].appId must be a positive integer`)
    }
    const privateKeyRef = stringField(record, 'privateKeyRef', `connections[${index}].privateKeyRef`, true)!
    if (!CREDENTIAL_REF.test(privateKeyRef)) fail(`connections[${index}].privateKeyRef must be a credential key name`)
    return { ...connection, appId, privateKeyRef }
  }
  if (mode === 'user') {
    const clientId = stringField(record, 'clientId', `connections[${index}].clientId`, true)!
    return { ...connection, clientId }
  }
  const brokerUrl = stringField(record, 'brokerUrl', `connections[${index}].brokerUrl`, true)!
  const brokerTokenRef = stringField(record, 'brokerTokenRef', `connections[${index}].brokerTokenRef`, true)!
  if (!CREDENTIAL_REF.test(brokerTokenRef)) fail(`connections[${index}].brokerTokenRef must be a credential key name`)
  return { ...connection, brokerUrl, brokerTokenRef }
}

function ownersOverlap(left: ConnectionConfig, right: ConnectionConfig): boolean {
  if (left.host !== right.host) return false
  if (left.owners.includes('*') || right.owners.includes('*')) return true
  return left.owners.some((owner) => right.owners.includes(owner))
}

export function loadConfig(raw: unknown = {}, env: NodeJS.ProcessEnv = process.env): PluginConfig {
  const input = raw === undefined || raw === null ? {} : asRecord(raw, 'config')
  scanSecrets(input, 'config')
  const connectionsRaw = input.connections
  const connections = connectionsRaw === undefined
    ? [parseConnection(DEFAULT_USER_CONNECTION, 0)]
    : (() => {
        if (!Array.isArray(connectionsRaw) || connectionsRaw.length === 0) fail('config.connections must be a non-empty array')
        return connectionsRaw.map((item, index) => parseConnection(item, index))
      })()
  const ids = new Set<string>()
  for (const connection of connections) {
    if (ids.has(connection.id)) fail(`duplicate connection id ${connection.id}`)
    ids.add(connection.id)
  }
  for (let i = 0; i < connections.length; i += 1) {
    for (let j = i + 1; j < connections.length; j += 1) {
      if (ownersOverlap(connections[i]!, connections[j]!)) {
        fail(`connections ${connections[i]!.id} and ${connections[j]!.id} claim the same owner on ${connections[i]!.host}`)
      }
    }
  }
  const socketPath = typeof input.socketPath === 'string' && input.socketPath.trim() !== ''
    ? input.socketPath
    : defaultSocketPath(env)
  const tokenTtlSafetyMs = typeof input.tokenTtlSafetyMs === 'number' && Number.isFinite(input.tokenTtlSafetyMs)
    ? input.tokenTtlSafetyMs
    : DEFAULT_TOKEN_TTL_SAFETY_MS
  const realGh = typeof input.realGh === 'string' && input.realGh.trim() !== '' ? input.realGh : undefined
  return { connections, socketPath, tokenTtlSafetyMs, realGh }
}

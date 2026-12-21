import { GithubAppError } from './errors.ts'
import type { ConnectionConfig, PluginConfig } from './types.ts'

export interface RepoRef {
  readonly host: string
  readonly owner: string
  readonly name: string
  readonly fullName: string
}

export function parseRepository(host: string, repository: string): RepoRef {
  const trimmed = repository.replace(/\.git$/i, '').replace(/^\/+|\/+$/g, '')
  const parts = trimmed.split('/').filter(Boolean)
  if (parts.length < 2) {
    throw new GithubAppError('github-app/no-connection', `repository ${repository} is not owner/name`, 404)
  }
  const owner = parts[parts.length - 2]!
  const name = parts[parts.length - 1]!
  return { host: host.toLowerCase(), owner, name, fullName: `${owner}/${name}` }
}

export function routeConnection(config: PluginConfig, host: string, owner?: string): ConnectionConfig {
  const normalizedHost = host.toLowerCase()
  const matches = config.connections.filter((connection) => connection.host === normalizedHost)
  if (matches.length === 0) {
    throw new GithubAppError(
      'github-app/no-connection',
      owner === undefined ? `no GitHub connection for host ${host}` : `no GitHub connection for ${owner} on ${host}`,
      404,
    )
  }
  if (owner === undefined) {
    if (matches.length === 1) return matches[0]!
    throw new GithubAppError(
      'github-app/ambiguous-installation',
      `several connections on ${host}; name the repository`,
      409,
    )
  }
  const ownerLower = owner.toLowerCase()
  const found = matches.find((connection) =>
    connection.owners.includes('*') || connection.owners.some((candidate) => candidate.toLowerCase() === ownerLower),
  )
  if (found === undefined) {
    throw new GithubAppError(
      'github-app/no-connection',
      `no GitHub connection for ${owner} on ${host}`,
      404,
    )
  }
  return found
}

export function assertRepoAllowed(connection: ConnectionConfig, repo: RepoRef): void {
  if (connection.repos.length === 0) return
  if (!connection.repos.includes(repo.fullName.toLowerCase())) {
    throw new GithubAppError(
      'github-app/not-allowed',
      `${repo.fullName} is outside the allow-list for connection ${connection.id}`,
      403,
    )
  }
}

export function cacheKey(connectionId: string, repository: string | undefined, scope: string): string {
  return `${connectionId}\0${repository ?? '*'}\0${scope}`
}

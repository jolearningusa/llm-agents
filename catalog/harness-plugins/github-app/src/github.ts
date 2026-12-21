import { GithubAppError } from './errors.ts'
import type { ConnectionPermissions, FetchLike } from './types.ts'

export interface GithubClient {
  readonly fetch: FetchLike
}

function headers(token: string, jwt = false): Record<string, string> {
  return {
    accept: 'application/vnd.github+json',
    authorization: `${jwt ? 'Bearer' : 'Bearer'} ${token}`,
    'user-agent': 'dsh-github-app',
    'x-github-api-version': '2022-11-28',
  }
}

async function readJson(response: Response): Promise<unknown> {
  const text = await response.text()
  if (text.trim() === '') return {}
  try {
    return JSON.parse(text) as unknown
  } catch {
    return { message: text }
  }
}

function rateLimitError(response: Response): GithubAppError | undefined {
  if (response.status !== 403) return undefined
  if (response.headers.get('x-ratelimit-remaining') !== '0') return undefined
  const reset = response.headers.get('x-ratelimit-reset')
  const resetAt = reset ? new Date(Number(reset) * 1000).toISOString() : undefined
  return new GithubAppError(
    'github-app/upstream',
    resetAt ? `GitHub rate limit exhausted until ${resetAt}` : 'GitHub rate limit exhausted',
    502,
    resetAt === undefined ? {} : { resetAt },
  )
}

export async function githubJson(
  fetchImpl: FetchLike,
  url: string,
  init: RequestInit,
): Promise<{ status: number; body: unknown; response: Response }> {
  let response: Response
  try {
    response = await fetchImpl(url, init)
  } catch (error) {
    throw new GithubAppError('github-app/upstream', `GitHub request failed: ${(error as Error).message}`, 502)
  }
  const limited = rateLimitError(response)
  if (limited) throw limited
  return { status: response.status, body: await readJson(response), response }
}

export async function getApp(fetchImpl: FetchLike, apiUrl: string, jwt: string): Promise<{ slug: string; name: string }> {
  const { status, body } = await githubJson(fetchImpl, `${apiUrl}/app`, { headers: headers(jwt, true) })
  if (status === 401 || status === 404) {
    throw new GithubAppError('github-app/misconfigured', 'App not found or private key rejected by GitHub', 401)
  }
  if (status !== 200 || typeof body !== 'object' || body === null) {
    throw new GithubAppError('github-app/upstream', `GET /app failed with ${status}`, 502)
  }
  const record = body as { slug?: unknown; name?: unknown }
  if (typeof record.slug !== 'string') {
    throw new GithubAppError('github-app/upstream', 'GET /app returned no slug', 502)
  }
  return { slug: record.slug, name: typeof record.name === 'string' ? record.name : record.slug }
}

export async function getRepoInstallation(
  fetchImpl: FetchLike,
  apiUrl: string,
  jwt: string,
  owner: string,
  repo: string,
  slug: string,
  host: string,
): Promise<number> {
  const { status, body } = await githubJson(
    fetchImpl,
    `${apiUrl}/repos/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}/installation`,
    { headers: headers(jwt, true) },
  )
  if (status === 404) {
    const installUrl = host === 'github.com'
      ? `https://github.com/apps/${slug}/installations/new`
      : `https://${host}/github-apps/${slug}/installations/new`
    throw new GithubAppError(
      'github-app/not-installed',
      `GitHub App is not installed on ${owner}/${repo}. Install it at ${installUrl}`,
      409,
      { installUrl },
    )
  }
  if (status !== 200 || typeof body !== 'object' || body === null || typeof (body as { id?: unknown }).id !== 'number') {
    throw new GithubAppError('github-app/upstream', `installation lookup failed with ${status}`, 502)
  }
  return (body as { id: number }).id
}

export async function listAppInstallations(
  fetchImpl: FetchLike,
  apiUrl: string,
  jwt: string,
): Promise<readonly number[]> {
  const { status, body } = await githubJson(fetchImpl, `${apiUrl}/app/installations`, { headers: headers(jwt, true) })
  if (status !== 200 || !Array.isArray(body)) {
    throw new GithubAppError('github-app/upstream', `GET /app/installations failed with ${status}`, 502)
  }
  return body
    .map((item) => (typeof item === 'object' && item !== null ? (item as { id?: unknown }).id : undefined))
    .filter((id): id is number => typeof id === 'number')
}

export async function createInstallationToken(
  fetchImpl: FetchLike,
  apiUrl: string,
  jwt: string,
  installationId: number,
  repositories: readonly string[] | undefined,
  permissions: ConnectionPermissions,
): Promise<{ token: string; expiresAt: string }> {
  const payload: Record<string, unknown> = { permissions }
  if (repositories !== undefined) payload.repositories = repositories
  const { status, body } = await githubJson(
    fetchImpl,
    `${apiUrl}/app/installations/${installationId}/access_tokens`,
    {
      method: 'POST',
      headers: { ...headers(jwt, true), 'content-type': 'application/json' },
      body: JSON.stringify(payload),
    },
  )
  if (status !== 201 || typeof body !== 'object' || body === null) {
    throw new GithubAppError('github-app/upstream', `installation token failed with ${status}`, 502)
  }
  const record = body as { token?: unknown; expires_at?: unknown }
  if (typeof record.token !== 'string' || typeof record.expires_at !== 'string') {
    throw new GithubAppError('github-app/upstream', 'installation token response was incomplete', 502)
  }
  return { token: record.token, expiresAt: record.expires_at }
}

export async function getAuthenticatedUser(
  fetchImpl: FetchLike,
  apiUrl: string,
  token: string,
): Promise<{ login: string }> {
  const { status, body } = await githubJson(fetchImpl, `${apiUrl}/user`, { headers: headers(token) })
  if (status === 401) {
    throw new GithubAppError('github-app/not-connected', 'GitHub user token was rejected; reconnect on the Plugins page', 401)
  }
  if (status !== 200 || typeof body !== 'object' || body === null || typeof (body as { login?: unknown }).login !== 'string') {
    throw new GithubAppError('github-app/upstream', `GET /user failed with ${status}`, 502)
  }
  return { login: (body as { login: string }).login }
}

export async function postForm(
  fetchImpl: FetchLike,
  url: string,
  fields: Record<string, string>,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const encoded = new URLSearchParams(fields).toString()
  const { status, body } = await githubJson(fetchImpl, url, {
    method: 'POST',
    headers: {
      accept: 'application/json',
      'content-type': 'application/x-www-form-urlencoded',
      'user-agent': 'dsh-github-app',
    },
    body: encoded,
  })
  const record = typeof body === 'object' && body !== null ? body as Record<string, unknown> : {}
  return { status, body: record }
}

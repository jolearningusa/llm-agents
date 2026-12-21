import { GithubAppError } from './errors.ts'
import { getAuthenticatedUser, postForm } from './github.ts'
import type { ConnectionConfig, FetchLike, UserGrant } from './types.ts'

export interface DeviceCode {
  readonly deviceCode: string
  readonly userCode: string
  readonly verificationUri: string
  readonly expiresIn: number
  readonly interval: number
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(signal.reason ?? new Error('aborted'))
      return
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    const onAbort = (): void => {
      clearTimeout(timer)
      reject(signal?.reason ?? new Error('aborted'))
    }
    signal?.addEventListener('abort', onAbort, { once: true })
  })
}

export async function requestDeviceCode(
  fetchImpl: FetchLike,
  connection: ConnectionConfig,
): Promise<DeviceCode> {
  if (connection.clientId === undefined) {
    throw new GithubAppError('github-app/misconfigured', 'client ID is not set', 401)
  }
  const { status, body } = await postForm(fetchImpl, `${connection.loginUrl}/login/device/code`, {
    client_id: connection.clientId,
    scope: 'offline_access',
  })
  if (status !== 200 || typeof body.device_code !== 'string' || typeof body.user_code !== 'string') {
    const error = typeof body.error === 'string' ? body.error : `device code request failed with ${status}`
    throw new GithubAppError('github-app/upstream', error, 502)
  }
  return {
    deviceCode: body.device_code,
    userCode: body.user_code,
    verificationUri: typeof body.verification_uri === 'string' ? body.verification_uri : `${connection.loginUrl}/login/device`,
    expiresIn: typeof body.expires_in === 'number' ? body.expires_in : 900,
    interval: typeof body.interval === 'number' ? body.interval : 5,
  }
}

function grantFromTokenBody(body: Record<string, unknown>, login: string, nowMs: number): UserGrant {
  if (typeof body.access_token !== 'string') {
    throw new GithubAppError('github-app/upstream', 'GitHub returned no access token', 502)
  }
  const expiresIn = typeof body.expires_in === 'number' ? body.expires_in : 8 * 60 * 60
  const refreshExpiresIn = typeof body.refresh_token_expires_in === 'number' ? body.refresh_token_expires_in : undefined
  return {
    accessToken: body.access_token,
    refreshToken: typeof body.refresh_token === 'string' ? body.refresh_token : undefined,
    expiresAt: nowMs + expiresIn * 1000,
    refreshExpiresAt: refreshExpiresIn === undefined ? undefined : nowMs + refreshExpiresIn * 1000,
    login,
    tokenType: typeof body.token_type === 'string' ? body.token_type : 'bearer',
  }
}

export async function pollDeviceToken(
  fetchImpl: FetchLike,
  connection: ConnectionConfig,
  device: DeviceCode,
  signal?: AbortSignal,
  now: () => number = Date.now,
): Promise<UserGrant> {
  if (connection.clientId === undefined) {
    throw new GithubAppError('github-app/misconfigured', 'client ID is not set', 401)
  }
  const deadline = now() + device.expiresIn * 1000
  let intervalMs = Math.max(device.interval, 0) * 1000
  if (intervalMs === 0) intervalMs = 10
  while (now() < deadline) {
    if (signal?.aborted) throw new GithubAppError('github-app/not-connected', 'Connect was cancelled', 401)
    await sleep(intervalMs, signal)
    const { body } = await postForm(fetchImpl, `${connection.loginUrl}/login/oauth/access_token`, {
      client_id: connection.clientId,
      device_code: device.deviceCode,
      grant_type: 'urn:ietf:params:oauth:grant-type:device_code',
    })
    if (typeof body.access_token === 'string') {
      const user = await getAuthenticatedUser(fetchImpl, connection.apiUrl, body.access_token)
      return grantFromTokenBody(body, user.login, now())
    }
    const error = typeof body.error === 'string' ? body.error : ''
    if (error === 'authorization_pending') continue
    if (error === 'slow_down') {
      intervalMs += 5000
      continue
    }
    if (error === 'expired_token') {
      throw new GithubAppError('github-app/not-connected', 'device code expired; click Connect again', 401)
    }
    if (error === 'access_denied') {
      throw new GithubAppError('github-app/not-connected', 'GitHub authorization was denied', 401)
    }
    throw new GithubAppError('github-app/upstream', error === '' ? 'device flow failed' : error, 502)
  }
  throw new GithubAppError('github-app/not-connected', 'device code expired; click Connect again', 401)
}

export async function refreshUserGrant(
  fetchImpl: FetchLike,
  connection: ConnectionConfig,
  grant: UserGrant,
  nowMs: number = Date.now(),
): Promise<UserGrant> {
  if (connection.clientId === undefined) {
    throw new GithubAppError('github-app/misconfigured', 'client ID is not set', 401)
  }
  if (grant.refreshToken === undefined) {
    throw new GithubAppError('github-app/not-connected', 'refresh token missing; reconnect on the Plugins page', 401)
  }
  if (grant.refreshExpiresAt !== undefined && nowMs >= grant.refreshExpiresAt) {
    throw new GithubAppError('github-app/not-connected', 'refresh token expired; reconnect on the Plugins page', 401)
  }
  const { body } = await postForm(fetchImpl, `${connection.loginUrl}/login/oauth/access_token`, {
    client_id: connection.clientId,
    grant_type: 'refresh_token',
    refresh_token: grant.refreshToken,
  })
  if (typeof body.access_token !== 'string') {
    throw new GithubAppError('github-app/not-connected', 'refresh failed; reconnect on the Plugins page', 401)
  }
  const login = grant.login
  return grantFromTokenBody(body, login, nowMs)
}

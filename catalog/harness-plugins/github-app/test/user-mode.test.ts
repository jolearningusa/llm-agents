import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { loadConfig } from '../src/config.ts'
import { GithubAppError } from '../src/errors.ts'
import { MemoryCredentialStore } from '../src/grants.ts'
import { TokenService } from '../src/tokens.ts'
import { GithubAccountSource, presentAccount } from '../src/account.ts'
import { startStub, tempDir } from './helpers.ts'
import { createRuntime } from '../src/index.ts'
import { request } from 'node:http'
import { join } from 'node:path'

function socketJson(socketPath: string, method: string, path: string, body?: unknown): Promise<{ status: number; json: Record<string, unknown> }> {
  const payload = body === undefined ? undefined : JSON.stringify(body)
  return new Promise((resolve, reject) => {
    const req = request({
      socketPath,
      path,
      method,
      headers: payload === undefined ? {} : { 'content-type': 'application/json', 'content-length': Buffer.byteLength(payload) },
    }, (res) => {
      const chunks: Buffer[] = []
      res.on('data', (chunk) => chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)))
      res.on('end', () => {
        resolve({ status: res.statusCode ?? 0, json: JSON.parse(Buffer.concat(chunks).toString('utf8')) as Record<string, unknown> })
      })
    })
    req.on('error', reject)
    if (payload !== undefined) req.write(payload)
    req.end()
  })
}

describe('user mode', () => {
  it('fails closed with not-connected before Connect', async () => {
    const tokens = new TokenService({
      config: loadConfig({
        connections: [{ id: 'agent-os', mode: 'user', owners: ['*'], clientId: 'Iv1.test' }],
      }),
      credentials: new MemoryCredentialStore(),
    })
    await assert.rejects(
      () => tokens.mint({ host: 'github.com', repository: 'acme/widgets' }),
      (error: unknown) => error instanceof GithubAppError && error.code === 'github-app/not-connected' && error.status === 401,
    )
  })

  it('Connect completes device flow, shows the login, and stores the grant only in the credential store', async () => {
    let polls = 0
    const stub = await startStub([
      {
        method: 'POST',
        path: '/login/device/code',
        handler: () => ({
          status: 200,
          body: {
            device_code: 'device-1',
            user_code: 'ABCD-EFGH',
            verification_uri: 'https://github.com/login/device',
            expires_in: 900,
            interval: 0,
          },
        }),
      },
      {
        method: 'POST',
        path: '/login/oauth/access_token',
        handler: (_req, body) => {
          polls += 1
          if (body.includes('grant_type=refresh_token')) {
            return {
              status: 200,
              body: {
                access_token: 'user-access-refreshed',
                refresh_token: 'user-refresh-refreshed',
                expires_in: 28800,
                refresh_token_expires_in: 15897600,
                token_type: 'bearer',
              },
            }
          }
          if (polls === 1) return { status: 200, body: { error: 'authorization_pending' } }
          return {
            status: 200,
            body: {
              access_token: 'user-access',
              refresh_token: 'user-refresh',
              expires_in: 28800,
              refresh_token_expires_in: 15897600,
              token_type: 'bearer',
            },
          }
        },
      },
      {
        method: 'GET',
        path: '/user',
        handler: () => ({ status: 200, body: { login: 'octocat' } }),
      },
    ])
    try {
      const credentials = new MemoryCredentialStore()
      const config = loadConfig({
        connections: [{
          id: 'agent-os',
          mode: 'user',
          owners: ['*'],
          clientId: 'Iv1.test',
          apiUrl: stub.url,
        }],
      })
      // loginUrl is derived from host github.com; point fetch at the stub for GitHub HTTP.
      const fetchImpl: typeof fetch = (input, init) => {
        const url = String(input).replace('https://github.com', stub.url).replace('https://api.github.com', stub.url)
        return fetch(url, init)
      }
      const tokens = new TokenService({ config, credentials, fetch: fetchImpl })
      const source = new GithubAccountSource(tokens, config.connections[0]!, fetchImpl)
      assert.equal(presentAccount(source.snapshot()).status && (presentAccount(source.snapshot()).status as { en: string }).en, 'Not connected')
      const op = await source.start('connect')
      await source['running']
      const display = presentAccount(source.snapshot())
      assert.match(String((display.status as { en: string }).en), /Connected as octocat/)
      const grant = await credentials.readGrant('agent-os')
      assert.equal(grant?.login, 'octocat')
      assert.equal(grant?.accessToken, 'user-access')
      const minted = await tokens.mint({ host: 'github.com', repository: 'acme/widgets' })
      assert.equal(minted.actor, 'octocat')
      assert.equal(minted.token, 'user-access')
      await source.start('disconnect')
      await source['running']
      assert.equal(await credentials.readGrant('agent-os'), undefined)
      await assert.rejects(
        () => tokens.mint({ host: 'github.com', repository: 'acme/widgets' }),
        (error: unknown) => error instanceof GithubAppError && error.code === 'github-app/not-connected',
      )
      assert.equal(op.startsWith('op-'), true)
    } finally {
      await stub.close()
    }
  })

  it('refreshes an expired access token without a prompt', async () => {
    const stub = await startStub([
      {
        method: 'POST',
        path: '/login/oauth/access_token',
        handler: () => ({
          status: 200,
          body: {
            access_token: 'user-access-refreshed',
            refresh_token: 'user-refresh-refreshed',
            expires_in: 28800,
            refresh_token_expires_in: 15897600,
            token_type: 'bearer',
          },
        }),
      },
      { method: 'GET', path: '/user', handler: () => ({ status: 200, body: { login: 'octocat' } }) },
    ])
    try {
      const credentials = new MemoryCredentialStore()
      await credentials.writeGrant('agent-os', {
        accessToken: 'user-access-expired',
        refreshToken: 'user-refresh',
        expiresAt: Date.now() - 1000,
        refreshExpiresAt: Date.now() + 86400_000,
        login: 'octocat',
        tokenType: 'bearer',
      })
      const fetchImpl: typeof fetch = (input, init) => {
        const url = String(input).replace('https://github.com', stub.url).replace('https://api.github.com', stub.url)
        return fetch(url, init)
      }
      const tokens = new TokenService({
        config: loadConfig({
          connections: [{ id: 'agent-os', mode: 'user', owners: ['*'], clientId: 'Iv1.test', apiUrl: stub.url }],
        }),
        credentials,
        fetch: fetchImpl,
      })
      const minted = await tokens.mint({ host: 'github.com', repository: 'acme/widgets' })
      assert.equal(minted.token, 'user-access-refreshed')
      const stored = await credentials.readGrant('agent-os')
      assert.equal(stored?.accessToken, 'user-access-refreshed')
    } finally {
      await stub.close()
    }
  })

  it('serves socket errors for not-connected and status without tokens', async () => {
    const dir = tempDir('gha-sock-')
    const socketPath = join(dir, 'github-app.sock')
    const runtime = createRuntime({
      socketPath,
      connections: [{ id: 'agent-os', mode: 'user', owners: ['*'], clientId: 'Iv1.test' }],
    })
    await runtime.start()
    try {
      const denied = await socketJson(socketPath, 'POST', '/v1/token', { host: 'github.com', repository: 'acme/widgets' })
      assert.equal(denied.status, 401)
      assert.equal(denied.json.error, 'github-app/not-connected')
      const status = await socketJson(socketPath, 'GET', '/v1/status')
      assert.equal(status.status, 200)
      const connections = status.json.connections as Array<Record<string, unknown>>
      assert.equal(connections[0]?.id, 'agent-os')
      assert.equal(connections[0]?.state, 'disconnected')
      assert.equal(JSON.stringify(status.json).includes('token'), false)
    } finally {
      await runtime.stop()
    }
  })
})

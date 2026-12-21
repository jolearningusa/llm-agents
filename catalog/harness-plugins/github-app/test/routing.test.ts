import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { loadConfig } from '../src/config.ts'
import { GithubAppError } from '../src/errors.ts'
import { MemoryCredentialStore } from '../src/grants.ts'
import { cacheKey, routeConnection } from '../src/routing.ts'
import { TokenCache } from '../src/cache.ts'
import { TokenService } from '../src/tokens.ts'

describe('routing and cache', () => {
  it('routes by host and owner, including *', () => {
    const config = loadConfig({
      connections: [
        { id: 'agent-os', mode: 'user', owners: ['*'], clientId: 'Iv1.test' },
      ],
    })
    const connection = routeConnection(config, 'github.com', 'anyone')
    assert.equal(connection.id, 'agent-os')
  })

  it('names the repository when no connection matches', () => {
    const config = loadConfig({
      connections: [
        { id: 'only-acme', mode: 'user', owners: ['acme'], clientId: 'Iv1.test' },
      ],
    })
    assert.throws(
      () => routeConnection(config, 'github.com', 'other'),
      (error: unknown) => error instanceof GithubAppError && /other/.test((error as Error).message),
    )
  })

  it('does not serve a token cached for one repository to another', () => {
    const cache = new TokenCache()
    const first = cacheKey('agent-os', 'acme/one', 'user')
    const second = cacheKey('agent-os', 'acme/two', 'user')
    cache.set(first, { token: 'token-one', expires_at: new Date(Date.now() + 3600_000).toISOString(), actor: 'octocat' }, 0)
    assert.equal(cache.get(first)?.token, 'token-one')
    assert.equal(cache.get(second), undefined)
  })

  it('refuses a repository outside the allow-list', async () => {
    const credentials = new MemoryCredentialStore()
    await credentials.writeGrant('agent-os', {
      accessToken: 'user-access',
      expiresAt: Date.now() + 3600_000,
      login: 'octocat',
      tokenType: 'bearer',
    })
    const tokens = new TokenService({
      config: loadConfig({
        connections: [{
          id: 'agent-os',
          mode: 'user',
          owners: ['*'],
          repos: ['acme/allowed'],
          clientId: 'Iv1.test',
        }],
      }),
      credentials,
    })
    await assert.rejects(
      () => tokens.mint({ host: 'github.com', repository: 'acme/denied' }),
      (error: unknown) => error instanceof GithubAppError && error.code === 'github-app/not-allowed',
    )
  })
})

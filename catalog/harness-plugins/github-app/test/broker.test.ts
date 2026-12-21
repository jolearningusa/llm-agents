import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { loadConfig } from '../src/config.ts'
import { GithubAppError } from '../src/errors.ts'
import { MemoryCredentialStore } from '../src/grants.ts'
import { TokenService } from '../src/tokens.ts'
import { startStub } from './helpers.ts'

describe('broker mode', () => {
  it('serves tokens from a stub broker and maps errors', async () => {
    const stub = await startStub([
      {
        method: 'POST',
        path: '/github/token',
        handler: () => ({
          status: 200,
          body: {
            token: 'broker-token',
            expires_at: new Date(Date.now() + 3600_000).toISOString(),
            actor: 'broker-bot',
          },
        }),
      },
    ])
    try {
      const credentials = new MemoryCredentialStore()
      credentials.refs.set('GITHUB_BROKER_TOKEN', 'broker-secret')
      const tokens = new TokenService({
        config: loadConfig({
          connections: [{
            id: 'brokered',
            mode: 'broker',
            owners: ['*'],
            brokerUrl: `${stub.url}/github/token`,
            brokerTokenRef: 'GITHUB_BROKER_TOKEN',
          }],
        }),
        credentials,
      })
      const minted = await tokens.mint({ host: 'github.com', repository: 'acme/widgets' })
      assert.equal(minted.token, 'broker-token')
      assert.equal(minted.actor, 'broker-bot')
    } finally {
      await stub.close()
    }

    const down = await startStub([
      { method: 'POST', path: '/github/token', handler: () => ({ status: 503, body: { error: 'down' } }) },
    ])
    try {
      const credentials = new MemoryCredentialStore()
      credentials.refs.set('GITHUB_BROKER_TOKEN', 'broker-secret')
      const tokens = new TokenService({
        config: loadConfig({
          connections: [{
            id: 'brokered',
            mode: 'broker',
            owners: ['*'],
            brokerUrl: `${down.url}/github/token`,
            brokerTokenRef: 'GITHUB_BROKER_TOKEN',
          }],
        }),
        credentials,
      })
      await assert.rejects(
        () => tokens.mint({ host: 'github.com', repository: 'acme/widgets' }),
        (error: unknown) => error instanceof GithubAppError && error.code === 'github-app/upstream',
      )
    } finally {
      await down.close()
    }
  })
})

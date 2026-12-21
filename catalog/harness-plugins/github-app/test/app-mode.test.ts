import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { loadConfig } from '../src/config.ts'
import { GithubAppError } from '../src/errors.ts'
import { MemoryCredentialStore } from '../src/grants.ts'
import { TokenService } from '../src/tokens.ts'
import { startStub, testKeyPair } from './helpers.ts'

describe('app mode', () => {
  it('mints a repository-scoped installation token and reports the bot actor', async () => {
    const keys = testKeyPair()
    const stub = await startStub([
      { method: 'GET', path: '/app', handler: () => ({ status: 200, body: { slug: 'agent-os', name: 'Agent OS' } }) },
      { method: 'GET', path: '/repos/acme/widgets/installation', handler: () => ({ status: 200, body: { id: 99 } }) },
      {
        method: 'POST',
        path: '/app/installations/99/access_tokens',
        handler: (_req, body) => {
          const parsed = JSON.parse(body) as { repositories?: string[] }
          assert.deepEqual(parsed.repositories, ['widgets'])
          return {
            status: 201,
            body: { token: 'install-token-one', expires_at: new Date(Date.now() + 3600_000).toISOString() },
          }
        },
      },
      { method: 'GET', path: '/repos/acme/other/installation', handler: () => ({ status: 404, body: { message: 'Not Found' } }) },
    ])
    try {
      const credentials = new MemoryCredentialStore()
      credentials.refs.set('GITHUB_APP_PRIVATE_KEY', keys.privateKey)
      const tokens = new TokenService({
        config: loadConfig({
          connections: [{
            id: 'bot',
            mode: 'app',
            owners: ['acme'],
            appId: 7,
            privateKeyRef: 'GITHUB_APP_PRIVATE_KEY',
            apiUrl: stub.url,
          }],
        }),
        credentials,
        fetch: (input, init) => fetch(String(input).replace('https://api.github.com', stub.url), init),
      })
      const minted = await tokens.mint({ host: 'github.com', repository: 'acme/widgets' })
      assert.equal(minted.actor, 'agent-os[bot]')
      assert.equal(minted.token, 'install-token-one')
      await assert.rejects(
        () => tokens.mint({ host: 'github.com', repository: 'acme/other' }),
        (error: unknown) => error instanceof GithubAppError && error.code === 'github-app/not-installed',
      )
    } finally {
      await stub.close()
    }
  })
})

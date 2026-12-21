import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { loadConfig } from '../src/config.ts'
import { GithubAppError } from '../src/errors.ts'

describe('config load', () => {
  it('defaults to Agent OS user mode with a documented clientId placeholder', () => {
    const config = loadConfig({})
    assert.equal(config.connections.length, 1)
    assert.equal(config.connections[0]?.id, 'agent-os')
    assert.equal(config.connections[0]?.mode, 'user')
    assert.deepEqual(config.connections[0]?.owners, ['*'])
    assert.equal(config.connections[0]?.clientId, 'GITHUB_APP_CLIENT_ID')
  })

  it('accepts user mode with clientId and does not require appId or privateKeyRef', () => {
    const config = loadConfig({
      connections: [{
        id: 'agent-os',
        host: 'github.com',
        mode: 'user',
        owners: ['*'],
        clientId: 'Iv1.testclient',
      }],
    })
    assert.equal(config.connections[0]?.mode, 'user')
    assert.equal(config.connections[0]?.appId, undefined)
    assert.equal(config.connections[0]?.privateKeyRef, undefined)
  })

  it('rejects a literal PEM or token in config', () => {
    assert.throws(
      () => loadConfig({
        connections: [{
          id: 'agent-os',
          mode: 'user',
          owners: ['*'],
          clientId: 'ghu_not_a_real_token',
        }],
      }),
      (error: unknown) => error instanceof GithubAppError && error.code === 'github-app/invalid-config',
    )
    assert.throws(
      () => loadConfig({
        connections: [{
          id: 'bot',
          mode: 'app',
          owners: ['acme'],
          appId: 1,
          privateKeyRef: 'GITHUB_APP_PRIVATE_KEY',
          note: '-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----',
        }],
      }),
      (error: unknown) => error instanceof GithubAppError && /key or token/.test((error as Error).message),
    )
  })

  it('fails when two connections claim the same owner', () => {
    assert.throws(
      () => loadConfig({
        connections: [
          { id: 'one', mode: 'user', owners: ['acme'], clientId: 'Iv1.one' },
          { id: 'two', mode: 'user', owners: ['acme'], clientId: 'Iv1.two' },
        ],
      }),
      (error: unknown) => error instanceof GithubAppError && /claim the same owner/.test((error as Error).message),
    )
  })
})

/**
 * Activation under DSH's real Cordis and the real services the plugin uses, at
 * the pinned DSH version. Hand-made contexts miss Cordis's rules: reading a
 * service without `inject`, a prompt section without an order, or `apply`
 * returning a value all stop the plugin only in DSH.
 */

import { afterEach, describe, it } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import { Context } from '@deepseek-ai/cordis'
import Authorization from '@deepseek-ai/dsh-authorization'
import ConnectorAccounts from '@deepseek-ai/dsh-client-ui-connector-account'
import { CredentialProvider } from '@deepseek-ai/dsh-credentials'
import * as ShellEnv from '@deepseek-ai/dsh-shell-env'
import SystemPrompt, { renderPrompt } from '@deepseek-ai/dsh-system-prompt'
import * as pluginModule from '../../src/index.ts'
import { tempDir } from '../helpers.ts'

const ACCOUNT = '@jolearningusa/dsh-github-app#agent-os'
const GRANT = 'github-app/agent-os'

class MemoryCredentials extends CredentialProvider {
  readonly records = new Map<string, any>()
  async resolve() { return undefined }
  async describe() { return { configured: false, writable: true } }
  async set() {}
  async unset() {}
  async readRecord(key: string) { return this.records.get(key) }
  async describeRecord(key: string) { return { configured: this.records.has(key), writable: true } }
  async listRecords() { return [] }
  async modifyRecord(key: string, mutate: (current: unknown) => Promise<unknown>) {
    const next = await mutate(this.records.get(key))
    this.records.set(key, next)
    return next
  }
  async deleteRecord(key: string) { this.records.delete(key) }
}

const roots: Context[] = []
afterEach(async () => {
  for (const root of roots.splice(0)) await root.fiber.dispose()
})

async function host({ optional = true } = {}): Promise<Context> {
  const root = new Context()
  roots.push(root)
  // Stands in for DSH's session store, which only persists prompt admissions.
  await root.plugin((ctx: Context) => {
    ctx.provide('sessionProjections', { register: async () => ({ get: () => undefined }) })
  })
  await root.plugin(MemoryCredentials as any)
  await root.plugin(SystemPrompt as any, {})
  await root.plugin(ShellEnv as any, {})
  if (optional) {
    await root.plugin(Authorization as any)
    await root.plugin(ConnectorAccounts as any)
  }
  return root
}

function config() {
  return {
    socketPath: join(tempDir('gha-dsh-'), 'app.sock'),
    connections: [{ id: 'agent-os', host: 'github.com', mode: 'user', owners: ['*'], clientId: 'Iv23testclient' }],
  }
}

// What DSH's loader does with a plugin module.
const plugin = (pluginModule as any).default ?? pluginModule

async function accountKeys(root: Context): Promise<string[]> {
  const abort = new AbortController()
  const stream = (root.get('connectorAccounts') as any).watch(abort.signal)
  const { value } = await stream.next()
  abort.abort()
  await stream.return()
  return value.accounts.map((account: { key: string }) => account.key)
}

async function prompt(root: Context): Promise<string> {
  return renderPrompt(await (root.get('systemPrompt') as any).assemble())
}

describe('activation in DSH', () => {
  it('starts and registers its socket, prompt, shell variables, account and sign-in flow', async () => {
    const root = await host()
    const options = config()
    await root.plugin(plugin, options)

    assert.ok(existsSync(options.socketPath))
    assert.match(await prompt(root), /GitHub: not connected on github\.com/)
    const keys = (root.get('shellEnv') as any).list().map((item: { key: string }) => item.key)
    assert.ok(keys.includes('DSH_GITHUB_APP_SOCKET') && keys.includes('DSH_GITHUB_APP_GH'))
    assert.deepEqual(await accountKeys(root), [ACCOUNT])
    assert.deepEqual((root.get('authorization') as any).list().map((flow: { key: string }) => flow.key), [GRANT])
  })

  it('withdraws everything when switched off, and starts again when switched back on', async () => {
    const root = await host()
    const options = config()
    const first = root.plugin(plugin, options)
    await first
    await first.dispose()

    assert.equal(existsSync(options.socketPath), false)
    assert.doesNotMatch(await prompt(root), /GitHub:/)
    assert.deepEqual(await accountKeys(root), [])
    assert.deepEqual((root.get('authorization') as any).list(), [])

    await root.plugin(plugin, options)
    assert.ok(existsSync(options.socketPath))
    assert.deepEqual(await accountKeys(root), [ACCOUNT])
  })

  it('starts without the Plugins page and sign-in services', async () => {
    const root = await host({ optional: false })
    const options = config()
    await root.plugin(plugin, options)
    assert.ok(existsSync(options.socketPath))
  })

  it('reads the grant from DSH\'s credential store and updates the prompt after Disconnect', async () => {
    const root = await host()
    const credentials = root.get('credentials') as unknown as MemoryCredentials
    credentials.records.set(GRANT, {
      kind: 'grant',
      payload: { accessToken: 'test-access', login: 'octocat', expiresAt: Date.now() + 3_600_000 },
    })
    await root.plugin(plugin, config())
    assert.match(await prompt(root), /connected as octocat/)

    await (root.get('connectorAccounts') as any).start(ACCOUNT, 'disconnect')
    for (let i = 0; i < 100 && !/GitHub: not connected/.test(await prompt(root)); i += 1) {
      await new Promise((resolve) => setTimeout(resolve, 10))
    }
    assert.match(await prompt(root), /GitHub: not connected/)
    assert.equal(credentials.records.has(GRANT), false)
    // One section, replaced in place rather than stacked.
    assert.equal((await prompt(root)).split('GitHub: ').length, 2)
  })
})

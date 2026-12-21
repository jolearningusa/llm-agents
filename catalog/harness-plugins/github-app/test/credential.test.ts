import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { chmodSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, it } from 'node:test'
import { createRuntime } from '../src/index.ts'
import { MemoryCredentialStore } from '../src/grants.ts'
import { tempDir } from './helpers.ts'

function run(command: string, args: string[], options: { env?: NodeJS.ProcessEnv; input?: string; cwd?: string }): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((resolve) => {
    const child = spawn(command, args, {
      env: options.env,
      cwd: options.cwd,
      stdio: ['pipe', 'pipe', 'pipe'],
    })
    let stdout = ''
    let stderr = ''
    child.stdout.on('data', (chunk) => { stdout += String(chunk) })
    child.stderr.on('data', (chunk) => { stderr += String(chunk) })
    child.on('exit', (code) => resolve({ code: code ?? 1, stdout, stderr }))
    if (options.input !== undefined) child.stdin.end(options.input)
    else child.stdin.end()
  })
}

describe('credential helper and gh wrapper', () => {
  it('fails closed when not connected and prints credentials after a grant exists', async () => {
    const dir = tempDir('gha-cred-')
    const socketPath = join(dir, 'github-app.sock')
    const credentials = new MemoryCredentialStore()
    const runtime = createRuntime({
      socketPath,
      connections: [{ id: 'agent-os', mode: 'user', owners: ['*'], clientId: 'Iv1.test' }],
    }, { credentials })
    await runtime.start()
    const helper = join(process.cwd(), 'bin', 'dsh-github-app')
    const env = { ...process.env, DSH_GITHUB_APP_SOCKET: socketPath }
    try {
      const denied = await run(process.execPath, [helper, 'credential', 'get'], {
        env,
        input: 'protocol=https\nhost=github.com\npath=acme/widgets.git\n\n',
      })
      assert.notEqual(denied.code, 0)
      assert.equal(denied.stdout.includes('password='), false)
      assert.match(denied.stderr, /Connect/)

      await credentials.writeGrant('agent-os', {
        accessToken: 'user-access',
        expiresAt: Date.now() + 3600_000,
        login: 'octocat',
        tokenType: 'bearer',
      })
      const ok = await run(process.execPath, [helper, 'credential', 'get'], {
        env,
        input: 'protocol=https\nhost=github.com\npath=acme/widgets.git\n\n',
      })
      assert.equal(ok.code, 0)
      assert.match(ok.stdout, /username=x-access-token/)
      assert.match(ok.stdout, /password=user-access/)

      const store = await run(process.execPath, [helper, 'credential', 'store'], { env, input: '' })
      assert.equal(store.code, 0)
    } finally {
      await runtime.stop()
    }
  })

  it('runs the real gh with GH_TOKEN only in the child and fails closed before Connect', async () => {
    const dir = tempDir('gha-gh-')
    const socketPath = join(dir, 'github-app.sock')
    const fakeGh = join(dir, 'real-gh')
    writeFileSync(fakeGh, '#!/usr/bin/env node\nprocess.stdout.write(JSON.stringify({ token: process.env.GH_TOKEN ?? null, args: process.argv.slice(2) }))\n')
    chmodSync(fakeGh, 0o755)
    const credentials = new MemoryCredentialStore()
    const runtime = createRuntime({
      socketPath,
      connections: [{ id: 'agent-os', mode: 'user', owners: ['*'], clientId: 'Iv1.test' }],
    }, { credentials })
    await runtime.start()
    const wrapper = join(process.cwd(), 'bin', 'gh')
    const env = {
      ...process.env,
      DSH_GITHUB_APP_SOCKET: socketPath,
      DSH_GITHUB_APP_REAL_GH: fakeGh,
      GH_TOKEN: undefined,
    }
    try {
      const denied = await run(process.execPath, [wrapper, 'pr', 'create', '--repo', 'acme/widgets'], { env })
      assert.notEqual(denied.code, 0)
      assert.match(denied.stderr, /not connected|Connect/)

      await credentials.writeGrant('agent-os', {
        accessToken: 'user-access',
        expiresAt: Date.now() + 3600_000,
        login: 'octocat',
        tokenType: 'bearer',
      })
      const ok = await run(process.execPath, [wrapper, 'pr', 'create', '--repo', 'acme/widgets'], { env })
      assert.equal(ok.code, 0)
      const parsed = JSON.parse(ok.stdout) as { token: string; args: string[] }
      assert.equal(parsed.token, 'user-access')
      assert.deepEqual(parsed.args, ['pr', 'create', '--repo', 'acme/widgets'])
    } finally {
      await runtime.stop()
    }
  })
})

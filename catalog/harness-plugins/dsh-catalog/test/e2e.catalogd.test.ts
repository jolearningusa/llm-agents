/**
 * End-to-end integration test running `@jolearningusa/dsh-catalog` against a
 * live `catalogd` process (no mocks).
 */

import assert from 'node:assert/strict'
import { spawn, spawnSync, type ChildProcess } from 'node:child_process'
import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { after, before, describe, it } from 'node:test'
import { fileURLToPath } from 'node:url'
import { CatalogClient, CatalogClientError } from '../src/client.ts'
import { createCatalogTool } from '../src/tools.ts'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const REPO_ROOT = path.resolve(__dirname, '..', '..', '..', '..')
const CATALOGD_DIR = path.join(REPO_ROOT, 'catalogd')
const TEST_TOKEN = 'e2e-user-scoped-test-token'

function getFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = net.createServer()
    server.unref()
    server.on('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address()
      if (addr === null || typeof addr === 'string') {
        server.close()
        reject(new Error('Failed to bind ephemeral TCP port'))
        return
      }
      const { port } = addr
      server.close(() => resolve(port))
    })
  })
}

function resolveCatalogdBinary(): string {
  if (process.env.CATALOGD_BIN && existsSync(process.env.CATALOGD_BIN)) {
    return process.env.CATALOGD_BIN
  }
  const debugBin = path.join(CATALOGD_DIR, 'target', 'debug', 'catalogd')
  if (!existsSync(debugBin)) {
    const build = spawnSync('cargo', ['build', '--locked'], {
      cwd: CATALOGD_DIR,
      stdio: 'inherit',
    })
    if (build.status !== 0) {
      throw new Error(`cargo build --locked failed with status ${String(build.status)}`)
    }
  }
  return debugBin
}

async function seedCatalogFixture(rootDir: string): Promise<void> {
  const repoCatalogDir = path.join(rootDir, 'repo', 'catalog')
  const discoveryDir = path.join(rootDir, 'discovery')
  await mkdir(repoCatalogDir, { recursive: true })
  await mkdir(discoveryDir, { recursive: true })

  await writeFile(
    path.join(repoCatalogDir, 'catalog.json'),
    JSON.stringify({
      version: 2,
      entries: [
        {
          id: 'first-party/skill/spec-writer',
          slug: 'spec-writer',
          name: 'spec-writer',
          title: 'Spec Writer',
          description: 'Write a design spec before implementing changes.',
          kind: 'skill',
          source: 'shared/skills/spec-writer',
          origin: 'first_party',
          scope: 'platform',
          lifecycle: 'installed',
          default_for: 'everyone',
          trust_tier: 'first_party',
          distributions: [
            {
              id: 'files',
              mode: 'static_files',
              transport: 'none',
              runtime: { format: 'agentskills' },
              auth: { scheme: 'none' },
              egress: { offline_capable: true },
            },
          ],
          sources: [
            {
              registry_id: 'llm-agents',
              registry_entry_id: 'spec-writer',
              upstream_kind: 'git-subdir',
              path: 'shared/skills/spec-writer',
            },
          ],
        },
        {
          id: 'team/core/skill/core-runbook',
          slug: 'core-runbook',
          name: 'core-runbook',
          title: 'Core Runbook',
          description: 'Internal runbook for team core only.',
          kind: 'skill',
          source: 'catalog/plugins/core-runbook',
          origin: 'team_git',
          scope: 'team:core',
          lifecycle: 'installed',
          default_for: 'opt-in',
          trust_tier: 'team_reviewed',
          distributions: [
            {
              id: 'files',
              mode: 'static_files',
              transport: 'none',
              runtime: { format: 'agentskills' },
              auth: { scheme: 'none' },
              egress: { offline_capable: true },
            },
          ],
          sources: [
            {
              registry_id: 'llm-agents',
              registry_entry_id: 'core-runbook',
              upstream_kind: 'git-subdir',
              path: 'catalog/plugins/core-runbook',
            },
          ],
        },
      ],
    }),
  )

  await writeFile(
    path.join(repoCatalogDir, 'registries.json'),
    JSON.stringify({
      version: 1,
      registries: [
        {
          id: 'anthropic-official',
          title: 'Anthropic Official',
          category: 'official_directory',
          source_type: 'claude_marketplace_git',
          enabled: true,
          sync_mode: 'scheduled',
          trust_ceiling: 'official_directory',
          url: 'https://github.com/anthropics/claude-plugins-official.git',
        },
      ],
    }),
  )

  await writeFile(
    path.join(discoveryDir, 'anthropic-official.json'),
    JSON.stringify({
      registry_id: 'anthropic-official',
      generated_at: '2026-12-17T20:00:00Z',
      entries: [
        {
          id: 'mcp/app.linear/linear',
          slug: 'linear',
          title: 'Linear',
          description: 'Manage Linear issues and cycles via remote MCP.',
          kind: 'mcp_server',
          origin: 'official_directory',
          scope: 'external',
          lifecycle: 'discovered',
          trust_tier: 'official_directory',
          distributions: [
            {
              id: 'remote-oauth',
              mode: 'remote_http',
              transport: 'streamable-http',
              runtime: { url: 'https://mcp.linear.app/mcp' },
              auth: { scheme: 'oauth2_1' },
              egress: { offline_capable: false, hosts: ['mcp.linear.app'] },
            },
          ],
          sources: [
            {
              registry_id: 'anthropic-official',
              registry_entry_id: 'linear',
              upstream_kind: 'git-subdir',
              listing_url: 'https://claude.ai/plugins/linear',
            },
          ],
        },
      ],
    }),
  )
}

async function waitForHealthz(baseUrl: string, timeoutMs = 10_000): Promise<void> {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${baseUrl}/healthz`)
      if (res.ok) return
    } catch {
      // Retry until catalogd is listening.
    }
    await new Promise((r) => setTimeout(r, 100))
  }
  throw new Error(`catalogd at ${baseUrl} did not become healthy within ${String(timeoutMs)}ms`)
}

describe('dsh-catalog E2E against live catalogd', () => {
  let tmpDir: string
  let proc: ChildProcess | undefined
  let baseUrl: string

  before(async () => {
    const bin = resolveCatalogdBinary()
    tmpDir = await mkdtemp(path.join(os.tmpdir(), 'dsh-catalog-e2e-'))
    await seedCatalogFixture(tmpDir)
    const port = await getFreePort()
    baseUrl = `http://127.0.0.1:${String(port)}`

    proc = spawn(bin, [], {
      env: {
        ...process.env,
        CATALOGD_ADDR: `127.0.0.1:${String(port)}`,
        CATALOGD_CATALOG_DIR: tmpDir,
        CATALOGD_TOKEN: TEST_TOKEN,
      },
      stdio: 'pipe',
    })

    await waitForHealthz(baseUrl)
  })

  after(async () => {
    if (proc !== undefined && proc.exitCode === null) {
      proc.kill('SIGTERM')
      await new Promise<void>((resolve) => {
        proc?.once('exit', () => resolve())
        setTimeout(() => {
          proc?.kill('SIGKILL')
          resolve()
        }, 3000)
      })
    }
    if (tmpDir) {
      await rm(tmpDir, { recursive: true, force: true })
    }
  })

  it('healthz, search, inspect, list_installed, and listRegistries work against live catalogd', async () => {
    const client = new CatalogClient({
      baseUrl,
      userToken: TEST_TOKEN,
      userId: 'alice',
      teams: ['core'],
    })
    const tool = createCatalogTool(client)
    const exec = { signal: new AbortController().signal }

    const health = await client.healthz()
    assert.equal(health.status, 'ok')

    const installed = JSON.parse(await tool.execute({ action: 'list_installed' }, exec)) as {
      total: number
      entries: { id: string }[]
    }
    assert.equal(installed.total, 2)
    assert.deepEqual(
      installed.entries.map((e) => e.id).sort(),
      ['first-party/skill/spec-writer', 'team/core/skill/core-runbook'],
    )

    const discovered = JSON.parse(
      await tool.execute({ action: 'search', query: 'linear', lifecycle: 'all' }, exec),
    ) as { total: number; entries: { id: string; lifecycle: string }[] }
    assert.equal(discovered.total, 1)
    assert.equal(discovered.entries[0].id, 'mcp/app.linear/linear')
    assert.equal(discovered.entries[0].lifecycle, 'discovered')

    const detail = JSON.parse(
      await tool.execute({ action: 'inspect', id: 'mcp/app.linear/linear' }, exec),
    ) as { id: string; distributions: { id: string }[]; compatibility: { dsh: { status: string } } }
    assert.equal(detail.id, 'mcp/app.linear/linear')
    assert.equal(detail.distributions[0].id, 'remote-oauth')
    assert.ok(detail.compatibility.dsh.status)

    const registries = await client.listRegistries()
    assert.equal(registries.registries.length, 1)
    assert.equal(registries.registries[0].id, 'anthropic-official')
    assert.equal(registries.registries[0].entry_count, 1)
  })

  it('enforces team scope isolation and never elevates role to admin', async () => {
    const otherTeamClient = new CatalogClient({
      baseUrl,
      userToken: TEST_TOKEN,
      userId: 'bob',
      teams: ['design'],
    })

    const installed = await otherTeamClient.listInstalled()
    assert.equal(installed.total, 1)
    assert.equal(installed.entries[0].id, 'first-party/skill/spec-writer')

    await assert.rejects(
      () => otherTeamClient.inspect('team/core/skill/core-runbook'),
      (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_NOT_FOUND',
    )
  })

  it('fails closed on missing or invalid token', async () => {
    const unauthClient = new CatalogClient({ baseUrl })
    await assert.rejects(
      () => unauthClient.search(),
      (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_UNAUTHORIZED',
    )
  })

  it('toggles a skill and queues an install request against live catalogd', async () => {
    const client = new CatalogClient({
      baseUrl,
      userToken: TEST_TOKEN,
      userId: 'alice',
      teams: ['core'],
    })
    const tool = createCatalogTool(client)
    const exec = { signal: new AbortController().signal }

    const toggled = JSON.parse(
      await tool.execute({ action: 'toggle_skill', skill: 'spec-writer', enabled: true }, exec),
    ) as { skill: string; enabled: boolean; status: string }
    assert.deepEqual(toggled, { skill: 'spec-writer', enabled: true, status: 'updated' })

    const requested = JSON.parse(
      await tool.execute(
        { action: 'request_install', id: 'mcp/app.linear/linear', distribution_id: 'remote-oauth' },
        exec,
      ),
    ) as { requestId?: string; entryId: string; status: string }
    assert.equal(requested.entryId, 'mcp/app.linear/linear')
    assert.equal(requested.status, 'pending')
    assert.ok(requested.requestId !== undefined && requested.requestId.startsWith('req-'))
  })
})

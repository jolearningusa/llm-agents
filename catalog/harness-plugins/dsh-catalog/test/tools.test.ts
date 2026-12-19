import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { CatalogClientError } from '../src/client.ts'
import CatalogClientService from '../src/index.ts'
import { apply as applyTools, createCatalogTool, type CatalogToolArgs } from '../src/tools.ts'
import type { CatalogEntry, CatalogService, CordisContext, ToolDefinition } from '../src/types.ts'

const SAMPLE_ENTRY: CatalogEntry = {
  id: 'first-party/skill/spec-writer',
  slug: 'spec-writer',
  title: 'Spec Writer',
  description: 'A'.repeat(350),
  kind: 'skill',
  origin: 'first_party',
  scope: 'platform',
  lifecycle: 'installed',
  trust_tier: 'first_party',
  distributions: [{ id: 'files', mode: 'static_files', transport: 'none' }],
  sources: [{ registry_id: 'llm-agents', path: 'shared/skills/spec-writer' }],
  compatibility: { dsh: { status: 'native', distribution_id: 'files' } },
}

function createStubService(): CatalogService & { calls: string[] } {
  const calls: string[] = []
  return {
    calls,
    async healthz() {
      calls.push('healthz')
      return { status: 'ok' }
    },
    async search(query) {
      calls.push(`search:${JSON.stringify(query ?? {})}`)
      return { total: 1, offset: query?.offset ?? 0, limit: query?.limit ?? 25, entries: [SAMPLE_ENTRY] }
    },
    async inspect(id) {
      calls.push(`inspect:${id}`)
      return SAMPLE_ENTRY
    },
    async listInstalled(query) {
      calls.push(`listInstalled:${JSON.stringify(query ?? {})}`)
      return { total: 1, offset: query?.offset ?? 0, limit: query?.limit ?? 25, entries: [SAMPLE_ENTRY] }
    },
    async listRegistries() {
      calls.push('listRegistries')
      return { registries: [] }
    },
    async toggleSkill(input) {
      calls.push(`toggleSkill:${input.skill}:${String(input.enabled)}`)
      return { skill: input.skill, enabled: input.enabled, status: 'updated' }
    },
    async requestInstall(input) {
      calls.push(`requestInstall:${input.entryId}`)
      return { requestId: 'req-1', entryId: input.entryId, status: 'pending' }
    },
  }
}

describe('catalog Cordis plugin and agent tool', () => {
  it('provides CatalogClientService on ctx and registers the catalog tool via apply()', () => {
    let registered: ToolDefinition<unknown> | undefined
    const cleanups: (() => void | Promise<void>)[] = []
    const provided: { name: string; value: unknown }[] = []
    const ctx: CordisContext = {
      tools: {
        register(tool) {
          registered = tool as ToolDefinition<unknown>
        },
      },
      inject(deps, cb) {
        assert.deepEqual(deps, ['catalogClient'])
        cb(ctx)
      },
      provide(name, value) {
        provided.push({ name, value })
        if (name === 'catalogClient') {
          ctx.catalogClient = value as CatalogService
        }
        return () => {
          if (name === 'catalogClient' && ctx.catalogClient === value) {
            delete ctx.catalogClient
          }
        }
      },
      effect(cb) {
        const dispose = cb()
        if (typeof dispose === 'function') cleanups.push(dispose)
      },
    }

    const service = new CatalogClientService(ctx, { baseUrl: 'http://catalogd:8075' })
    assert.deepEqual(
      provided.map((entry) => entry.name),
      ['catalogClient'],
    )
    assert.equal(provided[0]?.value, service)
    assert.equal(ctx.catalogClient, service)

    applyTools(ctx)
    assert.equal(registered?.name, 'catalog')

    for (const fn of cleanups) fn()
    assert.equal(ctx.catalogClient, undefined)
  })

  it('refuses to mount catalogClient by assignment when provide is missing', () => {
    const ctx: CordisContext = {
      inject() {},
    }
    assert.throws(
      () => new CatalogClientService(ctx, { baseUrl: 'http://catalogd:8075' }),
      /ctx\.provide/,
    )
    assert.equal(ctx.catalogClient, undefined)
  })

  it('executes all five actions and truncates long third-party descriptions', async () => {
    const stub = createStubService()
    const tool = createCatalogTool(stub)
    const exec = { signal: new AbortController().signal }

    const searchOut = JSON.parse(await tool.execute({ action: 'search', query: 'spec' }, exec)) as {
      entries: { description: string }[]
    }
    assert.equal(searchOut.entries[0].description.length, 301)
    assert.ok(searchOut.entries[0].description.endsWith('…'))

    const inspectOut = JSON.parse(
      await tool.execute({ action: 'inspect', id: 'first-party/skill/spec-writer' }, exec),
    ) as { id: string; description: string }
    assert.equal(inspectOut.id, 'first-party/skill/spec-writer')
    assert.equal(inspectOut.description.length, 301)

    const installedOut = JSON.parse(await tool.execute({ action: 'list_installed', kind: 'skill' }, exec)) as {
      total: number
    }
    assert.equal(installedOut.total, 1)

    const toggleOut = JSON.parse(
      await tool.execute({ action: 'toggle_skill', skill: 'spec-writer', enabled: true }, exec),
    ) as { status: string }
    assert.equal(toggleOut.status, 'updated')

    const reqOut = JSON.parse(
      await tool.execute(
        { action: 'request_install', id: 'mcp/app.linear/linear', distribution_id: 'remote-oauth' },
        exec,
      ),
    ) as { requestId: string }
    assert.equal(reqOut.requestId, 'req-1')

    assert.equal(tool.presentCall?.({ action: 'search' }).kind, 'read')
    assert.equal(tool.presentCall?.({ action: 'toggle_skill', skill: 'spec-writer', enabled: true }).kind, 'write')
    assert.equal(tool.presentCall?.({ action: 'request_install', id: 'mcp/app.linear/linear' }).kind, 'write')
  })

  it('rejects missing required fields and invalid pagination', async () => {
    const tool = createCatalogTool(createStubService())
    const exec = { signal: new AbortController().signal }

    const invalidCases: CatalogToolArgs[] = [
      { action: 'inspect' },
      { action: 'request_install' },
      { action: 'toggle_skill', skill: 'spec-writer' },
      { action: 'search', offset: -1 },
      { action: 'search', limit: 101 },
      { action: 'unknown' as CatalogToolArgs['action'] },
    ]

    for (const args of invalidCases) {
      await assert.rejects(
        () => tool.execute(args, exec),
        (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_INVALID_ARGS',
      )
    }
  })
})

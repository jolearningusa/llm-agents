import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { CatalogClient, CatalogClientError, validateEntryId, validateSkillName } from '../src/client.ts'

interface RecordedRequest {
  url: string
  method: string
  headers: Record<string, string>
  body?: string
}

function createMockFetch(
  handler: (req: RecordedRequest) => { status: number; body?: unknown; headers?: Record<string, string> },
): { fetch: typeof fetch; requests: RecordedRequest[] } {
  const requests: RecordedRequest[] = []
  const mockFetch = (async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const url = typeof input === 'string' ? input : input instanceof URL ? input.toString() : input.url
    const method = init?.method ?? 'GET'
    const headers: Record<string, string> = {}
    if (init?.headers !== undefined) {
      for (const [k, v] of Object.entries(init.headers as Record<string, string>)) {
        headers[k.toLowerCase()] = v
      }
    }
    const body = typeof init?.body === 'string' ? init.body : undefined
    const recorded: RecordedRequest = { url, method, headers, ...(body !== undefined ? { body } : {}) }
    requests.push(recorded)
    const res = handler(recorded)
    const resHeaders = new Headers(res.headers ?? {})
    if (res.body !== undefined && !resHeaders.has('content-type')) {
      resHeaders.set('content-type', 'application/json')
    }
    return new Response(res.body !== undefined ? JSON.stringify(res.body) : null, {
      status: res.status,
      headers: resHeaders,
    })
  }) as typeof fetch
  return { fetch: mockFetch, requests }
}

describe('CatalogClient validation and security invariants', () => {
  it('rejects non-http(s) base URLs', () => {
    assert.throws(
      () => new CatalogClient({ baseUrl: 'file:///etc/passwd' }),
      (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_INVALID_ARGS',
    )
    assert.throws(
      () => new CatalogClient({ baseUrl: 'not a url' }),
      (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_INVALID_ARGS',
    )
  })

  it('rejects path-traversal and malformed entry IDs', () => {
    assert.equal(validateEntryId('first-party/skill/spec-writer'), 'first-party/skill/spec-writer')
    for (const bad of ['', '/leading', 'trailing/', 'a/../b', 'a/./b', 'a//b', 'a?x=1', 'a#frag', 'a\nb']) {
      assert.throws(
        () => validateEntryId(bad),
        (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_INVALID_ARGS',
        `expected rejection for ${JSON.stringify(bad)}`,
      )
    }
  })

  it('enforces kebab-case skill names', () => {
    assert.equal(validateSkillName('spec-writer'), 'spec-writer')
    for (const bad of ['', 'SpecWriter', 'spec_writer', '../escape', '-leading', 'trailing-']) {
      assert.throws(
        () => validateSkillName(bad),
        (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_INVALID_ARGS',
        `expected rejection for ${JSON.stringify(bad)}`,
      )
    }
  })

  it('never reads process.env.CATALOGD_TOKEN and always pins x-agent-os-role to user', async () => {
    const previous = process.env.CATALOGD_TOKEN
    process.env.CATALOGD_TOKEN = 'admin-secret-must-never-be-sent'
    try {
      const { fetch, requests } = createMockFetch(() => ({
        status: 200,
        body: { total: 0, offset: 0, limit: 100, entries: [] },
      }))
      const client = new CatalogClient(
        { baseUrl: 'http://catalogd:8075/', userId: 'alice', teams: ['core', 'ml'] },
        fetch,
      )
      await client.search({ q: 'spec' })
      assert.equal(requests.length, 1)
      assert.equal(requests[0].headers.authorization, undefined)
      assert.equal(requests[0].headers['x-agent-os-role'], 'user')
      assert.equal(requests[0].headers['x-agent-os-user'], 'alice')
      assert.equal(requests[0].headers['x-agent-os-teams'], 'core,ml')
    } finally {
      if (previous === undefined) delete process.env.CATALOGD_TOKEN
      else process.env.CATALOGD_TOKEN = previous
    }
  })
})

describe('CatalogClient user-scoped actions and error mapping', () => {
  it('toggles a skill via POST /people/{id}/enable and /disable', async () => {
    const { fetch, requests } = createMockFetch(() => ({ status: 204 }))
    const client = new CatalogClient(
      { baseUrl: 'http://catalogd:8075', userToken: 'user-tok', userId: 'alice' },
      fetch,
    )

    const enabled = await client.toggleSkill({ skill: 'spec-writer', enabled: true })
    assert.deepEqual(enabled, { skill: 'spec-writer', enabled: true, status: 'updated' })
    assert.equal(requests[0].method, 'POST')
    assert.equal(requests[0].url, 'http://catalogd:8075/people/alice/enable')
    assert.equal(requests[0].headers.authorization, 'Bearer user-tok')
    assert.deepEqual(JSON.parse(requests[0].body ?? '{}'), { name: 'spec-writer' })

    const disabled = await client.toggleSkill({ skill: 'spec-writer', enabled: false })
    assert.deepEqual(disabled, { skill: 'spec-writer', enabled: false, status: 'updated' })
    assert.equal(requests[1].method, 'POST')
    assert.equal(requests[1].url, 'http://catalogd:8075/people/alice/disable')
    assert.deepEqual(JSON.parse(requests[1].body ?? '{}'), { name: 'spec-writer' })
  })

  it('submits an install request via POST /requests', async () => {
    const { fetch, requests } = createMockFetch(() => ({
      status: 201,
      body: { id: 'req-42', status: 'pending' },
    }))
    const client = new CatalogClient({ baseUrl: 'http://catalogd:8075', userToken: 'user-tok' }, fetch)

    const res = await client.requestInstall({
      entryId: 'mcp/app.linear/linear',
      distributionId: 'remote-oauth',
      reason: 'Need Linear triage in DSH',
    })
    assert.deepEqual(res, {
      requestId: 'req-42',
      entryId: 'mcp/app.linear/linear',
      status: 'pending',
    })
    assert.equal(requests[0].method, 'POST')
    assert.equal(requests[0].url, 'http://catalogd:8075/requests')
    assert.deepEqual(JSON.parse(requests[0].body ?? '{}'), {
      entry_id: 'mcp/app.linear/linear',
      distribution_id: 'remote-oauth',
      reason: 'Need Linear triage in DSH',
    })
  })

  it('maps 405/501 on action routes to CATALOG_NOT_IMPLEMENTED and 404 to CATALOG_NOT_FOUND', async () => {
    const { fetch } = createMockFetch(() => ({ status: 501, body: { error: 'not implemented' } }))
    const client = new CatalogClient({ baseUrl: 'http://catalogd:8075', userToken: 'user-tok', userId: 'alice' }, fetch)

    await assert.rejects(
      () => client.toggleSkill({ skill: 'spec-writer', enabled: true }),
      (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_NOT_IMPLEMENTED',
    )
    await assert.rejects(
      () => client.requestInstall({ entryId: 'mcp/app.linear/linear' }),
      (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_NOT_IMPLEMENTED',
    )

    const missing = createMockFetch(() => ({ status: 404, body: { error: 'catalog entry not found' } }))
    const missingClient = new CatalogClient(
      { baseUrl: 'http://catalogd:8075', userToken: 'user-tok', userId: 'alice' },
      missing.fetch,
    )
    await assert.rejects(
      () => missingClient.toggleSkill({ skill: 'spec-writer', enabled: true }),
      (err: unknown) => err instanceof CatalogClientError && err.code === 'CATALOG_NOT_FOUND',
    )
  })

  it('maps HTTP 401, 404, 400, and 503 to typed CatalogClientError codes', async () => {
    for (const [status, code] of [
      [401, 'CATALOG_UNAUTHORIZED'],
      [404, 'CATALOG_NOT_FOUND'],
      [400, 'CATALOG_INVALID_ARGS'],
      [503, 'CATALOG_UNAVAILABLE'],
    ] as const) {
      const { fetch } = createMockFetch(() => ({ status, body: { error: `status-${status}` } }))
      const client = new CatalogClient({ baseUrl: 'http://catalogd:8075', userToken: 'tok' }, fetch)
      await assert.rejects(
        () => client.inspect('first-party/skill/spec-writer'),
        (err: unknown) => err instanceof CatalogClientError && err.code === code && err.status === status,
      )
    }
  })
})

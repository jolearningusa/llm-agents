// Unit and integration tests for catalogd (Slice 1 core).
// Run: node --test catalogd/*.test.mjs
import assert from 'node:assert/strict'
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readlinkSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { after, test } from 'node:test'
import { createCatalogd } from './server.mjs'

const closers = []
after(() => {
  for (const close of closers) close()
})

const ALICE = 'ualice234567a'
const BOB = 'ubob23456723b'

function mkSkill(root, name) {
  const dir = join(root, name)
  mkdirSync(dir, { recursive: true })
  writeFileSync(join(dir, 'SKILL.md'), `---\nname: ${name}\ndescription: test\n---\n\nBody.\n`)
}

async function fixture() {
  const base = mkdtempSync(join(tmpdir(), 'catalogd-test-'))
  const catalogDir = join(base, 'catalog')
  const usersDir = join(base, 'users')
  mkdirSync(join(catalogDir, 'skills'), { recursive: true })
  mkdirSync(join(catalogDir, 'plugins'), { recursive: true })
  mkdirSync(join(catalogDir, 'repo', 'catalog', 'icons'), { recursive: true })
  mkdirSync(join(usersDir, ALICE, 'home'), { recursive: true })
  mkdirSync(join(usersDir, BOB, 'home'), { recursive: true })

  // Platform skills: one default_for=everyone, one opt-in
  mkSkill(join(catalogDir, 'skills'), 'spec-writer')
  mkSkill(join(catalogDir, 'skills'), 'tax-helper')
  writeFileSync(
    join(catalogDir, 'repo', 'catalog', 'catalog.json'),
    JSON.stringify({
      entries: [
        { name: 'tax-helper', kind: 'skill', default_for: 'opt-in', commit: 'aaaa1111' },
        { name: 'spec-writer', kind: 'skill', default_for: 'everyone', commit: 'bbbb2222' },
      ],
    }),
  )

  // Team-scoped skills: team-alpha and team-beta
  mkSkill(join(catalogDir, 'teams', 'alpha', 'plugins', 'alpha-pack', 'active', 'skills'), 'alpha-skill')
  mkSkill(join(catalogDir, 'teams', 'alpha', 'plugins', 'alpha-pack', 'active', 'skills'), 'spec-writer')
  mkSkill(join(catalogDir, 'teams', 'beta', 'plugins', 'beta-pack', 'active', 'skills'), 'beta-secret-skill')

  // Market index and icons
  writeFileSync(
    join(catalogDir, 'repo', 'catalog', 'index.json'),
    JSON.stringify({ version: 1, plugins: [{ name: 'demo-harness' }] }),
  )
  writeFileSync(join(catalogDir, 'repo', 'catalog', 'icons', 'demo.png'), Buffer.from([0x89, 0x50, 0x4e, 0x47]))
  writeFileSync(join(catalogDir, 'repo', 'catalog', 'icons', 'huge.png'), Buffer.alloc(300 * 1024, 1))
  writeFileSync(join(catalogDir, 'repo', 'catalog', 'icons', 'bad.txt'), 'not an icon')

  const logs = []
  const token = 'catalogd-secret-token'
  const app = createCatalogd(
    { catalogDir, usersDir, token, mountRoot: '/opt/agent-os/catalog' },
    (line) => logs.push(line),
  )
  const port = await new Promise((resolve) => {
    app.server.listen(0, '127.0.0.1', () => resolve(app.server.address().port))
  })
  closers.push(() => {
    app.server.close()
    rmSync(base, { recursive: true, force: true })
  })

  const req = (path, { method = 'GET', auth = token, userId, teams, role, body } = {}) =>
    fetch(`http://127.0.0.1:${port}${path}`, {
      method,
      headers: {
        ...(auth ? { authorization: `Bearer ${auth}` } : {}),
        ...(userId ? { 'x-agent-os-user-id': userId } : {}),
        ...(teams ? { 'x-agent-os-teams': teams } : {}),
        ...(role ? { 'x-agent-os-role': role } : {}),
        ...(body !== undefined ? { 'content-type': 'application/json' } : {}),
      },
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    })

  return { base, catalogDir, usersDir, app, logs, token, req }
}

test('health, index.json, and icons work without bearer token and enforce safety limits', async () => {
  const { req, base, catalogDir } = await fixture()

  const health = await req('/health', { auth: '' })
  assert.equal(health.status, 200)
  assert.deepEqual(await health.json(), { ok: true })

  const idx = await req('/index.json', { auth: '' })
  assert.equal(idx.status, 200)
  assert.equal((await idx.json()).version, 1)

  const png = await req('/icons/demo.png', { auth: '' })
  assert.equal(png.status, 200)
  assert.equal(png.headers.get('content-type'), 'image/png')
  assert.equal(png.headers.get('x-content-type-options'), 'nosniff')

  // Reject oversized, unsupported, and path-traversal icons
  assert.equal((await req('/icons/huge.png', { auth: '' })).status, 413)
  assert.equal((await req('/icons/bad.txt', { auth: '' })).status, 400)
  assert.equal((await req('/icons/..%2Findex.json', { auth: '' })).status, 400)

  // Symlink escaping icons dir is rejected
  writeFileSync(join(base, 'outside.png'), 'secret')
  symlinkSync(join(base, 'outside.png'), join(catalogDir, 'repo', 'catalog', 'icons', 'escape.png'))
  assert.equal((await req('/icons/escape.png', { auth: '' })).status, 403)
})

test('authenticated endpoints reject missing or wrong bearer token', async () => {
  const { req } = await fixture()
  assert.equal((await req('/entries', { auth: '' })).status, 401)
  assert.equal((await req('/entries', { auth: 'wrong-token' })).status, 401)
  assert.equal((await req(`/people/${ALICE}/enable`, { method: 'POST', auth: '', body: { name: 'tax-helper' } })).status, 401)
})

test('GET /entries filters to platform + own teams and never leaks other teams', async () => {
  const { req } = await fixture()

  const res = await req('/entries?kind=skill', { userId: ALICE, teams: 'alpha' })
  assert.equal(res.status, 200)
  const { entries } = await res.json()
  const names = entries.map((e) => `${e.scope}:${e.name}`).sort()
  assert.deepEqual(names, [
    'platform:spec-writer',
    'platform:tax-helper',
    'team:alpha:alpha-skill',
    'team:alpha:spec-writer',
  ])
  assert.ok(!entries.some((e) => e.scope === 'team:beta'), 'must not leak other team entries')
})

test('enable/disable updates only the caller .catalog-skills links (AC-2) and enforces self-only authz', async () => {
  const { req, usersDir, logs, token } = await fixture()

  // Alice enables opt-in tax-helper
  const enableRes = await req(`/people/${ALICE}/enable`, {
    method: 'POST',
    userId: ALICE,
    teams: 'alpha',
    body: { name: 'tax-helper' },
  })
  assert.equal(enableRes.status, 204)

  const aliceLinks = join(usersDir, ALICE, 'home', '.catalog-skills')
  const bobLinks = join(usersDir, BOB, 'home', '.catalog-skills')
  assert.equal(readlinkSync(join(aliceLinks, 'tax-helper')), '/opt/agent-os/catalog/skills/tax-helper')
  assert.equal(readlinkSync(join(aliceLinks, 'spec-writer')), '/opt/agent-os/catalog/skills/spec-writer')
  assert.equal(existsSync(join(bobLinks, 'tax-helper')), false, 'Bob must not see Alice enablement')

  // Alice cannot enable/disable on behalf of Bob (self-only)
  assert.equal(
    (await req(`/people/${BOB}/enable`, { method: 'POST', userId: ALICE, body: { name: 'tax-helper' } })).status,
    403,
  )
  // Missing identity header is refused
  assert.equal(
    (await req(`/people/${ALICE}/enable`, { method: 'POST', body: { name: 'tax-helper' } })).status,
    403,
  )
  // Alice cannot enable a skill from team:beta
  assert.equal(
    (await req(`/people/${ALICE}/enable`, { method: 'POST', userId: ALICE, teams: 'alpha', body: { name: 'beta-secret-skill' } })).status,
    404,
  )
  // Invalid user id and invalid skill name are rejected
  assert.equal(
    (await req('/people/not-a-user/enable', { method: 'POST', userId: ALICE, body: { name: 'tax-helper' } })).status,
    400,
  )
  assert.equal(
    (await req(`/people/${ALICE}/enable`, { method: 'POST', userId: ALICE, body: { name: '../etc/passwd' } })).status,
    400,
  )

  // Team skill overrides platform skill of the same name when enabled
  const teamEnable = await req(`/people/${ALICE}/enable`, {
    method: 'POST',
    userId: ALICE,
    teams: 'alpha',
    body: { name: 'spec-writer' },
  })
  assert.equal(teamEnable.status, 204)
  assert.equal(
    readlinkSync(join(aliceLinks, 'spec-writer')),
    '/opt/agent-os/catalog/teams/alpha/plugins/alpha-pack/active/skills/spec-writer',
  )

  // Disable removes the symlink
  const disableRes = await req(`/people/${ALICE}/disable`, {
    method: 'POST',
    userId: ALICE,
    teams: 'alpha',
    body: { name: 'tax-helper' },
  })
  assert.equal(disableRes.status, 204)
  assert.equal(existsSync(join(aliceLinks, 'tax-helper')), false)

  // Content-free logs: bearer token never appears in logs
  assert.ok(logs.every((line) => !line.includes(token)), 'bearer token must never be logged')
})

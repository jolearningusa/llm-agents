// catalogd: internal HTTP API for the Agent OS plugin & skill catalog.
// Spec: agent-os/docs/dsh_specs/dsh-workspaces-specialists.md (W2).
//
// Zero runtime dependencies (Node stdlib only).
// - Unauthenticated read-only routes (for people's DSH containers):
//     GET /health
//     GET /index.json
//     GET /icons/<name>
// - Authenticated routes (internal network, bearer CATALOGD_TOKEN from access-gate):
//     GET  /entries?kind=&scope=
//     POST /people/{id}/enable   { name }
//     POST /people/{id}/disable  { name }
import http from 'node:http'
import { callerFromHeaders, hasBearer, readBody, sendJson, USER_ID_RE } from './auth.mjs'
import { CatalogStore } from './store.mjs'

const env = (name, fallback) => {
  const value = process.env[name] ?? fallback
  if (value === undefined || value === '') throw new Error(`catalogd: ${name} is required`)
  return value
}

export function config() {
  return {
    port: Number(env('CATALOGD_PORT', '8075')),
    token: env('CATALOGD_TOKEN'),
    catalogDir: env('PLATFORM_CATALOG_DIR'),
    usersDir: env('PLATFORM_USERS_DIR'),
    mountRoot: env('CATALOG_MOUNT_ROOT', '/opt/agent-os/catalog'),
  }
}

export function createCatalogd(cfg, log = console.log) {
  const store = new CatalogStore({
    catalogDir: cfg.catalogDir,
    usersDir: cfg.usersDir,
    mountRoot: cfg.mountRoot,
  })

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://catalogd')
    try {
      // Unauthenticated read-only endpoints (health + DSH Discover market index & icons).
      if (req.method === 'GET' && url.pathname === '/health') {
        return sendJson(res, 200, { ok: true })
      }
      if (req.method === 'GET' && url.pathname === '/index.json') {
        const index = store.readMarketIndex()
        return index ? sendJson(res, 200, index) : sendJson(res, 404, { error: 'not_found' })
      }
      const iconMatch = url.pathname.match(/^\/icons\/([^/]+)$/)
      if (req.method === 'GET' && iconMatch) {
        const icon = store.readIcon(decodeURIComponent(iconMatch[1]))
        if (icon.error) return sendJson(res, icon.status, { error: icon.error })
        res.writeHead(200, {
          'content-type': icon.contentType,
          'x-content-type-options': 'nosniff',
          'cache-control': 'public, max-age=300',
        })
        res.end(icon.data)
        return
      }

      // All remaining endpoints require the internal bearer token from the gate.
      if (!hasBearer(req, cfg.token)) {
        return sendJson(res, 401, { error: 'unauthorized' })
      }

      const caller = callerFromHeaders(req)

      if (req.method === 'GET' && url.pathname === '/entries') {
        const kind = url.searchParams.get('kind') ?? ''
        const scope = url.searchParams.get('scope') ?? ''
        const entries = store.listEntries({
          userId: caller.userId,
          callerTeams: caller.teams,
          kind,
          scope,
        })
        return sendJson(res, 200, { entries })
      }

      const personMatch = url.pathname.match(/^\/people\/([^/]+)\/(enable|disable)$/)
      if (req.method === 'POST' && personMatch) {
        const [, targetId, action] = personMatch
        if (!USER_ID_RE.test(targetId)) {
          return sendJson(res, 400, { error: 'invalid_user_id' })
        }
        // Self-only authorization: identity comes from trusted gate headers, never body.
        if (!caller.userId || caller.userId !== targetId) {
          log(`catalogd: forbidden ${action} target=${targetId} caller=${caller.userId ?? 'none'}`)
          return sendJson(res, 403, { error: 'forbidden' })
        }
        let body
        try {
          body = JSON.parse((await readBody(req)) || '{}')
        } catch (err) {
          return sendJson(res, err.status ?? 400, { error: 'bad_request' })
        }
        const out = store.setEnabled(targetId, caller.teams, body.name, action === 'enable')
        if (out.error) return sendJson(res, out.status, { error: out.error })
        log(`catalogd: ${action} user=${targetId} entry=${body.name}`)
        res.writeHead(204, { 'cache-control': 'no-store' })
        res.end()
        return
      }

      return sendJson(res, 404, { error: 'not_found' })
    } catch (err) {
      log(`catalogd: ${req.method} ${url.pathname} failed: ${err.message}`)
      return sendJson(res, err.status ?? 500, { error: err.status ? err.message : 'internal' })
    }
  })

  return { server, store }
}

if (import.meta.url === `file://${process.argv[1]}`) {
  let cfg
  try {
    cfg = config()
  } catch (err) {
    console.error(err.message)
    process.exit(1)
  }
  const catalogd = createCatalogd(cfg)
  catalogd.server.listen(cfg.port, () => {
    console.log(`catalogd: listening on :${cfg.port}, catalog=${cfg.catalogDir}`)
  })
}

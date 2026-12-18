// Shared auth, identity, and HTTP helpers for catalogd (zero dependencies).
import { timingSafeEqual } from 'node:crypto'

export const USER_ID_RE = /^u[a-z2-7]{12}$/
export const SLUG_RE = /^[a-z0-9]+(-[a-z0-9]+)*$/

/** Compare two strings in constant time without leaking where they differ. */
export function safeEqual(a, b) {
  const x = Buffer.from(String(a ?? ''))
  const y = Buffer.from(String(b ?? ''))
  return x.length === y.length && timingSafeEqual(x, y)
}

/** True when the request carries `Authorization: Bearer <token>`. */
export function hasBearer(req, token) {
  if (!token) return false
  const header = req.headers.authorization ?? ''
  return header.startsWith('Bearer ') && safeEqual(header.slice(7), token)
}

/**
 * Extract authenticated caller identity and roles from trusted gate headers.
 * Identity never comes from the request body.
 */
export function callerFromHeaders(req) {
  const rawUser = String(req.headers['x-agent-os-user-id'] ?? '').trim()
  const userId = USER_ID_RE.test(rawUser) ? rawUser : null
  const rawTeams = String(req.headers['x-agent-os-teams'] ?? '')
  const teams = rawTeams
    .split(',')
    .map((t) => t.trim().toLowerCase())
    .filter((t) => SLUG_RE.test(t))
  const rawRole = String(req.headers['x-agent-os-role'] ?? '').trim().toLowerCase()
  const isAdmin = rawRole === 'admin'
  return { userId, teams: [...new Set(teams)], isAdmin }
}

export function readBody(req, limit = 64 * 1024) {
  return new Promise((resolve, reject) => {
    let size = 0
    const chunks = []
    req.on('data', (chunk) => {
      size += chunk.length
      if (size > limit) {
        reject(Object.assign(new Error('body too large'), { status: 413 }))
        req.destroy()
        return
      }
      chunks.push(chunk)
    })
    req.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')))
    req.on('error', reject)
  })
}

export function sendJson(res, status, body) {
  res.writeHead(status, {
    'content-type': 'application/json',
    'cache-control': 'no-store',
  })
  res.end(body === undefined ? '' : JSON.stringify(body))
}

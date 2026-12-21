import { chmodSync, mkdirSync, unlinkSync } from 'node:fs'
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import { dirname } from 'node:path'
import { GithubAppError, isGithubAppError } from './errors.ts'
import { log } from './log.ts'
import type { TokenService } from './tokens.ts'

function send(res: ServerResponse, status: number, body: unknown): void {
  const json = JSON.stringify(body)
  res.writeHead(status, {
    'content-type': 'application/json',
    'cache-control': 'no-store',
    'content-length': Buffer.byteLength(json),
  })
  res.end(json)
}

async function readBody(req: IncomingMessage, limit = 16 * 1024): Promise<string> {
  const chunks: Buffer[] = []
  let size = 0
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)
    size += buf.length
    if (size > limit) throw new GithubAppError('github-app/upstream', 'request body too large', 413)
    chunks.push(buf)
  }
  return Buffer.concat(chunks).toString('utf8')
}

export function createTokenServer(tokens: TokenService): Server {
  return createServer(async (req, res) => {
    try {
      const url = new URL(req.url ?? '/', 'http://github-app')
      if (req.method === 'GET' && url.pathname === '/v1/status') {
        const connections = await tokens.status()
        send(res, 200, { connections })
        return
      }
      if (req.method === 'POST' && url.pathname === '/v1/token') {
        let parsed: unknown
        try {
          parsed = JSON.parse((await readBody(req)) || '{}')
        } catch {
          send(res, 400, { error: 'github-app/upstream', message: 'invalid JSON' })
          return
        }
        const body = typeof parsed === 'object' && parsed !== null ? parsed as Record<string, unknown> : {}
        if (typeof body.host !== 'string' || body.host.trim() === '') {
          send(res, 404, { error: 'github-app/no-connection', message: 'host is required' })
          return
        }
        const minted = await tokens.mint({
          host: body.host,
          repository: typeof body.repository === 'string' ? body.repository : undefined,
        })
        send(res, 200, minted)
        return
      }
      send(res, 404, { error: 'not_found' })
    } catch (error) {
      if (isGithubAppError(error)) {
        send(res, error.status, error.toJSON())
        return
      }
      log('socket error', { status: 500 })
      send(res, 502, { error: 'github-app/upstream', message: 'token service failed' })
    }
  })
}

export async function listenSocket(server: Server, socketPath: string): Promise<void> {
  mkdirSync(dirname(socketPath), { recursive: true, mode: 0o700 })
  try {
    unlinkSync(socketPath)
  } catch {
    // absent is fine
  }
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject)
    server.listen(socketPath, () => {
      server.off('error', reject)
      resolve()
    })
  })
  chmodSync(socketPath, 0o600)
}

export async function closeSocket(server: Server, socketPath: string): Promise<void> {
  await new Promise<void>((resolve) => {
    server.close(() => resolve())
  })
  try {
    unlinkSync(socketPath)
  } catch {
    // already gone
  }
}

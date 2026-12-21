import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'
import { generateKeyPairSync } from 'node:crypto'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

export function tempDir(prefix: string): string {
  return mkdtempSync(join(tmpdir(), prefix))
}

export function testKeyPair(): { privateKey: string; publicKey: string } {
  return generateKeyPairSync('rsa', {
    modulusLength: 2048,
    publicKeyEncoding: { type: 'spki', format: 'pem' },
    privateKeyEncoding: { type: 'pkcs8', format: 'pem' },
  })
}

export interface StubRoute {
  method?: string
  path: string | RegExp
  handler: (req: IncomingMessage, body: string) => { status: number; body: unknown; headers?: Record<string, string> }
}

export async function startStub(routes: StubRoute[]): Promise<{ url: string; close: () => Promise<void>; server: Server }> {
  const server = createServer(async (req: IncomingMessage, res: ServerResponse) => {
    const chunks: Buffer[] = []
    for await (const chunk of req) chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk))
    const body = Buffer.concat(chunks).toString('utf8')
    const path = req.url ?? '/'
    const route = routes.find((candidate) => {
      if (candidate.method && candidate.method !== req.method) return false
      return typeof candidate.path === 'string' ? candidate.path === path.split('?')[0] : candidate.path.test(path)
    })
    if (route === undefined) {
      res.writeHead(404, { 'content-type': 'application/json' })
      res.end(JSON.stringify({ message: 'not found', path }))
      return
    }
    const result = route.handler(req, body)
    res.writeHead(result.status, { 'content-type': 'application/json', ...result.headers })
    res.end(JSON.stringify(result.body))
  })
  const url = await new Promise<string>((resolve) => {
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      if (address === null || typeof address === 'string') throw new Error('no port')
      resolve(`http://127.0.0.1:${address.port}`)
    })
  })
  return {
    url,
    server,
    close: () => new Promise((resolve) => server.close(() => resolve())),
  }
}

export function jsonRequest(url: string, init: RequestInit = {}): Promise<Response> {
  return fetch(url, init)
}

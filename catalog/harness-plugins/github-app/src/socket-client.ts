import { request } from 'node:http'
import { GithubAppError } from './errors.ts'
import type { MintedToken } from './types.ts'

export function socketPathFromEnv(env: NodeJS.ProcessEnv = process.env): string {
  const value = env.DSH_GITHUB_APP_SOCKET
  if (value === undefined || value.trim() === '') {
    throw new GithubAppError(
      'github-app/not-connected',
      'GitHub App socket is not available. Open the Plugins page and click Connect.',
      401,
    )
  }
  return value
}

export async function requestToken(
  socketPath: string,
  host: string,
  repository?: string,
): Promise<MintedToken> {
  const payload = JSON.stringify({ host, repository })
  const { status, body } = await socketRequest(socketPath, 'POST', '/v1/token', payload)
  let parsed: Record<string, unknown> = {}
  try {
    parsed = JSON.parse(body) as Record<string, unknown>
  } catch {
    throw new GithubAppError('github-app/upstream', 'token socket returned invalid JSON', 502)
  }
  if (status !== 200) {
    const code = typeof parsed.error === 'string' ? parsed.error : 'github-app/upstream'
    const message = typeof parsed.message === 'string' ? parsed.message : `token request failed with ${status}`
    throw new GithubAppError(code as GithubAppError['code'], message, status, {
      installUrl: typeof parsed.install_url === 'string' ? parsed.install_url : undefined,
    })
  }
  if (typeof parsed.token !== 'string' || typeof parsed.expires_at !== 'string' || typeof parsed.actor !== 'string') {
    throw new GithubAppError('github-app/upstream', 'token socket response was incomplete', 502)
  }
  return { token: parsed.token, expires_at: parsed.expires_at, actor: parsed.actor }
}

function socketRequest(
  socketPath: string,
  method: string,
  path: string,
  body?: string,
): Promise<{ status: number; body: string }> {
  return new Promise((resolve, reject) => {
    const req = request(
      {
        socketPath,
        path,
        method,
        headers: body === undefined
          ? { accept: 'application/json' }
          : {
              accept: 'application/json',
              'content-type': 'application/json',
              'content-length': Buffer.byteLength(body),
            },
      },
      (res) => {
        const chunks: Buffer[] = []
        res.on('data', (chunk) => chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)))
        res.on('end', () => resolve({ status: res.statusCode ?? 0, body: Buffer.concat(chunks).toString('utf8') }))
      },
    )
    req.on('error', (error) => {
      reject(new GithubAppError(
        'github-app/not-connected',
        `GitHub App socket failed (${error.message}). Open the Plugins page and click Connect.`,
        401,
      ))
    })
    if (body !== undefined) req.write(body)
    req.end()
  })
}

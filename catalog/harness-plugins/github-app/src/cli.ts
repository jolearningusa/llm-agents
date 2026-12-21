import { spawn } from 'node:child_process'
import { accessSync, constants, realpathSync } from 'node:fs'
import { delimiter, join } from 'node:path'
import { detectRepo, parseCredentialInput, repositoryFromCredentialPath } from './repo.ts'
import { requestToken, socketPathFromEnv } from './socket-client.ts'
import { isGithubAppError } from './errors.ts'

function fail(message: string, code = 1): never {
  process.stderr.write(`${message}\n`)
  process.exit(code)
}

async function readStdin(): Promise<string> {
  const chunks: Buffer[] = []
  for await (const chunk of process.stdin) {
    chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk))
  }
  return Buffer.concat(chunks).toString('utf8')
}

export async function runCredential(action: string | undefined): Promise<void> {
  if (action === 'store' || action === 'erase') return
  if (action !== 'get') fail('usage: dsh-github-app credential get|store|erase')
  const input = parseCredentialInput(await readStdin())
  const protocol = input.protocol ?? 'https'
  if (protocol !== 'https' && protocol !== 'http') {
    fail('github-app: only https credentials are supported')
  }
  const host = (input.host ?? '').toLowerCase()
  if (host === '') fail('github-app: credential host is required')
  const repository = repositoryFromCredentialPath(input.path)
  try {
    const minted = await requestToken(socketPathFromEnv(), host, repository)
    process.stdout.write(`username=x-access-token\npassword=${minted.token}\n`)
  } catch (error) {
    const message = isGithubAppError(error) ? error.message : 'github-app: credential helper failed'
    fail(message)
  }
}

function findRealGh(selfPath: string, configured?: string): string {
  if (configured && configured.trim() !== '') return configured
  const selfReal = safeReal(selfPath)
  const pathValue = process.env.PATH ?? ''
  for (const dir of pathValue.split(delimiter)) {
    if (dir === '') continue
    const candidate = join(dir, process.platform === 'win32' ? 'gh.exe' : 'gh')
    try {
      accessSync(candidate, constants.X_OK)
    } catch {
      continue
    }
    if (safeReal(candidate) === selfReal) continue
    return candidate
  }
  fail('gh not found', 127)
}

function safeReal(path: string): string {
  try {
    return realpathSync(path)
  } catch {
    return path
  }
}

export async function runGh(args: readonly string[], selfPath: string): Promise<void> {
  const detected = detectRepo(args)
  try {
    const minted = await requestToken(socketPathFromEnv(), detected.host, detected.repository)
    const realGh = findRealGh(selfPath, process.env.DSH_GITHUB_APP_REAL_GH)
    const child = spawn(realGh, [...args], {
      stdio: 'inherit',
      env: { ...process.env, GH_TOKEN: minted.token },
    })
    const code: number = await new Promise((resolve) => {
      child.on('exit', (exitCode, signal) => {
        if (signal) resolve(1)
        else resolve(exitCode ?? 1)
      })
    })
    process.exit(code)
  } catch (error) {
    const message = isGithubAppError(error) ? error.message : 'github-app: gh wrapper failed'
    fail(message)
  }
}

export async function runCli(argv: readonly string[] = process.argv, selfPath: string = argv[1] ?? ''): Promise<void> {
  const invoked = selfPath.replace(/\\/g, '/')
  const base = invoked.slice(invoked.lastIndexOf('/') + 1)
  if (base === 'gh' || base === 'gh.exe') {
    await runGh(argv.slice(2), selfPath)
    return
  }
  const command = argv[2]
  if (command === 'credential') {
    await runCredential(argv[3])
    return
  }
  if (command === 'gh') {
    await runGh(argv.slice(3), selfPath)
    return
  }
  fail('usage: dsh-github-app credential get|store|erase | dsh-github-app gh <args>')
}

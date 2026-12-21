import { spawnSync } from 'node:child_process'

export interface DetectedRepo {
  readonly host: string
  readonly repository?: string
}

function parseRemote(url: string): DetectedRepo | undefined {
  const https = url.match(/^https?:\/\/([^/]+)\/([^/]+)\/([^/]+?)(?:\.git)?\/?$/i)
  if (https) return { host: https[1]!.toLowerCase(), repository: `${https[2]}/${https[3]}` }
  const ssh = url.match(/^git@([^:]+):([^/]+)\/([^/]+?)(?:\.git)?$/i)
  if (ssh) return { host: ssh[1]!.toLowerCase(), repository: `${ssh[2]}/${ssh[3]}` }
  const sshUrl = url.match(/^ssh:\/\/git@([^/]+)\/([^/]+)\/([^/]+?)(?:\.git)?\/?$/i)
  if (sshUrl) return { host: sshUrl[1]!.toLowerCase(), repository: `${sshUrl[2]}/${sshUrl[3]}` }
  return undefined
}

function fromFlag(args: readonly string[]): string | undefined {
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i]!
    if (arg === '--repo' || arg === '-R') return args[i + 1]
    if (arg.startsWith('--repo=')) return arg.slice('--repo='.length)
    if (arg.startsWith('-R') && arg.length > 2) return arg.slice(2)
  }
  return undefined
}

function fromApiPath(args: readonly string[]): string | undefined {
  for (const arg of args) {
    const match = arg.match(/(?:^|\/)repos\/([^/]+)\/([^/]+)/)
    if (match) return `${match[1]}/${match[2]}`
  }
  return undefined
}

function fromPrUrl(args: readonly string[]): DetectedRepo | undefined {
  for (const arg of args) {
    const match = arg.match(/^https?:\/\/([^/]+)\/([^/]+)\/([^/]+)\/pull\/\d+/i)
    if (match) return { host: match[1]!.toLowerCase(), repository: `${match[2]}/${match[3]}` }
  }
  return undefined
}

function splitOwnerRepo(value: string, defaultHost: string): DetectedRepo {
  const url = parseRemote(value.includes('://') || value.startsWith('git@') ? value : `https://${defaultHost}/${value}`)
  if (url?.repository) return url
  const parts = value.replace(/\.git$/, '').split('/')
  if (parts.length >= 2) return { host: defaultHost, repository: `${parts[parts.length - 2]}/${parts[parts.length - 1]}` }
  return { host: defaultHost }
}

export function detectRepo(
  args: readonly string[],
  env: NodeJS.ProcessEnv = process.env,
  cwd: string = process.cwd(),
): DetectedRepo {
  const defaultHost = (env.GH_HOST && env.GH_HOST.trim() !== '' ? env.GH_HOST : 'github.com').toLowerCase()
  const flag = fromFlag(args)
  if (flag) return splitOwnerRepo(flag, defaultHost)
  if (env.GH_REPO && env.GH_REPO.trim() !== '') return splitOwnerRepo(env.GH_REPO, defaultHost)
  const api = fromApiPath(args)
  if (api) return { host: defaultHost, repository: api }
  const pr = fromPrUrl(args)
  if (pr) return pr
  const remote = spawnSync('git', ['remote', 'get-url', 'origin'], { cwd, encoding: 'utf8' })
  if (remote.status === 0) {
    const parsed = parseRemote(remote.stdout.trim())
    if (parsed) return parsed
  }
  return { host: defaultHost }
}

export function parseCredentialInput(text: string): Record<string, string> {
  const out: Record<string, string> = {}
  for (const line of text.split(/\r?\n/)) {
    if (line.trim() === '') break
    const eq = line.indexOf('=')
    if (eq === -1) continue
    out[line.slice(0, eq)] = line.slice(eq + 1)
  }
  return out
}

export function repositoryFromCredentialPath(pathValue: string | undefined): string | undefined {
  if (pathValue === undefined || pathValue.trim() === '') return undefined
  const parts = pathValue.replace(/\.git$/i, '').replace(/^\/+|\/+$/g, '').split('/').filter(Boolean)
  if (parts.length < 2) return undefined
  return `${parts[0]}/${parts[1]}`
}

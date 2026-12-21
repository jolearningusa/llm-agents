import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { PluginConfig } from './types.ts'

export function packageRoot(): string {
  return join(dirname(fileURLToPath(import.meta.url)), '..')
}

export function helperCommand(nodePath: string = process.execPath, root: string = packageRoot()): string {
  const helper = join(root, 'bin', 'dsh-github-app')
  return `!"${nodePath}" "${helper}" credential`
}

export function ghWrapperPath(root: string = packageRoot()): string {
  return join(root, 'bin', 'gh')
}

function git(args: readonly string[], env: NodeJS.ProcessEnv): { status: number; stdout: string } {
  const result = spawnSync('git', [...args], { encoding: 'utf8', env })
  return { status: result.status ?? 1, stdout: result.stdout ?? '' }
}

export function setupGit(config: PluginConfig, env: NodeJS.ProcessEnv = process.env): void {
  const helper = helperCommand()
  const hosts = [...new Set(config.connections.map((connection) => connection.host))]
  for (const host of hosts) {
    git(['config', '--global', `credential.https://${host}.helper`, helper], env)
    git(['config', '--global', `credential.https://${host}.useHttpPath`, 'true'], env)
  }
  writeGhCommandOverride(env)
}

export function undoGitSetup(config: PluginConfig, env: NodeJS.ProcessEnv = process.env): void {
  const hosts = [...new Set(config.connections.map((connection) => connection.host))]
  for (const host of hosts) {
    git(['config', '--global', '--unset', `credential.https://${host}.helper`], env)
    git(['config', '--global', '--unset', `credential.https://${host}.useHttpPath`], env)
  }
}

export function gitHelperConfigured(config: PluginConfig, env: NodeJS.ProcessEnv = process.env): boolean {
  const helper = helperCommand()
  const hosts = [...new Set(config.connections.map((connection) => connection.host))]
  return hosts.every((host) => {
    const value = git(['config', '--global', '--get', `credential.https://${host}.helper`], env)
    const path = git(['config', '--global', '--get', `credential.https://${host}.useHttpPath`], env)
    return value.status === 0 && value.stdout.trim() === helper && path.stdout.trim() === 'true'
  })
}

export function wrapperOnPath(env: NodeJS.ProcessEnv = process.env, root: string = packageRoot()): boolean {
  const wrapper = ghWrapperPath(root)
  const pathValue = env.PATH ?? ''
  for (const dir of pathValue.split(':')) {
    if (dir === '') continue
    const candidate = join(dir, 'gh')
    if (!existsSync(candidate)) continue
    try {
      const result = spawnSync('realpath', [candidate], { encoding: 'utf8' })
      const resolved = result.status === 0 ? result.stdout.trim() : candidate
      const wrapperReal = spawnSync('realpath', [wrapper], { encoding: 'utf8' })
      const wrapperResolved = wrapperReal.status === 0 ? wrapperReal.stdout.trim() : wrapper
      return resolved === wrapperResolved
    } catch {
      return candidate === wrapper
    }
  }
  return false
}

function writeGhCommandOverride(env: NodeJS.ProcessEnv): void {
  const profileDir = env.DSH_PROFILE_DIR
  if (profileDir === undefined || profileDir.trim() === '') return
  const file = join(profileDir, 'github-app.ghCommand.json')
  mkdirSync(profileDir, { recursive: true })
  writeFileSync(file, `${JSON.stringify({ ghCommand: ghWrapperPath() }, null, 2)}\n`, { mode: 0o600 })
}

export function readGhCommandOverride(env: NodeJS.ProcessEnv = process.env): string | undefined {
  const profileDir = env.DSH_PROFILE_DIR
  if (profileDir === undefined) return undefined
  const file = join(profileDir, 'github-app.ghCommand.json')
  if (!existsSync(file)) return undefined
  try {
    const parsed = JSON.parse(readFileSync(file, 'utf8')) as { ghCommand?: unknown }
    return typeof parsed.ghCommand === 'string' ? parsed.ghCommand : undefined
  } catch {
    return undefined
  }
}

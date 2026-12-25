/**
 * Cordis host plugin for `@jolearningusa/dsh-github-app`.
 *
 * Serves a Unix token socket for git and gh, stores user-mode grants in
 * DSH's credential store, and registers the Plugins page account.
 */

import { grantKey, DshCredentialStore, MemoryCredentialStore } from './grants.ts'
import { loadConfig } from './config.ts'
import { GithubAccountSource, accountCopy, accountKey, presentAccount } from './account.ts'
import { ghWrapperPath } from './git-setup.ts'
import { githubPrompt } from './prompt.ts'
import { closeSocket, createTokenServer, listenSocket } from './socket.ts'
import { TokenService } from './tokens.ts'
import { PACKAGE_NAME, type CordisContext, type PluginConfig } from './types.ts'
import { log } from './log.ts'
import { pollDeviceToken, requestDeviceCode } from './device-flow.ts'

export { loadConfig } from './config.ts'
export { TokenService } from './tokens.ts'
export { GithubAppError } from './errors.ts'
export type * from './types.ts'

export const name = 'github-app'

/**
 * Services this plugin cannot run without. Cordis refuses `ctx.<service>` for
 * anything not declared here; optional services go through `ctx.inject`.
 */
export const inject = ['credentials', 'systemPrompt', 'shellEnv']

export interface GithubAppRuntime {
  readonly config: PluginConfig
  readonly tokens: TokenService
  start(): Promise<void>
  stop(): Promise<void>
}

export function createRuntime(
  rawConfig: unknown = {},
  options: { credentials?: MemoryCredentialStore | DshCredentialStore; fetch?: typeof fetch } = {},
): GithubAppRuntime {
  const config = loadConfig(rawConfig)
  const credentials = options.credentials ?? new MemoryCredentialStore()
  const tokens = new TokenService({ config, credentials, fetch: options.fetch })
  const server = createTokenServer(tokens)
  return {
    config,
    tokens,
    async start() {
      await listenSocket(server, config.socketPath)
      log('socket listening', { connections: config.connections.length })
    },
    async stop() {
      await closeSocket(server, config.socketPath)
    },
  }
}

export async function apply(ctx: CordisContext, rawConfig: unknown = {}): Promise<void> {
  const runtime = createRuntime(rawConfig, { credentials: new DshCredentialStore(ctx.credentials) })
  // Registered before start, so a failure further down also closes the socket.
  ctx.effect(() => () => runtime.stop(), 'github-app: token socket')
  await runtime.start()

  const socketPath = runtime.config.socketPath
  const wrapper = ghWrapperPath()

  ctx.shellEnv.register({
    name: 'github-app',
    variables: {
      DSH_GITHUB_APP_SOCKET: { description: 'Unix socket of the GitHub App token service' },
      DSH_GITHUB_APP_GH: { description: 'Absolute path of the GitHub App gh wrapper' },
    },
    resolve: () => ({
      DSH_GITHUB_APP_SOCKET: socketPath,
      DSH_GITHUB_APP_GH: wrapper,
    }),
  })

  // One section for the plugin's lifetime; DSH reads the text on each assembly.
  let promptText = ''
  const refreshPrompt = async (): Promise<void> => {
    promptText = githubPrompt(runtime.config, await runtime.tokens.status())
  }
  await refreshPrompt()
  ctx.systemPrompt.section({
    name: 'github-app',
    order: ctx.systemPrompt.getSectionOrder('MCP_SERVERS'),
    text: () => promptText,
  })

  ctx.inject(['connectorAccounts'], (scope) => {
    runtime.config.connections.forEach((connection, index) => {
      const source = new GithubAccountSource(runtime.tokens, connection)
      const operations = [
        { kind: 'check' },
        { kind: 'setup-git', notice: { en: 'Git credential helper set up', zh: '已设置 Git 凭据助手' } },
      ]
      if (connection.mode === 'user') {
        operations.push(
          { kind: 'connect', notice: { en: 'GitHub connected', zh: '已连接 GitHub' } },
          { kind: 'disconnect', notice: { en: 'GitHub disconnected', zh: '已断开 GitHub' } },
        )
      }
      scope.effect(() => source.observe(() => {
        void refreshPrompt()
      }), 'github-app: prompt refresh')
      // The registry does not tie an account to this plugin's lifetime itself.
      scope.effect(() => scope.connectorAccounts.register({
        key: accountKey(connection.id),
        ...index === 0 ? { packageName: PACKAGE_NAME } : {},
        source,
        operations,
        copy: accountCopy(connection),
        present: presentAccount,
      }), 'github-app: Plugins page account')
    })
  })

  ctx.inject(['authorization'], (scope) => {
    for (const connection of runtime.config.connections) {
      if (connection.mode !== 'user') continue
      scope.authorization.registerFlow({
        key: grantKey(connection.id),
        label: `GitHub App: ${connection.id}`,
        methods: [{ id: 'device', label: 'Connect with GitHub device login' }],
        async run(session: {
          signal: AbortSignal
          notify(notice: { message: string; url?: string; code?: string }): void
          commit(record: { kind: 'grant'; payload: unknown }): Promise<void>
        }) {
          const device = await requestDeviceCode(fetch, connection)
          session.notify({
            message: `Enter code ${device.userCode} at GitHub`,
            url: device.verificationUri,
            code: device.userCode,
          })
          const grant = await pollDeviceToken(fetch, connection, device, session.signal)
          await session.commit({
            kind: 'grant',
            payload: {
              accessToken: grant.accessToken,
              refreshToken: grant.refreshToken,
              expiresAt: grant.expiresAt,
              refreshExpiresAt: grant.refreshExpiresAt,
              login: grant.login,
              tokenType: grant.tokenType,
            },
          })
        },
      })
    }
  })
}

// DSH's loader takes the default export, so it must carry `inject` too.
export default { name, inject, apply }

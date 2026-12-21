import { wrapperOnPath } from './git-setup.ts'
import type { ConnectionStatus, PluginConfig } from './types.ts'

export function githubPrompt(
  config: PluginConfig,
  statuses: readonly ConnectionStatus[],
  env: NodeJS.ProcessEnv = process.env,
): string {
  const gh = wrapperOnPath(env) ? '`gh`' : '`"$DSH_GITHUB_APP_GH"`'
  const lines: string[] = []
  for (const connection of config.connections) {
    const status = statuses.find((item) => item.id === connection.id)
    const owners = connection.owners.includes('*') ? 'any owner' : connection.owners.join(', ')
    if (status?.state === 'connected' && status.actor) {
      lines.push(
        `GitHub: connected as ${status.actor} for ${owners} on ${connection.host}. Use \`git\` and ${gh} as usual; credentials are supplied automatically for each repository. Do not run \`gh auth login\`, ask for tokens, or write tokens to files. If a push fails with "not installed", tell the user to install the GitHub App on that repository. If GitHub is not connected, tell the user to open the Plugins page and click Connect.`,
      )
    } else if (connection.mode === 'user') {
      lines.push(
        `GitHub: not connected on ${connection.host}. Tell the user to open the Plugins page and click Connect. Do not run \`gh auth login\`, ask for tokens, or write tokens to files.`,
      )
    } else {
      lines.push(
        `GitHub: connection ${connection.id} is not available on ${connection.host}. Do not run \`gh auth login\`, ask for tokens, or write tokens to files.`,
      )
    }
  }
  return lines.join('\n')
}

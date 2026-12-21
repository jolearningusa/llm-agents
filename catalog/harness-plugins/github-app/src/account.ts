import { pollDeviceToken, requestDeviceCode } from './device-flow.ts'
import { GithubAppError, isGithubAppError } from './errors.ts'
import { gitHelperConfigured, setupGit } from './git-setup.ts'
import type { TokenService } from './tokens.ts'
import { PACKAGE_NAME, type ConnectionConfig, type FetchLike } from './types.ts'

export type AccountPhase = 'unchecked' | 'checking' | 'connecting' | 'connected' | 'disconnected' | 'unavailable'
export type OperationKind = 'check' | 'connect' | 'disconnect' | 'setup-git'

export interface AccountView {
  readonly account: {
    readonly phase: AccountPhase
    readonly actor: string | null
    readonly host: string
    readonly mode: ConnectionConfig['mode']
    readonly gitHelper: boolean
    readonly userCode?: string
    readonly verificationUri?: string
    readonly detail?: string
  }
  readonly operation?: {
    readonly id: string
    readonly kind: OperationKind
    readonly phase: string
    readonly cancellable: boolean
    readonly authorizationUrl?: string
  }
  readonly result?: {
    readonly id: string
    readonly kind: OperationKind
    readonly outcome: 'succeeded' | 'cancelled' | 'failed'
    readonly failure?: string
  }
}

function localized(en: string, zh = en): { en: string; zh: string } {
  return { en, zh }
}

function titleCase(id: string): string {
  if (id === 'agent-os') return 'Agent OS'
  return id.split('-').map((part) => part.slice(0, 1).toUpperCase() + part.slice(1)).join(' ')
}

export class GithubAccountSource {
  private readonly tokens: TokenService
  private readonly connection: ConnectionConfig
  private readonly fetchImpl: FetchLike
  private readonly listeners = new Set<() => void>()
  private view: AccountView
  private abort: AbortController | undefined
  private running: Promise<void> | undefined
  private opSeq = 0

  constructor(tokens: TokenService, connection: ConnectionConfig, fetchImpl: FetchLike = fetch) {
    this.tokens = tokens
    this.connection = connection
    this.fetchImpl = fetchImpl
    this.view = {
      account: {
        phase: connection.mode === 'user' ? 'disconnected' : 'unchecked',
        actor: null,
        host: connection.host,
        mode: connection.mode,
        gitHelper: false,
      },
    }
  }

  snapshot(): AccountView {
    return this.view
  }

  observe(listener: () => void): () => void {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  refresh(): void {
    if (this.view.operation !== undefined) return
    void this.start('check')
  }

  async start(kind: OperationKind): Promise<string> {
    if (this.view.operation !== undefined) {
      throw new Error('github-app: an operation is already running')
    }
    const id = `op-${++this.opSeq}`
    this.abort = new AbortController()
    this.setView({
      ...this.view,
      operation: {
        id,
        kind,
        phase: kind === 'connect' ? 'authorizing' : kind,
        cancellable: kind === 'connect' || kind === 'check',
      },
      result: undefined,
    })
    this.running = this.run(id, kind, this.abort.signal)
    return id
  }

  async cancel(id: string): Promise<void> {
    if (this.view.operation?.id !== id) return
    if (!this.view.operation.cancellable) return
    this.abort?.abort()
    await this.running
  }

  private async run(id: string, kind: OperationKind, signal: AbortSignal): Promise<void> {
    try {
      if (kind === 'check') await this.check()
      else if (kind === 'connect') await this.connect(signal)
      else if (kind === 'disconnect') await this.disconnect()
      else if (kind === 'setup-git') await this.setupGit()
      this.finish(id, kind, 'succeeded')
    } catch (error) {
      if (signal.aborted) {
        await this.check().catch(() => undefined)
        this.finish(id, kind, 'cancelled')
        return
      }
      const message = isGithubAppError(error) ? error.message : (error as Error).message
      await this.check().catch(() => undefined)
      this.finish(id, kind, 'failed', message)
    }
  }

  private async check(): Promise<void> {
    this.patchAccount({ phase: 'checking' })
    try {
      const status = await this.tokens.check(this.connection)
      this.patchAccount({
        phase: status.state === 'connected' ? 'connected' : status.state === 'disconnected' ? 'disconnected' : 'unavailable',
        actor: status.actor,
        gitHelper: gitHelperConfigured(this.tokens.config),
        userCode: undefined,
        verificationUri: undefined,
        detail: status.state === 'unavailable' ? 'Misconfigured' : undefined,
      })
    } catch (error) {
      const message = isGithubAppError(error) ? error.message : 'check failed'
      const disconnected = isGithubAppError(error) && error.code === 'github-app/not-connected'
      this.patchAccount({
        phase: disconnected ? 'disconnected' : 'unavailable',
        actor: null,
        gitHelper: gitHelperConfigured(this.tokens.config),
        detail: message,
      })
    }
  }

  private async connect(signal: AbortSignal): Promise<void> {
    if (this.connection.mode !== 'user') {
      throw new GithubAppError('github-app/misconfigured', 'Connect is only used in user mode', 400)
    }
    const device = await requestDeviceCode(this.fetchImpl, this.connection)
    this.setView({
      account: {
        ...this.view.account,
        phase: 'connecting',
        userCode: device.userCode,
        verificationUri: device.verificationUri,
        detail: `Enter code ${device.userCode} at ${device.verificationUri}`,
      },
      operation: this.view.operation === undefined
        ? undefined
        : { ...this.view.operation, authorizationUrl: device.verificationUri, phase: 'authorizing' },
    })
    const grant = await pollDeviceToken(this.fetchImpl, this.connection, device, signal)
    await this.tokens.credentials.writeGrant(this.connection.id, grant)
    this.tokens.clearConnectionCache(this.connection.id)
    await this.check()
  }

  private async disconnect(): Promise<void> {
    await this.tokens.credentials.deleteGrant(this.connection.id)
    this.tokens.clearConnectionCache(this.connection.id)
    await this.check()
  }

  private async setupGit(): Promise<void> {
    setupGit(this.tokens.config)
    await this.check()
  }

  private finish(id: string, kind: OperationKind, outcome: 'succeeded' | 'cancelled' | 'failed', failure?: string): void {
    this.setView({
      account: this.view.account,
      result: { id, kind, outcome, failure },
    })
    this.abort = undefined
    this.running = undefined
  }

  private patchAccount(patch: Partial<AccountView['account']>): void {
    this.setView({
      ...this.view,
      account: { ...this.view.account, ...patch },
    })
  }

  private setView(view: AccountView): void {
    this.view = view
    for (const listener of this.listeners) listener()
  }
}

export function presentAccount(view: AccountView): Record<string, unknown> {
  const { account, operation } = view
  if (operation?.kind === 'check' || account.phase === 'checking') {
    return {
      phase: 'checking',
      status: localized('Checking GitHub App…'),
      buttons: [],
      notes: [],
    }
  }
  if (operation?.kind === 'connect' || account.phase === 'connecting') {
    const code = account.userCode ?? ''
    return {
      phase: 'connecting',
      status: localized(code === '' ? 'Connecting GitHub…' : `Enter code ${code} at GitHub`),
      detail: localized(account.detail ?? 'Open GitHub device login and enter the code.'),
      buttons: [
        { label: localized('Open GitHub'), command: { kind: 'open' }, variant: 'primary' },
        { label: localized('Cancel'), command: { kind: 'cancel' }, variant: 'ghost' },
      ],
      notes: [],
    }
  }
  if (account.phase === 'connected' && account.actor) {
    const helper = account.gitHelper ? 'Git helper set up' : 'Git helper not set up'
    const buttons: Record<string, unknown>[] = [
      { label: localized('Check'), command: { kind: 'start', operation: 'check' } },
      { label: localized('Set up Git'), command: { kind: 'start', operation: 'setup-git' } },
    ]
    if (account.mode === 'user') {
      buttons.push({
        label: localized('Disconnect'),
        command: { kind: 'start', operation: 'disconnect' },
        confirm: {
          title: localized('Disconnect GitHub?'),
          body: localized('Git and gh will fail until you connect again.'),
          label: localized('Disconnect'),
        },
      })
    }
    return {
      phase: 'connected',
      status: localized(`Connected as ${account.actor} via GitHub App on ${account.host} · ${helper}`),
      badge: localized('Connected'),
      buttons,
      notes: [],
    }
  }
  if (account.phase === 'unavailable') {
    return {
      phase: 'unavailable',
      status: localized(`Misconfigured: ${account.detail ?? 'GitHub App unavailable'}`),
      buttons: [{ label: localized('Check'), command: { kind: 'start', operation: 'check' } }],
      notes: [],
    }
  }
  return {
    phase: 'disconnected',
    status: localized('Not connected'),
    badge: localized('Not connected'),
    buttons: [{ label: localized('Connect'), command: { kind: 'start', operation: 'connect' }, variant: 'primary' }],
    connect: { kind: 'start', operation: 'connect' },
    notes: [],
  }
}

export function accountCopy(connection: ConnectionConfig): Record<string, unknown> {
  const title = `GitHub App: ${titleCase(connection.id)}`
  return {
    title: localized(title),
    hint: localized('Connect your GitHub account. Tokens stay in the DSH credential store.'),
    activation: {
      title: localized('Connect GitHub'),
      body: localized('Connect your GitHub account so git and gh can reach your repositories.'),
      connect: localized('Connect'),
    },
  }
}

export function accountKey(connectionId: string): string {
  return `${PACKAGE_NAME}#${connectionId}`
}

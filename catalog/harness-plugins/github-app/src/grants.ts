import type { CredentialStore, UserGrant } from './types.ts'

export function grantKey(connectionId: string): string {
  return `github-app/${connectionId}`
}

export function parseGrant(payload: unknown): UserGrant | undefined {
  if (typeof payload !== 'object' || payload === null) return undefined
  const record = payload as Record<string, unknown>
  if (typeof record.accessToken !== 'string' || record.accessToken === '') return undefined
  if (typeof record.login !== 'string' || record.login === '') return undefined
  if (typeof record.expiresAt !== 'number') return undefined
  return {
    accessToken: record.accessToken,
    refreshToken: typeof record.refreshToken === 'string' ? record.refreshToken : undefined,
    expiresAt: record.expiresAt,
    refreshExpiresAt: typeof record.refreshExpiresAt === 'number' ? record.refreshExpiresAt : undefined,
    login: record.login,
    tokenType: typeof record.tokenType === 'string' ? record.tokenType : 'bearer',
  }
}

export class MemoryCredentialStore implements CredentialStore {
  readonly refs = new Map<string, string>()
  readonly grants = new Map<string, UserGrant>()

  async resolveRef(name: string): Promise<string | undefined> {
    return this.refs.get(name)
  }

  async readGrant(connectionId: string): Promise<UserGrant | undefined> {
    return this.grants.get(connectionId)
  }

  async writeGrant(connectionId: string, grant: UserGrant): Promise<void> {
    this.grants.set(connectionId, grant)
  }

  async deleteGrant(connectionId: string): Promise<void> {
    this.grants.delete(connectionId)
  }
}

interface DshCredentials {
  resolve(ref: unknown): Promise<{ value: string } | undefined>
  readRecord(key: unknown): Promise<{ kind: string; payload?: unknown } | undefined>
  modifyRecord(key: unknown, mutate: (current: unknown) => Promise<unknown>): Promise<unknown>
  deleteRecord(key: unknown): Promise<void>
}

/** Adapt DSH ctx.credentials. Keys are branded strings at runtime. */
export class DshCredentialStore implements CredentialStore {
  private readonly credentials: DshCredentials

  constructor(credentials: DshCredentials) {
    this.credentials = credentials
  }

  async resolveRef(name: string): Promise<string | undefined> {
    const hit = await this.credentials.resolve(name)
    return hit?.value
  }

  async readGrant(connectionId: string): Promise<UserGrant | undefined> {
    const record = await this.credentials.readRecord(grantKey(connectionId))
    if (record === undefined || record.kind !== 'grant') return undefined
    return parseGrant(record.payload)
  }

  async writeGrant(connectionId: string, grant: UserGrant): Promise<void> {
    await this.credentials.modifyRecord(grantKey(connectionId), async () => ({
      kind: 'grant',
      payload: {
        accessToken: grant.accessToken,
        refreshToken: grant.refreshToken,
        expiresAt: grant.expiresAt,
        refreshExpiresAt: grant.refreshExpiresAt,
        login: grant.login,
        tokenType: grant.tokenType,
      },
    }))
  }

  async deleteGrant(connectionId: string): Promise<void> {
    await this.credentials.deleteRecord(grantKey(connectionId))
  }
}

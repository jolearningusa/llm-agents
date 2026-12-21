import type { MintedToken } from './types.ts'

interface CacheEntry {
  readonly token: MintedToken
  readonly refreshAt: number
}

export class TokenCache {
  private readonly entries = new Map<string, CacheEntry>()

  get(key: string, nowMs: number = Date.now()): MintedToken | undefined {
    const entry = this.entries.get(key)
    if (entry === undefined) return undefined
    if (nowMs >= entry.refreshAt) {
      this.entries.delete(key)
      return undefined
    }
    return entry.token
  }

  /** Return a still-unexpired token even if it is inside the safety window. Used when upstream is down. */
  getUnexpired(key: string, nowMs: number = Date.now()): MintedToken | undefined {
    const entry = this.entries.get(key)
    if (entry === undefined) return undefined
    if (nowMs >= Date.parse(entry.token.expires_at)) {
      this.entries.delete(key)
      return undefined
    }
    return entry.token
  }

  set(key: string, token: MintedToken, safetyMs: number, nowMs: number = Date.now()): void {
    const expires = Date.parse(token.expires_at)
    const refreshAt = Number.isFinite(expires) ? expires - safetyMs : nowMs
    this.entries.set(key, { token, refreshAt })
  }

  deletePrefix(prefix: string): void {
    for (const key of this.entries.keys()) {
      if (key.startsWith(prefix)) this.entries.delete(key)
    }
  }

  clear(): void {
    this.entries.clear()
  }
}

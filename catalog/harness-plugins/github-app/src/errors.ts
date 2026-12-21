export type GithubAppErrorCode =
  | 'github-app/no-connection'
  | 'github-app/not-allowed'
  | 'github-app/not-installed'
  | 'github-app/not-connected'
  | 'github-app/upstream'
  | 'github-app/ambiguous-installation'
  | 'github-app/misconfigured'
  | 'github-app/invalid-config'

export class GithubAppError extends Error {
  readonly code: GithubAppErrorCode
  readonly status: number
  readonly installUrl?: string
  readonly resetAt?: string

  constructor(
    code: GithubAppErrorCode,
    message: string,
    status: number,
    extra: { installUrl?: string; resetAt?: string } = {},
  ) {
    super(message)
    this.name = 'GithubAppError'
    this.code = code
    this.status = status
    if (extra.installUrl !== undefined) this.installUrl = extra.installUrl
    if (extra.resetAt !== undefined) this.resetAt = extra.resetAt
  }

  toJSON(): Record<string, string> {
    const body: Record<string, string> = { error: this.code, message: this.message }
    if (this.installUrl !== undefined) body.install_url = this.installUrl
    if (this.resetAt !== undefined) body.reset_at = this.resetAt
    return body
  }
}

export function isGithubAppError(value: unknown): value is GithubAppError {
  return value instanceof GithubAppError
}

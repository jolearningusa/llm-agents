/** Content-free logs: ids, names, status, timings. Never tokens, keys, or file contents. */

export function log(message: string, fields: Record<string, string | number | boolean | undefined> = {}): void {
  const parts = Object.entries(fields)
    .filter(([, value]) => value !== undefined)
    .map(([key, value]) => `${key}=${String(value)}`)
  const line = parts.length === 0 ? `github-app: ${message}` : `github-app: ${message} ${parts.join(' ')}`
  process.stderr.write(`${line}\n`)
}

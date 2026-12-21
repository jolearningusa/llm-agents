import assert from 'node:assert/strict'
import { describe, it } from 'node:test'
import { detectRepo, parseCredentialInput, repositoryFromCredentialPath } from '../src/repo.ts'

describe('repository detection and credential protocol parsing', () => {
  it('reads --repo, GH_REPO, gh api paths, and pull request URLs', () => {
    assert.equal(detectRepo(['pr', 'create', '--repo', 'acme/widgets'], {}).repository, 'acme/widgets')
    assert.equal(detectRepo(['pr', 'list', '-R', 'acme/widgets'], {}).repository, 'acme/widgets')
    assert.equal(detectRepo(['pr', 'list'], { GH_REPO: 'acme/widgets' }).repository, 'acme/widgets')
    assert.equal(detectRepo(['api', 'repos/acme/widgets/pulls'], {}).repository, 'acme/widgets')
    assert.deepEqual(
      detectRepo(['pr', 'view', 'https://github.com/acme/widgets/pull/12'], {}),
      { host: 'github.com', repository: 'acme/widgets' },
    )
  })

  it('parses Git credential helper input and repository path', () => {
    const parsed = parseCredentialInput('protocol=https\nhost=github.com\npath=acme/widgets.git\n\n')
    assert.equal(parsed.protocol, 'https')
    assert.equal(parsed.host, 'github.com')
    assert.equal(repositoryFromCredentialPath(parsed.path), 'acme/widgets')
  })
})

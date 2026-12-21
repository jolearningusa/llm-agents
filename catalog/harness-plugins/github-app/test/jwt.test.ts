import assert from 'node:assert/strict'
import { createVerify } from 'node:crypto'
import { describe, it } from 'node:test'
import { signAppJwt } from '../src/jwt.ts'
import { testKeyPair } from './helpers.ts'

function decode(part: string): Record<string, unknown> {
  const padded = part.replace(/-/g, '+').replace(/_/g, '/')
  return JSON.parse(Buffer.from(padded, 'base64').toString('utf8')) as Record<string, unknown>
}

describe('GitHub App JWT', () => {
  it('signs RS256 with iat 60s in the past', () => {
    const keys = testKeyPair()
    const now = 1_700_000_000_000
    const jwt = signAppJwt(42, keys.privateKey, now)
    const [header, payload, signature] = jwt.split('.')
    assert.ok(header && payload && signature)
    assert.deepEqual(decode(header), { alg: 'RS256', typ: 'JWT' })
    const body = decode(payload)
    assert.equal(body.iss, '42')
    assert.equal(body.iat, Math.floor(now / 1000) - 60)
    assert.equal(body.exp, Math.floor(now / 1000) + 9 * 60)
    const verifier = createVerify('RSA-SHA256')
    verifier.update(`${header}.${payload}`)
    verifier.end()
    const sig = Buffer.from(signature.replace(/-/g, '+').replace(/_/g, '/'), 'base64')
    assert.equal(verifier.verify(keys.publicKey, sig), true)
  })
})

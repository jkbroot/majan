import { test } from 'node:test'
import assert from 'node:assert/strict'

import { signWebhook, verifyWebhook } from '../dist/index.js'

// Same value as the server's unit test (openssl dgst -sha256 -hmac secret).
const SIG = 'sha256=49f24e537407743fa4a0242bb63b94b9a47ee99cbbe071ccd8a22550ae411686'
const body = '{"a":1}'

test('matches the server signature', async () => {
  assert.equal(await signWebhook('secret', 1700000000, body), SIG)
  assert.equal(await signWebhook('secret', 1700000000, new TextEncoder().encode(body)), SIG)
})

test('verifies fresh, signed requests only', async () => {
  const ok = (o) => verifyWebhook({ secret: 'secret', body, signature: SIG, timestamp: '1700000000', now: 1700000100, ...o })
  assert.equal(await ok({}), true)
  assert.equal(await ok({ secret: 'other' }), false)
  assert.equal(await ok({ body: '{"a":2}' }), false)
  assert.equal(await ok({ signature: SIG.replace(/.$/, '0') }), false)
  assert.equal(await ok({ signature: null }), false)
  assert.equal(await ok({ timestamp: '1700000001' }), false)
  assert.equal(await ok({ timestamp: 'x' }), false)
  assert.equal(await ok({ now: 1700000301 }), false)
  assert.equal(await ok({ now: 1700000301, toleranceSeconds: 600 }), true)
})

import assert from 'node:assert/strict'
import { test } from 'node:test'

import example from '../examples/saudi-tools/plugin.js'
import { buildManifest, checkContract, functionSource, install, PluginError, runLocal } from '../dist/index.js'

test('builds the example manifest', () => {
  const m = buildManifest(example)
  assert.equal(m.format, 1)
  assert.equal(m.id, 'saudi_tools')
  assert.deepEqual(Object.keys(m.operations), ['vat', 'valid_iban', 'valid_national_id'])
  assert.equal(m.operations.vat.language, 'javascript')
  assert.match(m.operations.vat.source, /^return \(function run\(input\)/)
})

test('runs operations locally with the input contract', () => {
  const m = buildManifest(example)
  assert.deepEqual(runLocal(m, 'vat', { amount: '100' }), { amount: 100, vat: 15, total: 115 })
  assert.deepEqual(runLocal(m, 'vat', { amount: 200, rate: 0.05, extra: 1 }), { amount: 200, vat: 10, total: 210 })
  assert.throws(() => runLocal(m, 'vat', {}), /amount.*required/)
  assert.throws(() => runLocal(m, 'vat', { amount: -1 }), /out of range/)
  assert.equal(runLocal(m, 'valid_iban', { iban: 'SA03 8000 0000 6080 1016 7519' }).valid, true)
  assert.equal(runLocal(m, 'valid_iban', { iban: 'SA03 8000 0000 6080 1016 7518' }).valid, false)
  assert.equal(runLocal(m, 'valid_national_id', { id: '1000000008' }).valid, true)
  assert.equal(runLocal(m, 'valid_national_id', { id: '1000000009' }).valid, false)
  assert.throws(() => runLocal(m, 'nope'), PluginError)
})

test('function shapes', () => {
  assert.equal(functionSource((input) => input.a * 2), 'return ((input) => input.a * 2)(input);')
  assert.match(functionSource(function (input) { return input }), /^return \(function \(input\)/)
  assert.throws(() => functionSource(async (input) => input), /synchronous/)
  assert.throws(() => functionSource(Math.max), /built-in/)
})

test('closures fail locally, as on the server', () => {
  const rate = 0.15
  const m = buildManifest({ id: 'bad', version: '1.0.0', operations: { vat: { run: (input) => input.amount * rate } } })
  assert.throws(() => runLocal(m, 'vat', { amount: 1 }), /rate is not defined/)
})

test('no Node globals and a time limit', () => {
  const m = buildManifest({
    id: 'probe', version: '1.0.0',
    operations: {
      globals: { run: () => [typeof require, typeof process, typeof fetch] },
      spin: { timeout_ms: 50, run: () => { for (;;) {} } },
    },
  })
  assert.deepEqual(runLocal(m, 'globals'), ['undefined', 'undefined', 'undefined'])
  assert.throws(() => runLocal(m, 'spin'), /timed out/)
})

test('rejects bad definitions', () => {
  const op = { run: () => 1 }
  assert.throws(() => buildManifest({ id: 'Bad', version: '1.0.0', operations: { a: op } }), /lower_snake_case/)
  assert.throws(() => buildManifest({ id: 'majan_x', version: '1.0.0', operations: { a: op } }), /majan_/)
  assert.throws(() => buildManifest({ id: 'ok', version: '1.0', operations: { a: op } }), /version/)
  assert.throws(() => buildManifest({ id: 'ok', version: '1.0.0', operations: {} }), /at least one/)
  assert.throws(() => buildManifest({ id: 'ok', version: '1.0.0', operations: { a: { ...op, timeout_ms: 60000 } } }), /timeout_ms/)
  assert.throws(() => buildManifest({ id: 'ok', version: '1.0.0', operations: { a: { ...op, input: { x: { type: 'date' } } } } }), /type/)
})

test('contract coercions', () => {
  const c = { n: { type: 'integer' }, b: { type: 'boolean' }, e: { type: 'email' }, k: { type: 'string', one_of: ['a', 'b'] } }
  assert.deepEqual(checkContract(c, { n: '7', b: 'true', e: ' A@B.io ', k: 'a' }), { n: 7, b: true, e: 'a@b.io', k: 'a' })
  assert.throws(() => checkContract(c, { k: 'z' }), /allowed/)
  assert.throws(() => checkContract(c, { n: '1.5' }), /integer/)
})

test('install sends the manifest with the token', async () => {
  const calls = []
  const fetch = async (url, init) => {
    calls.push({ url, init })
    return new Response(JSON.stringify({ data: {} }), { status: 200 })
  }
  const m = buildManifest(example)
  await install(m, { url: 'https://cms.test/api/v1/', token: 't0k', fetch })
  assert.equal(calls[0].url, 'https://cms.test/api/v1/admin/plugins/saudi_tools')
  assert.equal(calls[0].init.method, 'PUT')
  assert.equal(calls[0].init.headers.Authorization, 'Bearer t0k')
  const fail = async () => new Response(JSON.stringify({ message: 'forbidden' }), { status: 403 })
  await assert.rejects(install(m, { url: 'https://cms.test', token: 'x', fetch: fail }), /403.*forbidden/)
})

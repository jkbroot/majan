import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { createHash, createPrivateKey, createPublicKey } from 'node:crypto'
import { mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

import {
  addToIndex,
  checkIndex,
  compareVersions,
  ED25519_SPKI_PREFIX,
  emptyIndex,
  encodeIndex,
  generateKeys,
  latestVersion,
  loadPrivateKey,
  MAX_INDEX_BYTES,
  parseIndex,
  publicKeyFromBase64,
  rawPublicKey,
  serializeIndex,
  signBytes,
  verifyBytes,
} from '../dist/index.js'

const here = dirname(fileURLToPath(import.meta.url))
const CLI = join(here, '..', 'dist', 'cli.js')
const run = promisify(execFile)
const NOW = new Date('2026-12-07T10:00:00.123Z')
const SHA = 'a'.repeat(64)

const cli = async (cwd, ...args) => {
  try {
    const r = await run(process.execPath, [CLI, ...args], { cwd, env: { ...process.env, MAJAN_MARKETPLACE_ALLOW_PRIVATE: '' } })
    return { code: 0, out: r.stdout + r.stderr }
  } catch (e) {
    return { code: e.code, out: (e.stdout ?? '') + (e.stderr ?? '') }
  }
}

const tmp = async (t) => {
  const dir = await mkdtemp(join(tmpdir(), 'majan-market-'))
  t.after(() => rm(dir, { recursive: true, force: true }))
  return dir
}

const manifest = (version = '1.0.0', extra = {}) =>
  Buffer.from(JSON.stringify({ format: 1, id: 'demo', version, name: { en: 'Demo' }, operations: {}, ...extra }, null, 2) + '\n')

const version = (v, over = {}) => ({
  version: v,
  url: `https://example.com/demo-${v}.json`,
  sha256: SHA,
  size: 10,
  published_at: '2026-12-07T10:00:00Z',
  ...over,
})

const plugin = (over = {}) => ({ id: 'demo', name: { en: 'Demo' }, description: {}, versions: [version('1.0.0')], ...over })
const index = (plugins = [plugin()]) => ({ format: 1, name: 'Test', updated_at: '2026-12-07T10:00:00Z', plugins })
const refuses = (idx, re, opts) => assert.throws(() => checkIndex(idx, opts), re)

// Keys

test('keygen writes a 0600 PKCS#8 key and prints only the public key', async (t) => {
  const dir = await tmp(t)
  const r = await cli(dir, 'keygen', '--out', dir)
  assert.equal(r.code, 0, r.out)
  assert.doesNotMatch(r.out, /PRIVATE KEY/)
  const path = join(dir, 'marketplace.key')
  assert.equal((await stat(path)).mode & 0o777, 0o600)
  const pem = await readFile(path, 'utf8')
  assert.match(pem, /^-----BEGIN PRIVATE KEY-----\n/)
  const key = createPrivateKey(pem)
  assert.equal(key.asymmetricKeyType, 'ed25519')
  const printed = r.out.trim().split('\n').at(-1)
  assert.equal(printed, rawPublicKey(key).toString('base64'))
  assert.ok(!r.out.includes(pem.split('\n')[1]), 'the private key body is never printed')
  const again = await cli(dir, 'keygen', '--out', dir)
  assert.equal(again.code, 1)
  assert.match(again.out, /already exists/)
  assert.equal(await readFile(path, 'utf8'), pem, 'an existing key is never replaced')
})

test('public key is base64 of the raw 32 bytes (SPKI DER minus its 12-byte header)', () => {
  const { privateKeyPem, publicKey } = generateKeys()
  const raw = Buffer.from(publicKey, 'base64')
  assert.equal(raw.length, 32)
  assert.equal(publicKey.length, 44)
  assert.match(publicKey, /=$/)
  const pub = createPublicKey(createPrivateKey(privateKeyPem))
  const der = pub.export({ format: 'der', type: 'spki' })
  assert.equal(der.length, 44)
  assert.deepEqual(der.subarray(0, 12), ED25519_SPKI_PREFIX)
  assert.deepEqual(der.subarray(12), raw)
  // The JWK `x` member is the same raw key in base64url: an independent check.
  assert.deepEqual(Buffer.from(pub.export({ format: 'jwk' }).x, 'base64url'), raw)
  assert.deepEqual(rawPublicKey(publicKeyFromBase64(publicKey)), raw)
})

test('RFC 8032 test vector 1 through the raw key path', () => {
  const seed = Buffer.from('9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60', 'hex')
  const pkcs8 = Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), seed])
  const key = createPrivateKey({ key: pkcs8, format: 'der', type: 'pkcs8' })
  const pub = Buffer.from('d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a', 'hex')
  const sig = Buffer.from(
    'e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b',
    'hex',
  )
  assert.deepEqual(rawPublicKey(key), pub)
  assert.equal(signBytes(Buffer.alloc(0), key), sig.toString('base64'))
  assert.equal(verifyBytes(Buffer.alloc(0), sig.toString('base64'), pub.toString('base64')), true)
})

test('sign and verify round trip; tampering fails', () => {
  const { privateKeyPem, publicKey } = generateKeys()
  const key = loadPrivateKey(privateKeyPem)
  const bytes = encodeIndex(index())
  const sig = signBytes(bytes, key)
  assert.equal(Buffer.from(sig, 'base64').length, 64)
  assert.equal(verifyBytes(bytes, sig, publicKey), true)
  assert.equal(verifyBytes(bytes, `  ${sig}\n`, publicKey), true, 'surrounding whitespace is trimmed')
  const tampered = Buffer.from(bytes)
  tampered[tampered.indexOf('"Test"') + 1] ^= 0x20
  assert.equal(verifyBytes(tampered, sig, publicKey), false)
  assert.equal(verifyBytes(Buffer.concat([bytes, Buffer.from(' ')]), sig, publicKey), false, 'even whitespace changes the bytes')
  assert.equal(verifyBytes(bytes, sig, generateKeys().publicKey), false, 'another key')
  assert.throws(() => verifyBytes(bytes, sig.replace(/\+/g, '-').replace(/\//g, '_') + '-', publicKey), /base64/)
  assert.throws(() => verifyBytes(bytes, Buffer.alloc(63).toString('base64'), publicKey), /64 bytes/)
  assert.throws(() => verifyBytes(bytes, sig, Buffer.alloc(31).toString('base64')), /32 bytes/)
})

test('CLI: add, sign, verify, then a tampered index fails', async (t) => {
  const dir = await tmp(t)
  await writeFile(join(dir, 'plugin.json'), manifest())
  assert.equal((await cli(dir, 'keygen', '--out', '.')).code, 0)
  const pub = Buffer.from(
    createPublicKey(createPrivateKey(await readFile(join(dir, 'marketplace.key')))).export({ format: 'jwk' }).x,
    'base64url',
  ).toString('base64')
  let r = await cli(dir, 'index', 'add', 'plugin.json', '--url', 'https://example.com/demo-1.0.0.json')
  assert.equal(r.code, 0, r.out)
  r = await cli(dir, 'index', 'sign', '--key', 'marketplace.key')
  assert.equal(r.code, 0, r.out)
  const sig = await readFile(join(dir, 'index.json.sig'), 'utf8')
  assert.match(sig, /^[A-Za-z0-9+/]{86}==\n$/)
  r = await cli(dir, 'index', 'verify', '--pub', pub)
  assert.equal(r.code, 0, r.out)
  assert.match(r.out, /signature ok/)
  const bytes = await readFile(join(dir, 'index.json'))
  await writeFile(join(dir, 'index.json'), bytes.toString('utf8').replace('"Majan plugins"', '"Majan plugin5"'))
  r = await cli(dir, 'index', 'verify', '--pub', pub)
  assert.equal(r.code, 1)
  assert.match(r.out, /does not match/)
})

test('CLI: http URLs need MAJAN_MARKETPLACE_ALLOW_PRIVATE', async (t) => {
  const dir = await tmp(t)
  await writeFile(join(dir, 'plugin.json'), manifest())
  const r = await cli(dir, 'index', 'add', 'plugin.json', '--url', 'http://localhost:9000/demo.json')
  assert.equal(r.code, 1)
  assert.match(r.out, /https/)
  const ok = await run(process.execPath, [CLI, 'index', 'add', 'plugin.json', '--url', 'http://localhost:9000/demo.json'], {
    cwd: dir,
    env: { ...process.env, MAJAN_MARKETPLACE_ALLOW_PRIVATE: 'true' },
  })
  assert.match(ok.stdout, /demo 1\.0\.0/)
})

// Index add

test('add computes size and sha256 over the exact bytes and writes the stable form', () => {
  const bytes = manifest()
  const r = addToIndex(emptyIndex('Test', NOW), bytes, { url: 'https://example.com/demo.json', now: NOW })
  assert.equal(r.changed, true)
  assert.equal(r.sha256, createHash('sha256').update(bytes).digest('hex'))
  assert.equal(r.size, bytes.length)
  assert.equal(r.index.updated_at, '2026-12-07T10:00:01Z', 'one second after the empty index of the same second')
  assert.deepEqual(r.index.plugins[0], {
    id: 'demo',
    name: { en: 'Demo' },
    description: {},
    versions: [{ version: '1.0.0', url: 'https://example.com/demo.json', sha256: r.sha256, size: bytes.length, published_at: '2026-12-07T10:00:00Z' }],
  })
  const out = serializeIndex(r.index).toString('utf8')
  assert.equal(out, JSON.stringify(r.index, null, 2) + '\n')
  assert.ok(out.endsWith('}\n'))
})

test('add is idempotent for the same sha256 and refused for a different one', () => {
  const first = addToIndex(emptyIndex('Test', NOW), manifest(), { url: 'https://example.com/demo.json', now: NOW }).index
  const before = serializeIndex(first)
  const later = new Date('2027-01-01T00:00:00Z')
  const again = addToIndex(first, manifest(), { url: 'https://example.com/demo.json', now: later })
  assert.equal(again.changed, false)
  assert.deepEqual(serializeIndex(again.index), before, 'byte-identical, updated_at untouched')
  assert.throws(
    () => addToIndex(first, manifest('1.0.0', { description: { en: 'changed' } }), { url: 'https://example.com/demo.json', now: later }),
    /already listed with sha256/,
  )
  const next = addToIndex(first, manifest('1.1.0'), { url: 'https://example.com/demo-1.1.0.json', now: later })
  assert.equal(next.changed, true)
  assert.equal(next.index.updated_at, '2027-01-01T00:00:00Z')
  assert.deepEqual(next.index.plugins[0].versions.map((v) => v.version), ['1.1.0', '1.0.0'])
  assert.equal(next.index.plugins[0].versions[1].published_at, '2026-12-07T10:00:00Z', 'older versions keep their date')
  assert.equal(first.plugins[0].versions.length, 1, 'the input index is not modified')
})

test('CLI add keeps the file and its signature valid on a repeat', async (t) => {
  const dir = await tmp(t)
  await writeFile(join(dir, 'plugin.json'), manifest())
  await cli(dir, 'index', 'add', 'plugin.json', '--url', 'https://example.com/demo.json')
  const before = await readFile(join(dir, 'index.json'))
  const r = await cli(dir, 'index', 'add', 'plugin.json', '--url', 'https://example.com/demo.json')
  assert.equal(r.code, 0)
  assert.match(r.out, /unchanged/)
  assert.deepEqual(await readFile(join(dir, 'index.json')), before)
  await writeFile(join(dir, 'plugin.json'), manifest('1.0.0', { description: { en: 'x' } }))
  const refused = await cli(dir, 'index', 'add', 'plugin.json', '--url', 'https://example.com/demo.json')
  assert.equal(refused.code, 1)
  assert.match(refused.out, /already listed/)
  assert.deepEqual(await readFile(join(dir, 'index.json')), before)
})

test('re-adding an older version keeps the newest name and changes nothing', () => {
  const url = (v) => ({ url: `https://e.com/${v}.json`, now: NOW })
  let idx = addToIndex(emptyIndex('Test', NOW), manifest('1.0.0', { name: { en: 'Old' } }), url('1.0.0')).index
  idx = addToIndex(idx, manifest('1.1.0', { name: { en: 'New' } }), url('1.1.0')).index
  assert.deepEqual(idx.plugins[0].name, { en: 'New' })
  const again = addToIndex(idx, manifest('1.0.0', { name: { en: 'Old' } }), { ...url('1.0.0'), now: new Date('2027-01-01T00:00:00Z') })
  assert.equal(again.changed, false)
  assert.deepEqual(serializeIndex(again.index), serializeIndex(idx))
  const older = addToIndex(idx, manifest('0.9.0', { name: { en: 'Older' } }), url('0.9.0')).index
  assert.deepEqual(older.plugins[0].name, { en: 'New' })
})

test('add takes plugin fields from the manifest, then the meta file', () => {
  const meta = { name: { ar: 'تجربة', en: 'Demo plugin' }, author: 'Example', license: 'MIT', homepage: 'https://example.com', tags: ['content', 'demo'] }
  const r = addToIndex(emptyIndex('Test', NOW), manifest(), { url: 'https://example.com/d.json', meta, now: NOW })
  const p = r.index.plugins[0]
  assert.deepEqual(p.name, meta.name)
  assert.equal(p.author, 'Example')
  assert.deepEqual(p.tags, ['content', 'demo'])
  assert.throws(() => addToIndex(emptyIndex(), manifest(), { url: 'https://e.com/d.json', meta: { nam: {} } }), /unknown key `nam`/)
  assert.throws(() => addToIndex(emptyIndex(), manifest(), { url: 'https://e.com/d.json', meta: { tags: ['Bad Tag'] } }), /tag/)
  assert.throws(() => addToIndex(emptyIndex(), manifest(), { url: 'https://e.com/d.json', meta: { homepage: 'http://e.com' } }), /https/)
})

test('add refuses bad manifests and URLs', () => {
  const add = (bytes, url = 'https://e.com/d.json') => addToIndex(emptyIndex(), bytes, { url })
  assert.throws(() => add(Buffer.from('not json')), /not a JSON manifest/)
  assert.throws(() => add(manifest('1.0')), /version/)
  assert.throws(() => add(manifest('1.0.0', { id: 'majan_x' })), /majan_/)
  assert.throws(() => add(manifest('1.0.0', { id: 'Bad' })), /lower_snake_case/)
  assert.throws(() => add(manifest('1.0.0', { format: 2 })), /format 1/)
  assert.throws(() => add(manifest(), 'ftp://e.com/d.json'), /https/)
  assert.throws(() => add(manifest(), 'http://e.com/d.json'), /https/)
  assert.throws(() => add(Buffer.alloc(0)), /1 to/)
})

// Semver

test('semver ordering is numeric and latest is the highest', () => {
  assert.ok(compareVersions('1.10.0', '1.9.0') > 0)
  assert.ok(compareVersions('10.0.0', '9.0.0') > 0)
  assert.ok(compareVersions('1.0.10', '1.0.9') > 0)
  assert.ok(compareVersions('2.0.0', '10.0.0') < 0)
  assert.equal(compareVersions('1.2.3', '1.2.3'), 0)
  const sorted = ['1.9.0', '10.0.0', '1.10.0', '0.0.1', '1.0.0'].sort(compareVersions)
  assert.deepEqual(sorted, ['0.0.1', '1.0.0', '1.9.0', '1.10.0', '10.0.0'])
  assert.equal(latestVersion({ versions: ['1.9.0', '1.10.0', '1.2.0'].map((v) => version(v)) }), '1.10.0')
  assert.equal(latestVersion({ versions: [] }), null)
  let idx = emptyIndex('Test', NOW)
  for (const v of ['1.9.0', '1.10.0', '0.5.0']) idx = addToIndex(idx, manifest(v), { url: `https://e.com/${v}.json`, now: NOW }).index
  assert.deepEqual(idx.plugins[0].versions.map((v) => v.version), ['1.10.0', '1.9.0', '0.5.0'])
})

// Index limits

test('a valid index passes and unknown keys are kept', () => {
  const idx = index([plugin({ extra: 1, versions: [version('1.0.0', { note: 'x' })] })])
  idx.future = true
  checkIndex(idx)
  const back = parseIndex(encodeIndex(idx))
  assert.equal(back.future, true)
  assert.equal(back.plugins[0].extra, 1)
  assert.equal(back.plugins[0].versions[0].note, 'x')
})

test('index shape', () => {
  refuses([], /JSON object/)
  refuses({ ...index(), format: 2 }, /format/)
  refuses({ ...index(), name: 1 }, /name/)
  refuses({ ...index(), updated_at: '7 Dec 2026' }, /updated_at/)
  refuses({ ...index(), plugins: {} }, /plugins/)
  checkIndex({ ...index(), name: 'n'.repeat(120) })
  refuses({ ...index(), name: 'n'.repeat(121) }, /at most 120/)
  const { updated_at: _u, ...noTime } = index([plugin({ versions: [{ ...version('1.0.0'), published_at: undefined }] })])
  checkIndex(noTime)
  assert.throws(() => parseIndex(Buffer.from('{')), /not valid JSON/)
})

test('limit: at most 500 plugins, unique ids', () => {
  const many = (n) => index(Array.from({ length: n }, (_, i) => plugin({ id: `p${i}` })))
  checkIndex(many(500))
  refuses(many(501), /at most 500 plugins/)
  refuses(index([plugin(), plugin()]), /listed twice/)
  refuses(index([plugin({ id: 'majan_x' })]), /majan_/)
  refuses(index([plugin({ id: 'Bad' })]), /lower_snake_case/)
  refuses(index([plugin({ id: 'a'.repeat(64) })]), /63/)
  checkIndex(index([plugin({ id: 'a'.repeat(63) })]))
})

test('limit: at most 50 versions, unique, non-empty', () => {
  const vs = (n) => Array.from({ length: n }, (_, i) => version(`1.0.${i}`))
  checkIndex(index([plugin({ versions: vs(50) })]))
  refuses(index([plugin({ versions: vs(51) })]), /at most 50 versions/)
  refuses(index([plugin({ versions: [version('1.0.0'), version('1.0.0')] })]), /listed twice/)
  refuses(index([plugin({ versions: [version('1.0.0'), version('01.0.0')] })]), /listed twice/)
  refuses(index([plugin({ versions: [] })]), /non-empty/)
})

test('limit: version fields', () => {
  const bad = (over, re, opts) => refuses(index([plugin({ versions: [version('1.0.0', over)] })]), re, opts)
  bad({ version: '1.0' }, /1\.2\.3/)
  bad({ version: '1.0.0-beta' }, /1\.2\.3/)
  bad({ version: '1234567.0.0' }, /1\.2\.3/)
  checkIndex(index([plugin({ versions: [version('999999.0.0')] })]))
  bad({ sha256: 'A'.repeat(64) }, /lowercase hex/)
  bad({ sha256: 'a'.repeat(63) }, /lowercase hex/)
  bad({ size: 8 * 1024 * 1024 + 1 }, /size/)
  checkIndex(index([plugin({ versions: [version('1.0.0', { size: 8 * 1024 * 1024 })] })]))
  bad({ size: 0 }, /size/)
  bad({ size: 1.5 }, /size/)
  bad({ size: '10' }, /size/)
  bad({ url: 'http://example.com/a.json' }, /https/)
  bad({ url: 'not a url' }, /valid URL/)
  checkIndex(index([plugin({ versions: [version('1.0.0', { url: 'http://localhost/a.json' })] })]), { allowHttp: true })
  bad({ published_at: 'yesterday' }, /published_at/)
  bad({ url: `https://e.com/${'a'.repeat(2048)}` }, /2048/)
  bad({ url: 'https://user:pw@e.com/a.json' }, /user name/)
})

test('limit: locale maps (20 locales, names 80 and descriptions 500 characters)', () => {
  const locales = (n) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`l${i}`, 'x']))
  checkIndex(index([plugin({ name: locales(20), description: locales(20) })]))
  refuses(index([plugin({ name: locales(21) })]), /at most 20 locales/)
  refuses(index([plugin({ description: locales(21) })]), /at most 20 locales/)
  // Characters are code points: 80 Arabic letters or emoji pass, 81 fail.
  checkIndex(index([plugin({ name: { ar: 'م'.repeat(80), en: '😀'.repeat(80) } })]))
  refuses(index([plugin({ name: { ar: 'م'.repeat(81) } })]), /at most 80 characters/)
  checkIndex(index([plugin({ description: { en: 'd'.repeat(500) } })]))
  refuses(index([plugin({ description: { en: 'd'.repeat(501) } })]), /at most 500 characters/)
  refuses(index([plugin({ name: { en: 1 } })]), /text/)
  refuses(index([plugin({ name: 'Demo' })]), /locale/)
  checkIndex(index([plugin({ name: { 'zh-Hant-TW': 'x' } })]))
  refuses(index([plugin({ name: { 'zh-Hant-TW1': 'x' } })]), /invalid locale/)
  refuses(index([plugin({ name: { en_US: 'x' } })]), /invalid locale/)
  refuses(index([plugin({ name: { '': 'x' } })]), /invalid locale/)
})

test('limit: author, license, homepage and tags', () => {
  checkIndex(index([plugin({ author: 'a'.repeat(80), license: 'l'.repeat(80) })]))
  refuses(index([plugin({ author: 'a'.repeat(81) })]), /author.*80/)
  refuses(index([plugin({ license: 'l'.repeat(81) })]), /license.*80/)
  checkIndex(index([plugin({ homepage: 'https://example.com' })]))
  refuses(index([plugin({ homepage: 'http://example.com' })]), /https/)
  refuses(index([plugin({ homepage: 'http://example.com' })]), /https/, { allowHttp: true })
  const tags = (n) => Array.from({ length: n }, (_, i) => `t-${i}`)
  checkIndex(index([plugin({ tags: tags(10) })]))
  refuses(index([plugin({ tags: tags(11) })]), /at most 10 tags/)
  checkIndex(index([plugin({ tags: ['t'.repeat(30)] })]))
  refuses(index([plugin({ tags: ['t'.repeat(31)] })]), /tag/)
  refuses(index([plugin({ tags: ['Content'] })]), /tag/)
  refuses(index([plugin({ tags: ['a_b'] })]), /tag/)
  refuses(index([plugin({ tags: [''] })]), /tag/)
})

test('limit: the index is at most 2 MiB', () => {
  // 500 plugins with long descriptions stay valid field by field but exceed 2 MiB together.
  const big = index(Array.from({ length: 500 }, (_, i) => plugin({ id: `p${i}`, description: Object.fromEntries(Array.from({ length: 20 }, (_, j) => [`l${j}`, 'd'.repeat(500)])) })))
  checkIndex(big)
  assert.throws(() => encodeIndex(big), /limit is 2097152/)
  assert.throws(() => parseIndex(Buffer.alloc(MAX_INDEX_BYTES + 1, 0x20)), /limit/)
})

// The committed sample

test('the sample index verifies with its public key and pins its artifact', async () => {
  const dir = join(here, '..', 'examples', 'marketplace')
  const bytes = await readFile(join(dir, 'index.json'))
  const sig = await readFile(join(dir, 'index.json.sig'), 'utf8')
  const pub = (await readFile(join(dir, 'marketplace.pub'), 'utf8')).trim()
  assert.equal(verifyBytes(bytes, sig, pub), true)
  const idx = parseIndex(bytes)
  assert.deepEqual(serializeIndex(idx), bytes, 'the sample is in the stable form')
  const entry = idx.plugins.find((p) => p.id === 'panel_demo').versions[0]
  const artifact = await readFile(join(dir, `panel_demo-${entry.version}.json`))
  assert.equal(artifact.length, entry.size)
  assert.equal(createHash('sha256').update(artifact).digest('hex'), entry.sha256)
  const m = JSON.parse(artifact.toString('utf8'))
  assert.equal(m.id, 'panel_demo')
  assert.equal(m.version, entry.version)
})

// Freshness: the server refuses an index older than the newest it accepted (index_stale).

test('updated_at always moves forward', async (t) => {
  const { nextTimestamp, touchIndex } = await import('../dist/index.js')
  assert.equal(nextTimestamp('2026-12-07T09:00:00Z', NOW), '2026-12-07T10:00:00Z')
  assert.equal(nextTimestamp('2026-12-07T10:00:00Z', NOW), '2026-12-07T10:00:01Z', 'same second')
  assert.equal(nextTimestamp('2030-01-01T00:00:00Z', NOW), '2030-01-01T00:00:01Z', 'clock behind the index')
  assert.equal(nextTimestamp('2026-12-07T10:00:00.900Z', NOW), '2026-12-07T10:00:01Z')
  assert.equal(nextTimestamp(undefined, NOW), '2026-12-07T10:00:00Z')
  const idx = index()
  assert.equal(touchIndex(idx, NOW).updated_at, '2026-12-07T10:00:01Z')
  assert.equal(idx.updated_at, '2026-12-07T10:00:00Z', 'the input is not modified')
  const first = addToIndex(emptyIndex('Test', NOW), manifest(), { url: 'https://e.com/1.json', now: NOW }).index
  const next = addToIndex(first, manifest('1.1.0'), { url: 'https://e.com/2.json', now: NOW }).index
  assert.ok(Date.parse(next.updated_at) > Date.parse(first.updated_at), 'add in the same second still moves forward')
})

test('CLI sign moves updated_at forward every time, and the result verifies', async (t) => {
  const dir = await tmp(t)
  await writeFile(join(dir, 'plugin.json'), manifest())
  await cli(dir, 'keygen', '--out', '.')
  const pub = rawPublicKey(createPrivateKey(await readFile(join(dir, 'marketplace.key')))).toString('base64')
  await cli(dir, 'index', 'add', 'plugin.json', '--url', 'https://example.com/demo.json')
  const stamps = []
  for (let i = 0; i < 3; i++) {
    const r = await cli(dir, 'index', 'sign', '--key', 'marketplace.key')
    assert.equal(r.code, 0, r.out)
    const bytes = await readFile(join(dir, 'index.json'))
    stamps.push(Date.parse(JSON.parse(bytes.toString('utf8')).updated_at))
    assert.equal(verifyBytes(bytes, await readFile(join(dir, 'index.json.sig'), 'utf8'), pub), true)
    assert.deepEqual(serializeIndex(parseIndex(bytes)), bytes, 'still the stable form')
  }
  assert.ok(stamps[0] < stamps[1] && stamps[1] < stamps[2], `strictly increasing: ${stamps}`)
})

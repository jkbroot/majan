// Host rules of the extension bridge: `npm --prefix admin run test:extensions`.
import assert from 'node:assert/strict'
import { test } from 'node:test'

import {
  type Access, canRead, canWrite, checkNavigate, checkRequest, checkValue, clampHeight, cleanQuery, createLimiter, createThrottle,
  cutNotify, EXTENSION_HEADER, forwarded, MAX_BYTES, ownFilter, parseMessage, pathSegments,
} from '../src/features/extensions/bridge.ts'

const access: Access = { read: ['articles'], write: ['notes'] }
const allowed = (method: string, path: string, a = access) => checkRequest({ method, path }, a).ok
const status = (method: string, path: string, extra: { query?: unknown; body?: unknown } = {}, a = access) => {
  const r = checkRequest({ method, path, ...extra }, a)
  return r.ok ? 200 : r.reply.status
}

test('message fields are type checked', () => {
  assert.deepEqual(parseMessage({ majan: 1, type: 'ready' }), { type: 'ready' })
  assert.equal(parseMessage({ majan: 1, type: 'resize', height: '100' }), null)
  assert.equal(parseMessage({ majan: 1, type: 'resize', height: Infinity }), null)
  assert.equal(parseMessage({ majan: 1, type: 'request', id: {}, method: 'GET', path: '/admin/items/articles' }), null)
  assert.equal(parseMessage({ majan: 1, type: 'navigate', to: 5 }), null)
  assert.equal(parseMessage({ majan: 1, type: 'unknown' }), null)
  assert.equal(parseMessage(null), null)
  assert.deepEqual(parseMessage({ majan: 1, type: 'notify', text: 'hi', tone: '<b>' }), { type: 'notify', text: 'hi', tone: 'info' })
})

test('plain paths only', () => {
  assert.deepEqual(pathSegments('/admin/items/articles/12'), ['admin', 'items', 'articles', '12'])
  for (const bad of [
    'admin/items/articles', '//evil.example/admin/items/articles', '/admin/items/../users', '/admin/items/./articles',
    '/admin/items/%2e%2e/users', '/admin/items/%2E%2E', '/admin/items/articles%2f..%2fusers', '/admin/items/a\\..\\users',
    '/admin/items/a\u0000', '/admin/items/a b', '/admin/items/.\t./users', '/admin/items/articles?x=1', '/admin/items/articles#x',
    'https://evil.example/admin/items/articles', '/admin/items/articles/', '/admin//items/articles', '/admin/items/javascript:alert(1)',
    `/admin/items/${'a'.repeat(3000)}`, '/', '',
  ]) assert.equal(pathSegments(bad), null, bad)
})

test('reads need read or write access, on the allowed routes only', () => {
  assert.equal(allowed('GET', '/admin/items/articles'), true)
  assert.equal(allowed('GET', '/admin/items/articles/12'), true)
  assert.equal(allowed('GET', '/admin/items/articles/aggregate'), true)
  assert.equal(allowed('GET', '/admin/items/articles/12/workflow'), true)
  assert.equal(allowed('GET', '/admin/collections/articles'), true)
  assert.equal(allowed('GET', '/admin/items/notes'), true, 'write implies read')
  assert.equal(allowed('GET', '/admin/collections/articles/fields'), false)
  assert.equal(allowed('GET', '/admin/items/secrets'), false, 'outside access')
  assert.equal(allowed('GET', '/admin/users'), false)
  assert.equal(allowed('GET', '/admin/items'), false)
  assert.equal(allowed('GET', '/items/articles'), false, 'the public API is not offered')
  assert.equal(allowed('GET', '/admin/items/../users'), false)
  assert.equal(allowed('GET', '/admin/items/%2e%2e/users'), false)
  assert.equal(allowed('GET', '/admin/items/secrets', { read: ['*'], write: [] }), true, 'any collection')
})

test('item sub-routes outside the allowlist are refused', () => {
  const all: Access = { read: ['*'], write: ['*'] }
  for (const [m, p] of [
    ['GET', '/admin/items/articles/12/revisions'], ['GET', '/admin/items/articles/12/revisions/3'],
    ['GET', '/admin/items/articles/12/shares'], ['GET', '/admin/items/articles/12/comments'],
    ['GET', '/admin/items/articles/12/mentionable'], ['GET', '/admin/items/articles/12/versions'],
    ['GET', '/admin/items/articles/translations'], ['GET', '/admin/items/articles/export'],
    ['POST', '/admin/items/articles/12/shares'], ['POST', '/admin/items/articles/12/preview'],
    ['POST', '/admin/items/articles/12/comments'], ['POST', '/admin/items/articles/12/presence'],
    ['DELETE', '/admin/items/articles/12/presence'], ['POST', '/admin/items/articles/12/versions/draft/promote'],
    ['POST', '/admin/items/articles/12/revisions/3/revert'], ['POST', '/admin/items/articles/import'],
    ['POST', '/admin/items/articles/translations/import'], ['PATCH', '/admin/items/articles/12/comments/1'],
    ['POST', '/admin/items/articles/12'], ['PATCH', '/admin/items/articles/reorder'], ['GET', '/admin/items/articles/abc'],
    ['GET', '/admin/items/articles/0'], ['GET', '/admin/items/articles/12/workflow/x'],
  ]) assert.equal(allowed(m, p, all), false, `${m} ${p}`)
  assert.equal(allowed('POST', '/admin/items/articles/reorder', all), true)
  assert.equal(allowed('PATCH', '/admin/items/articles', all), true, 'batch update')
  assert.equal(allowed('DELETE', '/admin/items/articles', all), true, 'batch delete')
})

test('system collections are out of reach, even with *', () => {
  const all: Access = { read: ['*'], write: ['*'] }
  assert.equal(allowed('GET', '/admin/items/majan_files', all), false)
  assert.equal(allowed('GET', '/admin/collections/majan_users', all), false)
  assert.equal(allowed('PATCH', '/admin/items/majan_files/1', all), false)
  assert.equal(canRead({ read: ['majan_files'], write: [] }, 'majan_files'), false, 'explicit entries too')
  assert.equal(canWrite({ read: [], write: ['MAJAN_files'] }, 'MAJAN_files'), false)
  assert.equal(canRead(all, 'articles'), true)
})

test('queries stay on the collection: route keys, no paths, own-field filters', () => {
  assert.equal(status('GET', '/admin/items/articles', { query: { fields: '*,author.*' } }), 400)
  assert.equal(status('GET', '/admin/items/articles', { query: { fields: 'id,title' } }), 200)
  assert.equal(status('GET', '/admin/items/articles', { query: { sort: '-author.name' } }), 400)
  assert.equal(status('GET', '/admin/items/articles', { query: { sort: '-title,id' } }), 200)
  assert.equal(status('GET', '/admin/items/articles', { query: { deep: '1' } }), 400, 'unknown key')
  assert.equal(status('GET', '/admin/items/articles', { query: { aggregate: 'count' } }), 400, 'aggregate keys only on aggregate')
  assert.equal(status('GET', '/admin/items/articles/aggregate', { query: { aggregate: 'count', group_by: 'author.role' } }), 400)
  assert.equal(status('GET', '/admin/items/articles/aggregate', { query: { aggregate: 'count', group_by: 'status' } }), 200)
  assert.equal(status('GET', '/admin/items/articles', { query: { limit: -1 } }), 400)
  assert.equal(status('GET', '/admin/items/articles', { query: { filter: { author: { email: { _eq: 'a@b.c' } } } } }), 400)
  assert.equal(status('GET', '/admin/items/articles', { query: { filter: '{"author.email":{"_eq":"x"}}' } }), 400)
  assert.equal(status('GET', '/admin/items/articles', { query: { filter: { tags: { _some: { name: { _eq: 'x' } } } } } }), 400)
  assert.equal(status('GET', '/admin/items/articles', { query: { filter: { _or: [{ status: { _eq: 'x' } }, { views: { _gt: 3 } }] } } }), 200)
  assert.equal(status('PATCH', '/admin/items/notes/1', { query: { fields: '*' } }), 400, 'writes take no query')
  assert.deepEqual(cleanQuery({ limit: 10, filter: { status: { _eq: 'x' } }, search: null }), { limit: 10, filter: '{"status":{"_eq":"x"}}' })
  assert.equal(cleanQuery('limit=10'), null)
})

test('own-field filters', () => {
  assert.equal(ownFilter({ status: { _in: ['a', 'b'] } }), true)
  assert.equal(ownFilter({ place: { _within_radius: { lat: 1, lng: 2, km: 3 } } }), true)
  assert.equal(ownFilter({ _and: [{ a: { _eq: 1 } }, { _or: [{ b: { _null: true } }] }] }), true)
  assert.equal(ownFilter({ author: { name: { _eq: 'x' } } }), false, 'relational')
  assert.equal(ownFilter({ author: { _none: { name: { _eq: 'x' } } } }), false)
  assert.equal(ownFilter({ _not: { a: { _eq: 1 } } }), false, 'unknown logical key')
  assert.equal(ownFilter({ a: 1 }), false)
  assert.equal(ownFilter({ a: {} }), false)
  assert.equal(ownFilter([]), false)
  let deep: unknown = { a: { _eq: 1 } }
  for (let i = 0; i < 20; i++) deep = { _and: [deep] }
  assert.equal(ownFilter(deep), false, 'depth')
})

test('refusals are 403 with the fixed message', () => {
  const r = checkRequest({ method: 'GET', path: '/admin/users' }, access)
  assert.deepEqual(r, { ok: false, reply: { status: 403, body: { message: 'not allowed for this extension' } } })
})

test('bodies are JSON of at most 1 MiB', () => {
  assert.equal(status('POST', '/admin/items/notes', { body: { text: 'x'.repeat(MAX_BYTES) } }), 413)
  assert.equal(status('POST', '/admin/items/notes', { body: { text: 'x'.repeat(1000) } }), 200)
  const cyclic: Record<string, unknown> = {}
  cyclic.self = cyclic
  assert.equal(status('POST', '/admin/items/notes', { body: cyclic }), 413)
  const r = checkRequest({ method: 'POST', path: '/admin/items/notes', body: { at: new Date(0), m: new Map() } }, access)
  assert.ok(r.ok)
  assert.deepEqual(r.body, { at: '1970-01-01T00:00:00.000Z', m: {} }, 'only JSON goes on')
})

test('forwarded requests name the plugin in X-Majan-Extension', () => {
  for (const [method, path, body] of [
    ['GET', '/admin/items/articles', undefined], ['POST', '/admin/items/notes', { text: 'x' }],
    ['PATCH', '/admin/items/notes/1', { text: 'y' }], ['DELETE', '/admin/items/notes/1', undefined],
  ] as const) {
    const c = checkRequest({ method, path, body }, access)
    assert.ok(c.ok, `${method} ${path}`)
    const out = forwarded(c, 'demo')
    assert.ok(out)
    assert.equal(EXTENSION_HEADER, 'X-Majan-Extension')
    assert.deepEqual(out.headers, { 'X-Majan-Extension': 'demo' }, `${method} ${path}`)
    assert.equal(out.method, method)
    assert.equal(out.path, path)
  }
  const post = checkRequest({ method: 'POST', path: '/admin/items/notes' }, access)
  assert.ok(post.ok)
  assert.deepEqual(forwarded(post, 'demo')?.body, {}, 'POST without a body sends {}')
  assert.equal(forwarded(post, 'bad\r\nX-Evil: 1'), null, 'no header injection')
  assert.equal(forwarded(post, ''), null)
})

test('rate limits: 8 in flight, 120 a minute', () => {
  let now = 0
  const limit = createLimiter(() => now)
  for (let i = 0; i < 8; i++) assert.equal(limit.start(), true)
  assert.equal(limit.start(), false, 'ninth in flight')
  for (let i = 0; i < 8; i++) limit.finish()
  for (let i = 0; i < 112; i++) {
    assert.equal(limit.start(), true)
    limit.finish()
  }
  assert.equal(limit.start(), false, '121st in a minute')
  now = 60_001
  assert.equal(limit.start(), true, 'a new minute')
})

test('messages are throttled to 50 a second per frame', () => {
  let now = 0
  const pass = createThrottle(() => now)
  let passed = 0
  for (let i = 0; i < 500; i++) if (pass()) passed++
  assert.equal(passed, 50)
  now = 1000
  assert.equal(pass(), true, 'a new second')
})

test('set_value: interfaces only, never read-only, JSON of at most 1 MiB', () => {
  assert.deepEqual(checkValue('interface', false, 4), { value: 4 })
  assert.equal(checkValue('interface', true, 4), null)
  assert.equal(checkValue('layout', false, 4), null)
  assert.equal(checkValue('module', false, 4), null)
  assert.equal(checkValue('interface', false, undefined), null)
  assert.equal(checkValue('interface', false, () => 1), null)
  assert.equal(checkValue('interface', false, 'x'.repeat(MAX_BYTES)), null)
  assert.deepEqual(checkValue('interface', false, null), { value: null })
})

test('navigate: internal content and module paths only', () => {
  assert.equal(checkNavigate('/content/articles/12'), '/content/articles/12')
  assert.equal(checkNavigate('/x/stats.board/week'), '/x/stats.board/week')
  for (const bad of ['/access', '/content', '/content/../access', '/content/%2e%2e/access', 'https://evil.example', '//evil.example/content/x', 'javascript:alert(1)', '/content/a?x=1']) {
    assert.equal(checkNavigate(bad), null, bad)
  }
})

test('resize and notify', () => {
  assert.equal(clampHeight(0), 24)
  assert.equal(clampHeight(-5), 24)
  assert.equal(clampHeight(1e9), 4000)
  assert.equal(clampHeight(300.4), 300)
  assert.equal(cutNotify('x'.repeat(500)).length, 200)
  assert.equal(cutNotify('a\nb'), 'a b')
})

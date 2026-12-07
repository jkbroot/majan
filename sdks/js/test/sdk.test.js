import assert from 'node:assert/strict'
import { test } from 'node:test'

import { createHash } from 'node:crypto'

import { MajanError, createClient, pkcePair, readEmailLink } from '../dist/index.js'

/** A fetch stub that records requests. */
function stub(responses) {
  const calls = []
  const fetch = async (url, init) => {
    calls.push({ url: new URL(url), init })
    const [status, body] = responses.shift() ?? [200, {}]
    return new Response(body === null ? null : JSON.stringify(body), { status })
  }
  return { fetch, calls }
}

test('builds list queries and sends the api key', async () => {
  const { fetch, calls } = stub([[200, { data: [{ id: 1 }], meta: { total: 1 } }]])
  const majan = createClient({ url: 'http://majan.test', apiKey: 'majan_k', fetch })
  const res = await majan.items('posts').list({ fields: ['id', 'author.name'], filter: { status: { _eq: 'published' } }, sort: ['-id'], limit: 5, locale: 'ar' })
  assert.equal(res.meta.total, 1)
  const u = calls[0].url
  assert.equal(u.pathname, '/api/v1/items/posts')
  assert.equal(u.searchParams.get('fields'), 'id,author.name')
  assert.deepEqual(JSON.parse(u.searchParams.get('filter')), { status: { _eq: 'published' } })
  assert.equal(u.searchParams.get('sort'), '-id')
  assert.equal(calls[0].init.headers['X-Api-Key'], 'majan_k')
})

test('login keeps the token and errors carry status and message', async () => {
  const { fetch, calls } = stub([[200, { token: 'tok', expires_in: 60, user: { id: 1 } }], [422, { message: 'invalid value for field `title`: required' }]])
  const majan = createClient({ url: 'http://majan.test', fetch })
  await majan.auth.login('a@b.c', 'pw')
  await assert.rejects(majan.items('posts').create({}), (e) => e instanceof MajanError && e.status === 422 && e.message.includes('required'))
  assert.equal(calls[1].init.headers.Authorization, 'Bearer tok')
})

test('rejects invalid collection names', () => {
  const majan = createClient({ url: 'http://majan.test' })
  assert.throws(() => majan.items('posts; drop'))
})

test('assetUrl adds resize options and keeps signatures', () => {
  const majan = createClient({ url: 'http://majan.test' })
  const pub = majan.assetUrl({ asset: '/api/v1/assets/3', url: '/storage/a.png' }, { width: 200, height: 200, fit: 'cover' })
  assert.equal(pub, 'http://majan.test/api/v1/assets/3?width=200&height=200&fit=cover')
  const priv = new URL(majan.assetUrl({ asset: '/api/v1/assets/4?expires=10&sig=ab', url: 'x' }, { width: 64, format: 'webp' }))
  assert.equal(priv.searchParams.get('sig'), 'ab')
  assert.equal(priv.searchParams.get('width'), '64')
  assert.equal(priv.searchParams.get('format'), 'webp')
  assert.equal(majan.assetUrl({ asset: null, url: '/storage/doc.pdf' }, { width: 10 }), 'http://majan.test/storage/doc.pdf')
})

test('graphql posts one operation and turns errors into MajanError', async () => {
  const { fetch, calls } = stub([
    [200, { data: { posts: [{ id: 1 }] } }],
    [200, { data: null, errors: [{ message: 'forbidden', extensions: { code: 'FORBIDDEN', status: 403 } }] }],
  ])
  const majan = createClient({ url: 'http://majan.test', token: 'tok', fetch })
  const data = await majan.graphql('query Q($n: Int) { posts(limit: $n) { id } }', { n: 1 }, 'Q')
  assert.deepEqual(data.posts, [{ id: 1 }])
  assert.equal(calls[0].url.pathname, '/api/v1/graphql')
  assert.equal(calls[0].init.method, 'POST')
  assert.deepEqual(JSON.parse(calls[0].init.body), { query: 'query Q($n: Int) { posts(limit: $n) { id } }', variables: { n: 1 }, operationName: 'Q' })
  await assert.rejects(majan.graphql('{ secret { id } }'), (e) => e instanceof MajanError && e.status === 403 && e.body.errors[0].extensions.code === 'FORBIDDEN')
})

test('oauth start sends a PKCE challenge and finish keeps the token', async () => {
  const { fetch, calls } = stub([
    [200, { data: { url: 'https://idp.test/auth?x=1' } }],
    [200, { token: 'tok', expires_in: 60, user: { id: 7 } }],
    [200, { id: 7 }],
  ])
  const majan = createClient({ url: 'http://majan.test', tenant: 'acme', fetch })
  const { url, verifier } = await majan.auth.oauth.start('google', 'https://app.test/cb', 's1')
  assert.equal(url, 'https://idp.test/auth?x=1')
  const sent = JSON.parse(calls[0].init.body)
  assert.equal(calls[0].url.pathname, '/api/v1/auth/oauth/google/start')
  assert.equal(calls[0].init.headers['X-Tenant'], 'acme')
  assert.equal(sent.redirect_uri, 'https://app.test/cb')
  assert.equal(sent.state, 's1')
  const expected = createHash('sha256').update(verifier).digest('base64url')
  assert.equal(sent.code_challenge, expected)
  await majan.auth.oauth.finish('one-time', verifier)
  assert.deepEqual(JSON.parse(calls[1].init.body), { code: 'one-time', code_verifier: verifier })
  await majan.auth.me()
  assert.equal(calls[2].init.headers.Authorization, 'Bearer tok')
  await assert.rejects(majan.auth.oauth.start('bad/name', 'x'))
})

test('passkeys decode options for the browser and send its JSON back', async () => {
  const b64 = (b) => Buffer.from(b).toString('base64url')
  const { fetch, calls } = stub([
    [200, { data: { rp: { id: 'app.test', name: 'App' }, user: { id: b64('handle'), name: 'sara', displayName: 'Sara' }, challenge: b64('ch-1'), excludeCredentials: [{ type: 'public-key', id: b64('old') }] } }],
    [201, { data: { id: 3, name: 'Laptop', backed_up: true } }],
    [200, { data: { rpId: 'app.test', challenge: b64('ch-2'), allowCredentials: [] } }],
    [200, { token: 'tok', expires_in: 60, user: { id: 7 } }],
    [200, { data: [{ id: 3, name: 'Laptop', backed_up: true, last_used_at: null, created_at: 'now' }] }],
    [204, null],
  ])
  const seen = {}
  const buf = (s) => new TextEncoder().encode(s).buffer
  const credentials = {
    create: async ({ publicKey }) => {
      seen.create = publicKey
      return { id: b64('cred'), rawId: buf('cred'), type: 'public-key', response: { clientDataJSON: buf('cd'), attestationObject: buf('att') } }
    },
    get: async ({ publicKey }) => {
      seen.get = publicKey
      return { id: b64('cred'), rawId: buf('cred'), type: 'public-key', response: { clientDataJSON: buf('cd2'), authenticatorData: buf('ad'), signature: buf('sig'), userHandle: buf('handle') } }
    },
  }
  const majan = createClient({ url: 'http://majan.test', token: 'user', fetch })
  const saved = await majan.auth.passkeys.register('Laptop', credentials)
  assert.equal(saved.id, 3)
  assert.equal(Buffer.from(seen.create.challenge).toString(), 'ch-1')
  assert.equal(Buffer.from(seen.create.user.id).toString(), 'handle')
  assert.equal(Buffer.from(seen.create.excludeCredentials[0].id).toString(), 'old')
  assert.deepEqual(JSON.parse(calls[1].init.body), {
    id: b64('cred'), rawId: b64('cred'), type: 'public-key', name: 'Laptop',
    response: { clientDataJSON: b64('cd'), attestationObject: b64('att') },
  })
  majan.auth.logout()
  const auth = await majan.auth.passkeys.login(credentials)
  assert.equal(auth.token, 'tok')
  assert.equal(Buffer.from(seen.get.challenge).toString(), 'ch-2')
  assert.equal(calls[2].init.headers.Authorization, undefined)
  assert.deepEqual(JSON.parse(calls[3].init.body).response, { clientDataJSON: b64('cd2'), authenticatorData: b64('ad'), signature: b64('sig'), userHandle: b64('handle') })
  assert.equal((await majan.auth.passkeys.list())[0].name, 'Laptop')
  assert.equal(calls[4].init.headers.Authorization, 'Bearer tok')
  await majan.auth.passkeys.remove(3)
  assert.equal(calls[5].url.pathname, '/api/v1/auth/passkeys/3')
  assert.equal(calls[5].init.method, 'DELETE')
})

test('pkcePair makes a valid S256 pair', async () => {
  const { verifier, challenge } = await pkcePair()
  assert.match(verifier, /^[A-Za-z0-9_-]{43,128}$/)
  assert.equal(challenge, createHash('sha256').update(verifier).digest('base64url'))
})

test('live server (MAJAN_URL)', { skip: !process.env.MAJAN_URL }, async () => {
  const majan = createClient({ url: process.env.MAJAN_URL })
  const posts = await majan.items('posts').list({ fields: ['id', 'title', 'status'], limit: 3 })
  assert.ok(posts.data.length > 0)
  assert.ok(posts.data.every((p) => p.status === 'published'), 'public policy only exposes published posts')
  const time = await majan.endpoint('GET', '/time')
  assert.equal(time.data.caller, 'public')
  await assert.rejects(majan.items('authors').list(), (e) => e.status === 403)
})

test('subscribe parses change events and filters collections', async () => {
  const body = 'event: ready\ndata: {}\n\nevent: items\ndata: {"collection":"posts","action":"create","keys":[3]}\n\nevent: items\ndata: {"collection":"other","action":"delete","keys":[]}\n\n'
  let seen
  const fetch = async (url, init) => {
    seen = { url: new URL(url), init }
    return new Response(body, { status: 200, headers: { 'content-type': 'text/event-stream' } })
  }
  const majan = createClient({ url: 'http://majan.test', token: 'tok', fetch })
  const events = []
  const sub = majan.subscribe((e) => events.push(e), { collections: ['posts'], transport: 'sse' })
  await new Promise((r) => setTimeout(r, 50))
  sub.close()
  assert.equal(seen.url.pathname, '/api/v1/realtime')
  assert.equal(seen.init.headers.Authorization, 'Bearer tok')
  assert.deepEqual(events, [{ collection: 'posts', action: 'create', keys: [3] }])
})

test('email sign-up, links and codes', async () => {
  const { fetch, calls } = stub([[202, { sent: true }], [200, { token: 'v', expires_in: 60, user: { id: 2 } }], [202, { sent: true }], [200, { token: 'c', expires_in: 60, user: { id: 2 } }]])
  const majan = createClient({ url: 'http://majan.test', fetch })
  await majan.auth.register('a@b.co', 'secret-pw', { redirect: 'https://app.test/auth' })
  assert.equal(calls[0].url.pathname, '/api/v1/auth/register')
  assert.deepEqual(JSON.parse(calls[0].init.body), { email: 'a@b.co', password: 'secret-pw', redirect: 'https://app.test/auth' })
  const link = readEmailLink('#majan_type=verify&majan_token=abc')
  assert.deepEqual(link, { type: 'verify', token: 'abc' })
  await majan.auth.verifyEmail(link.token)
  await majan.auth.emailCode.send('a@b.co')
  await majan.auth.emailCode.verify('a@b.co', '123456')
  assert.equal(calls[3].url.pathname, '/api/v1/auth/email-code/verify')
  assert.equal(readEmailLink('#majan_type=evil&majan_token=x'), null)
  assert.equal(readEmailLink(''), null)
})

/** A WebSocket stand-in driven by `server(msg, socket)`. */
function fakeSocket(server, { failOpen = false } = {}) {
  const sockets = []
  class FakeWS {
    constructor(url) {
      this.url = url
      this.readyState = 0
      this.sent = []
      sockets.push(this)
      setTimeout(() => {
        if (failOpen) return this.onclose?.({ code: 1006, reason: '' })
        this.readyState = 1
        this.onopen?.()
      }, 0)
    }
    send(raw) {
      const msg = JSON.parse(raw)
      this.sent.push(msg)
      setTimeout(() => server(msg, this), 0)
    }
    push(msg) {
      this.onmessage?.({ data: JSON.stringify(msg) })
    }
    close(code = 1000, reason = '') {
      this.readyState = 3
      setTimeout(() => this.onclose?.({ code, reason }), 0)
    }
  }
  return { FakeWS, sockets }
}

const tick = (ms = 20) => new Promise((r) => setTimeout(r, ms))

test('subscribe over a WebSocket: token in the first message, filtered subscription', async () => {
  const { FakeWS, sockets } = fakeSocket((msg, ws) => {
    if (msg.type === 'auth') ws.push({ type: 'auth', status: 'ok', connection: 'c1' })
    if (msg.type === 'subscribe') {
      ws.push({ type: 'subscription', uid: msg.uid, event: 'init' })
      ws.push({ type: 'subscription', uid: msg.uid, event: 'items', data: { collection: 'posts', action: 'create', keys: [9] } })
    }
  })
  const majan = createClient({ url: 'https://majan.test', token: 'tok', tenant: 'acme', WebSocket: FakeWS })
  const events = []
  const sub = majan.subscribe((e) => events.push(e), { collections: ['posts'], filter: { status: { _eq: 'live' } } })
  await tick()
  sub.close()
  assert.equal(sockets[0].url, 'wss://majan.test/api/v1/ws')
  assert.deepEqual(sockets[0].sent[0], { type: 'auth', access_token: 'tok', tenant: 'acme' })
  const subMsg = sockets[0].sent.find((m) => m.type === 'subscribe')
  assert.deepEqual([subMsg.collection, subMsg.filter], ['posts', { status: { _eq: 'live' } }])
  assert.deepEqual(events, [{ collection: 'posts', action: 'create', keys: [9] }])
  assert.ok(sockets[0].sent.some((m) => m.type === 'unsubscribe'))
})

test('subscribe falls back to server-sent events when the socket cannot open', async () => {
  const { FakeWS } = fakeSocket(() => {}, { failOpen: true })
  let path
  const fetch = async (url) => {
    path = new URL(url).pathname
    return new Response('event: items\ndata: {"collection":"posts","action":"update","keys":[1]}\n\n', { status: 200 })
  }
  const majan = createClient({ url: 'http://majan.test', fetch, WebSocket: FakeWS })
  const events = []
  const sub = majan.subscribe((e) => events.push(e))
  await tick(60)
  sub.close()
  assert.equal(path, '/api/v1/realtime')
  assert.deepEqual(events, [{ collection: 'posts', action: 'update', keys: [1] }])
})

test('channels: join, broadcast, presence, and a refused session stops', async () => {
  const { FakeWS, sockets } = fakeSocket((msg, ws) => {
    if (msg.type === 'auth') ws.push({ type: 'auth', status: 'ok', connection: 'c1' })
    if (msg.type === 'join') {
      ws.push({ type: 'joined', channel: msg.channel, presence: [{ id: 'c0', sender: { kind: 'user', id: 2 }, state: { n: 'b' } }] })
      ws.push({ type: 'broadcast', channel: msg.channel, event: 'chat', payload: { text: 'hi' }, sender: { kind: 'user', id: 2 } })
      ws.push({ type: 'presence', channel: msg.channel, event: 'leave', member: { id: 'c0', sender: { kind: 'user', id: 2 }, state: null } })
    }
  })
  const majan = createClient({ url: 'http://majan.test', token: 'tok', WebSocket: FakeWS })
  const seen = []
  const room = majan.channel('room.1', {
    onSync: (m) => seen.push(['sync', m.length]),
    onBroadcast: (event, payload, sender) => seen.push(['broadcast', event, payload.text, sender.id]),
    onPresence: (event, member) => seen.push(['presence', event, member.id]),
  })
  await tick()
  room.broadcast('typing', { on: true })
  room.track({ n: 'a' })
  room.leave()
  await tick()
  assert.deepEqual(seen, [['sync', 1], ['broadcast', 'chat', 'hi', 2], ['presence', 'leave', 'c0']])
  const sent = sockets[0].sent.map((m) => m.type)
  assert.deepEqual(sent, ['auth', 'join', 'broadcast', 'presence', 'leave'])

  const refused = fakeSocket((msg, ws) => {
    if (msg.type === 'auth') {
      ws.push({ type: 'auth', status: 'error', error: 'invalid or expired token' })
      ws.close(4401, 'authentication failed')
    }
  })
  const other = createClient({ url: 'http://majan.test', token: 'bad', WebSocket: refused.FakeWS })
  const errors = []
  other.channel('room.1', { onError: (e) => errors.push(e.message) })
  await tick(40)
  assert.deepEqual(errors, ['invalid or expired token'])
  assert.equal(refused.sockets.length, 1, 'no reconnect after a refused session')
})

test('a new token reconnects and keeps subscriptions; a filter never falls back silently', async () => {
  const { FakeWS, sockets } = fakeSocket((msg, ws) => {
    if (msg.type === 'auth') ws.push({ type: 'auth', status: 'ok', connection: 'c' })
  })
  const majan = createClient({ url: 'http://majan.test', token: 'old', WebSocket: FakeWS })
  majan.subscribe(() => {}, { collections: ['posts'] })
  await tick()
  majan.setToken('new')
  await tick()
  assert.equal(sockets.length, 2)
  assert.deepEqual(sockets[1].sent[0], { type: 'auth', access_token: 'new' })
  assert.ok(sockets[1].sent.some((m) => m.type === 'subscribe' && m.collection === 'posts'), 'subscription restored')

  const none = createClient({ url: 'http://majan.test', WebSocket: undefined })
  const saved = globalThis.WebSocket
  globalThis.WebSocket = undefined
  try {
    assert.throws(() => none.subscribe(() => {}, { collections: ['posts'], filter: { id: { _eq: 1 } } }), /needs a WebSocket/)
  } finally {
    globalThis.WebSocket = saved
  }
})

test('writes many items and aggregates', async () => {
  const { fetch, calls } = stub([[201, { data: [{ id: 1 }, { id: 2 }] }], [200, { data: [{ id: 1 }] }], [204, null], [200, { data: [{ label: 'a', value: 2 }] }]])
  const majan = createClient({ url: 'http://majan.test', fetch })
  const posts = majan.items('posts')
  assert.equal((await posts.createMany([{ title: 'a' }, { title: 'b' }])).length, 2)
  assert.deepEqual(JSON.parse(calls[0].init.body), [{ title: 'a' }, { title: 'b' }])
  await posts.updateMany([1], { title: 'x' })
  assert.equal(calls[1].init.method, 'PATCH')
  assert.deepEqual(JSON.parse(calls[1].init.body), { keys: [1], data: { title: 'x' } })
  await posts.deleteMany([1, 2])
  assert.equal(calls[2].url.pathname, '/api/v1/items/posts')
  assert.deepEqual(JSON.parse(calls[2].init.body), { keys: [1, 2] })
  const rows = await posts.aggregate({ aggregate: 'sum', field: 'price', groupBy: 'status', filter: { price: { _gt: 1 } } })
  assert.deepEqual(rows, [{ label: 'a', value: 2 }])
  const u = calls[3].url
  assert.equal(u.pathname, '/api/v1/items/posts/aggregate')
  assert.equal(u.searchParams.get('group_by'), 'status')
  assert.deepEqual(JSON.parse(u.searchParams.get('filter')), { price: { _gt: 1 } })
})

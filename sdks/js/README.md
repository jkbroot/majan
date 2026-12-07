# @majan/sdk

Typed, dependency-free client for the Majan API (browsers and Node 18+).

```ts
import { createClient, readEmailLink } from '@majan/sdk'

const majan = createClient({ url: 'https://cms.example.com' })

type Post = { id: number; title: string; author?: { name: string } }
const { data, meta } = await majan.items<Post>('posts').list({
  fields: ['id', 'title', 'author.name'],
  filter: { _and: [{ status: { _eq: 'published' } }, { author: { name: { _eq: 'Sara' } } }] },
  sort: ['-created_at'],
  limit: 20,
  locale: 'ar',
})

await majan.auth.otp.send('0551234567')
await majan.auth.otp.verify('0551234567', '123456')   // keeps the token on the client
await majan.items('orders').create({ total: 99 })

// Email: sign-up with a confirmation link, reset, and passwordless codes
await majan.auth.register('sara@example.com', password, { redirect: 'https://app.example.com/auth' })
const link = readEmailLink(location.hash)          // { type: 'verify' | 'reset' | 'login', token }
if (link?.type === 'verify') await majan.auth.verifyEmail(link.token)
if (link?.type === 'reset') await majan.auth.password.reset(link.token, newPassword)
if (link?.type === 'login') await majan.auth.emailCode.verifyLink(link.token)
await majan.auth.password.forgot('sara@example.com')
await majan.auth.emailCode.send('sara@example.com')
await majan.auth.emailCode.verify('sara@example.com', '123456')

await majan.endpoint('GET', '/posts/latest', { limit: 5 })   // custom endpoints under /x

const photo = await majan.file(12)
img.src = majan.assetUrl(photo, { width: 400, height: 400, fit: 'cover', format: 'webp' })   // resized; private files are signed

// GraphQL: the same policies as the REST API; nested relations in one request
const { posts } = await majan.graphql<{ posts: Post[] }>(
  'query Latest($n: Int) { posts(sort: ["-created_at"], limit: $n) { id title author { name } } }',
  { n: 5 },
)
```

Types generated from the data model: one interface per collection and a
`Schema` map. Get them with `majan types:generate --out src/majan.d.ts` on the
server, from **Download types** on the panel's data model page, or from
`GET /api/v1/admin/types.ts` (platform admins). Then pass `Schema` to the client:

```ts
import type { Schema } from './majan'

const majan = createClient<Schema>({ url: 'https://cms.example.com' })
const { data } = await majan.items('posts').list()   // data: Post[]
await majan.items('posts').update(1, { title: 'Hi' }) // fields and types checked
majan.items('nope')                                   // compile error: not a collection
```

In the generated types an m2o field is `number | Author` (the item when you ask
for `author.*`), o2m and m2m fields are optional `number[] | Tag[]` (present
only when requested), and a translated field is `string` with `locale: 'ar'` or
an object of translations per locale without it. Without a schema the client
works as before: any collection name, and `items<Post>('posts')` for a type.

Sign-in with OIDC providers or GitHub (configured in `majan.toml`):

```ts
// On the sign-in button
const { url, verifier } = await majan.auth.oauth.start('google', 'https://app.example.com/auth/callback')
sessionStorage.setItem('majan.pkce', verifier)
location.href = url

// On https://app.example.com/auth/callback?code=…
const code = new URLSearchParams(location.search).get('code')!
await majan.auth.oauth.finish(code, sessionStorage.getItem('majan.pkce')!)
```

Passkeys (needs `[passkeys]` in `majan.toml`; runs in the browser):

```ts
await majan.auth.passkeys.register('My laptop')   // signed in: saves a passkey
await majan.auth.passkeys.login()                 // signs in; the browser offers saved passkeys
const keys = await majan.auth.passkeys.list()
await majan.auth.passkeys.remove(keys[0].id)
```

Multi-tenant installs: pass `tenant: 'acme'` to `createClient` (sent as `X-Tenant`).

Use `apiKey` only on servers. Errors are `MajanError` with `status`, `message` and `body`.

## Rich text

Fields with the `rich_text` interface hold a document (JSON), not HTML. `renderRichText` turns one into safe HTML: every text and attribute is escaped, and unknown nodes and unsafe links are dropped.

```ts
import { renderRichText, richTextToPlain } from '@majan/sdk'

const { data } = await majan.items('posts').get(1)
article.innerHTML = renderRichText(data.body, { imageUrl: (src) => `${src}?width=1200` })
const excerpt = richTextToPlain(data.body).slice(0, 160)
```

A `blocks` field is a list of `{ id, type, data }`; render each block by its `type`, and its `rich_text` sub-fields with `renderRichText`.

## Webhooks

Webhooks made in the panel (Flows, "New webhook") and `request` steps with `sign` send
`X-Majan-Timestamp` and `X-Majan-Signature`. Check them against the raw body:

```ts
import { verifyWebhook } from '@majan/sdk'

const ok = await verifyWebhook({
  secret: process.env.MAJAN_WEBHOOK_SECRET!,
  body: rawBody,
  signature: req.headers['x-majan-signature'],
  timestamp: req.headers['x-majan-timestamp'],
})
```

Requests older than five minutes are refused (`toleranceSeconds`).

## Realtime

`subscribe` hears item changes of collections you can read. It opens a
WebSocket (`/api/v1/ws`) and falls back to server-sent events when one cannot
open. Events name what changed; refetch to read the data. With a WebSocket a
`filter` narrows the events to matching rows (evaluated with your access):

```ts
const sub = majan.subscribe((e) => refresh(e.keys), { collections: ['orders'], filter: { status: { _eq: 'new' } } })
sub.close()
```

Channels carry messages between clients without a database write: broadcast
and presence. A channel is closed unless a policy grants it (`read` to join,
`publish` to broadcast and share presence; patterns like `room.*` and
`inbox.{user}`), and channels never cross tenants. The server stamps each
message with its sender.

```ts
const room = majan.channel('room.42', {
  onBroadcast: (event, payload, sender) => console.log(event, payload, sender),
  onPresence: (event, member) => console.log(event, member.state),
  onSync: (members) => console.log(members.length, 'here'),
})
room.broadcast('typing', { on: true })
room.track({ name: 'Sara' })
room.leave()
```

The token goes in the first message, never in the URL. The socket reconnects
on its own and restores subscriptions, channels and presence; it stops when
the session ends (signed out, revoked, or access removed).

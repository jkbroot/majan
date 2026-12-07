/**
 * @majan/sdk: a small, dependency-free client for Majan.
 *
 *   const majan = createClient<Schema>({ url: 'https://cms.example.com' })
 *   const posts = await majan.items('posts').list({
 *     fields: ['id', 'title', 'author.name'],
 *     filter: { status: { _eq: 'published' } },
 *     sort: ['-created_at'],
 *     locale: 'ar',
 *   })
 */

import { type Channel, type ChannelHandlers, RealtimeSocket } from './realtime.js'

export type Primitive = string | number | boolean | null

/** The Majan filter language. */
export type FieldOps = {
  _eq?: Primitive
  _neq?: Primitive
  _lt?: Primitive
  _lte?: Primitive
  _gt?: Primitive
  _gte?: Primitive
  _in?: Primitive[]
  _nin?: Primitive[]
  _null?: true
  _nnull?: true
  _contains?: string
  _starts_with?: string
  /** Geo point fields: within `km` of a point (great-circle distance). */
  _within_radius?: { lat: number; lng: number; km: number }
  /** Geo point fields: inside a box; `west` above `east` crosses the antimeridian. */
  _within_box?: { south: number; west: number; north: number; east: number }
}
export type Filter =
  | { _and: Filter[] }
  | { _or: Filter[] }
  | { [field: string]: FieldOps | Filter | { _some: Filter } | { _none: Filter } }

export interface Query {
  /** Field names; use `relation.field` or `relation.*` for related items. */
  fields?: string[]
  filter?: Filter
  /** Field names; `-field` sorts descending. */
  sort?: string[]
  limit?: number
  offset?: number
  search?: string
  /** Resolve translated fields in this locale, or `*` for every translation. */
  locale?: string
}

export interface ListResult<T> {
  data: T[]
  meta: { total: number | null }
}

export interface ClientOptions {
  /** Base URL of the Majan server, without `/api/v1`. */
  url: string
  /** A user token (Majan or external JWT) sent as `Authorization: Bearer`. */
  token?: string | null
  /** A server-to-server key sent as `X-Api-Key`. Never use it in browsers. */
  apiKey?: string
  /** Tenant slug for multi-tenant installs (sent as `X-Tenant`). */
  tenant?: string
  fetch?: typeof fetch
  /** For runtimes without a global `WebSocket` (realtime falls back to server-sent events). */
  WebSocket?: typeof WebSocket
}

/** A sign-in provider configured on the server. */
export interface OAuthProvider {
  id: string
  label: string
  kind: 'oidc' | 'github'
}

/** Keep `verifier` until the app is opened again at `redirectUri` (e.g. in sessionStorage). */
export interface OAuthStart {
  url: string
  verifier: string
}

function base64url(bytes: Uint8Array): string {
  let s = ''
  for (const b of bytes) s += String.fromCharCode(b)
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

function unbase64url(s: string): Uint8Array {
  const b = atob(s.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat((4 - (s.length % 4)) % 4))
  return Uint8Array.from(b, (c) => c.charCodeAt(0))
}

const b64 = (buf: ArrayBuffer | ArrayBufferView | null | undefined): string | undefined =>
  buf == null ? undefined : base64url(buf instanceof ArrayBuffer ? new Uint8Array(buf) : new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength))

/** The part of `navigator.credentials` passkeys need (injectable for tests). */
export interface CredentialsContainerLike {
  create(options: { publicKey: unknown }): Promise<unknown>
  get(options: { publicKey: unknown }): Promise<unknown>
}

/** A passkey saved for the signed-in user. */
export interface PasskeyInfo {
  id: number
  name: string | null
  backed_up: boolean
  last_used_at: string | null
  created_at: string
}

type Json = Record<string, any>

/** The JSON a browser sends for a `PublicKeyCredential` (what `toJSON()` gives). */
function credentialJson(cred: any): Json {
  const r = cred.response
  const response: Json = { clientDataJSON: b64(r.clientDataJSON) }
  if (r.attestationObject) response.attestationObject = b64(r.attestationObject)
  if (r.authenticatorData) response.authenticatorData = b64(r.authenticatorData)
  if (r.signature) response.signature = b64(r.signature)
  if (r.userHandle) response.userHandle = b64(r.userHandle)
  return { id: cred.id, rawId: b64(cred.rawId) ?? cred.id, type: cred.type ?? 'public-key', response }
}

function creationOptions(o: Json): Json {
  return {
    ...o,
    challenge: unbase64url(o.challenge),
    user: { ...o.user, id: unbase64url(o.user.id) },
    excludeCredentials: (o.excludeCredentials ?? []).map((c: Json) => ({ ...c, id: unbase64url(c.id) })),
  }
}

function requestOptions(o: Json): Json {
  return { ...o, challenge: unbase64url(o.challenge), allowCredentials: (o.allowCredentials ?? []).map((c: Json) => ({ ...c, id: unbase64url(c.id) })) }
}

function browserCredentials(): CredentialsContainerLike {
  const c = (globalThis as any).navigator?.credentials
  if (!c) throw new Error('passkeys need a browser with WebAuthn (navigator.credentials)')
  return c
}

/** A PKCE verifier and its S256 challenge (Web Crypto: browsers and Node 18+). */
export async function pkcePair(): Promise<{ verifier: string; challenge: string }> {
  const verifier = base64url(crypto.getRandomValues(new Uint8Array(48)))
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier))
  return { verifier, challenge: base64url(new Uint8Array(digest)) }
}

/** A change announced by `subscribe`; refetch to read the new data. */
export interface ChangeEvent {
  collection: string
  action: 'create' | 'update' | 'delete'
  /** Changed ids; empty when your read access is row-filtered or the batch was large. */
  keys: number[]
}

export interface Subscription {
  close(): void
}

/** An error answered by Majan. */
export class MajanError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly body: unknown,
  ) {
    super(message)
    this.name = 'MajanError'
  }
}

export interface AuthResult<U = Record<string, unknown>> {
  token: string
  expires_in: number
  user: U
}

export interface FileInfo {
  id: number
  original_name: string
  content_type: string
  size: number
  visibility: 'public' | 'private'
  url: string
  /** Base path for resized copies of raster images (signed when needed); null for other files. */
  asset: string | null
  /** Focal point kept in view by `fit: 'cover'`, as fractions of width and height. */
  focal_x?: number | null
  focal_y?: number | null
}

/** Options for `assetUrl`. The server never enlarges an image. */
export interface AssetOptions {
  width?: number
  height?: number
  /** `cover` crops to fill width × height around the file's focal point; `contain` (default) fits inside. */
  fit?: 'cover' | 'contain'
  format?: 'jpeg' | 'png' | 'webp'
  /** 1–100, JPEG only. */
  quality?: number
  /** A preset named in the system settings (`thumb`), instead of the options above. */
  key?: string
}

type Method = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'

/** One entry of a GraphQL response's `errors`. `extensions.status` is the HTTP status of the rule that failed. */
export interface GraphqlError {
  message: string
  path?: (string | number)[]
  extensions?: { code?: string; status?: number }
}

function toSearch(q: Query = {}): URLSearchParams {
  const p = new URLSearchParams()
  if (q.fields?.length) p.set('fields', q.fields.join(','))
  if (q.filter) p.set('filter', JSON.stringify(q.filter))
  if (q.sort?.length) p.set('sort', q.sort.join(','))
  if (q.limit !== undefined) p.set('limit', String(q.limit))
  if (q.offset !== undefined) p.set('offset', String(q.offset))
  if (q.search) p.set('search', q.search)
  if (q.locale) p.set('locale', q.locale)
  return p
}

/** CRUD calls on one collection, as returned by `items()`. */
export interface ItemsApi<T> {
  list(q?: Query): Promise<ListResult<T>>
  get(id: number, q?: Pick<Query, 'fields' | 'locale'>): Promise<T>
  create(data: Partial<T>): Promise<T>
  update(id: number, data: Partial<T>): Promise<T>
  delete(id: number): Promise<void>
  /** Up to 100 items in one transaction: all are created or none. */
  createMany(items: Partial<T>[]): Promise<T[]>
  /** The same change on every listed item, all or nothing. */
  updateMany(keys: number[], data: Partial<T>): Promise<T[]>
  /** Deletes every listed item, all or nothing. */
  deleteMany(keys: number[]): Promise<void>
  /** Count, sum, avg, min or max, optionally per group or time bucket, within the caller's read scope. */
  aggregate(q?: AggregateQuery): Promise<AggregateRow[]>
  /**
   * The item's workflow state and the transitions the caller may take.
   * Take one with `update(id, { [field]: to })`.
   */
  workflow(id: number): Promise<WorkflowInfo>
}

export interface WorkflowInfo {
  field: string
  state: string
  /** Locked items cannot be edited until a transition moves them out. */
  locked: boolean
  transitions: { to: string; labels?: Record<string, string> }[]
}

export interface AggregateQuery {
  aggregate?: 'count' | 'sum' | 'avg' | 'min' | 'max'
  /** Required for everything but `count`. */
  field?: string
  groupBy?: string
  timeBucket?: 'hour' | 'day' | 'week' | 'month' | 'year'
  filter?: Record<string, unknown>
  limit?: number
}

export interface AggregateRow {
  label: string | number | boolean | null
  value: number | string | null
}

/** Any collection map; the default when no schema is given. */
export type AnySchema = Record<string, any>

/** True when `S` names its collections (a generated `Schema`), not any string. */
type Typed<S> = string extends keyof S ? false : true

/** The item type of collection `K`; `Record<string, unknown>` without a schema. */
export type ItemOf<S, K extends keyof S> = Typed<S> extends true ? S[K] : Record<string, unknown>

/** Collection names `items()` accepts: any with no schema, the schema's otherwise. */
export type CollectionName<S> = Typed<S> extends true ? keyof S & string : string

export class MajanClient<S extends object = AnySchema> {
  private token: string | null
  private socket: RealtimeSocket | null = null

  constructor(private readonly options: ClientOptions) {
    this.token = options.token ?? null
  }

  /** Uses a user token from now on (after `auth.login` this is done for you). */
  setToken(token: string | null): void {
    this.token = token
    // A connection keeps its account: reconnect with the new token and keep
    // every subscription and channel.
    this.socket?.reconnect()
  }

  /** The shared WebSocket (opened on first use). */
  realtime(): RealtimeSocket {
    if (!this.socket) {
      this.socket = new RealtimeSocket({
        url: this.options.url,
        token: () => this.token,
        tenant: this.options.tenant,
        WebSocket: this.options.WebSocket,
      })
    }
    return this.socket
  }

  /**
   * Joins a WebSocket channel for broadcast and presence between clients.
   * Channels are closed unless a policy grants them (read to join, publish
   * to broadcast and track presence); they never cross tenants.
   *
   *   const room = majan.channel('room.42', { onBroadcast: (event, payload, sender) => ... })
   *   room.broadcast('typing', { on: true })
   *   room.track({ name: 'Sara' })
   */
  channel<P = unknown, St = unknown>(name: string, handlers: ChannelHandlers<P, St> = {}): Channel<P, St> {
    const socket = this.realtime()
    const channel = socket.channel<P, St>(name, handlers)
    socket.connect().catch((e) => handlers.onError?.(e instanceof Error ? e : new Error(String(e))))
    return channel
  }

  async request<T>(method: Method, path: string, init: { query?: URLSearchParams; body?: unknown; headers?: Record<string, string> } = {}): Promise<T> {
    const url = new URL(`/api/v1${path}`, this.options.url)
    init.query?.forEach((v, k) => url.searchParams.set(k, v))
    const headers: Record<string, string> = { Accept: 'application/json', ...init.headers }
    if (init.body !== undefined) headers['Content-Type'] = 'application/json'
    if (this.token) headers.Authorization = `Bearer ${this.token}`
    else if (this.options.apiKey) headers['X-Api-Key'] = this.options.apiKey
    if (this.options.tenant) headers['X-Tenant'] = this.options.tenant
    const res = await (this.options.fetch ?? fetch)(url, {
      method,
      headers,
      body: init.body === undefined ? undefined : JSON.stringify(init.body),
    })
    if (res.status === 204) return undefined as T
    const text = await res.text()
    let body: unknown = text
    try {
      body = text ? JSON.parse(text) : null
    } catch {
      /* not JSON */
    }
    if (!res.ok) {
      const message = (body as { message?: string } | null)?.message ?? res.statusText
      throw new MajanError(message, res.status, body)
    }
    return body as T
  }

  /**
   * Reads the item (or draft) behind a live preview token, the `{{token}}`
   * of the collection's preview URL. The token lives 30 minutes and reads
   * that one item as the admin who opened the preview.
   *
   *   const { data } = await majan.preview<Post>(url.searchParams.get('preview')!)
   */
  preview<T = Record<string, unknown>>(token: string, q: { fields?: string[]; locale?: string } = {}): Promise<{ collection: string; id: number; data: T; version: string | null }> {
    const query = new URLSearchParams()
    if (q.fields?.length) query.set('fields', q.fields.join(','))
    if (q.locale) query.set('locale', q.locale)
    return this.request('GET', '/preview', { query, headers: { 'X-Majan-Preview': token } })
  }

  /**
   * CRUD on a collection. With a client made by `createClient<Schema>()`
   * (types from `majan types:generate`), the item type follows the name;
   * otherwise pass it yourself: `items<Post>('posts')`.
   */
  items<K extends keyof S & string>(collection: K): ItemsApi<ItemOf<S, K>>
  items<T extends object = Record<string, unknown>>(collection: CollectionName<S>): ItemsApi<T>
  items<T>(collection: string): ItemsApi<T> {
    if (!/^[a-z_][a-z0-9_]*$/.test(collection)) throw new Error(`invalid collection name: ${collection}`)
    const base = `/items/${collection}`
    return {
      list: (q?: Query) => this.request<ListResult<T>>('GET', base, { query: toSearch(q) }),
      get: (id: number, q?: Pick<Query, 'fields' | 'locale'>) =>
        this.request<{ data: T }>('GET', `${base}/${id}`, { query: toSearch(q) }).then((r) => r.data),
      create: (data: Partial<T>) => this.request<{ data: T }>('POST', base, { body: data }).then((r) => r.data),
      update: (id: number, data: Partial<T>) => this.request<{ data: T }>('PATCH', `${base}/${id}`, { body: data }).then((r) => r.data),
      delete: (id: number) => this.request<void>('DELETE', `${base}/${id}`),
      createMany: (items: Partial<T>[]) => this.request<{ data: T[] }>('POST', base, { body: items }).then((r) => r.data),
      updateMany: (keys: number[], data: Partial<T>) => this.request<{ data: T[] }>('PATCH', base, { body: { keys, data } }).then((r) => r.data),
      deleteMany: (keys: number[]) => this.request<void>('DELETE', base, { body: { keys } }),
      aggregate: (q: AggregateQuery = {}) => {
        const query = new URLSearchParams()
        query.set('aggregate', q.aggregate ?? 'count')
        if (q.field) query.set('field', q.field)
        if (q.groupBy) query.set('group_by', q.groupBy)
        if (q.timeBucket) query.set('time_bucket', q.timeBucket)
        if (q.filter) query.set('filter', JSON.stringify(q.filter))
        if (q.limit !== undefined) query.set('limit', String(q.limit))
        return this.request<{ data: AggregateRow[] }>('GET', `${base}/aggregate`, { query }).then((r) => r.data)
      },
      workflow: (id: number) => this.request<{ data: WorkflowInfo }>('GET', `${base}/${id}/workflow`).then((r) => r.data),
    }
  }

  /** App user sign-in. Successful calls keep the token on this client. */
  get auth() {
    const keep = <U>(r: AuthResult<U>) => {
      this.token = r.token
      return r
    }
    return {
      login: <U = Record<string, unknown>>(email: string, password: string) =>
        this.request<AuthResult<U>>('POST', '/auth/login', { body: { email, password } }).then(keep),
      /**
       * Email sign-up: the account stays inactive until `verify` gets the
       * token from the confirmation email (the link's `#majan_token=`, see
       * `readEmailLink`). Answers the same whether or not the address is known.
       */
      register: (email: string, password: string, options: { name?: string; redirect?: string } = {}) =>
        this.request<{ sent: boolean }>('POST', '/auth/register', { body: { email, password, ...options } }),
      verifyEmail: <U = Record<string, unknown>>(token: string) =>
        this.request<AuthResult<U>>('POST', '/auth/email/verify', { body: { token } }).then(keep),
      password: {
        forgot: (email: string, options: { redirect?: string } = {}) =>
          this.request<{ sent: boolean }>('POST', '/auth/password/forgot', { body: { email, ...options } }),
        /** Sets the new password and ends every session of the account. */
        reset: (token: string, password: string) =>
          this.request<{ reset: boolean }>('POST', '/auth/password/reset', { body: { token, password } }),
      },
      /** Passwordless sign-in: a six-digit code, or the link's token. */
      emailCode: {
        send: (email: string, options: { redirect?: string } = {}) =>
          this.request<{ sent: boolean }>('POST', '/auth/email-code/send', { body: { email, ...options } }),
        verify: <U = Record<string, unknown>>(email: string, code: string) =>
          this.request<AuthResult<U>>('POST', '/auth/email-code/verify', { body: { email, code } }).then(keep),
        verifyLink: <U = Record<string, unknown>>(token: string) =>
          this.request<AuthResult<U>>('POST', '/auth/email-code/verify', { body: { token } }).then(keep),
      },
      otp: {
        send: (phone: string) => this.request<{ sent: boolean; expires_in: number }>('POST', '/auth/otp/send', { body: { phone } }),
        verify: <U = Record<string, unknown>>(phone: string, code: string) =>
          this.request<AuthResult<U>>('POST', '/auth/otp/verify', { body: { phone, code } }).then(keep),
      },
      /**
       * Sign-in with an OIDC provider or GitHub: `start` gives the URL to open;
       * the provider returns the browser to `redirectUri?code=…`, then `finish`
       * trades that code (with the kept verifier) for a session.
       */
      oauth: {
        providers: () => this.request<{ data: OAuthProvider[] }>('GET', '/auth/oauth/providers').then((r) => r.data),
        start: async (provider: string, redirectUri: string, state?: string): Promise<OAuthStart> => {
          if (!/^[a-z_][a-z0-9_]*$/.test(provider)) throw new Error(`invalid provider: ${provider}`)
          const { verifier, challenge } = await pkcePair()
          const r = await this.request<{ data: { url: string } }>('POST', `/auth/oauth/${provider}/start`, {
            body: { redirect_uri: redirectUri, code_challenge: challenge, state },
          })
          return { url: r.data.url, verifier }
        },
        finish: <U = Record<string, unknown>>(code: string, verifier: string) =>
          this.request<AuthResult<U>>('POST', '/auth/oauth/exchange', { body: { code, code_verifier: verifier } }).then(keep),
      },
      /**
       * Passkeys (WebAuthn). `register` and `list`/`remove` need a signed-in
       * user; `login` needs nothing: the browser offers the saved passkeys.
       */
      passkeys: {
        register: async (name?: string, credentials: CredentialsContainerLike = browserCredentials()) => {
          const o = await this.request<{ data: Json }>('POST', '/auth/passkeys/register/options', { body: {} })
          const cred = await credentials.create({ publicKey: creationOptions(o.data) })
          if (!cred) throw new Error('passkey registration was cancelled')
          const r = await this.request<{ data: { id: number; name: string | null; backed_up: boolean } }>('POST', '/auth/passkeys/register', {
            body: { ...credentialJson(cred), name },
          })
          return r.data
        },
        login: async <U = Record<string, unknown>>(credentials: CredentialsContainerLike = browserCredentials()) => {
          const o = await this.request<{ data: Json }>('POST', '/auth/passkeys/login/options', { body: {} })
          const cred = await credentials.get({ publicKey: requestOptions(o.data) })
          if (!cred) throw new Error('passkey sign-in was cancelled')
          return this.request<AuthResult<U>>('POST', '/auth/passkeys/login', { body: credentialJson(cred) }).then(keep)
        },
        list: () => this.request<{ data: PasskeyInfo[] }>('GET', '/auth/passkeys').then((r) => r.data),
        remove: (id: number) => this.request<void>('DELETE', `/auth/passkeys/${Number(id)}`),
      },
      me: <U = Record<string, unknown>>() => this.request<U>('GET', '/auth/me'),
      logout: () => {
        this.token = null
      },
    }
  }

  /** File metadata and a URL (signed when the file is private). */
  file(id: number): Promise<FileInfo> {
    return this.request<{ data: FileInfo }>('GET', `/files/${id}`).then((r) => r.data)
  }

  /**
   * Absolute URL of a resized copy, usable in `<img src>` (private files carry
   * a signature, so no token is needed). Falls back to `file.url` for files
   * that cannot be resized, such as SVG or PDF.
   */
  assetUrl(file: Pick<FileInfo, 'asset' | 'url'>, options: AssetOptions = {}): string {
    if (!file.asset) return new URL(file.url, this.options.url).href
    const url = new URL(file.asset, this.options.url)
    for (const [k, v] of Object.entries(options)) if (v !== undefined) url.searchParams.set(k, String(v))
    return url.href
  }

  /**
   * Listens for changes to collections you can read (server-sent events),
   * reconnecting on its own. Events name what changed, never the data, so
   * refetch what you show. Uses the user token (or the public role without one).
   */
  subscribe(
    onChange: (e: ChangeEvent) => void,
    options: {
      collections?: string[]
      /** WebSocket only: hear only rows matching this filter (one collection). */
      filter?: Record<string, unknown>
      /** `auto` (default) tries a WebSocket first and falls back to server-sent events. */
      transport?: 'auto' | 'websocket' | 'sse'
      onError?: (e: unknown) => void
    } = {},
  ): Subscription {
    const transport = options.transport ?? (options.filter ? 'websocket' : 'auto')
    const socket = transport !== 'sse' && RealtimeSocket.available({ WebSocket: this.options.WebSocket })
    // Server-sent events cannot filter: never drop a filter silently.
    if (options.filter && !socket) throw new Error('a subscription filter needs a WebSocket (pass `WebSocket` in the client options)')
    if (socket) return this.subscribeSocket(onChange, options, transport === 'auto')
    return this.subscribeSse(onChange, options)
  }

  private subscribeSocket(
    onChange: (e: ChangeEvent) => void,
    options: { collections?: string[]; filter?: Record<string, unknown>; onError?: (e: unknown) => void },
    fallback: boolean,
  ): Subscription {
    if (options.filter && options.collections?.length !== 1) throw new Error('a filter needs exactly one collection')
    const socket = this.realtime()
    const listen = (msg: any) => {
      if (msg.event === 'items' && msg.data) onChange(msg.data as ChangeEvent)
      else if (msg.event === 'error') options.onError?.(new Error(msg.error))
    }
    let subs = (options.collections ?? [undefined]).map((collection) =>
      socket.subscribe(listen, { collection, filter: options.filter }),
    )
    let sse: Subscription | null = null
    let closed = false
    socket.connect().catch((e) => {
      if (closed) return
      subs.forEach((s) => s.close())
      subs = []
      if (fallback) sse = this.subscribeSse(onChange, options)
      else options.onError?.(e)
    })
    return {
      close: () => {
        closed = true
        subs.forEach((s) => s.close())
        sse?.close()
      },
    }
  }

  private subscribeSse(onChange: (e: ChangeEvent) => void, options: { collections?: string[]; onError?: (e: unknown) => void }): Subscription {
    const wanted = options.collections ? new Set(options.collections) : null
    const abort = new AbortController()
    let retry = 0
    const loop = async () => {
      while (!abort.signal.aborted) {
        try {
          const headers: Record<string, string> = { Accept: 'text/event-stream' }
          if (this.token) headers.Authorization = `Bearer ${this.token}`
          if (this.options.tenant) headers['X-Tenant'] = this.options.tenant
          const res = await (this.options.fetch ?? fetch)(new URL('/api/v1/realtime', this.options.url), { headers, signal: abort.signal })
          if (!res.ok || !res.body) throw new MajanError(res.statusText || 'realtime unavailable', res.status, null)
          const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
          let buffer = ''
          for (;;) {
            const { value, done } = await reader.read()
            if (done) break
            buffer += value
            const parts = buffer.split(/\r?\n\r?\n/)
            buffer = parts.pop() ?? ''
            for (const block of parts) {
              const name = /^event: ?(.*)$/m.exec(block)?.[1]
              const data = [...block.matchAll(/^data: ?(.*)$/gm)].map((m) => m[1]).join('\n')
              if (name === 'ready') retry = 0
              if (name !== 'items' || !data) continue
              const e = JSON.parse(data) as ChangeEvent
              if (!wanted || wanted.has(e.collection)) onChange(e)
            }
          }
        } catch (e) {
          if (abort.signal.aborted) return
          options.onError?.(e)
          // Signed out or nothing readable: stop instead of hammering the server.
          if (e instanceof MajanError && (e.status === 401 || e.status === 403)) return
          retry += 1
        }
        await new Promise((r) => setTimeout(r, Math.min(30_000, 1000 * 2 ** retry)))
      }
    }
    void loop()
    return { close: () => abort.abort() }
  }

  /**
   * Runs a GraphQL query or mutation as the current user (or the public role).
   * Resolves with `data`; any error rejects with an `MajanError` whose status
   * comes from the first error and whose `body` is the whole response.
   */
  async graphql<T = Record<string, unknown>>(query: string, variables?: Record<string, unknown>, operationName?: string): Promise<T> {
    const res = await this.request<{ data?: T | null; errors?: GraphqlError[] }>('POST', '/graphql', {
      body: { query, variables, operationName },
    })
    const first = res.errors?.[0]
    if (first) throw new MajanError(first.message, first.extensions?.status ?? 400, res)
    return res.data as T
  }

  /** Calls a custom endpoint defined in Majan (served under `/x`). */
  endpoint<R = unknown>(method: Method, path: string, data?: Record<string, unknown>): Promise<R> {
    const p = `/x/${path.replace(/^\/+/, '')}`
    if (method === 'GET') {
      const q = new URLSearchParams()
      for (const [k, v] of Object.entries(data ?? {})) if (v !== undefined && v !== null) q.set(k, String(v))
      return this.request<R>('GET', p, { query: q })
    }
    return this.request<R>(method, p, { body: data ?? {} })
  }
}

/**
 * A client. Pass the `Schema` generated by `majan types:generate` (or
 * `GET /api/v1/admin/types.ts`) to type `items()` by collection name:
 *
 *   import type { Schema } from './majan'
 *   const majan = createClient<Schema>({ url })
 *   const posts = await majan.items('posts').list() // ListResult<Post>
 */
export function createClient<S extends object = AnySchema>(options: ClientOptions): MajanClient<S> {
  return new MajanClient<S>(options)
}

/** What an email link carries in its fragment (`#majan_type=…&majan_token=…`), or null. */
export function readEmailLink(hash: string): { type: 'verify' | 'reset' | 'login'; token: string } | null {
  const p = new URLSearchParams(hash.replace(/^#/, ''))
  const type = p.get('majan_type')
  const token = p.get('majan_token')
  if (!token || (type !== 'verify' && type !== 'reset' && type !== 'login')) return null
  return { type, token }
}

export { RealtimeSocket, type Channel, type ChannelHandlers, type Member, type Sender } from './realtime.js'
export { editable, enableVisualEditing, type VisualEditingOptions } from './preview.js'
export { renderRichText, richTextToPlain, type RenderOptions, type RichTextNode } from './richtext.js'
export { signWebhook, verifyWebhook, type VerifyWebhookOptions } from './webhook.js'

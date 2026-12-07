// The host side of the panel extension bridge: what a sandboxed extension
// frame may ask of the panel. Pure and import-free (and free of enums and
// parameter properties) so `node --test scripts/extensions-bridge.test.ts`
// runs it as it is. The frame is untrusted: every message is a structured
// clone of anything, so each field is checked before use. Messages come only
// over the MessagePort the host hands the frame with `init` on its first load;
// window messages are never read.

export type ExtensionKind = 'interface' | 'layout' | 'module'
export type Method = 'GET' | 'POST' | 'PATCH' | 'DELETE'
export type Tone = 'info' | 'success' | 'warning' | 'danger'

/** Collections an extension may read and write (`write` implies read, `*` is any). */
export interface Access {
  read: string[]
  write: string[]
}

export type QueryValue = string | number
export type FrameMessage =
  | { type: 'ready' }
  | { type: 'resize'; height: number }
  | { type: 'set_value'; value: unknown }
  | { type: 'request'; id: string | number; method: string; path: string; query?: unknown; body?: unknown }
  | { type: 'navigate'; to: string }
  | { type: 'notify'; text: string; tone: Tone }

export interface Reply {
  status: number
  body: unknown
}

export const MAX_BYTES = 1024 * 1024
export const MAX_IN_FLIGHT = 8
export const MAX_PER_MINUTE = 120
export const MIN_HEIGHT = 24
export const MAX_HEIGHT = 4000
export const MAX_NOTIFY = 200
export const MAX_MESSAGES_PER_SECOND = 50
const MAX_PATH = 2048
const TONES: Tone[] = ['info', 'success', 'warning', 'danger']
const METHODS: Method[] = ['GET', 'POST', 'PATCH', 'DELETE']
const COLLECTION = /^[A-Za-z_][A-Za-z0-9_]{0,62}$/
const SEGMENT = /^[A-Za-z0-9_\-.~]+$/

export const NOT_ALLOWED: Reply = { status: 403, body: { message: 'not allowed for this extension' } }

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v)

/** A frame message with every field of its type checked, or null. */
export function parseMessage(data: unknown): FrameMessage | null {
  if (!isObject(data) || data.majan !== 1 || typeof data.type !== 'string') return null
  switch (data.type) {
    case 'ready':
      return { type: 'ready' }
    case 'resize':
      return typeof data.height === 'number' && Number.isFinite(data.height) ? { type: 'resize', height: data.height } : null
    case 'set_value':
      return { type: 'set_value', value: data.value }
    case 'request': {
      const id = data.id
      if (!((typeof id === 'string' && id.length <= 64) || (typeof id === 'number' && Number.isFinite(id)))) return null
      if (typeof data.method !== 'string' || typeof data.path !== 'string') return null
      return { type: 'request', id, method: data.method, path: data.path, query: data.query, body: data.body }
    }
    case 'navigate':
      return typeof data.to === 'string' ? { type: 'navigate', to: data.to } : null
    case 'notify': {
      if (typeof data.text !== 'string') return null
      const tone = TONES.includes(data.tone as Tone) ? (data.tone as Tone) : 'info'
      return { type: 'notify', text: data.text, tone }
    }
    default:
      return null
  }
}

/**
 * The segments of a panel or API path, or null when the path is not plain.
 * Refused: anything but a leading `/`, `//`, `..` or `.`, a scheme or host,
 * a backslash, NUL or other control or space characters, `?`, `#`, any `%`
 * (so percent-decoding can never change a segment), empty segments, and any
 * path the URL parser would rewrite.
 */
export function pathSegments(path: string): string[] | null {
  if (typeof path !== 'string' || path.length < 2 || path.length > MAX_PATH || path[0] !== '/') return null
  if (path.includes('//') || path.includes('\\') || path.includes('%') || path.includes(':')) return null
  if (/[\u0000- \u007f-\u009f?#]/.test(path)) return null
  const segments = path.slice(1).split('/')
  for (const s of segments) {
    if (!s || s === '.' || s === '..' || !SEGMENT.test(s)) return null
  }
  // Last guard: the path must reach the URL parser unchanged.
  try {
    if (new URL(`/api/v1${path}`, 'http://majan.invalid').pathname !== `/api/v1${path}`) return null
  } catch {
    return null
  }
  return segments
}

/**
 * System collections (`majan_*`) are never an extension's to touch: `*` does
 * not reach them and an explicit name is refused too.
 */
const system = (c: string) => c.toLowerCase().startsWith('majan_')
export const canWrite = (access: Access, c: string) => !system(c) && (access.write.includes(c) || access.write.includes('*'))
export const canRead = (access: Access, c: string) =>
  !system(c) && (access.read.includes(c) || access.read.includes('*') || canWrite(access, c))

/** Bytes of a string in UTF-8. */
export const utf8Bytes = (text: string) => new TextEncoder().encode(text).length

/**
 * A value as plain JSON: serialized once, size checked, and parsed back so
 * nothing but JSON data (no Map, Date or Blob from a structured clone) goes on.
 */
export function toJson(value: unknown, max = MAX_BYTES): { ok: true; value: unknown; text: string } | { ok: false } {
  let text: string | undefined
  try {
    text = JSON.stringify(value)
  } catch {
    return { ok: false }
  }
  if (text === undefined || utf8Bytes(text) > max) return { ok: false }
  return { ok: true, value: JSON.parse(text) as unknown, text }
}

// Comparison operators of `majan_core::filter` that stay on the collection's
// own fields. `_some` and `_none` descend into related collections.
const COMPARE = ['_eq', '_neq', '_gt', '_gte', '_lt', '_lte', '_in', '_nin', '_null', '_nnull', '_contains', '_starts_with', '_regex', '_within_radius', '_within_box']
const FIELD = /^[A-Za-z_][A-Za-z0-9_]{0,62}$/
const MAX_FILTER_DEPTH = 8

/**
 * A filter on the collection's own fields only: `_and` / `_or` lists, and
 * fields whose value is an object of comparison operators. Dotted paths,
 * nested field objects (relational filters) and `_some` / `_none` would read
 * related collections outside the extension's access, so they are refused.
 */
export function ownFilter(filter: unknown, depth = 0): boolean {
  if (!isObject(filter) || depth > MAX_FILTER_DEPTH) return false
  for (const [key, value] of Object.entries(filter)) {
    if (key === '_and' || key === '_or') {
      if (!Array.isArray(value) || !value.every((v) => ownFilter(v, depth + 1))) return false
    } else if (!FIELD.test(key) || key.startsWith('_')) {
      return false
    } else if (!isObject(value) || !Object.keys(value).length || !Object.keys(value).every((op) => COMPARE.includes(op))) {
      return false
    }
  }
  return true
}

/** A comma list of plain field names (`-` allowed for sort, `*` for fields). */
const fieldList = (v: string, kind: 'fields' | 'sort' | 'name') =>
  v.split(',').map((x) => x.trim()).every((x) =>
    (kind === 'fields' && x === '*') || FIELD.test(kind === 'sort' && x.startsWith('-') ? x.slice(1) : x))

// Query keys each read route takes (`ListParams` and `AggregateParams` in
// the server's items handler).
const LIST_KEYS = ['fields', 'sort', 'limit', 'offset', 'search', 'filter', 'locale']
const AGGREGATE_KEYS = ['aggregate', 'field', 'group_by', 'time_bucket', 'filter', 'limit']

/**
 * The query of a read, checked key by key: only the route's keys, plain
 * field names in `fields`, `sort`, `field` and `group_by` (no `a.b` paths
 * into related collections), and a filter on own fields only (`ownFilter`).
 * A filter object goes on as JSON text. Null when refused.
 */
export function cleanQuery(query: unknown, keys: string[] = LIST_KEYS): Record<string, QueryValue> | null {
  if (query === undefined || query === null) return {}
  if (!isObject(query)) return null
  const out: Record<string, QueryValue> = {}
  for (const [k, raw] of Object.entries(query)) {
    if (!keys.includes(k)) return null
    if (raw === undefined || raw === null || raw === '') continue
    if (k === 'filter') {
      let f: unknown = raw
      if (typeof raw === 'string') {
        try {
          f = JSON.parse(raw)
        } catch {
          return null
        }
      }
      const json = toJson(f, 8192)
      if (!json.ok || !ownFilter(json.value)) return null
      out[k] = json.text
      continue
    }
    if (k === 'limit' || k === 'offset') {
      const n = typeof raw === 'string' && /^\d{1,9}$/.test(raw) ? Number(raw) : raw
      if (typeof n !== 'number' || !Number.isInteger(n) || n < 0) return null
      out[k] = n
      continue
    }
    if (typeof raw !== 'string' || raw.length > 1024) return null
    if (k === 'fields' && !fieldList(raw, 'fields')) return null
    if (k === 'sort' && !fieldList(raw, 'sort')) return null
    if ((k === 'field' || k === 'group_by') && !fieldList(raw, 'name')) return null
    out[k] = raw
  }
  return out
}

export type Checked =
  | { ok: true; method: Method; path: string; query: Record<string, QueryValue>; body: unknown }
  | { ok: false; reply: Reply }

/** Item ids are integers (`Params<(String, i64)>` on the server). */
const ID = /^[1-9][0-9]{0,18}$/

/**
 * The route a request names, from an exact allowlist; anything else (shares,
 * preview, comments, presence, mentionable, versions, revisions, translations,
 * export, import, model changes) is null.
 */
export function routeOf(method: Method, seg: string[]): { collection: string; write: boolean; keys: string[] } | null {
  const [admin, area, c, rest, extra] = seg
  if (admin !== 'admin' || !c || !COLLECTION.test(c)) return null
  if (area === 'collections') return method === 'GET' && seg.length === 3 ? { collection: c, write: false, keys: [] } : null
  if (area !== 'items') return null
  const id = rest !== undefined && ID.test(rest)
  switch (method) {
    case 'GET':
      if (seg.length === 3) return { collection: c, write: false, keys: LIST_KEYS }
      if (seg.length === 4 && rest === 'aggregate') return { collection: c, write: false, keys: AGGREGATE_KEYS }
      if (seg.length === 4 && id) return { collection: c, write: false, keys: LIST_KEYS }
      if (seg.length === 5 && id && extra === 'workflow') return { collection: c, write: false, keys: [] }
      return null
    case 'POST':
      if (seg.length === 3 || (seg.length === 4 && rest === 'reorder')) return { collection: c, write: true, keys: [] }
      return null
    case 'PATCH':
    case 'DELETE':
      if (seg.length === 3 || (seg.length === 4 && id)) return { collection: c, write: true, keys: [] }
      return null
  }
}

/**
 * Whether a frame may make a request, by the rules shared with the server.
 * Reads need read (or write) access to the collection, writes need write
 * access, and only the routes of `routeOf` exist. Everything else is
 * refused before any network call.
 */
export function checkRequest(req: { method: string; path: string; query?: unknown; body?: unknown }, access: Access): Checked {
  const method = req.method as Method
  if (!METHODS.includes(method)) return { ok: false, reply: NOT_ALLOWED }
  const seg = pathSegments(req.path)
  const route = seg && routeOf(method, seg)
  if (!route || !(route.write ? canWrite(access, route.collection) : canRead(access, route.collection))) return { ok: false, reply: NOT_ALLOWED }

  // Writes take no query; a read's query is checked against its route.
  const query = route.write ? (req.query === undefined || req.query === null || (isObject(req.query) && !Object.keys(req.query).length) ? {} : null) : cleanQuery(req.query, route.keys)
  if (!query) return { ok: false, reply: { status: 400, body: { message: 'query not allowed for this extension' } } }
  let body: unknown = undefined
  if (method !== 'GET' && req.body !== undefined) {
    const json = toJson(req.body)
    if (!json.ok) return { ok: false, reply: { status: 413, body: { message: 'body must be JSON of at most 1 MiB' } } }
    body = json.value
  }
  return { ok: true, method, path: req.path, query, body }
}

/** The header naming the plugin a forwarded request comes from. */
export const EXTENSION_HEADER = 'X-Majan-Extension'

/**
 * The request the panel sends for an allowed one: the extension's plugin id in
 * `X-Majan-Extension` (the server then drops encrypted fields and refuses
 * nested relational writes), a body for POST and PATCH (`{}` when none) and
 * for DELETE only when given. Null for a plugin id that is not a plain
 * identifier, so nothing odd ever lands in a header.
 */
export function forwarded(c: Extract<Checked, { ok: true }>, plugin: string) {
  if (!/^[A-Za-z_][A-Za-z0-9_]{0,62}$/.test(plugin)) return null
  const body = c.method === 'POST' || c.method === 'PATCH' ? c.body ?? {} : c.method === 'DELETE' ? c.body : undefined
  return { method: c.method, path: c.path, query: c.query, body, headers: { [EXTENSION_HEADER]: plugin } }
}

/**
 * At most `MAX_IN_FLIGHT` requests at once and `MAX_PER_MINUTE` in any
 * sliding minute, per plugin (shared by all its frames). The clock is injected for tests.
 */
export function createLimiter(now: () => number = Date.now, maxInFlight = MAX_IN_FLIGHT, perMinute = MAX_PER_MINUTE) {
  let inFlight = 0
  let started: number[] = []
  return {
    /** True when a request may start; it then counts until `finish`. */
    start(): boolean {
      const t = now()
      started = started.filter((s) => t - s < 60_000)
      if (inFlight >= maxInFlight || started.length >= perMinute) return false
      inFlight++
      started.push(t)
      return true
    },
    finish() {
      inFlight = Math.max(0, inFlight - 1)
    },
    get inFlight() {
      return inFlight
    },
  }
}

/**
 * At most `max` messages a second from one frame; the rest are dropped, so a
 * flood (of 1 MiB values, say) cannot freeze the panel.
 */
export function createThrottle(now: () => number = Date.now, max = MAX_MESSAGES_PER_SECOND) {
  let windowStart = -Infinity
  let count = 0
  return (): boolean => {
    const t = now()
    if (t - windowStart >= 1000) {
      windowStart = t
      count = 0
    }
    count++
    return count <= max
  }
}

export const TOO_MANY: Reply = { status: 429, body: { message: 'too many requests from this extension' } }

/** A frame height in pixels, within the allowed range. */
export const clampHeight = (height: number) => Math.round(Math.min(MAX_HEIGHT, Math.max(MIN_HEIGHT, height)))

/**
 * The value a `set_value` may store: interface frames only, never read-only,
 * plain JSON of at most 1 MiB. Null when refused.
 */
export function checkValue(kind: ExtensionKind, readonly: boolean, value: unknown): { value: unknown } | null {
  if (kind !== 'interface' || readonly) return null
  const json = toJson(value)
  return json.ok ? { value: json.value } : null
}

/**
 * An internal panel path a frame may open: `/content/...` or `/x/...`, with
 * the same plain-path rules (so the router never resolves a `..` out of it).
 * A query string is not allowed.
 */
export function checkNavigate(to: string): string | null {
  const seg = pathSegments(to)
  if (!seg || seg.length < 2 || (seg[0] !== 'content' && seg[0] !== 'x')) return null
  return to
}

/** Notice text: plain, single line, cut to 200 characters. */
export const cutNotify = (text: string) => Array.from(text.replace(/[\u0000-\u001f\u007f]+/g, ' ').trim()).slice(0, MAX_NOTIFY).join('')

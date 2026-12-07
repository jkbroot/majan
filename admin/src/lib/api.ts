/**
 * Thin, typed HTTP client for the Majan API.
 * The access token lives in memory and sessionStorage (cleared when the tab closes),
 * never in localStorage, to limit exposure.
 */
let TOKEN_KEY = 'majan.token'
let TENANT_KEY = 'majan.tenant'
let token: string | null = sessionStorage.getItem(TOKEN_KEY)
/** Platform admins of a multi-tenant install pick the tenant they work in. */
let tenant: string | null = sessionStorage.getItem(TENANT_KEY)
let onUnauthorized: (() => void) | null = null
/** Maps a path before it is sent (the app panel serves the admin's components from its own routes). */
let rewrite: (path: string) => string = (path) => path

/**
 * Lets another front end reuse this client: its own storage keys (so its
 * session never mixes with the admin's) and a path rewrite. Call it before
 * the first request.
 */
export function configureApi(options: { storagePrefix: string; rewrite?: (path: string) => string }) {
  TOKEN_KEY = `${options.storagePrefix}.token`
  TENANT_KEY = `${options.storagePrefix}.tenant`
  token = sessionStorage.getItem(TOKEN_KEY)
  tenant = sessionStorage.getItem(TENANT_KEY)
  if (options.rewrite) rewrite = options.rewrite
}

/** True when admin paths go to the admin API as they are (not the app panel). */
export const adminApi = () => rewrite('/admin/uploads') === '/admin/uploads'

/** Changes the path rewrite (e.g. when the app panel switches panels). */
export function setRewrite(fn: (path: string) => string) {
  rewrite = fn
}

export class ApiError extends Error {
  readonly status: number
  /** A machine-readable reason, when the server sends one (`{message, code}`). */
  readonly code?: string
  constructor(status: number, message: string, code?: string) {
    super(message)
    this.status = status
    this.code = code
  }
}

export const auth = {
  get token() {
    return token
  },
  set(value: string | null) {
    token = value
    if (value) sessionStorage.setItem(TOKEN_KEY, value)
    else sessionStorage.removeItem(TOKEN_KEY)
  },
  onUnauthorized(cb: () => void) {
    onUnauthorized = cb
  },
  get tenant() {
    return tenant
  },
  setTenant(slug: string | null) {
    tenant = slug
    if (slug) sessionStorage.setItem(TENANT_KEY, slug)
    else sessionStorage.removeItem(TENANT_KEY)
  },
  /** Authorization and tenant headers for direct fetch calls. */
  headers(): Record<string, string> {
    const h: Record<string, string> = {}
    if (token) h.Authorization = `Bearer ${token}`
    if (tenant) h['X-Tenant'] = tenant
    return h
  },
}

type Query = Record<string, string | number | undefined | null>

async function request<T>(method: string, path: string, body?: unknown, query?: Query, extra?: Record<string, string>): Promise<T> {
  const url = new URL(`/api/v1${rewrite(path)}`, window.location.origin)
  for (const [k, v] of Object.entries(query ?? {})) {
    if (v !== undefined && v !== null && v !== '') url.searchParams.set(k, String(v))
  }
  const headers: Record<string, string> = { Accept: 'application/json' }
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  // Extra headers first, so they never replace the token or tenant.
  Object.assign(headers, extra ?? {}, auth.headers())

  const res = await fetch(url, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) })
  if (res.status === 401 && token) {
    auth.set(null)
    onUnauthorized?.()
  }
  if (!res.ok) {
    let message = res.statusText
    let code: string | undefined
    try {
      const data = await res.json()
      message = data.message ?? data.error ?? message
      if (typeof data.code === 'string') code = data.code
    } catch {
      /* non-JSON error body */
    }
    throw new ApiError(res.status, message, code)
  }
  // 202/204 and other empty bodies carry no JSON.
  const raw = res.status === 204 ? '' : await res.text()
  return (raw ? JSON.parse(raw) : undefined) as T
}

export const api = {
  get: <T>(path: string, query?: Query) => request<T>('GET', path, undefined, query),
  post: <T>(path: string, body?: unknown) => request<T>('POST', path, body ?? {}),
  put: <T>(path: string, body: unknown) => request<T>('PUT', path, body),
  patch: <T>(path: string, body: unknown) => request<T>('PATCH', path, body),
  /** A body is sent only when given (batch deletes take `{keys}`). */
  delete: (path: string, body?: unknown) => request<void>('DELETE', path, body),
  /** Any method with extra headers (requests forwarded for a panel extension). */
  send: <T>(method: string, path: string, options: { body?: unknown; query?: Query; headers?: Record<string, string> }) =>
    request<T>(method, path, options.body, options.query, options.headers),
  /** Downloads a file (e.g. a CSV export) with the auth header, then saves it. */
  download: async (path: string, query: Query, filename: string) => {
    const url = new URL(`/api/v1${rewrite(path)}`, window.location.origin)
    for (const [k, v] of Object.entries(query)) if (v !== undefined && v !== null && v !== '') url.searchParams.set(k, String(v))
    const res = await fetch(url, { headers: auth.headers() })
    if (!res.ok) throw new ApiError(res.status, res.statusText)
    const href = URL.createObjectURL(await res.blob())
    const a = Object.assign(document.createElement('a'), { href, download: filename })
    a.click()
    URL.revokeObjectURL(href)
  },
  /** Multipart upload; the browser sets the boundary header itself. */
  upload: async <T>(path: string, form: FormData): Promise<T> => {
    const res = await fetch(`/api/v1${rewrite(path)}`, {
      method: 'POST',
      headers: { Accept: 'application/json', ...auth.headers() },
      body: form,
    })
    if (!res.ok) {
      let message = res.statusText
      try {
        message = (await res.json()).message ?? message
      } catch {
        /* non-JSON error body */
      }
      throw new ApiError(res.status, message)
    }
    return (await res.json()) as T
  },
}

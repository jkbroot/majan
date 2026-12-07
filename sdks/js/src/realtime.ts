/**
 * WebSocket client for `/api/v1/ws`: item subscriptions, and broadcast and
 * presence on channels granted by your policies. One socket per client,
 * opened on first use; it reconnects on its own and restores subscriptions,
 * channels and presence. The token goes in the first message, never in the URL.
 */

/** Who sent a broadcast or is present, stamped by the server. */
export interface Sender {
  kind: 'user' | 'admin' | 'public'
  id?: number
}

/** A connection present in a channel. */
export interface Member<S = unknown> {
  /** Connection id (one user may have several). */
  id: string
  sender: Sender
  state: S
}

export interface ChannelHandlers<P = unknown, S = unknown> {
  onBroadcast?: (event: string, payload: P, sender: Sender) => void
  /** A member joined, changed its state or left. */
  onPresence?: (event: 'join' | 'update' | 'leave', member: Member<S>) => void
  /** Members present when the channel is (re)joined. */
  onSync?: (members: Member<S>[]) => void
  /** The channel was refused or taken away (lost grant). */
  onError?: (error: Error) => void
}

export interface Channel<P = unknown, S = unknown> {
  readonly name: string
  broadcast(event: string, payload?: P): void
  /** Shares this connection's state with the members (needs publish). */
  track(state: S): void
  untrack(): void
  leave(): void
}

interface SocketOptions {
  url: string
  token: () => string | null
  tenant?: string
  /** For runtimes without a global `WebSocket`. */
  WebSocket?: typeof WebSocket
  /** `/api/v1/ws` (default) or `/api/v1/admin/ws`. */
  path?: string
}

type Listener = (msg: any) => void

interface SubEntry {
  collection?: string
  filter?: unknown
  listener: Listener
}

interface ChannelEntry {
  handlers: ChannelHandlers<any, any>
  state?: unknown
}

/** Close codes after which reconnecting cannot help. */
const FINAL_CODES = new Set([4401, 4403])

export class RealtimeSocket {
  private ws: WebSocket | null = null
  private ready: Promise<void> | null = null
  private closed = false
  private retry = 0
  private seq = 0
  private readonly subs = new Map<string, SubEntry>()
  private readonly channels = new Map<string, ChannelEntry>()
  /** Called when the socket stops for good (signed out, lost access). */
  onError?: (e: Error) => void

  constructor(private readonly options: SocketOptions) {}

  /** Whether this runtime can open WebSockets. */
  static available(options: Pick<SocketOptions, 'WebSocket'> = {}): boolean {
    return !!(options.WebSocket ?? (globalThis as { WebSocket?: unknown }).WebSocket)
  }

  /** Resolves once connected and authenticated. */
  connect(): Promise<void> {
    if (this.ready) return this.ready
    this.closed = false
    this.ready = new Promise<void>((resolve, reject) => {
      const Impl = this.options.WebSocket ?? (globalThis as { WebSocket?: typeof WebSocket }).WebSocket
      if (!Impl) return reject(new Error('WebSocket is not available'))
      const url = new URL(this.options.path ?? '/api/v1/ws', this.options.url)
      url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
      const ws = new Impl(url.href)
      this.ws = ws
      let authed = false
      ws.onopen = () => {
        const token = this.options.token()
        ws.send(JSON.stringify({ type: 'auth', ...(token ? { access_token: token } : {}), ...(this.options.tenant ? { tenant: this.options.tenant } : {}) }))
      }
      ws.onmessage = (ev) => {
        let msg: any
        try {
          msg = JSON.parse(String(ev.data))
        } catch {
          return
        }
        if (msg.type === 'auth') {
          if (msg.status === 'ok' && !authed) {
            authed = true
            this.retry = 0
            this.restore()
            resolve()
          } else if (msg.status !== 'ok') {
            const err = new Error(msg.error ?? 'authentication failed')
            if (!authed) reject(err)
            this.stop(err)
          }
          return
        }
        this.dispatch(msg)
      }
      ws.onclose = (ev) => {
        this.ws = null
        this.ready = null
        if (!authed) reject(new Error(`WebSocket closed (${ev.code})`))
        if (this.closed) return
        if (FINAL_CODES.has(ev.code)) return this.stop(new Error(ev.reason || 'session ended'))
        if (!authed && this.retry === 0) return // first attempt failed: the caller decides (e.g. SSE)
        this.retry += 1
        setTimeout(() => {
          if (!this.closed) this.connect().catch(() => {})
        }, Math.min(30_000, 1000 * 2 ** this.retry))
      }
    })
    return this.ready
  }

  private send(msg: unknown): void {
    if (this.ws && this.ws.readyState === 1) this.ws.send(JSON.stringify(msg))
  }

  /** After (re)authentication: subscriptions, channels and presence again. */
  private restore(): void {
    for (const [uid, s] of this.subs) this.send({ type: 'subscribe', uid, ...(s.collection ? { collection: s.collection } : {}), ...(s.filter ? { filter: s.filter } : {}) })
    for (const [name, c] of this.channels) {
      this.send({ type: 'join', channel: name })
      if (c.state !== undefined) this.send({ type: 'presence', channel: name, state: c.state })
    }
  }

  private dispatch(msg: any): void {
    switch (msg.type) {
      case 'subscription':
        this.subs.get(msg.uid)?.listener(msg)
        break
      case 'joined':
        this.channels.get(msg.channel)?.handlers.onSync?.(msg.presence ?? [])
        break
      case 'left':
        if (msg.reason) {
          const c = this.channels.get(msg.channel)
          this.channels.delete(msg.channel)
          c?.handlers.onError?.(new Error(`channel ${msg.channel}: ${msg.reason}`))
        }
        break
      case 'broadcast':
        this.channels.get(msg.channel)?.handlers.onBroadcast?.(msg.event, msg.payload, msg.sender)
        break
      case 'presence':
        this.channels.get(msg.channel)?.handlers.onPresence?.(msg.event, msg.member)
        break
      case 'error':
        if (msg.uid) this.subs.get(msg.uid)?.listener({ event: 'error', error: msg.message })
        else if (msg.channel) this.channels.get(msg.channel)?.handlers.onError?.(new Error(msg.message))
        break
      case 'resync':
        for (const s of this.subs.values()) s.listener({ event: 'resync' })
        break
    }
  }

  private stop(err: Error): void {
    this.close()
    this.onError?.(err)
  }

  /** Item changes (of `collection`, or every event you may hear), narrowed by `filter`. */
  subscribe(listener: Listener, options: { collection?: string; filter?: unknown } = {}): { close(): void } {
    const uid = `s${++this.seq}`
    this.subs.set(uid, { ...options, listener })
    this.send({ type: 'subscribe', uid, ...(options.collection ? { collection: options.collection } : {}), ...(options.filter ? { filter: options.filter } : {}) })
    return {
      close: () => {
        this.subs.delete(uid)
        this.send({ type: 'unsubscribe', uid })
      },
    }
  }

  /** Joins a channel; broadcast and presence need a `publish` grant. */
  channel<P = unknown, S = unknown>(name: string, handlers: ChannelHandlers<P, S> = {}): Channel<P, S> {
    this.channels.set(name, { handlers })
    this.send({ type: 'join', channel: name })
    return {
      name,
      broadcast: (event, payload) => this.send({ type: 'broadcast', channel: name, event, payload: payload ?? null }),
      track: (state) => {
        const c = this.channels.get(name)
        if (c) c.state = state
        this.send({ type: 'presence', channel: name, state })
      },
      untrack: () => {
        const c = this.channels.get(name)
        if (c) c.state = undefined
        this.send({ type: 'presence', channel: name, state: null })
      },
      leave: () => {
        this.channels.delete(name)
        this.send({ type: 'leave', channel: name })
      },
    }
  }

  /**
   * Opens a fresh connection (after the token changed) and restores
   * subscriptions, channels and presence on it. A connection keeps the
   * account it signed in with, so a new token needs a new connection.
   */
  reconnect(): void {
    const old = this.ws
    if (old) {
      old.onopen = null
      old.onmessage = null
      old.onclose = null
      old.close(1000)
    }
    this.ws = null
    this.ready = null
    if (this.subs.size || this.channels.size) {
      this.closed = false
      this.retry = 0
      this.connect().catch((e) => this.onError?.(e instanceof Error ? e : new Error(String(e))))
    }
  }

  close(): void {
    this.closed = true
    this.ready = null
    this.ws?.close(1000)
    this.ws = null
  }
}

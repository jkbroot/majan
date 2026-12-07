// A panel extension in a sandboxed frame, and the host side of its bridge.
// The frame has an opaque origin and no network (the server's CSP); all it can
// do is post messages, and every one is checked by the rules in `bridge.ts`.
// Allowed requests go through the panel's API client with the admin's token,
// so the server's policies still apply on top of the extension's access.
import { CircleAlert } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { RTL_LOCALES, type Locale } from '@/i18n'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'

import {
  checkNavigate, checkRequest, checkValue, clampHeight, type Checked, createLimiter, createThrottle, cutNotify, forwarded, NOT_ALLOWED, parseMessage,
  type Reply, type Tone, TOO_MANY,
} from './bridge'
import { type Extension, extensionLabel, frameUrl } from './use-extensions'

/** Request limits per plugin, shared by its frames and kept across remounts. */
const limiters = new Map<string, ReturnType<typeof createLimiter>>()
function limiterFor(plugin: string) {
  let limit = limiters.get(plugin)
  if (!limit) limiters.set(plugin, (limit = createLimiter()))
  return limit
}

const modulePathOf = (e: Pick<Extension, 'plugin' | 'name'>) => `/x/${encodeURIComponent(e.plugin)}/${encodeURIComponent(e.name)}`

/** Light or dark as the panel shows it now (`system` resolved). */
function useResolvedTheme(): 'light' | 'dark' {
  const read = () => (document.documentElement.classList.contains('dark') ? 'dark' : 'light')
  const [theme, setTheme] = useState<'light' | 'dark'>(read)
  useEffect(() => {
    const observer = new MutationObserver(() => setTheme(read()))
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['class'] })
    return () => observer.disconnect()
  }, [])
  return theme
}

async function send(c: Extract<Checked, { ok: true }>, plugin: string): Promise<Reply> {
  const out = forwarded(c, plugin)
  if (!out) return NOT_ALLOWED
  try {
    const body = await api.send<unknown>(out.method, out.path, { body: out.body, query: out.query, headers: out.headers })
    return body === undefined ? { status: 204, body: null } : { status: 200, body }
  } catch (e) {
    if (e instanceof ApiError) return { status: e.status, body: { message: e.message } }
    return { status: 502, body: { message: 'request failed' } }
  }
}

const TONE: Record<Tone, string> = {
  info: 'border-border bg-muted text-foreground',
  success: 'border-success/40 bg-success/10 text-foreground',
  warning: 'border-warning/50 bg-warning/15 text-foreground',
  danger: 'border-danger/40 bg-danger/10 text-danger',
}

export interface ExtensionFrameProps {
  extension: Extension
  /** The kind's part of the `init` context (collection, field, query, path...). */
  context: Record<string, unknown>
  /** Interfaces: the field value, sent on `init` and whenever it changes. */
  value?: unknown
  onValue?: (value: unknown) => void
  readonly?: boolean
  /** Fill the parent's height instead of following `resize` (modules). */
  fill?: boolean
  /** Height before the frame asks for one. */
  initialHeight?: number
  className?: string
}

/**
 * Remount (change `key`) to start the frame again; the context is sent only
 * once, with the port on the first load, so a changed `readonly` or layout
 * query needs a new frame.
 */
export function ExtensionFrame({ extension, context, value, onValue, readonly = false, fill, initialHeight = 120, className }: ExtensionFrameProps) {
  const { t, i18n } = useTranslation()
  const navigate = useNavigate()
  const locale = (i18n.resolvedLanguage ?? 'ar') as Locale
  const dir = RTL_LOCALES.includes(locale) ? 'rtl' : 'ltr'
  const theme = useResolvedTheme()
  const frame = useRef<HTMLIFrameElement>(null)
  const [height, setHeight] = useState(initialHeight)
  const [notice, setNotice] = useState<{ text: string; tone: Tone; n: number } | null>(null)
  const [dead, setDead] = useState(false)
  const loads = useRef(0)
  const ready = useRef(false)
  // The private channel to the frame, handed over with `init`.
  const port = useRef<MessagePort | null>(null)
  // The value last sent to or received from the frame, as JSON, so a value
  // the frame set is not echoed back to it.
  const shown = useRef<string | undefined>(undefined)
  const throttle = useRef(createThrottle())
  // Latest props for the message handler.
  const latest = useRef({ extension, context, value, onValue, readonly, locale, dir, theme, navigate, fill })
  latest.current = { extension, context, value, onValue, readonly, locale, dir, theme, navigate, fill }

  const post = (msg: Record<string, unknown>) => port.current?.postMessage({ majan: 1, ...msg })

  const onMessage = (event: MessageEvent) => {
    if (!port.current || !throttle.current()) return
    const msg = parseMessage(event.data)
    if (!msg) return
    const now = latest.current
    const kind = now.extension.kind
    switch (msg.type) {
      case 'ready':
        // The context went with the port; nothing more to send.
        return
      case 'resize':
        if (!now.fill) setHeight(clampHeight(msg.height))
        return
      case 'set_value': {
        const ok = checkValue(kind, now.readonly, msg.value)
        if (!ok) return
        shown.current = JSON.stringify(ok.value)
        now.onValue?.(ok.value)
        return
      }
      case 'request': {
        const id = msg.id
        const channel = port.current
        const reply = (r: Reply) => port.current === channel && post({ type: 'response', id, status: r.status, body: r.body })
        const checked = checkRequest(msg, now.extension.access)
        if (!checked.ok) return reply(checked.reply)
        const limit = limiterFor(now.extension.plugin)
        if (!limit.start()) return reply(TOO_MANY)
        void send(checked, now.extension.plugin).then(reply).finally(() => limit.finish())
        return
      }
      case 'navigate': {
        const to = checkNavigate(msg.to)
        if (!to) return
        // A module moving within itself does not stack history entries.
        const own = kind === 'module' ? modulePathOf(now.extension) : null
        now.navigate(to, { replace: !!own && (to === own || to.startsWith(`${own}/`)) })
        return
      }
      case 'notify': {
        const text = cutNotify(msg.text)
        if (text) setNotice((n) => ({ text, tone: msg.tone, n: (n?.n ?? 0) + 1 }))
        return
      }
    }
  }

  /**
   * The first load: hand the frame a MessagePort inside `init`; from then on
   * only that port is heard (window messages are never read). Any later load
   * means the frame navigated away from the server's document, so the bridge
   * is closed and the frame removed.
   */
  const onLoad = () => {
    loads.current += 1
    const win = frame.current?.contentWindow
    if (loads.current > 1 || !win) {
      port.current?.close()
      port.current = null
      ready.current = false
      setDead(true)
      return
    }
    const now = latest.current
    const kind = now.extension.kind
    const ctx: Record<string, unknown> = {
      ...now.context,
      kind, plugin: now.extension.plugin, name: now.extension.name,
      locale: now.locale, dir: now.dir, theme: now.theme,
    }
    if (kind === 'interface') {
      ctx.value = now.value ?? null
      ctx.readonly = now.readonly
      shown.current = JSON.stringify(now.value ?? null)
    }
    const channel = new MessageChannel()
    channel.port1.onmessage = onMessage
    port.current = channel.port1
    ready.current = true
    win.postMessage({ majan: 1, type: 'init', context: ctx }, '*', [channel.port2])
  }

  useEffect(() => () => {
    port.current?.close()
    port.current = null
  }, [])

  // A new value from the form (not the one the frame just set).
  const valueJson = JSON.stringify(value ?? null)
  useEffect(() => {
    if (!ready.current || extension.kind !== 'interface' || valueJson === shown.current) return
    shown.current = valueJson
    post({ type: 'value', value: value ?? null })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [valueJson])

  useEffect(() => {
    if (ready.current) post({ type: 'theme', theme, locale, dir })
  }, [theme, locale, dir])

  useEffect(() => {
    if (!notice) return
    const timer = setTimeout(() => setNotice(null), 6000)
    return () => clearTimeout(timer)
  }, [notice])

  const label = extensionLabel(extension, locale)
  if (dead) {
    return (
      <p role="alert" className="flex items-center gap-2 rounded-md border border-danger/40 bg-danger/10 px-3 py-2 text-sm text-danger">
        <CircleAlert className="size-4 shrink-0" />
        {t('extensions.left_frame', { name: label })}
      </p>
    )
  }
  return (
    <div className={cn('flex flex-col gap-2', fill && 'h-full min-h-0', className)}>
      {notice && (
        <p key={notice.n} role="status" className={cn('rounded-md border px-3 py-1.5 text-sm', TONE[notice.tone])}>{notice.text}</p>
      )}
      <iframe
        ref={frame}
        src={frameUrl(extension)}
        title={label}
        sandbox="allow-scripts"
        referrerPolicy="no-referrer"
        loading="lazy"
        onLoad={onLoad}
        style={{ colorScheme: theme, ...(fill ? {} : { height }) }}
        className={cn('w-full rounded-md border-0 bg-transparent', fill && 'min-h-0 flex-1')}
      />
    </div>
  )
}

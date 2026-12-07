/**
 * Live updates from `/admin/realtime` (server-sent events).
 *
 * Read with fetch rather than EventSource so the token travels in the
 * Authorization header, never in a URL. Events only name what changed; the
 * affected queries are refetched through the normal API and its permissions.
 */
import { type QueryClient, useQueryClient } from '@tanstack/react-query'
import { useEffect, useState } from 'react'

import { auth } from './api'

export interface ItemsEvent {
  collection: string
  action: 'create' | 'update' | 'delete'
  keys: number[]
}

type ItemListener = (e: ItemsEvent) => void
const itemListeners = new Set<ItemListener>()

/** Calls `fn` when items of `collection` change (all keys when the event has none). */
export function useItemsChanged(collection: string, fn: ItemListener) {
  useEffect(() => {
    const l: ItemListener = (e) => e.collection === collection && fn(e)
    itemListeners.add(l)
    return () => {
      itemListeners.delete(l)
    }
  }, [collection, fn])
}

/** A comments or presence event: `item` is null for readers who may not learn it. */
export interface ItemEvent {
  kind: 'comments' | 'presence'
  collection: string
  item: number | null
}

type ItemEventListener = (e: ItemEvent) => void
const itemEventListeners = new Set<ItemEventListener>()

/** Calls `fn` on comments or presence events that may concern item `id`. */
export function useItemEvent(kind: ItemEvent['kind'], collection: string, id: number, fn: () => void) {
  useEffect(() => {
    const l: ItemEventListener = (e) => e.kind === kind && e.collection === collection && (e.item === null || e.item === id) && fn()
    itemEventListeners.add(l)
    return () => {
      itemEventListeners.delete(l)
    }
  }, [kind, collection, id, fn])
}

export type RealtimeStatus = 'connecting' | 'live' | 'offline'

/** Parses an SSE byte stream into `(event, data)` pairs. */
export function parseSse(buffer: string): { events: { name: string; data: string }[]; rest: string } {
  const events: { name: string; data: string }[] = []
  const blocks = buffer.split(/\r?\n\r?\n/)
  const rest = blocks.pop() ?? ''
  for (const block of blocks) {
    let name = 'message'
    const data: string[] = []
    for (const line of block.split(/\r?\n/)) {
      if (line.startsWith(':')) continue
      const i = line.indexOf(':')
      const field = i < 0 ? line : line.slice(0, i)
      const value = i < 0 ? '' : line.slice(i + 1).replace(/^ /, '')
      if (field === 'event') name = value
      else if (field === 'data') data.push(value)
    }
    if (data.length) events.push({ name, data: data.join('\n') })
  }
  return { events, rest }
}

function dispatch(qc: QueryClient, name: string, data: string) {
  switch (name) {
    case 'items': {
      const e = JSON.parse(data) as ItemsEvent
      void qc.invalidateQueries({ queryKey: ['items', e.collection] })
      void qc.invalidateQueries({ queryKey: ['picker', e.collection] })
      void qc.invalidateQueries({ queryKey: ['insight'] })
      void qc.invalidateQueries({ queryKey: ['dashboard'] })
      itemListeners.forEach((l) => l(e))
      break
    }
    case 'notification':
      void qc.invalidateQueries({ queryKey: ['notifications'] })
      break
    case 'schema':
      void qc.invalidateQueries({ queryKey: ['collections'] })
      void qc.invalidateQueries({ queryKey: ['openapi'] })
      break
    case 'comments':
    case 'presence': {
      const e = { ...(JSON.parse(data) as Omit<ItemEvent, 'kind'>), kind: name } as ItemEvent
      itemEventListeners.forEach((l) => l(e))
      break
    }
    case 'resync':
      void qc.invalidateQueries()
      break
  }
}

/** Keeps one live connection while signed in; reconnects with backoff. */
export function useRealtime(enabled: boolean, tenant: string | null = null): RealtimeStatus {
  const qc = useQueryClient()
  const [status, setStatus] = useState<RealtimeStatus>('connecting')

  useEffect(() => {
    if (!enabled) return
    const abort = new AbortController()
    let retry = 0
    let stopped = false

    const run = async () => {
      while (!stopped) {
        const token = auth.token
        if (!token) return
        setStatus('connecting')
        try {
          const res = await fetch('/api/v1/admin/realtime', {
            headers: { ...auth.headers(), Accept: 'text/event-stream' },
            signal: abort.signal,
            cache: 'no-store',
          })
          // Signed out or not allowed: the regular API handles the session.
          if (res.status === 401 || res.status === 403) return setStatus('offline')
          if (!res.ok || !res.body) throw new Error(`HTTP ${res.status}`)
          const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
          let buffer = ''
          for (;;) {
            const { value, done } = await reader.read()
            if (done) break
            buffer += value
            const { events, rest } = parseSse(buffer)
            buffer = rest
            for (const e of events) {
              if (e.name === 'ready') {
                setStatus('live')
                retry = 0
              } else dispatch(qc, e.name, e.data)
            }
          }
          // The server ends connections every few minutes; catch up on reconnect.
          void qc.invalidateQueries({ queryKey: ['notifications'] })
        } catch {
          if (abort.signal.aborted) return
          setStatus('offline')
          retry += 1
        }
        const wait = retry ? Math.min(30_000, 1000 * 2 ** retry) : 1000
        await new Promise((r) => setTimeout(r, wait + Math.random() * 500))
      }
    }
    void run()
    return () => {
      stopped = true
      abort.abort()
    }
    // A different tenant needs a new connection (its own events).
  }, [enabled, qc, tenant])

  return status
}

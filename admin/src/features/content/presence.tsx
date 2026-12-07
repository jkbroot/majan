// Who else has an item open, and which field they are editing. Heartbeats
// every 20 seconds and on every field change; presence only warns, it never
// locks a field. Best effort: errors leave the list empty.
import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { auth, api } from '@/lib/api'
import { useItemEvent } from '@/lib/realtime'

import { Avatar } from './comments'

export interface Viewer {
  admin: number
  name: string
  field?: string
  at: number
}

const BEAT_MS = 20_000

export function usePresence(collection: string, id: string, field: string | null, enabled: boolean): Viewer[] {
  const [others, setOthers] = useState<Viewer[]>([])
  const path = `/admin/items/${collection}/${id}/presence`
  const fieldRef = useRef(field)
  fieldRef.current = field

  const beat = useCallback(async () => {
    try {
      const r = await api.post<{ data: Viewer[] }>(path, { field: fieldRef.current })
      setOthers(r.data)
    } catch {
      setOthers([])
    }
  }, [path])

  useEffect(() => {
    if (!enabled) return
    const timer = setInterval(() => void beat(), BEAT_MS)
    // Leaving the page or the item: tell the others now, not in 45 seconds.
    const leave = () => {
      void fetch(`/api/v1${path}`, { method: 'DELETE', headers: auth.headers(), keepalive: true }).catch(() => undefined)
    }
    window.addEventListener('pagehide', leave)
    return () => {
      clearInterval(timer)
      window.removeEventListener('pagehide', leave)
      leave()
    }
  }, [enabled, beat, path])

  // On arrival and on every field change: one heartbeat right away.
  useEffect(() => {
    if (enabled) void beat()
  }, [enabled, field, beat])

  const refresh = useCallback(() => void beat(), [beat])
  useItemEvent('presence', collection, Number(id), refresh)
  return enabled ? others : []
}

/** Avatars of the others on the item, for the page header. */
export function PresenceAvatars({ viewers }: { viewers: Viewer[] }) {
  const { t, i18n } = useTranslation()
  if (!viewers.length) return null
  const names = viewers.map((v) => v.name)
  return (
    <span className="flex items-center gap-2" role="status" aria-label={t('presence.here', { count: viewers.length })}>
      <span className="flex -space-x-2 rtl:space-x-reverse">
        {viewers.slice(0, 4).map((v) => (
          <span key={v.admin} title={v.name} className="rounded-full ring-2 ring-background"><Avatar name={v.name} /></span>
        ))}
      </span>
      <span className="text-xs text-muted-foreground">
        {viewers.length > 4 ? t('presence.here', { count: viewers.length }) : <bdi>{new Intl.ListFormat(i18n.resolvedLanguage ?? 'ar', { style: 'short' }).format(names)}</bdi>}
      </span>
    </span>
  )
}

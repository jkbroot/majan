import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AtSign, Bell, Check, CheckCheck, Hand, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { Trans, useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'
import { ago } from '@/lib/time'

interface Notification {
  id: number
  kind: 'message' | 'approval' | 'mention'
  title: string | null
  message: string
  link: string | null
  data: { run_id?: number; flow?: string } | null
  read_at: number | null
  created_at: number
}

interface Feed {
  data: Notification[]
  unread: number
}

const KEY = ['notifications']


/** Bell in the top bar: latest notifications, approvals that can be decided in place. */
export function NotificationBell() {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const navigate = useNavigate()
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)

  const feed = useQuery({
    queryKey: KEY,
    queryFn: () => api.get<Feed>('/admin/notifications', { limit: 30 }),
    // Realtime pushes changes; polling is only a slow safety net.
    refetchInterval: 120_000,
    refetchIntervalInBackground: false,
  })
  const refresh = () => qc.invalidateQueries({ queryKey: KEY })
  const markRead = useMutation({ mutationFn: (ids: number[]) => api.post('/admin/notifications/read', { ids }), onSuccess: refresh })
  const decide = useMutation({
    mutationFn: ({ run, approved }: { run: number; approved: boolean }) => api.post(`/admin/flows/runs/${run}/approve`, { approved }),
    onSettled: refresh,
  })

  useEffect(() => {
    if (!open) return
    const onDown = (e: MouseEvent) => {
      if (box.current && e.target instanceof Node && !box.current.contains(e.target)) setOpen(false)
    }
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false)
    document.addEventListener('mousedown', onDown)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onDown)
      document.removeEventListener('keydown', onKey)
    }
  }, [open])

  const unread = feed.data?.unread ?? 0
  const items = feed.data?.data ?? []
  const locale = i18n.resolvedLanguage ?? 'ar'

  const openItem = (n: Notification) => {
    if (!n.read_at) markRead.mutate([n.id])
    // Only in-panel paths are followed (the server enforces this too).
    if (n.link && n.link.startsWith('/') && !n.link.startsWith('//')) {
      setOpen(false)
      void navigate(n.link)
    }
  }

  return (
    <div ref={box} className="relative">
      <Button variant="ghost" size="icon" onClick={() => setOpen((o) => !o)} aria-label={t('notifications.title')} aria-expanded={open} title={t('notifications.title')}>
        <Bell />
        {unread > 0 && (
          <span className="absolute -top-0.5 end-0 grid min-w-4 place-items-center rounded-full bg-danger px-1 text-[10px] font-semibold leading-4 text-white">
            {unread > 99 ? '99+' : unread}
          </span>
        )}
      </Button>
      {open && (
        <div role="dialog" aria-label={t('notifications.title')} className="absolute end-0 top-11 z-30 w-[22rem] max-w-[calc(100vw-2rem)] overflow-hidden rounded-xl border bg-card shadow-lg">
          <div className="flex items-center justify-between border-b px-4 py-2.5">
            <p className="text-sm font-semibold">{t('notifications.title')}</p>
            <Button variant="ghost" size="sm" disabled={!unread || markRead.isPending} onClick={() => markRead.mutate([])}>
              <CheckCheck />{t('notifications.mark_all')}
            </Button>
          </div>
          <ul className="max-h-[26rem] divide-y overflow-y-auto">
            {items.length === 0 && <li className="px-4 py-10 text-center text-sm text-muted-foreground">{t('notifications.empty')}</li>}
            {items.map((n) => {
              const run = n.data?.run_id
              const pending = n.kind === 'approval' && !n.read_at && typeof run === 'number'
              return (
                <li key={n.id} className={cn('px-4 py-3', !n.read_at && 'bg-accent/40')}>
                  <button type="button" className={cn('block w-full text-start', n.link ? 'cursor-pointer' : 'cursor-default')} onClick={() => openItem(n)}>
                    <div className="flex items-start gap-2">
                      {n.kind === 'approval' ? <Hand className="mt-0.5 size-4 shrink-0 text-warning" /> : n.kind === 'mention' ? <AtSign className="mt-0.5 size-4 shrink-0 text-primary" /> : <Bell className="mt-0.5 size-4 shrink-0 text-muted-foreground" />}
                      <div className="min-w-0 flex-1">
                        <p className="truncate text-sm font-medium">{n.kind === 'mention' ? <Trans i18nKey="notifications.mention" values={{ name: n.title ?? '' }} components={{ b: <bdi /> }} /> : n.title || (n.kind === 'approval' ? t('notifications.approval') : t('notifications.title'))}</p>
                        <p dir="auto" className="line-clamp-3 text-sm text-muted-foreground">{n.message}</p>
                        <p className="mt-1 text-xs text-muted-foreground/80">{ago(n.created_at, locale)}</p>
                      </div>
                      {!n.read_at && <span className="mt-1.5 size-2 shrink-0 rounded-full bg-primary" aria-hidden />}
                    </div>
                  </button>
                  {pending && (
                    <div className="mt-2 flex gap-2 ps-6">
                      <Button size="sm" disabled={decide.isPending} onClick={() => decide.mutate({ run, approved: true })}><Check />{t('notifications.approve')}</Button>
                      <Button size="sm" variant="outline" disabled={decide.isPending} onClick={() => decide.mutate({ run, approved: false })}><X />{t('notifications.reject')}</Button>
                    </div>
                  )}
                </li>
              )
            })}
          </ul>
          {decide.isError && <p className="border-t px-4 py-2 text-xs text-danger">{(decide.error as Error).message}</p>}
        </div>
      )}
    </div>
  )
}

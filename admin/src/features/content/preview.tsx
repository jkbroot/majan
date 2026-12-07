import { useQuery } from '@tanstack/react-query'
import { ExternalLink, Monitor, RotateCw, Smartphone, Tablet, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'

type Issued = { url: string; origin: string | null; expires_in: number }

const DEVICES = [
  { key: 'desktop', width: null, icon: Monitor },
  { key: 'tablet', width: 768, icon: Tablet },
  { key: 'mobile', width: 390, icon: Smartphone },
] as const

/** A message the site sends (through `@majan/sdk`) when a marked element is clicked. */
type EditMessage = { type: 'majan:edit'; collection: string; id: string | number; field: string }

function isEdit(data: unknown): data is EditMessage {
  const d = data as Partial<EditMessage> | null
  return !!d && d.type === 'majan:edit' && typeof d.collection === 'string' && typeof d.field === 'string'
    && (typeof d.id === 'string' || typeof d.id === 'number')
}

/**
 * The site's page for this item, beside the form. A fresh token is asked for
 * whenever `refreshKey` changes (after each save), so the frame shows what
 * was just saved. Clicks on marked elements open the matching field.
 */
export function PreviewPane({ collection, id, version, locale, refreshKey, onEdit, onClose }: {
  collection: string
  id: string
  version: string | null
  locale: string
  refreshKey: number | null
  onEdit: (field: string) => void
  onClose: () => void
}) {
  const { t } = useTranslation()
  const [device, setDevice] = useState<(typeof DEVICES)[number]['key']>('desktop')
  const frame = useRef<HTMLIFrameElement>(null)
  const issued = useQuery({
    queryKey: ['preview', collection, id, version, locale, refreshKey],
    queryFn: () => api.post<Issued>(`/admin/items/${collection}/${id}/preview`, { version, locale }),
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 0,
    retry: false,
  })
  const origin = issued.data?.origin ?? null

  useEffect(() => {
    const listen = (e: MessageEvent) => {
      // Only the frame we opened, from the origin of the preview URL.
      if (!origin || e.source !== frame.current?.contentWindow || e.origin.toLowerCase() !== origin) return
      if (!isEdit(e.data) || e.data.collection !== collection || String(e.data.id) !== id) return
      onEdit(e.data.field)
    }
    window.addEventListener('message', listen)
    return () => window.removeEventListener('message', listen)
  }, [origin, collection, id, onEdit])

  const width = DEVICES.find((d) => d.key === device)?.width ?? null

  return (
    <section aria-label={t('preview.title')} className="flex min-h-[32rem] flex-col overflow-hidden rounded-xl border bg-card lg:sticky lg:top-4 lg:h-[calc(100dvh-7rem)]">
      <div className="flex items-center gap-1 border-b px-2 py-1.5">
        <span className="me-auto px-1 text-sm font-medium">{t('preview.title')}</span>
        <div role="group" aria-label={t('preview.device')} className="flex rounded-md border p-0.5">
          {DEVICES.map((d) => (
            <button key={d.key} type="button" title={t(`preview.device_${d.key}`)} aria-label={t(`preview.device_${d.key}`)} aria-pressed={device === d.key}
              onClick={() => setDevice(d.key)}
              className={cn('cursor-pointer rounded p-1 text-muted-foreground hover:text-foreground', device === d.key && 'bg-accent text-foreground')}>
              <d.icon className="size-4" />
            </button>
          ))}
        </div>
        <Button size="icon" variant="ghost" title={t('preview.reload')} aria-label={t('preview.reload')} onClick={() => void issued.refetch()}>
          <RotateCw className={cn(issued.isFetching && 'animate-spin')} />
        </Button>
        {issued.data && (
          <a href={issued.data.url} target="_blank" rel="noopener noreferrer" title={t('preview.new_tab')} aria-label={t('preview.new_tab')}
            className="inline-flex size-8 items-center justify-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground">
            <ExternalLink className="size-4" />
          </a>
        )}
        <Button size="icon" variant="ghost" title={t('preview.close')} aria-label={t('preview.close')} onClick={onClose}><X /></Button>
      </div>
      <div className="flex flex-1 justify-center overflow-auto bg-muted/40">
        {issued.error ? (
          <div className="p-4"><ErrorNote>{issued.error instanceof ApiError ? issued.error.message : String(issued.error)}</ErrorNote></div>
        ) : !issued.data ? (
          <Skeleton className="m-4 h-full w-full" />
        ) : (
          <iframe
            ref={frame}
            key={issued.data.url}
            src={issued.data.url}
            title={t('preview.title')}
            referrerPolicy="no-referrer"
            sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
            className="h-full border-0 bg-white"
            style={{ width: width ? `${width}px` : '100%' }}
          />
        )}
      </div>
    </section>
  )
}

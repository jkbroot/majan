// An item's history: who changed what and when, with a way back to any
// earlier version. The server hides fields the reader may not read and
// writes a restore as an ordinary update (policies, validation, flows).
import { useInfiniteQuery, useMutation, useQueryClient } from '@tanstack/react-query'
import { ArrowLeft, ArrowRight, RotateCcw } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Sheet } from '@/components/ui/sheet'
import { Badge, ErrorNote, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { fieldLabel, useCollections } from '@/lib/schema'
import type { Collection } from '@/lib/types'

import { DisplayValue } from './interfaces/displays'

type Action = 'create' | 'update' | 'delete' | 'revert' | 'restore'

interface Revision {
  id: number
  action: Action
  actor: string | null
  actor_name: string | null
  reverted_from: number | null
  data: Record<string, unknown>
  delta: Record<string, { from: unknown; to: unknown }>
  created_at: string
}

interface Page { data: Revision[]; meta: { total: number } }

const PAGE = 20
const TONE: Record<Action, 'neutral' | 'primary' | 'success' | 'warning'> = {
  create: 'success', update: 'neutral', delete: 'warning', revert: 'primary', restore: 'success',
}

function Value({ collection, name, value, locale }: { collection: Collection; name: string; value: unknown; locale: string }) {
  const { data: all = [] } = useCollections()
  const field = collection.fields.find((f) => f.name === name)
  // A field removed since, or a stored relation id: show it as it is.
  if (!field) return <span dir="ltr" className="font-mono text-xs">{JSON.stringify(value)}</span>
  if (field.relation && typeof value === 'number') return <span className="tabular-nums">#{value}</span>
  return <DisplayValue field={field} value={value} locale={locale} all={all} />
}

const isMap = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)

/** One changed field: old value, then new. Translations list only the locales that changed. */
function Change({ collection, name, from, to, action, locale, arrow: Arrow }: {
  collection: Collection
  name: string
  from: unknown
  to: unknown
  action: Action
  locale: string
  arrow: typeof ArrowLeft
}) {
  const field = collection.fields.find((f) => f.name === name)
  const pair = (a: unknown, b: unknown, k?: string) => (
    <span key={k} className="flex min-w-0 flex-wrap items-center gap-1.5">
      {k && <span className="rounded bg-muted px-1 text-[11px] text-muted-foreground">{k}</span>}
      {action !== 'create' && (
        <>
          <span dir="auto" className="text-muted-foreground line-through decoration-muted-foreground/50">{text(a)}</span>
          <Arrow className="size-3 shrink-0 text-muted-foreground" aria-hidden />
        </>
      )}
      <span dir="auto">{text(action === 'delete' ? a : b)}</span>
    </span>
  )
  if (field?.translations && (isMap(from) || isMap(to))) {
    const a = isMap(from) ? from : {}
    const b = isMap(to) ? to : {}
    const locales = [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((l) => a[l] !== b[l])
    return <span className="flex flex-col gap-1">{locales.map((l) => pair(a[l], b[l], l))}</span>
  }
  return (
    <span className="flex min-w-0 flex-wrap items-center gap-1.5">
      {action !== 'create' && (
        <>
          <span className="text-muted-foreground line-through decoration-muted-foreground/50">
            <Value collection={collection} name={name} value={from} locale={locale} />
          </span>
          <Arrow className="size-3 shrink-0 text-muted-foreground" aria-hidden />
        </>
      )}
      <Value collection={collection} name={name} value={action === 'delete' ? from : to} locale={locale} />
    </span>
  )
}

const text = (v: unknown) => (v === null || v === undefined || v === '' ? '—' : String(v))

export function RevisionsSheet({ collection, id, open, onClose, dirty, docked }: {
  collection: Collection
  id: string
  open: boolean
  onClose: () => void
  /** The form has unsaved edits a restore would replace. */
  dirty: boolean
  docked?: boolean
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const name = collection.name
  const [note, setNote] = useState<string | null>(null)

  const list = useInfiniteQuery({
    queryKey: ['revisions', name, id],
    queryFn: ({ pageParam }) => api.get<Page>(`/admin/items/${name}/${id}/revisions`, { limit: PAGE, offset: pageParam }),
    initialPageParam: 0,
    getNextPageParam: (last, pages) => {
      const seen = pages.reduce((n, p) => n + p.data.length, 0)
      return seen < last.meta.total ? seen : undefined
    },
    enabled: open,
  })

  const restore = useMutation({
    mutationFn: (rev: number) =>
      api.post<{ meta?: { skipped?: { field: string }[] } }>(`/admin/items/${name}/${id}/revisions/${rev}/revert`),
    onMutate: () => setNote(null),
    onSuccess: async (res) => {
      const skipped = res.meta?.skipped ?? []
      if (skipped.length) {
        const labels = skipped.map((s) => {
          const f = collection.fields.find((x) => x.name === s.field)
          return f ? fieldLabel(f, locale) : s.field
        })
        setNote(t('history.skipped', { fields: labels.join('، ') }))
      }
      await Promise.all([
        qc.invalidateQueries({ queryKey: ['item', name, id] }),
        qc.invalidateQueries({ queryKey: ['items', name] }),
        qc.invalidateQueries({ queryKey: ['revisions', name, id] }),
      ])
    },
  })

  const revisions = list.data?.pages.flatMap((p) => p.data) ?? []
  const when = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' })
  const restoreError = restore.error instanceof ApiError
    ? restore.error.status === 409 ? t('history.same') : restore.error.status === 422 ? t('history.none_writable') : restore.error.message
    : restore.error ? String(restore.error) : null
  const Arrow = i18n.dir() === 'rtl' ? ArrowLeft : ArrowRight

  const onRestore = async (rev: Revision) => {
    if (await ask(dirty ? t('history.confirm_dirty') : t('history.confirm'))) restore.mutate(rev.id)
  }

  return (
    <Sheet
      open={open}
      onClose={onClose}
      docked={docked}
      title={t('history.title')}
      description={list.data ? t('history.count', { count: list.data.pages[0]?.meta.total ?? 0 }) : undefined}
    >
      {note && <p role="status" className="mb-4 rounded-md border border-warning/40 bg-warning/10 px-3 py-2 text-sm">{note}</p>}
      {restoreError && <div className="mb-4"><ErrorNote>{restoreError}</ErrorNote></div>}
      {list.isLoading && <div className="space-y-3"><Skeleton className="h-20" /><Skeleton className="h-20" /></div>}
      {list.error && <ErrorNote>{list.error instanceof ApiError ? list.error.message : String(list.error)}</ErrorNote>}
      {list.data && revisions.length === 0 && <p className="text-sm text-muted-foreground">{t('history.empty')}</p>}
      <ol className="relative space-y-5 border-s ps-5">
        {revisions.map((rev, i) => {
          const recovered = rev.delta.restored_as?.to
          const changed = Object.entries(rev.delta).filter(([k]) => k !== 'restored_as')
          const latest = i === 0
          return (
            <li key={rev.id} className="relative">
              <span
                aria-hidden
                className={cn('absolute -start-[25px] top-1.5 size-2.5 rounded-full ring-4 ring-card', latest ? 'bg-primary' : 'bg-muted-foreground/40')}
              />
              <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm">
                <Badge tone={TONE[rev.action]}>{t(`history.action.${rev.action}`)}</Badge>
                <span className="font-medium" dir="auto">{rev.actor_name ?? rev.actor ?? '—'}</span>
                <time className="text-xs text-muted-foreground tabular-nums" dateTime={rev.created_at}>{when.format(new Date(rev.created_at))}</time>
                {latest && <span className="text-xs text-primary">{t('history.current')}</span>}
              </div>
              {rev.reverted_from && (
                <p className="mt-1 text-xs text-muted-foreground">{t('history.restored_from', { id: rev.reverted_from })}</p>
              )}
              {recovered != null && (
                <p className="mt-1 text-xs text-muted-foreground">{t('history.restored_as', { id: String(recovered) })}</p>
              )}
              {changed.length > 0 && (
                <dl className="mt-2 space-y-1.5 rounded-md border bg-muted/30 p-3 text-sm">
                  {changed.map(([key, d]) => {
                    const f = collection.fields.find((x) => x.name === key)
                    return (
                      <div key={key} className="grid grid-cols-[minmax(6rem,auto)_1fr] items-baseline gap-3">
                        <dt className="truncate text-xs text-muted-foreground">{f ? fieldLabel(f, locale) : key}</dt>
                        <dd className="min-w-0">
                          <Change collection={collection} name={key} from={d.from} to={d.to} action={rev.action} locale={locale} arrow={Arrow} />
                        </dd>
                      </div>
                    )
                  })}
                </dl>
              )}
              {!latest && rev.action !== 'delete' && (
                <Button
                  variant="ghost"
                  size="sm"
                  className="mt-1.5 -ms-2"
                  disabled={restore.isPending}
                  onClick={() => onRestore(rev)}
                >
                  <RotateCcw />{t('history.restore')}
                </Button>
              )}
            </li>
          )
        })}
      </ol>
      {list.hasNextPage && (
        <div className="mt-5 flex justify-center">
          <Button variant="outline" size="sm" disabled={list.isFetchingNextPage} onClick={() => void list.fetchNextPage()}>
            {t('history.more')}
          </Button>
        </div>
      )}
    </Sheet>
  )
}

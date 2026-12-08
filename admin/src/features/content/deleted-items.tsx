import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArchiveRestore } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { api, ApiError } from '@/lib/api'
import { displayRow, fieldLabel } from '@/lib/schema'
import type { Collection } from '@/lib/types'

interface Deleted {
  id: number
  item: number
  actor: string | null
  actor_name: string | null
  data: Record<string, unknown>
  created_at: string
}

/** Deleted items of a collection; `null` when the caller may not list them. */
export function useDeleted(collection: string, enabled: boolean) {
  return useQuery({
    queryKey: ['deleted', collection],
    queryFn: () => api.get<{ data: Deleted[]; meta: { total: number } }>(`/admin/items/${collection}/deleted`, { limit: 100 })
      .catch((e) => (e instanceof ApiError && e.status === 403 ? null : Promise.reject(e))),
    enabled,
  })
}

export function DeletedSheet({ collection: c, open, onClose }: { collection: Collection; open: boolean; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const navigate = useNavigate()
  const list = useDeleted(c.name, open)
  const [note, setNote] = useState<string | null>(null)
  const restore = useMutation({
    mutationFn: (rev: number) => api.post<{ data: { id: number | null }; meta: { skipped: { field: string }[] } }>(`/admin/items/${c.name}/deleted/${rev}/restore`),
    onMutate: () => setNote(null),
    onSuccess: async (res) => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: ['deleted', c.name] }),
        qc.invalidateQueries({ queryKey: ['items', c.name] }),
      ])
      const skipped = res.meta.skipped.map((s) => {
        const f = c.fields.find((x) => x.name === s.field)
        return f ? fieldLabel(f, locale) : s.field
      })
      if (skipped.length) setNote(t('deleted.skipped', { fields: skipped.join(i18n.dir() === 'rtl' ? '، ' : ', ') }))
      else if (res.data.id) navigate(`/content/${c.name}/${res.data.id}`)
    },
  })
  const when = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' })
  const rows = list.data?.data ?? []

  return (
    <Sheet open={open} onClose={onClose} title={t('deleted.title')}
      description={list.data ? t('deleted.count', { count: list.data.meta.total }) : undefined}>
      {note && <p role="status" className="mb-4 rounded-md border border-warning/40 bg-warning/10 px-3 py-2 text-sm">{note}</p>}
      {restore.error && <div className="mb-4"><ErrorNote>{restore.error instanceof ApiError ? restore.error.message : String(restore.error)}</ErrorNote></div>}
      {list.isLoading && <Skeleton className="h-20" />}
      {list.error && <ErrorNote>{list.error instanceof ApiError ? list.error.message : String(list.error)}</ErrorNote>}
      {list.data === null && <p className="text-sm text-muted-foreground">{t('deleted.forbidden')}</p>}
      {list.data && rows.length === 0 && <p className="py-10 text-center text-sm text-muted-foreground">{t('deleted.empty')}</p>}
      <ul className="divide-y">
        {rows.map((r) => (
          <li key={r.id} className="flex items-center gap-3 py-3">
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm font-medium" dir="auto">{displayRow(c, r.data)}</p>
              <p className="text-xs text-muted-foreground">
                <span className="tabular-nums">#{r.item}</span>
                {' · '}<time dateTime={r.created_at}>{when.format(new Date(r.created_at))}</time>
                {(r.actor_name ?? r.actor) && <> · <span dir="auto">{r.actor_name ?? r.actor}</span></>}
              </p>
            </div>
            <Button size="sm" variant="outline" disabled={restore.isPending}
              onClick={() => void ask(t('deleted.confirm'), { action: t('deleted.restore') }).then((ok) => ok && restore.mutate(r.id))}>
              <ArchiveRestore />{t('deleted.restore')}
            </Button>
          </li>
        ))}
      </ul>
    </Sheet>
  )
}

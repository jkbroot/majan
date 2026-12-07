import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Database, LayoutDashboard, Plus, Trash2 } from 'lucide-react'
import { type CSSProperties, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Input, Label, Select } from '@/components/ui/input'
import { EmptyState, PageHeader, Skeleton } from '@/components/ui/misc'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api } from '@/lib/api'
import type { Collection } from '@/lib/types'

import { Widget, type WidgetDef, type WidgetKind, type WidgetQuery } from './widget'

const KEY = 'main'

export function DashboardPage() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [adding, setAdding] = useState(false)
  // The dashboard layout is shared by every tenant: platform admins design it.
  const editable = useIsPlatformAdmin()
  const collections = useQuery({ queryKey: ['collections'], queryFn: () => api.get<{ data: Collection[] }>('/admin/collections').then((r) => r.data) })
  const dashboard = useQuery({
    queryKey: ['dashboard', KEY],
    queryFn: () => api.get<{ data: { widgets: WidgetDef[] } }>(`/admin/dashboards/${KEY}`).then((r) => r.data.widgets),
  })
  const save = useMutation({
    mutationFn: (widgets: WidgetDef[]) => api.put<unknown>(`/admin/dashboards/${KEY}`, { widgets }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['dashboard', KEY] }),
  })

  const list = collections.data ?? []
  const saved = dashboard.data ?? []
  // Sensible defaults until the user designs their own dashboard.
  const widgets: WidgetDef[] = saved.length
    ? saved
    : list.slice(0, 4).map((c, i): WidgetDef => ({
        kind: 'metric',
        title: { ar: c.labels?.ar ?? c.name, en: c.labels?.en ?? c.name },
        query: { collection: c.name, aggregate: 'count' },
        x: (i % 4) * 3, y: 0, w: 3, h: 2,
      })).concat(
        list[0]
          ? [{ kind: 'line' as const, title: { ar: t('dashboard.growth'), en: t('dashboard.growth') }, query: { collection: list[0].name, aggregate: 'count' as const, time_bucket: 'month' as const }, x: 0, y: 2, w: 12, h: 6 }]
          : [],
      )

  return (
    <>
      <PageHeader
        title={t('dashboard.title')}
        description={t('dashboard.subtitle')}
        actions={editable && list.length > 0 && <Button onClick={() => setAdding(true)}><Plus />{t('dashboard.add_widget')}</Button>}
      />
      {collections.isLoading || dashboard.isLoading ? (
        <div className="grid grid-cols-12 gap-4">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="col-span-12 h-28 sm:col-span-6 lg:col-span-3" />)}</div>
      ) : list.length === 0 ? (
        <EmptyState icon={Database} title={t('dashboard.empty')} action={editable && <Link to="/model"><Button>{t('model.new')}</Button></Link>} />
      ) : (
        <div className="grid grid-cols-12 gap-4">
          {widgets.map((w, i) => (
            <div key={i} className="group relative col-span-12 md:[grid-column:span_var(--w)/span_var(--w)]" style={{ '--w': w.w } as CSSProperties}>
              <Widget def={w} />
              {editable && saved.length > 0 && (
                <Button variant="ghost" size="icon" className="absolute end-2 top-2 opacity-0 group-hover:opacity-100" onClick={() => save.mutate(saved.filter((_, j) => j !== i))} aria-label="remove">
                  <Trash2 />
                </Button>
              )}
            </div>
          ))}
        </div>
      )}
      <AddWidgetDialog
        open={adding}
        collections={list}
        onClose={() => setAdding(false)}
        onAdd={(w) => {
          save.mutate([...(saved.length ? saved : widgets), w])
          setAdding(false)
        }}
      />
    </>
  )
}

function AddWidgetDialog({ open, onClose, onAdd, collections }: { open: boolean; onClose: () => void; onAdd: (w: WidgetDef) => void; collections: Collection[] }) {
  const { t, i18n } = useTranslation()
  const [title, setTitle] = useState('')
  const [kind, setKind] = useState<WidgetKind>('metric')
  const [query, setQuery] = useState<WidgetQuery>({ collection: collections[0]?.name ?? '', aggregate: 'count' })
  const current = collections.find((c) => c.name === query.collection) ?? collections[0]
  const numeric = current?.fields.filter((f) => ['integer', 'big_integer', 'decimal'].includes(f.type)) ?? []
  const groupable = current?.fields.filter((f) => ['string', 'boolean', 'integer'].includes(f.type) && !('translations' in f && f.translations)) ?? []
  const width = kind === 'metric' ? 3 : 6

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={<span className="flex items-center gap-2"><LayoutDashboard className="size-4" />{t('dashboard.add_widget')}</span>}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button onClick={() => onAdd({ kind, title: { [i18n.resolvedLanguage ?? 'en']: title || query.collection }, query: { ...query, collection: query.collection || current?.name || '' }, x: 0, y: 99, w: width, h: 6 })}>
            {t('dashboard.add_widget')}
          </Button>
        </>
      }
    >
      <div className="grid gap-4 sm:grid-cols-2">
        <div className="space-y-1.5 sm:col-span-2">
          <Label>Title</Label>
          <Input value={title} onChange={(e) => setTitle(e.target.value)} />
        </div>
        <div className="space-y-1.5">
          <Label>Type</Label>
          <Select value={kind} onChange={(e) => setKind(e.target.value as WidgetKind)}>
            {['metric', 'line', 'bar', 'pie', 'table'].map((k) => <option key={k} value={k}>{k}</option>)}
          </Select>
        </div>
        <div className="space-y-1.5">
          <Label>{t('nav.collections')}</Label>
          <Select value={query.collection} onChange={(e) => setQuery({ collection: e.target.value, aggregate: 'count' })}>
            {collections.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </Select>
        </div>
        <div className="space-y-1.5">
          <Label>Aggregate</Label>
          <Select value={query.aggregate} onChange={(e) => setQuery({ ...query, aggregate: e.target.value as WidgetQuery['aggregate'], field: numeric[0]?.name })}>
            <option value="count">count</option>
            {numeric.length > 0 && ['sum', 'avg', 'min', 'max'].map((a) => <option key={a} value={a}>{a}</option>)}
          </Select>
        </div>
        {query.aggregate !== 'count' && (
          <div className="space-y-1.5">
            <Label>Field</Label>
            <Select value={query.field} onChange={(e) => setQuery({ ...query, field: e.target.value })}>
              {numeric.map((f) => <option key={f.name} value={f.name}>{f.name}</option>)}
            </Select>
          </div>
        )}
        {kind === 'line' && (
          <div className="space-y-1.5">
            <Label>Time bucket</Label>
            <Select value={query.time_bucket ?? 'month'} onChange={(e) => setQuery({ ...query, group_by: undefined, time_bucket: e.target.value as WidgetQuery['time_bucket'] })}>
              {['day', 'week', 'month', 'year'].map((b) => <option key={b} value={b}>{b}</option>)}
            </Select>
          </div>
        )}
        {(kind === 'bar' || kind === 'pie' || kind === 'table') && (
          <div className="space-y-1.5">
            <Label>Group by</Label>
            <Select value={query.group_by ?? ''} onChange={(e) => setQuery({ ...query, time_bucket: undefined, group_by: e.target.value || undefined })}>
              <option value="">—</option>
              {groupable.map((f) => <option key={f.name} value={f.name}>{f.name}</option>)}
            </Select>
          </div>
        )}
      </div>
    </Dialog>
  )
}

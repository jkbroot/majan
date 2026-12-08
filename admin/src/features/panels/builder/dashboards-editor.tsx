// Dashboards: a live grid of widgets; drag to reorder, click to edit.
import { BarChart3, FileText, Hash, Link2, List, Pencil, Plus, Table2 } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { FormRow, Input, Select } from '@/components/ui/input'
import { EmptyState } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { collectionLabel, FILES } from '@/lib/schema'
import type { Collection } from '@/lib/types'
import { cn } from '@/lib/cn'

import { type Linker, spanClass, WidgetView } from '../runtime/widget-view'
import { type Aggregate, type ChartType, type Dashboard, type PanelDef, pick, type TimeBucket, TONES, type Tone, type Widget, type WidgetKind, type WidgetQuery } from '../types'
import { FieldChips, FieldSelect, Grip, Group, IconInput, JsonInput, LabelsInput, move, RemoveButton, RolesInput, TargetInput, useDragList } from './controls'
import { freshKey, newDashboard, newWidget, sortable, WIDGET_TYPES, type WidgetType } from './defaults'

const ICON: Record<WidgetType, typeof Hash> = { stat: Hash, chart: BarChart3, table: Table2, list: List, markdown: FileText, links: Link2 }
const noLink: Linker = { href: () => null, go: () => {}, item: () => {} }

export function DashboardsEditor({ def, all, onChange }: { def: PanelDef; all: Collection[]; onChange: (d: PanelDef) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [current, setCurrent] = useState(def.dashboards[0]?.key ?? '')
  const d = def.dashboards.find((x) => x.key === current) ?? def.dashboards[0]
  const setDashboard = (next: Dashboard) => onChange({ ...def, dashboards: def.dashboards.map((x) => (x.key === d?.key ? next : x)) })
  const add = () => {
    const nd = newDashboard(def.dashboards.map((x) => x.key))
    onChange({ ...def, dashboards: [...def.dashboards, nd], home: def.home ?? { type: 'dashboard', key: nd.key } })
    setCurrent(nd.key)
  }
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        {def.dashboards.map((x) => (
          <button key={x.key} type="button" onClick={() => setCurrent(x.key)}
            className={cn('cursor-pointer rounded-md border px-3 py-1 text-sm', x.key === d?.key ? 'border-primary bg-accent font-medium' : 'text-muted-foreground')}>
            {pick(x.label, locale, x.key)}
          </button>
        ))}
        <Button variant="ghost" size="sm" onClick={add}><Plus />{t('panels.add_dashboard')}</Button>
      </div>
      {!d ? (
        <EmptyState icon={BarChart3} title={t('panels.no_dashboards')} hint={t('panels.no_dashboards_hint')} action={<Button onClick={add}><Plus />{t('panels.add_dashboard')}</Button>} />
      ) : (
        <DashboardEditor key={d.key} def={def} d={d} all={all} onChange={setDashboard}
          onRemove={() => onChange({ ...def, dashboards: def.dashboards.filter((x) => x.key !== d.key) })}
          onRename={(key) => onChange({ ...def, dashboards: def.dashboards.map((x) => (x.key === d.key ? { ...x, key } : x)) })} />
      )}
    </div>
  )
}

function DashboardEditor({ def, d, all, onChange, onRemove, onRename }: {
  def: PanelDef
  d: Dashboard
  all: Collection[]
  onChange: (d: Dashboard) => void
  onRemove: () => void
  onRename: (key: string) => void
}) {
  const { t } = useTranslation()
  const [editing, setEditing] = useState<string | null>(null)
  const drag = useDragList((from, to) => onChange({ ...d, widgets: move(d.widgets, from, to) }), 'widget')
  // The preview runs against the definition being edited, not the saved one.
  const source = useMemo(() => ({ kind: 'preview' as const, def }), [def])
  const w = d.widgets.find((x) => x.id === editing)
  const add = (type: WidgetType) => {
    const nw = newWidget(type, def, all)
    onChange({ ...d, widgets: [...d.widgets, nw] })
    setEditing(nw.id)
  }
  return (
    <div className="space-y-4">
      <Card className="grid gap-4 p-4 sm:grid-cols-[1fr_12rem_auto]">
        <LabelsInput value={d.label} onChange={(label) => onChange({ ...d, label })} />
        <IconInput value={d.icon} onChange={(icon) => onChange({ ...d, icon })} />
        <div className="flex items-center gap-2">
          <Input dir="ltr" className="w-32 font-mono" defaultValue={d.key} aria-label={t('panels.key')}
            onBlur={(e) => e.target.value.trim() && e.target.value.trim() !== d.key && onRename(freshKey(e.target.value.trim(), def.dashboards.map((x) => x.key)))} />
          <RemoveButton label={t('panels.delete')} onClick={() => void ask(t('panels.delete_dashboard_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && onRemove())} />
        </div>
        <div className="sm:col-span-3"><RolesInput value={d.roles} onChange={(roles) => onChange({ ...d, roles })} /></div>
      </Card>
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-sm text-muted-foreground">{t('panels.add_widget')}:</span>
        {WIDGET_TYPES.map((type) => {
          const Icon = ICON[type]
          return <Button key={type} variant="outline" size="sm" onClick={() => add(type)}><Icon />{t(`panels.widget_${type}`)}</Button>
        })}
      </div>
      {d.widgets.length === 0 ? (
        <EmptyState icon={BarChart3} title={t('panels.no_widgets')} />
      ) : (
        <div className="grid grid-cols-12 gap-4 rounded-xl border border-dashed bg-muted/20 p-4">
          {d.widgets.map((x, i) => (
            <div key={x.id} {...drag.props(i)} className={cn('group relative', spanClass(x.span), drag.over === i && 'rounded-xl ring-2 ring-primary')}>
              <div className="absolute end-2 top-2 z-10 flex gap-1 rounded-md border bg-card p-0.5 opacity-0 shadow-sm transition-opacity group-hover:opacity-100 group-focus-within:opacity-100">
                <span className="p-1"><Grip /></span>
                <button type="button" aria-label={t('panels.edit')} onClick={() => setEditing(x.id)} className="cursor-pointer rounded p-1 hover:bg-muted"><Pencil className="size-3.5" /></button>
                <RemoveButton label={t('panels.delete')} onClick={() => onChange({ ...d, widgets: d.widgets.filter((y) => y.id !== x.id) })} />
              </div>
              <div className={cn('pointer-events-none', editing === x.id && 'rounded-xl ring-2 ring-primary')}>
                <WidgetView w={x} def={def} source={source} all={all} linker={noLink} />
              </div>
            </div>
          ))}
        </div>
      )}
      <Sheet open={!!w} onClose={() => setEditing(null)} title={w ? t(`panels.widget_${w.kind.type}`) : ''}>
        {w && <WidgetEditor w={w} def={def} all={all} onChange={(nw) => onChange({ ...d, widgets: d.widgets.map((y) => (y.id === w.id ? nw : y)) })} />}
      </Sheet>
    </div>
  )
}

const AGGREGATES: Aggregate[] = ['count', 'sum', 'avg', 'min', 'max']
const BUCKETS: TimeBucket[] = ['hour', 'day', 'week', 'month', 'year']
const CHARTS: ChartType[] = ['bar', 'line', 'area', 'pie']

function WidgetEditor({ w, def, all, onChange }: { w: Widget; def: PanelDef; all: Collection[]; onChange: (w: Widget) => void }) {
  const { t } = useTranslation()
  const k = w.kind
  const setKind = (kind: WidgetKind) => onChange({ ...w, kind })
  return (
    <div className="space-y-6">
      <Group title={t('panels.widget_title')}><LabelsInput value={w.title} onChange={(title) => onChange({ ...w, title })} /></Group>
      <div className="grid gap-3 sm:grid-cols-2">
        <FormRow label={t('panels.widget_width')}>
          <Select value={String(w.span)} onChange={(e) => onChange({ ...w, span: Number(e.target.value) })}>
            {[3, 4, 6, 8, 9, 12].map((n) => <option key={n} value={n}>{n} / 12</option>)}
          </Select>
        </FormRow>
        <FormRow label={t('panels.widget_height')}>
          <Select value={String(w.rows)} onChange={(e) => onChange({ ...w, rows: Number(e.target.value) })}>
            {[1, 2, 3, 4].map((n) => <option key={n} value={n}>{n}</option>)}
          </Select>
        </FormRow>
      </div>
      <Group title={t('panels.who_sees')}><RolesInput value={w.roles} onChange={(roles) => onChange({ ...w, roles })} /></Group>
      <hr />
      {(k.type === 'stat' || k.type === 'chart') && (
        <>
          {k.type === 'chart' && (
            <FormRow label={t('panels.chart_type')}>
              <Select value={k.chart} onChange={(e) => setKind({ ...k, chart: e.target.value as ChartType })}>
                {CHARTS.map((c) => <option key={c} value={c}>{t(`panels.chart_${c}`)}</option>)}
              </Select>
            </FormRow>
          )}
          <QueryEditor q={k.query} all={all} grouped={k.type === 'chart'} onChange={(query) => setKind({ ...k, query })} />
          <FormRow label={t('panels.tone')}>
            <div className="flex flex-wrap gap-1.5">
              {TONES.map((tone: Tone) => (
                <button key={tone} type="button" onClick={() => setKind({ ...k, tone })}
                  className={cn('cursor-pointer rounded-full border px-2.5 py-0.5 text-xs', (k.tone ?? 'primary') === tone ? 'border-primary bg-accent font-medium' : 'text-muted-foreground')}>
                  {t(`panels.tone_${tone}`)}
                </button>
              ))}
            </div>
          </FormRow>
        </>
      )}
      {k.type === 'stat' && (
        <>
          <div className="grid gap-3 sm:grid-cols-3">
            <FormRow label={t('panels.trend')}>
              <Select value={k.trend ?? ''} onChange={(e) => setKind({ ...k, trend: (e.target.value || undefined) as TimeBucket | undefined })}>
                <option value="">—</option>
                {BUCKETS.map((b) => <option key={b} value={b}>{t(`panels.bucket_${b}`)}</option>)}
              </Select>
            </FormRow>
            <FormRow label={t('panels.prefix')}><Input maxLength={20} value={k.prefix ?? ''} onChange={(e) => setKind({ ...k, prefix: e.target.value || undefined })} /></FormRow>
            <FormRow label={t('panels.suffix')}><Input maxLength={20} value={k.suffix ?? ''} onChange={(e) => setKind({ ...k, suffix: e.target.value || undefined })} /></FormRow>
          </div>
          <FormRow label={t('panels.stat_link')}><TargetInput def={def} value={k.link} allowNone onChange={(link) => setKind({ ...k, link })} /></FormRow>
        </>
      )}
      {(k.type === 'table' || k.type === 'list') && <ItemsWidgetEditor k={k} def={def} all={all} onChange={setKind} />}
      {k.type === 'markdown' && (
        <FormRow label={t('panels.markdown_body')} hint={t('panels.markdown_hint')}>
          <LabelsInput multiline value={k.body} onChange={(body) => setKind({ ...k, body: body ?? {} })} />
        </FormRow>
      )}
      {k.type === 'links' && (
        <div className="space-y-3">
          {k.links.map((l, i) => (
            <div key={i} className="space-y-2 rounded-lg border p-3">
              <div className="flex items-start gap-2">
                <div className="flex-1"><TargetInput def={def} value={l.target} onChange={(target) => target && setKind({ ...k, links: k.links.map((x, j) => (j === i ? { ...x, target } : x)) })} /></div>
                <RemoveButton label={t('panels.delete')} onClick={() => setKind({ ...k, links: k.links.filter((_, j) => j !== i) })} />
              </div>
              <LabelsInput value={l.label} placeholder={t('panels.custom_label')} onChange={(label) => setKind({ ...k, links: k.links.map((x, j) => (j === i ? { ...x, label } : x)) })} />
              <IconInput value={l.icon} onChange={(icon) => setKind({ ...k, links: k.links.map((x, j) => (j === i ? { ...x, icon } : x)) })} />
            </div>
          ))}
          <Button variant="outline" size="sm" onClick={() => setKind({ ...k, links: [...k.links, { target: { type: 'url', url: 'https://' } }] })}><Plus />{t('panels.add_link')}</Button>
        </div>
      )}
    </div>
  )
}

function QueryEditor({ q, all, grouped, onChange }: { q: WidgetQuery; all: Collection[]; grouped: boolean; onChange: (q: WidgetQuery) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const c = all.find((x) => x.name === q.collection)
  const numeric = (n: string) => !!c?.fields.some((f) => f.name === n && !f.relation && ['integer', 'big_integer', 'decimal'].includes(f.type))
  const dated = (n: string) => n === 'created_at' || n === 'updated_at'
  const usable = all.filter((x) => x.name !== FILES && !x.name.startsWith('majan_'))
  const by = q.time_bucket ? 'time' : 'field'
  return (
    <div className="space-y-3">
      <div className="grid gap-3 sm:grid-cols-2">
        <FormRow label={t('panels.collection')}>
          <Select value={q.collection} onChange={(e) => onChange({ collection: e.target.value, aggregate: 'count', ...(grouped ? { time_bucket: q.time_bucket ?? 'day', limit: q.limit } : {}) })}>
            {usable.map((x) => <option key={x.name} value={x.name}>{collectionLabel(x, locale)}</option>)}
          </Select>
        </FormRow>
        <FormRow label={t('panels.aggregate')}>
          <Select value={q.aggregate} onChange={(e) => {
            const aggregate = e.target.value as Aggregate
            onChange({ ...q, aggregate, field: aggregate === 'count' ? undefined : q.field ?? c?.fields.find((f) => numeric(f.name))?.name })
          }}>
            {AGGREGATES.map((a) => <option key={a} value={a}>{t(`panels.agg_${a}`)}</option>)}
          </Select>
        </FormRow>
      </div>
      {q.aggregate !== 'count' && (
        <FormRow label={t('panels.of_field')}>
          <FieldSelect c={c} system={false} value={q.field} filter={numeric} onChange={(field) => onChange({ ...q, field })} />
        </FormRow>
      )}
      {grouped && (
        <div className="grid gap-3 sm:grid-cols-3">
          <FormRow label={t('panels.group_by')}>
            <Select value={by} onChange={(e) => onChange(e.target.value === 'time' ? { ...q, group_by: undefined, time_bucket: 'day' } : { ...q, time_bucket: undefined, group_by: c?.fields.find((f) => !f.relation || f.relation.kind === 'm2o')?.name })}>
              <option value="time">{t('panels.by_time')}</option>
              <option value="field">{t('panels.by_field')}</option>
            </Select>
          </FormRow>
          {by === 'time' ? (
            <FormRow label={t('panels.bucket')}>
              <Select value={q.time_bucket} onChange={(e) => onChange({ ...q, time_bucket: e.target.value as TimeBucket })}>
                {BUCKETS.map((b) => <option key={b} value={b}>{t(`panels.bucket_${b}`)}</option>)}
              </Select>
            </FormRow>
          ) : (
            <FormRow label={t('panels.field')}>
              <FieldSelect c={c} value={q.group_by} filter={(n) => !dated(n) && n !== 'id' && !c?.fields.some((f) => f.name === n && (f.relation?.kind === 'o2m' || f.relation?.kind === 'm2m' || f.type === 'json'))} onChange={(group_by) => onChange({ ...q, group_by })} />
            </FormRow>
          )}
          <FormRow label={t('panels.limit')}>
            <Input type="number" min={1} max={500} value={q.limit ?? ''} onChange={(e) => onChange({ ...q, limit: e.target.value ? Number(e.target.value) : undefined })} />
          </FormRow>
        </div>
      )}
      <FormRow label={t('panels.filter')}><JsonInput value={q.filter} onChange={(filter) => onChange({ ...q, filter })} /></FormRow>
    </div>
  )
}

type ItemsKind = Extract<WidgetKind, { type: 'table' | 'list' }>

function ItemsWidgetEditor({ k, def, all, onChange }: { k: ItemsKind; def: PanelDef; all: Collection[]; onChange: (k: ItemsKind) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const r = def.resources.find((x) => x.key === k.resource)
  const c = all.find((x) => x.name === r?.collection)
  const shown = (n: string) => !c?.fields.some((f) => f.name === n && f.relation?.kind === 'o2m')
  if (!def.resources.length) return <p className="text-sm text-muted-foreground">{t('panels.needs_resource')}</p>
  const sortField = k.sort?.replace(/^-/, '')
  const desc = k.sort?.startsWith('-') ?? false
  return (
    <div className="space-y-4">
      <FormRow label={t('panels.resource')}>
        <Select value={k.resource} onChange={(e) => {
          const nr = def.resources.find((x) => x.key === e.target.value)
          const nc = all.find((x) => x.name === nr?.collection)
          const first = nc?.fields.find((f) => !f.meta?.hidden && f.relation?.kind !== 'o2m' && f.relation?.kind !== 'm2m')?.name ?? 'id'
          onChange(k.type === 'table' ? { ...k, resource: e.target.value, columns: [first], sort: '-id', filter: undefined } : { ...k, resource: e.target.value, title: first, subtitle: undefined, sort: '-id', filter: undefined })
        }}>
          {def.resources.map((x) => <option key={x.key} value={x.key}>{pick(x.label, locale, x.key)}</option>)}
        </Select>
      </FormRow>
      {k.type === 'table' ? (
        <FormRow label={t('panels.columns')} hint={t('panels.table_columns_hint')}>
          <FieldChips c={c} value={k.columns} filter={shown} onChange={(columns) => onChange({ ...k, columns: columns.slice(0, 8) })} />
        </FormRow>
      ) : (
        <div className="grid gap-3 sm:grid-cols-2">
          <FormRow label={t('panels.list_title')}><FieldSelect c={c} value={k.title} filter={shown} onChange={(title) => title && onChange({ ...k, title })} /></FormRow>
          <FormRow label={t('panels.list_subtitle')}><FieldSelect c={c} value={k.subtitle} none="—" filter={shown} onChange={(subtitle) => onChange({ ...k, subtitle })} /></FormRow>
        </div>
      )}
      <div className="grid gap-3 sm:grid-cols-3">
        <FormRow label={t('panels.sort')}>
          <FieldSelect c={c} value={sortField} none={t('panels.default_sort')} filter={(n) => sortable(c, n)} onChange={(v) => onChange({ ...k, sort: v ? `${desc ? '-' : ''}${v}` : undefined })} />
        </FormRow>
        <FormRow label={t('panels.direction')}>
          <Select value={desc ? 'desc' : 'asc'} disabled={!sortField} onChange={(e) => onChange({ ...k, sort: `${e.target.value === 'desc' ? '-' : ''}${sortField}` })}>
            <option value="asc">{t('panels.ascending')}</option>
            <option value="desc">{t('panels.descending')}</option>
          </Select>
        </FormRow>
        <FormRow label={t('panels.limit')}>
          <Input type="number" min={1} max={50} value={k.limit} onChange={(e) => onChange({ ...k, limit: Math.max(1, Math.min(50, Number(e.target.value) || 5)) })} />
        </FormRow>
      </div>
      <FormRow label={t('panels.filter')}><JsonInput value={k.filter} onChange={(filter) => onChange({ ...k, filter })} /></FormRow>
    </div>
  )
}

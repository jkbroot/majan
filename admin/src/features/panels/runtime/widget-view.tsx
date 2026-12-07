// One dashboard widget of the app panel. The same component draws the live
// panel (data from `/panel/{key}/widgets/…`, the stored query run with the
// viewer's policies) and the builder's preview (the admin's own queries).
import { useQuery } from '@tanstack/react-query'
import { ArrowUpRight, ExternalLink } from 'lucide-react'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Area, AreaChart, Bar, BarChart, CartesianGrid, Cell, Line, LineChart, Pie, PieChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts'

import { Card } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/misc'
import { iconFor } from '@/features/content/interfaces/icons'
import { DisplayValue } from '@/features/content/interfaces/displays'
import { Markdown } from '@/features/content/interfaces/markdown'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'
import { displayRow, fieldLabel } from '@/lib/schema'
import type { Collection, Field, ListResponse, Row } from '@/lib/types'

import { fieldOf, widgetFields } from './fields'
import { type PanelDef, pick, type Point, type Target, type Tone, type Widget, type WidgetData, type WidgetQuery } from '../types'

const TONE_VAR: Record<Tone, string> = {
  primary: 'var(--primary)',
  success: 'var(--success)',
  warning: 'var(--warning)',
  danger: 'var(--danger)',
  info: 'var(--chart-2)',
  neutral: 'var(--muted-foreground)',
}
const PALETTE = ['var(--chart-1)', 'var(--chart-2)', 'var(--chart-3)', 'var(--chart-4)', 'var(--chart-5)']

/** Where a widget's numbers come from. */
export type WidgetSource =
  | { kind: 'panel'; panel: string; dashboard: string }
  | { kind: 'preview'; def: PanelDef }

async function aggregate(q: WidgetQuery): Promise<Point[]> {
  return (await api.post<{ data: Point[] }>('/admin/insights/query', q)).data
}

/** The builder runs the widget's queries itself, with the admin's permissions. */
async function preview(w: Widget, def: PanelDef, all: Collection[]): Promise<WidgetData> {
  const k = w.kind
  switch (k.type) {
    case 'stat': {
      const [one, trend] = await Promise.all([
        aggregate(k.query),
        k.trend ? aggregate({ ...k.query, time_bucket: k.trend, limit: 500 }) : Promise.resolve(null),
      ])
      return { value: one[0]?.value ?? null, trend: trend ? trend.slice(-30) : null }
    }
    case 'chart':
      return { points: await aggregate(k.query) }
    case 'table':
    case 'list': {
      const r = def.resources.find((x) => x.key === k.resource)
      if (!r) return { rows: [] }
      const c = all.find((x) => x.name === r.collection)
      const names = k.type === 'table' ? k.columns : [k.title, ...(k.subtitle ? [k.subtitle] : [])]
      const res = await api.get<ListResponse<Row>>(`/admin/items/${r.collection}`, {
        fields: widgetFields(c, all, names),
        sort: k.sort,
        limit: k.limit,
        filter: k.filter ? JSON.stringify(k.filter) : undefined,
      })
      return { rows: res.data }
    }
    default:
      return {}
  }
}

export function useWidgetData(w: Widget, source: WidgetSource, all: Collection[], locale: string) {
  const needs = !['markdown', 'links'].includes(w.kind.type)
  return useQuery({
    queryKey: source.kind === 'panel'
      ? ['panel-widget', source.panel, source.dashboard, w.id, locale]
      : ['panel-widget-preview', JSON.stringify(w.kind), locale],
    queryFn: () =>
      source.kind === 'panel'
        ? api.get<{ data: WidgetData }>(`/panel/${source.panel}/widgets/${source.dashboard}/${w.id}`, { locale }).then((r) => r.data)
        : preview(w, source.def, all),
    enabled: needs,
    staleTime: 30_000,
  })
}

function formatLabel(label: string | null, bucket: string | undefined, locale: string) {
  if (label === null) return '—'
  if (!bucket) return label
  const d = new Date(label)
  if (Number.isNaN(d.getTime())) return label
  const opts: Intl.DateTimeFormatOptions =
    bucket === 'year' ? { year: 'numeric' } : bucket === 'month' ? { month: 'short', year: '2-digit' }
      : bucket === 'hour' ? { hour: 'numeric', day: 'numeric' } : { day: 'numeric', month: 'short' }
  return new Intl.DateTimeFormat(locale, opts).format(d)
}

/** How links, stats and navigation reach their target. */
export interface Linker {
  href: (t: Target) => string | null
  go: (t: Target) => void
  /** Opens one item of a resource. */
  item: (resource: string, id: number) => void
}

function TargetLink({ target, linker, children, className }: { target: Target; linker: Linker; children: ReactNode; className?: string }) {
  if (target.type === 'url') {
    const external = /^https?:\/\//.test(target.url)
    return <a href={target.url} target={external ? '_blank' : undefined} rel={external ? 'noreferrer' : undefined} className={className}>{children}</a>
  }
  const href = linker.href(target)
  return <a href={href ?? '#'} onClick={(e) => { e.preventDefault(); linker.go(target) }} className={className}>{children}</a>
}

export function WidgetView({ w, def, source, all, linker }: {
  w: Widget
  def: PanelDef
  source: WidgetSource
  all: Collection[]
  linker: Linker
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const { data, isLoading, isError } = useWidgetData(w, source, all, locale)
  const fmt = new Intl.NumberFormat(locale, { maximumFractionDigits: 2 })
  const k = w.kind
  const resource = k.type === 'table' || k.type === 'list' ? def.resources.find((r) => r.key === k.resource) : undefined
  const collection = all.find((c) => c.name === (resource?.collection ?? (k.type === 'stat' || k.type === 'chart' ? k.query.collection : '')))
  const fallback =
    resource ? pick(resource.label, locale, collection ? pick(collection.labels, locale, collection.name) : resource.key)
      : collection ? pick(collection.labels, locale, collection.name) : ''
  const title = pick(w.title, locale, fallback)
  const tone = (k.type === 'stat' || k.type === 'chart') && k.tone ? TONE_VAR[k.tone] : 'var(--chart-1)'
  const height = w.rows * 7.5

  const body = (): ReactNode => {
    if (isLoading) return <Skeleton className="h-full min-h-16 w-full" />
    if (isError) return <p className="text-sm text-muted-foreground">{t('app_panel.widget_error')}</p>
    switch (k.type) {
      case 'stat': {
        const value = data?.value
        const trend = (data?.trend ?? []).map((p) => ({ label: p.label, value: Number(p.value ?? 0) }))
        const n = value === null || value === undefined ? null : Number(value)
        return (
          <div className="flex h-full flex-col justify-between gap-3">
            <p className="text-3xl font-semibold tracking-tight tabular-nums">
              {k.prefix && <span className="me-1 text-lg text-muted-foreground">{k.prefix}</span>}
              {n === null || Number.isNaN(n) ? '—' : fmt.format(n)}
              {k.suffix && <span className="ms-1 text-lg text-muted-foreground">{k.suffix}</span>}
            </p>
            {trend.length > 1 && (
              <div className="h-12" dir="ltr">
                <ResponsiveContainer width="100%" height="100%">
                  <AreaChart data={trend} margin={{ top: 2, bottom: 0, left: 0, right: 0 }}>
                    <defs>
                      <linearGradient id={`spark-${w.id}`} x1="0" y1="0" x2="0" y2="1">
                        <stop offset="0%" stopColor={tone} stopOpacity={0.35} />
                        <stop offset="100%" stopColor={tone} stopOpacity={0} />
                      </linearGradient>
                    </defs>
                    <Area dataKey="value" stroke={tone} strokeWidth={2} fill={`url(#spark-${w.id})`} isAnimationActive={false} />
                  </AreaChart>
                </ResponsiveContainer>
              </div>
            )}
          </div>
        )
      }
      case 'chart': {
        const points = (data?.points ?? []).map((p) => ({ label: formatLabel(p.label, k.query.time_bucket, locale), value: Number(p.value ?? 0) }))
        if (!points.length) return <p className="grid h-full place-items-center text-sm text-muted-foreground">{t('app_panel.no_data')}</p>
        const axis = { tick: { fontSize: 11, fill: 'var(--muted-foreground)' }, axisLine: false, tickLine: false } as const
        return (
          <div className="h-full" dir="ltr">
            <ResponsiveContainer width="100%" height="100%">
              {k.chart === 'pie' ? (
                <PieChart>
                  <Tooltip />
                  <Pie data={points} dataKey="value" nameKey="label" innerRadius="55%" outerRadius="85%" paddingAngle={2}>
                    {points.map((_, i) => <Cell key={i} fill={PALETTE[i % PALETTE.length]} />)}
                  </Pie>
                </PieChart>
              ) : k.chart === 'bar' ? (
                <BarChart data={points}>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" vertical={false} />
                  <XAxis dataKey="label" {...axis} />
                  <YAxis {...axis} width={40} />
                  <Tooltip cursor={{ fill: 'var(--muted)' }} />
                  <Bar dataKey="value" fill={tone} radius={[6, 6, 0, 0]} />
                </BarChart>
              ) : k.chart === 'line' ? (
                <LineChart data={points}>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" vertical={false} />
                  <XAxis dataKey="label" {...axis} />
                  <YAxis {...axis} width={40} />
                  <Tooltip />
                  <Line dataKey="value" stroke={tone} strokeWidth={2} dot={false} />
                </LineChart>
              ) : (
                <AreaChart data={points}>
                  <defs>
                    <linearGradient id={`fill-${w.id}`} x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor={tone} stopOpacity={0.3} />
                      <stop offset="100%" stopColor={tone} stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" vertical={false} />
                  <XAxis dataKey="label" {...axis} />
                  <YAxis {...axis} width={40} />
                  <Tooltip />
                  <Area dataKey="value" stroke={tone} strokeWidth={2} fill={`url(#fill-${w.id})`} />
                </AreaChart>
              )}
            </ResponsiveContainer>
          </div>
        )
      }
      case 'table': {
        const rows = (data?.rows ?? []) as Row[]
        if (!rows.length) return <p className="text-sm text-muted-foreground">{t('app_panel.no_items')}</p>
        const cols = k.columns.map((n) => fieldOf(collection, n)).filter((f): f is Field => !!f)
        return (
          <div className="-mx-5 -my-4 overflow-x-auto">
            <table className="w-full text-sm">
              <thead>
                <tr className="border-b text-start text-xs text-muted-foreground">
                  {cols.map((f) => <th key={f.name} className="px-5 py-2 text-start font-medium">{f.name === 'id' ? '#' : fieldLabel(f, locale)}</th>)}
                </tr>
              </thead>
              <tbody>
                {rows.map((row, i) => (
                  <tr
                    key={row.id ?? i}
                    className={cn('border-b last:border-0', resource && row.id != null && 'cursor-pointer hover:bg-muted/50')}
                    onClick={() => resource && row.id != null && linker.item(resource.key, row.id)}
                  >
                    {cols.map((f) => <td key={f.name} className="max-w-56 truncate px-5 py-2"><DisplayValue field={f} value={row[f.name]} locale={locale} all={all} /></td>)}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )
      }
      case 'list': {
        const rows = (data?.rows ?? []) as Row[]
        if (!rows.length) return <p className="text-sm text-muted-foreground">{t('app_panel.no_items')}</p>
        const tf = fieldOf(collection, k.title)
        const sf = k.subtitle ? fieldOf(collection, k.subtitle) : undefined
        return (
          <ul className="-mx-2 divide-y">
            {rows.map((row, i) => (
              <li key={row.id ?? i}>
                <button
                  type="button"
                  disabled={!resource || row.id == null}
                  onClick={() => resource && row.id != null && linker.item(resource.key, row.id)}
                  className="flex w-full cursor-pointer items-center gap-3 rounded-md px-2 py-2 text-start hover:bg-muted/60"
                >
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm font-medium">{tf ? <DisplayValue field={tf} value={row[tf.name]} locale={locale} all={all} /> : displayRow(collection, row)}</span>
                    {sf && <span className="block truncate text-xs text-muted-foreground"><DisplayValue field={sf} value={row[sf.name]} locale={locale} all={all} /></span>}
                  </span>
                  <ArrowUpRight className="size-4 shrink-0 text-muted-foreground rtl:-scale-x-100" />
                </button>
              </li>
            ))}
          </ul>
        )
      }
      case 'markdown':
        return <div className="text-sm leading-relaxed"><Markdown source={pick(k.body, locale)} /></div>
      case 'links':
        return (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(9rem,1fr))] gap-2">
            {k.links.map((l, i) => {
              const Icon = iconFor(l.icon) ?? ExternalLink
              const label = pick(l.label, locale, l.target.type === 'url' ? l.target.url : l.target.key)
              return (
                <TargetLink key={i} target={l.target} linker={linker} className="flex items-center gap-2 rounded-lg border bg-background px-3 py-2.5 text-sm font-medium transition-colors hover:border-primary/40 hover:bg-accent">
                  <Icon className="size-4 shrink-0 text-primary" />
                  <span className="truncate">{label}</span>
                </TargetLink>
              )
            })}
          </div>
        )
    }
  }

  const link = k.type === 'stat' ? k.link : resource ? ({ type: 'resource', key: resource.key } as Target) : undefined
  return (
    <Card className="flex h-full min-w-0 flex-col overflow-hidden">
      {(title || link) && k.type !== 'markdown' && (
        <div className="flex items-center justify-between gap-3 px-5 pt-4">
          <h3 className="flex items-center gap-2 truncate text-sm font-medium text-muted-foreground">
            {k.type === 'stat' && <span className="size-2 rounded-full" style={{ background: tone }} />}
            {title}
          </h3>
          {link && (
            <TargetLink target={link} linker={linker} className="shrink-0 text-xs text-muted-foreground hover:text-foreground">
              {t('app_panel.view_all')}
            </TargetLink>
          )}
        </div>
      )}
      <div className="min-h-0 flex-1 px-5 py-4" style={{ minHeight: k.type === 'stat' || k.type === 'links' || k.type === 'markdown' ? undefined : `${height}rem` }}>
        {body()}
      </div>
    </Card>
  )
}

/** Column span classes for the 12-column grid (static strings so Tailwind keeps them). */
const SPAN: Record<number, string> = {
  1: 'lg:col-span-1', 2: 'lg:col-span-2', 3: 'lg:col-span-3', 4: 'lg:col-span-4', 5: 'lg:col-span-5', 6: 'lg:col-span-6',
  7: 'lg:col-span-7', 8: 'lg:col-span-8', 9: 'lg:col-span-9', 10: 'lg:col-span-10', 11: 'lg:col-span-11', 12: 'lg:col-span-12',
}
export const spanClass = (span: number) => cn('col-span-12', span <= 6 ? 'sm:col-span-6' : 'sm:col-span-12', SPAN[span] ?? 'lg:col-span-4')

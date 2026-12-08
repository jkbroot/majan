import { useQuery } from '@tanstack/react-query'
import { ArrowDownRight, ArrowUpRight, CircleAlert } from 'lucide-react'
import { type ReactNode, useId } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'
import { Area, AreaChart, Bar, BarChart, CartesianGrid, Cell, Pie, PieChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts'

import { Card } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/misc'
import { DisplayValue } from '@/features/content/interfaces/displays'
import { Markdown } from '@/features/content/interfaces/markdown'
import { fieldOf, widgetFields } from '@/features/panels/runtime/fields'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { itemLabel, useLocales, valueText } from '@/lib/display'
import { collectionLabel, displayRow } from '@/lib/schema'
import type { Collection, ListResponse, Row } from '@/lib/types'

import { boundInterval, pickLabel, previous, resolve, type Values, type Variable, type WidgetDef, type WidgetQuery } from './types'

interface Point { label: string | null; value: number | string | null }

const COLORS = ['var(--chart-1)', 'var(--chart-2)', 'var(--chart-3)', 'var(--chart-4)', 'var(--chart-5)']
const ROW = 3 // rem per grid row

const aggregate = (q: WidgetQuery) => api.post<{ data: Point[] }>('/admin/insights/query', q).then((r) => r.data)

/** Plain date fields of a collection compare as local days. */
const dateOnlyIn = (c: Collection | undefined) => (name: string) => c?.fields.find((f) => f.name === name)?.type === 'date'

interface Data { points?: Point[]; value?: number | null; before?: number | null; rows?: Row[] }

function useWidgetData(def: WidgetDef, vars: Variable[], values: Values, c: Collection | undefined, all: Collection[]) {
  const dateOnly = dateOnlyIn(c)
  const q = resolve(def, vars, values, dateOnly)
  const span = def.display?.compare ? boundInterval(def, vars, values) : null
  const before = span ? previous(span) : null
  return useQuery({
    queryKey: ['insight', def.kind, q, def.list, before?.from?.getTime()],
    enabled: def.kind !== 'text' && !!q,
    staleTime: 30_000,
    queryFn: async (): Promise<Data> => {
      if (!q) return {}
      if (def.kind === 'list') {
        const l = def.list
        const res = await api.get<ListResponse<Row>>(`/admin/items/${q.collection}`, {
          fields: widgetFields(c, all, l?.fields ?? []),
          sort: l?.sort,
          limit: l?.limit ?? 5,
          filter: q.filter ? JSON.stringify(q.filter) : undefined,
        })
        return { rows: res.data }
      }
      if (def.kind === 'metric' || def.kind === 'progress') {
        const earlier = before ? resolve(def, vars, values, dateOnly, before) : null
        const [now, then] = await Promise.all([aggregate({ ...q, group_by: null, time_bucket: null }), earlier ? aggregate({ ...earlier, group_by: null, time_bucket: null }) : null])
        const num = (p?: Point) => (p?.value === null || p?.value === undefined ? null : Number(p.value))
        return { value: num(now[0]), before: then ? num(then[0]) : null }
      }
      return { points: await aggregate(q) }
    },
  })
}

/** Names group keys: related items by their display fields, choices by their labels, yes and no. */
export function useGroupNames(q: WidgetQuery | undefined, c: Collection | undefined, all: Collection[], points: Point[] | undefined) {
  const { t } = useTranslation()
  const loc = useLocales()
  const field = q?.group_by ? c?.fields.find((f) => f.name === q.group_by) : undefined
  const target = field?.relation?.kind === 'm2o' ? all.find((x) => x.name === field.relation?.collection) : undefined
  const ids = target ? (points ?? []).map((p) => p.label).filter((x): x is string => x !== null) : []
  const related = useQuery({
    queryKey: ['insight-names', target?.name, ids],
    enabled: ids.length > 0,
    staleTime: 60_000,
    queryFn: () =>
      api.get<ListResponse<Row>>(`/admin/items/${target!.name}`, {
        filter: JSON.stringify({ id: { _in: ids.map((x) => (/^\d+$/.test(x) ? Number(x) : x)) } }),
        limit: ids.length,
      }).then((r) => r.data),
  })
  return (label: string | null): string => {
    if (label === null) return t('dashboard.none')
    if (!field) return label
    if (target) {
      const row = related.data?.find((r) => String(r.id) === label)
      return row ? itemLabel(target, row, loc, field).title : `#${label}`
    }
    if (field.type === 'boolean') return label === 'true' ? t('dashboard.yes') : t('dashboard.no')
    return valueText(c, field.name, label, loc) || label
  }
}

function formatLabel(label: string | null, bucket: WidgetQuery['time_bucket'], locale: string) {
  if (label === null) return '—'
  if (!bucket) return label
  const d = new Date(label)
  if (Number.isNaN(d.getTime())) return label
  const opts: Intl.DateTimeFormatOptions =
    bucket === 'year' ? { year: 'numeric' } : bucket === 'month' ? { month: 'short', year: '2-digit' }
      : bucket === 'hour' ? { hour: 'numeric', day: 'numeric' } : { day: 'numeric', month: 'short' }
  return new Intl.DateTimeFormat(locale, opts).format(d)
}

/** One widget; data is always computed server-side with the viewer's permissions. */
export function Widget({ def, vars, values, all, toolbar }: { def: WidgetDef; vars: Variable[]; values: Values; all: Collection[]; toolbar?: ReactNode }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const c = def.query ? all.find((x) => x.name === def.query?.collection) : undefined
  const { data, isLoading, error } = useWidgetData(def, vars, values, c, all)
  const uid = useId()
  const rtl = i18n.dir() === 'rtl'
  const groupName = useGroupNames(def.query, c, all, data?.points)
  const pointLabel = (label: string | null) => (def.query?.time_bucket ? formatLabel(label, def.query.time_bucket, locale) : groupName(label))
  const fmt = new Intl.NumberFormat(locale, { maximumFractionDigits: 2 })
  const title = pickLabel(def.title, locale, c ? collectionLabel(c, locale) : '')
  const d = def.display ?? {}
  const number = (n: number | null | undefined) => (n === null || n === undefined || Number.isNaN(n) ? '—' : fmt.format(n))
  const framed = (n: number | null | undefined) => (
    <>
      {d.prefix && <span className="me-1 text-base font-normal text-muted-foreground">{d.prefix}</span>}
      {number(n)}
      {d.suffix && <span className="ms-1 text-base font-normal text-muted-foreground">{d.suffix}</span>}
    </>
  )

  const body = (): ReactNode => {
    if (def.kind === 'text') return <div className="text-sm leading-relaxed"><Markdown source={pickLabel(def.text, locale)} /></div>
    if (isLoading) return <Skeleton className="h-full min-h-12 w-full" />
    if (error) {
      return (
        <p className="flex items-start gap-2 text-sm text-danger">
          <CircleAlert className="mt-0.5 size-4 shrink-0" />
          <span className="break-words">{error instanceof ApiError ? error.message : t('dashboard.widget_error')}</span>
        </p>
      )
    }
    switch (def.kind) {
      case 'metric': {
        const delta = data?.before && data.value !== null && data.value !== undefined ? (data.value - data.before) / Math.abs(data.before) : null
        return (
          <div className="flex h-full flex-col justify-end gap-1.5">
            <p className="text-3xl font-semibold tracking-tight tabular-nums">{framed(data?.value)}</p>
            {d.compare && (
              <p className="flex items-center gap-1 text-xs text-muted-foreground">
                {delta === null ? (
                  t('dashboard.no_earlier')
                ) : (
                  <>
                    <span className={cn('flex items-center gap-0.5 font-medium tabular-nums', delta >= 0 ? 'text-success' : 'text-danger')}>
                      {delta >= 0 ? <ArrowUpRight className="size-3.5" /> : <ArrowDownRight className="size-3.5" />}
                      {new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 }).format(Math.abs(delta))}
                    </span>
                    {t('dashboard.vs_earlier')}
                  </>
                )}
              </p>
            )}
          </div>
        )
      }
      case 'progress': {
        const goal = d.goal ?? 0
        const value = data?.value ?? 0
        const share = goal > 0 ? value / goal : 0
        return (
          <div className="flex h-full flex-col justify-end gap-2.5">
            <div className="flex items-baseline justify-between gap-3">
              <p className="text-2xl font-semibold tracking-tight tabular-nums">{framed(value)}</p>
              <p className="text-sm tabular-nums text-muted-foreground">{t('dashboard.of_goal', { goal: fmt.format(goal) })}</p>
            </div>
            <div className="h-2 overflow-hidden rounded-full bg-muted" role="progressbar" aria-valuenow={Math.round(share * 100)} aria-valuemin={0} aria-valuemax={100}>
              <div className={cn('h-full rounded-full transition-[width]', share >= 1 ? 'bg-success' : 'bg-primary')} style={{ width: `${Math.min(share, 1) * 100}%` }} />
            </div>
            <p className="text-xs tabular-nums text-muted-foreground">{new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 0 }).format(share)}</p>
          </div>
        )
      }
      case 'list': {
        const rows = data?.rows ?? []
        if (!rows.length) return <Empty>{t('dashboard.no_items')}</Empty>
        const fields = (def.list?.fields ?? []).map((n) => fieldOf(c, n)).filter((f) => !!f)
        const [first, ...rest] = fields
        return (
          <ul className="-mx-2 divide-y">
            {rows.map((row, i) => (
              <li key={row.id ?? i}>
                <Link to={row.id != null ? `/content/${def.query?.collection}/${row.id}` : '#'} className="flex items-center gap-3 rounded-md px-2 py-2 hover:bg-muted/60">
                  <span className="min-w-0 flex-1 truncate text-sm font-medium">
                    {first ? <DisplayValue field={first} value={row[first.name]} locale={locale} all={all} /> : displayRow(c, row)}
                  </span>
                  {rest.map((f) => (
                    <span key={f.name} className="max-w-40 shrink-0 truncate text-xs text-muted-foreground">
                      <DisplayValue field={f} value={row[f.name]} locale={locale} all={all} />
                    </span>
                  ))}
                </Link>
              </li>
            ))}
          </ul>
        )
      }
      case 'table': {
        const points = data?.points ?? []
        if (!points.length) return <Empty>{t('dashboard.no_data')}</Empty>
        return (
          <ul className="divide-y text-sm">
            {points.map((p, i) => (
              <li key={i} className="flex justify-between gap-4 py-2">
                <span className="truncate text-muted-foreground">{pointLabel(p.label)}</span>
                <span className="font-medium tabular-nums">{number(Number(p.value ?? 0))}</span>
              </li>
            ))}
          </ul>
        )
      }
      default: {
        const points = (data?.points ?? []).map((p) => ({ label: pointLabel(p.label), value: Number(p.value ?? 0) }))
        if (!points.length) return <Empty>{t('dashboard.no_data')}</Empty>
        const axis = { tick: { fontSize: 11, fill: 'var(--muted-foreground)' }, axisLine: false, tickLine: false } as const
        const gradient = `fill${uid.replace(/:/g, '')}`
        if (def.kind === 'pie') {
          const total = points.reduce((n, p) => n + p.value, 0)
          return (
            <div className="flex h-full items-center gap-4">
              <div className="aspect-square h-full max-h-56 min-h-24 shrink-0" dir="ltr">
                <ResponsiveContainer width="100%" height="100%">
                  <PieChart>
                    <Tooltip formatter={(v) => number(Number(v))} />
                    <Pie data={points} dataKey="value" nameKey="label" innerRadius="58%" outerRadius="92%" paddingAngle={2} stroke="none">
                      {points.map((_, i) => <Cell key={i} fill={COLORS[i % COLORS.length]} />)}
                    </Pie>
                  </PieChart>
                </ResponsiveContainer>
              </div>
              <ul className="min-w-0 max-w-72 flex-1 space-y-1.5 overflow-y-auto text-sm">
                {points.map((p, i) => (
                  <li key={i} className="flex items-center gap-2">
                    <span className="size-2.5 shrink-0 rounded-sm" style={{ background: COLORS[i % COLORS.length] }} />
                    <span className="min-w-0 flex-1 truncate text-muted-foreground">{p.label}</span>
                    <span className="font-medium tabular-nums">{number(p.value)}</span>
                    <span className="w-10 text-end text-xs tabular-nums text-muted-foreground">
                      {total > 0 ? new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 0 }).format(p.value / total) : ''}
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )
        }
        return (
          <div className="h-full" dir="ltr">
            <ResponsiveContainer width="100%" height="100%">
              {def.kind === 'bar' ? (
                <BarChart data={points}>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" vertical={false} />
                  <XAxis dataKey="label" {...axis} reversed={rtl} minTickGap={24} />
                  <YAxis {...axis} width={44} orientation={rtl ? 'right' : 'left'} tickFormatter={(v) => number(Number(v))} />
                  <Tooltip cursor={{ fill: 'var(--muted)' }} formatter={(v) => number(Number(v))} />
                  <Bar dataKey="value" fill="var(--chart-1)" radius={[6, 6, 0, 0]} />
                </BarChart>
              ) : (
                <AreaChart data={points}>
                  <defs>
                    <linearGradient id={gradient} x1="0" y1="0" x2="0" y2="1">
                      <stop offset="0%" stopColor="var(--chart-1)" stopOpacity={0.3} />
                      <stop offset="100%" stopColor="var(--chart-1)" stopOpacity={0} />
                    </linearGradient>
                  </defs>
                  <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" vertical={false} />
                  <XAxis dataKey="label" {...axis} reversed={rtl} minTickGap={24} />
                  <YAxis {...axis} width={44} orientation={rtl ? 'right' : 'left'} tickFormatter={(v) => number(Number(v))} />
                  <Tooltip formatter={(v) => number(Number(v))} />
                  <Area dataKey="value" stroke="var(--chart-1)" strokeWidth={2} fill={`url(#${gradient})`} dot={points.length <= 24 ? { r: 2.5, fill: 'var(--chart-1)' } : false} />
                </AreaChart>
              )}
            </ResponsiveContainer>
          </div>
        )
      }
    }
  }

  const sized = def.kind === 'line' || def.kind === 'bar' || def.kind === 'pie'
  return (
    <Card className="flex h-full min-w-0 flex-col overflow-hidden" style={{ minHeight: `${def.h * ROW}rem` }}>
      <div className="flex min-h-11 items-center justify-between gap-2 px-4 pt-3">
        <h3 className="truncate text-sm font-medium text-muted-foreground">{title}</h3>
        {toolbar}
      </div>
      <div className={cn('min-h-0 flex-1 px-4 pb-4 pt-2', sized && 'h-0')}>{body()}</div>
    </Card>
  )
}

function Empty({ children }: { children: ReactNode }) {
  return <p className="grid h-full min-h-12 place-items-center text-sm text-muted-foreground">{children}</p>
}

import { useQuery } from '@tanstack/react-query'
import { Area, AreaChart, Bar, BarChart, CartesianGrid, Cell, Pie, PieChart, ResponsiveContainer, Tooltip, XAxis, YAxis } from 'recharts'
import { useTranslation } from 'react-i18next'

import { Card, CardHeader } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/misc'
import { api } from '@/lib/api'

export type WidgetKind = 'metric' | 'line' | 'bar' | 'pie' | 'table'

export interface WidgetQuery {
  collection: string
  aggregate: 'count' | 'sum' | 'avg' | 'min' | 'max'
  field?: string
  group_by?: string
  time_bucket?: 'day' | 'week' | 'month' | 'year'
  filter?: unknown
}

export interface WidgetDef {
  kind: WidgetKind
  title: Record<string, string>
  query: WidgetQuery
  x: number
  y: number
  w: number
  h: number
}

interface Point {
  label: string | null
  value: number | string | null
}

const COLORS = ['var(--chart-1)', 'var(--chart-2)', 'var(--chart-3)', 'var(--chart-4)', 'var(--chart-5)']

/** Renders one widget; data is always computed server-side with the viewer's permissions. */
export function Widget({ def }: { def: WidgetDef }) {
  const { i18n } = useTranslation()
  const { data, isLoading, isError } = useQuery({
    queryKey: ['insight', def.query],
    queryFn: () => api.post<{ data: Point[] }>('/admin/insights/query', def.query).then((r) => r.data),
  })
  const title = def.title[i18n.resolvedLanguage ?? 'en'] ?? Object.values(def.title)[0] ?? def.query.collection
  const fmt = new Intl.NumberFormat(i18n.resolvedLanguage, { maximumFractionDigits: 2 })
  const points = (data ?? []).map((p) => ({
    label: formatLabel(p.label, def.query.time_bucket, i18n.resolvedLanguage),
    value: Number(p.value ?? 0),
  }))

  return (
    <Card className="flex h-full flex-col">
      <CardHeader title={title} description={def.query.collection} />
      <div className="shrink-0 p-4" style={{ height: def.kind === 'metric' || def.kind === 'table' ? undefined : def.h * 48 }}>
        {isLoading ? (
          <Skeleton className="h-full min-h-16 w-full" />
        ) : isError ? (
          <p className="text-sm text-danger">—</p>
        ) : def.kind === 'metric' ? (
          <p className="text-3xl font-semibold tabular-nums">{fmt.format(points[0]?.value ?? 0)}</p>
        ) : def.kind === 'table' ? (
          <ul className="divide-y text-sm">
            {points.map((p) => (
              <li key={p.label} className="flex justify-between py-2">
                <span className="text-muted-foreground">{p.label}</span>
                <span className="font-medium tabular-nums">{fmt.format(p.value)}</span>
              </li>
            ))}
          </ul>
        ) : (
          <ResponsiveContainer width="100%" height="100%">
            {def.kind === 'pie' ? (
              <PieChart>
                <Tooltip />
                <Pie data={points} dataKey="value" nameKey="label" innerRadius="55%" outerRadius="85%" paddingAngle={2}>
                  {points.map((_, i) => <Cell key={i} fill={COLORS[i % COLORS.length]} />)}
                </Pie>
              </PieChart>
            ) : def.kind === 'bar' ? (
              <BarChart data={points}>
                <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" vertical={false} />
                <XAxis dataKey="label" tick={{ fontSize: 12, fill: 'var(--muted-foreground)' }} axisLine={false} tickLine={false} />
                <YAxis tick={{ fontSize: 12, fill: 'var(--muted-foreground)' }} axisLine={false} tickLine={false} width={36} />
                <Tooltip cursor={{ fill: 'var(--muted)' }} />
                <Bar dataKey="value" fill="var(--chart-1)" radius={[6, 6, 0, 0]} />
              </BarChart>
            ) : (
              <AreaChart data={points}>
                <defs>
                  <linearGradient id="fill" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0%" stopColor="var(--chart-1)" stopOpacity={0.3} />
                    <stop offset="100%" stopColor="var(--chart-1)" stopOpacity={0} />
                  </linearGradient>
                </defs>
                <CartesianGrid strokeDasharray="3 3" stroke="var(--border)" vertical={false} />
                <XAxis dataKey="label" tick={{ fontSize: 12, fill: 'var(--muted-foreground)' }} axisLine={false} tickLine={false} />
                <YAxis tick={{ fontSize: 12, fill: 'var(--muted-foreground)' }} axisLine={false} tickLine={false} width={36} />
                <Tooltip />
                <Area dataKey="value" stroke="var(--chart-1)" strokeWidth={2} fill="url(#fill)" dot={{ r: 3, fill: 'var(--chart-1)' }} />
              </AreaChart>
            )}
          </ResponsiveContainer>
        )}
      </div>
    </Card>
  )
}

function formatLabel(label: string | null, bucket: WidgetQuery['time_bucket'], locale?: string) {
  if (label === null) return '—'
  if (!bucket) return label
  const d = new Date(label)
  if (Number.isNaN(d.getTime())) return label
  const opts: Intl.DateTimeFormatOptions =
    bucket === 'year' ? { year: 'numeric' } : bucket === 'month' ? { month: 'short', year: '2-digit' } : { day: 'numeric', month: 'short' }
  return new Intl.DateTimeFormat(locale, opts).format(d)
}

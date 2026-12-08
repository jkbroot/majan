// Dashboard definitions (mirrors `majan_core::dashboard`) and how variable
// values turn into filters on the widgets bound to them.

export type WidgetKind = 'metric' | 'progress' | 'line' | 'bar' | 'pie' | 'table' | 'list' | 'text'
export type Aggregate = 'count' | 'sum' | 'avg' | 'min' | 'max'
export type TimeBucket = 'hour' | 'day' | 'week' | 'month' | 'year'
export type Labels = Record<string, string>

export interface WidgetQuery {
  collection: string
  aggregate: Aggregate
  field?: string | null
  group_by?: string | null
  time_bucket?: TimeBucket | null
  date_field?: string | null
  filter?: Record<string, unknown> | null
  limit?: number | null
}

export interface ListSpec { fields: string[]; sort?: string; limit: number }

export interface WidgetDisplay { prefix?: string; suffix?: string; goal?: number; compare?: boolean }

export interface WidgetDef {
  kind: WidgetKind
  title: Labels
  query?: WidgetQuery
  list?: ListSpec
  text?: Labels
  bind?: Record<string, string>
  display?: WidgetDisplay
  x: number
  y: number
  w: number
  h: number
}

export type Variable =
  | { key: string; label: Labels; kind: 'date_range'; default?: RangeValue | null }
  | { key: string; label: Labels; kind: 'choice'; collection: string; field: string; default?: string | null }

export interface Dashboard { name?: Labels; variables?: Variable[]; widgets: WidgetDef[] }

export interface DashboardEntry { key: string; name: Labels; widgets: number }

export const KINDS: WidgetKind[] = ['metric', 'progress', 'line', 'bar', 'pie', 'table', 'list', 'text']

/** A date range: a preset, or explicit dates (`YYYY-MM-DD`, `to` included). */
export type RangeValue = Preset | { from?: string; to?: string }
export const PRESETS = ['today', '7d', '30d', '90d', 'this_month', 'last_month', 'this_year', 'last_year'] as const
export type Preset = (typeof PRESETS)[number]

/** Half-open interval `[from, to)` in local time; null bounds are open. */
export interface Interval { from: Date | null; to: Date | null }

const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate())
const addDays = (d: Date, n: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n)

export function interval(v: RangeValue | null | undefined, now = new Date()): Interval | null {
  if (!v) return null
  const today = day(now)
  const tomorrow = addDays(today, 1)
  if (typeof v === 'string') {
    switch (v) {
      case 'today': return { from: today, to: tomorrow }
      case '7d': return { from: addDays(today, -6), to: tomorrow }
      case '30d': return { from: addDays(today, -29), to: tomorrow }
      case '90d': return { from: addDays(today, -89), to: tomorrow }
      case 'this_month': return { from: new Date(now.getFullYear(), now.getMonth(), 1), to: new Date(now.getFullYear(), now.getMonth() + 1, 1) }
      case 'last_month': return { from: new Date(now.getFullYear(), now.getMonth() - 1, 1), to: new Date(now.getFullYear(), now.getMonth(), 1) }
      case 'this_year': return { from: new Date(now.getFullYear(), 0, 1), to: new Date(now.getFullYear() + 1, 0, 1) }
      case 'last_year': return { from: new Date(now.getFullYear() - 1, 0, 1), to: new Date(now.getFullYear(), 0, 1) }
      default: return null
    }
  }
  const parse = (s?: string) => (s && /^\d{4}-\d{2}-\d{2}$/.test(s) ? new Date(`${s}T00:00:00`) : null)
  const from = parse(v.from)
  const end = parse(v.to)
  if (!from && !end) return null
  return { from, to: end ? addDays(end, 1) : null }
}

/** The interval of the same length right before `i` (for comparisons). */
export function previous(i: Interval): Interval | null {
  if (!i.from || !i.to) return null
  const len = i.to.getTime() - i.from.getTime()
  return { from: new Date(i.from.getTime() - len), to: i.from }
}

/** Values chosen for the dashboard's variables, by key. */
export type Values = Record<string, RangeValue | string | null | undefined>

const ymd = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`

/** The widget's query with its bound variables applied as filters; `period`
 *  replaces the date range values (to compute an earlier period). `dateOnly`
 *  says which bound fields hold plain dates (compared as local days). */
export function resolve(w: WidgetDef, vars: Variable[], values: Values, dateOnly: (field: string) => boolean, period?: Interval | null): WidgetQuery | null {
  if (!w.query) return null
  const parts: Record<string, unknown>[] = w.query.filter ? [w.query.filter] : []
  for (const [key, field] of Object.entries(w.bind ?? {})) {
    const v = vars.find((x) => x.key === key)
    if (!v) continue
    if (v.kind === 'date_range') {
      const i = period !== undefined ? period : interval(values[key] as RangeValue | undefined)
      if (!i) continue
      const cond: Record<string, string> = {}
      const at = (d: Date) => (dateOnly(field) ? ymd(d) : d.toISOString())
      if (i.from) cond._gte = at(i.from)
      if (i.to) cond._lt = at(i.to)
      parts.push({ [field]: cond })
    } else {
      const value = values[key]
      if (typeof value === 'string' && value !== '') parts.push({ [field]: { _eq: value } })
    }
  }
  const filter = parts.length === 0 ? null : parts.length === 1 ? parts[0] : { _and: parts }
  return { ...w.query, filter }
}

/** The date range a widget is bound to, if any (for comparisons). */
export function boundInterval(w: WidgetDef, vars: Variable[], values: Values): Interval | null {
  for (const key of Object.keys(w.bind ?? {})) {
    const v = vars.find((x) => x.key === key)
    if (v?.kind === 'date_range') return interval((values[key] ?? null) as RangeValue | null)
  }
  return null
}

export const pickLabel = (l: Labels | undefined, locale: string, fallback = '') =>
  l?.[locale] || l?.en || l?.ar || Object.values(l ?? {})[0] || fallback

/** Variable values live in the URL (`v.<key>`), so a filtered dashboard can be shared. */
export function readValues(params: URLSearchParams, vars: Variable[]): Values {
  const out: Values = {}
  for (const v of vars) {
    const raw = params.get(`v.${v.key}`)
    if (raw === null) {
      out[v.key] = v.default ?? null
    } else if (raw === '') {
      out[v.key] = null
    } else if (v.kind === 'date_range') {
      if ((PRESETS as readonly string[]).includes(raw)) out[v.key] = raw as Preset
      else {
        const [from, to] = raw.split('..')
        out[v.key] = { from: from || undefined, to: to || undefined }
      }
    } else out[v.key] = raw
  }
  return out
}

export function writeValue(value: Values[string]): string {
  if (value === null || value === undefined) return ''
  if (typeof value === 'string') return value
  return `${value.from ?? ''}..${value.to ?? ''}`
}

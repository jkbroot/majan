// A month grid with each item on the days of its date field (start to end).
import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { displayRow, fieldLabel } from '@/lib/schema'
import type { ListResponse, Row } from '@/lib/types'

import { withFilter } from '../bookmarks/bookmarks'
import { DisplayValue } from '../interfaces/displays'
import { fieldOf, shownFields } from './layout'
import { fieldsParam, type ViewProps } from './paged-views'

/** At most this many items are placed on one month. */
const CAP = 500

const pad = (n: number) => String(n).padStart(2, '0')
/** A local day as `YYYY-MM-DD`. */
const dayKey = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`

/** The local day a stored value falls on (dates are days already; times are instants). */
function dayOf(v: unknown, withTime: boolean): string | null {
  if (typeof v !== 'string' || !v) return null
  if (!withTime) return /^\d{4}-\d{2}-\d{2}/.test(v) ? v.slice(0, 10) : null
  const d = new Date(v)
  return Number.isNaN(d.getTime()) ? null : dayKey(d)
}

/** First day of the week for the locale (Saturday is 6, Sunday 0). */
function weekStart(locale: string): number {
  try {
    const info = (new Intl.Locale(locale === 'ar' ? 'ar-SA' : 'en-GB') as Intl.Locale & { getWeekInfo?: () => { firstDay: number }; weekInfo?: { firstDay: number } })
    const first = (info.getWeekInfo?.() ?? info.weekInfo)?.firstDay
    if (first) return first % 7
  } catch { /* fall through */ }
  return locale === 'ar' ? 0 : 1
}

export function CalendarView({ collection: c, all, locale, contentLocale, search, sort, filter: view, start: startName, end: endName, title: titleName }: ViewProps & { start: string; end?: string; title?: string }) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const [month, setMonth] = useState(() => { const d = new Date(); return new Date(d.getFullYear(), d.getMonth(), 1) })
  const start = fieldOf(c, startName)
  const end = fieldOf(c, endName)
  const title = fieldOf(c, titleName)
  const startTime = start?.type === 'date_time'
  const endTime = end?.type === 'date_time'

  // The visible grid: whole weeks around the month.
  const first = weekStart(locale)
  const gridStart = new Date(month.getFullYear(), month.getMonth(), 1 - ((month.getDay() - first + 7) % 7))
  const days = Array.from({ length: 42 }, (_, i) => new Date(gridStart.getFullYear(), gridStart.getMonth(), gridStart.getDate() + i))
  const from = days[0]
  // The day after the grid, by calendar arithmetic (a DST change makes some days 23 or 25 hours).
  const to = new Date(gridStart.getFullYear(), gridStart.getMonth(), gridStart.getDate() + 42)

  // Bounds in the stored form of each field: days for dates, instants for times.
  const bound = (d: Date, withTime: boolean) => (withTime ? d.toISOString() : dayKey(d))
  const range = end
    ? { _and: [{ [startName]: { _lt: bound(to, startTime) } }, { _or: [{ [end.name]: { _gte: bound(from, endTime) } }, { _and: [{ [end.name]: { _null: true } }, { [startName]: { _gte: bound(from, startTime) } }] }] }] }
    : { _and: [{ [startName]: { _gte: bound(from, startTime) } }, { [startName]: { _lt: bound(to, startTime) } }] }
  const filter = withFilter(range, view)
  const fields = title
    ? fieldsParam(c, [startName, endName, title.name])
    : fieldsParam(c, [startName, endName, ...shownFields(c).filter((f) => !f.relation).map((f) => f.name)])

  const q = useQuery({
    queryKey: ['items', c.name, 'calendar', dayKey(from), search, sort, contentLocale, fields, JSON.stringify(filter)],
    queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${c.name}`, { search, sort, locale: contentLocale, fields, limit: CAP, filter: JSON.stringify(filter) }),
    placeholderData: keepPreviousData,
  })

  const byDay = useMemo(() => {
    const out = new Map<string, Row[]>()
    for (const row of q.data?.data ?? []) {
      const a = dayOf(row[startName], startTime)
      if (!a) continue
      // An end before the start counts as a one-day item.
      const e = (end && dayOf(row[end.name], endTime)) || a
      const b = e < a ? a : e
      // Multi-day items appear on every visible day they cover.
      for (let d = new Date(`${a}T00:00:00`); dayKey(d) <= b && d < to; d = new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1)) {
        if (d < from) continue
        const k = dayKey(d)
        out.set(k, [...(out.get(k) ?? []), row])
      }
    }
    return out
  }, [q.data, startName, startTime, end, endTime, from, to])

  const tag = locale === 'ar' ? 'ar-u-ca-gregory' : 'en-GB'
  const monthName = new Intl.DateTimeFormat(tag, { month: 'long', year: 'numeric' }).format(month)
  const weekday = new Intl.DateTimeFormat(tag, { weekday: 'short' })
  const dayNum = new Intl.DateTimeFormat(tag, { day: 'numeric' })
  const today = dayKey(new Date())
  const shown = q.data?.data.length ?? 0
  const total = q.data?.meta.total ?? 0
  const label = (row: Row) => (title && row[title.name] !== null && row[title.name] !== undefined && row[title.name] !== ''
    ? <DisplayValue field={title} value={row[title.name]} locale={locale} all={all} />
    : title ? `#${row.id}` : displayRow(c, row))
  const Prev = document.dir === 'rtl' ? ChevronRight : ChevronLeft
  const Next = document.dir === 'rtl' ? ChevronLeft : ChevronRight

  return (
    <div className="p-3">
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <Button variant="outline" size="icon" aria-label={t('layouts.prev_month')} onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() - 1, 1))}><Prev /></Button>
        <Button variant="outline" size="icon" aria-label={t('layouts.next_month')} onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() + 1, 1))}><Next /></Button>
        <h3 className="text-base font-medium">{monthName}</h3>
        <Button variant="ghost" size="sm" onClick={() => { const d = new Date(); setMonth(new Date(d.getFullYear(), d.getMonth(), 1)) }}>{t('layouts.today')}</Button>
        {start && <span className="ms-auto text-xs text-muted-foreground">{t('layouts.by_date', { field: fieldLabel(start, locale) })}</span>}
      </div>
      {q.error && <div className="mb-3"><ErrorNote>{q.error instanceof ApiError ? q.error.message : String(q.error)}</ErrorNote></div>}
      {total > shown && <p className="mb-2 text-xs text-warning">{t('layouts.capped', { shown, total })}</p>}
      <div className="grid grid-cols-7 overflow-hidden rounded-lg border text-sm" role="grid" aria-label={monthName}>
        {days.slice(0, 7).map((d) => <div key={d.getDay()} role="columnheader" className="border-b bg-muted/50 px-2 py-1.5 text-xs font-medium text-muted-foreground">{weekday.format(d)}</div>)}
        {days.map((d, i) => {
          const k = dayKey(d)
          const items = byDay.get(k) ?? []
          const inMonth = d.getMonth() === month.getMonth()
          return (
            <div key={k} role="gridcell" className={cn('min-h-24 border-b border-s p-1', i % 7 === 0 && 'border-s-0', !inMonth && 'bg-muted/30')}>
              <div className={cn('mb-1 flex size-6 items-center justify-center rounded-full text-xs tabular-nums', k === today ? 'bg-primary font-semibold text-primary-foreground' : inMonth ? 'text-foreground' : 'text-muted-foreground/60')}>
                {dayNum.format(d)}
              </div>
              <ul className="space-y-0.5">
                {items.slice(0, 3).map((row) => (
                  <li key={row.id}>
                    <button type="button" dir="auto" onClick={() => navigate(`/content/${c.name}/${row.id}`)}
                      className="block w-full cursor-pointer truncate rounded bg-primary/10 px-1.5 py-0.5 text-start text-xs text-foreground hover:bg-primary/20">
                      {label(row)}
                    </button>
                  </li>
                ))}
                {items.length > 3 && <li className="px-1.5 text-xs text-muted-foreground">{t('layouts.more', { count: items.length - 3 })}</li>}
              </ul>
            </div>
          )
        })}
      </div>
    </div>
  )
}

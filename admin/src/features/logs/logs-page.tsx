import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { ChevronLeft, ChevronRight, RefreshCw, ScrollText } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { FormRow, Input, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'

interface LogRow {
  id: number
  created_at: string
  method: string
  route: string
  status: number
  duration_ms: number
  actor: string
  tenant_id: number | null
  ip: string
  request_id: string | null
}

interface RouteSummary {
  route: string
  method: string
  requests: number
  client_errors: number
  errors: number
  avg_ms: number
  p95_ms: number
}

interface Summary {
  totals: { requests: number; client_errors: number; errors: number; p95_ms: number }
  routes: RouteSummary[]
}

interface Filters {
  status: string
  route: string
  actor: string
  from: string
  to: string
}

const PAGE = 50
const EMPTY: Filters = { status: '', route: '', actor: '', from: '', to: '' }

/** `datetime-local` value (local time, no zone) as an RFC 3339 instant. */
function toInstant(local: string): string | undefined {
  if (!local) return undefined
  const d = new Date(local)
  return Number.isNaN(d.getTime()) ? undefined : d.toISOString()
}

function percent(part: number, whole: number): string {
  return whole > 0 ? `${((part / whole) * 100).toFixed(1)}%` : '0%'
}

function statusTone(status: number): string {
  if (status >= 500) return 'bg-danger/15 text-danger'
  if (status >= 400) return 'bg-warning/20 text-foreground'
  return 'bg-success/15 text-success'
}

/** The request log and a 24-hour summary per route (platform super admins). */
export function LogsPage() {
  const { t, i18n } = useTranslation()
  const platform = useIsPlatformAdmin()
  const [draft, setDraft] = useState<Filters>(EMPTY)
  const [filters, setFilters] = useState<Filters>(EMPTY)
  const [offset, setOffset] = useState(0)

  const params = new URLSearchParams()
  if (filters.status) params.set('status', filters.status)
  if (filters.route.trim()) params.set('route', filters.route.trim())
  if (filters.actor.trim()) params.set('actor', filters.actor.trim())
  const from = toInstant(filters.from)
  const to = toInstant(filters.to)
  if (from) params.set('from', from)
  if (to) params.set('to', to)
  params.set('limit', String(PAGE))
  params.set('offset', String(offset))
  const qs = params.toString()

  const logs = useQuery({
    queryKey: ['logs', qs],
    queryFn: () => api.get<{ data: LogRow[]; meta: { total: number; retention_days: number } }>(`/admin/logs?${qs}`),
    enabled: platform,
    placeholderData: keepPreviousData,
  })
  const summary = useQuery({
    queryKey: ['logs-summary'],
    queryFn: () => api.get<Summary>('/admin/logs/summary'),
    enabled: platform,
    staleTime: 30_000,
  })

  if (!platform) return <EmptyState icon={ScrollText} title={t('logs.platform_only')} />

  const set = (k: keyof Filters) => (e: { target: { value: string } }) => setDraft((d) => ({ ...d, [k]: e.target.value }))
  const apply = () => {
    setOffset(0)
    setFilters(draft)
  }
  const reset = () => {
    setDraft(EMPTY)
    setFilters(EMPTY)
    setOffset(0)
  }
  const refresh = () => {
    void logs.refetch()
    void summary.refetch()
  }
  const error = logs.error ?? summary.error
  const total = logs.data?.meta.total ?? 0
  const rows = logs.data?.data ?? []
  const s = summary.data?.totals
  const fmtTime = new Intl.DateTimeFormat(i18n.language, { dateStyle: 'short', timeStyle: 'medium' })
  const num = new Intl.NumberFormat(i18n.language)

  return (
    <>
      <PageHeader
        title={t('logs.title')}
        description={t('logs.subtitle', { days: logs.data?.meta.retention_days ?? 14 })}
        actions={<Button variant="outline" onClick={refresh}><RefreshCw />{t('logs.refresh')}</Button>}
      />
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      {logs.data?.meta.retention_days === 0 && (
        <div role="note" className="mb-4 rounded-lg border bg-muted px-4 py-3 text-sm text-muted-foreground">{t('logs.disabled')}</div>
      )}

      <div className="mb-6 grid gap-4 sm:grid-cols-4">
        {[
          { label: t('logs.requests_24h'), value: s ? num.format(s.requests) : '…' },
          { label: t('logs.error_rate'), value: s ? percent(s.errors, s.requests) : '…', hint: t('logs.error_rate_hint') },
          { label: t('logs.client_error_rate'), value: s ? percent(s.client_errors, s.requests) : '…' },
          { label: t('logs.p95'), value: s ? `${num.format(Math.round(s.p95_ms))} ${t('logs.ms')}` : '…' },
        ].map((x) => (
          <Card key={x.label} className="p-4" title={x.hint}>
            <div className="text-xs text-muted-foreground">{x.label}</div>
            <div className="mt-1 text-2xl font-semibold tabular-nums" dir="ltr">{x.value}</div>
          </Card>
        ))}
      </div>

      {summary.data && summary.data.routes.length > 0 && (
        <Card className="mb-6 overflow-hidden">
          <div className="border-b px-4 py-3 text-sm font-medium">{t('logs.by_route')}</div>
          <div className="max-h-72 overflow-auto">
            <table className="w-full text-sm">
              <thead className="sticky top-0 bg-muted/80 text-xs text-muted-foreground">
                <tr>
                  <th className="px-4 py-2 text-start font-medium">{t('logs.route')}</th>
                  <th className="px-4 py-2 text-end font-medium">{t('logs.requests')}</th>
                  <th className="px-4 py-2 text-end font-medium">{t('logs.error_rate')}</th>
                  <th className="px-4 py-2 text-end font-medium">{t('logs.avg')}</th>
                  <th className="px-4 py-2 text-end font-medium">{t('logs.p95')}</th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {summary.data.routes.map((r) => (
                  <tr key={`${r.method} ${r.route}`} className="hover:bg-muted/40">
                    <td className="px-4 py-2">
                      <button type="button" className="text-start font-mono text-xs hover:underline" dir="ltr"
                        onClick={() => { const next = { ...EMPTY, route: r.route }; setDraft(next); setFilters(next); setOffset(0) }}>
                        <span className="me-2 text-muted-foreground">{r.method}</span>{r.route}
                      </button>
                    </td>
                    <td className="px-4 py-2 text-end tabular-nums">{num.format(r.requests)}</td>
                    <td className={cn('px-4 py-2 text-end tabular-nums', r.errors > 0 && 'text-danger')}>{percent(r.errors, r.requests)}</td>
                    <td className="px-4 py-2 text-end tabular-nums">{num.format(Math.round(r.avg_ms))}</td>
                    <td className="px-4 py-2 text-end tabular-nums">{num.format(Math.round(r.p95_ms))}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Card>
      )}

      <Card className="mb-4 p-4">
        <form className="grid gap-3 sm:grid-cols-[8rem_1fr_10rem_12rem_12rem_auto] sm:items-end" onSubmit={(e) => { e.preventDefault(); apply() }}>
          <FormRow label={t('logs.status')}>
            <Select value={draft.status} onChange={set('status')}>
              <option value="">{t('logs.any')}</option>
              <option value="error">{t('logs.errors_only')}</option>
              <option value="2xx">2xx</option>
              <option value="3xx">3xx</option>
              <option value="4xx">4xx</option>
              <option value="5xx">5xx</option>
            </Select>
          </FormRow>
          <FormRow label={t('logs.route')}>
            <Input dir="ltr" className="font-mono" value={draft.route} onChange={set('route')} placeholder="/api/v1/items" />
          </FormRow>
          <FormRow label={t('logs.actor')}>
            <Input dir="ltr" className="font-mono" value={draft.actor} onChange={set('actor')} placeholder="admin:1" pattern="public|(admin|user|key):[0-9]+" />
          </FormRow>
          <FormRow label={t('logs.from')}>
            <Input type="datetime-local" value={draft.from} onChange={set('from')} />
          </FormRow>
          <FormRow label={t('logs.to')}>
            <Input type="datetime-local" value={draft.to} onChange={set('to')} />
          </FormRow>
          <div className="flex gap-2">
            <Button type="submit">{t('logs.apply')}</Button>
            <Button type="button" variant="ghost" onClick={reset}>{t('logs.reset')}</Button>
          </div>
        </form>
      </Card>

      {logs.isLoading ? (
        <Skeleton className="h-64" />
      ) : rows.length === 0 ? (
        <EmptyState icon={ScrollText} title={t('logs.empty')} />
      ) : (
        <Card className="overflow-hidden">
          <div className="overflow-x-auto">
            <table className="w-full text-sm">
              <thead className="bg-muted/50 text-xs text-muted-foreground">
                <tr>
                  <th className="px-4 py-2.5 text-start font-medium">{t('logs.time')}</th>
                  <th className="px-4 py-2.5 text-start font-medium">{t('logs.request')}</th>
                  <th className="px-4 py-2.5 text-start font-medium">{t('logs.status')}</th>
                  <th className="px-4 py-2.5 text-end font-medium">{t('logs.duration')}</th>
                  <th className="px-4 py-2.5 text-start font-medium">{t('logs.actor')}</th>
                  <th className="px-4 py-2.5 text-start font-medium">{t('logs.tenant')}</th>
                  <th className="px-4 py-2.5 text-start font-medium">{t('logs.ip')}</th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {rows.map((r) => (
                  <tr key={r.id} title={r.request_id ?? undefined}>
                    <td className="whitespace-nowrap px-4 py-2 tabular-nums text-muted-foreground">{fmtTime.format(new Date(r.created_at))}</td>
                    <td className="px-4 py-2 font-mono text-xs" dir="ltr"><span className="me-2 text-muted-foreground">{r.method}</span>{r.route}</td>
                    <td className="px-4 py-2"><Badge className={cn('tabular-nums', statusTone(r.status))}>{r.status}</Badge></td>
                    <td className="px-4 py-2 text-end tabular-nums">{num.format(r.duration_ms)} {t('logs.ms')}</td>
                    <td className="px-4 py-2">
                      <button type="button" className="font-mono text-xs hover:underline" dir="ltr"
                        onClick={() => { const next = { ...EMPTY, actor: r.actor }; setDraft(next); setFilters(next); setOffset(0) }}>
                        {r.actor}
                      </button>
                    </td>
                    <td className="px-4 py-2 tabular-nums text-muted-foreground">{r.tenant_id ?? '—'}</td>
                    <td className="px-4 py-2 font-mono text-xs text-muted-foreground" dir="ltr">{r.ip}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div className="flex items-center justify-between border-t px-4 py-2.5 text-xs text-muted-foreground">
            <span>{t('logs.range', { from: num.format(offset + 1), to: num.format(offset + rows.length), total: num.format(total) })}</span>
            <div className="flex gap-1">
              <Button variant="ghost" size="sm" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - PAGE))} aria-label={t('logs.prev')}>
                <ChevronLeft className="rtl:rotate-180" />
              </Button>
              <Button variant="ghost" size="sm" disabled={offset + PAGE >= total} onClick={() => setOffset(offset + PAGE)} aria-label={t('logs.next')}>
                <ChevronRight className="rtl:rotate-180" />
              </Button>
            </div>
          </div>
        </Card>
      )}
    </>
  )
}

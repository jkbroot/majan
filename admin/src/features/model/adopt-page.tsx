// Adopting the tables of an existing database (a Laravel app's, for example)
// as collections. Majan reads and writes their rows but never changes their
// structure; adopting again follows the app's migrations.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, DatabaseZap } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input, Select } from '@/components/ui/input'
import { Badge, ErrorNote, PageHeader } from '@/components/ui/misc'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'

type Status = 'new' | 'changed' | 'unchanged'

interface Plan {
  adopted: { table: string; collection: string; status: Status }[]
  skipped: { table: string; column?: string; code: string; reason: string; detail?: string }[]
}

// Laravel's own tables: offered, but not chosen by default.
const FRAMEWORK = new Set(['migrations', 'jobs', 'job_batches', 'failed_jobs', 'cache', 'cache_locks', 'sessions', 'password_reset_tokens', 'personal_access_tokens'])

const TONE: Record<Status, 'success' | 'primary' | 'neutral'> = { new: 'success', changed: 'primary', unchanged: 'neutral' }

export function AdoptPage() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const platform = useIsPlatformAdmin()
  const [schema, setSchema] = useState('')
  const [chosen, setChosen] = useState<Set<string>>(new Set())
  const [names, setNames] = useState<Record<string, string>>({})

  const schemas = useQuery({
    queryKey: ['adopt-schemas'],
    queryFn: () => api.get<{ data: { name: string; tables: number }[] }>('/admin/schema/adopt').then((r) => r.data),
    enabled: platform,
    retry: false,
  })
  // The full picture of a schema, before any choice narrows it.
  const preview = useQuery({
    queryKey: ['adopt-preview', schema],
    queryFn: () => api.post<{ data: Plan }>('/admin/schema/adopt/preview', { schema }).then((r) => r.data),
    enabled: platform && schema !== '',
    retry: false,
  })
  useEffect(() => {
    setChosen(new Set(preview.data?.adopted.filter((a) => a.status !== 'unchanged' && !FRAMEWORK.has(a.table)).map((a) => a.table) ?? []))
    setNames({})
  }, [preview.data])

  const adopt = useMutation({
    mutationFn: () => {
      const renamed = Object.fromEntries(Object.entries(names).filter(([table, n]) => n && chosen.has(table)))
      return api.post<{ data: Plan }>('/admin/schema/adopt', { schema, tables: [...chosen], names: renamed }).then((r) => r.data)
    },
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['collections'] })
      await preview.refetch()
    },
  })

  const skippedTables = useMemo(() => preview.data?.skipped.filter((s) => !s.column) ?? [], [preview.data])
  const skippedColumns = useMemo(() => {
    const by: Record<string, { column: string; reason: string }[]> = {}
    for (const s of preview.data?.skipped ?? []) if (s.column) (by[s.table] ??= []).push({ column: s.column, reason: t(`adopt.why.${s.code}`, { type: s.detail, defaultValue: s.reason }) })
    return by
  }, [preview.data])

  if (!platform) return <><PageHeader title={t('adopt.title')} /><ErrorNote>{t('settings.platform_only')}</ErrorNote></>

  const failure = schemas.error ?? preview.error ?? adopt.error
  const toggle = (table: string, on: boolean) => {
    const next = new Set(chosen)
    if (on) next.add(table)
    else next.delete(table)
    setChosen(next)
  }

  return (
    <>
      <PageHeader title={t('adopt.title')} description={t('adopt.description')} />
      <div className="grid max-w-4xl gap-6">
        <Card className="space-y-4 p-5">
          <div className="flex flex-wrap items-end justify-between gap-4">
            <label className="grid gap-1.5 text-sm">
              <span className="font-medium">{t('adopt.schema')}</span>
              <Select value={schema} onChange={(e) => { adopt.reset(); setSchema(e.target.value) }} className="w-64" dir="ltr">
                <option value="">{t('adopt.pick_schema')}</option>
                {schemas.data?.map((s) => <option key={s.name} value={s.name}>{s.name} ({s.tables})</option>)}
              </Select>
            </label>
            <p className="max-w-md text-xs text-muted-foreground">{t('adopt.never_changed')}</p>
          </div>
          {schemas.data && schemas.data.length === 0 && <p className="rounded-lg border bg-muted/40 p-3 text-sm">{t('adopt.no_schemas')}</p>}
          {failure && <ErrorNote>{failure instanceof ApiError ? failure.message : String(failure)}</ErrorNote>}
          {preview.isFetching && <p className="text-sm text-muted-foreground">{t('adopt.reading')}</p>}

          {preview.data && (
            preview.data.adopted.length === 0
              ? <p className="rounded-lg border bg-muted/40 p-3 text-sm">{t('adopt.nothing')}</p>
              : (
                <div className="space-y-3">
                  <ul className="divide-y rounded-lg border text-sm">
                    {preview.data.adopted.map((a) => (
                      <li key={a.table} className="grid gap-2 px-3 py-2.5 sm:grid-cols-[auto_1fr_14rem_auto] sm:items-center sm:gap-3">
                        <input
                          type="checkbox"
                          aria-label={a.table}
                          className="size-4 rounded border-input accent-[var(--primary)]"
                          checked={chosen.has(a.table)}
                          onChange={(e) => toggle(a.table, e.target.checked)}
                        />
                        <div className="min-w-0">
                          <code dir="ltr" className="font-mono text-xs">{schema}.{a.table}</code>
                          {skippedColumns[a.table] && (
                            <p className="mt-0.5 text-xs text-muted-foreground">
                              {t('adopt.columns_left_out', { count: skippedColumns[a.table].length })}{' '}
                              <bdi dir="ltr" className="font-mono" title={skippedColumns[a.table].map((c) => `${c.column}: ${c.reason}`).join('\n')}>
                                {skippedColumns[a.table].map((c) => c.column).join(', ')}
                              </bdi>
                            </p>
                          )}
                        </div>
                        {a.status === 'new'
                          ? <Input dir="ltr" aria-label={t('adopt.collection_name')} placeholder={a.collection} value={names[a.table] ?? ''} onChange={(e) => setNames({ ...names, [a.table]: e.target.value })} className="h-8 font-mono text-xs" />
                          : <Link to={`/model/${a.collection}`} className="font-mono text-xs text-primary hover:underline" dir="ltr">{a.collection}</Link>}
                        <Badge tone={TONE[a.status]}>{t(`adopt.status.${a.status}`)}</Badge>
                      </li>
                    ))}
                  </ul>
                  <div className="flex flex-wrap items-center gap-3">
                    <Button disabled={adopt.isPending || chosen.size === 0} onClick={() => adopt.mutate()}>
                      <DatabaseZap />{adopt.isPending ? t('adopt.adopting') : t('adopt.adopt', { count: chosen.size })}
                    </Button>
                    <span className="text-xs text-muted-foreground">{t('adopt.again_hint')}</span>
                  </div>
                  {adopt.isSuccess && <p className="text-sm text-success">{t('adopt.done', { count: adopt.data.adopted.length })}</p>}
                </div>
              )
          )}

          {skippedTables.length > 0 && (
            <div className="space-y-2 rounded-lg border border-warning/40 bg-warning/5 p-3">
              <p className="flex items-center gap-2 text-sm font-medium"><AlertTriangle className="size-4" />{t('adopt.tables_left_out', { count: skippedTables.length })}</p>
              <ul className="space-y-1 text-sm">
                {skippedTables.map((s) => <li key={s.table} className="flex flex-wrap gap-x-2"><code dir="ltr" className="font-mono text-xs">{s.table}</code><span className="text-muted-foreground">{t(`adopt.why.${s.code}`, { defaultValue: s.reason })}</span></li>)}
              </ul>
            </div>
          )}
        </Card>

        <p className="text-xs text-muted-foreground">{t('sync.cli')} <code dir="ltr" className="font-mono">majan db:adopt public --dry-run</code></p>
      </div>
    </>
  )
}

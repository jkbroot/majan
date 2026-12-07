// Moving the data model between installs: download this install's snapshot,
// or load another one, review what it would change, and apply it.
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, ArrowRightLeft, Download, FileUp } from 'lucide-react'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Badge, ErrorNote, PageHeader } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'

type Action = 'create_collection' | 'update_collection' | 'delete_collection' | 'add_field' | 'update_field' | 'delete_field' | 'reorder_fields'

interface Change {
  action: Action
  collection: string
  field?: string
  destructive: boolean
  skipped: boolean
}

interface Diff {
  hash: string
  changes: Change[]
  conflicts: { collection: string; field: string; reason: string }[]
}

interface Snapshot {
  majan: number
  hash: string
  collections: { name: string }[]
}

const TONE: Record<Action, string> = {
  create_collection: 'text-success',
  add_field: 'text-success',
  update_collection: 'text-primary',
  update_field: 'text-primary',
  reorder_fields: 'text-muted-foreground',
  delete_collection: 'text-danger',
  delete_field: 'text-danger',
}

export function SchemaSyncPage() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const platform = useIsPlatformAdmin()
  const input = useRef<HTMLInputElement>(null)
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [fileName, setFileName] = useState('')
  const [allowDelete, setAllowDelete] = useState(false)
  const [readError, setReadError] = useState<string | null>(null)

  const diff = useMutation({
    mutationFn: (v: { snapshot: Snapshot; allow_delete: boolean }) => api.post<{ data: Diff }>('/admin/schema/diff', v).then((r) => r.data),
  })
  const apply = useMutation({
    mutationFn: () => api.post<{ data: Diff }>('/admin/schema/apply', { snapshot, allow_delete: allowDelete, hash: diff.data?.hash }).then((r) => r.data),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['collections'] })
      if (snapshot) diff.mutate({ snapshot, allow_delete: allowDelete })
    },
  })

  if (!platform) return <><PageHeader title={t('sync.title')} /><ErrorNote>{t('settings.platform_only')}</ErrorNote></>

  const load = async (file: File) => {
    setReadError(null)
    apply.reset()
    try {
      const s = JSON.parse(await file.text()) as Snapshot
      if (typeof s !== 'object' || !Array.isArray(s?.collections)) throw new Error('shape')
      setSnapshot(s)
      setFileName(file.name)
      diff.mutate({ snapshot: s, allow_delete: allowDelete })
    } catch {
      setSnapshot(null)
      setReadError(t('sync.not_a_snapshot'))
    }
  }
  const toggleDelete = (v: boolean) => {
    setAllowDelete(v)
    apply.reset()
    if (snapshot) diff.mutate({ snapshot, allow_delete: v })
  }

  const d = diff.data
  const pending = d?.changes.filter((c) => !c.skipped) ?? []
  const kept = d?.changes.filter((c) => c.skipped) ?? []
  const destructive = pending.filter((c) => c.destructive)
  const failure = diff.error ?? apply.error

  return (
    <>
      <PageHeader title={t('sync.title')} description={t('sync.description')} />
      <div className="grid max-w-4xl gap-6">
        <Card className="flex flex-wrap items-center justify-between gap-4 p-5">
          <div>
            <h2 className="font-semibold">{t('sync.export')}</h2>
            <p className="mt-1 text-sm text-muted-foreground">{t('sync.export_hint')}</p>
          </div>
          <Button variant="outline" onClick={() => void api.download('/admin/schema/snapshot', {}, 'majan-schema.json')}><Download />{t('sync.download')}</Button>
        </Card>

        <Card className="space-y-4 p-5">
          <div className="flex flex-wrap items-center justify-between gap-4">
            <div>
              <h2 className="font-semibold">{t('sync.import')}</h2>
              <p className="mt-1 text-sm text-muted-foreground">{t('sync.import_hint')}</p>
            </div>
            <Button onClick={() => input.current?.click()}><FileUp />{t('sync.choose')}</Button>
            <input ref={input} type="file" accept="application/json,.json" className="hidden" onChange={(e) => { const f = e.target.files?.[0]; if (f) void load(f); e.target.value = '' }} />
          </div>
          <Switch checked={allowDelete} onChange={toggleDelete} label={t('sync.allow_delete')} hint={t('sync.allow_delete_hint')} />
          {readError && <ErrorNote>{readError}</ErrorNote>}
          {failure && <ErrorNote>{failure instanceof ApiError ? failure.message : String(failure)}</ErrorNote>}
          {snapshot && (
            <p className="text-sm text-muted-foreground">
              {t('sync.loaded', { file: fileName, count: snapshot.collections.length })} <code dir="ltr" className="font-mono text-xs">{snapshot.hash.slice(0, 12)}</code>
            </p>
          )}
          {diff.isPending && <p className="text-sm text-muted-foreground">{t('sync.comparing')}</p>}

          {d && d.conflicts.length > 0 && (
            <div className="space-y-2 rounded-lg border border-danger/40 bg-danger/5 p-3">
              <p className="flex items-center gap-2 text-sm font-medium text-danger"><AlertTriangle className="size-4" />{t('sync.conflicts')}</p>
              <ul className="space-y-1 text-sm">
                {d.conflicts.map((c, i) => <li key={i}><code dir="ltr" className="font-mono text-xs">{c.collection}{c.field && `.${c.field}`}</code> — <span dir="ltr">{c.reason}</span></li>)}
              </ul>
            </div>
          )}

          {d && d.conflicts.length === 0 && (
            pending.length === 0
              ? <p className="rounded-lg border bg-muted/40 p-3 text-sm">{t('sync.up_to_date')}</p>
              : (
                <div className="space-y-3">
                  <ul className="divide-y rounded-lg border text-sm">
                    {pending.map((c, i) => (
                      <li key={i} className="flex items-center gap-3 px-3 py-2">
                        <span className={cn('w-40 shrink-0 text-xs font-medium', TONE[c.action])}>{t(`sync.actions.${c.action}`)}</span>
                        <code dir="ltr" className="flex-1 font-mono text-xs">{c.collection}{c.field && `.${c.field}`}</code>
                        {c.destructive && <Badge tone="warning">{t('sync.data_lost')}</Badge>}
                      </li>
                    ))}
                  </ul>
                  <div className="flex flex-wrap items-center gap-3">
                    <Button
                      variant={destructive.length ? 'danger' : 'primary'}
                      disabled={apply.isPending}
                      onClick={() => (!destructive.length || confirm(t('sync.confirm_delete', { count: destructive.length }))) && apply.mutate()}
                    >
                      <ArrowRightLeft />{apply.isPending ? t('sync.applying') : t('sync.apply', { count: pending.length })}
                    </Button>
                    <span className="text-xs text-muted-foreground">{t('sync.one_transaction')}</span>
                  </div>
                </div>
              )
          )}
          {apply.isSuccess && <p className="text-sm text-success">{t('sync.applied')}</p>}
          {kept.length > 0 && (
            <details className="text-sm">
              <summary className="cursor-pointer text-muted-foreground">{t('sync.kept', { count: kept.length })}</summary>
              <ul className="mt-2 space-y-1">
                {kept.map((c, i) => <li key={i}><code dir="ltr" className="font-mono text-xs">{c.collection}{c.field && `.${c.field}`}</code></li>)}
              </ul>
            </details>
          )}
        </Card>

        <p className="text-xs text-muted-foreground">{t('sync.cli')} <code dir="ltr" className="font-mono">majan schema:snapshot file.json</code> · <code dir="ltr" className="font-mono">majan schema:apply file.json --dry-run</code></p>
      </div>
    </>
  )
}

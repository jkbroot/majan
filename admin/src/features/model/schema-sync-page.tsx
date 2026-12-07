// Moving the data model between installs: download this install's snapshot,
// or load another one, review what it would change, and apply it.
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Download, FileUp } from 'lucide-react'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { ErrorNote, PageHeader } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'

import { type SchemaDiff, SchemaDiffView } from './schema-diff'

interface Snapshot {
  majan: number
  hash: string
  collections: { name: string }[]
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
    mutationFn: (v: { snapshot: Snapshot; allow_delete: boolean }) => api.post<{ data: SchemaDiff }>('/admin/schema/diff', v).then((r) => r.data),
  })
  const apply = useMutation({
    mutationFn: () => api.post<{ data: SchemaDiff }>('/admin/schema/apply', { snapshot, allow_delete: allowDelete, hash: diff.data?.hash }).then((r) => r.data),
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
  const failure = diff.error ?? apply.error
  const applied = apply.isSuccess && <p className="text-sm text-success">{t('sync.applied')}</p>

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

          {d
            ? <SchemaDiffView diff={d} applying={apply.isPending} onApply={() => apply.mutate()}>{applied}</SchemaDiffView>
            : applied}
        </Card>

        <p className="text-xs text-muted-foreground">{t('sync.cli')} <code dir="ltr" className="font-mono">majan schema:snapshot file.json</code> · <code dir="ltr" className="font-mono">majan schema:apply file.json --dry-run</code></p>
      </div>
    </>
  )
}

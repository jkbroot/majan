import { useQueryClient } from '@tanstack/react-query'
import { CheckCircle2, FileSpreadsheet } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'

interface ImportResult {
  dry_run: boolean
  rows: number
  created: number
  updated: number
  errors: { line: number; message: string }[]
}

/** Two-step CSV import: validate (dry run), then import. */
export function ImportDialog({ collection, open, onClose }: { collection: string; open: boolean; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const [file, setFile] = useState<File | null>(null)
  const [result, setResult] = useState<ImportResult | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const run = async (dryRun: boolean) => {
    if (!file) return
    setBusy(true)
    setError(null)
    try {
      const form = new FormData()
      form.append('file', file)
      form.append('dry_run', dryRun ? 'true' : 'false')
      form.append('locale', i18n.resolvedLanguage ?? 'ar')
      const r = await api.upload<ImportResult>(`/admin/items/${collection}/import`, form)
      setResult(r)
      if (!dryRun) await qc.invalidateQueries({ queryKey: ['items', collection] })
    } catch (e) {
      setError(e instanceof ApiError ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }

  const close = () => {
    setFile(null)
    setResult(null)
    setError(null)
    onClose()
  }
  const imported = result && !result.dry_run

  return (
    <Dialog
      open={open}
      onClose={close}
      title={t('csv.import_title')}
      footer={
        imported ? (
          <Button onClick={close}>{t('common.close')}</Button>
        ) : (
          <>
            <Button variant="outline" onClick={close}>{t('model.cancel')}</Button>
            <Button variant="outline" disabled={!file || busy} onClick={() => run(true)}>{t('csv.validate')}</Button>
            <Button disabled={!file || busy || !result?.dry_run} onClick={() => run(false)}>{t('csv.import')}</Button>
          </>
        )
      }
    >
      <div className="space-y-4">
        <p className="text-sm text-muted-foreground">{t('csv.import_hint')}</p>
        <label className="flex cursor-pointer items-center gap-3 rounded-lg border border-dashed p-4 hover:bg-muted/40">
          <FileSpreadsheet className="size-6 text-muted-foreground" />
          <span className="flex-1 text-sm">{file ? file.name : t('csv.choose_file')}</span>
          <input type="file" accept=".csv,text/csv" hidden onChange={(e) => { setFile(e.target.files?.[0] ?? null); setResult(null) }} />
        </label>
        {error && <ErrorNote>{error}</ErrorNote>}
        {result && (
          <div className="space-y-3 rounded-lg border p-4 text-sm">
            <p className="flex items-center gap-2 font-medium">
              <CheckCircle2 className="size-4 text-success" />
              {result.dry_run
                ? t('csv.valid_rows', { count: result.rows - result.errors.length, total: result.rows })
                : t('csv.done', { created: result.created, updated: result.updated })}
            </p>
            {result.errors.length > 0 && (
              <ul className="max-h-48 space-y-1 overflow-y-auto text-xs text-danger">
                {result.errors.map((e, i) => <li key={i}>{t('csv.line', { line: e.line })}: {e.message}</li>)}
              </ul>
            )}
          </div>
        )}
      </div>
    </Dialog>
  )
}

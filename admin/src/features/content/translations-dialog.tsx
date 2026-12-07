// Translation tools for a collection: what is untranslated per language,
// export for translators (XLIFF 1.2 or CSV) and import of their work.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Download, Upload } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Select } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { api, ApiError } from '@/lib/api'
import type { Collection, Field } from '@/lib/types'

interface Summary {
  fields: string[]
  locales: string[]
  default_locale: string
  missing: Record<string, number>
}

interface ImportResult {
  dry_run: boolean
  target: string
  units: number
  items: number
  updated: number
  errors: { id: number; message: string }[]
}

/** Fields the translation tools handle: translatable string and text fields. */
export const translatableText = (c: Collection): Field[] =>
  c.fields.filter((f) => f.translations && (f.type === 'string' || f.type === 'text') && !f.relation)

export function TranslationsDialog({ collection: c, open, onClose }: { collection: Collection; open: boolean; onClose: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const summary = useQuery({
    queryKey: ['translations', c.name],
    queryFn: () => api.get<{ data: Summary }>(`/admin/items/${c.name}/translations`).then((r) => r.data),
    enabled: open,
  })
  const s = summary.data
  const [source, setSource] = useState<string | null>(null)
  const [target, setTarget] = useState<string | null>(null)
  const [missingOnly, setMissingOnly] = useState(true)
  const [file, setFile] = useState<File | null>(null)
  const [result, setResult] = useState<ImportResult | null>(null)
  const src = source ?? s?.default_locale ?? ''
  const others = (s?.locales ?? []).filter((l) => l !== src)
  const tgt = target && target !== src ? target : others[0] ?? ''

  const download = useMutation({
    mutationFn: (format: 'xliff' | 'csv') =>
      api.download(`/admin/items/${c.name}/translations/export`, { source: src, target: tgt, format, missing: String(missingOnly) },
        `${c.name}.${src}-${tgt}.${format === 'xliff' ? 'xlf' : 'csv'}`),
  })
  const upload = useMutation({
    mutationFn: (dryRun: boolean) => {
      const form = new FormData()
      form.append('file', file!)
      form.append('target', tgt)
      form.append('dry_run', String(dryRun))
      return api.upload<ImportResult>(`/admin/items/${c.name}/translations/import`, form)
    },
    onSuccess: async (r) => {
      setResult(r)
      if (!r.dry_run) {
        await qc.invalidateQueries({ queryKey: ['items', c.name] })
        await qc.invalidateQueries({ queryKey: ['translations', c.name] })
      }
    },
  })
  const error = summary.error ?? download.error ?? upload.error

  return (
    <Dialog open={open} onClose={onClose} title={t('translations.title')}>
      <div className="space-y-5">
        {error && <p role="alert" className="text-sm text-danger">{error instanceof ApiError ? error.message : String(error)}</p>}
        {s && (
          <section className="space-y-2">
            <h3 className="text-sm font-semibold">{t('translations.missing')}</h3>
            <ul className="flex flex-wrap gap-2">
              {s.locales.map((l) => (
                <li key={l} className="rounded-md border px-3 py-1.5 text-sm">
                  <span className="font-mono text-xs uppercase text-muted-foreground">{l}</span>
                  <span className="ms-2 tabular-nums">{s.missing[l] ?? 0}</span>
                </li>
              ))}
            </ul>
            <p className="text-xs text-muted-foreground">{t('translations.missing_hint', { fields: s.fields.join('، ') })}</p>
          </section>
        )}

        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('translations.source')}>
            <Select value={src} onChange={(e) => setSource(e.target.value)}>
              {(s?.locales ?? []).map((l) => <option key={l} value={l}>{l}</option>)}
            </Select>
          </FormRow>
          <FormRow label={t('translations.target')}>
            <Select value={tgt} onChange={(e) => setTarget(e.target.value)}>
              {others.map((l) => <option key={l} value={l}>{l}</option>)}
            </Select>
          </FormRow>
        </div>

        <section className="space-y-3 rounded-lg border p-4">
          <h3 className="text-sm font-semibold">{t('translations.export')}</h3>
          <Switch checked={missingOnly} onChange={setMissingOnly} label={t('translations.missing_only')} />
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" disabled={!tgt || download.isPending} onClick={() => download.mutate('xliff')}><Download />XLIFF</Button>
            <Button variant="outline" disabled={!tgt || download.isPending} onClick={() => download.mutate('csv')}><Download />CSV</Button>
          </div>
        </section>

        <section className="space-y-3 rounded-lg border p-4">
          <h3 className="text-sm font-semibold">{t('translations.import')}</h3>
          <p className="text-xs text-muted-foreground">{t('translations.import_hint')}</p>
          <input type="file" accept=".xlf,.xliff,.xml,.csv" aria-label={t('translations.file')}
            className="block w-full text-sm file:me-3 file:cursor-pointer file:rounded-md file:border file:bg-transparent file:px-3 file:py-1.5 file:text-sm"
            onChange={(e) => { setFile(e.target.files?.[0] ?? null); setResult(null) }} />
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" disabled={!file || !tgt || upload.isPending} onClick={() => upload.mutate(true)}>{t('translations.check')}</Button>
            <Button disabled={!file || !tgt || upload.isPending} onClick={() => upload.mutate(false)}><Upload />{t('translations.apply')}</Button>
          </div>
          {result && (
            <div role="status" className="space-y-1 text-sm">
              <p>{t(result.dry_run ? 'translations.checked' : 'translations.applied', { units: result.units, items: result.items, updated: result.updated, target: result.target })}</p>
              {result.errors.length > 0 && (
                <ul className="max-h-40 space-y-0.5 overflow-y-auto text-xs text-danger">
                  {result.errors.map((e) => <li key={e.id}>#{e.id}: {e.message}</li>)}
                </ul>
              )}
            </div>
          )}
        </section>
      </div>
    </Dialog>
  )
}

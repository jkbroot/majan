import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, Download, Eye, LayoutTemplate, Upload, XCircle } from 'lucide-react'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { localized } from '@/features/plugins/use-plugins'
import { api, ApiError } from '@/lib/api'
import { useIsSuperAdmin } from '@/providers/auth'

interface Summary {
  id: string
  version: string
  name: Record<string, string>
  description: Record<string, string>
  requires: { features: string[]; locales: string[] }
  counts: Record<'collections' | 'policies' | 'flows' | 'endpoints' | 'dashboards' | 'plugins', number>
}

interface Preview {
  collections: string[]
  roles: { scope: string; name: string }[]
  policies: string[]
  flows: string[]
  endpoints: string[]
  dashboards: string[]
  plugins: string[]
  conflicts: string[]
  missing: string[]
  warnings: string[]
}

/** What is previewed: a built-in template by id, or an imported file. */
type Source = { kind: 'builtin'; id: string; title: string } | { kind: 'file'; template: Record<string, unknown>; title: string }

const message = (e: unknown) => (e instanceof ApiError ? e.message : e instanceof Error ? e.message : String(e))
const PARTS = ['collections', 'policies', 'flows', 'endpoints', 'dashboards', 'plugins'] as const

/** Ready-made templates: preview what one adds, then apply it all at once; export and import projects. */
export function TemplatesPage() {
  const { t, i18n } = useTranslation()
  const lang = i18n.resolvedLanguage ?? 'ar'
  const superAdmin = useIsSuperAdmin()
  const file = useRef<HTMLInputElement>(null)
  const [source, setSource] = useState<Source | null>(null)
  const [fileError, setFileError] = useState<string | null>(null)
  const list = useQuery({
    queryKey: ['templates'],
    queryFn: () => api.get<{ data: Summary[] }>('/admin/templates').then((r) => r.data),
    enabled: superAdmin,
  })
  const exporter = useMutation({
    mutationFn: async () => {
      const r = await api.get<{ data: unknown }>('/admin/templates/export', { id: 'my_project' })
      const href = URL.createObjectURL(new Blob([JSON.stringify(r.data, null, 2)], { type: 'application/json' }))
      Object.assign(document.createElement('a'), { href, download: 'majan-template.json' }).click()
      URL.revokeObjectURL(href)
    },
  })

  const onFile = async (f: File | undefined) => {
    if (!f) return
    setFileError(null)
    try {
      const template = JSON.parse(await f.text()) as Record<string, unknown>
      if (typeof template?.id !== 'string') throw new Error(t('templates.bad_file'))
      setSource({ kind: 'file', template, title: localized(template.name as Record<string, string>, lang, template.id) })
    } catch (e) {
      setFileError(message(e))
    } finally {
      if (file.current) file.current.value = ''
    }
  }

  if (!superAdmin) return <EmptyState icon={LayoutTemplate} title={t('common.super_admin_only')} />
  const error = fileError ?? (list.error ? message(list.error) : exporter.error ? message(exporter.error) : null)

  return (
    <>
      <PageHeader
        title={t('templates.title')}
        description={t('templates.subtitle')}
        actions={
          <>
            <input ref={file} type="file" accept="application/json,.json" className="hidden" onChange={(e) => void onFile(e.target.files?.[0])} />
            <Button variant="outline" onClick={() => file.current?.click()}><Upload />{t('templates.import')}</Button>
            <Button variant="outline" onClick={() => exporter.mutate()} disabled={exporter.isPending}><Download />{t('templates.export')}</Button>
          </>
        }
      />
      {error && <div className="mb-4"><ErrorNote>{error}</ErrorNote></div>}
      <p className="mb-4 rounded-md bg-muted px-3 py-2 text-xs text-muted-foreground">{t('templates.export_note')}</p>

      {list.isLoading ? <Skeleton className="h-48" /> : (
        <div className="grid gap-4 md:grid-cols-3">
          {(list.data ?? []).map((x) => (
            <Card key={x.id} className="flex flex-col gap-3 p-5">
              <div>
                <p className="font-semibold">{localized(x.name, lang, x.id)}</p>
                <p className="text-flow font-mono text-xs text-muted-foreground" dir="ltr">{x.id} · v{x.version}</p>
              </div>
              <p className="text-sm text-muted-foreground">{localized(x.description, lang)}</p>
              <div className="flex flex-wrap gap-1.5">
                {PARTS.filter((p) => x.counts[p] > 0).map((p) => <Badge key={p}>{t(`templates.parts.${p}`)}: {x.counts[p]}</Badge>)}
              </div>
              <Button className="mt-auto" variant="outline" onClick={() => setSource({ kind: 'builtin', id: x.id, title: localized(x.name, lang, x.id) })}>
                <Eye />{t('templates.preview')}
              </Button>
            </Card>
          ))}
        </div>
      )}
      <PreviewSheet source={source} onClose={() => setSource(null)} />
    </>
  )
}

function PreviewSheet({ source, onClose }: { source: Source | null; onClose: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const key = source ? (source.kind === 'builtin' ? source.id : JSON.stringify(source.template)) : ''
  const preview = useQuery({
    queryKey: ['template-preview', key],
    queryFn: () =>
      (source!.kind === 'builtin'
        ? api.post<{ data: Preview }>(`/admin/templates/${source!.id}/preview`)
        : api.post<{ data: Preview }>('/admin/templates/preview', { template: source!.template })
      ).then((r) => r.data),
    enabled: Boolean(source),
    gcTime: 0,
  })
  const apply = useMutation({
    mutationFn: () =>
      source!.kind === 'builtin'
        ? api.post(`/admin/templates/${source!.id}/apply`)
        : api.post('/admin/templates/apply', { template: source!.template }),
    onSuccess: () => qc.invalidateQueries(),
  })
  const p = preview.data
  const blocked = Boolean(p && (p.conflicts.length || p.missing.length))
  const close = () => { apply.reset(); onClose() }

  const group = (label: string, items: string[]) =>
    items.length > 0 && (
      <div>
        <p className="mb-1.5 text-xs font-medium text-muted-foreground">{label}</p>
        <div className="flex flex-wrap gap-1.5">{items.map((i) => <Badge key={i} className="font-mono" dir="ltr">{i}</Badge>)}</div>
      </div>
    )
  const notes = (items: string[], tone: 'danger' | 'warning', Icon: typeof XCircle, title: string) =>
    items.length > 0 && (
      <div className={tone === 'danger' ? 'rounded-lg border border-danger/40 bg-danger/10 p-4' : 'rounded-lg border border-warning/50 bg-warning/10 p-4'}>
        <p className="mb-2 flex items-center gap-2 text-sm font-semibold"><Icon className="size-4" />{title}</p>
        <ul className="list-disc space-y-1 ps-5 text-sm">{items.map((i) => <li key={i} dir="auto">{i}</li>)}</ul>
      </div>
    )

  return (
    <Sheet open={Boolean(source)} onClose={close} title={source?.title ?? ''} description={t('templates.preview_hint')}
      footer={
        apply.isSuccess ? <Button onClick={close}>{t('common.close')}</Button> : (
          <Button disabled={!p || blocked || apply.isPending} onClick={() => void ask(t('templates.apply_confirm'), { action: t('templates.apply') }).then((ok) => ok && apply.mutate())}>
            {apply.isPending ? t('templates.applying') : t('templates.apply')}
          </Button>
        )
      }>
      {preview.isLoading ? <Skeleton className="h-48" /> : preview.error ? <ErrorNote>{message(preview.error)}</ErrorNote> : p && (
        <div className="space-y-5">
          {apply.isSuccess && <div role="status" className="rounded-lg border border-success/40 bg-success/10 px-4 py-3 text-sm">{t('templates.applied')}</div>}
          {apply.error && <ErrorNote>{message(apply.error)}</ErrorNote>}
          {notes(p.conflicts, 'danger', XCircle, t('templates.conflicts'))}
          {notes(p.missing, 'danger', XCircle, t('templates.missing'))}
          {notes(p.warnings, 'warning', AlertTriangle, t('templates.warnings'))}
          <p className="text-sm font-semibold">{t('templates.will_create')}</p>
          {group(t('templates.parts.collections'), p.collections)}
          {group(t('templates.parts.roles'), p.roles.map((r) => `${r.scope}:${r.name}`))}
          {group(t('templates.parts.policies'), p.policies)}
          {group(t('templates.parts.flows'), p.flows)}
          {group(t('templates.parts.endpoints'), p.endpoints)}
          {group(t('templates.parts.dashboards'), p.dashboards)}
          {group(t('templates.parts.plugins'), p.plugins)}
        </div>
      )}
    </Sheet>
  )
}

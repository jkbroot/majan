import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Play, Puzzle, Trash2, Upload } from 'lucide-react'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { FormRow, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { Switch } from '@/components/ui/switch'
import { Tabs } from '@/components/ui/tabs'
import { JsonField } from '@/features/flows/json-field'
import { api, ApiError } from '@/lib/api'
import { useIsSuperAdmin } from '@/providers/auth'

import { MarketplaceTab } from './marketplace'
import { PanelSummary } from './panel-summary'
import { indexFailed, useMarketplace } from './use-marketplace'
import { type InstalledPlugin, localized, type Plugin, usePlugins } from './use-plugins'

const message = (e: unknown) => (e instanceof ApiError ? e.message : e instanceof Error ? e.message : String(e))

/** Installed plugins: install or upgrade a manifest, turn on or off, test-run operations. */
export function PluginsPage() {
  const { t, i18n } = useTranslation()
  const lang = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const superAdmin = useIsSuperAdmin()
  const plugins = usePlugins()
  const file = useRef<HTMLInputElement>(null)
  const [open, setOpen] = useState<InstalledPlugin | null>(null)
  const [readError, setReadError] = useState<string | null>(null)
  const market = useMarketplace()
  // Shown when the index is configured, also while it fails, so the reason is seen.
  const hasMarket = market.data?.enabled === true || indexFailed(market.error)
  const [tab, setTab] = useState<'installed' | 'market'>('installed')
  const view = hasMarket ? tab : 'installed'
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: ['plugins'] })
    // Turning a plugin on or off adds or removes its panel extensions.
    return qc.invalidateQueries({ queryKey: ['extensions'] })
  }

  const install = useMutation({
    mutationFn: (p: Plugin) => api.put(`/admin/plugins/${encodeURIComponent(p.id)}`, p),
    onSuccess: refresh,
  })
  const toggle = useMutation({ mutationFn: (x: InstalledPlugin) => api.patch(`/admin/plugins/${x.plugin.id}`, { enabled: !x.enabled }), onSuccess: refresh })
  const remove = useMutation({ mutationFn: (id: string) => api.delete(`/admin/plugins/${id}`), onSuccess: refresh })

  const onFile = async (f: File | undefined) => {
    if (!f) return
    setReadError(null)
    try {
      const manifest = JSON.parse(await f.text()) as Plugin
      if (!manifest?.id) throw new Error(t('plugins.bad_file'))
      install.mutate(manifest)
    } catch (e) {
      setReadError(message(e))
    } finally {
      if (file.current) file.current.value = ''
    }
  }

  if (!superAdmin) return <EmptyState icon={Puzzle} title={t('common.super_admin_only')} />
  const error = readError ?? (install.error ?? toggle.error ?? remove.error ?? plugins.error ? message(install.error ?? toggle.error ?? remove.error ?? plugins.error) : null)
  const list = plugins.data ?? []

  return (
    <>
      <PageHeader
        title={t('plugins.title')}
        description={t('plugins.subtitle')}
        actions={view === 'installed' &&
          <>
            <input ref={file} type="file" accept="application/json,.json" className="hidden" onChange={(e) => void onFile(e.target.files?.[0])} />
            <Button onClick={() => file.current?.click()} disabled={install.isPending}><Upload />{t('plugins.install')}</Button>
          </>
        }
      />
      {hasMarket && (
        <Tabs value={view} onChange={setTab} items={[
          { value: 'installed', label: t('market.installed_tab') },
          { value: 'market', label: t('market.tab') },
        ]} />
      )}
      {view === 'market' ? <MarketplaceTab market={market} /> : <>
      {error && <div className="mb-4"><ErrorNote>{error}</ErrorNote></div>}
      {install.isSuccess && <div role="status" className="mb-4 rounded-lg border border-success/40 bg-success/10 px-4 py-3 text-sm">{t('plugins.installed')}</div>}
      <p className="mb-4 rounded-md bg-muted px-3 py-2 text-xs text-muted-foreground">{t('plugins.sandbox_note')}</p>

      {plugins.isLoading ? <Skeleton className="h-48" /> : list.length === 0 ? (
        <EmptyState icon={Puzzle} title={t('plugins.empty')} hint={<span dir="ltr" className="font-mono text-xs">npx majan-plugin build &amp;&amp; npx majan-plugin install</span>} />
      ) : (
        <div className="grid gap-4 md:grid-cols-2">
          {list.map((x) => (
            <Card key={x.plugin.id} className="flex flex-col gap-3 p-5">
              <div className="flex items-start gap-3">
                <Puzzle className="mt-0.5 size-5 shrink-0 text-primary" />
                <div className="min-w-0 flex-1">
                  <p className="font-semibold">{localized(x.plugin.name, lang, x.plugin.id)}</p>
                  <p className="text-flow font-mono text-xs text-muted-foreground" dir="ltr">{x.plugin.id} · v{x.plugin.version}{x.plugin.author ? ` · ${x.plugin.author}` : ''}</p>
                </div>
                <Switch checked={x.enabled} disabled={toggle.isPending} onChange={() => toggle.mutate(x)} />
              </div>
              {x.plugin.description && <p className="text-sm text-muted-foreground">{localized(x.plugin.description, lang)}</p>}
              <div className="flex flex-wrap gap-1.5">
                {Object.keys(x.plugin.operations ?? {}).map((op) => <Badge key={op} className="font-mono" dir="ltr">{op}</Badge>)}
              </div>
              {x.plugin.panel && <PanelSummary panel={x.plugin.panel} />}
              <p className="text-xs text-muted-foreground">
                {x.used_by.length ? t('plugins.used_by', { list: x.used_by.map((u) => u.by).join('، ') }) : t('plugins.unused')}
              </p>
              <div className="mt-auto flex gap-2">
                <Button variant="outline" size="sm" disabled={!Object.keys(x.plugin.operations ?? {}).length} onClick={() => setOpen(x)}><Play />{t('plugins.try')}</Button>
                <Button variant="ghost" size="sm" className="ms-auto text-danger hover:bg-danger/10" disabled={remove.isPending || x.used_by.length > 0}
                  title={x.used_by.length ? t('plugins.in_use') : undefined}
                  onClick={() => void ask(t('plugins.remove_confirm', { name: x.plugin.id }), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate(x.plugin.id))}>
                  <Trash2 />{t('plugins.remove')}
                </Button>
              </div>
            </Card>
          ))}
        </div>
      )}
      </>}
      <TrySheet plugin={open} onClose={() => setOpen(null)} />
    </>
  )
}

/** Runs one operation with sample input and shows the result. */
function TrySheet({ plugin, onClose }: { plugin: InstalledPlugin | null; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const lang = i18n.resolvedLanguage ?? 'ar'
  const ops = plugin ? Object.keys(plugin.plugin.operations ?? {}) : []
  const [op, setOp] = useState('')
  const [input, setInput] = useState<unknown>({})
  const current = op && ops.includes(op) ? op : ops[0] ?? ''
  const meta = plugin?.plugin.operations?.[current]
  const run = useMutation({
    mutationFn: () => api.post<{ data: unknown }>(`/admin/plugins/${plugin!.plugin.id}/operations/${current}/run`, { input }).then((r) => r.data),
  })

  return (
    <Sheet open={Boolean(plugin)} onClose={() => { run.reset(); setOp(''); onClose() }} title={t('plugins.try')}
      description={<span dir="ltr" className="font-mono">{plugin?.plugin.id}</span>}
      footer={<Button onClick={() => run.mutate()} disabled={!current || run.isPending}><Play />{t('plugins.run')}</Button>}>
      <div className="space-y-5">
        <FormRow label={t('plugins.operation')}>
          <Select value={current} onChange={(e) => { setOp(e.target.value); run.reset() }}>
            {ops.map((o) => <option key={o} value={o}>{localized(plugin?.plugin.operations[o].label, lang, o)} ({o})</option>)}
          </Select>
        </FormRow>
        {meta?.description && <p className="text-sm text-muted-foreground">{localized(meta.description, lang)}</p>}
        {meta?.input && Object.keys(meta.input).length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            {Object.entries(meta.input).map(([k, f]) => <Badge key={k} className="font-mono" dir="ltr">{k}: {f.type}{f.required ? ' *' : ''}</Badge>)}
          </div>
        )}
        <FormRow label={t('plugins.input')}><JsonField rows={8} value={input} onChange={setInput} /></FormRow>
        {run.error && <ErrorNote>{message(run.error)}</ErrorNote>}
        {run.isSuccess && (
          <FormRow label={t('plugins.output')}>
            <pre dir="ltr" className="overflow-x-auto rounded-md bg-muted p-3 font-mono text-[12.5px]">{JSON.stringify(run.data, null, 2)}</pre>
          </FormRow>
        )}
      </div>
    </Sheet>
  )
}

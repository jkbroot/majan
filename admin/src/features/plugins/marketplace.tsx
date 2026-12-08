// The marketplace tab of the plugins page. Every text from the index is shown
// as text; the only link is an https homepage.
import type { UseQueryResult } from '@tanstack/react-query'
import { Check, Copy, Download, ExternalLink, RefreshCw, Search, ShieldAlert, Store } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, Skeleton } from '@/components/ui/misc'
import { ApiError } from '@/lib/api'

import { PanelSummary } from './panel-summary'
import {
  compareVersions, indexFailed, MARKET_CODES, type MarketPlugin, safeHomepage, toPanel,
  type Marketplace, useMarketDetails, useMarketInstall, useRefreshMarketplace,
} from './use-marketplace'
import { localized } from './use-plugins'

/** A clear text for each marketplace error, else the server's message. */
export function useMarketError() {
  const { t } = useTranslation()
  return (e: unknown): string | null => {
    if (!e) return null
    if (e instanceof ApiError) {
      if (e.code && (MARKET_CODES as readonly string[]).includes(e.code)) return t(`market.errors.${e.code}`)
      // An upgrade that drops extensions or operations still in use.
      if (e.status === 422 && e.message.includes('uses first')) return `${t('market.errors.in_use')} (${e.message})`
      return e.message
    }
    return e instanceof Error ? e.message : String(e)
  }
}

const isUpdate = (p: MarketPlugin) => Boolean(p.installed && compareVersions(p.latest, p.installed.version) > 0)

/** Takes the page's query, so opening the tab adds no observer that refetches. */
export function MarketplaceTab({ market }: { market: UseQueryResult<Marketplace> }) {
  const { t, i18n } = useTranslation()
  const lang = i18n.resolvedLanguage ?? 'ar'
  const refresh = useRefreshMarketplace()
  const errorText = useMarketError()
  const [q, setQ] = useState('')
  const [open, setOpen] = useState<string | null>(null)

  // An index failure, on refresh or refetch, hides the older list too.
  const data = market.data?.enabled && !indexFailed(refresh.error) && !indexFailed(market.error) ? market.data : null
  const plugins = useMemo(() => {
    const all = data?.plugins ?? []
    const needle = q.trim().toLowerCase()
    if (!needle) return all
    return all.filter((p) => [p.id, ...Object.values(p.name ?? {}), ...(p.tags ?? [])].some((s) => String(s).toLowerCase().includes(needle)))
  }, [data, q])
  const current = data?.plugins.find((p) => p.id === open) ?? null
  const error = errorText(refresh.error ?? market.error)

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <div className="relative min-w-0 flex-1 basis-48">
          <Search className="pointer-events-none absolute start-2.5 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('market.search')} aria-label={t('market.search')} className="ps-8" />
        </div>
        {data && !data.signed && <Badge tone="warning" className="gap-1"><ShieldAlert className="size-3.5" />{t('market.unsigned')}</Badge>}
        {data && <span className="text-xs text-muted-foreground">{data.index.name}</span>}
        <Button variant="outline" size="sm" onClick={() => refresh.mutate()} disabled={refresh.isPending || market.isFetching}>
          <RefreshCw className={refresh.isPending ? 'animate-spin' : undefined} />{t('market.refresh')}
        </Button>
      </div>
      {error && <ErrorNote>{error}</ErrorNote>}

      {market.isLoading ? <Skeleton className="h-48" /> : !data ? null : plugins.length === 0 ? (
        <EmptyState icon={Store} title={q ? t('market.no_match') : t('market.empty')} />
      ) : (
        <div className="grid gap-4 md:grid-cols-2">
          {plugins.map((p) => (
            <Card key={p.id} className="flex min-w-0 flex-col gap-2 p-5">
              <div className="flex items-start gap-2">
                <div className="min-w-0 flex-1">
                  <p dir="auto" className="font-semibold break-words">{localized(p.name, lang, p.id)}</p>
                  <p className="text-flow truncate font-mono text-xs text-muted-foreground" dir="ltr">{p.id} · v{p.latest}{p.author ? ` · ${p.author}` : ''}</p>
                </div>
                {isUpdate(p) ? <Badge tone="primary">{t('market.update_available')}</Badge>
                  : p.installed ? <Badge tone="success">{t('market.installed')}</Badge> : null}
              </div>
              {p.description && <p dir="auto" className="text-sm break-words text-muted-foreground">{localized(p.description, lang)}</p>}
              {!!p.tags?.length && (
                <div className="flex flex-wrap gap-1.5">
                  {p.tags.map((tag) => <Badge key={tag} dir="ltr">{tag}</Badge>)}
                </div>
              )}
              <div className="mt-auto pt-1">
                <Button variant="outline" size="sm" onClick={() => setOpen(p.id)}>{t('market.details')}</Button>
              </div>
            </Card>
          ))}
        </div>
      )}
      {current && <DetailsDialog plugin={current} onClose={() => setOpen(null)} />}
    </div>
  )
}

function DetailsDialog({ plugin, onClose }: { plugin: MarketPlugin; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const lang = i18n.resolvedLanguage ?? 'ar'
  const errorText = useMarketError()
  const versions = useMemo(() => [...plugin.versions].sort((a, b) => compareVersions(b.version, a.version)), [plugin.versions])
  const [picked, setPicked] = useState(plugin.latest)
  const details = useMarketDetails(plugin.id, picked)
  const install = useMarketInstall()
  const [copied, setCopied] = useState(false)

  const installed = plugin.installed?.version ?? null
  const cmp = installed ? compareVersions(picked, installed) : 1
  const homepage = safeHomepage(plugin.homepage)
  const d = details.data
  const panel = d ? toPanel(d.panel) : null
  const ops = Array.isArray(d?.operations) ? d.operations.filter((o): o is string => typeof o === 'string') : []
  const sha = d?.sha256 ?? versions.find((v) => v.version === picked)?.sha256 ?? ''

  const copy = () => {
    void navigator.clipboard?.writeText(sha)?.then(() => {
      setCopied(true)
      setTimeout(() => setCopied(false), 1500)
    }, () => { /* clipboard refused; the full value stays in the title */ })
  }

  const action = cmp > 0 && installed ? t('market.update') : t('market.install')
  const done = install.isSuccess && install.variables?.version === picked

  return (
    <Dialog open onClose={onClose} title={<span dir="auto">{localized(plugin.name, lang, plugin.id)}</span>}
      footer={
        <Button onClick={() => d && install.mutate({ id: plugin.id, version: picked, sha256: d.sha256 })}
          disabled={cmp <= 0 || install.isPending || !d || details.isFetching}>
          <Download />{cmp === 0 ? t('market.installed') : action}
        </Button>
      }>
      <div className="min-w-0 space-y-4 text-sm">
        <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
          <span dir="ltr" className="font-mono">{plugin.id}</span>
          {plugin.author && <span>· <bdi>{plugin.author}</bdi></span>}
          {plugin.license && <span>· <bdi>{plugin.license}</bdi></span>}
          {homepage && (
            <a href={homepage} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1 text-primary hover:underline">
              · {t('market.homepage')}<ExternalLink className="size-3" />
            </a>
          )}
        </p>
        {plugin.description && <p dir="auto" className="break-words text-muted-foreground">{localized(plugin.description, lang)}</p>}

        <FormRow label={t('market.version')}>
          <Select value={picked} onChange={(e) => { setPicked(e.target.value); install.reset() }}>
            {versions.map((v) => {
              const c = installed ? compareVersions(v.version, installed) : 1
              return (
                <option key={v.version} value={v.version} disabled={c < 0}>
                  {v.version}{c === 0 ? ` (${t('market.installed')})` : c < 0 ? ` (${t('market.older')})` : ''}
                </option>
              )
            })}
          </Select>
        </FormRow>
        {cmp < 0 && <p className="text-xs text-muted-foreground">{t('market.older_note', { version: installed })}</p>}

        {details.isLoading ? <Skeleton className="h-32" /> : details.error ? <ErrorNote>{errorText(details.error)}</ErrorNote> : d && (
          <>
            <div className="flex min-w-0 items-center gap-2 text-xs">
              <span className="text-muted-foreground">sha256</span>
              <code dir="ltr" className="truncate rounded bg-muted px-1.5 py-0.5 font-mono" title={sha}>{sha.slice(0, 12)}…{sha.slice(-8)}</code>
              <Button variant="ghost" size="icon" onClick={copy} aria-label={t('market.copy')} title={t('market.copy')}>
                {copied ? <Check className="text-success" /> : <Copy />}
              </Button>
            </div>
            <section className="space-y-1.5">
              <h3 className="text-xs font-semibold text-muted-foreground">{t('market.operations')}</h3>
              <div className="flex flex-wrap gap-1.5">
                {ops.length ? ops.map((o) => <Badge key={o} className="font-mono" dir="ltr">{o}</Badge>)
                  : <span className="text-xs text-muted-foreground">{t('extensions.none')}</span>}
              </div>
            </section>
            {panel && <PanelSummary panel={panel} />}
          </>
        )}
        {install.error && <ErrorNote>{errorText(install.error)}</ErrorNote>}
        {done && <div role="status" className="rounded-lg border border-success/40 bg-success/10 px-3 py-2">{t('market.done')}</div>}
      </div>
    </Dialog>
  )
}

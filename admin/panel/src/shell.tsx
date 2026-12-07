// The app panel's frame (sidebar navigation, top bar) and its pages. The
// definition comes from `/panel/{key}`, already cut to what this user may see.
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronsUpDown, ExternalLink, LayoutDashboard, LogOut, Menu, SearchX, Table2, X } from 'lucide-react'
import { createContext, lazy, Suspense, useContext, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, Navigate, NavLink, Outlet, useLocation, useNavigate, useParams, useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { EmptyState, ErrorNote, Skeleton } from '@/components/ui/misc'
import { iconFor } from '@/features/content/interfaces/icons'
import { ResourceForm } from '@/features/panels/runtime/resource-form'
import { type ListState, ResourceList } from '@/features/panels/runtime/resource-list'
import type { Linker } from '@/features/panels/runtime/widget-view'
import { type NavItem, type PanelDef, pick, type Target } from '@/features/panels/types'
import { api, ApiError, setRewrite } from '@/lib/api'
import { cn } from '@/lib/cn'
import { useServerInfo } from '@/lib/server-info'
import { collectionLabel, useCollections } from '@/lib/schema'
import type { Collection } from '@/lib/types'

import { usePanels } from './app'
import { useAppAuth } from './auth'
import { PreferenceButtons } from './login-page'

// Charts are heavy: dashboards load on demand.
const DashboardView = lazy(() => import('@/features/panels/runtime/dashboard-view').then((m) => ({ default: m.DashboardView })))

interface Opened { key: string; panel: PanelDef; files: { read: boolean; upload: boolean } | null }

/** The admin components call `/admin/...`; in the panel those map to the app API. */
function rewriteFor(key: string) {
  return (path: string) => {
    if (path.startsWith('/admin/items/')) return path.slice('/admin'.length)
    if (path === '/admin/collections') return `/panel/${key}/collections`
    if (path === '/admin/interfaces') return `/panel/${key}/interfaces`
    if (path === '/admin/files') return `/panel/${key}/files`
    if (path.startsWith('/admin/files/')) return path.slice('/admin'.length)
    return path
  }
}
let active: string | null = null

interface Ctx { key: string; def: PanelDef; all: Collection[]; linker: Linker }
const PanelCtx = createContext<Ctx | null>(null)
function usePanel() {
  const ctx = useContext(PanelCtx)
  if (!ctx) throw new Error('usePanel outside PanelShell')
  return ctx
}

function targetPath(key: string, t: Target): string | null {
  if (t.type === 'resource') return `/${key}/r/${t.key}`
  if (t.type === 'dashboard') return `/${key}/d/${t.key}`
  return null
}

function itemLabel(item: NavItem, def: PanelDef, all: Collection[], locale: string): string {
  const own = pick(item.label, locale)
  if (own) return own
  const t = item.target
  if (t.type === 'resource') {
    const r = def.resources.find((x) => x.key === t.key)
    const c = all.find((x) => x.name === r?.collection)
    return pick(r?.label, locale, c ? collectionLabel(c, locale) : t.key)
  }
  if (t.type === 'dashboard') return pick(def.dashboards.find((x) => x.key === t.key)?.label, locale, t.key)
  return t.url
}

function itemIcon(item: NavItem, def: PanelDef, all: Collection[]) {
  const t = item.target
  const named = item.icon ?? (t.type === 'resource' ? def.resources.find((x) => x.key === t.key)?.icon ?? all.find((c) => c.name === def.resources.find((x) => x.key === t.key)?.collection)?.icon ?? undefined
    : t.type === 'dashboard' ? def.dashboards.find((x) => x.key === t.key)?.icon : undefined)
  return iconFor(named) ?? (t.type === 'dashboard' ? LayoutDashboard : t.type === 'url' ? ExternalLink : Table2)
}

/** Brand colour as the panel's primary, for the whole page while it is open. */
function useBrand(color?: string) {
  useEffect(() => {
    const root = document.documentElement.style
    if (!color) return
    const vars: Record<string, string> = {
      '--primary': color,
      '--primary-foreground': 'oklch(0.99 0 0)',
      '--ring': `color-mix(in oklab, ${color} 40%, transparent)`,
      '--accent': `color-mix(in oklab, ${color} 13%, var(--card))`,
      '--accent-foreground': `color-mix(in oklab, ${color} 75%, var(--foreground))`,
      '--chart-1': color,
    }
    for (const [k, v] of Object.entries(vars)) root.setProperty(k, v)
    return () => Object.keys(vars).forEach((k) => root.removeProperty(k))
  }, [color])
}

function Sidebar({ ctx, onNavigate }: { ctx: Ctx; onNavigate: () => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const { user, logout } = useAppAuth()
  const panels = usePanels()
  const navigate = useNavigate()
  const [switching, setSwitching] = useState(false)
  const title = pick(ctx.def.title, locale, ctx.key)
  const many = (panels.data?.length ?? 0) > 1
  const brand = useServerInfo().data?.branding ?? null

  return (
    <div className="flex h-full flex-col">
      <div className="relative border-b p-3">
        <button type="button" disabled={!many} onClick={() => setSwitching(!switching)} className="flex w-full items-center gap-3 rounded-lg p-1.5 text-start enabled:cursor-pointer enabled:hover:bg-muted">
          <span className="grid size-9 shrink-0 place-items-center rounded-lg border bg-card"><img src={brand?.logo ?? `${import.meta.env.BASE_URL}favicon.svg`} alt="" className="size-6 object-contain" /></span>
          <span className="min-w-0 flex-1">
            <span className="block truncate font-semibold">{title}</span>
            {brand && <span className="block truncate text-xs text-muted-foreground">{brand.name}</span>}
          </span>
          {many && <ChevronsUpDown className="size-4 text-muted-foreground" />}
        </button>
        {switching && (
          <div className="absolute inset-x-3 top-full z-30 mt-1 rounded-lg border bg-card p-1 shadow-lg">
            {panels.data?.map((p) => (
              <button key={p.key} type="button" onClick={() => { setSwitching(false); navigate(`/${p.key}`); onNavigate() }}
                className={cn('flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-start text-sm hover:bg-muted', p.key === ctx.key && 'font-medium')}>
                <span className="size-2.5 rounded-full" style={{ background: p.color ?? 'var(--primary)' }} />{pick(p.title, locale, p.key)}
              </button>
            ))}
          </div>
        )}
      </div>
      <nav className="flex-1 space-y-5 overflow-y-auto p-3">
        {ctx.def.navigation.map((g, gi) => (
          <div key={gi}>
            {pick(g.label, locale) && <p className="mb-1.5 px-2 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground">{pick(g.label, locale)}</p>}
            <ul className="space-y-0.5">
              {g.items.map((item, ii) => {
                const Icon = itemIcon(item, ctx.def, ctx.all)
                const label = itemLabel(item, ctx.def, ctx.all, locale)
                const to = targetPath(ctx.key, item.target)
                const cls = ({ isActive }: { isActive: boolean }) =>
                  cn('flex items-center gap-2.5 rounded-md px-2 py-1.5 text-sm transition-colors', isActive ? 'bg-accent font-medium text-accent-foreground' : 'text-foreground/80 hover:bg-muted hover:text-foreground')
                return (
                  <li key={ii}>
                    {to ? (
                      <NavLink to={to} onClick={onNavigate} className={cls}><Icon className="size-4 shrink-0" /><span className="truncate">{label}</span></NavLink>
                    ) : (
                      <a href={item.target.type === 'url' ? item.target.url : '#'} target="_blank" rel="noreferrer" className={cls({ isActive: false })}>
                        <Icon className="size-4 shrink-0" /><span className="truncate">{label}</span>
                      </a>
                    )}
                  </li>
                )
              })}
            </ul>
          </div>
        ))}
      </nav>
      <div className="flex items-center gap-2.5 border-t p-3">
        <span className="grid size-8 shrink-0 place-items-center rounded-full bg-muted text-xs font-semibold">{user?.name.slice(0, 1)}</span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm font-medium">{user?.name}</span>
          <span className="block truncate text-xs text-muted-foreground" dir="auto">{user?.email ?? user?.phone ?? user?.role}</span>
        </span>
        <Button variant="ghost" size="icon" aria-label={t('auth.logout')} onClick={logout}><LogOut className="rtl:-scale-x-100" /></Button>
      </div>
    </div>
  )
}

export function PanelShell() {
  const { panel: key = '' } = useParams()
  const qc = useQueryClient()
  const navigate = useNavigate()
  const location = useLocation()
  const [open, setOpen] = useState(false)
  const { t } = useTranslation()

  // Switch the API paths before any child query runs for this panel.
  if (active !== key) {
    active = key
    setRewrite(rewriteFor(key))
    qc.removeQueries({ queryKey: ['collections'] })
    qc.removeQueries({ queryKey: ['interfaces'] })
  }
  const opened = useQuery({ queryKey: ['panel', key], queryFn: () => api.get<{ data: Opened }>(`/panel/${key}`).then((r) => r.data), retry: false })
  const collections = useCollections()
  // The tenant's colour wins over the panel's, so each tenant keeps its identity.
  const tenantColor = useServerInfo().data?.branding?.color
  useBrand(tenantColor ?? opened.data?.panel.color)
  useEffect(() => setOpen(false), [location.pathname])

  const ctx = useMemo<Ctx | null>(() => {
    if (!opened.data) return null
    const linker: Linker = {
      href: (t) => (targetPath(key, t) ? `/app${targetPath(key, t)}` : t.type === 'url' ? t.url : null),
      go: (t) => {
        const to = targetPath(key, t)
        if (to) navigate(to)
        else if (t.type === 'url') window.open(t.url, '_blank', 'noopener')
      },
      item: (resource, id) => navigate(`/${key}/r/${resource}/${id}`),
    }
    return { key, def: opened.data.panel, all: collections.data ?? [], linker }
  }, [opened.data, collections.data, key, navigate])

  if (opened.error) {
    return (
      <div className="grid min-h-dvh place-items-center p-6">
        <EmptyState icon={SearchX} title={t('app_panel.not_found')} hint={opened.error instanceof ApiError ? opened.error.message : undefined}
          action={<Link to="/" className="text-sm underline">{t('app_panel.choose_panel')}</Link>} />
      </div>
    )
  }
  if (!ctx || collections.isLoading) return <div className="p-8"><Skeleton className="h-96" /></div>

  return (
    <PanelCtx.Provider value={ctx}>
      <div className="flex min-h-dvh">
        <aside className="sticky top-0 hidden h-dvh w-64 shrink-0 border-e bg-sidebar lg:block">
          <Sidebar ctx={ctx} onNavigate={() => {}} />
        </aside>
        {open && (
          <div className="fixed inset-0 z-40 lg:hidden">
            <button type="button" aria-label={t('common.close')} className="absolute inset-0 bg-black/40" onClick={() => setOpen(false)} />
            <aside className="absolute inset-y-0 start-0 w-72 bg-sidebar shadow-xl"><Sidebar ctx={ctx} onNavigate={() => setOpen(false)} /></aside>
          </div>
        )}
        <div className="flex min-w-0 flex-1 flex-col">
          <header className="sticky top-0 z-20 flex h-14 items-center gap-2 border-b bg-background/85 px-4 backdrop-blur">
            <Button variant="ghost" size="icon" className="lg:hidden" aria-label={t('app_panel.menu')} onClick={() => setOpen(!open)}>{open ? <X /> : <Menu />}</Button>
            <div className="flex-1" />
            <PreferenceButtons />
          </header>
          <main className="flex-1 p-4 sm:p-6 lg:p-8">
            <Outlet />
          </main>
        </div>
      </div>
    </PanelCtx.Provider>
  )
}

export function HomeRedirect() {
  const { key, def } = usePanel()
  const { t } = useTranslation()
  const first =
    def.home ??
    def.navigation.flatMap((g) => g.items.map((i) => i.target)).find((x) => x.type !== 'url') ??
    (def.dashboards[0] ? { type: 'dashboard' as const, key: def.dashboards[0].key } : def.resources[0] ? { type: 'resource' as const, key: def.resources[0].key } : null)
  const to = first ? targetPath(key, first) : null
  if (to) return <Navigate to={to} replace />
  return <EmptyState icon={LayoutDashboard} title={t('app_panel.nothing_here')} hint={t('app_panel.nothing_here_hint')} />
}

function Missing() {
  const { t } = useTranslation()
  return <EmptyState icon={SearchX} title={t('app_panel.not_found')} />
}

export function DashboardPage() {
  const { dashboard = '' } = useParams()
  const { key, def, all, linker } = usePanel()
  const d = def.dashboards.find((x) => x.key === dashboard)
  if (!d) return <Missing />
  return (
    <Suspense fallback={<Skeleton className="h-96" />}>
      <DashboardView dashboard={d} def={def} all={all} linker={linker} source={(x) => ({ kind: 'panel', panel: key, dashboard: x.key })} />
    </Suspense>
  )
}

function readState(params: URLSearchParams): ListState {
  let f: ListState['f']
  try {
    f = params.get('f') ? JSON.parse(params.get('f')!) : undefined
  } catch {
    f = undefined
  }
  return { tab: params.get('tab') ?? undefined, q: params.get('q') ?? undefined, sort: params.get('sort') ?? undefined, page: Number(params.get('page') ?? 0) || 0, f }
}

function writeState(s: ListState): Record<string, string> {
  const out: Record<string, string> = {}
  if (s.tab) out.tab = s.tab
  if (s.q) out.q = s.q
  if (s.sort) out.sort = s.sort
  if (s.page) out.page = String(s.page)
  const f = Object.fromEntries(Object.entries(s.f ?? {}).filter(([, v]) => v !== undefined))
  if (Object.keys(f).length) out.f = JSON.stringify(f)
  return out
}

export function ListPage() {
  const { resource = '' } = useParams()
  const { key, def, all } = usePanel()
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const r = def.resources.find((x) => x.key === resource)
  if (!r) return <Missing />
  return (
    <ResourceList
      key={r.key}
      resource={r}
      all={all}
      state={readState(params)}
      onState={(s) => setParams(writeState(s))}
      onOpen={(id) => navigate(`/${key}/r/${r.key}/${id}`)}
      onCreate={() => navigate(`/${key}/r/${r.key}/new`)}
    />
  )
}

export function ItemPage() {
  const { resource = '', id = 'new' } = useParams()
  const { key, def, all } = usePanel()
  const navigate = useNavigate()
  const r = def.resources.find((x) => x.key === resource)
  if (!r) return <Missing />
  if (id === 'new' && !(r.actions?.create ?? true)) return <ErrorNote>{'403'}</ErrorNote>
  const back = () => navigate(`/${key}/r/${r.key}`)
  return (
    <ResourceForm
      key={`${r.key}-${id}`}
      resource={r}
      all={all}
      id={id}
      onBack={back}
      onDone={back}
      onCreated={(newId, again) => (again ? navigate(`/${key}/r/${r.key}/new`, { replace: true }) : navigate(`/${key}/r/${r.key}/${newId}`, { replace: true }))}
    />
  )
}

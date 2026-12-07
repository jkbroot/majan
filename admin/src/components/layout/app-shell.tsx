import { useQueryClient } from '@tanstack/react-query'
import { GitBranch, LogOut, Moon, PanelLeftClose, PanelLeftOpen, Search, Sun, SunMoon } from 'lucide-react'
import { Fragment, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, NavLink, Outlet, useLocation, useMatches } from 'react-router'

import { Button } from '@/components/ui/button'
import { AssistantButton } from '@/features/assistant/assistant'
import { moduleAt, moduleIcon, modulePath } from '@/features/extensions/module-page'
import { extensionLabel, extensionRef, extensionsOfKind, useExtensions } from '@/features/extensions/use-extensions'
import { NotificationBell } from '@/features/notifications/notification-bell'
import { useIsPlatformAdmin, useTenants } from '@/features/tenants/use-tenants'
import { auth } from '@/lib/api'
import { type Branding, useApplyBranding, useBranding } from '@/lib/branding'
import { cn } from '@/lib/cn'
import { useRealtime } from '@/lib/realtime'
import { useServerInfo } from '@/lib/server-info'
import { useAuth } from '@/providers/auth'
import { type Theme, usePreferences } from '@/providers/preferences'

import { CommandPalette, openPalette } from './command-palette'
import { moduleLabelKey, ModuleNav } from './module-nav'
import { mayOpen, type Module, MODULES, moduleOf } from './modules'
import { useNavOpen } from './use-nav'

/** Route option: the page fills the whole work area (no padding, no width cap). */
export interface RouteHandle {
  bleed?: boolean
}

/**
 * Panel layout: module rail | contextual sidebar (collapsible) | header + page.
 * Logical order, so the rail sits on the right in Arabic and on the left in English.
 */
/** Path parts that name a page rather than a record. */
const NAMED: Record<string, string> = { new: 'shell.new', '~sync': 'sync.title', '~adopt': 'adopt.title', '~branches': 'branches.title' }

export function AppShell() {
  const { pathname } = useLocation()
  const matches = useMatches()
  const bleed = matches.some((m) => (m.handle as RouteHandle | undefined)?.bleed)
  const module = moduleOf(pathname)
  // A plugin module (`/x/...`) is none of the built-in ones.
  const extension = pathname.startsWith('/x/')
  const nav = useNavOpen()
  const [mobileNav, setMobileNav] = useState(false)
  useEffect(() => setMobileNav(false), [pathname])
  // Only modules with a list (collections, flows) get the sidebar.
  const hasNav = !!module.nav && !extension
  const branding = useBranding(true)
  useApplyBranding(branding)

  return (
    <div className="flex h-dvh flex-col overflow-hidden">
      <BranchBanner />
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <CommandPalette />
        <ModuleRail active={extension ? null : module} branding={branding} />
        {/* Contextual sidebar: in the layout on wide screens, over the page on narrow ones. */}
        {hasNav && <aside
          className={cn(
            'hidden shrink-0 overflow-hidden border-e bg-sidebar transition-[width] duration-200 ease-out motion-reduce:transition-none lg:block',
            nav.open ? 'w-64' : 'w-0 border-e-0',
          )}
          aria-hidden={!nav.open}
        >
          <div className="h-full w-64">
            <ModuleNav module={module} />
          </div>
        </aside>}
        {hasNav && mobileNav && (
          <div className="fixed inset-0 z-40 lg:hidden">
            <button type="button" aria-label="close" className="absolute inset-0 bg-black/40" onClick={() => setMobileNav(false)} />
            <aside className="absolute inset-y-0 start-14 w-72 max-w-[80vw] border-e bg-sidebar shadow-xl">
              <ModuleNav module={module} />
            </aside>
          </div>
        )}
        <div className="flex min-w-0 flex-1 flex-col">
          <HeaderBar
            module={module}
            navOpen={nav.open}
            hasNav={hasNav}
            onToggleNav={() => (window.innerWidth >= 1024 ? nav.toggle() : setMobileNav((v) => !v))}
          />
          <main className={cn('min-h-0 flex-1', bleed ? 'overflow-hidden' : 'overflow-y-auto')}>
            {bleed ? (
              <Outlet />
            ) : (
              <div className="mx-auto w-full max-w-7xl p-4 md:p-8">
                <Outlet />
              </div>
            )}
          </main>
        </div>
      </div>
    </div>
  )
}

/** On a branch server: a strip above everything, so a preview is never taken for production. */
function BranchBanner() {
  const { t } = useTranslation()
  const branch = useServerInfo().data?.branch
  if (!branch) return null
  return (
    <div role="status" className="flex h-7 shrink-0 items-center justify-center gap-2 border-b border-warning/60 bg-warning/25 px-3 text-xs font-medium">
      <GitBranch className="size-3.5 shrink-0" aria-hidden />
      <span className="truncate">{t('branches.banner', { name: branch })}</span>
    </div>
  )
}

function ModuleRail({ active, branding }: { active: Module | null; branding: Branding | null }) {
  const { t, i18n } = useTranslation()
  const { pathname } = useLocation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const extensions = extensionsOfKind(useExtensions().data, 'module')
  const tenants = useTenants()
  const platform = useIsPlatformAdmin()
  const { admin } = useAuth()
  const perSchema = useServerInfo().data?.tenancy === 'schema_per_tenant'
  const modules = MODULES.filter((m) => (m.id !== 'tenants' || tenants.data?.shared) && mayOpen(m.audience, { platform, superAdmin: !!admin?.super_admin, perSchema }))
  const groups = (['work', 'build', 'platform'] as const).map((g) => modules.filter((m) => m.group === g))

  return (
    <nav aria-label={t('shell.modules')} className="flex w-14 shrink-0 flex-col items-center border-e bg-rail py-2 text-rail-foreground">
      <Link to="/" className="mb-2 grid size-10 place-items-center rounded-lg" title={branding?.name ?? t('app.name')}>
        <img src={branding?.logo ?? '/favicon.svg'} alt={branding?.name ?? t('app.name')} className="size-7 object-contain" />
      </Link>
      <div className="flex flex-1 flex-col items-center gap-1">
        {groups.map((g, i) => (
          <Fragment key={i}>
            {i > 0 && <span className="my-1.5 h-px w-6 bg-rail-foreground/15" aria-hidden />}
            {g.map((m) => {
              const label = t(moduleLabelKey(m.id))
              const on = m.id === active?.id
              return (
                <NavLink
                  key={m.id}
                  to={m.to}
                  aria-label={label}
                  aria-current={on ? 'page' : undefined}
                  className={cn(
                    'group relative grid size-10 place-items-center rounded-lg transition-colors',
                    on ? 'bg-rail-active text-rail-active-foreground shadow-sm' : 'text-rail-foreground/70 hover:bg-rail-hover hover:text-rail-foreground',
                  )}
                >
                  <m.icon className="size-[19px]" />
                  <RailTip>{label}</RailTip>
                </NavLink>
              )
            })}
          </Fragment>
        ))}
        {extensions.length > 0 && <span className="my-1.5 h-px w-6 bg-rail-foreground/15" aria-hidden />}
        {extensions.map((e) => {
          const label = extensionLabel(e, locale)
          const to = modulePath(e)
          const on = pathname === to || pathname.startsWith(`${to}/`)
          const Icon = moduleIcon(e)
          return (
            <NavLink
              key={extensionRef(e)}
              to={to}
              aria-label={label}
              aria-current={on ? 'page' : undefined}
              className={cn(
                'group relative grid size-10 place-items-center rounded-lg transition-colors',
                on ? 'bg-rail-active text-rail-active-foreground shadow-sm' : 'text-rail-foreground/70 hover:bg-rail-hover hover:text-rail-foreground',
              )}
            >
              <Icon className="size-[19px]" />
              <RailTip>{label}</RailTip>
            </NavLink>
          )
        })}
      </div>
      <AccountButton />
    </nav>
  )
}

/** Hover / focus label next to a rail button. */
function RailTip({ children }: { children: string }) {
  return (
    <span className="pointer-events-none absolute start-full z-50 ms-2 hidden whitespace-nowrap rounded-md bg-foreground px-2 py-1 text-xs font-medium text-background shadow-lg group-hover:block group-focus-visible:block">
      {children}
    </span>
  )
}

function AccountButton() {
  const { t } = useTranslation()
  const { admin, logout } = useAuth()
  if (!admin) return null
  return (
    <div className="mt-2 flex flex-col items-center gap-1">
      <button type="button" onClick={() => void logout()} aria-label={t('auth.logout')} className="group relative grid size-10 place-items-center rounded-lg text-rail-foreground/70 hover:bg-rail-hover hover:text-rail-foreground">
        <LogOut className="size-[18px] rtl:-scale-x-100" />
        <RailTip>{t('auth.logout')}</RailTip>
      </button>
      <NavLink to="/account" aria-label={t('account.title')} className="group relative grid size-9 place-items-center rounded-full bg-primary text-xs font-semibold text-primary-foreground ring-2 ring-rail hover:ring-primary/50">
        {admin.name.slice(0, 1).toUpperCase()}
        <RailTip>{`${admin.name} · ${admin.email}`}</RailTip>
      </NavLink>
    </div>
  )
}

function HeaderBar({ module, navOpen, hasNav, onToggleNav }: { module: Module; navOpen: boolean; hasNav: boolean; onToggleNav: () => void }) {
  const { t } = useTranslation()
  const { admin } = useAuth()
  const { pathname } = useLocation()
  const [tenant, setTenant] = useState(auth.tenant)
  const live = useRealtime(Boolean(admin), tenant)
  const { theme, setTheme, locale, setLocale } = usePreferences()
  const next: Record<Theme, Theme> = { light: 'dark', dark: 'system', system: 'light' }
  const ThemeIcon = theme === 'light' ? Sun : theme === 'dark' ? Moon : SunMoon
  const ToggleIcon = navOpen ? PanelLeftClose : PanelLeftOpen
  // The part of the path below the module: a collection, an item, a flow.
  // Pages with a fixed path (`new`, `~sync`) show their name instead.
  const crumbs = pathname === '/' ? [] : pathname.slice(module.to.length).split('/').filter(Boolean).map(decodeURIComponent)
  // On a plugin module the title is the module's label.
  const { data: extensions } = useExtensions()
  const ext = moduleAt(extensions, pathname)

  return (
    <header className="flex h-14 shrink-0 items-center gap-1 border-b bg-background px-3">
      {hasNav && (
        <Button variant="ghost" size="icon" onClick={onToggleNav} aria-label={t(navOpen ? 'shell.collapse' : 'shell.expand')} title={`${t(navOpen ? 'shell.collapse' : 'shell.expand')} (Ctrl+B)`}>
          <ToggleIcon className="rtl:-scale-x-100" />
        </Button>
      )}
      {pathname.startsWith('/x/') ? (
        <p className="me-auto min-w-0 truncate text-sm font-medium">{ext ? extensionLabel(ext, locale) : t('extensions.module')}</p>
      ) : <ol className="me-auto flex min-w-0 items-center gap-1.5 text-sm">
        <li className={cn('shrink-0', crumbs.length ? 'text-muted-foreground' : 'font-medium')}>
          {crumbs.length ? <Link to={module.to} className="hover:text-foreground">{t(moduleLabelKey(module.id))}</Link> : t(moduleLabelKey(module.id))}
        </li>
        {crumbs.map((c, i) => (
          <li key={i} className="flex min-w-0 items-center gap-1.5">
            <span className="text-muted-foreground/50" aria-hidden>/</span>
            {i < crumbs.length - 1 ? (
              <Link to={`${module.to}/${crumbs.slice(0, i + 1).join('/')}`} dir="auto" className="truncate font-mono text-xs text-muted-foreground hover:text-foreground">{c}</Link>
            ) : (
              <span dir="auto" className={cn('truncate text-xs font-medium', !NAMED[c] && 'font-mono')}>{NAMED[c] ? t(NAMED[c]) : c}</span>
            )}
          </li>
        ))}
      </ol>}
      <span className="flex items-center gap-1.5 px-2 text-xs text-muted-foreground" title={t(`realtime.${live}`)}>
        <span className={cn('size-2 rounded-full', live === 'live' ? 'bg-success' : live === 'connecting' ? 'animate-pulse bg-warning' : 'bg-muted-foreground/50')} aria-hidden />
        <span className="hidden sm:inline">{t(`realtime.${live}`)}</span>
      </span>
      <TenantSwitcher value={tenant} onChange={setTenant} />
      <Button variant="ghost" size="sm" onClick={openPalette} aria-label={t('palette.title')} title={t('palette.title')} className="gap-2 text-muted-foreground">
        <Search /><kbd dir="ltr" className="hidden rounded border px-1 text-[10px] sm:inline">{navigator.platform.startsWith('Mac') ? '⌘K' : 'Ctrl K'}</kbd>
      </Button>
      <AssistantButton />
      <NotificationBell />
      <Button variant="ghost" size="sm" onClick={() => setLocale(locale === 'ar' ? 'en' : 'ar')} aria-label={t('language.label')}>
        {locale === 'ar' ? t('language.en') : t('language.ar')}
      </Button>
      <Button variant="ghost" size="icon" onClick={() => setTheme(next[theme])} aria-label={t('theme.label')} title={t(`theme.${theme}`)}>
        <ThemeIcon />
      </Button>
    </header>
  )
}

/** Platform admins of a multi-tenant install choose the tenant they work in. */
function TenantSwitcher({ value, onChange }: { value: string | null; onChange: (slug: string | null) => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const tenants = useTenants()
  if (!tenants.data?.shared) return null
  return (
    <select
      aria-label={t('tenants.switch')}
      value={value ?? ''}
      onChange={(e) => {
        const slug = e.target.value || null
        auth.setTenant(slug)
        onChange(slug)
        // Everything on screen belongs to the previous tenant.
        void qc.invalidateQueries()
      }}
      className="h-8 rounded-md border bg-transparent px-2 text-sm"
    >
      <option value="">{t('tenants.all')}</option>
      {tenants.data.data.filter((x) => x.active).map((x) => <option key={x.id} value={x.slug}>{x.name}</option>)}
    </select>
  )
}

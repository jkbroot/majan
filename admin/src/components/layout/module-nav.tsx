import { useQuery } from '@tanstack/react-query'
import type { LucideIcon } from 'lucide-react'
import { Bookmark, Database, FileText, Plus, Search, Users, Workflow } from 'lucide-react'
import { type ReactNode, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { NavLink, useLocation } from 'react-router'

import { useBookmarks } from '@/features/content/bookmarks/bookmarks'
import { NewFlowDialog } from '@/features/flows/flows-page'
import type { Flow } from '@/features/flows/types'
import { NewCollectionDialog } from '@/features/model/model-list-page'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'
import { collectionLabel, useCollections } from '@/lib/schema'

import { type Module, type ModuleId } from './modules'

export const moduleLabelKey = (id: ModuleId) => (id === 'model' ? 'nav.collections' : `nav.${id}`)

/** The sidebar next to the rail: what the current module holds. */
export function ModuleNav({ module }: { module: Module }) {
  const { t } = useTranslation()
  const body: Partial<Record<ModuleId, ReactNode>> = {
    content: <CollectionLinks base="/content" icon={FileText} />,
    model: <CollectionLinks base="/model" icon={Database} create />,
    flows: <FlowLinks />,
  }
  return (
    <div className="flex h-full flex-col">
      <div className="flex h-14 shrink-0 items-center border-b px-4">
        <h2 className="truncate text-[15px] font-semibold">{t(moduleLabelKey(module.id))}</h2>
      </div>
      {body[module.id]}
    </div>
  )
}

function NavSearch({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const { t } = useTranslation()
  return (
    <label className="mx-3 mt-3 flex h-8 items-center gap-2 rounded-md border bg-background px-2 text-sm focus-within:ring-2 focus-within:ring-ring">
      <Search className="size-3.5 shrink-0 text-muted-foreground" />
      <input value={value} onChange={(e) => onChange(e.target.value)} placeholder={t('shell.search')} className="min-w-0 flex-1 bg-transparent outline-none placeholder:text-muted-foreground" />
    </label>
  )
}

function NavItem({ to, icon: Icon, label, hint, trailing, active, nested }: {
  to: string; icon: LucideIcon; label: string; hint?: string; trailing?: ReactNode
  /** Overrides the route match (links that differ only by their query). */
  active?: boolean
  nested?: boolean
}) {
  return (
    <NavLink
      to={to}
      aria-current={active ? 'page' : undefined}
      className={({ isActive }) =>
        cn(
          'group flex items-center gap-2.5 rounded-md px-2.5 py-1.5 text-sm transition-colors',
          nested && 'ms-5 py-1 text-[13px]',
          (active ?? isActive) ? 'bg-accent font-medium text-accent-foreground' : 'text-foreground/80 hover:bg-muted hover:text-foreground',
        )
      }
    >
      <Icon className="size-4 shrink-0 opacity-70" />
      <span className="min-w-0 flex-1">
        <span className="block truncate">{label}</span>
        {hint && <span dir="ltr" className="block truncate text-start font-mono text-[11px] text-muted-foreground">{hint}</span>}
      </span>
      {trailing}
    </NavLink>
  )
}

function NavList({ children, empty }: { children: ReactNode[]; empty: string }) {
  return (
    <nav className="flex-1 space-y-0.5 overflow-y-auto p-2">
      {children.length ? children : <p className="px-2.5 py-6 text-center text-xs text-muted-foreground">{empty}</p>}
    </nav>
  )
}

function CreateButton({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <button type="button" onClick={onClick} className="m-3 mt-0 flex h-9 items-center justify-center gap-1.5 rounded-md border border-dashed text-sm text-muted-foreground transition-colors hover:border-primary hover:text-primary">
      <Plus className="size-4" />{label}
    </button>
  )
}

function CollectionLinks({ base, icon, create }: { base: string; icon: LucideIcon; create?: boolean }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const { data = [] } = useCollections()
  const [q, setQ] = useState('')
  const [creating, setCreating] = useState(false)
  // Saved views sit under their collection in the content module.
  const views = useBookmarks()
  const { pathname, search } = useLocation()
  const openView = Number(new URLSearchParams(search).get('bookmark')) || null
  const shown = useMemo(() => {
    const s = q.trim().toLowerCase()
    return data.filter((c) => !s || c.name.includes(s) || collectionLabel(c, locale).toLowerCase().includes(s))
  }, [data, q, locale])
  return (
    <>
      <NavSearch value={q} onChange={setQ} />
      <NavList empty={t(data.length ? 'shell.no_match' : 'shell.no_collections')}>
        {shown.map((c) => {
          const to = `${base}/${c.name}`
          const own = create ? [] : (views.data ?? []).filter((b) => b.collection === c.name)
          return (
            <div key={c.name}>
              <NavItem
                to={to}
                icon={icon}
                label={collectionLabel(c, locale)}
                hint={collectionLabel(c, locale) !== c.name ? c.name : undefined}
                active={own.length ? (pathname === to || pathname.startsWith(`${to}/`)) && openView === null : undefined}
                trailing={create ? <span className="text-[11px] tabular-nums text-muted-foreground">{c.fields.length}</span> : undefined}
              />
              {own.map((b) => (
                <NavItem
                  key={b.id}
                  nested
                  to={`${to}?bookmark=${b.id}`}
                  icon={b.scope === 'personal' ? Bookmark : Users}
                  label={b.name}
                  active={pathname === to && openView === b.id}
                />
              ))}
            </div>
          )
        })}
      </NavList>
      {create && <CreateButton label={t('model.new')} onClick={() => setCreating(true)} />}
      {create && <NewCollectionDialog open={creating} onClose={() => setCreating(false)} />}
    </>
  )
}

interface ListedFlow {
  flow: Flow
  last_run: { status: string; at: string } | null
}

function FlowLinks() {
  const { t } = useTranslation()
  const { data = [] } = useQuery({ queryKey: ['flows-list'], queryFn: () => api.get<{ data: ListedFlow[] }>('/admin/flows').then((r) => r.data) })
  const [q, setQ] = useState('')
  const [creating, setCreating] = useState(false)
  const s = q.trim().toLowerCase()
  const shown = data.filter(({ flow }) => !s || flow.id.includes(s) || flow.name.toLowerCase().includes(s))
  return (
    <>
      <NavSearch value={q} onChange={setQ} />
      <NavList empty={t(data.length ? 'shell.no_match' : 'flows.empty')}>
        {shown.map(({ flow, last_run }) => (
          <NavItem
            key={flow.id}
            to={`/flows/${flow.id}`}
            icon={Workflow}
            label={flow.name}
            hint={t(`flows.triggers.${flow.trigger.type}`)}
            trailing={
              <span
                title={flow.active ? t('flows.active') : t('shell.inactive')}
                className={cn('size-2 shrink-0 rounded-full', !flow.active ? 'bg-muted-foreground/40' : last_run?.status === 'failed' ? 'bg-danger' : 'bg-success')}
              />
            }
          />
        ))}
      </NavList>
      <CreateButton label={t('flows.new')} onClick={() => setCreating(true)} />
      {creating && <NewFlowDialog onClose={() => setCreating(false)} />}
    </>
  )
}

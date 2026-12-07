// Ctrl+K (⌘K): jump to a module or collection, or find an item across the
// collections the admin can read. Item search is the ordinary list endpoint
// with `search`, so policies and tenancy apply as everywhere else; a
// collection the admin cannot read just gives no results.
import { useQueries } from '@tanstack/react-query'
import { CornerDownLeft, FileText, Search } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { moduleIcon, modulePath } from '@/features/extensions/module-page'
import { extensionLabel, extensionRef, extensionsOfKind, useExtensions } from '@/features/extensions/use-extensions'
import { useIsPlatformAdmin, useTenants } from '@/features/tenants/use-tenants'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'
import { collectionLabel, displayRow, useCollections } from '@/lib/schema'
import type { Collection, ListResponse, Row } from '@/lib/types'
import { useServerInfo } from '@/lib/server-info'
import { useAuth } from '@/providers/auth'

import { moduleLabelKey } from './module-nav'
import { mayOpen, MODULES } from './modules'

/** At most this many collections are searched for items, three items each. */
const SEARCHED = 8
const PER = 3

interface Entry {
  key: string
  label: string
  hint?: string
  icon: React.ComponentType<{ className?: string }>
  to: string
}

const norm = (s: string) => s.toLocaleLowerCase().normalize('NFKD').replace(/[ً-ٰٟـ]/g, '')

function useDebounced<T>(value: T, ms: number): T {
  const [v, setV] = useState(value)
  useEffect(() => {
    const id = setTimeout(() => setV(value), ms)
    return () => clearTimeout(id)
  }, [value, ms])
  return v
}

/** Opens the palette from a button. */
export const openPalette = () => window.dispatchEvent(new Event('majan:palette'))

export function CommandPalette() {
  const [open, setOpen] = useState(false)
  useEffect(() => {
    const show = () => setOpen(true)
    window.addEventListener('majan:palette', show)
    return () => window.removeEventListener('majan:palette', show)
  }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        setOpen((o) => !o)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  return open ? <Palette onClose={() => setOpen(false)} /> : null
}

function Palette({ onClose }: { onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const navigate = useNavigate()
  const ref = useRef<HTMLDialogElement>(null)
  const [text, setText] = useState('')
  const [active, setActive] = useState(0)
  const query = useDebounced(text.trim(), 250)
  const { data: collections = [] } = useCollections()
  const platform = useIsPlatformAdmin()
  const { admin } = useAuth()
  const tenants = useTenants()
  const perSchema = useServerInfo().data?.tenancy === 'schema_per_tenant'
  const { data: extensions } = useExtensions()

  useEffect(() => {
    const d = ref.current
    if (d && !d.open) d.showModal()
  }, [])

  const visible = collections.filter((c) => !c.meta?.hidden)
  const go: Entry[] = useMemo(() => {
    const q = norm(text.trim())
    const modules = MODULES.filter((m) => (m.id !== 'tenants' || tenants.data?.shared) && mayOpen(m.audience, { platform, superAdmin: !!admin?.super_admin, perSchema })).map<Entry>((m) => ({
      key: `m:${m.id}`, label: t(moduleLabelKey(m.id)), icon: m.icon, to: m.to,
    }))
    // Modules from plugins sit with the built-in ones.
    const plugged = extensionsOfKind(extensions, 'module').map<Entry>((e) => ({
      key: `x:${extensionRef(e)}`, label: extensionLabel(e, locale), hint: e.plugin, icon: moduleIcon(e), to: modulePath(e),
    }))
    const cols = visible.map<Entry>((c) => ({ key: `c:${c.name}`, label: collectionLabel(c, locale), hint: c.name, icon: FileText, to: `/content/${c.name}` }))
    const all = [...modules, ...plugged, ...cols]
    return (q ? all.filter((e) => norm(e.label).includes(q) || (e.hint && norm(e.hint).includes(q))) : all).slice(0, q ? 8 : 6)
  }, [text, visible, locale, platform, perSchema, tenants.data, extensions, t])

  // Items: the first collections in the list, searched in parallel.
  const searched: Collection[] = query.length >= 2 ? visible.filter((c) => !c.meta?.singleton).slice(0, SEARCHED) : []
  const results = useQueries({
    queries: searched.map((c) => ({
      queryKey: ['palette', c.name, query],
      queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${c.name}`, { search: query, limit: PER }),
      retry: false,
      staleTime: 10_000,
    })),
  })
  const items: Entry[] = searched.flatMap((c, i) =>
    (results[i]?.data?.data ?? []).map<Entry>((row) => ({
      key: `i:${c.name}:${row.id}`,
      label: displayRow(c, row),
      hint: collectionLabel(c, locale),
      icon: FileText,
      to: `/content/${c.name}/${row.id}`,
    })),
  )
  const loading = results.some((r) => r.isFetching)
  const entries = [...go, ...items]
  const index = Math.min(active, Math.max(entries.length - 1, 0))

  const open = (e: Entry | undefined) => {
    if (!e) return
    onClose()
    navigate(e.to)
  }
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const n = entries.length
      if (n) setActive((index + (e.key === 'ArrowDown' ? 1 : n - 1)) % n)
    } else if (e.key === 'Enter') {
      e.preventDefault()
      open(entries[index])
    }
  }
  useEffect(() => {
    document.getElementById(`palette-${index}`)?.scrollIntoView({ block: 'nearest' })
  }, [index])

  const row = (e: Entry, i: number) => {
    const Icon = e.icon
    return (
      <li key={e.key} id={`palette-${i}`} role="option" aria-selected={i === index}
        onMouseEnter={() => setActive(i)} onClick={() => open(e)}
        className={cn('flex cursor-pointer items-center gap-3 rounded-md px-3 py-2 text-sm', i === index && 'bg-accent text-accent-foreground')}>
        <Icon className="size-4 shrink-0 text-muted-foreground" />
        <span className="truncate" dir="auto">{e.label}</span>
        {e.hint && <span className="ms-auto shrink-0 truncate text-xs text-muted-foreground" dir="auto">{e.hint}</span>}
        {i === index && <CornerDownLeft className={cn('size-3.5 shrink-0 text-muted-foreground', !e.hint && 'ms-auto')} />}
      </li>
    )
  }

  return (
    <dialog ref={ref} onClose={onClose} aria-label={t('palette.title')}
      onClick={(e) => { if (e.target === ref.current) onClose() }}
      className="mx-auto mt-[12vh] w-[min(600px,calc(100vw-2rem))] rounded-xl border bg-card p-0 text-card-foreground shadow-2xl backdrop:bg-black/40 backdrop:backdrop-blur-sm">
      <div className="flex items-center gap-3 border-b px-4">
        <Search className="size-4 shrink-0 text-muted-foreground" />
        <input autoFocus value={text} onChange={(e) => { setText(e.target.value); setActive(0) }} onKeyDown={onKey}
          placeholder={t('palette.placeholder')} aria-label={t('palette.placeholder')}
          role="combobox" aria-expanded aria-controls="palette-list" aria-activedescendant={entries.length ? `palette-${index}` : undefined}
          className="h-12 flex-1 bg-transparent text-sm outline-none placeholder:text-muted-foreground focus-visible:outline-none" />
        <kbd className="rounded border px-1.5 py-0.5 text-[10px] text-muted-foreground">Esc</kbd>
      </div>
      <ul id="palette-list" role="listbox" className="max-h-[50vh] space-y-0.5 overflow-y-auto p-2">
        {go.length > 0 && <li role="presentation" className="px-3 pb-1 pt-2 text-xs font-medium text-muted-foreground">{t('palette.go')}</li>}
        {go.map((e, i) => row(e, i))}
        {query.length >= 2 && (
          <li role="presentation" className="px-3 pb-1 pt-3 text-xs font-medium text-muted-foreground">
            {t('palette.items')}{loading ? ` · ${t('palette.searching')}` : ''}
          </li>
        )}
        {items.map((e, i) => row(e, go.length + i))}
        {query.length >= 2 && !loading && !items.length && (
          <li role="presentation" className="px-3 py-2 text-sm text-muted-foreground">{t('palette.none')}</li>
        )}
        {query.length < 2 && <li role="presentation" className="px-3 pt-3 text-xs text-muted-foreground">{t('palette.hint')}</li>}
      </ul>
    </dialog>
  )
}

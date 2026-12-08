// The list screen of an app panel resource: tabs, search, quick filters, a
// sortable table with the builder's columns and displays, bulk delete and
// pages. Items are read through `/admin/items` (the app panel maps it to
// `/items`), so every row and field still follows the viewer's policies.
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, ChevronLeft, ChevronRight, Inbox, Plus, Search, Trash2, X } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { Input, Select } from '@/components/ui/input'
import { EmptyState, ErrorNote, Skeleton } from '@/components/ui/misc'
import { DisplayValue } from '@/features/content/interfaces/displays'
import { iconFor } from '@/features/content/interfaces/icons'
import { M2OPicker } from '@/features/content/relation-picker'
import { FileThumb } from '@/features/files/file-thumb'
import { useFile } from '@/features/files/use-files'
import { api, ApiError } from '@/lib/api'
import { viewOf } from '@/lib/display'
import { cn } from '@/lib/cn'
import { choiceLabel } from '@/lib/interfaces'
import { collectionLabel, fieldLabel } from '@/lib/schema'
import type { Collection, Field, ListResponse, Row } from '@/lib/types'

import { type Column, pick, type Resource } from '../types'
import { fieldOf, readsSystem, widgetFields } from './fields'

/** The list state a page keeps in its URL. */
export interface ListState {
  tab?: string
  q?: string
  sort?: string
  page?: number
  /** Quick filter values by field. */
  f?: Record<string, unknown>
}

/** Columns the builder chose, the model's default for app users, or the first fields of the collection. */
export function columnsOf(r: Resource, c: Collection): Column[] {
  const chosen = (r.list?.columns ?? []).filter((col) => fieldOf(c, col.field))
  if (chosen.length) return chosen
  const model = (viewOf(c, 'app')?.columns ?? []).filter((n) => fieldOf(c, n)).map((field) => ({ field }))
  if (model.length) return model
  return c.fields
    .filter((f) => !f.meta?.hidden && f.relation?.kind !== 'o2m' && f.relation?.kind !== 'm2m' && f.type !== 'json')
    .slice(0, 6)
    .map((f) => ({ field: f.name }))
}

function hash(s: string) {
  let h = 0
  for (const ch of s) h = (h * 31 + ch.charCodeAt(0)) | 0
  return Math.abs(h)
}

function relative(value: string, locale: string) {
  const d = new Date(value.length <= 10 ? `${value}T00:00:00` : value)
  if (Number.isNaN(d.getTime())) return value
  const secs = (d.getTime() - Date.now()) / 1000
  const steps: [Intl.RelativeTimeFormatUnit, number][] = [['year', 31536000], ['month', 2592000], ['week', 604800], ['day', 86400], ['hour', 3600], ['minute', 60]]
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' })
  for (const [unit, size] of steps) if (Math.abs(secs) >= size) return rtf.format(Math.round(secs / size), unit)
  return rtf.format(Math.round(secs), 'second')
}

function Thumb({ value }: { value: unknown }) {
  const id = value && typeof value === 'object' ? (value as Row).id : (value as number | null)
  const { data } = useFile(id ?? null)
  if (!id) return <span className="text-muted-foreground">—</span>
  return <span className="block size-9 overflow-hidden rounded-md border bg-muted">{data && <FileThumb file={data} size={160} />}</span>
}

/** A cell as the builder asked: badge, thumbnail, relative date or the interface's own display. */
export function Cell({ col, field, row, locale, all }: { col: Column; field: Field; row: Row; locale: string; all: Collection[] }) {
  const value = row[field.name]
  if (value === null || value === undefined || value === '') return <span className="text-muted-foreground">—</span>
  switch (col.display) {
    case 'badge': {
      const text = typeof value === 'object' ? JSON.stringify(value) : choiceLabel(field, value, locale)
      return <span className="inline-flex items-center gap-1.5 rounded-full bg-muted px-2 py-0.5 text-xs font-medium">
        <span className="size-1.5 rounded-full" style={{ background: `var(--chart-${(hash(String(value)) % 5) + 1})` }} />{text}
      </span>
    }
    case 'image':
      return <Thumb value={value} />
    case 'relative':
      return <span className="text-muted-foreground" title={String(value)}>{relative(String(value), locale)}</span>
    default:
      return <DisplayValue field={field} value={value} locale={locale} all={all} />
  }
}

type Quick = { field: Field; value: unknown; set: (v: unknown) => void }

function QuickFilter({ field, value, set, locale }: Quick & { locale: string }) {
  const { t } = useTranslation()
  const label = fieldLabel(field, locale)
  const choices = field.rules?.choices ?? []
  if (field.relation?.kind === 'm2o') {
    return <div className="w-52"><M2OPicker compact field={field} collection={field.relation.collection} value={(value as Row) ?? null} onChange={(v) => set(v ?? undefined)} /></div>
  }
  if (choices.length || field.type === 'boolean') {
    const options = field.type === 'boolean' ? [[true, t('app_panel.yes')], [false, t('app_panel.no')]] : choices.map((c) => [c, choiceLabel(field, c, locale)])
    return (
      <Select aria-label={label} className="h-9 w-44" value={value === undefined ? '' : JSON.stringify(value)} onChange={(e) => set(e.target.value === '' ? undefined : JSON.parse(e.target.value))}>
        <option value="">{label}: {t('app_panel.any')}</option>
        {options.map(([v, l]) => <option key={JSON.stringify(v)} value={JSON.stringify(v)}>{String(l)}</option>)}
      </Select>
    )
  }
  if (field.type === 'date' || field.type === 'date_time') {
    const range = (value ?? {}) as { from?: string; to?: string }
    const put = (k: 'from' | 'to', v: string) => {
      const next = { ...range, [k]: v || undefined }
      set(next.from || next.to ? next : undefined)
    }
    return (
      <span className="inline-flex items-center gap-1 rounded-md border bg-card px-2 text-xs text-muted-foreground">
        {label}
        <input type="date" aria-label={`${label} ${t('app_panel.from')}`} className="h-8 bg-transparent text-foreground" value={range.from ?? ''} onChange={(e) => put('from', e.target.value)} />
        –
        <input type="date" aria-label={`${label} ${t('app_panel.to')}`} className="h-8 bg-transparent text-foreground" value={range.to ?? ''} onChange={(e) => put('to', e.target.value)} />
      </span>
    )
  }
  return <Input aria-label={label} placeholder={label} className="h-9 w-40" value={(value as string) ?? ''} onChange={(e) => set(e.target.value || undefined)} />
}

/** One quick filter value as a filter condition. */
function condition(field: Field, value: unknown): Record<string, unknown> | null {
  if (value === undefined || value === null || value === '') return null
  if (field.relation?.kind === 'm2o') return { [field.name]: { _eq: (value as Row).id } }
  if (field.type === 'date' || field.type === 'date_time') {
    const r = value as { from?: string; to?: string }
    const out: Record<string, unknown> = {}
    if (r.from) out._gte = r.from
    if (r.to) out._lte = field.type === 'date_time' ? `${r.to}T23:59:59` : r.to
    return { [field.name]: out }
  }
  if (typeof value === 'string' && !(field.rules?.choices ?? []).length) return { [field.name]: { _contains: value } }
  return { [field.name]: { _eq: value } }
}

export function ResourceList({ resource: r, all, state, onState, onOpen, onCreate, embedded }: {
  resource: Resource
  all: Collection[]
  state: ListState
  onState: (s: ListState) => void
  onOpen: (id: number) => void
  onCreate: () => void
  /** Inside the builder: no page heading. */
  embedded?: boolean
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const c = all.find((x) => x.name === r.collection)
  const [selected, setSelected] = useState<number[]>([])
  const [searchText, setSearchText] = useState(state.q ?? '')
  const list = r.list ?? {}
  const actions = r.actions ?? { create: true, update: true, delete: true }
  const perPage = list.per_page ?? 25
  const page = state.page ?? 0
  const sort = state.sort ?? list.sort ?? (c?.meta?.sort_field || (readsSystem(c, 'id') ? '-id' : undefined))
  const tabs = list.tabs ?? []
  const tab = tabs.find((x) => x.key === state.tab)
  const columns = c ? columnsOf(r, c) : []
  const quick = (list.filters ?? []).map((n) => fieldOf(c, n)).filter((f): f is Field => !!f)

  const filter = useMemo(() => {
    const parts: unknown[] = []
    if (list.filter) parts.push(list.filter)
    if (tab?.filter) parts.push(tab.filter)
    for (const f of quick) {
      const cond = condition(f, state.f?.[f.name])
      if (cond) parts.push(cond)
    }
    const q = state.q?.trim()
    if (q && list.search?.length) parts.push({ _or: list.search.map((n) => ({ [n]: { _contains: q } })) })
    return parts.length ? { _and: parts } : null
  }, [list.filter, list.search, tab, quick, state.f, state.q])

  const fields = c ? widgetFields(c, all, columns.map((x) => x.field)) : 'id'
  const items = useQuery({
    queryKey: ['items', r.collection, 'panel', fields, sort, page, perPage, JSON.stringify(filter), list.search?.length ? '' : state.q, locale],
    queryFn: () =>
      api.get<ListResponse<Row>>(`/admin/items/${r.collection}`, {
        fields,
        sort,
        limit: perPage,
        offset: page * perPage,
        filter: filter ? JSON.stringify(filter) : undefined,
        search: list.search?.length ? undefined : state.q,
        locale,
      }),
    enabled: !!c,
    placeholderData: keepPreviousData,
  })

  const remove = useMutation({
    mutationFn: async (ids: number[]) => {
      for (const id of ids) await api.delete(`/admin/items/${r.collection}/${id}`)
    },
    onSettled: async () => {
      setSelected([])
      await qc.invalidateQueries({ queryKey: ['items', r.collection] })
    },
  })

  if (!c) return <Skeleton className="h-96" />
  const rows = items.data?.data ?? []
  const total = Number(items.data?.meta.total ?? 0)
  const pages = Math.max(1, Math.ceil(total / perPage))
  const Icon = iconFor(r.icon ?? c.icon)
  const title = pick(r.label, locale, collectionLabel(c, locale))
  const set = (patch: ListState) => onState({ ...state, page: 0, ...patch })
  const toggleSort = (name: string) => {
    const current = (sort ?? '').replace(/^-/, '')
    set({ sort: current === name && !sort?.startsWith('-') ? `-${name}` : name })
  }
  const allChecked = rows.length > 0 && rows.every((x) => selected.includes(x.id))
  const searchable = (list.search?.length ?? 0) > 0 || c.fields.some((f) => (f.type === 'string' || f.type === 'text') && !f.relation)
  const anyQuick = quick.some((f) => state.f?.[f.name] !== undefined)

  return (
    <div>
      {!embedded && (
        <div className="mb-5 flex flex-wrap items-end justify-between gap-4">
          <div className="flex items-center gap-3">
            {Icon && <span className="grid size-10 place-items-center rounded-xl bg-accent text-accent-foreground"><Icon className="size-5" /></span>}
            <div>
              <h1 className="text-xl font-semibold tracking-tight">{title}</h1>
              <p className="text-sm text-muted-foreground tabular-nums">{t('app_panel.count', { count: total })}</p>
            </div>
          </div>
          {actions.create && <Button onClick={onCreate}><Plus />{t('app_panel.new_item', { name: pick(r.singular, locale, title) })}</Button>}
        </div>
      )}

      {tabs.length > 0 && (
        <div role="tablist" className="mb-4 flex gap-1 overflow-x-auto border-b">
          {[{ key: '', label: t('app_panel.all') }, ...tabs.map((x) => ({ key: x.key, label: pick(x.label, locale, x.key) }))].map((x) => (
            <button
              key={x.key}
              role="tab"
              type="button"
              aria-selected={(state.tab ?? '') === x.key}
              onClick={() => set({ tab: x.key || undefined })}
              className={cn('-mb-px shrink-0 cursor-pointer border-b-2 px-3 py-2 text-sm', (state.tab ?? '') === x.key ? 'border-primary font-medium' : 'border-transparent text-muted-foreground hover:text-foreground')}
            >
              {x.label}
            </button>
          ))}
        </div>
      )}

      <Card className="overflow-hidden">
        <div className="flex flex-wrap items-center gap-2 border-b p-3">
          {searchable && (
            <form className="relative w-full max-w-xs" onSubmit={(e) => { e.preventDefault(); set({ q: searchText || undefined }) }}>
              <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
              <Input className="ps-9" placeholder={t('app_panel.search')} value={searchText} onChange={(e) => setSearchText(e.target.value)} onBlur={() => set({ q: searchText || undefined })} />
            </form>
          )}
          {quick.map((f) => (
            <QuickFilter key={f.name} field={f} locale={locale} value={state.f?.[f.name]} set={(v) => set({ f: { ...state.f, [f.name]: v } })} />
          ))}
          {anyQuick && <Button variant="ghost" size="sm" onClick={() => set({ f: undefined })}><X />{t('app_panel.clear_filters')}</Button>}
          <div className="ms-auto flex items-center gap-2">
            {selected.length > 0 && actions.delete && (
              <Button variant="danger" size="sm" disabled={remove.isPending} onClick={() => void ask(t('app_panel.delete_many', { count: selected.length }), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate(selected))}>
                <Trash2 />{t('app_panel.delete_selected', { count: selected.length })}
              </Button>
            )}
          </div>
        </div>
        {(items.error || remove.error) && <div className="p-3"><ErrorNote>{(items.error ?? remove.error) instanceof ApiError ? (items.error ?? remove.error)!.message : String(items.error ?? remove.error)}</ErrorNote></div>}
        {items.isLoading ? (
          <div className="space-y-2 p-4">{Array.from({ length: 6 }, (_, i) => <Skeleton key={i} className="h-9" />)}</div>
        ) : rows.length === 0 ? (
          <div className="p-6">
            <EmptyState icon={Inbox} title={t('app_panel.empty')} hint={t('app_panel.empty_hint')}
              action={actions.create && !embedded ? <Button onClick={onCreate}><Plus />{t('app_panel.new_item', { name: pick(r.singular, locale, title) })}</Button> : undefined} />
          </div>
        ) : (
          <div className={cn('overflow-x-auto', items.isFetching && 'opacity-70')}>
            <table className="w-full text-sm">
              <thead>
                <tr className="border-b bg-muted/40 text-xs text-muted-foreground">
                  {actions.delete && (
                    <th className="w-10 px-3 py-2.5">
                      <input type="checkbox" aria-label={t('app_panel.select_all')} checked={allChecked} onChange={() => setSelected(allChecked ? [] : rows.map((x) => x.id))} />
                    </th>
                  )}
                  {columns.map((col) => {
                    const f = fieldOf(c, col.field)!
                    const sortable = !f.relation && f.type !== 'json' && f.type !== 'alias'
                    const active = (sort ?? '').replace(/^-/, '') === f.name
                    const Arrow = sort?.startsWith('-') ? ArrowDown : ArrowUp
                    return (
                      <th key={col.field} className="px-3 py-2.5 text-start font-medium whitespace-nowrap">
                        {sortable ? (
                          <button type="button" onClick={() => toggleSort(f.name)} className={cn('inline-flex cursor-pointer items-center gap-1 hover:text-foreground', active && 'text-foreground')}>
                            {pick(col.label, locale, f.name === 'id' ? '#' : fieldLabel(f, locale))}
                            {active && <Arrow className="size-3.5" />}
                          </button>
                        ) : pick(col.label, locale, fieldLabel(f, locale))}
                      </th>
                    )
                  })}
                </tr>
              </thead>
              <tbody>
                {rows.map((row, i) => (
                  <tr key={row.id ?? i} className={cn('border-b last:border-0', row.id != null && 'cursor-pointer hover:bg-muted/40', selected.includes(row.id) && 'bg-accent/40')} onClick={() => row.id != null && onOpen(row.id)}>
                    {actions.delete && (
                      <td className="px-3 py-2.5" onClick={(e) => e.stopPropagation()}>
                        <input type="checkbox" aria-label={`#${row.id}`} checked={selected.includes(row.id)} onChange={() => setSelected(selected.includes(row.id) ? selected.filter((x) => x !== row.id) : [...selected, row.id])} />
                      </td>
                    )}
                    {columns.map((col) => (
                      <td key={col.field} className="max-w-72 truncate px-3 py-2.5">
                        <Cell col={col} field={fieldOf(c, col.field)!} row={row} locale={locale} all={all} />
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {total > perPage && (
          <div className="flex items-center justify-between border-t px-4 py-2.5 text-xs text-muted-foreground">
            <span className="tabular-nums">{t('app_panel.page_of', { page: page + 1, pages })}</span>
            <div className="flex gap-1">
              <Button variant="outline" size="icon" aria-label={t('app_panel.previous')} disabled={page === 0} onClick={() => onState({ ...state, page: page - 1 })}><ChevronRight className="ltr:rotate-180" /></Button>
              <Button variant="outline" size="icon" aria-label={t('app_panel.next')} disabled={page + 1 >= pages} onClick={() => onState({ ...state, page: page + 1 })}><ChevronLeft className="ltr:rotate-180" /></Button>
            </div>
          </div>
        )}
      </Card>
    </div>
  )
}

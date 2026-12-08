// Relation editors: a searchable combobox (many-to-one), chips with the same
// combobox (many-to-many), and radio or checkbox lists for small collections.
// Items are named by `lib/display.ts`: the field's display options, then the
// related collection's presentation, in the reader's content language.
import { useQuery } from '@tanstack/react-query'
import { Check, ChevronsUpDown, Search, X } from 'lucide-react'
import { type KeyboardEvent, useEffect, useId, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Input } from '@/components/ui/input'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'
import { type ItemLabel, oneLine, useItemLabel } from '@/lib/display'
import { useCollection } from '@/lib/schema'
import type { Field, ListResponse, Row } from '@/lib/types'
import { useContentLocale } from '@/lib/server-info'

type Item = Record<string, unknown> & { id: number }

/** Items in the radio and checkbox lists: enough for a short list, searchable beyond. */
const LIST_LIMIT = 50

function useItems(collection: string, q: string, limit: number) {
  const contentLocale = useContentLocale()
  return useQuery({
    queryKey: ['picker', collection, q, contentLocale, limit],
    queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${collection}`, { search: q, limit, locale: contentLocale }),
  })
}

/** The label of one item: the main line and, below it, its other fields. */
function Label({ label, className }: { label: ItemLabel; className?: string }) {
  return (
    <span className={cn('min-w-0 flex-1', className)}>
      <span dir="auto" className="block truncate">{label.title}</span>
      {label.detail.length > 0 && <span dir="auto" className="block truncate text-xs text-muted-foreground">{label.detail.join(' · ')}</span>}
    </span>
  )
}

/** Searchable list of items from `collection`, shown in a popover; arrows, Enter and Escape work. */
function Options({ field, collection, selected, onPick, onClose }: {
  field: Field
  collection: string
  selected: number[]
  onPick: (row: Item) => void
  onClose: () => void
}) {
  const { t } = useTranslation()
  const [q, setQ] = useState('')
  const [active, setActive] = useState(0)
  const { data: target } = useCollection(collection)
  const name = useItemLabel()
  const { data, isFetching } = useItems(collection, q, 20)
  const rows = (data?.data ?? []) as Item[]
  const listId = useId()
  const listRef = useRef<HTMLUListElement>(null)
  useEffect(() => setActive(0), [q])
  useEffect(() => {
    listRef.current?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [active])
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'ArrowDown') setActive((i) => Math.min(i + 1, rows.length - 1))
    else if (e.key === 'ArrowUp') setActive((i) => Math.max(i - 1, 0))
    else if (e.key === 'Enter' && rows[active]) onPick(rows[active])
    else if (e.key === 'Escape') onClose()
    else return
    e.preventDefault()
  }
  return (
    <div className="absolute inset-x-0 top-full z-20 mt-1 overflow-hidden rounded-lg border bg-card shadow-lg">
      <div className="relative border-b">
        <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input autoFocus role="combobox" aria-expanded aria-controls={listId} aria-activedescendant={rows[active] ? `${listId}-${rows[active].id}` : undefined}
          className="rounded-none border-0 ps-9 shadow-none" placeholder={t('content.search')} value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={onKey} />
      </div>
      <ul ref={listRef} id={listId} role="listbox" aria-multiselectable={selected.length > 1 || undefined} className={cn('max-h-72 overflow-y-auto py-1', isFetching && 'opacity-60')}>
        {rows.map((row, i) => (
          <li key={row.id} id={`${listId}-${row.id}`} role="option" aria-selected={selected.includes(row.id)} data-index={i}
            onMouseEnter={() => setActive(i)} onMouseDown={(e) => e.preventDefault()} onClick={() => onPick(row)}
            className={cn('flex cursor-pointer items-center gap-2 px-3 py-2 text-start text-sm', i === active && 'bg-muted')}>
            <Check className={cn('size-4 shrink-0 text-primary', !selected.includes(row.id) && 'invisible')} />
            <Label label={name(target, row, field)} />
            {name(target, row, field).title !== `#${row.id}` && <span className="text-xs text-muted-foreground tabular-nums">#{row.id}</span>}
          </li>
        ))}
        {data && !rows.length && <li className="px-3 py-6 text-center text-sm text-muted-foreground">{t('relations.no_matches')}</li>}
      </ul>
    </div>
  )
}

function useOutside(onOutside: () => void) {
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const h = (e: MouseEvent) => ref.current && !ref.current.contains(e.target as Node) && onOutside()
    document.addEventListener('mousedown', h)
    return () => document.removeEventListener('mousedown', h)
  }, [onOutside])
  return ref
}

/** Radio or checkbox list of a collection's items, searchable when long. */
function ChoiceList({ field, collection, chosen, multiple, onToggle, onClear, disabled }: {
  field: Field
  collection: string
  /** The selected rows: always listed, even beyond the first page. */
  chosen: Item[]
  multiple: boolean
  onToggle: (row: Item) => void
  /** Clears the choice (a single choice that may be empty). */
  onClear?: () => void
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const [q, setQ] = useState('')
  const { data: target } = useCollection(collection)
  const name = useItemLabel()
  const { data, isFetching } = useItems(collection, q, LIST_LIMIT)
  const fetched = (data?.data ?? []) as Item[]
  const selected = chosen.map((r) => r.id)
  // Selected rows the first page does not hold come first (not while searching).
  const rows = q ? fetched : [...chosen.filter((r) => !fetched.some((x) => x.id === r.id)), ...fetched]
  const group = useId()
  const long = (data?.meta.total ?? 0) > 8 || q !== ''
  return (
    <div className="rounded-md border border-input bg-card shadow-xs">
      {long && (
        <div className="relative border-b">
          <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input className="rounded-none border-0 ps-9 shadow-none" placeholder={t('content.search')} value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
      )}
      <div role={multiple ? 'group' : 'radiogroup'} className={cn('grid max-h-64 gap-0.5 overflow-y-auto p-1.5 sm:grid-cols-2', isFetching && 'opacity-60')}>
        {rows.map((row) => (
          <label key={row.id} className={cn('flex cursor-pointer items-center gap-2.5 rounded-md px-2 py-1.5 text-sm hover:bg-muted', selected.includes(row.id) && 'bg-primary/5', disabled && 'cursor-default opacity-60')}>
            <input type={multiple ? 'checkbox' : 'radio'} name={group} className="size-4 accent-[var(--color-primary)]" disabled={disabled}
              checked={selected.includes(row.id)} onChange={() => onToggle(row)} />
            <Label label={name(target, row, field)} />
          </label>
        ))}
        {data && !rows.length && <p className="col-span-full px-3 py-4 text-center text-sm text-muted-foreground">{q ? t('relations.no_matches') : t('content.no_related')}</p>}
      </div>
      {(onClear && selected.length > 0 && !disabled) || (data && (data.meta.total ?? 0) > fetched.length) ? (
        <div className="flex items-center justify-between gap-2 border-t px-3 py-1.5 text-[11px] text-muted-foreground">
          <span>{data && (data.meta.total ?? 0) > fetched.length && t('relations.more', { shown: fetched.length, total: data.meta.total })}</span>
          {onClear && selected.length > 0 && !disabled && (
            <button type="button" onClick={onClear} className="cursor-pointer hover:text-foreground">{t('relations.clear_all')}</button>
          )}
        </div>
      ) : null}
    </div>
  )
}

/** Many-to-one: pick a single related item. Value is the related row (or null). */
export function M2OPicker({ field, collection, value, onChange, disabled, compact }: {
  field: Field
  collection: string
  value: Item | null
  onChange: (v: Item | null) => void
  disabled?: boolean
  /** Always the dropdown (filters), whatever control the field asks for. */
  compact?: boolean
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const ref = useOutside(() => setOpen(false))
  const { data: target } = useCollection(collection)
  const name = useItemLabel()
  if (!compact && field.meta?.options && (field.meta.options as Record<string, unknown>).control === 'radio') {
    return (
      <ChoiceList field={field} collection={collection} chosen={value ? [value] : []} multiple={false} disabled={disabled}
        onToggle={onChange} onClear={field.nullable ? () => onChange(null) : undefined} />
    )
  }
  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        disabled={disabled}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        onKeyDown={(e) => {
          if (e.key === 'ArrowDown' && !open) {
            e.preventDefault()
            setOpen(true)
          }
        }}
        className="flex min-h-9 w-full cursor-pointer items-center gap-2 rounded-md border border-input bg-card px-3 py-1 text-start text-sm shadow-xs disabled:opacity-50"
      >
        {value ? <Label label={name(target, value, field)} /> : <span className="flex-1 truncate text-muted-foreground">{t('content.select')}</span>}
        {value && !disabled && (
          <span role="button" tabIndex={0} aria-label={t('content.clear')} onClick={(e) => { e.stopPropagation(); onChange(null) }}
            onKeyDown={(e) => { if (e.key === 'Enter') { e.stopPropagation(); onChange(null) } }} className="rounded p-0.5 hover:bg-muted">
            <X className="size-3.5" />
          </span>
        )}
        <ChevronsUpDown className="size-4 shrink-0 text-muted-foreground" />
      </button>
      {open && (
        <Options
          field={field}
          collection={collection}
          selected={value ? [value.id] : []}
          onClose={() => setOpen(false)}
          onPick={(row) => {
            onChange(row)
            setOpen(false)
          }}
        />
      )}
    </div>
  )
}

/** Many-to-many: pick several related items, shown as removable chips or as a checkbox list. */
export function M2MPicker({ field, collection, value, onChange, disabled }: {
  field: Field
  collection: string
  value: Item[]
  onChange: (v: Item[]) => void
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const ref = useOutside(() => setOpen(false))
  const { data: target } = useCollection(collection)
  const name = useItemLabel()
  const ids = value.map((v) => v.id)
  const toggle = (row: Item) => onChange(ids.includes(row.id) ? value.filter((x) => x.id !== row.id) : [...value, row])
  if (field.meta?.options && (field.meta.options as Record<string, unknown>).control === 'checkboxes') {
    return <ChoiceList field={field} collection={collection} chosen={value} multiple onToggle={toggle} disabled={disabled} />
  }
  return (
    <div ref={ref} className="relative">
      <div className="flex min-h-9 flex-wrap items-center gap-1.5 rounded-md border border-input bg-card p-1.5 shadow-xs">
        {value.map((v) => {
          const l = name(target, v, field)
          return (
            <span key={v.id} title={oneLine(l)} className="inline-flex max-w-full items-center gap-1 rounded-md bg-accent px-2 py-0.5 text-xs font-medium text-accent-foreground">
              <span dir="auto" className="truncate">{l.title}</span>
              {l.detail[0] && <span dir="auto" className="truncate font-normal opacity-70">· {l.detail[0]}</span>}
              {!disabled && (
                <button type="button" aria-label={`${t('content.clear')} ${l.title}`} className="cursor-pointer" onClick={() => onChange(value.filter((x) => x.id !== v.id))}>
                  <X className="size-3" />
                </button>
              )}
            </span>
          )
        })}
        {!disabled && (
          <button type="button" aria-haspopup="listbox" aria-expanded={open} onClick={() => setOpen(!open)} className="cursor-pointer px-1.5 text-xs text-muted-foreground hover:text-foreground">
            + {t('content.select')}
          </button>
        )}
        {value.length > 1 && !disabled && (
          <button type="button" onClick={() => onChange([])} className="ms-auto cursor-pointer px-1.5 text-[11px] text-muted-foreground hover:text-danger">{t('relations.clear_all')}</button>
        )}
      </div>
      {open && <Options field={field} collection={collection} selected={ids} onPick={toggle} onClose={() => setOpen(false)} />}
    </div>
  )
}

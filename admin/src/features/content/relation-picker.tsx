import { useQuery } from '@tanstack/react-query'
import { Check, ChevronsUpDown, Search, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Input } from '@/components/ui/input'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'
import { displayRow, useCollection } from '@/lib/schema'
import type { ListResponse, Row } from '@/lib/types'
import { useContentLocale } from '@/lib/server-info'

type Item = Record<string, unknown> & { id: number }

/** Searchable list of items from `collection`, shown in a popover. */
function Options({ collection, selected, onPick }: { collection: string; selected: number[]; onPick: (row: Item) => void }) {
  const { t } = useTranslation()
  const contentLocale = useContentLocale()
  const [q, setQ] = useState('')
  const { data: target } = useCollection(collection)
  const { data, isFetching } = useQuery({
    queryKey: ['picker', collection, q, contentLocale],
    queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${collection}`, { search: q, limit: 20, locale: contentLocale }),
  })
  return (
    <div className="absolute inset-x-0 top-full z-20 mt-1 overflow-hidden rounded-lg border bg-card shadow-lg">
      <div className="relative border-b">
        <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input autoFocus className="rounded-none border-0 ps-9 shadow-none" placeholder={t('content.search')} value={q} onChange={(e) => setQ(e.target.value)} />
      </div>
      <ul className={cn('max-h-64 overflow-y-auto py-1', isFetching && 'opacity-60')}>
        {(data?.data ?? []).map((row) => (
          <li key={row.id}>
            <button
              type="button"
              onClick={() => onPick(row)}
              className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-start text-sm hover:bg-muted"
            >
              <Check className={cn('size-4 text-primary', !selected.includes(row.id) && 'invisible')} />
              <span className="flex-1 truncate">{displayRow(target, row)}</span>
              <span className="text-xs text-muted-foreground">#{row.id}</span>
            </button>
          </li>
        ))}
        {data && !data.data.length && <li className="px-3 py-6 text-center text-sm text-muted-foreground">—</li>}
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

/** Many-to-one: pick a single related item. Value is the related row (or null). */
export function M2OPicker({ collection, value, onChange, disabled }: {
  collection: string
  value: Item | null
  onChange: (v: Item | null) => void
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const ref = useOutside(() => setOpen(false))
  const { data: target } = useCollection(collection)
  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        disabled={disabled}
        onClick={() => setOpen(!open)}
        className="flex h-9 w-full cursor-pointer items-center gap-2 rounded-md border border-input bg-card px-3 text-start text-sm shadow-xs disabled:opacity-50"
      >
        <span className={cn('flex-1 truncate', !value && 'text-muted-foreground')}>{value ? displayRow(target, value) : t('content.select')}</span>
        {value && !disabled && (
          <span role="button" tabIndex={0} aria-label={t('content.clear')} onClick={(e) => { e.stopPropagation(); onChange(null) }} className="rounded p-0.5 hover:bg-muted">
            <X className="size-3.5" />
          </span>
        )}
        <ChevronsUpDown className="size-4 text-muted-foreground" />
      </button>
      {open && (
        <Options
          collection={collection}
          selected={value ? [value.id] : []}
          onPick={(row) => {
            onChange(row)
            setOpen(false)
          }}
        />
      )}
    </div>
  )
}

/** Many-to-many: pick several related items, shown as removable chips. */
export function M2MPicker({ collection, value, onChange, disabled }: {
  collection: string
  value: Item[]
  onChange: (v: Item[]) => void
  disabled?: boolean
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const ref = useOutside(() => setOpen(false))
  const { data: target } = useCollection(collection)
  const ids = value.map((v) => v.id)
  return (
    <div ref={ref} className="relative">
      <div className="flex min-h-9 flex-wrap items-center gap-1.5 rounded-md border border-input bg-card p-1.5 shadow-xs">
        {value.map((v) => (
          <span key={v.id} className="inline-flex items-center gap-1 rounded-md bg-accent px-2 py-0.5 text-xs font-medium text-accent-foreground">
            {displayRow(target, v)}
            {!disabled && (
              <button type="button" aria-label={t('content.clear')} className="cursor-pointer" onClick={() => onChange(value.filter((x) => x.id !== v.id))}>
                <X className="size-3" />
              </button>
            )}
          </span>
        ))}
        {!disabled && (
          <button type="button" onClick={() => setOpen(!open)} className="cursor-pointer px-1.5 text-xs text-muted-foreground hover:text-foreground">
            + {t('content.select')}
          </button>
        )}
      </div>
      {open && (
        <Options
          collection={collection}
          selected={ids}
          onPick={(row) => onChange(ids.includes(row.id) ? value.filter((x) => x.id !== row.id) : [...value, row])}
        />
      )}
    </div>
  )
}

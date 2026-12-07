// Layouts that page through the items: the table and the cards.
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { GripVertical, ImageOff } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { FileThumb } from '@/features/files/file-thumb'
import { useFile } from '@/features/files/use-files'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { displayRow, fieldLabel } from '@/lib/schema'
import type { Collection, Field, ListResponse, Row } from '@/lib/types'

import { filterParam, type FilterJson } from '../bookmarks/bookmarks'
import { DisplayValue } from '../interfaces/displays'
import { BulkBar, InlineCell, inlineEditable } from './bulk'
import { fieldOf, shownFields } from './layout'

export interface ViewProps {
  collection: Collection
  all: Collection[]
  locale: string
  /** The locale the items are read in (a content language). */
  contentLocale: string
  search: string
  sort: string
  /** The reader's filter (from the filter sheet or a saved view). */
  filter: FilterJson | null
  onSort: (field: string) => void
  /** Shown when there is nothing to list. */
  empty: React.ReactNode
}

const PAGE = 25

/** A failed list request, said plainly instead of looking empty. */
export function QueryError({ error }: { error: unknown }) {
  if (!error) return null
  return <div className="p-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>
}

/** `fields` for a list request: related rows are expanded so they read well. */
export function fieldsParam(c: Collection, names: (string | undefined)[]): string {
  const out = new Set(['id'])
  for (const n of names) {
    const f = n ? fieldOf(c, n) : undefined
    if (f) out.add(f.relation ? `${f.name}.*` : f.name)
  }
  return [...out].join(',')
}

function usePage(c: Collection, fields: string, search: string, sort: string, filter: FilterJson | null, locale: string, limit: number) {
  const [page, setPage] = useState(0)
  const where = filterParam(filter)
  const [prev, setPrev] = useState({ search, sort, where })
  // A new search, sort or filter starts from the first page.
  if (prev.search !== search || prev.sort !== sort || prev.where !== where) {
    setPrev({ search, sort, where })
    setPage(0)
  }
  const q = useQuery({
    queryKey: ['items', c.name, 'page', search, page, locale, fields, sort, limit, where],
    queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${c.name}`, { search, limit, offset: page * limit, sort, locale, fields, filter: where }),
    placeholderData: keepPreviousData,
  })
  return { q, page, setPage, total: q.data?.meta.total ?? 0 }
}

function Pager({ page, setPage, total, limit }: { page: number; setPage: (p: number) => void; total: number; limit: number }) {
  const { t } = useTranslation()
  return (
    <div className="flex items-center justify-end gap-2 border-t p-3">
      <span className="me-auto text-sm text-muted-foreground">{t('items.total', { count: total })}</span>
      <Button variant="outline" size="sm" disabled={page === 0} onClick={() => setPage(page - 1)}>{t('items.prev')}</Button>
      <Button variant="outline" size="sm" disabled={(page + 1) * limit >= total} onClick={() => setPage(page + 1)}>{t('items.next')}</Button>
    </div>
  )
}

export function TableView({ collection: c, all, locale, contentLocale, search, sort, filter, onSort, empty, columns: chosen }: ViewProps & { columns?: string[] }) {
  const navigate = useNavigate()
  const columns: Field[] = useMemo(() => {
    const picked = (chosen ?? []).map((n) => fieldOf(c, n)).filter((f): f is Field => !!f)
    return picked.length ? picked : c.fields.filter((f) => !f.meta?.hidden && f.relation?.kind !== 'o2m').slice(0, 6)
  }, [c, chosen])
  const fields = fieldsParam(c, columns.map((f) => f.name))
  const { q, page, setPage, total } = usePage(c, fields, search, sort, filter, contentLocale, PAGE)
  const { t } = useTranslation()
  const qc = useQueryClient()
  // Drag-and-drop order: only while the list is sorted by the sort field.
  const manual = !!c.meta?.sort && sort === c.meta.sort
  const [dragged, setDragged] = useState<number | null>(null)
  const reorder = useMutation({
    mutationFn: (keys: number[]) => api.post(`/admin/items/${c.name}/reorder`, { keys }),
    onSettled: () => qc.invalidateQueries({ queryKey: ['items', c.name] }),
  })
  // Selected rows of this page; a new page, search, sort or filter clears them.
  const [selected, setSelected] = useState<Set<number>>(new Set())
  const anchor = useRef<number | null>(null)
  const where = filterParam(filter)
  useEffect(() => {
    setSelected(new Set())
    anchor.current = null
  }, [page, search, sort, where])
  const pick = (i: number, shift: boolean) => {
    const rows = q.data?.data ?? []
    const id = rows[i].id as number
    const next = new Set(selected)
    const on = !next.has(id)
    // Shift extends the last click's choice over the rows between.
    const [a, b] = shift && anchor.current !== null ? [Math.min(anchor.current, i), Math.max(anchor.current, i)] : [i, i]
    for (const r of rows.slice(a, b + 1)) on ? next.add(r.id as number) : next.delete(r.id as number)
    anchor.current = i
    setSelected(next)
  }
  const move = (from: number, to: number) => {
    const rows = [...(q.data?.data ?? [])]
    if (from === to || to < 0 || to >= rows.length) return
    const [r] = rows.splice(from, 1)
    rows.splice(to, 0, r)
    reorder.mutate(rows.map((x) => x.id as number))
  }

  if (q.error) return <QueryError error={q.error} />
  if (q.isLoading) return <div className="space-y-2 p-4">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-9" />)}</div>
  if (!q.data?.data.length) return <div className="p-6">{empty}</div>
  const sortMark = (n: string) => (sort === n ? ' ↑' : sort === `-${n}` ? ' ↓' : '')
  const pageIds = q.data.data.map((r) => r.id as number)
  const allOn = pageIds.every((id) => selected.has(id))
  return (
    <>
      {reorder.error ? <QueryError error={reorder.error} /> : null}
      {selected.size > 0 && <BulkBar collection={c} keys={pageIds.filter((id) => selected.has(id))} onClear={() => setSelected(new Set())} />}
      <div className="overflow-x-auto">
        <table className="w-full text-sm">
          <thead className="bg-muted/50 text-muted-foreground">
            <tr>
              <th className="w-10 ps-4">
                <input type="checkbox" aria-label={t('bulk.select_page')} className="size-4 cursor-pointer accent-primary align-middle"
                  checked={allOn} ref={(el) => { if (el) el.indeterminate = !allOn && selected.size > 0 }}
                  onChange={() => setSelected(allOn ? new Set() : new Set(pageIds))} />
              </th>
              {manual && <th className="w-8"><span className="sr-only">{t('kinds.drag')}</span></th>}
              <th className="w-16 px-4 py-2.5 text-start font-medium">
                <button type="button" className="cursor-pointer" onClick={() => onSort('id')}>id{sortMark('id')}</button>
              </th>
              {columns.filter((f) => f.name !== 'id').map((f) => (
                <th key={f.name} className="px-4 py-2.5 text-start font-medium">
                  {f.relation || f.type === 'alias' || f.type === 'encrypted' ? fieldLabel(f, locale) : (
                    <button type="button" className="cursor-pointer" onClick={() => onSort(f.name)}>{fieldLabel(f, locale)}{sortMark(f.name)}</button>
                  )}
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y">
            {q.data.data.map((row, i) => (
              <tr key={row.id} className={cn('cursor-pointer hover:bg-muted/40', dragged === i && 'opacity-50', selected.has(row.id as number) && 'bg-primary/5')} onClick={() => navigate(`/content/${c.name}/${row.id}`)}
                draggable={manual && !reorder.isPending}
                onDragStart={manual ? () => setDragged(i) : undefined}
                onDragEnd={manual ? () => setDragged(null) : undefined}
                onDragOver={manual ? (e) => e.preventDefault() : undefined}
                onDrop={manual ? (e) => { e.preventDefault(); if (dragged !== null) move(dragged, i); setDragged(null) } : undefined}>
                <td className="ps-4" onClick={(e) => { e.stopPropagation(); pick(i, e.shiftKey) }}>
                  <input type="checkbox" aria-label={t('bulk.select_row', { id: row.id })} className="size-4 cursor-pointer accent-primary align-middle"
                    checked={selected.has(row.id as number)} readOnly
                    onKeyDown={(e) => { if (e.key === ' ') { e.preventDefault(); pick(i, e.shiftKey) } }} />
                </td>
                {manual && (
                  <td className="ps-2">
                    <button type="button" aria-label={t('kinds.drag')} title={t('kinds.drag_hint')} disabled={reorder.isPending}
                      className="flex cursor-grab items-center rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
                      onClick={(e) => e.stopPropagation()}
                      onKeyDown={(e) => {
                        if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
                          e.preventDefault()
                          move(i, e.key === 'ArrowUp' ? i - 1 : i + 1)
                        }
                      }}>
                      <GripVertical className="size-4" />
                    </button>
                  </td>
                )}
                <td className="px-4 py-2.5 text-muted-foreground tabular-nums">{row.id}</td>
                {columns.filter((f) => f.name !== 'id').map((f) => (
                  <td key={f.name} className="max-w-64 truncate px-4 py-2.5">
                    {inlineEditable(f) ? (
                      <InlineCell collection={c} field={f} row={row}><DisplayValue field={f} value={row[f.name]} locale={locale} all={all} /></InlineCell>
                    ) : <DisplayValue field={f} value={row[f.name]} locale={locale} all={all} />}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <Pager page={page} setPage={setPage} total={total} limit={PAGE} />
    </>
  )
}

/** An expanded file row (or a bare id), shown as a picture. */
function Cover({ value }: { value: unknown }) {
  const id = value && typeof value === 'object' ? (value as Row).id : value
  const file = useFile(typeof id === 'number' ? id : null)
  if (file.data) return <FileThumb file={file.data} size={480} />
  return <div className="grid size-full place-items-center bg-muted text-muted-foreground/50"><ImageOff className="size-6" /></div>
}

export function CardsView({ collection: c, all, locale, contentLocale, search, sort, filter, empty, title, subtitle, image }: ViewProps & { title?: string; subtitle?: string; image?: string }) {
  const navigate = useNavigate()
  const titleField = fieldOf(c, title)
  const subField = fieldOf(c, subtitle)
  // Without a chosen title the display template (or a name-like field) is used.
  const fields = titleField ? fieldsParam(c, [title, subtitle, image]) : fieldsParam(c, [subtitle, image, ...shownFields(c).filter((f) => !f.relation).map((f) => f.name)])
  const { q, page, setPage, total } = usePage(c, fields, search, sort, filter, contentLocale, 24)

  if (q.error) return <QueryError error={q.error} />
  if (q.isLoading) return <div className="grid gap-4 p-4 sm:grid-cols-2 lg:grid-cols-4">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-48" />)}</div>
  if (!q.data?.data.length) return <div className="p-6">{empty}</div>
  return (
    <>
      <ul className="grid gap-4 p-4 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
        {q.data.data.map((row) => (
          <li key={row.id}>
            <button
              type="button"
              onClick={() => navigate(`/content/${c.name}/${row.id}`)}
              className="group block w-full cursor-pointer overflow-hidden rounded-lg border bg-card text-start transition-colors hover:border-primary/50 focus-visible:outline-2 focus-visible:outline-primary"
            >
              {image && <div className="aspect-[4/3] overflow-hidden border-b"><Cover value={row[image]} /></div>}
              <div className="space-y-1 p-3">
                <p className="truncate text-sm font-medium" dir="auto">
                  {titleField ? <DisplayValue field={titleField} value={row[titleField.name]} locale={locale} all={all} /> : displayRow(c, row)}
                </p>
                {subField && (
                  <p className="truncate text-xs text-muted-foreground"><DisplayValue field={subField} value={row[subField.name]} locale={locale} all={all} /></p>
                )}
              </div>
            </button>
          </li>
        ))}
      </ul>
      <Pager page={page} setPage={setPage} total={total} limit={24} />
    </>
  )
}

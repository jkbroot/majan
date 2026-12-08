// Layouts that page through the items: the table and the cards.
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, ChevronDown, EyeOff, GripVertical, ImageOff, Rows3, Rows4 } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { FileThumb } from '@/features/files/file-thumb'
import { useFile } from '@/features/files/use-files'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { viewOf } from '@/lib/display'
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
  /** Sets the sort directly (`name` or `-name`). */
  onSortTo?: (sort: string) => void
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

function Pager({ page, setPage, total, limit, children }: { page: number; setPage: (p: number) => void; total: number; limit: number; children?: React.ReactNode }) {
  const { t } = useTranslation()
  return (
    <div className="flex items-center justify-end gap-2 border-t p-3">
      {children}
      <span className="me-auto text-sm text-muted-foreground">{t('items.total', { count: total })}</span>
      <Button variant="outline" size="sm" disabled={page === 0} onClick={() => setPage(page - 1)}>{t('items.prev')}</Button>
      <Button variant="outline" size="sm" disabled={(page + 1) * limit >= total} onClick={() => setPage(page + 1)}>{t('items.next')}</Button>
    </div>
  )
}

export function TableView({ collection: c, all, locale, contentLocale, search, sort, filter, onSort, onSortTo, empty, columns: chosen, onColumns }: ViewProps & {
  columns?: string[]
  /** Saves a new column order or set (the reader's own layout). */
  onColumns?: (columns: string[]) => void
}) {
  const navigate = useNavigate()
  const columns: Field[] = useMemo(() => {
    const pick = (names: string[] | undefined) => (names ?? []).map((n) => fieldOf(c, n)).filter((f): f is Field => !!f)
    const picked = pick(chosen)
    if (picked.length) return picked
    // The model's default for staff, then the first fields.
    const model = pick(viewOf(c, 'staff')?.columns)
    return model.length ? model : c.fields.filter((f) => !f.meta?.hidden && f.relation?.kind !== 'o2m').slice(0, 6)
  }, [c, chosen])
  const fields = fieldsParam(c, columns.map((f) => f.name))
  const { q, page, setPage, total } = usePage(c, fields, search, sort, filter, contentLocale, PAGE)
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const [widths, setWidth] = useWidths(c.name)
  const [density, setDensity] = useDensity()
  const cell = density === 'compact' ? 'py-1.5' : 'py-2.5'
  const shownCols = columns.filter((f) => f.name !== 'id')
  // Column drag: the dragged column's name, and whether a resize is under way.
  const [draggedCol, setDraggedCol] = useState<string | null>(null)
  const resizing = useRef(false)
  const moveColumn = (from: string, to: string) => {
    if (!onColumns || from === to) return
    const names = shownCols.map((f) => f.name)
    const [n] = names.splice(names.indexOf(from), 1)
    names.splice(names.indexOf(to), 0, n)
    onColumns(names)
  }
  const hideColumn = onColumns && shownCols.length > 1 ? (name: string) => onColumns(shownCols.map((f) => f.name).filter((n) => n !== name)) : undefined
  const rtl = i18n.dir() === 'rtl'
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
              {shownCols.map((f) => {
                const sortable = !(f.relation || f.type === 'alias' || f.type === 'encrypted')
                const width = widths[f.name]
                return (
                  <th key={f.name} style={width ? { width, minWidth: width, maxWidth: width } : undefined}
                    className={cn('group/th relative px-4 py-2.5 text-start font-medium', draggedCol === f.name && 'opacity-50')}
                    draggable={!!onColumns}
                    onDragStart={(e) => {
                      if (resizing.current) return e.preventDefault()
                      e.dataTransfer.effectAllowed = 'move'
                      setDraggedCol(f.name)
                    }}
                    onDragEnd={() => setDraggedCol(null)}
                    onDragOver={(e) => { if (draggedCol) e.preventDefault() }}
                    onDrop={(e) => { e.preventDefault(); if (draggedCol) moveColumn(draggedCol, f.name); setDraggedCol(null) }}>
                    <div className="flex items-center gap-1">
                      {sortable ? (
                        <button type="button" className="min-w-0 cursor-pointer truncate" onClick={() => onSort(f.name)}>{fieldLabel(f, locale)}{sortMark(f.name)}</button>
                      ) : <span className="min-w-0 truncate">{fieldLabel(f, locale)}</span>}
                      <ColumnMenu
                        label={fieldLabel(f, locale)}
                        onSort={sortable && onSortTo ? (desc) => onSortTo(desc ? `-${f.name}` : f.name) : undefined}
                        onHide={hideColumn ? () => hideColumn(f.name) : undefined}
                      />
                    </div>
                    <ResizeHandle
                      label={fieldLabel(f, locale)}
                      rtl={rtl}
                      onStart={(on) => { resizing.current = on }}
                      onResize={(w) => setWidth(f.name, w)}
                      onReset={() => setWidth(f.name, null)}
                    />
                  </th>
                )
              })}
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
                <td className={cn('px-4 text-muted-foreground tabular-nums', cell)}>{row.id}</td>
                {shownCols.map((f) => (
                  <td key={f.name} style={widths[f.name] ? { maxWidth: widths[f.name] } : undefined}
                    className={cn('truncate px-4', cell, !widths[f.name] && 'max-w-64')}>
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
      <Pager page={page} setPage={setPage} total={total} limit={PAGE}>
        <div className="flex rounded-md border p-0.5" role="group" aria-label={t('table.density')}>
          {(['comfortable', 'compact'] as const).map((d) => {
            const Icon = d === 'compact' ? Rows4 : Rows3
            return (
              <button key={d} type="button" aria-pressed={density === d} title={t(`table.${d}`)} aria-label={t(`table.${d}`)}
                onClick={() => setDensity(d)}
                className={cn('grid size-7 place-items-center rounded text-muted-foreground hover:text-foreground [&_svg]:size-4', density === d && 'bg-muted text-foreground')}>
                <Icon />
              </button>
            )
          })}
        </div>
      </Pager>
    </>
  )
}

const MIN_WIDTH = 64
const MAX_WIDTH = 800

/** Column widths of a collection's table, kept in this browser. */
function useWidths(collection: string): [Record<string, number>, (field: string, width: number | null) => void] {
  const key = `majan.widths.${collection}`
  const read = () => {
    try {
      const v = JSON.parse(localStorage.getItem(key) ?? '{}') as unknown
      return v && typeof v === 'object' && !Array.isArray(v) ? v as Record<string, number> : {}
    } catch {
      return {}
    }
  }
  const [widths, setWidths] = useState<Record<string, number>>(read)
  const set = useCallback((field: string, width: number | null) => {
    setWidths((prev) => {
      const next = { ...prev }
      if (width === null) delete next[field]
      else next[field] = Math.round(Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width)))
      localStorage.setItem(key, JSON.stringify(next))
      return next
    })
  }, [key])
  return [widths, set]
}

type Density = 'comfortable' | 'compact'

/** Row height of every table, kept in this browser. */
function useDensity(): [Density, (d: Density) => void] {
  const [density, setDensity] = useState<Density>(() => (localStorage.getItem('majan.density') === 'compact' ? 'compact' : 'comfortable'))
  return [density, (d) => {
    localStorage.setItem('majan.density', d)
    setDensity(d)
  }]
}

/** The edge of a header cell: drag to resize, arrows by keyboard, double-click to reset. */
function ResizeHandle({ label, rtl, onStart, onResize, onReset }: {
  label: string
  rtl: boolean
  onStart: (on: boolean) => void
  onResize: (width: number) => void
  onReset: () => void
}) {
  const { t } = useTranslation()
  const ref = useRef<HTMLSpanElement>(null)
  const width = () => ref.current?.parentElement?.getBoundingClientRect().width ?? 0
  return (
    <span ref={ref} role="separator" aria-orientation="vertical" tabIndex={0} aria-label={t('table.resize', { column: label })}
      className="absolute inset-y-0 end-0 z-10 w-2 cursor-col-resize touch-none after:absolute after:inset-y-2 after:end-0 after:w-px after:bg-border hover:after:w-0.5 hover:after:bg-primary focus-visible:outline-none focus-visible:after:w-0.5 focus-visible:after:bg-primary"
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => { e.stopPropagation(); onReset() }}
      onKeyDown={(e) => {
        const grow = rtl ? 'ArrowLeft' : 'ArrowRight'
        const shrink = rtl ? 'ArrowRight' : 'ArrowLeft'
        if (e.key === grow || e.key === shrink) {
          e.preventDefault()
          onResize(width() + (e.key === grow ? 16 : -16))
        }
      }}
      onPointerDown={(e) => {
        e.preventDefault()
        e.stopPropagation()
        const startX = e.clientX
        const start = width()
        onStart(true)
        const el = e.currentTarget
        el.setPointerCapture(e.pointerId)
        const move = (ev: PointerEvent) => onResize(start + (rtl ? startX - ev.clientX : ev.clientX - startX))
        const up = () => {
          onStart(false)
          el.removeEventListener('pointermove', move)
          el.removeEventListener('pointerup', up)
          el.removeEventListener('pointercancel', up)
        }
        el.addEventListener('pointermove', move)
        el.addEventListener('pointerup', up)
        el.addEventListener('pointercancel', up)
      }} />
  )
}

/** A header cell's menu: sort either way, hide the column. */
function ColumnMenu({ label, onSort, onHide }: { label: string; onSort?: (desc: boolean) => void; onHide?: () => void }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const away = (e: MouseEvent) => { if (!box.current?.contains(e.target as Node)) setOpen(false) }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false) }
    document.addEventListener('mousedown', away)
    document.addEventListener('keydown', esc)
    return () => {
      document.removeEventListener('mousedown', away)
      document.removeEventListener('keydown', esc)
    }
  }, [open])
  if (!onSort && !onHide) return null
  const item = 'flex w-full items-center gap-2 rounded px-2 py-1.5 text-start text-sm font-normal text-foreground hover:bg-muted [&_svg]:size-4 [&_svg]:text-muted-foreground'
  const pick = (fn: () => void) => () => { setOpen(false); fn() }
  return (
    <div ref={box} className="relative shrink-0">
      <button type="button" aria-haspopup="menu" aria-expanded={open} aria-label={t('table.menu', { column: label })}
        onClick={() => setOpen((o) => !o)}
        className={cn('grid size-6 place-items-center rounded text-muted-foreground opacity-0 hover:bg-muted hover:text-foreground focus-visible:opacity-100 group-hover/th:opacity-100 [&_svg]:size-3.5', open && 'opacity-100')}>
        <ChevronDown />
      </button>
      {open && (
        <div role="menu" className="absolute start-0 top-full z-20 mt-1 w-44 rounded-lg border bg-card p-1 shadow-lg">
          {onSort && <button type="button" role="menuitem" className={item} onClick={pick(() => onSort(false))}><ArrowUp />{t('table.sort_asc')}</button>}
          {onSort && <button type="button" role="menuitem" className={item} onClick={pick(() => onSort(true))}><ArrowDown />{t('table.sort_desc')}</button>}
          {onHide && <button type="button" role="menuitem" className={item} onClick={pick(onHide)}><EyeOff />{t('table.hide')}</button>}
        </div>
      )}
    </div>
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

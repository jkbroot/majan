// A board with one column per choice of the group field. Moving a card is an
// ordinary update of that field, so policies, validation and flows apply.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { choiceLabel } from '@/lib/interfaces'
import { displayRow, fieldLabel } from '@/lib/schema'
import type { Collection, Field, ListResponse, Row } from '@/lib/types'

import { type FilterJson, withFilter } from '../bookmarks/bookmarks'
import { DisplayValue } from '../interfaces/displays'
import { fieldOf, shownFields } from './layout'
import { fieldsParam, type ViewProps } from './paged-views'

const STEP = 30
/** The column for items whose value is empty or no longer a choice. */
const OTHER = Symbol('other')
type Lane = unknown | typeof OTHER

function laneFilter(group: string, lane: Lane, choices: unknown[]) {
  if (lane !== OTHER) return { [group]: { _eq: lane } }
  return { _or: [{ [group]: { _null: true } }, { [group]: { _nin: choices } }] }
}

function Column({ c, all, locale, contentLocale, search, sort, view, group, lane, choices, title, fields, limit, onMore, dragging, setDragging, onMove, moving }: {
  c: Collection; all: Collection[]; locale: string; contentLocale: string; search: string; sort: string; view: FilterJson | null; group: Field; lane: Lane; choices: unknown[]
  title?: Field; fields: string; limit: number; onMore: () => void
  dragging: Row | null; setDragging: (r: Row | null) => void; onMove: (row: Row, to: unknown) => void; moving: number | null
}) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const [over, setOver] = useState(false)
  const filter = JSON.stringify(withFilter(laneFilter(group.name, lane, choices), view))
  const q = useQuery({
    queryKey: ['items', c.name, 'lane', group.name, String(lane === OTHER ? '\u0000other' : lane), search, sort, contentLocale, fields, limit, filter],
    queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${c.name}`, { search, sort, locale: contentLocale, fields, limit, filter }),
  })
  const rows = q.data?.data ?? []
  const total = q.data?.meta.total ?? 0
  // The extra column only appears when something is in it.
  if (lane === OTHER && !q.isLoading && !q.error && total === 0) return null
  const label = lane === OTHER ? t('layouts.no_value') : choiceLabel(group, lane, locale)
  const droppable = lane !== OTHER && dragging !== null && dragging[group.name] !== lane

  return (
    <section
      aria-label={label}
      onDragOver={(e) => { if (droppable) { e.preventDefault(); setOver(true) } }}
      onDragLeave={() => setOver(false)}
      onDrop={(e) => { e.preventDefault(); setOver(false); if (dragging && droppable) onMove(dragging, lane) }}
      className={cn('flex w-72 shrink-0 flex-col rounded-lg border bg-muted/30', over && 'border-primary bg-primary/5')}
    >
      <header className="flex items-center gap-2 border-b px-3 py-2">
        <h3 className="truncate text-sm font-medium" dir="auto">{label}</h3>
        <span className="ms-auto rounded-full bg-muted px-2 text-xs text-muted-foreground tabular-nums">{total}</span>
      </header>
      <ul className="flex min-h-24 flex-col gap-2 p-2">
        {q.error && <li><ErrorNote>{q.error instanceof ApiError ? q.error.message : String(q.error)}</ErrorNote></li>}
        {q.isLoading && [0, 1].map((i) => <li key={i}><Skeleton className="h-16" /></li>)}
        {rows.map((row) => (
          <li
            key={row.id}
            draggable={moving === null}
            onDragStart={(e) => { e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', String(row.id)); setDragging(row) }}
            onDragEnd={() => setDragging(null)}
            className={cn('rounded-md border bg-card shadow-xs', moving === row.id && 'opacity-50', dragging?.id === row.id && 'opacity-60')}
          >
            <button type="button" className="block w-full cursor-pointer px-3 pt-2.5 text-start text-sm" dir="auto" onClick={() => navigate(`/content/${c.name}/${row.id}`)}>
              {title ? <DisplayValue field={title} value={row[title.name]} locale={locale} all={all} /> : displayRow(c, row)}
            </button>
            <div className="flex items-center gap-2 px-3 pb-2">
              <span className="text-xs text-muted-foreground tabular-nums">#{row.id}</span>
              {/* Keyboard and touch users move cards with this menu. */}
              <select
                aria-label={t('layouts.move_to')}
                className="ms-auto max-w-32 cursor-pointer rounded bg-transparent text-xs text-muted-foreground hover:text-foreground"
                value=""
                disabled={moving !== null}
                onChange={(e) => { const to = choices[Number(e.target.value)]; if (e.target.value !== '') onMove(row, to) }}
              >
                <option value="">{t('layouts.move_to')}</option>
                {choices.map((ch, i) => ch !== row[group.name] && <option key={String(ch)} value={i}>{choiceLabel(group, ch, locale)}</option>)}
              </select>
            </div>
          </li>
        ))}
      </ul>
      {rows.length < total && (
        <div className="px-2 pb-2"><Button variant="ghost" size="sm" className="w-full" onClick={onMore}>{t('layouts.more', { count: total - rows.length })}</Button></div>
      )}
    </section>
  )
}

export function KanbanView({ collection: c, all, locale, contentLocale, search, sort, filter: view, group: groupName, title: titleName }: ViewProps & { group: string; title?: string }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const group = fieldOf(c, groupName)
  const title = fieldOf(c, titleName)
  const [limits, setLimits] = useState<Record<string, number>>({})
  const [dragging, setDragging] = useState<Row | null>(null)
  const choices = group?.rules?.choices ?? []
  const fields = title
    ? fieldsParam(c, [group?.name, title.name])
    : fieldsParam(c, [group?.name, ...shownFields(c).filter((f) => !f.relation).map((f) => f.name)])

  const move = useMutation({
    mutationFn: ({ row, to }: { row: Row; to: unknown }) => api.patch(`/admin/items/${c.name}/${row.id}`, { [groupName]: to }),
    onSettled: () => qc.invalidateQueries({ queryKey: ['items', c.name] }),
  })
  if (!group) return null
  const lanes: Lane[] = [...choices, OTHER]
  const error = move.error instanceof ApiError ? move.error.message : move.error ? String(move.error) : null

  return (
    <div className="p-3">
      <p className="mb-3 text-xs text-muted-foreground">{t('layouts.grouped_by', { field: fieldLabel(group, locale) })}</p>
      {error && <div className="mb-3"><ErrorNote>{error}</ErrorNote></div>}
      <div className="flex items-start gap-3 overflow-x-auto pb-2">
        {lanes.map((lane) => {
          const k = lane === OTHER ? 'other' : String(lane)
          return (
            <Column
              key={k} c={c} all={all} locale={locale} contentLocale={contentLocale} search={search} sort={sort} view={view} group={group} lane={lane} choices={choices}
              title={title} fields={fields} limit={limits[k] ?? STEP} onMore={() => setLimits({ ...limits, [k]: (limits[k] ?? STEP) + STEP })}
              dragging={dragging} setDragging={setDragging} moving={move.isPending ? move.variables?.row.id ?? null : null}
              onMove={(row, to) => { setDragging(null); move.mutate({ row, to }) }}
            />
          )
        })}
      </div>
    </div>
  )
}

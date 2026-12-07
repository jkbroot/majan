// Saved views of a collection and the flat filter the panel builds.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { api } from '@/lib/api'
import type { Collection, Field, FieldType } from '@/lib/types'

import type { Layout } from '../layouts/layout'

export type FilterJson = Record<string, unknown>

export interface BookmarkView {
  layout?: Layout
  search?: string
  sort?: string[]
  filter?: FilterJson
}

export type BookmarkScope = 'personal' | 'role' | 'everyone'

export interface Bookmark {
  id: number
  collection: string
  name: string
  scope: BookmarkScope
  role: string | null
  view: BookmarkView
  /** The reader may rename, change or delete it. */
  can_manage: boolean
}

/** Every view the reader sees, of every collection they may read. */
export function useBookmarks() {
  return useQuery({
    queryKey: ['bookmarks'],
    queryFn: () => api.get<{ data: Bookmark[] }>('/admin/bookmarks').then((r) => r.data),
    staleTime: 30_000,
  })
}

export function useBookmarkMutations() {
  const qc = useQueryClient()
  const done = () => qc.invalidateQueries({ queryKey: ['bookmarks'] })
  return {
    create: useMutation({
      mutationFn: (b: { collection: string; name: string; scope: BookmarkScope; role?: string; view: BookmarkView }) =>
        api.post<{ data: Bookmark }>('/admin/bookmarks', b).then((r) => r.data),
      onSuccess: done,
    }),
    update: useMutation({
      mutationFn: ({ id, ...b }: { id: number; name?: string; view?: BookmarkView }) =>
        api.patch<{ data: Bookmark }>(`/admin/bookmarks/${id}`, b).then((r) => r.data),
      onSuccess: done,
    }),
    remove: useMutation({ mutationFn: (id: number) => api.delete(`/admin/bookmarks/${id}`), onSuccess: done }),
  }
}

/** A view without empty parts, so two views compare by what they show. */
export function normalized(v: BookmarkView): BookmarkView {
  const out: BookmarkView = {}
  if (v.layout) out.layout = v.layout
  if (v.search?.trim()) out.search = v.search
  if (v.sort?.length) out.sort = v.sort
  if (v.filter && Object.keys(v.filter).length) out.filter = v.filter
  return out
}

export const sameView = (a: BookmarkView, b: BookmarkView) => JSON.stringify(normalized(a)) === JSON.stringify(normalized(b))

/** Joins the view's filter with a layout's own condition (a lane, a month). */
export function withFilter(own: FilterJson, view?: FilterJson | null): FilterJson {
  return view ? { _and: [view, own] } : own
}

export const filterParam = (f?: FilterJson | null) => (f ? JSON.stringify(f) : undefined)

// The filter builder: conditions joined by "and".

export type Op = '_eq' | '_neq' | '_lt' | '_lte' | '_gt' | '_gte' | '_contains' | '_starts_with' | '_null' | '_nnull'

export interface Condition {
  field: string
  op: Op
  value: unknown
}

const SYSTEM: Field[] = [
  { name: 'id', type: 'big_integer' },
  { name: 'created_at', type: 'date_time' },
  { name: 'updated_at', type: 'date_time' },
]

/** Fields the builder offers: one value per item, not translated. */
export function filterFields(c: Collection): Field[] {
  const own = c.fields.filter(
    (f) => f.type !== 'alias' && f.type !== 'json' && !f.translations && (!f.relation || f.relation.kind === 'm2o'),
  )
  return [...SYSTEM.filter((s) => !own.some((f) => f.name === s.name)), ...own]
}

const NUMERIC: FieldType[] = ['integer', 'big_integer', 'decimal', 'date', 'date_time']

export function opsFor(f: Field): Op[] {
  const empty: Op[] = ['_null', '_nnull']
  // Encrypted values are stored sealed: only "empty" and "not empty" apply.
  if (f.type === 'encrypted') return empty
  if (f.relation || f.type === 'boolean' || f.type === 'uuid' || f.rules?.choices?.length) return ['_eq', '_neq', ...empty]
  if (NUMERIC.includes(f.type)) return ['_eq', '_neq', '_gt', '_gte', '_lt', '_lte', ...empty]
  return ['_contains', '_starts_with', '_eq', '_neq', ...empty]
}

export const needsValue = (op: Op) => op !== '_null' && op !== '_nnull'

/** The value as the API compares it: numbers for number fields. */
export function typed(f: Field, raw: unknown): unknown {
  if (raw === '' || raw == null) return raw
  if (f.type === 'boolean') return raw === true || raw === 'true'
  if (f.relation || ['integer', 'big_integer', 'decimal'].includes(f.type)) {
    const n = Number(raw)
    return Number.isNaN(n) ? raw : n
  }
  return raw
}

export function toFilter(conds: Condition[]): FilterJson | null {
  const parts = conds
    .filter((c) => c.field && (!needsValue(c.op) || (c.value !== '' && c.value != null)))
    .map((c) => ({ [c.field]: { [c.op]: needsValue(c.op) ? c.value : true } }))
  if (!parts.length) return null
  return parts.length === 1 ? parts[0] : { _and: parts }
}

/**
 * Reads a filter back into conditions. `null` when it has another shape
 * (made through the API), which the builder shows but does not edit.
 */
export function fromFilter(f: FilterJson | null | undefined): Condition[] | null {
  if (!f) return []
  const parts = Array.isArray(f._and) && Object.keys(f).length === 1 ? (f._and as FilterJson[]) : [f]
  const out: Condition[] = []
  for (const p of parts) {
    const keys = Object.keys(p ?? {})
    if (keys.length !== 1 || keys[0].startsWith('_')) return null
    const ops = p[keys[0]] as Record<string, unknown> | null
    const opKeys = ops && typeof ops === 'object' ? Object.keys(ops) : []
    if (opKeys.length !== 1) return null
    const op = opKeys[0] as Op
    if (!['_eq', '_neq', '_lt', '_lte', '_gt', '_gte', '_contains', '_starts_with', '_null', '_nnull'].includes(op)) return null
    out.push({ field: keys[0], op, value: ops![op] })
  }
  return out
}

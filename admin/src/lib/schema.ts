import {
  AlignLeft, Binary, Blocks, Braces, Calendar, CalendarClock, CircleDot, Code2, FileUp, Fingerprint, GitFork, Hash, Image, LayoutGrid, Link2,
  List, ListChecks, ListTree, LockKeyhole, type LucideIcon, MapPin, Palette, Percent, Rows3, Shapes, SlidersHorizontal, Star, Tags, ToggleLeft, Type, WholeWord,
} from 'lucide-react'
import { useQuery } from '@tanstack/react-query'

import { api } from './api'
import type { Collection, Field, FieldType, Relation } from './types'

/** One entry of the "add field" picker: a storage type plus the interface it starts with. */
export interface FieldPreset {
  id: string
  group: 'text' | 'number' | 'choice' | 'date' | 'media' | 'advanced' | 'relation'
  type: FieldType
  iface: string
  icon: LucideIcon
  relation?: Relation['kind']
}

export const FIELD_PRESETS: FieldPreset[] = [
  { id: 'input', group: 'text', type: 'string', iface: 'input', icon: Type },
  { id: 'textarea', group: 'text', type: 'text', iface: 'textarea', icon: AlignLeft },
  { id: 'markdown', group: 'text', type: 'text', iface: 'markdown', icon: AlignLeft },
  { id: 'rich_text', group: 'text', type: 'json', iface: 'rich_text', icon: WholeWord },
  { id: 'slug', group: 'text', type: 'string', iface: 'slug', icon: Link2 },
  { id: 'code', group: 'text', type: 'text', iface: 'code', icon: Code2 },
  { id: 'color', group: 'text', type: 'string', iface: 'color', icon: Palette },
  { id: 'icon', group: 'text', type: 'string', iface: 'icon', icon: Shapes },
  { id: 'integer', group: 'number', type: 'integer', iface: 'input', icon: Hash },
  { id: 'big_integer', group: 'number', type: 'big_integer', iface: 'input', icon: Binary },
  { id: 'decimal', group: 'number', type: 'decimal', iface: 'input', icon: Percent },
  { id: 'slider', group: 'number', type: 'integer', iface: 'slider', icon: SlidersHorizontal },
  { id: 'rating', group: 'number', type: 'integer', iface: 'rating', icon: Star },
  { id: 'toggle', group: 'choice', type: 'boolean', iface: 'toggle', icon: ToggleLeft },
  { id: 'select', group: 'choice', type: 'string', iface: 'select', icon: List },
  { id: 'radio', group: 'choice', type: 'string', iface: 'radio', icon: CircleDot },
  { id: 'buttons', group: 'choice', type: 'string', iface: 'buttons', icon: LayoutGrid },
  { id: 'checkboxes', group: 'choice', type: 'json', iface: 'checkboxes', icon: ListChecks },
  { id: 'tags', group: 'choice', type: 'json', iface: 'tags', icon: Tags },
  { id: 'date', group: 'date', type: 'date', iface: 'datetime', icon: Calendar },
  { id: 'date_time', group: 'date', type: 'date_time', iface: 'datetime', icon: CalendarClock },
  { id: 'image', group: 'media', type: 'big_integer', iface: 'image', icon: Image, relation: 'm2o' },
  { id: 'file', group: 'media', type: 'big_integer', iface: 'file', icon: FileUp, relation: 'm2o' },
  { id: 'json', group: 'advanced', type: 'json', iface: 'json', icon: Braces },
  { id: 'list', group: 'advanced', type: 'json', iface: 'list', icon: Rows3 },
  { id: 'blocks', group: 'advanced', type: 'json', iface: 'blocks', icon: Blocks },
  { id: 'geo_point', group: 'advanced', type: 'json', iface: 'geo_point', icon: MapPin },
  { id: 'uuid', group: 'advanced', type: 'uuid', iface: 'input', icon: Fingerprint },
  { id: 'encrypted', group: 'advanced', type: 'encrypted', iface: 'input', icon: LockKeyhole },
  { id: 'm2o', group: 'relation', type: 'big_integer', iface: 'm2o', icon: GitFork, relation: 'm2o' },
  { id: 'o2m', group: 'relation', type: 'alias', iface: 'o2m', icon: ListTree, relation: 'o2m' },
  { id: 'm2m', group: 'relation', type: 'alias', iface: 'm2m', icon: GitFork, relation: 'm2m' },
]

export function presetOf(field: Field): FieldPreset {
  const iface = field.meta?.interface
  if (isFileField(field)) return FIELD_PRESETS.find((p) => p.id === (iface === 'image' ? 'image' : 'file'))!
  if (field.relation) return FIELD_PRESETS.find((p) => p.relation === field.relation!.kind && p.group === 'relation')!
  return (
    FIELD_PRESETS.find((p) => p.type === field.type && p.iface === iface) ??
    FIELD_PRESETS.find((p) => p.type === field.type) ??
    FIELD_PRESETS[0]
  )
}

export function label(labels: Record<string, string> | undefined, locale: string, fallback: string) {
  return labels?.[locale] || labels?.en || labels?.ar || fallback
}

export const fieldLabel = (f: Field, locale: string) => label(f.meta?.labels, locale, f.name)
export const collectionLabel = (c: Collection, locale: string) => label(c.labels, locale, c.name)

/** Fields stored as columns (not o2m / m2m aliases). */
export const columnFields = (c: Collection) => c.fields.filter((f) => f.type !== 'alias')

/** Renders a row for relation pickers using the collection's display template. */
export function displayRow(c: Collection | undefined, row: Record<string, unknown> | null | undefined): string {
  if (!row) return '—'
  if (typeof row.original_name === 'string' && !c) return row.original_name
  const tpl = c?.meta?.display_template
  const text = (v: unknown) =>
    v === null || v === undefined ? '' : typeof v === 'object' ? Object.values(v as object).find((x) => typeof x === 'string') ?? '' : String(v)
  if (tpl) {
    const out = tpl.replace(/\{\{\s*([a-z0-9_]+)\s*\}\}/g, (_, k: string) => text(row[k])).trim()
    if (out) return out
  }
  // Prefer conventional name fields, then any text field that is not a fixed choice.
  const fields = c ? columnFields(c) : []
  const first =
    fields.find((f) => ['title', 'name', 'label', 'subject'].includes(f.name)) ??
    fields.find((f) => (f.type === 'string' || f.type === 'text') && !f.rules?.choices?.length) ??
    fields.find((f) => f.type === 'string' || f.type === 'text')
  const v = first ? text(row[first.name]) : ''
  return v || `#${String(row.id ?? '')}`
}

/** All collections, shared cache for the whole panel. */
export function useCollections() {
  return useQuery({
    queryKey: ['collections'],
    queryFn: () => api.get<{ data: Collection[] }>('/admin/collections').then((r) => r.data),
  })
}

export function useCollection(name: string) {
  const q = useCollections()
  return { ...q, data: q.data?.find((c) => c.name === name) }
}

/** The built-in files table that file and image fields point to. */
export const FILES = 'majan_files'

export const isFileField = (f: Field) => f.relation?.kind === 'm2o' && f.relation.collection === FILES

export function formatBytes(n: number, locale?: string) {
  const units = ['B', 'KB', 'MB', 'GB']
  let i = 0
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024
    i++
  }
  return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(n)} ${units[i]}`
}

export const IDENT_RE = /^[a-z_][a-z0-9_]*$/

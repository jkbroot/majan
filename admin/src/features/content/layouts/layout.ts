// How a collection's items are listed: the same rules as the server's
// `majan_core::layout`, plus sensible picks when nothing is configured.
import { useCallback, useState } from 'react'

import type { Collection, Field, Layout, LayoutType } from '@/lib/types'

export type { Layout, LayoutType }

export const LAYOUT_TYPES: LayoutType[] = ['table', 'cards', 'kanban', 'calendar', 'map']
export const MAX_COLUMNS = 12

const SYSTEM: Field[] = [
  { name: 'id', type: 'big_integer' },
  { name: 'created_at', type: 'date_time', meta: { readonly: true } },
  { name: 'updated_at', type: 'date_time', meta: { readonly: true } },
]

/** A field by name, system columns included. */
export const fieldOf = (c: Collection, name: string | undefined): Field | undefined =>
  name ? c.fields.find((f) => f.name === name) ?? SYSTEM.find((f) => f.name === name) : undefined

/** Fields a layout may show: everything but one-to-many lists. */
export const shownFields = (c: Collection) => [...c.fields.filter((f) => f.relation?.kind !== 'o2m'), ...SYSTEM]
export const fileFields = (c: Collection) => c.fields.filter((f) => f.relation?.kind === 'm2o' && f.relation.collection === 'majan_files')
export const groupFields = (c: Collection) =>
  c.fields.filter((f) => ['string', 'text', 'integer', 'big_integer'].includes(f.type) && !f.translations && !f.relation && (f.rules?.choices?.length ?? 0) > 0 && !f.meta?.readonly)
export const dateFields = (c: Collection) =>
  [...c.fields.filter((f) => (f.type === 'date' || f.type === 'date_time') && !f.translations), ...SYSTEM.filter((f) => f.type === 'date_time')]

export const geoFields = (c: Collection) => c.fields.filter((f) => f.type === 'json' && f.meta?.interface === 'geo_point')

const has = (list: Field[], name?: string) => !name || list.some((f) => f.name === name)

/** Whether every field the layout names still exists and suits it. */
export function fits(c: Collection, l: Layout): boolean {
  const shown = shownFields(c)
  switch (l.type) {
    case 'table': return (l.columns ?? []).every((n) => has(shown, n))
    case 'cards': return has(shown, l.title) && has(shown, l.subtitle) && has(fileFields(c), l.image)
    case 'kanban': return has(groupFields(c), l.group) && !!l.group && has(shown, l.title)
    case 'calendar': return !!l.start && has(dateFields(c), l.start) && has(dateFields(c), l.end) && l.end !== l.start && has(shown, l.title)
    case 'map': return !!l.field && has(geoFields(c), l.field) && has(shown, l.title)
    // Whether the plugin is installed and enabled is checked where it is shown.
    case 'extension': return typeof l.extension === 'string' && /^[^.]+\.[^.]+$/.test(l.extension)
      && (l.options === undefined || (typeof l.options === 'object' && l.options !== null && !Array.isArray(l.options)))
  }
}

/** The usual title field: a name-like text field. */
function titleField(c: Collection): string | undefined {
  const text = c.fields.filter((f) => (f.type === 'string' || f.type === 'text') && !f.relation)
  return (text.find((f) => ['title', 'name', 'label', 'subject'].includes(f.name)) ?? text.find((f) => !f.rules?.choices?.length))?.name
}

/** A starting layout of a type, or null when the collection has no field for it. */
export function suggest(c: Collection, type: LayoutType): Layout | null {
  const title = titleField(c)
  switch (type) {
    case 'table': return { type }
    case 'cards': return { type, title, image: fileFields(c)[0]?.name }
    case 'kanban': {
      const group = groupFields(c)[0]?.name
      return group ? { type, group, title } : null
    }
    case 'calendar': {
      const dates = dateFields(c)
      // A field of the collection's own is a better start than created_at.
      const start = (dates.find((f) => !SYSTEM.includes(f)) ?? dates[0])?.name
      return start ? { type, start, title } : null
    }
    case 'map': {
      const field = geoFields(c)[0]?.name
      return field ? { type, field, title } : null
    }
  }
}

const key = (c: string) => `majan.layout.${c}`

function stored(c: Collection): Layout | null {
  try {
    const v = JSON.parse(localStorage.getItem(key(c.name)) ?? 'null') as Layout | null
    return v && (LAYOUT_TYPES.includes(v.type as LayoutType) || v.type === 'extension') && fits(c, v) ? v : null
  } catch {
    return null
  }
}

/**
 * The layout this browser shows: the reader's own pick, else the
 * collection's default, else a table. Picks that no longer fit are ignored.
 */
export function useLayout(c: Collection) {
  const [, bump] = useState(0)
  const preset = c.meta?.layout && fits(c, c.meta.layout) ? c.meta.layout : null
  const layout: Layout = stored(c) ?? preset ?? { type: 'table' }
  const set = useCallback((l: Layout | null) => {
    if (l) localStorage.setItem(key(c.name), JSON.stringify(l))
    else localStorage.removeItem(key(c.name))
    bump((n) => n + 1)
  }, [c.name])
  return { layout, preset, set, custom: stored(c) !== null }
}

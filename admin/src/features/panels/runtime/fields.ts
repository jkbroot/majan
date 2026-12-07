// Field helpers shared by the panel's lists and widgets (kept apart from the
// charts so lists load without them).
import type { Collection, Field } from '@/lib/types'

const SYSTEM: Field[] = [
  { name: 'id', type: 'big_integer' },
  { name: 'created_at', type: 'date_time' },
  { name: 'updated_at', type: 'date_time' },
]
/** System columns the viewer may read: the panel API lists them (a policy with
 *  a field list may leave out `id`); the admin's own collections have them all. */
export function readsSystem(c: Collection | undefined, name: string): boolean {
  const list = (c as (Collection & { readable_system?: string[] }) | undefined)?.readable_system
  return !list || list.includes(name)
}

export const fieldOf = (c: Collection | undefined, name: string): Field | undefined =>
  c?.fields.find((f) => f.name === name) ?? (readsSystem(c, name) ? SYSTEM.find((f) => f.name === name) : undefined)

/** `fields=` for a widget list: relations expand into readable collections only. */
export function widgetFields(c: Collection | undefined, all: Collection[], names: string[]): string {
  const out = new Set(readsSystem(c, 'id') ? ['id'] : [])
  for (const n of names) {
    const f = c?.fields.find((x) => x.name === n)
    const target = f?.relation?.kind === 'm2o' ? f.relation.collection : undefined
    out.add(target && all.some((x) => x.name === target) ? `${n}.*` : n)
  }
  return [...out].join(',')
}


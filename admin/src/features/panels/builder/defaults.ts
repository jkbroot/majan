// Starting points the builder fills in: keys, resources, widgets, navigation.
import type { Collection } from '@/lib/types'

import type { Dashboard, NavGroup, PanelDef, Resource, Widget, WidgetKind } from '../types'

/** An identifier (`[a-z][a-z0-9_]*`, at most 40 bytes) not in `taken`. */
export function freshKey(base: string, taken: string[]): string {
  let root = base.toLowerCase().replace(/[^a-z0-9_]+/g, '_').replace(/^[^a-z]+/, '').slice(0, 34) || 'item'
  root = root.replace(/_+$/, '') || 'item'
  if (!taken.includes(root)) return root
  for (let i = 2; ; i++) if (!taken.includes(`${root}_${i}`)) return `${root}_${i}`
}

export const widgetId = () => `w_${Math.random().toString(36).slice(2, 8)}`

const SYSTEM = ['id', 'created_at', 'updated_at']

/** Fields a list or form shows by default: visible, not many-to-many. */
export function plainFields(c: Collection) {
  return c.fields.filter((f) => !f.meta?.hidden && f.relation?.kind !== 'm2m' && f.relation?.kind !== 'o2m')
}

export const searchable = (c: Collection | undefined, name: string) =>
  !!c?.fields.some((f) => f.name === name && !f.relation && (f.type === 'string' || f.type === 'text'))

export const sortable = (c: Collection | undefined, name: string) => {
  const f = c?.fields.find((x) => x.name === name)
  return f ? !f.relation && f.type !== 'alias' : SYSTEM.includes(name)
}

export const quickFilterable = (c: Collection | undefined, name: string) => {
  const f = c?.fields.find((x) => x.name === name)
  return f ? f.type !== 'alias' && f.type !== 'json' && f.relation?.kind !== 'o2m' && f.relation?.kind !== 'm2m' : name !== 'id'
}

/** The model's default for app users (`meta.presentation.app`), as fields of `c`. */
const appView = (c: Collection, key: 'columns' | 'form') =>
  (c.meta?.presentation?.app?.[key] ?? []).filter((n) => c.fields.some((f) => f.name === n) || (key === 'columns' && SYSTEM.includes(n)))

export function newResource(c: Collection, taken: string[]): Resource {
  const fields = plainFields(c)
  const columns = appView(c, 'columns')
  return {
    key: freshKey(c.name, taken),
    collection: c.name,
    list: {
      columns: columns.length ? columns.map((field) => ({ field })) : fields.slice(0, 5).map((f) => ({ field: f.name })),
      search: fields.filter((f) => searchable(c, f.name)).slice(0, 3).map((f) => f.name),
      per_page: 25,
    },
  }
}

/** One section with the collection's fields, half width where the model says so. */
export function defaultForm(c: Collection) {
  const model = appView(c, 'form').map((n) => c.fields.find((f) => f.name === n)!)
  return {
    tabs: [{ sections: [{ columns: 2, fields: (model.length ? model : plainFields(c)).map((f) => ({ field: f.name, span: f.meta?.width === 'half' ? 1 : undefined })) }] }],
  }
}

export function newDashboard(taken: string[]): Dashboard {
  return { key: freshKey('overview', taken), label: { ar: 'نظرة عامة', en: 'Overview' }, widgets: [] }
}

export type WidgetType = WidgetKind['type']
export const WIDGET_TYPES: WidgetType[] = ['stat', 'chart', 'table', 'list', 'markdown', 'links']

export function newWidget(type: WidgetType, def: PanelDef, all: Collection[]): Widget {
  const r = def.resources[0]
  const collection = r?.collection ?? all[0]?.name ?? ''
  const c = all.find((x) => x.name === collection)
  const first = c ? plainFields(c)[0]?.name ?? 'id' : 'id'
  const kind: WidgetKind = (() => {
    switch (type) {
      case 'stat': return { type, query: { collection, aggregate: 'count' }, tone: 'primary' }
      case 'chart': return { type, chart: 'bar', query: { collection, aggregate: 'count', time_bucket: 'day', limit: 30 }, tone: 'primary' }
      case 'table': return { type, resource: r?.key ?? '', columns: c ? plainFields(c).slice(0, 3).map((f) => f.name) : ['id'], sort: '-id', limit: 5 }
      case 'list': return { type, resource: r?.key ?? '', title: first, sort: '-id', limit: 5 }
      case 'markdown': return { type, body: { ar: 'مرحبًا بك.', en: 'Welcome.' } }
      case 'links': return { type, links: r ? [{ target: { type: 'resource', key: r.key } }] : [{ target: { type: 'url', url: 'https://' } }] }
    }
  })()
  const span = type === 'stat' ? 3 : type === 'markdown' || type === 'links' ? 4 : 6
  return { id: widgetId(), span, rows: type === 'chart' || type === 'table' ? 2 : 1, kind }
}

/** Dashboards first, then every resource, in one group. */
export function autoNavigation(def: PanelDef): NavGroup[] {
  const items = [
    ...def.dashboards.map((d) => ({ target: { type: 'dashboard' as const, key: d.key } })),
    ...def.resources.map((r) => ({ target: { type: 'resource' as const, key: r.key } })),
  ]
  return items.length ? [{ items }] : []
}

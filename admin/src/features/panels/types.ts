// The app panel definition, as `majan_core::panel` stores and checks it.
export type Labels = Record<string, string>

export type Target =
  | { type: 'resource'; key: string }
  | { type: 'dashboard'; key: string }
  | { type: 'url'; url: string }

export interface NavItem { target: Target; label?: Labels; icon?: string; roles?: string[] }
export interface NavGroup { label?: Labels; icon?: string; items: NavItem[] }

export interface Actions { create: boolean; update: boolean; delete: boolean }

export type Display = 'auto' | 'badge' | 'image' | 'relative'
export interface Column { field: string; label?: Labels; display?: Display }
export interface ListTab { key: string; label: Labels; filter?: unknown }

export interface ListSpec {
  columns?: Column[]
  sort?: string
  search?: string[]
  filters?: string[]
  per_page?: number
  filter?: unknown
  tabs?: ListTab[]
}

export type { Condition, ConditionOp } from '@/lib/form'
import type { Condition } from '@/lib/form'

export interface FormField {
  field: string
  label?: Labels
  hint?: Labels
  span?: number
  readonly?: boolean
  hidden_on_create?: boolean
  hidden_on_edit?: boolean
  when?: Condition
  /** Set by the server for a viewer whose policies do not let them change the field. */
  locked?: boolean
}
export interface Section { label?: Labels; description?: Labels; columns: number; collapsed?: boolean; fields: FormField[] }
export interface FormTab { label?: Labels; sections: Section[] }

export interface Resource {
  key: string
  collection: string
  label?: Labels
  singular?: Labels
  icon?: string
  roles?: string[]
  actions?: Actions
  list?: ListSpec
  form?: { tabs?: FormTab[] }
}

export type Aggregate = 'count' | 'sum' | 'avg' | 'min' | 'max'
export type TimeBucket = 'hour' | 'day' | 'week' | 'month' | 'year'
export interface WidgetQuery {
  collection: string
  aggregate: Aggregate
  field?: string
  group_by?: string
  time_bucket?: TimeBucket
  filter?: unknown
  limit?: number
}

export type Tone = 'primary' | 'success' | 'warning' | 'danger' | 'info' | 'neutral'
export type ChartType = 'bar' | 'line' | 'area' | 'pie'
export interface Link { label?: Labels; icon?: string; target: Target }

export type WidgetKind =
  | { type: 'stat'; query: WidgetQuery; trend?: TimeBucket; tone?: Tone; prefix?: string; suffix?: string; link?: Target }
  | { type: 'chart'; chart: ChartType; query: WidgetQuery; tone?: Tone }
  | { type: 'table'; resource: string; columns: string[]; sort?: string; filter?: unknown; limit: number }
  | { type: 'list'; resource: string; title: string; subtitle?: string; sort?: string; filter?: unknown; limit: number }
  | { type: 'markdown'; body: Labels }
  | { type: 'links'; links: Link[] }

export interface Widget { id: string; title?: Labels; span: number; rows: number; roles?: string[]; kind: WidgetKind }

export interface Dashboard { key: string; label?: Labels; icon?: string; roles?: string[]; widgets: Widget[] }

export interface PanelDef {
  title?: Labels
  roles?: string[]
  color?: string
  home?: Target
  navigation: NavGroup[]
  resources: Resource[]
  dashboards: Dashboard[]
}

/** What a widget's data route returns, by kind. */
export interface Point { label: string | null; value: number | string | null }
export interface WidgetData { value?: number | string | null; trend?: Point[] | null; points?: Point[]; rows?: Record<string, unknown>[] }

export const emptyPanel = (): PanelDef => ({ navigation: [], resources: [], dashboards: [] })

/** A label in the viewer's language, then English, Arabic, any, or the fallback. */
export function pick(labels: Labels | undefined, locale: string, fallback = ''): string {
  if (!labels) return fallback
  return labels[locale] || labels.en || labels.ar || Object.values(labels).find(Boolean) || fallback
}

export const TONES: Tone[] = ['primary', 'success', 'warning', 'danger', 'info', 'neutral']

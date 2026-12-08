import type { FieldCondition, FieldGroup } from './form'

export type FieldType =
  | 'string' | 'text' | 'integer' | 'big_integer' | 'decimal'
  | 'boolean' | 'date' | 'date_time' | 'json' | 'uuid' | 'alias' | 'encrypted'

export type OnDelete = 'set_null' | 'cascade' | 'restrict'

export type Relation =
  | { kind: 'm2o'; collection: string; on_delete?: OnDelete; reverse?: string }
  | { kind: 'o2m'; collection: string; field: string }
  | { kind: 'm2m'; collection: string; junction?: string; here?: string; there?: string; reverse?: string }

export interface FieldMeta {
  interface?: string | null
  options?: unknown
  labels?: Record<string, string>
  notes?: Record<string, string>
  placeholder?: Record<string, string>
  width?: 'full' | 'half'
  sort?: number
  hidden?: boolean
  readonly?: boolean
  /** The form group it shows in (`CollectionMeta.groups`). */
  group?: string | null
  /** Hidden, read-only or required while another field has a value. */
  conditions?: FieldCondition[]
}

export interface Rules {
  min?: number | null
  max?: number | null
  pattern?: string | null
  choices?: unknown[]
}

export interface TranslationSpec {
  required?: string[]
  only?: string[]
  max_length?: number | null
}

export interface Field {
  name: string
  type: FieldType
  nullable?: boolean
  unique?: boolean
  default?: unknown
  meta?: FieldMeta
  rules?: Rules
  /** Present when the field stores one value per locale. */
  translations?: TranslationSpec | null
  relation?: Relation | null
}

export interface CollectionMeta {
  display_template?: string | null
  sort_field?: string | null
  notes?: Record<string, string>
  color?: string | null
  hidden?: boolean
  /** How the panel lists the items; a table when unset. */
  layout?: Layout | null
  /** Items can have named draft versions. */
  versioning?: boolean
  /** Full-text search with indexes; `null` turns it off. */
  search?: { language?: SearchLanguage } | null
  /** Field groups of the item form. */
  groups?: FieldGroup[]
  /** Live preview URL template, e.g. `https://site/posts/{{slug}}?preview={{token}}`. */
  preview_url?: string | null
  /** The collection holds one item. */
  singleton?: boolean
  /** Integer field for drag-and-drop order. */
  sort?: string | null
  /** Field and value that mark an item archived. */
  archive?: { field: string; value: unknown; unarchive?: unknown } | null
  /** States and allowed transitions (`majan_core::workflow`). */
  workflow?: Workflow | null
  /** Default table, form and item naming per audience (`majan_core::layout::Presentation`). */
  presentation?: Presentation | null
}

/** One audience's defaults: table columns, form fields, and the fields that name an item. */
export interface PresentationView { columns?: string[]; form?: string[]; display?: string[] }
export interface Presentation { staff?: PresentationView | null; app?: PresentationView | null }

export interface WorkflowState {
  value: string
  labels?: Record<string, string>
  color?: string | null
  /** Items in this state are frozen until a transition moves them out. */
  locked?: boolean
}

export interface WorkflowTransition {
  from: string
  to: string
  labels?: Record<string, string>
  /** Access policy ids allowed to take it; empty = anyone who may update. */
  policies?: string[]
}

export interface Workflow {
  field: string
  initial: string
  states: WorkflowState[]
  transitions: WorkflowTransition[]
}

export type LayoutType = 'table' | 'cards' | 'kanban' | 'calendar' | 'map'

export type Layout =
  | { type: 'table'; columns?: string[] }
  | { type: 'cards'; title?: string; subtitle?: string; image?: string }
  | { type: 'kanban'; group: string; title?: string }
  | { type: 'calendar'; start: string; end?: string; title?: string }
  | { type: 'map'; field: string; title?: string }
  /** A layout from a plugin (`plugin.name`), shown in a sandboxed frame. */
  | { type: 'extension'; extension: string; options?: Record<string, unknown> }

export interface Collection {
  name: string
  fields: Field[]
  labels?: Record<string, string>
  icon?: string | null
  soft_delete?: boolean
  meta?: CollectionMeta
  /** Set for a table adopted from an existing database: its structure is not Majan's. */
  source?: { schema: string; table: string; created_at?: boolean; updated_at?: boolean }
}

export interface FileItem {
  id: number
  disk: string
  key: string
  visibility: 'public' | 'private'
  original_name: string
  content_type: string
  size: number
  folder: string
  uploaded_by: string | null
  /** Focal point for cover crops, as fractions of width and height. */
  focal_x: number | null
  focal_y: number | null
  url: string
  /** Base path for resized copies of raster images (signed when needed); null otherwise. */
  asset: string | null
}

export interface Admin {
  id: number
  name: string
  email: string
  role: string
  super_admin: boolean
  locale: string
  theme: string
  totp_enabled: boolean
}

export interface ServerInfo {
  name: string
  version: string
  locales: string[]
  /** Content languages written right to left. */
  rtl_locales: string[]
  default_locale: string
  features: string[]
  /** The panel assistant is on (and a Claude key is set). */
  assistant?: boolean
  /** Panel admins may make public share links. */
  share_links?: boolean
  /** Tile URL template of the map layout (`{z}`, `{x}`, `{y}`). */
  map_tiles?: string
  /** Set when this server runs on a database branch (a preview, not production). */
  branch?: string | null
}

/** A copy of the main database made to try model changes on. */
export interface DatabaseBranch {
  name: string
  database: string
  /** `model`: tables without rows; `copy`: tables with their rows. */
  data: 'model' | 'copy'
  created_at: string
  created_by: string | number | null
  /** False when the record is kept but its database is gone. */
  exists: boolean
}

export type Row = Record<string, unknown> & { id: number }

export interface ListResponse<T> {
  data: T[]
  meta: { total: number | null }
}

export const SEARCH_LANGUAGES = ['arabic', 'english', 'french', 'german', 'spanish', 'turkish', 'indonesian', 'simple'] as const
export type SearchLanguage = (typeof SEARCH_LANGUAGES)[number]

// Collection kinds (rules in `majan_core::kinds`): single item, manual sort, archive.
import type { Collection, Field } from './types'

export interface Archive {
  field: string
  value: unknown
  unarchive?: unknown
}

/** Fields that can hold the archive mark: plain columns. */
export const archiveFields = (c: Collection): Field[] =>
  c.fields.filter((f) => f.type !== 'alias' && f.type !== 'json' && !f.relation && !f.translations)

/** Integer fields usable for drag-and-drop order. */
export const sortFields = (c: Collection): Field[] =>
  c.fields.filter((f) => (f.type === 'integer' || f.type === 'big_integer') && !f.relation)

/** The filter that hides archived items (same as `kinds::not_archived`). */
export function notArchived(a: Archive): Record<string, unknown> {
  return { _or: [{ [a.field]: { _neq: a.value } }, { [a.field]: { _null: true } }] }
}

/** Reads text typed for an archive value as the field's type. */
export function coerce(f: Field | undefined, text: string): unknown {
  if (!f) return text
  if (f.type === 'boolean') return text === 'true'
  if (['integer', 'big_integer', 'decimal'].includes(f.type)) return text.trim() === '' ? null : Number(text)
  return text
}

export const isArchived = (a: Archive | null | undefined, row: Record<string, unknown>) =>
  !!a && JSON.stringify(row[a.field]) === JSON.stringify(a.value)

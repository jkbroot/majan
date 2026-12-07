// Field groups and conditions of the item form (`majan_core::form`).
// Conditions shape the form; the server still checks permissions and
// rules, and enforces fields a condition makes required.
import type { Collection, Field, Row } from './types'

export type ConditionOp = 'eq' | 'neq' | 'in' | 'not_in' | 'empty' | 'not_empty'
export interface Condition { field: string; op: ConditionOp; value?: unknown }
export const CONDITION_OPS: ConditionOp[] = ['eq', 'neq', 'in', 'not_in', 'empty', 'not_empty']
export const takesValue = (op: ConditionOp) => op !== 'empty' && op !== 'not_empty'
export const takesList = (op: ConditionOp) => op === 'in' || op === 'not_in'

export interface FieldCondition { when: Condition; hidden?: boolean; readonly?: boolean; required?: boolean }
export type GroupKind = 'section' | 'accordion' | 'tab'
export interface FieldGroup { key: string; kind?: GroupKind; labels?: Record<string, string>; open?: boolean }

type Values = Record<string, unknown>

const plain = (v: unknown) => (v && typeof v === 'object' && !Array.isArray(v) && 'id' in (v as object) ? (v as Row).id : v)

export const isEmpty = (v: unknown) =>
  v === null || v === undefined || (typeof v === 'string' && v.trim() === '') || (Array.isArray(v) && v.length === 0)
  || (!!v && typeof v === 'object' && !Array.isArray(v) && !('id' in (v as object)) && Object.values(v as object).every((x) => x === null || x === ''))

/** Whether a condition holds for the current values (relations by id). */
export function holds(w: Condition, values: Values): boolean {
  const v = plain(values[w.field])
  const empty = v === null || v === undefined || v === '' || (Array.isArray(v) && v.length === 0)
  const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b) || (typeof a !== 'object' && typeof b !== 'object' && String(a) === String(b))
  switch (w.op) {
    case 'empty': return empty
    case 'not_empty': return !empty
    case 'eq': return same(v, w.value)
    case 'neq': return !same(v, w.value)
    case 'in': return Array.isArray(w.value) && w.value.some((x) => same(v, x))
    case 'not_in': return !(Array.isArray(w.value) && w.value.some((x) => same(v, x)))
  }
}

export interface FieldState { hidden: boolean; readonly: boolean; required: boolean }

/** What the field's conditions make of it right now. */
export function fieldState(f: Field, values: Values): FieldState {
  const s: FieldState = { hidden: false, readonly: false, required: false }
  for (const c of f.meta?.conditions ?? []) {
    if (!holds(c.when, values)) continue
    s.hidden ||= !!c.hidden
    s.readonly ||= !!c.readonly
    s.required ||= !!c.required
  }
  return s
}

/** The field as its editor should see it under its conditions. */
export function applyState(f: Field, s: FieldState): Field {
  if (!s.readonly && !s.required) return f
  return { ...f, nullable: s.required ? false : f.nullable, meta: { ...f.meta, readonly: f.meta?.readonly || s.readonly } }
}

/** The first visible field a condition makes required that has no value. */
export function missingRequired(fields: Field[], values: Values): Field | undefined {
  return fields.find((f) => {
    const s = fieldState(f, values)
    return s.required && !s.hidden && isEmpty(values[f.name])
  })
}

/** A run of the form: loose fields, one group, or consecutive tab groups. */
export type Segment =
  | { kind: 'fields'; fields: Field[] }
  | { kind: 'group'; group: FieldGroup; fields: Field[] }
  | { kind: 'tabs'; tabs: { group: FieldGroup; fields: Field[] }[] }

/** The form's segments in field order: a group stands where its first field does. */
export function segments(c: Collection | undefined, fields: Field[]): Segment[] {
  const groups = new Map((c?.meta?.groups ?? []).map((g) => [g.key, g]))
  const out: Segment[] = []
  const byGroup = new Map<string, Field[]>()
  for (const f of fields) {
    const g = f.meta?.group ? groups.get(f.meta.group) : undefined
    if (!g) {
      const last = out[out.length - 1]
      if (last?.kind === 'fields') last.fields.push(f)
      else out.push({ kind: 'fields', fields: [f] })
      continue
    }
    const list = byGroup.get(g.key)
    if (list) { list.push(f); continue }
    const mine = [f]
    byGroup.set(g.key, mine)
    const last = out[out.length - 1]
    if (g.kind === 'tab') {
      if (last?.kind === 'tabs') last.tabs.push({ group: g, fields: mine })
      else out.push({ kind: 'tabs', tabs: [{ group: g, fields: mine }] })
    } else {
      out.push({ kind: 'group', group: g, fields: mine })
    }
  }
  return out
}

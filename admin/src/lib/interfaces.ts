// Field interfaces: ids, catalog access and helpers shared by the editors,
// the table displays and the field settings. The catalog itself comes from
// the server (`GET /admin/interfaces`, from `majan-core/src/interfaces.json`);
// `npm run check:interfaces` keeps INTERFACE_IDS in step with it.
import { useQuery } from '@tanstack/react-query'

import { api } from './api'
import type { Field, FieldType } from './types'

export { INTERFACE_IDS } from './interface-ids'
import { INTERFACE_IDS } from './interface-ids'

export type InterfaceId = (typeof INTERFACE_IDS)[number]
export type RelationInterface = 'image' | 'file' | 'm2o' | 'o2m' | 'm2m'
export type ValueInterface = Exclude<InterfaceId, RelationInterface>

export type OptionSpec =
  | { kind: 'bool' }
  | { kind: 'integer'; min?: number; max?: number }
  | { kind: 'number'; min?: number }
  | { kind: 'string'; max: number }
  | { kind: 'strings'; max_items: number; max: number }
  | { kind: 'choice'; values: string[] }
  | { kind: 'field' }
  | { kind: 'labels' }
  | { kind: 'choice_labels' }
  | { kind: 'subfields' }
  | { kind: 'block_types' }
  | { kind: 'related_fields' }
  | { kind: 'related_template' }

export interface InterfaceDef {
  id: InterfaceId
  group: 'text' | 'number' | 'choice' | 'date' | 'media' | 'advanced' | 'relation'
  types?: FieldType[]
  relation?: 'file' | 'm2o' | 'o2m' | 'm2m'
  translatable?: boolean
  options: Record<string, OptionSpec>
}

export type Labels = Record<string, string>
export type SubKind = 'string' | 'text' | 'rich_text' | 'number' | 'boolean' | 'date'
export interface Subfield { name: string; kind: SubKind; labels?: Labels }
/** One block type of a blocks field. */
export interface BlockType { type: string; labels?: Labels; fields?: Subfield[] }
/** One stored block. */
export interface Block { id?: string; type: string; data?: Record<string, unknown> }

/** The interface catalog; it changes only with the server build. */
export function useInterfaces() {
  return useQuery({
    queryKey: ['interfaces'],
    queryFn: () => api.get<{ data: { interfaces: InterfaceDef[] } }>('/admin/interfaces').then((r) => r.data.interfaces),
    staleTime: Infinity,
  })
}

/** Interfaces a non-relation field of this type can use. */
export function interfacesFor(catalog: InterfaceDef[], field: Field): InterfaceDef[] {
  return catalog.filter((i) => !i.relation && i.types?.includes(field.type) && (!field.translations || i.translatable))
}

const DEFAULT_FOR: Partial<Record<FieldType, ValueInterface>> = {
  string: 'input', text: 'textarea', integer: 'input', big_integer: 'input', decimal: 'input',
  boolean: 'toggle', date: 'datetime', date_time: 'datetime', json: 'json', uuid: 'input',
}

const CHOICE: InterfaceId[] = ['select', 'radio', 'buttons', 'checkboxes', 'tags']

/** The interface a field is edited with, falling back to its type's default. */
export function interfaceOf(field: Field): InterfaceId {
  const r = field.relation
  const set = field.meta?.interface as InterfaceId | undefined
  if (r?.kind === 'm2o' && r.collection === 'majan_files') return set === 'image' ? 'image' : 'file'
  if (r) return r.kind
  const id = set && (INTERFACE_IDS as readonly string[]).includes(set) ? set : (DEFAULT_FOR[field.type] ?? 'input')
  // Fields with choices from before the catalog keep their dropdown.
  if ((field.rules?.choices?.length ?? 0) > 0 && !CHOICE.includes(id) && field.type !== 'json') return 'select'
  return id
}

export const optionsOf = (field: Field) => (field.meta?.options && typeof field.meta.options === 'object' ? field.meta.options : {}) as Record<string, unknown>

export function pickLabel(labels: unknown, locale: string): string | undefined {
  if (!labels || typeof labels !== 'object') return undefined
  const l = labels as Labels
  return l[locale] || l.en || l.ar || undefined
}

/** The text shown for one choice value. */
export function choiceLabel(field: Field, value: unknown, locale: string): string {
  const labels = optionsOf(field).choice_labels as Record<string, Labels> | undefined
  return pickLabel(labels?.[String(value)], locale) ?? String(value)
}

export const subfieldsOf = (field: Field) => (Array.isArray(optionsOf(field).fields) ? optionsOf(field).fields : []) as Subfield[]
export const blockTypesOf = (field: Field) => (Array.isArray(optionsOf(field).blocks) ? optionsOf(field).blocks : []) as BlockType[]

// Arabic letters to Latin, for slugs that must stay ASCII.
const TRANSLIT: Record<string, string> = {
  ا: 'a', أ: 'a', إ: 'i', آ: 'a', ء: '', ؤ: 'o', ئ: 'e', ب: 'b', ت: 't', ث: 'th', ج: 'j', ح: 'h', خ: 'kh',
  د: 'd', ذ: 'th', ر: 'r', ز: 'z', س: 's', ش: 'sh', ص: 's', ض: 'd', ط: 't', ظ: 'z', ع: 'a', غ: 'gh',
  ف: 'f', ق: 'q', ك: 'k', ل: 'l', م: 'm', ن: 'n', ه: 'h', ة: 'h', و: 'w', ي: 'y', ى: 'a',
  '٠': '0', '١': '1', '٢': '2', '٣': '3', '٤': '4', '٥': '5', '٦': '6', '٧': '7', '٨': '8', '٩': '9',
}

/** A URL slug: Arabic kept (normalized) when `arabic`, else transliterated. */
export function slugify(text: string, arabic: boolean): string {
  let s = text
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[ً-ٰٟـ]/g, '') // harakat and tatweel
    .replace(/[أإآ]/g, arabic ? 'ا' : '$&')
  if (!arabic) s = [...s].map((c) => TRANSLIT[c] ?? c).join('').normalize('NFKD').replace(/[̀-ͯ]/g, '')
  const keep = arabic ? /[\p{Ll}\p{Lo}\p{Nd}]+/gu : /[a-z0-9]+/g
  return (s.match(keep) ?? []).join('-').slice(0, 200).replace(/-+$/, '')
}

/** Formats a date or date-time, optionally in the Umm al-Qura calendar. */
export function formatDate(value: string, locale: string, withTime: boolean, hijri: boolean): string {
  const d = new Date(withTime ? value : `${value}T00:00:00`)
  if (Number.isNaN(d.getTime())) return value
  // Arabic keeps Latin digits, like every other number in the panel.
  const ext = [hijri && 'ca-islamic-umalqura', locale === 'ar' && 'nu-latn'].filter(Boolean).join('-')
  return new Intl.DateTimeFormat(`${locale === 'ar' ? 'ar-SA' : 'en-GB'}${ext ? `-u-${ext}` : ''}`, {
    dateStyle: 'medium',
    ...(withTime ? { timeStyle: 'short' } : {}),
  }).format(d)
}

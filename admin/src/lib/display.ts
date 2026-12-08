// How an item is named where another item shows it: relation pickers, chips,
// one-to-many lists and table cells. Rules mirror `majan_core::display`:
// a relation field's `display_template` or `display_fields` option first,
// then the related collection's presentation for this audience, then its
// `display_template`, then a guess. Translatable values are read in the
// content locale with a fallback, whether they arrive resolved or whole.
import { useCallback } from 'react'
import i18next from 'i18next'
import { useTranslation } from 'react-i18next'

import { adminApi } from './api'
import { choiceLabel, formatDate, optionsOf } from './interfaces'
import { useContentLocale, useContentLocales } from './server-info'
import type { Collection, Field, PresentationView } from './types'

/** Panel staff read in the admin panel, app users in the app panel. */
export type Audience = 'staff' | 'app'
export const audience = (): Audience => (adminApi() ? 'staff' : 'app')

export interface Locales {
  /** The content locale, then the install default, then any other. */
  chain: string[]
  /** The panel's language, for dates and choice labels. */
  ui: string
}

export interface ItemLabel {
  /** The main line. */
  title: string
  /** Further fields, shown smaller (a second line, or table cells). */
  detail: string[]
}

const SYSTEM: Record<string, Field> = {
  id: { name: 'id', type: 'big_integer' },
  created_at: { name: 'created_at', type: 'date_time' },
  updated_at: { name: 'updated_at', type: 'date_time' },
}

export const viewOf = (c: Collection | undefined, who: Audience = audience()): PresentationView | undefined =>
  c?.meta?.presentation?.[who] ?? undefined

/** A translation object read through the locale chain. */
export function pickTranslation(v: Record<string, unknown>, chain: string[]): string {
  for (const l of chain) if (typeof v[l] === 'string' && v[l]) return v[l] as string
  return (Object.values(v).find((x) => typeof x === 'string' && x) as string | undefined) ?? ''
}

/** One value as text: translations in the chain, dates and choices formatted, a related row named. */
export function valueText(c: Collection | undefined, name: string, value: unknown, loc: Locales): string {
  if (value === null || value === undefined || value === '') return ''
  const f = c?.fields.find((x) => x.name === name) ?? SYSTEM[name]
  if (typeof value === 'object' && !Array.isArray(value)) {
    const o = value as Record<string, unknown>
    // The field says which it is: a translation, or a related row expanded one
    // level (a locale code such as `id` must not pass for a row key).
    if (f?.translations || !f?.relation) return pickTranslation(o, loc.chain)
    return typeof o.id === 'number' || typeof o.id === 'string' ? `#${o.id}` : ''
  }
  if (Array.isArray(value)) return value.map(String).join(', ')
  if (f && (f.type === 'date' || f.type === 'date_time')) return formatDate(String(value), loc.ui, f.type === 'date_time', optionsOf(f).hijri === true)
  if (f && (f.rules?.choices?.length ?? 0) > 0) return choiceLabel(f, value, loc.ui)
  if (typeof value === 'boolean') return value ? '✓' : '✗'
  return String(value)
}

const SLOT = /\{\{\s*([a-z0-9_]+)\s*\}\}/g

function render(c: Collection | undefined, tpl: string, row: Record<string, unknown>, loc: Locales): string {
  return tpl.replace(SLOT, (_, k: string) => valueText(c, k, row[k], loc)).trim()
}

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [])

/** The fields an item of `c` is named by, for this relation field and audience. */
export function displayFieldsOf(c: Collection | undefined, field?: Field, who: Audience = audience()): string[] {
  const own = strings(field ? optionsOf(field).display_fields : undefined)
  if (own.length) return own
  return viewOf(c, who)?.display ?? []
}

/** Names a row of `c`, as `field` (a relation pointing at `c`) asks. */
export function itemLabel(c: Collection | undefined, row: Record<string, unknown> | null | undefined, loc: Locales, field?: Field, who: Audience = audience()): ItemLabel {
  if (!row) return { title: '—', detail: [] }
  if (typeof row.original_name === 'string' && !c) return { title: row.original_name, detail: [] }
  const fallback = `#${String(row.id ?? '')}`
  const own = field ? optionsOf(field).display_template : undefined
  if (typeof own === 'string' && own) {
    const out = render(c, own, row, loc)
    if (out) return { title: out, detail: [] }
  }
  const names = displayFieldsOf(c, field, who)
  if (names.length) {
    const parts = names.map((n) => valueText(c, n, row[n], loc))
    const [first, ...rest] = parts
    if (parts.some(Boolean)) return { title: first || fallback, detail: rest.filter(Boolean) }
  }
  const tpl = c?.meta?.display_template
  if (tpl) {
    const out = render(c, tpl, row, loc)
    if (out) return { title: out, detail: [] }
  }
  // Conventional name fields, then any text field that is not a fixed choice.
  const fields = c ? c.fields.filter((f) => f.type !== 'alias') : []
  const first =
    fields.find((f) => ['title', 'name', 'label', 'subject'].includes(f.name)) ??
    fields.find((f) => (f.type === 'string' || f.type === 'text') && !f.relation && !f.rules?.choices?.length) ??
    fields.find((f) => (f.type === 'string' || f.type === 'text') && !f.relation)
  const v = first ? valueText(c, first.name, row[first.name], loc) : ''
  return { title: v || fallback, detail: [] }
}

/** Locales outside React: the panel's language, then Arabic and English. */
export function defaultLocales(): Locales {
  const ui = i18next.resolvedLanguage ?? 'ar'
  return { chain: [ui, 'ar', 'en'].filter((l, i, a) => a.indexOf(l) === i), ui }
}

/** The reader's locales, for `itemLabel` outside a hook. */
export function useLocales(): Locales {
  const { i18n } = useTranslation()
  const content = useContentLocale()
  const { locales, defaultLocale } = useContentLocales()
  const chain = [content, defaultLocale, ...locales].filter((l, i, a) => a.indexOf(l) === i)
  return { chain, ui: i18n.resolvedLanguage ?? 'ar' }
}

/** `itemLabel` bound to the reader's locales and audience. */
export function useItemLabel() {
  const loc = useLocales()
  const key = loc.chain.join(',') + loc.ui
  return useCallback((c: Collection | undefined, row: Record<string, unknown> | null | undefined, field?: Field) => itemLabel(c, row, loc, field), [key])
}

/** The label as one line. */
export const oneLine = (l: ItemLabel) => [l.title, ...l.detail].join(' · ')

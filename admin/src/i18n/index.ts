import i18n from 'i18next'
import { initReactI18next } from 'react-i18next'

import ar from './locales/ar.json'
import en from './locales/en.json'

export const LOCALES = ['ar', 'en'] as const
export type Locale = (typeof LOCALES)[number]
export const RTL_LOCALES: readonly Locale[] = ['ar']

const saved = localStorage.getItem('majan.locale') as Locale | null

void i18n.use(initReactI18next).init({
  resources: { ar: { translation: ar }, en: { translation: en } },
  lng: saved ?? 'ar',
  fallbackLng: 'en',
  interpolation: { escapeValue: false },
})

export default i18n

type Tree = { [key: string]: string | Tree }
const ORIGINAL: Record<Locale, Tree> = { ar: structuredClone(ar) as Tree, en: structuredClone(en) as Tree }

/** The panel's own text as flat `key → text`, for the text editor. */
export function defaultTexts(locale: Locale): Record<string, string> {
  const out: Record<string, string> = {}
  const walk = (t: Tree, prefix: string) => {
    for (const [k, v] of Object.entries(t)) {
      if (typeof v === 'string') out[prefix + k] = v
      else walk(v, `${prefix}${k}.`)
    }
  }
  walk(ORIGINAL[locale], '')
  return out
}

/**
 * Lays the super admins' text overrides over the built-in text. Only keys
 * that are text in the built-in files apply, so an override never replaces
 * a group of keys.
 */
export function applyTexts(overrides: Record<string, Record<string, string>>) {
  for (const locale of LOCALES) {
    const tree = structuredClone(ORIGINAL[locale])
    for (const [key, text] of Object.entries(overrides[locale] ?? {})) {
      const parts = key.split('.')
      let node: Tree | undefined = tree
      for (const p of parts.slice(0, -1)) {
        const next: string | Tree | undefined = node?.[p]
        node = typeof next === 'object' ? next : undefined
      }
      const last = parts[parts.length - 1]
      if (node && typeof node[last] === 'string') node[last] = text
    }
    i18n.addResourceBundle(locale, 'translation', tree, false, true)
  }
  void i18n.changeLanguage(i18n.language)
}

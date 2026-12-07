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

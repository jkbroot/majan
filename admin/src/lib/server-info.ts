// The install's public info: name, content languages, features.
import { useQuery } from '@tanstack/react-query'
import { useTranslation } from 'react-i18next'

import { api } from './api'
import type { ServerInfo } from './types'

export const SERVER_INFO_KEY = ['server-info']

export function useServerInfo() {
  return useQuery({
    queryKey: SERVER_INFO_KEY,
    queryFn: () => api.get<ServerInfo>('/server/info'),
    staleTime: 60_000,
  })
}

/** Content languages; Arabic and English until the info has loaded. */
export function useContentLocales(): { locales: string[]; defaultLocale: string; rtl: (l: string) => boolean } {
  const { data } = useServerInfo()
  const locales = data?.locales ?? ['ar', 'en']
  const rtlList = data?.rtl_locales ?? ['ar']
  return { locales, defaultLocale: data?.default_locale ?? locales[0], rtl: (l) => rtlList.includes(l) }
}

/**
 * The locale content is read in: the panel's language when it is a content
 * language, else the install's default. Labels still follow the panel's language.
 */
export function useContentLocale(): string {
  const { i18n } = useTranslation()
  const { locales, defaultLocale } = useContentLocales()
  const ui = i18n.resolvedLanguage ?? 'ar'
  return locales.includes(ui) ? ui : defaultLocale
}

/** A language's name in the panel's language (`fr` → «الفرنسية»). */
export function languageName(code: string, uiLocale: string): string {
  try {
    return new Intl.DisplayNames([uiLocale], { type: 'language' }).of(code) ?? code
  } catch {
    return code
  }
}

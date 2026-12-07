import { createContext, type ReactNode, useCallback, useContext, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { type Locale, RTL_LOCALES } from '@/i18n'

export type Theme = 'light' | 'dark' | 'system'

interface Preferences {
  theme: Theme
  setTheme: (t: Theme) => void
  locale: Locale
  setLocale: (l: Locale) => void
  dir: 'rtl' | 'ltr'
}

const Ctx = createContext<Preferences | null>(null)

function applyTheme(theme: Theme) {
  const dark = theme === 'dark' || (theme === 'system' && matchMedia('(prefers-color-scheme: dark)').matches)
  document.documentElement.classList.toggle('dark', dark)
}

/** Theme (light/dark/system) and locale (with document direction) in one place. */
export function PreferencesProvider({ children }: { children: ReactNode }) {
  const { i18n } = useTranslation()
  const [theme, setThemeState] = useState<Theme>(() => (localStorage.getItem('majan.theme') as Theme) || 'system')
  const locale = (i18n.resolvedLanguage ?? 'ar') as Locale
  const dir = RTL_LOCALES.includes(locale) ? 'rtl' : 'ltr'

  useEffect(() => {
    applyTheme(theme)
    if (theme !== 'system') return
    const mq = matchMedia('(prefers-color-scheme: dark)')
    const onChange = () => applyTheme('system')
    mq.addEventListener('change', onChange)
    return () => mq.removeEventListener('change', onChange)
  }, [theme])

  useEffect(() => {
    document.documentElement.lang = locale
    document.documentElement.dir = dir
  }, [locale, dir])

  const setTheme = useCallback((t: Theme) => {
    localStorage.setItem('majan.theme', t)
    setThemeState(t)
  }, [])

  const setLocale = useCallback(
    (l: Locale) => {
      localStorage.setItem('majan.locale', l)
      void i18n.changeLanguage(l)
    },
    [i18n],
  )

  const value = useMemo(() => ({ theme, setTheme, locale, setLocale, dir }) as Preferences, [theme, setTheme, locale, setLocale, dir])
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>
}

export function usePreferences() {
  const ctx = useContext(Ctx)
  if (!ctx) throw new Error('usePreferences must be used inside PreferencesProvider')
  return ctx
}

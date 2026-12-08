import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RotateCcw, Search } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Checkbox, Input, Select } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { applyTexts, defaultTexts, type Locale, LOCALES, RTL_LOCALES } from '@/i18n'
import { api, ApiError } from '@/lib/api'

type Texts = Record<string, Record<string, string>>

const KEY = ['ui-strings']
const SHOWN = 60

export function useUiTexts() {
  return useQuery({ queryKey: KEY, queryFn: () => api.get<{ data: Texts }>('/admin/ui-strings').then((r) => r.data), staleTime: 60_000 })
}

/** Applies the overrides once they load, and again whenever they change. */
export function useApplyUiTexts() {
  const { data } = useUiTexts()
  useEffect(() => {
    if (data) applyTexts(data)
  }, [data])
}

export function UiTextsSection() {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const saved = useUiTexts()
  const [locale, setLocale] = useState<Locale>((i18n.resolvedLanguage as Locale) ?? 'ar')
  const [q, setQ] = useState('')
  const [onlyChanged, setOnlyChanged] = useState(false)
  const [draft, setDraft] = useState<Texts | null>(null)
  const texts = draft ?? saved.data ?? {}
  const defaults = useMemo(() => defaultTexts(locale), [locale])
  const own = texts[locale] ?? {}

  const rows = useMemo(() => {
    const s = q.trim().toLowerCase()
    return Object.entries(defaults).filter(([k, v]) =>
      (!onlyChanged || k in own) && (!s || k.includes(s) || v.toLowerCase().includes(s) || (own[k] ?? '').toLowerCase().includes(s)))
  }, [defaults, own, q, onlyChanged])

  const set = (key: string, value: string) => {
    const next = { ...own }
    if (value === '' || value === defaults[key]) delete next[key]
    else next[key] = value
    setDraft({ ...texts, [locale]: next })
  }
  const save = useMutation({
    mutationFn: () => api.put<{ data: Texts }>('/admin/ui-strings', { data: texts }),
    onSuccess: (r) => {
      qc.setQueryData(KEY, r.data)
      setDraft(null)
    },
  })
  const count = Object.values(texts).reduce((n, e) => n + Object.keys(e).length, 0)
  const rtl = RTL_LOCALES.includes(locale)

  return (
    <section className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Select className="h-9 w-32" value={locale} onChange={(e) => setLocale(e.target.value as Locale)} aria-label={t('ui_texts.language')}>
          {LOCALES.map((l) => <option key={l} value={l}>{t(`ui_texts.locale.${l}`)}</option>)}
        </Select>
        <label className="flex h-9 min-w-48 flex-1 items-center gap-2 rounded-md border bg-background px-2 text-sm focus-within:ring-2 focus-within:ring-ring">
          <Search className="size-4 shrink-0 text-muted-foreground" />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('ui_texts.search')} className="min-w-0 flex-1 bg-transparent outline-none" />
        </label>
        <Checkbox label={t('ui_texts.only_changed', { count })} checked={onlyChanged} onChange={(e) => setOnlyChanged(e.target.checked)} />
      </div>
      {saved.error && <ErrorNote>{saved.error instanceof ApiError ? saved.error.message : String(saved.error)}</ErrorNote>}
      <ul className="divide-y rounded-lg border">
        {rows.slice(0, SHOWN).map(([key, text]) => (
          <li key={key} className="grid gap-1.5 p-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)] sm:items-center sm:gap-3">
            <div className="min-w-0">
              <p dir={rtl ? 'rtl' : 'ltr'} className="truncate text-sm" title={text}>{text}</p>
              <p dir="ltr" className="truncate text-start font-mono text-[11px] text-muted-foreground">{key}</p>
            </div>
            <div className="flex items-center gap-1.5">
              <Input className="h-8" dir={rtl ? 'rtl' : 'ltr'} value={own[key] ?? ''} placeholder={text} aria-label={key}
                onChange={(e) => set(key, e.target.value)} />
              {key in own && (
                <button type="button" onClick={() => set(key, '')} aria-label={t('ui_texts.reset')} title={t('ui_texts.reset')}
                  className="rounded p-1.5 text-muted-foreground hover:bg-muted hover:text-foreground">
                  <RotateCcw className="size-3.5" />
                </button>
              )}
            </div>
          </li>
        ))}
        {rows.length === 0 && <li className="p-6 text-center text-sm text-muted-foreground">{t('ui_texts.none')}</li>}
      </ul>
      {rows.length > SHOWN && <p className="text-xs text-muted-foreground">{t('ui_texts.more', { count: rows.length - SHOWN })}</p>}
      <div className="sticky bottom-0 flex items-center gap-2 border-t bg-background/95 py-3 backdrop-blur">
        <Button disabled={!draft || save.isPending} onClick={() => save.mutate()}>{t('settings.save')}</Button>
        {draft && <Button variant="ghost" onClick={() => setDraft(null)}>{t('settings.discard')}</Button>}
        {save.isSuccess && !draft && <span className="text-sm text-success">{t('settings.saved')}</span>}
        {save.error && <span className="min-w-0 flex-1 truncate text-sm text-danger">{save.error instanceof ApiError ? save.error.message : String(save.error)}</span>}
      </div>
    </section>
  )
}

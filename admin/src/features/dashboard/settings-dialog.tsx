import { CalendarRange, ListFilter, Plus, Trash2 } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input, Select } from '@/components/ui/input'
import { collectionLabel, fieldLabel } from '@/lib/schema'
import type { Collection } from '@/lib/types'

import { type Dashboard, type Labels, PRESETS, type Variable } from './types'

const KEY = /^[a-z][a-z0-9_]{0,39}$/

/** Name and variables of a dashboard. */
export function SettingsDialog({ initial, all, onSave, onClose }: {
  initial: Dashboard
  all: Collection[]
  /** `renamed` maps each original key to its new key, or null when removed. */
  onSave: (patch: { name: Labels; variables: Variable[]; renamed: Record<string, string | null> }) => void
  onClose: () => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [name, setName] = useState<Labels>(initial.name ?? {})
  const [vars, setVars] = useState<Variable[]>(initial.variables ?? [])
  // The original key of each row (undefined for new rows), kept in step with `vars`.
  const [origin, setOrigin] = useState<(string | undefined)[]>(() => (initial.variables ?? []).map((v) => v.key))
  const added = useRef(false)
  const list = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!added.current) return
    added.current = false
    list.current?.querySelector<HTMLElement>('[data-var]:last-child input')?.focus()
  }, [vars.length])

  const put = (i: number, v: Variable) => setVars(vars.map((x, j) => (j === i ? v : x)))
  const keys = vars.map((v) => v.key)
  const problem = (v: Variable, i: number) =>
    !KEY.test(v.key) ? t('dashboard.var_key_hint') : keys.indexOf(v.key) !== i ? t('dashboard.var_key_taken') : null
  const valid = vars.every((v, i) => !problem(v, i) && (v.kind === 'date_range' || (v.collection && v.field)))

  const add = (kind: Variable['kind']) => {
    added.current = true
    const n = vars.length + 1
    const c = all[0]
    setOrigin([...origin, undefined])
    setVars([
      ...vars,
      kind === 'date_range'
        ? { key: keys.includes('period') ? `period_${n}` : 'period', label: {}, kind, default: '30d' }
        : { key: `choice_${n}`, label: {}, kind, collection: c?.name ?? '', field: c?.fields.find((f) => f.type === 'string' && !f.translations)?.name ?? '' },
    ])
  }

  return (
    <Dialog
      open
      wide
      onClose={onClose}
      title={t('dashboard.settings')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button
            disabled={!valid}
            onClick={() => {
              const renamed: Record<string, string | null> = Object.fromEntries((initial.variables ?? []).map((v) => [v.key, null]))
              origin.forEach((o, i) => { if (o) renamed[o] = vars[i].key })
              onSave({ name, variables: vars, renamed })
            }}
          >
            {t('model.save')}
          </Button>
        </>
      }
    >
      <div className="space-y-6">
        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('dashboard.name_ar')}><Input dir="rtl" value={name.ar ?? ''} onChange={(e) => setName({ ...name, ar: e.target.value })} /></FormRow>
          <FormRow label={t('dashboard.name_en')}><Input dir="ltr" value={name.en ?? ''} onChange={(e) => setName({ ...name, en: e.target.value })} /></FormRow>
        </div>

        <section className="space-y-3">
          <div>
            <h3 className="text-sm font-semibold">{t('dashboard.variables')}</h3>
            <p className="mt-0.5 text-xs text-muted-foreground">{t('dashboard.variables_hint')}</p>
          </div>
          <div ref={list} className="space-y-3">
            {vars.map((v, i) => {
              const c = v.kind === 'choice' ? all.find((x) => x.name === v.collection) : undefined
              const err = problem(v, i)
              return (
                <div key={i} data-var className="rounded-lg border p-4">
                  <div className="mb-3 flex items-center gap-2 text-sm font-medium">
                    {v.kind === 'date_range' ? <CalendarRange className="size-4 text-muted-foreground" /> : <ListFilter className="size-4 text-muted-foreground" />}
                    {t(`dashboard.var_kinds.${v.kind}`)}
                    <Button variant="ghost" size="icon" className="ms-auto" aria-label={t('dashboard.remove_variable')} onClick={() => {
                      setVars(vars.filter((_, j) => j !== i))
                      setOrigin(origin.filter((_, j) => j !== i))
                    }}><Trash2 /></Button>
                  </div>
                  <div className="grid gap-4 sm:grid-cols-3">
                    <FormRow label={t('dashboard.var_key')} error={err ?? undefined}>
                      <Input dir="ltr" className="font-mono" value={v.key} onChange={(e) => put(i, { ...v, key: e.target.value.toLowerCase() })} />
                    </FormRow>
                    <FormRow label={t('dashboard.label_ar')}><Input dir="rtl" value={v.label.ar ?? ''} onChange={(e) => put(i, { ...v, label: { ...v.label, ar: e.target.value } })} /></FormRow>
                    <FormRow label={t('dashboard.label_en')}><Input dir="ltr" value={v.label.en ?? ''} onChange={(e) => put(i, { ...v, label: { ...v.label, en: e.target.value } })} /></FormRow>
                    {v.kind === 'date_range' ? (
                      <FormRow label={t('dashboard.default_value')}>
                        <Select value={typeof v.default === 'string' ? v.default : ''} onChange={(e) => put(i, { ...v, default: (e.target.value || null) as typeof v.default })}>
                          <option value="">{t('dashboard.range.all')}</option>
                          {PRESETS.map((p) => <option key={p} value={p}>{t(`dashboard.range.${p}`)}</option>)}
                        </Select>
                      </FormRow>
                    ) : (
                      <>
                        <FormRow label={t('nav.collections')}>
                          <Select value={v.collection} onChange={(e) => put(i, { ...v, collection: e.target.value, field: '' })}>
                            {all.map((x) => <option key={x.name} value={x.name}>{collectionLabel(x, locale)}</option>)}
                          </Select>
                        </FormRow>
                        <FormRow label={t('dashboard.field')}>
                          <Select value={v.field} onChange={(e) => put(i, { ...v, field: e.target.value })}>
                            <option value="" disabled>—</option>
                            {(c?.fields ?? []).filter((f) => !['alias', 'json', 'encrypted'].includes(f.type) && !f.translations).map((f) => (
                              <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>
                            ))}
                          </Select>
                        </FormRow>
                      </>
                    )}
                  </div>
                </div>
              )
            })}
          </div>
          <div className="flex flex-wrap gap-2">
            <Button variant="outline" size="sm" disabled={vars.length >= 8} onClick={() => add('date_range')}><Plus />{t('dashboard.add_range')}</Button>
            <Button variant="outline" size="sm" disabled={vars.length >= 8 || !all.length} onClick={() => add('choice')}><Plus />{t('dashboard.add_choice')}</Button>
          </div>
        </section>
      </div>
    </Dialog>
  )
}

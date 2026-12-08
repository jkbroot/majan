import { useQuery } from '@tanstack/react-query'
import { CalendarRange, ListFilter, RotateCcw } from 'lucide-react'
import { type ReactNode, useId } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Input, Select } from '@/components/ui/input'
import { api } from '@/lib/api'
import { fieldLabel } from '@/lib/schema'
import type { Collection } from '@/lib/types'

import { useGroupNames } from './widget'
import { pickLabel, PRESETS, type RangeValue, type Values, type Variable } from './types'

/** Controls for the dashboard's variables; each change filters the widgets bound to it. */
export function VariableBar({ vars, values, all, onChange, onReset, changed }: {
  vars: Variable[]
  values: Values
  all: Collection[]
  onChange: (key: string, value: Values[string]) => void
  onReset: () => void
  changed: boolean
}) {
  const { t } = useTranslation()
  if (!vars.length) return null
  return (
    <div className="mb-5 flex flex-wrap items-end gap-x-4 gap-y-3">
      {vars.map((v) =>
        v.kind === 'date_range' ? (
          <RangeControl key={v.key} v={v} value={(values[v.key] ?? null) as RangeValue | null} onChange={(x) => onChange(v.key, x)} />
        ) : (
          <ChoiceControl key={v.key} v={v} value={(values[v.key] ?? null) as string | null} all={all} onChange={(x) => onChange(v.key, x)} />
        ),
      )}
      {changed && (
        <Button variant="ghost" size="sm" className="ms-auto" onClick={onReset}>
          <RotateCcw />{t('dashboard.reset_filters')}
        </Button>
      )}
    </div>
  )
}

function Field({ label, icon: Icon, id, children }: { label: string; icon: typeof ListFilter; id: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <label htmlFor={id} className="flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
        <Icon className="size-3.5" />{label}
      </label>
      {children}
    </div>
  )
}

function RangeControl({ v, value, onChange }: { v: Variable; value: RangeValue | null; onChange: (x: RangeValue | null) => void }) {
  const { t, i18n } = useTranslation()
  const id = useId()
  const custom = value !== null && typeof value === 'object'
  const mode = value === null ? '' : custom ? 'custom' : value
  return (
    <Field label={pickLabel(v.label, i18n.resolvedLanguage ?? 'ar', v.key)} icon={CalendarRange} id={id}>
      <div className="flex flex-wrap items-center gap-2">
        <Select
          id={id}
          className="h-9 w-44"
          value={mode}
          onChange={(e) => {
            const m = e.target.value
            onChange(m === '' ? null : m === 'custom' ? { from: undefined, to: undefined } : (m as RangeValue))
          }}
        >
          <option value="">{t('dashboard.range.all')}</option>
          {PRESETS.map((p) => <option key={p} value={p}>{t(`dashboard.range.${p}`)}</option>)}
          <option value="custom">{t('dashboard.range.custom')}</option>
        </Select>
        {custom && (
          <>
            <Input type="date" className="h-9 w-40" aria-label={t('dashboard.range.from')} value={value.from ?? ''} max={value.to} onChange={(e) => onChange({ ...value, from: e.target.value || undefined })} />
            <span className="text-muted-foreground" aria-hidden>–</span>
            <Input type="date" className="h-9 w-40" aria-label={t('dashboard.range.to')} value={value.to ?? ''} min={value.from} onChange={(e) => onChange({ ...value, to: e.target.value || undefined })} />
          </>
        )}
      </div>
    </Field>
  )
}

function ChoiceControl({ v, value, all, onChange }: { v: Extract<Variable, { kind: 'choice' }>; value: string | null; all: Collection[]; onChange: (x: string | null) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const id = useId()
  const c = all.find((x) => x.name === v.collection)
  const f = c?.fields.find((x) => x.name === v.field)
  // The values the viewer can read, most used first.
  const options = useQuery({
    queryKey: ['insight-values', v.collection, v.field],
    queryFn: () =>
      api
        .post<{ data: { label: string | null; value: number }[] }>('/admin/insights/query', { collection: v.collection, aggregate: 'count', group_by: v.field, limit: 200 })
        .then((r) => r.data.filter((p) => p.label !== null).sort((a, b) => Number(b.value) - Number(a.value))),
    staleTime: 60_000,
  })
  const label = pickLabel(v.label, locale, f ? fieldLabel(f, locale) : v.key)
  const points = options.data
  const name = useGroupNames({ collection: v.collection, aggregate: 'count', group_by: v.field }, c, all, points)
  const list = (points ?? []).map((p) => p.label as string)
  return (
    <Field label={label} icon={ListFilter} id={id}>
      <Select id={id} className="h-9 w-48" value={value ?? ''} onChange={(e) => onChange(e.target.value || null)} disabled={options.isLoading}>
        <option value="">{t('dashboard.choice_all')}</option>
        {value && !list.includes(value) && <option value={value}>{name(value)}</option>}
        {list.map((o) => <option key={o} value={o}>{name(o)}</option>)}
      </Select>
    </Field>
  )
}

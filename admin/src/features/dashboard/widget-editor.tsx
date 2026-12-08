import { AlignLeft, BarChart3, Gauge, Hash, LineChart, List, ListFilter, PieChart, Table2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Checkbox, FormRow, Input, Select, Textarea } from '@/components/ui/input'
import { type FilterJson, fromFilter } from '@/features/content/bookmarks/bookmarks'
import { FilterSheet } from '@/features/content/bookmarks/filter-sheet'
import { FieldListPicker } from '@/features/model/field-list-picker'
import { cn } from '@/lib/cn'
import { collectionLabel, fieldLabel } from '@/lib/schema'
import type { Collection, Field } from '@/lib/types'

import { type Aggregate, KINDS, pickLabel, type TimeBucket, type Variable, type WidgetDef, type WidgetKind } from './types'

const ICON: Record<WidgetKind, typeof Hash> = {
  metric: Hash, progress: Gauge, line: LineChart, bar: BarChart3, pie: PieChart, table: Table2, list: List, text: AlignLeft,
}
const SYSTEM: Field[] = [
  { name: 'id', type: 'big_integer' },
  { name: 'created_at', type: 'date_time' },
  { name: 'updated_at', type: 'date_time' },
]
const NUMERIC = ['integer', 'big_integer', 'decimal']
const DATES = ['date', 'date_time']
const WIDTHS = [3, 4, 6, 8, 12]

/** Columns a widget can name: no aliases, json or encrypted values. */
function plainFields(c: Collection | undefined): Field[] {
  if (!c) return []
  return [...c.fields.filter((f) => !['alias', 'json', 'encrypted'].includes(f.type)), ...SYSTEM]
}

/** Bindings a widget on `collection` starts with: ranges on its creation date, choices on the same field. */
export function autoBind(collection: string, vars: Variable[]): Record<string, string> | undefined {
  const bind: Record<string, string> = {}
  for (const v of vars) {
    if (v.kind === 'date_range') bind[v.key] = 'created_at'
    else if (v.collection === collection) bind[v.key] = v.field
  }
  return Object.keys(bind).length ? bind : undefined
}

/** Sizes and the default query for a newly picked kind. */
export function blankWidget(kind: WidgetKind, collection: string, vars: Variable[] = []): WidgetDef {
  const w = kind === 'metric' || kind === 'progress' || kind === 'text' ? 3 : kind === 'line' ? 12 : 6
  const h = kind === 'metric' || kind === 'progress' ? 3 : kind === 'text' ? 3 : 6
  const base: WidgetDef = { kind, title: {}, x: 0, y: 0, w, h }
  if (kind === 'text') return { ...base, text: {} }
  base.bind = autoBind(collection, vars)
  const query = { collection, aggregate: 'count' as Aggregate, ...(kind === 'line' ? { time_bucket: 'month' as TimeBucket } : {}) }
  if (kind === 'list') return { ...base, query, list: { fields: [], sort: '-created_at', limit: 5 } }
  if (kind === 'progress') return { ...base, query, display: { goal: 100 } }
  return { ...base, query }
}

export function WidgetEditor({ initial, isNew, vars, all, onSave, onClose }: {
  initial: WidgetDef
  isNew: boolean
  vars: Variable[]
  all: Collection[]
  onSave: (w: WidgetDef) => void
  onClose: () => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [w, setW] = useState<WidgetDef>(initial)
  const [filtering, setFiltering] = useState(false)
  const set = (patch: Partial<WidgetDef>) => setW((x) => ({ ...x, ...patch }))
  const q = w.query
  const c = all.find((x) => x.name === q?.collection)
  const fields = plainFields(c)
  const label = (f: Field) => (f.name === 'id' ? 'ID' : SYSTEM.includes(f) ? t(`dashboard.system.${f.name}`) : fieldLabel(f, locale))
  const numeric = fields.filter((f) => NUMERIC.includes(f.type) && !f.relation && f.name !== 'id')
  const dates = fields.filter((f) => DATES.includes(f.type))
  const groupable = fields.filter((f) => ['string', 'boolean', 'integer', 'big_integer', 'uuid'].includes(f.type) && !f.translations && f.name !== 'id' && f.relation?.collection !== 'majan_files')
  const setQuery = (patch: Partial<NonNullable<WidgetDef['query']>>) => q && set({ query: { ...q, ...patch } })
  const display = w.display ?? {}
  const setDisplay = (patch: Partial<NonNullable<WidgetDef['display']>>) => set({ display: { ...display, ...patch } })
  const conditions = q?.filter ? fromFilter(q.filter as FilterJson)?.length ?? 1 : 0
  const datedBinding = Object.keys(w.bind ?? {}).some((k) => vars.find((v) => v.key === k)?.kind === 'date_range')

  const pickKind = (kind: WidgetKind) => {
    if (kind === w.kind) return
    const fresh = blankWidget(kind, q?.collection ?? all[0]?.name ?? '', vars)
    // Keep what still fits: titles, size where sensible, the query and bindings.
    setW({
      ...fresh,
      title: w.title,
      query: kind === 'text' ? undefined : fresh.query && q ? { ...fresh.query, aggregate: q.aggregate, field: q.field, filter: q.filter } : fresh.query,
      bind: kind === 'text' ? undefined : w.kind === 'text' ? fresh.bind : w.bind,
    })
  }
  const missing =
    (w.kind !== 'text' && !q?.collection) ||
    (q && q.aggregate !== 'count' && !q.field) ||
    (w.kind === 'list' && !w.list?.fields.length) ||
    (w.kind === 'progress' && !(display.goal && display.goal > 0))

  return (
    <Dialog
      open
      wide
      onClose={onClose}
      title={isNew ? t('dashboard.add_widget') : t('dashboard.edit_widget')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!!missing} onClick={() => onSave(clean(w))}>{t('model.save')}</Button>
        </>
      }
    >
      <div className="space-y-6">
        <div role="radiogroup" aria-label={t('dashboard.widget_type')} className="grid grid-cols-4 gap-2 sm:grid-cols-8">
          {KINDS.map((k) => {
            const Icon = ICON[k]
            return (
              <button
                key={k}
                type="button"
                role="radio"
                aria-checked={w.kind === k}
                onClick={() => pickKind(k)}
                className={cn(
                  'flex flex-col items-center gap-1.5 rounded-lg border px-2 py-2.5 text-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                  w.kind === k ? 'border-primary bg-primary/10 text-foreground' : 'text-muted-foreground hover:bg-muted hover:text-foreground',
                )}
              >
                <Icon className="size-4" />
                {t(`dashboard.kinds.${k}`)}
              </button>
            )
          })}
        </div>

        <Section title={t('dashboard.section.title')}>
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('dashboard.title_ar')}><Input dir="rtl" value={w.title.ar ?? ''} onChange={(e) => set({ title: { ...w.title, ar: e.target.value } })} /></FormRow>
            <FormRow label={t('dashboard.title_en')}><Input dir="ltr" value={w.title.en ?? ''} onChange={(e) => set({ title: { ...w.title, en: e.target.value } })} /></FormRow>
          </div>
        </Section>

        {w.kind === 'text' ? (
          <Section title={t('dashboard.section.note')}>
            <div className="grid gap-4 sm:grid-cols-2">
              <FormRow label="العربية" hint={t('dashboard.markdown_hint')}><Textarea dir="rtl" rows={6} value={w.text?.ar ?? ''} onChange={(e) => set({ text: { ...w.text, ar: e.target.value } })} /></FormRow>
              <FormRow label="English"><Textarea dir="ltr" rows={6} value={w.text?.en ?? ''} onChange={(e) => set({ text: { ...w.text, en: e.target.value } })} /></FormRow>
            </div>
          </Section>
        ) : q && (
          <Section title={t('dashboard.section.data')}>
            <div className="grid gap-4 sm:grid-cols-2">
              <FormRow label={t('nav.collections')}>
                <Select value={q.collection} onChange={(e) => set({ query: { collection: e.target.value, aggregate: 'count', time_bucket: q.time_bucket }, bind: autoBind(e.target.value, vars), list: w.list && { ...w.list, fields: [] } })}>
                  {all.map((x) => <option key={x.name} value={x.name}>{collectionLabel(x, locale)}</option>)}
                </Select>
              </FormRow>
              {w.kind !== 'list' && (
                <FormRow label={t('dashboard.aggregate')}>
                  <div className="flex gap-2">
                    <Select
                      className="w-36 shrink-0"
                      value={q.aggregate}
                      onChange={(e) => {
                        const a = e.target.value as Aggregate
                        const pool = a === 'min' || a === 'max' ? [...numeric, ...dates] : numeric
                        setQuery({ aggregate: a, field: a === 'count' ? null : pool.some((f) => f.name === q.field) ? q.field : pool[0]?.name ?? null })
                      }}
                    >
                      {(['count', 'sum', 'avg', 'min', 'max'] as Aggregate[]).map((a) => (
                        <option key={a} value={a} disabled={a !== 'count' && !numeric.length && !((a === 'min' || a === 'max') && dates.length)}>{t(`dashboard.agg.${a}`)}</option>
                      ))}
                    </Select>
                    {q.aggregate !== 'count' && (
                      <Select className="min-w-0 flex-1" value={q.field ?? ''} onChange={(e) => setQuery({ field: e.target.value })} aria-label={t('dashboard.field')}>
                        {(q.aggregate === 'min' || q.aggregate === 'max' ? [...numeric, ...dates] : numeric).map((f) => <option key={f.name} value={f.name}>{label(f)}</option>)}
                      </Select>
                    )}
                  </div>
                </FormRow>
              )}
              {w.kind === 'line' && (
                <>
                  <FormRow label={t('dashboard.date_field')}>
                    <Select value={q.date_field ?? 'created_at'} onChange={(e) => setQuery({ date_field: e.target.value === 'created_at' ? null : e.target.value })}>
                      {dates.map((f) => <option key={f.name} value={f.name}>{label(f)}</option>)}
                    </Select>
                  </FormRow>
                  <FormRow label={t('dashboard.bucket')}>
                    <Select value={q.time_bucket ?? 'month'} onChange={(e) => setQuery({ time_bucket: e.target.value as TimeBucket })}>
                      {(['hour', 'day', 'week', 'month', 'year'] as TimeBucket[]).map((b) => <option key={b} value={b}>{t(`dashboard.buckets.${b}`)}</option>)}
                    </Select>
                  </FormRow>
                </>
              )}
              {(w.kind === 'bar' || w.kind === 'pie' || w.kind === 'table') && (
                <>
                  <FormRow label={t('dashboard.group_by')}>
                    <Select value={q.group_by ?? ''} onChange={(e) => setQuery({ group_by: e.target.value || null, time_bucket: null })}>
                      <option value="">—</option>
                      {groupable.map((f) => <option key={f.name} value={f.name}>{label(f)}</option>)}
                    </Select>
                  </FormRow>
                  <FormRow label={t('dashboard.max_groups')}>
                    <Input type="number" min={1} max={500} value={q.limit ?? 12} onChange={(e) => setQuery({ limit: Math.max(1, Math.min(500, Number(e.target.value) || 12)) })} />
                  </FormRow>
                </>
              )}
              {w.kind === 'list' && w.list && (
                <>
                  <FormRow label={t('dashboard.list_fields')} className="sm:col-span-2">
                    <FieldListPicker
                      choices={fields.map((f) => ({ name: f.name, label: label(f) }))}
                      value={w.list.fields}
                      max={6}
                      onChange={(next) => w.list && set({ list: { ...w.list, fields: next } })}
                    />
                  </FormRow>
                  <FormRow label={t('dashboard.sort')}>
                    <div className="flex gap-2">
                      <Select className="min-w-0 flex-1" value={(w.list.sort ?? '').replace(/^-/, '')} onChange={(e) => w.list && set({ list: { ...w.list, sort: e.target.value ? `${w.list.sort?.startsWith('-') ? '-' : ''}${e.target.value}` : undefined } })}>
                        <option value="">—</option>
                        {fields.map((f) => <option key={f.name} value={f.name}>{label(f)}</option>)}
                      </Select>
                      <Select className="w-36 shrink-0" value={w.list.sort?.startsWith('-') ? 'desc' : 'asc'} disabled={!w.list.sort} onChange={(e) => w.list?.sort && set({ list: { ...w.list, sort: `${e.target.value === 'desc' ? '-' : ''}${w.list.sort.replace(/^-/, '')}` } })} aria-label={t('dashboard.direction')}>
                        <option value="desc">{t('dashboard.desc')}</option>
                        <option value="asc">{t('dashboard.asc')}</option>
                      </Select>
                    </div>
                  </FormRow>
                  <FormRow label={t('dashboard.items_shown')}>
                    <Input type="number" min={1} max={50} value={w.list.limit} onChange={(e) => w.list && set({ list: { ...w.list, limit: Math.max(1, Math.min(50, Number(e.target.value) || 5)) } })} />
                  </FormRow>
                </>
              )}
              <FormRow label={t('dashboard.filter')} className="sm:col-span-2">
                <div className="flex items-center gap-2">
                  <Button variant="outline" size="sm" onClick={() => setFiltering(true)} disabled={!c}>
                    <ListFilter />{conditions ? t('dashboard.conditions', { count: conditions }) : t('dashboard.add_filter')}
                  </Button>
                  {conditions > 0 && <Button variant="ghost" size="sm" onClick={() => setQuery({ filter: null })}>{t('dashboard.clear')}</Button>}
                </div>
              </FormRow>
            </div>
          </Section>
        )}

        {q && vars.length > 0 && (
          <Section title={t('dashboard.section.variables')} hint={t('dashboard.bind_hint')}>
            <div className="grid gap-4 sm:grid-cols-2">
              {vars.map((v) => {
                const pool = v.kind === 'date_range' ? dates : fields.filter((f) => !f.translations && !DATES.includes(f.type) && f.relation?.collection !== 'majan_files')
                return (
                  <FormRow key={v.key} label={pickLabel(v.label, locale, v.key)}>
                    <Select
                      value={w.bind?.[v.key] ?? ''}
                      onChange={(e) => {
                        const bind = { ...w.bind }
                        if (e.target.value) bind[v.key] = e.target.value
                        else delete bind[v.key]
                        set({ bind })
                      }}
                    >
                      <option value="">{t('dashboard.not_bound')}</option>
                      {pool.map((f) => <option key={f.name} value={f.name}>{label(f)}</option>)}
                    </Select>
                  </FormRow>
                )
              })}
            </div>
          </Section>
        )}

        {(w.kind === 'metric' || w.kind === 'progress') && (
          <Section title={t('dashboard.section.display')}>
            <div className="grid gap-4 sm:grid-cols-3">
              <FormRow label={t('dashboard.prefix')}><Input value={display.prefix ?? ''} onChange={(e) => setDisplay({ prefix: e.target.value || undefined })} /></FormRow>
              <FormRow label={t('dashboard.suffix')}><Input value={display.suffix ?? ''} onChange={(e) => setDisplay({ suffix: e.target.value || undefined })} /></FormRow>
              {w.kind === 'progress' && (
                <FormRow label={t('dashboard.goal')}>
                  <Input type="number" min={0} step="any" value={display.goal ?? ''} onChange={(e) => setDisplay({ goal: e.target.value === '' ? undefined : Number(e.target.value) })} />
                </FormRow>
              )}
            </div>
            {w.kind === 'metric' && (
              <div className="mt-4 space-y-1">
                <Checkbox label={t('dashboard.compare')} checked={!!display.compare} disabled={!datedBinding} onChange={(e) => setDisplay({ compare: e.target.checked || undefined })} />
                {!datedBinding && <p className="text-xs text-muted-foreground">{t('dashboard.compare_needs_range')}</p>}
              </div>
            )}
          </Section>
        )}

        <Section title={t('dashboard.section.size')}>
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('dashboard.width')}>
              <Select value={w.w} onChange={(e) => set({ w: Number(e.target.value) })}>
                {WIDTHS.map((n) => <option key={n} value={n}>{t(`dashboard.widths.${n}`)}</option>)}
              </Select>
            </FormRow>
            <FormRow label={t('dashboard.height')}>
              <Select value={w.h} onChange={(e) => set({ h: Number(e.target.value) })}>
                {[2, 3, 4, 6, 8, 10].map((n) => <option key={n} value={n}>{t('dashboard.rows', { count: n })}</option>)}
              </Select>
            </FormRow>
          </div>
        </Section>
      </div>

      {c && q && (
        <FilterSheet
          open={filtering}
          onClose={() => setFiltering(false)}
          collection={c}
          filter={(q.filter ?? null) as FilterJson | null}
          locale={locale}
          onApply={(f) => {
            setQuery({ filter: f })
            setFiltering(false)
          }}
        />
      )}
    </Dialog>
  )
}

function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="space-y-3">
      <div>
        <h3 className="text-sm font-semibold">{title}</h3>
        {hint && <p className="mt-0.5 text-xs text-muted-foreground">{hint}</p>}
      </div>
      {children}
    </section>
  )
}

/** Drops empty parts so stored widgets stay small. */
function clean(w: WidgetDef): WidgetDef {
  const out: WidgetDef = { ...w, title: Object.fromEntries(Object.entries(w.title).filter(([, v]) => v.trim())) }
  if (out.text) out.text = Object.fromEntries(Object.entries(out.text).filter(([, v]) => v.trim()))
  if (out.bind && !Object.keys(out.bind).length) delete out.bind
  if (out.display) {
    const d = Object.fromEntries(Object.entries(out.display).filter(([, v]) => v !== undefined && v !== '' && v !== false))
    if (Object.keys(d).length) out.display = d
    else delete out.display
  }
  if (out.query) out.query = Object.fromEntries(Object.entries(out.query).filter(([, v]) => v !== null && v !== undefined && v !== '')) as NonNullable<WidgetDef['query']>
  return out
}

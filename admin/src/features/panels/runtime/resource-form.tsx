// The create / edit screen of an app panel resource. The builder's layout
// (tabs, sections, columns, spans, hints, conditions) drives the admin's own
// field editors. Read-only, hidden and conditional fields are presentation:
// the server still checks every write against the viewer's policies.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowRight, Check, ChevronDown, Plus, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { FieldInput } from '@/features/content/field-input'
import { toPayload } from '@/features/content/item-page'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { applyState, fieldState, holds } from '@/lib/form'
import { useItemLabel, viewOf } from '@/lib/display'
import { collectionLabel } from '@/lib/schema'
import type { Collection, Field, Row } from '@/lib/types'

import { type FormField, type FormTab, pick, type Resource } from '../types'

type Values = Record<string, unknown>

/** The builder's tabs, or one section with the model's form for app users, or every visible field. */
export function formOf(r: Resource, c: Collection): FormTab[] {
  const tabs = (r.form?.tabs ?? [])
    .map((t) => ({ ...t, sections: t.sections.map((s) => ({ ...s, fields: s.fields.filter((f) => c.fields.some((x) => x.name === f.field)) })).filter((s) => s.fields.length) }))
    .filter((t) => t.sections.length)
  if (tabs.length) return tabs
  const model = (viewOf(c, 'app')?.form ?? []).map((n) => c.fields.find((f) => f.name === n)).filter((f): f is Field => !!f)
  const fields = model.length ? model : c.fields.filter((f) => !f.meta?.hidden)
  return [{ sections: [{ columns: 2, fields: fields.map((f) => ({ field: f.name, span: f.meta?.width === 'half' ? 1 : undefined })) }] }]
}

export { holds }

const COLS: Record<number, string> = { 1: 'sm:grid-cols-1', 2: 'sm:grid-cols-2', 3: 'sm:grid-cols-3', 4: 'sm:grid-cols-4' }
const SPAN: Record<number, string> = { 1: 'sm:col-span-1', 2: 'sm:col-span-2', 3: 'sm:col-span-3', 4: 'sm:col-span-4' }

/** The field as its editor should see it: the builder's label and hint, and read-only when locked. */
function effective(f: Field, ff: FormField, locked: boolean): Field {
  const meta = { ...(f.meta ?? {}) }
  if (ff.label && Object.keys(ff.label).length) meta.labels = { ...meta.labels, ...ff.label }
  if (ff.hint && Object.keys(ff.hint).length) meta.notes = { ...meta.notes, ...ff.hint }
  meta.readonly = !!(meta.readonly || ff.readonly || locked)
  meta.width = 'full'
  return { ...f, meta }
}

export function ResourceForm({ resource: r, all, id, onDone, onCreated, onBack, preview }: {
  resource: Resource
  /** The builder's live preview: no navigation and no saving. */
  preview?: boolean
  all: Collection[]
  /** An item id, or `new`. */
  id: string
  onDone: () => void
  onCreated: (id: number, again: boolean) => void
  onBack: () => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const itemName = useItemLabel()
  const qc = useQueryClient()
  const isNew = id === 'new'
  const c = all.find((x) => x.name === r.collection)
  const actions = r.actions ?? { create: true, update: true, delete: true }
  const tabs = useMemo(() => (c ? formOf(r, c) : []), [r, c])
  const [tab, setTab] = useState(0)
  const [values, setValues] = useState<Values>({})
  const [closed, setClosed] = useState<Record<string, boolean>>({})
  const [savedAt, setSavedAt] = useState<number | null>(null)

  const formFields = useMemo(() => tabs.flatMap((x) => x.sections.flatMap((s) => s.fields)), [tabs])
  const used = useMemo(() => (c ? formFields.map((ff) => c.fields.find((f) => f.name === ff.field)).filter((f): f is Field => !!f) : []), [c, formFields])
  const select = useMemo(() => ['*', ...used.filter((f) => f.relation && all.some((x) => x.name === f.relation!.collection)).map((f) => `${f.name}.*`)].join(','), [used, all])

  const item = useQuery({
    queryKey: ['item', r.collection, id, select],
    queryFn: () => api.get<{ data: Row }>(`/admin/items/${r.collection}/${id}`, { fields: select }).then((res) => res.data),
    enabled: !isNew && !!c,
  })

  useEffect(() => {
    if (isNew) {
      const defaults: Values = {}
      for (const f of used) if (f.default !== null && f.default !== undefined) defaults[f.name] = f.default
      setValues(defaults)
    } else if (item.data) setValues(item.data)
  }, [isNew, item.data, used])

  const readOnly = !isNew && !actions.update
  // The builder's rules first, then the field's own conditions from the data model.
  const stateOf = (name: string) => {
    const f = c?.fields.find((x) => x.name === name)
    return f ? fieldState(f, values) : { hidden: false, readonly: false, required: false }
  }
  const visible = (ff: FormField) =>
    !(isNew ? ff.hidden_on_create : ff.hidden_on_edit) && (!ff.when || holds(ff.when, values)) && !stateOf(ff.field).hidden
  const writable = used.filter((f) => {
    const ff = formFields.find((x) => x.field === f.name)!
    return visible(ff) && !ff.readonly && !(ff.locked && !isNew) && !readOnly && !stateOf(f.name).readonly
  })
  const payload = toPayload(writable, values, isNew ? null : (item.data ?? null))
  const dirty = isNew || Object.keys(payload).length > 0

  const save = useMutation({
    mutationFn: (again: boolean) =>
      (isNew ? api.post<{ data: Row }>(`/admin/items/${r.collection}`, payload) : api.patch<{ data: Row }>(`/admin/items/${r.collection}/${id}`, payload)).then((res) => ({ res, again })),
    onSuccess: async ({ res, again }) => {
      await qc.invalidateQueries({ queryKey: ['items', r.collection] })
      await qc.invalidateQueries({ queryKey: ['panel-widget'] })
      if (isNew) {
        if (again) setValues({})
        onCreated(res.data.id, again)
      } else {
        await qc.invalidateQueries({ queryKey: ['item', r.collection, id] })
        setSavedAt(Date.now())
      }
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/items/${r.collection}/${id}`),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['items', r.collection] })
      onDone()
    },
  })

  if (!c || (!isNew && item.isLoading)) return <Skeleton className="h-96" />
  if (item.error) return <ErrorNote>{item.error instanceof ApiError ? item.error.message : String(item.error)}</ErrorNote>
  const error = save.error ?? remove.error
  const errorField = error instanceof ApiError ? /field `([a-z0-9_]+)`/.exec(error.message)?.[1] : undefined
  const plural = pick(r.label, locale, collectionLabel(c, locale))
  const singular = pick(r.singular, locale, plural)
  const current = tabs[Math.min(tab, tabs.length - 1)]
  const showTabs = tabs.length > 1 || !!(tabs[0]?.label && Object.keys(tabs[0].label).length)

  return (
    <div className="mx-auto max-w-5xl">
      {!preview && <button type="button" onClick={onBack} className="mb-3 inline-flex cursor-pointer items-center gap-1.5 text-sm text-muted-foreground hover:text-foreground">
        <ArrowRight className="size-4 ltr:rotate-180" />{plural}
      </button>}
      <div className="mb-5 flex flex-wrap items-end justify-between gap-4">
        <div>
          <h1 className="text-xl font-semibold tracking-tight">{isNew ? t('app_panel.new_item', { name: singular }) : itemName(c, values).title}</h1>
          {!isNew && <p className="mt-1 text-sm text-muted-foreground tabular-nums">{singular} · #{id}</p>}
        </div>
        {!preview && <div className="flex flex-wrap items-center gap-2">
          {!isNew && actions.delete && (
            <Button variant="outline" disabled={remove.isPending} onClick={() => void ask(t('app_panel.delete_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
              <Trash2 />{t('app_panel.delete')}
            </Button>
          )}
          {isNew && (
            <Button variant="outline" disabled={save.isPending} onClick={() => save.mutate(true)}>
              <Plus />{t('app_panel.create_another')}
            </Button>
          )}
          {!readOnly && (
            <Button disabled={!dirty || save.isPending} onClick={() => save.mutate(false)}>
              {savedAt && !dirty ? <Check /> : null}
              {save.isPending ? t('app_panel.saving') : isNew ? t('app_panel.create') : savedAt && !dirty ? t('app_panel.saved') : t('app_panel.save')}
            </Button>
          )}
        </div>}
      </div>
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      {showTabs && (
        <div role="tablist" className="mb-4 flex gap-1 overflow-x-auto border-b">
          {tabs.map((x, i) => (
            <button key={i} role="tab" type="button" aria-selected={i === tab} onClick={() => setTab(i)}
              className={cn('-mb-px shrink-0 cursor-pointer border-b-2 px-3 py-2 text-sm', i === tab ? 'border-primary font-medium' : 'border-transparent text-muted-foreground hover:text-foreground')}>
              {pick(x.label, locale, `${i + 1}`)}
            </button>
          ))}
        </div>
      )}
      <div className="space-y-5">
        {current?.sections.map((s, si) => {
          const shown = s.fields.filter(visible)
          if (!shown.length) return null
          const key = `${tab}-${si}`
          const isClosed = closed[key] ?? !!s.collapsed
          const heading = pick(s.label, locale)
          return (
            <Card key={key} className="overflow-visible">
              {heading && (
                <button type="button" onClick={() => setClosed({ ...closed, [key]: !isClosed })} className="flex w-full cursor-pointer items-start justify-between gap-3 border-b px-6 py-4 text-start">
                  <span>
                    <span className="block text-sm font-semibold">{heading}</span>
                    {pick(s.description, locale) && <span className="mt-0.5 block text-xs text-muted-foreground">{pick(s.description, locale)}</span>}
                  </span>
                  <ChevronDown className={cn('mt-0.5 size-4 text-muted-foreground transition-transform', isClosed && '-rotate-90 rtl:rotate-90')} />
                </button>
              )}
              {!isClosed && (
                <div className={cn('grid grid-cols-1 gap-x-5 gap-y-5 p-6', COLS[s.columns] ?? 'sm:grid-cols-2')}>
                  {shown.map((ff) => {
                    const f = c.fields.find((x) => x.name === ff.field)!
                    const span = ff.span && ff.span < s.columns ? SPAN[ff.span] : 'sm:col-span-full'
                    return (
                      <div key={ff.field} className={cn('min-w-0 [&>*]:col-span-1', span)}>
                        <FieldInput
                          field={applyState(effective(f, ff, readOnly || (!isNew && !!ff.locked)), stateOf(f.name))}
                          value={values[f.name]}
                          values={values}
                          error={errorField === f.name ? (error as ApiError).message : undefined}
                          onChange={(v) => setValues((prev) => ({ ...prev, [f.name]: v }))}
                        />
                      </div>
                    )
                  })}
                </div>
              )}
            </Card>
          )
        })}
      </div>
    </div>
  )
}

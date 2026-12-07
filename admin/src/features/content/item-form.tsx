// The item form: fields in their groups (sections, accordions, tabs) and
// under their conditions (hidden, read-only, required).
import { ChevronDown, PenLine } from 'lucide-react'
import { useState } from 'react'
import { Trans, useTranslation } from 'react-i18next'

import { ItemContext } from '@/features/extensions/extension-field'
import { cn } from '@/lib/cn'
import { applyState, type FieldGroup, fieldState, type Segment, segments } from '@/lib/form'
import { label } from '@/lib/schema'
import type { Collection, Field } from '@/lib/types'

import { FieldInput } from './field-input'

type Values = Record<string, unknown>

export function ItemForm({ collection, item = null, fields, values, onChange, errorField, errorMessage, busy, onFocusField, reveal }: {
  collection: Collection | undefined
  /** The item's id; null for a new item. */
  item?: string | number | null
  fields: Field[]
  values: Values
  onChange: (name: string, v: unknown) => void
  errorField?: string | null
  errorMessage?: string
  /** Fields others are editing right now, with their names (a warning, never a lock). */
  busy?: Record<string, string[]>
  /** Called with the field focus moved into. */
  onFocusField?: (name: string) => void
  /** A field to show: its accordion opens and its tab is picked (live preview clicks). */
  reveal?: string | null
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [closed, setClosed] = useState<Record<string, boolean>>({})
  const [tabOf, setTabOf] = useState<Record<number, string>>({})
  const title = (g: FieldGroup) => label(g.labels, locale, g.key)

  const grid = (list: Field[]) => {
    const shown = list.map((f) => ({ f, s: fieldState(f, values) })).filter(({ s }) => !s.hidden)
    if (!shown.length) return <p className="text-sm text-muted-foreground">{t('form.group_empty')}</p>
    return (
      <div className="grid grid-cols-2 gap-x-6 gap-y-5">
        {shown.map(({ f, s }) => (
          <FieldInput
            key={f.name}
            field={applyState(f, s)}
            value={values[f.name]}
            values={values}
            error={errorField === f.name ? errorMessage : undefined}
            onChange={(v) => onChange(f.name, v)}
            onFocus={onFocusField ? () => onFocusField(f.name) : undefined}
            notice={busy?.[f.name]?.length ? (
              <p role="status" className="flex items-center gap-1.5 text-xs text-warning">
                <PenLine className="size-3.5 shrink-0" />
                <Trans i18nKey="presence.editing_field" values={{ names: new Intl.ListFormat(locale, { style: 'short' }).format(busy[f.name]) }} components={{ b: <bdi /> }} />
              </p>
            ) : undefined}
          />
        ))}
      </div>
    )
  }
  // A group whose fields are all hidden right now is left out.
  const anyShown = (list: Field[]) => list.some((f) => !fieldState(f, values).hidden)
  const hasError = (list: Field[]) => list.some((f) => (!!errorField && f.name === errorField) || (!!reveal && f.name === reveal))

  const render = (seg: Segment, i: number) => {
    if (seg.kind === 'fields') return <div key={i}>{grid(seg.fields)}</div>
    if (seg.kind === 'group') {
      const g = seg.group
      if (!anyShown(seg.fields)) return null
      if (g.kind === 'accordion') {
        const open = hasError(seg.fields) || (closed[g.key] === undefined ? !!g.open : !closed[g.key])
        return (
          <section key={i} className="rounded-lg border">
            <button type="button" aria-expanded={open} onClick={() => setClosed({ ...closed, [g.key]: open })}
              className="flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 text-start text-sm font-semibold hover:bg-accent/50">
              {title(g)}
              <ChevronDown className={cn('size-4 text-muted-foreground transition-transform', !open && '-rotate-90 rtl:rotate-90')} />
            </button>
            {open && <div className="border-t p-4">{grid(seg.fields)}</div>}
          </section>
        )
      }
      return (
        <section key={i} className="space-y-4">
          <h3 className="border-b pb-2 text-sm font-semibold text-muted-foreground">{title(g)}</h3>
          {grid(seg.fields)}
        </section>
      )
    }
    const tabs = seg.tabs.filter((x) => anyShown(x.fields))
    if (!tabs.length) return null
    const withError = tabs.find((x) => hasError(x.fields))?.group.key
    const current = withError ?? (tabs.some((x) => x.group.key === tabOf[i]) ? tabOf[i] : tabs[0].group.key)
    const active = tabs.find((x) => x.group.key === current)!
    return (
      <section key={i} className="space-y-4">
        <div role="tablist" className="flex gap-1 overflow-x-auto border-b">
          {tabs.map((x) => (
            <button key={x.group.key} type="button" role="tab" aria-selected={x.group.key === current}
              onClick={() => setTabOf({ ...tabOf, [i]: x.group.key })}
              className={cn('-mb-px cursor-pointer whitespace-nowrap border-b-2 px-3 py-2 text-sm',
                x.group.key === current ? 'border-primary font-medium text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground')}>
              {title(x.group)}
            </button>
          ))}
        </div>
        <div role="tabpanel">{grid(active.fields)}</div>
      </section>
    )
  }

  return (
    <ItemContext.Provider value={collection ? { collection: collection.name, item } : null}>
      <div className="space-y-6">{segments(collection, fields).map(render)}</div>
    </ItemContext.Provider>
  )
}

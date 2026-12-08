// Interface picker and options form for the field settings. The options form
// is built from the catalog's option specs, so a new option in
// `interfaces.json` only needs its labels.
import { Plus, Puzzle, Trash2 } from 'lucide-react'
import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { FormRow, Input, Select, Textarea } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { EXT_PREFIX, extensionLabel, extensionRef, findExtension, interfaceRef, interfacesForField, useExtensions } from '@/features/extensions/use-extensions'
import { JsonField } from '@/features/flows/json-field'
import { cn } from '@/lib/cn'
import { type BlockType, type InterfaceDef, interfaceOf, interfacesFor, type Labels, optionsOf, type OptionSpec, type Subfield, type SubKind } from '@/lib/interfaces'
import { useCollections } from '@/lib/schema'
import type { Collection, Field } from '@/lib/types'

import { FieldListPicker } from './field-list-picker'
import { INTERFACE_ICONS } from './interface-icons'
import { displayChoices } from './presentation-editor'

export const CHOICE_IFACES = ['select', 'radio', 'buttons', 'checkboxes', 'tags']
const SUB_KINDS: SubKind[] = ['string', 'text', 'rich_text', 'number', 'boolean', 'date']

/** Choices without the rows left empty in the table. */
export const filledChoices = (f: Field) => (f.rules?.choices ?? []).filter((c) => c !== '' && c !== null && !Number.isNaN(c))

/** Rules and options an interface starts with when it is chosen. */
export function interfaceDefaults(id: string, field: Field): Partial<Pick<Field, 'rules'>> & { options?: Record<string, unknown> } {
  switch (id) {
    case 'slider':
      return { rules: { ...field.rules, min: field.rules?.min ?? 0, max: field.rules?.max ?? 100 } }
    case 'rating':
      return { rules: { ...field.rules, min: field.rules?.min ?? 0, max: field.rules?.max ?? 5 } }
    case 'list':
      return { options: { fields: [{ name: 'label', kind: 'string', labels: {} }] } }
    case 'blocks':
      return {
        options: {
          blocks: [
            { type: 'text', labels: { ar: 'نص', en: 'Text' }, fields: [{ name: 'body', kind: 'rich_text', labels: { ar: 'المحتوى', en: 'Content' } }] },
            { type: 'quote', labels: { ar: 'اقتباس', en: 'Quote' }, fields: [{ name: 'text', kind: 'text', labels: { ar: 'النص', en: 'Text' } }, { name: 'source', kind: 'string', labels: { ar: 'المصدر', en: 'Source' } }] },
          ],
        },
      }
    default:
      return {}
  }
}

export function InterfaceSettings({ field, collection, catalog, onChange }: {
  field: Field
  collection: Collection
  catalog: InterfaceDef[]
  onChange: (next: Field) => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const fits = interfacesFor(catalog, field)
  // Interfaces from enabled plugins, for this field type.
  const { data: extensions } = useExtensions()
  const extFits = interfacesForField(extensions, field)
  const extRef = interfaceRef(field)
  const ext = findExtension(extensions, extRef, 'interface')
  const current = extRef ? `${EXT_PREFIX}${extRef}` : interfaceOf(field)
  const def = extRef ? undefined : catalog.find((i) => i.id === current)
  const options = optionsOf(field)

  const pick = (id: string) => {
    const d = interfaceDefaults(id, field)
    // Keep the options the new interface also takes (choice labels between
    // select, radio and cards); the server refuses any other key.
    const spec = catalog.find((i) => i.id === id)?.options ?? {}
    const kept = Object.fromEntries(Object.entries(options).filter(([k]) => k in spec))
    // Choices only make sense for choice interfaces; otherwise the field would
    // keep showing a dropdown and the server would keep refusing other values.
    const rules = d.rules ?? field.rules
    const nextRules = CHOICE_IFACES.includes(id) ? rules : { ...rules, choices: [] }
    onChange({ ...field, rules: nextRules, meta: { ...field.meta, interface: id, options: { ...d.options, ...kept } } })
  }
  // An extension takes its own options; choices belong to the built-in ones.
  const pickExtension = (ref: string) =>
    onChange({ ...field, rules: { ...field.rules, choices: [] }, meta: { ...field.meta, interface: `${EXT_PREFIX}${ref}`, options: {} } })
  const setOption = (key: string, v: unknown) => {
    const next = { ...options }
    if (v === null || v === undefined || v === '' || (Array.isArray(v) && !v.length)) delete next[key]
    else next[key] = v
    // Options need an interface on the server; a relation field may have none set yet.
    onChange({ ...field, meta: { ...field.meta, interface: field.meta?.interface || current, options: next } })
  }

  return (
    <div className="space-y-5">
      {(fits.length > 1 || extFits.length > 0 || extRef) && (
        <FormRow label={t('field.interface')}>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
            {fits.map((i) => {
              const Icon = INTERFACE_ICONS[i.id]
              const on = i.id === current
              return (
                <button key={i.id} type="button" onClick={() => !on && pick(i.id)} aria-pressed={on}
                  className={cn('flex cursor-pointer items-center gap-2 rounded-lg border px-2.5 py-2 text-start text-sm transition-colors',
                    on ? 'border-primary bg-primary/10 font-medium' : 'bg-card hover:border-primary/50')}>
                  <Icon className={cn('size-4 shrink-0', on ? 'text-primary' : 'text-muted-foreground')} />
                  <span className="truncate">{t(`iface.${i.id}.name`)}</span>
                </button>
              )
            })}
            {extFits.map((e) => {
              const ref = extensionRef(e)
              const on = ref === extRef
              return (
                <button key={ref} type="button" onClick={() => !on && pickExtension(ref)} aria-pressed={on} title={t('extensions.from_plugin', { plugin: e.plugin })}
                  className={cn('flex cursor-pointer items-center gap-2 rounded-lg border px-2.5 py-2 text-start text-sm transition-colors',
                    on ? 'border-primary bg-primary/10 font-medium' : 'bg-card hover:border-primary/50')}>
                  <Puzzle className={cn('size-4 shrink-0', on ? 'text-primary' : 'text-muted-foreground')} />
                  <span className="truncate">{extensionLabel(e, locale)}</span>
                </button>
              )
            })}
            {extRef && !extFits.some((e) => extensionRef(e) === extRef) && (
              <span aria-pressed className="flex items-center gap-2 rounded-lg border border-dashed border-warning px-2.5 py-2 text-start text-sm">
                <Puzzle className="size-4 shrink-0 text-warning" />
                <bdi dir="ltr" className="truncate font-mono text-xs">{extRef}</bdi>
              </span>
            )}
          </div>
          <p className="text-xs text-muted-foreground">
            {!extRef ? t(`iface.${current}.hint`) : ext && extFits.includes(ext) ? t('extensions.from_plugin', { plugin: ext.plugin }) : t('extensions.missing_interface_hint')}
          </p>
        </FormRow>
      )}

      {extRef && (
        <FormRow label={t('extensions.options')} hint={t('extensions.options_hint')}>
          <JsonField rows={6} value={options} onChange={(v) => {
            if (v && typeof v === 'object' && !Array.isArray(v)) onChange({ ...field, meta: { ...field.meta, options: v } })
          }} />
        </FormRow>
      )}

      {CHOICE_IFACES.includes(current) && (
        <ChoicesEditor field={field} onChange={onChange} />
      )}

      {def && Object.entries(def.options).filter(([, s]) => s.kind !== 'choice_labels').map(([key, spec]) => (
        <OptionControl key={key} name={key} spec={spec} value={options[key]} collection={collection} field={field} onChange={(v) => setOption(key, v)} />
      ))}
    </div>
  )
}

function OptionControl({ name, spec, value, collection, field, onChange }: {
  name: string
  spec: OptionSpec
  value: unknown
  collection: Collection
  field: Field
  onChange: (v: unknown) => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const { data: all = [] } = useCollections()
  // The collection a relation points at, whose fields name its items.
  const target = all.find((c) => c.name === field.relation?.collection) ?? (field.relation?.collection === collection.name ? collection : undefined)
  const label = t(`iface.opt.${name}`)
  const hint = t(`iface.opt_hint.${name}`, { defaultValue: '' }) || undefined
  switch (spec.kind) {
    case 'bool':
      return <div className="rounded-lg border p-3"><Switch checked={value === true} onChange={(v) => onChange(v || null)} label={label} hint={hint} /></div>
    case 'integer':
    case 'number':
      return (
        <FormRow label={label} hint={hint}>
          <Input type="number" className="w-40" min={spec.min} max={spec.kind === 'integer' ? spec.max : undefined} step={spec.kind === 'integer' ? 1 : 'any'}
            value={typeof value === 'number' ? value : ''} onChange={(e) => onChange(e.target.value === '' ? null : Number(e.target.value))} />
        </FormRow>
      )
    case 'string':
      return <FormRow label={label} hint={hint}><Input dir="auto" maxLength={spec.max} className="w-48" value={typeof value === 'string' ? value : ''} onChange={(e) => onChange(e.target.value)} /></FormRow>
    case 'strings':
      return (
        <FormRow label={label} hint={hint ?? t('field.choices_hint')}>
          <Textarea dir="auto" rows={4} value={Array.isArray(value) ? value.join('\n') : ''}
            onChange={(e) => onChange(e.target.value.split('\n').map((l) => l.trim()).filter(Boolean).slice(0, spec.max_items))} />
        </FormRow>
      )
    case 'choice':
      return (
        <FormRow label={label} hint={hint}>
          <Select className="w-48" value={typeof value === 'string' ? value : spec.values[0]} onChange={(e) => onChange(e.target.value)}>
            {spec.values.map((v) => <option key={v} value={v}>{t(`iface.opt_value.${name}.${v}`, { defaultValue: v })}</option>)}
          </Select>
        </FormRow>
      )
    case 'related_fields':
      return (
        <FormRow label={label} hint={hint}>
          <FieldListPicker max={5} choices={displayChoices(target, locale)} value={Array.isArray(value) ? (value as string[]) : []} onChange={onChange} />
        </FormRow>
      )
    case 'related_template':
      return (
        <FormRow label={label} hint={hint}>
          <Input dir="ltr" className="font-mono" maxLength={255} placeholder={displayChoices(target, locale).slice(0, 2).map((c) => `{{${c.name}}}`).join(' – ')}
            value={typeof value === 'string' ? value : ''} onChange={(e) => onChange(e.target.value)} />
        </FormRow>
      )
    case 'field': {
      const sources = collection.fields.filter((f) => f.name !== field.name && (f.type === 'string' || f.type === 'text'))
      return (
        <FormRow label={label} hint={hint}>
          <Select className="w-56" value={typeof value === 'string' ? value : ''} onChange={(e) => onChange(e.target.value)}>
            <option value="">—</option>
            {sources.map((f) => <option key={f.name} value={f.name}>{f.name}</option>)}
          </Select>
        </FormRow>
      )
    }
    case 'labels':
      return <FormRow label={label} hint={hint}><LabelsInput value={value as Labels | undefined} onChange={onChange} /></FormRow>
    case 'subfields':
      return <FormRow label={label} hint={hint}><SubfieldsEditor value={Array.isArray(value) ? (value as Subfield[]) : []} onChange={onChange} /></FormRow>
    case 'block_types':
      return <FormRow label={label} hint={hint}><BlockTypesEditor value={Array.isArray(value) ? (value as BlockType[]) : []} onChange={onChange} /></FormRow>
    default:
      return null
  }
}

function LabelsInput({ value, onChange }: { value: Labels | undefined; onChange: (v: Labels | null) => void }) {
  const set = (l: 'ar' | 'en', text: string) => {
    const next = { ...value, [l]: text }
    if (!text) delete next[l]
    onChange(Object.keys(next).length ? next : null)
  }
  return (
    <div className="grid grid-cols-2 gap-2">
      <Input dir="rtl" placeholder="العربية" value={value?.ar ?? ''} onChange={(e) => set('ar', e.target.value)} />
      <Input dir="ltr" placeholder="English" value={value?.en ?? ''} onChange={(e) => set('en', e.target.value)} />
    </div>
  )
}

/** Choice values (server rules) with their labels per locale (interface options), in one table. */
export function ChoicesEditor({ field, onChange }: { field: Field; onChange: (f: Field) => void }) {
  const { t } = useTranslation()
  const numeric = ['integer', 'big_integer', 'decimal'].includes(field.type)
  const choices = field.rules?.choices ?? []
  const labels = (optionsOf(field).choice_labels ?? {}) as Record<string, Labels>
  const write = (nextChoices: unknown[], nextLabels: Record<string, Labels>) => {
    const keep = Object.fromEntries(Object.entries(nextLabels).filter(([k, l]) => nextChoices.some((c) => String(c) === k) && Object.keys(l).length))
    const options = { ...optionsOf(field) }
    if (Object.keys(keep).length) options.choice_labels = keep
    else delete options.choice_labels
    onChange({ ...field, rules: { ...field.rules, choices: nextChoices }, meta: { ...field.meta, options } })
  }
  const setValue = (i: number, raw: string) => {
    const old = String(choices[i])
    const v = numeric ? (raw === '' ? '' : Number(raw)) : raw
    const next = choices.map((c, j) => (j === i ? v : c))
    const nextLabels = { ...labels }
    if (labels[old]) { nextLabels[String(v)] = labels[old]; delete nextLabels[old] }
    write(next, nextLabels)
  }
  const setLabel = (i: number, l: 'ar' | 'en', text: string) => {
    const k = String(choices[i])
    const cur = { ...labels[k], [l]: text }
    if (!text) delete cur[l]
    write(choices, { ...labels, [k]: cur })
  }
  // A row added with the button takes the focus, ready for its value.
  const rows = useRef<HTMLDivElement>(null)
  const added = useRef(false)
  useEffect(() => {
    if (!added.current) return
    added.current = false
    const last = [...(rows.current?.querySelectorAll<HTMLElement>('[data-choice-row]') ?? [])].pop()
    last?.querySelector('input')?.focus()
  }, [choices.length])
  return (
    <FormRow label={t('field.choices')} hint={field.type === 'json' ? t('iface.ui.choices_list_hint') : t('iface.ui.choices_hint')}>
      <div ref={rows} className="overflow-hidden rounded-lg border">
        <div className="grid grid-cols-[1fr_1fr_1fr_2rem] gap-2 border-b bg-muted/50 px-2 py-1.5 text-xs font-medium text-muted-foreground">
          <span>{t('iface.ui.value')}</span><span>العربية</span><span>English</span><span />
        </div>
        {choices.map((c, i) => (
          <div key={i} data-choice-row className="grid grid-cols-[1fr_1fr_1fr_2rem] items-center gap-2 border-b px-2 py-1.5 last:border-b-0">
            <Input dir="ltr" className="h-8 font-mono text-[13px]" aria-label={t('iface.ui.value')} type={numeric ? 'number' : 'text'} value={String(c)} onChange={(e) => setValue(i, e.target.value)} />
            <Input dir="rtl" className="h-8" aria-label="العربية" value={labels[String(c)]?.ar ?? ''} onChange={(e) => setLabel(i, 'ar', e.target.value)} />
            <Input dir="ltr" className="h-8" aria-label="English" value={labels[String(c)]?.en ?? ''} onChange={(e) => setLabel(i, 'en', e.target.value)} />
            <Button type="button" variant="ghost" size="icon" className="size-8 text-danger" aria-label={t('iface.ui.remove')}
              onClick={() => write(choices.filter((_, j) => j !== i), labels)}><Trash2 /></Button>
          </div>
        ))}
        <button type="button" onClick={() => { added.current = true; write([...choices, numeric ? choices.length + 1 : ''], labels) }}
          className="flex w-full cursor-pointer items-center justify-center gap-1.5 py-2 text-sm text-muted-foreground hover:bg-accent hover:text-foreground">
          <Plus className="size-4" />{t('iface.ui.add_choice')}
        </button>
      </div>
    </FormRow>
  )
}

/** Block types of a blocks field: a key, labels and the fields of each. */
function BlockTypesEditor({ value, onChange }: { value: BlockType[]; onChange: (v: BlockType[]) => void }) {
  const { t } = useTranslation()
  const set = (i: number, patch: Partial<BlockType>) => onChange(value.map((b, j) => (j === i ? { ...b, ...patch } : b)))
  return (
    <div className="space-y-3">
      {value.map((b, i) => (
        <div key={i} className="space-y-2 rounded-lg border p-3">
          <div className="grid grid-cols-[1fr_1fr_1fr_2rem] items-center gap-2">
            <Input dir="ltr" aria-label={t('field.key')} className="h-8 font-mono text-[13px]" value={b.type}
              onChange={(e) => set(i, { type: e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '_') })} />
            <Input dir="rtl" placeholder="العربية" className="h-8" value={b.labels?.ar ?? ''} onChange={(e) => set(i, { labels: { ...b.labels, ar: e.target.value } })} />
            <Input dir="ltr" placeholder="English" className="h-8" value={b.labels?.en ?? ''} onChange={(e) => set(i, { labels: { ...b.labels, en: e.target.value } })} />
            <Button type="button" variant="ghost" size="icon" className="size-8 text-danger" aria-label={t('iface.ui.remove')} disabled={value.length === 1}
              onClick={() => onChange(value.filter((_, j) => j !== i))}><Trash2 /></Button>
          </div>
          <SubfieldsEditor allowEmpty value={b.fields ?? []} onChange={(fields) => set(i, { fields })} />
        </div>
      ))}
      {value.length < 30 && (
        <Button type="button" variant="outline" size="sm" onClick={() => onChange([...value, { type: `block_${value.length + 1}`, labels: {}, fields: [] }])}>
          <Plus />{t('iface.ui.add_block_type')}
        </Button>
      )}
    </div>
  )
}

function SubfieldsEditor({ value, onChange, allowEmpty = false }: { value: Subfield[]; onChange: (v: Subfield[]) => void; allowEmpty?: boolean }) {
  const { t } = useTranslation()
  const set = (i: number, patch: Partial<Subfield>) => onChange(value.map((s, j) => (j === i ? { ...s, ...patch } : s)))
  return (
    <div className="overflow-hidden rounded-lg border">
      <div className="grid grid-cols-[1fr_8.5rem_1fr_1fr_2rem] gap-2 border-b bg-muted/50 px-2 py-1.5 text-xs font-medium text-muted-foreground">
        <span>{t('field.key')}</span><span>{t('field.type')}</span><span>العربية</span><span>English</span><span />
      </div>
      {value.map((s, i) => (
        <div key={i} className="grid grid-cols-[1fr_8.5rem_1fr_1fr_2rem] items-center gap-2 border-b px-2 py-1.5 last:border-b-0">
          <Input dir="ltr" className="h-8 font-mono text-[13px]" value={s.name} onChange={(e) => set(i, { name: e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '_') })} />
          <Select className="h-8" value={s.kind} onChange={(e) => set(i, { kind: e.target.value as SubKind })}>
            {SUB_KINDS.map((k) => <option key={k} value={k}>{t(`iface.sub.${k}`)}</option>)}
          </Select>
          <Input dir="rtl" className="h-8" value={s.labels?.ar ?? ''} onChange={(e) => set(i, { labels: { ...s.labels, ar: e.target.value } })} />
          <Input dir="ltr" className="h-8" value={s.labels?.en ?? ''} onChange={(e) => set(i, { labels: { ...s.labels, en: e.target.value } })} />
          <Button type="button" variant="ghost" size="icon" className="size-8 text-danger" aria-label={t('iface.ui.remove')} disabled={!allowEmpty && value.length === 1}
            onClick={() => onChange(value.filter((_, j) => j !== i))}><Trash2 /></Button>
        </div>
      ))}
      {value.length < 20 && (
        <button type="button" onClick={() => onChange([...value, { name: `field_${value.length + 1}`, kind: 'string', labels: {} }])}
          className="flex w-full cursor-pointer items-center justify-center gap-1.5 py-2 text-sm text-muted-foreground hover:bg-accent hover:text-foreground">
          <Plus className="size-4" />{t('iface.ui.add_subfield')}
        </button>
      )}
    </div>
  )
}

// Settings for the item form: the collection's field groups, and a field's
// group and conditions.
import { ArrowDown, ArrowUp, Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { FormRow, Input, Select } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { CONDITION_OPS, type ConditionOp, type FieldCondition, type FieldGroup, type GroupKind, takesList, takesValue } from '@/lib/form'
import { fieldLabel, label } from '@/lib/schema'
import type { Collection, Field } from '@/lib/types'

const KINDS: GroupKind[] = ['section', 'accordion', 'tab']

/** The collection's groups: key, kind, labels; order is display order in the settings only. */
export function GroupsEditor({ value, onChange }: { value: FieldGroup[]; onChange: (v: FieldGroup[]) => void }) {
  const { t } = useTranslation()
  const set = (i: number, patch: Partial<FieldGroup>) => onChange(value.map((g, j) => (j === i ? { ...g, ...patch } : g)))
  const move = (i: number, d: number) => {
    const next = [...value]
    ;[next[i], next[i + d]] = [next[i + d], next[i]]
    onChange(next)
  }
  return (
    <div className="space-y-2">
      {value.map((g, i) => (
        <div key={i} className="space-y-2 rounded-lg border p-3">
          <div className="grid grid-cols-[1fr_11rem_auto] items-center gap-2">
            <Input dir="ltr" aria-label={t('field.key')} className="h-8 font-mono text-[13px]" value={g.key}
              onChange={(e) => set(i, { key: e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '_') })} />
            <Select className="h-8" aria-label={t('form.group_kind')} value={g.kind ?? 'section'}
              onChange={(e) => set(i, { kind: e.target.value as GroupKind, open: e.target.value === 'accordion' ? g.open : undefined })}>
              {KINDS.map((k) => <option key={k} value={k}>{t(`form.kind_${k}`)}</option>)}
            </Select>
            <span className="flex">
              <Button type="button" variant="ghost" size="icon" className="size-8" disabled={i === 0} aria-label={t('iface.ui.move_up')} onClick={() => move(i, -1)}><ArrowUp /></Button>
              <Button type="button" variant="ghost" size="icon" className="size-8" disabled={i === value.length - 1} aria-label={t('iface.ui.move_down')} onClick={() => move(i, 1)}><ArrowDown /></Button>
              <Button type="button" variant="ghost" size="icon" className="size-8 text-danger" aria-label={t('iface.ui.remove')} onClick={() => onChange(value.filter((_, j) => j !== i))}><Trash2 /></Button>
            </span>
          </div>
          <div className="grid grid-cols-2 gap-2">
            <Input dir="rtl" placeholder="العربية" className="h-8" value={g.labels?.ar ?? ''} onChange={(e) => set(i, { labels: { ...g.labels, ar: e.target.value } })} />
            <Input dir="ltr" placeholder="English" className="h-8" value={g.labels?.en ?? ''} onChange={(e) => set(i, { labels: { ...g.labels, en: e.target.value } })} />
          </div>
          {g.kind === 'accordion' && <Switch checked={!!g.open} onChange={(v) => set(i, { open: v || undefined })} label={t('form.open_by_default')} />}
        </div>
      ))}
      {value.length < 30 && (
        <Button type="button" variant="outline" size="sm" onClick={() => onChange([...value, { key: `group_${value.length + 1}`, kind: 'section', labels: {} }])}>
          <Plus />{t('form.add_group')}
        </Button>
      )}
    </div>
  )
}

/** A field's group and its conditions. */
export function FieldFormSettings({ field, collection, onChange }: {
  field: Field
  collection: Collection
  onChange: (meta: Partial<NonNullable<Field['meta']>>) => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const groups = collection.meta?.groups ?? []
  const others = collection.fields.filter((f) => f.name !== field.name)
  const conditions = field.meta?.conditions ?? []
  const setConditions = (next: FieldCondition[]) => onChange({ conditions: next })
  const set = (i: number, patch: Partial<FieldCondition>) => setConditions(conditions.map((c, j) => (j === i ? { ...c, ...patch } : c)))
  const valueText = (v: unknown) => (Array.isArray(v) ? v.join(', ') : v === undefined || v === null ? '' : String(v))

  return (
    <div className="space-y-4">
      <FormRow label={t('form.group')} hint={groups.length ? undefined : t('form.no_groups')}>
        <Select value={field.meta?.group ?? ''} disabled={!groups.length} onChange={(e) => onChange({ group: e.target.value || null })}>
          <option value="">{t('form.no_group')}</option>
          {groups.map((g) => <option key={g.key} value={g.key}>{label(g.labels, locale, g.key)}</option>)}
        </Select>
      </FormRow>

      <FormRow label={t('form.conditions')} hint={t('form.conditions_hint')}>
        <div className="space-y-2">
          {conditions.map((c, i) => (
            <div key={i} className="space-y-2 rounded-lg border p-3">
              <div className="grid grid-cols-[1fr_8rem_auto] items-center gap-2">
                <Select className="h-8" aria-label={t('form.when_field')} value={c.when.field}
                  onChange={(e) => set(i, { when: { ...c.when, field: e.target.value } })}>
                  {others.map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>)}
                </Select>
                <Select className="h-8" aria-label={t('form.op')} value={c.when.op}
                  onChange={(e) => {
                    const op = e.target.value as ConditionOp
                    const value = !takesValue(op) ? undefined : takesList(op) ? (Array.isArray(c.when.value) ? c.when.value : c.when.value === undefined ? [] : [c.when.value]) : Array.isArray(c.when.value) ? c.when.value[0] ?? '' : c.when.value ?? ''
                    set(i, { when: { ...c.when, op, value } })
                  }}>
                  {CONDITION_OPS.map((op) => <option key={op} value={op}>{t(`form.op_${op}`)}</option>)}
                </Select>
                <Button type="button" variant="ghost" size="icon" className="size-8 text-danger" aria-label={t('iface.ui.remove')} onClick={() => setConditions(conditions.filter((_, j) => j !== i))}><Trash2 /></Button>
              </div>
              {takesValue(c.when.op) && (
                <Input dir="auto" className="h-8" placeholder={takesList(c.when.op) ? t('form.values_placeholder') : t('form.value_placeholder')}
                  value={valueText(c.when.value)}
                  onChange={(e) => set(i, { when: { ...c.when, value: takesList(c.when.op) ? e.target.value.split(',').map((x) => x.trim()).filter(Boolean) : e.target.value } })} />
              )}
              <div className="flex flex-wrap gap-4 text-sm">
                {(['hidden', 'readonly', 'required'] as const).map((k) => (
                  <label key={k} className="flex cursor-pointer items-center gap-1.5">
                    <input type="checkbox" className="accent-primary" checked={!!c[k]} onChange={(e) => set(i, { [k]: e.target.checked || undefined })} />
                    {t(`form.effect_${k}`)}
                  </label>
                ))}
              </div>
            </div>
          ))}
          {others.length > 0 && conditions.length < 10 && (
            <Button type="button" variant="outline" size="sm"
              onClick={() => setConditions([...conditions, { when: { field: others[0].name, op: 'not_empty' }, hidden: true }])}>
              <Plus />{t('form.add_condition')}
            </Button>
          )}
        </div>
      </FormRow>
    </div>
  )
}

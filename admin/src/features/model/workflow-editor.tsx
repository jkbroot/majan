// Collection settings: the editorial workflow (states and the transitions
// between them, each optionally limited to access policies).
import { ArrowRight, Lock, Plus, Trash2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Input, Select } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { useAccess } from '@/features/access/use-access'
import { cn } from '@/lib/cn'
import { fieldLabel } from '@/lib/schema'
import type { Collection, Workflow, WorkflowState, WorkflowTransition } from '@/lib/types'
import { editorialWorkflow, stateLabel, workflowFields } from '@/lib/workflow'

export function WorkflowEditor({ collection, value, onChange }: {
  collection: Collection
  value: Workflow | null | undefined
  onChange: (w: Workflow | null) => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const policies = useAccess().data?.policies ?? []
  const fields = workflowFields(collection)

  if (!value) {
    return (
      <div className="flex flex-wrap items-center gap-2">
        <Select aria-label={t('workflow.field')} value="" disabled={!fields.length} onChange={(e) => e.target.value && onChange(editorialWorkflow(e.target.value))}>
          <option value="">{fields.length ? t('workflow.pick_field') : t('workflow.no_fields')}</option>
          {fields.map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>)}
        </Select>
      </div>
    )
  }

  const w = value
  const setState = (i: number, s: Partial<WorkflowState>) => {
    const old = w.states[i].value
    const states = w.states.map((x, j) => (j === i ? { ...x, ...s } : x))
    // A renamed state keeps its transitions and its place as the initial state.
    const rename = (v: string) => (s.value !== undefined && v === old ? s.value : v)
    onChange({ ...w, states, initial: rename(w.initial), transitions: w.transitions.map((x) => ({ ...x, from: rename(x.from), to: rename(x.to) })) })
  }
  const removeState = (i: number) => {
    const gone = w.states[i].value
    const states = w.states.filter((_, j) => j !== i)
    onChange({
      ...w,
      states,
      initial: w.initial === gone ? (states[0]?.value ?? '') : w.initial,
      transitions: w.transitions.filter((x) => x.from !== gone && x.to !== gone),
    })
  }
  const setTransition = (i: number, x: Partial<WorkflowTransition>) =>
    onChange({ ...w, transitions: w.transitions.map((y, j) => (j === i ? { ...y, ...x } : y)) })
  const togglePolicy = (i: number, id: string) => {
    const now = w.transitions[i].policies ?? []
    setTransition(i, { policies: now.includes(id) ? now.filter((p) => p !== id) : [...now, id] })
  }

  return (
    <div className="space-y-4 rounded-lg border p-4">
      <div className="flex flex-wrap items-center gap-2">
        <Select aria-label={t('workflow.field')} className="w-auto" value={w.field} onChange={(e) => onChange({ ...w, field: e.target.value })}>
          {fields.map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>)}
        </Select>
        <span className="flex-1 text-xs text-muted-foreground">{t('workflow.field_hint')}</span>
        <Button size="sm" variant="ghost" onClick={() => onChange(null)}><Trash2 />{t('workflow.remove')}</Button>
      </div>

      <section className="space-y-2">
        <h4 className="text-sm font-semibold">{t('workflow.states')}</h4>
        {w.states.map((s, i) => (
          <div key={i} className="flex flex-wrap items-center gap-2">
            <input type="color" aria-label={t('workflow.color')} className="size-8 cursor-pointer rounded border bg-transparent"
              value={s.color ?? '#78716c'} onChange={(e) => setState(i, { color: e.target.value })} />
            <Input dir="ltr" className="w-32 font-mono" aria-label={t('workflow.value')} value={s.value}
              onChange={(e) => setState(i, { value: e.target.value.replace(/[^A-Za-z0-9_-]/g, '') })} />
            <Input dir="rtl" className="w-36" aria-label={t('model.label_ar')} placeholder={t('model.label_ar')} value={s.labels?.ar ?? ''}
              onChange={(e) => setState(i, { labels: { ...s.labels, ar: e.target.value } })} />
            <Input dir="ltr" className="w-36" aria-label={t('model.label_en')} placeholder={t('model.label_en')} value={s.labels?.en ?? ''}
              onChange={(e) => setState(i, { labels: { ...s.labels, en: e.target.value } })} />
            <label className="flex items-center gap-1.5 text-sm">
              <input type="radio" name="workflow-initial" checked={w.initial === s.value} onChange={() => onChange({ ...w, initial: s.value })} />
              {t('workflow.initial')}
            </label>
            <Switch checked={!!s.locked} onChange={(v) => setState(i, { locked: v })} label={t('workflow.locked')} />
            <Button size="icon" variant="ghost" aria-label={t('workflow.remove_state')} disabled={w.states.length <= 2} onClick={() => removeState(i)}><Trash2 /></Button>
          </div>
        ))}
        <Button size="sm" variant="outline" onClick={() => {
          let n = w.states.length + 1
          while (w.states.some((s) => s.value === `state_${n}`)) n++
          onChange({ ...w, states: [...w.states, { value: `state_${n}` }] })
        }}><Plus />{t('workflow.add_state')}</Button>
        <p className="text-xs text-muted-foreground">{t('workflow.locked_hint')}</p>
      </section>

      <section className="space-y-2">
        <h4 className="text-sm font-semibold">{t('workflow.transitions')}</h4>
        {w.transitions.map((x, i) => (
          <div key={i} className="space-y-2 rounded-md bg-muted/40 p-2">
            <div className="flex flex-wrap items-center gap-2">
              <Select aria-label={t('workflow.from')} className="w-auto" value={x.from} onChange={(e) => setTransition(i, { from: e.target.value })}>
                {w.states.map((s) => <option key={s.value} value={s.value}>{stateLabel(s, locale)}</option>)}
              </Select>
              <ArrowRight className="size-4 shrink-0 text-muted-foreground rtl:rotate-180" />
              <Select aria-label={t('workflow.to')} className="w-auto" value={x.to} onChange={(e) => setTransition(i, { to: e.target.value })}>
                {w.states.map((s) => <option key={s.value} value={s.value}>{stateLabel(s, locale)}</option>)}
              </Select>
              <Input dir="rtl" className="w-40" aria-label={t('workflow.action_ar')} placeholder={t('workflow.action_ar')} value={x.labels?.ar ?? ''}
                onChange={(e) => setTransition(i, { labels: { ...x.labels, ar: e.target.value } })} />
              <Input dir="ltr" className="w-40" aria-label={t('workflow.action_en')} placeholder={t('workflow.action_en')} value={x.labels?.en ?? ''}
                onChange={(e) => setTransition(i, { labels: { ...x.labels, en: e.target.value } })} />
              <Button size="icon" variant="ghost" aria-label={t('workflow.remove_transition')} disabled={w.transitions.length <= 1}
                onClick={() => onChange({ ...w, transitions: w.transitions.filter((_, j) => j !== i) })}><Trash2 /></Button>
            </div>
            <div className="flex flex-wrap items-center gap-1.5 text-xs">
              <span className="text-muted-foreground">{(x.policies ?? []).length ? t('workflow.only') : t('workflow.anyone')}</span>
              {policies.map((p) => {
                const on = (x.policies ?? []).includes(p.id)
                return (
                  <button key={p.id} type="button" aria-pressed={on} onClick={() => togglePolicy(i, p.id)}
                    className={cn('cursor-pointer rounded-full border px-2 py-0.5', on ? 'border-primary bg-primary/10 text-primary' : 'text-muted-foreground hover:text-foreground')}>
                    {on && <Lock className="me-1 inline size-3" />}{p.name}
                  </button>
                )
              })}
            </div>
          </div>
        ))}
        <Button size="sm" variant="outline" onClick={() => {
          const used = new Set(w.transitions.map((x) => `${x.from}>${x.to}`))
          const pair = w.states.flatMap((a) => w.states.map((b) => [a.value, b.value])).find(([a, b]) => a !== b && !used.has(`${a}>${b}`))
          if (pair) onChange({ ...w, transitions: [...w.transitions, { from: pair[0], to: pair[1] }] })
        }}><Plus />{t('workflow.add_transition')}</Button>
      </section>
    </div>
  )
}

// Resources: which collections the panel manages, how they list and how their forms look.
import { ChevronDown, Eye, Plus, Settings2 } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { EmptyState } from '@/components/ui/misc'
import { Tabs } from '@/components/ui/tabs'
import { collectionLabel, fieldLabel, FILES } from '@/lib/schema'
import type { Collection } from '@/lib/types'
import { cn } from '@/lib/cn'

import { ResourceForm } from '../runtime/resource-form'
import { type ListState, ResourceList } from '../runtime/resource-list'
import type { Column, Condition, ConditionOp, Display, FormField, FormTab, PanelDef, Resource, Section } from '../types'
import { pick } from '../types'
import { FieldChips, FieldSelect, Grip, Group, IconInput, JsonInput, LabelsInput, move, RemoveButton, RolesInput, useDragList } from './controls'
import { defaultForm, freshKey, newResource, plainFields, quickFilterable, searchable, sortable } from './defaults'

type Sub = 'basics' | 'list' | 'form' | 'preview'

export function ResourcesEditor({ def, all, onChange }: { def: PanelDef; all: Collection[]; onChange: (d: PanelDef) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [current, setCurrent] = useState(def.resources[0]?.key ?? '')
  const [adding, setAdding] = useState('')
  const usable = all.filter((c) => c.name !== FILES && !c.name.startsWith('majan_'))
  const r = def.resources.find((x) => x.key === current) ?? def.resources[0]
  const drag = useDragList((from, to) => onChange({ ...def, resources: move(def.resources, from, to) }), 'resource')
  const setResource = (next: Resource) => onChange({ ...def, resources: def.resources.map((x) => (x.key === r?.key ? next : x)) })
  const add = (name: string) => {
    const c = all.find((x) => x.name === name)
    if (!c) return
    const res = newResource(c, def.resources.map((x) => x.key))
    onChange({ ...def, resources: [...def.resources, res] })
    setCurrent(res.key)
    setAdding('')
  }

  return (
    <div className="grid gap-5 lg:grid-cols-[16rem_minmax(0,1fr)]">
      <aside className="space-y-2">
        {def.resources.map((x, i) => {
          const c = all.find((y) => y.name === x.collection)
          return (
            <div key={x.key} {...drag.props(i)} onClick={() => setCurrent(x.key)}
              className={cn('flex cursor-pointer items-center gap-2 rounded-lg border px-2 py-2 text-sm', x.key === r?.key ? 'border-primary bg-accent' : 'bg-card hover:border-primary/40', drag.over === i && 'ring-2 ring-primary')}>
              <Grip />
              <span className="min-w-0 flex-1">
                <span className="block truncate font-medium">{pick(x.label, locale, c ? collectionLabel(c, locale) : x.collection)}</span>
                <span className="text-flow block truncate font-mono text-[11px] text-muted-foreground" dir="ltr">{x.collection}</span>
              </span>
              <RemoveButton label={t('panels.delete')} onClick={() => onChange({ ...def, resources: def.resources.filter((y) => y.key !== x.key) })} />
            </div>
          )
        })}
        <Select value={adding} onChange={(e) => add(e.target.value)} aria-label={t('panels.add_resource')}>
          <option value="">+ {t('panels.add_resource')}</option>
          {usable.map((c) => <option key={c.name} value={c.name}>{collectionLabel(c, locale)}</option>)}
        </Select>
      </aside>
      {!r ? (
        <EmptyState icon={Settings2} title={t('panels.no_resources')} hint={t('panels.no_resources_hint')} />
      ) : (
        <ResourceDetail key={r.key} def={def} r={r} all={all} onChange={setResource} />
      )}
    </div>
  )
}

function ResourceDetail({ def, r, all, onChange }: { def: PanelDef; r: Resource; all: Collection[]; onChange: (r: Resource) => void }) {
  const { t } = useTranslation()
  const [sub, setSub] = useState<Sub>('basics')
  const c = all.find((x) => x.name === r.collection)
  if (!c) return <EmptyState icon={Settings2} title={t('panels.missing_collection', { name: r.collection })} />
  return (
    <div className="min-w-0">
      <Tabs<Sub> value={sub} onChange={setSub} items={[
        { value: 'basics', label: t('panels.sub_basics') },
        { value: 'list', label: t('panels.sub_list') },
        { value: 'form', label: t('panels.sub_form') },
        { value: 'preview', label: t('panels.sub_preview') },
      ]} />
      {sub === 'basics' && <Basics def={def} r={r} onChange={onChange} />}
      {sub === 'list' && <ListEditor r={r} c={c} onChange={onChange} />}
      {sub === 'form' && <FormEditor r={r} c={c} onChange={onChange} />}
      {sub === 'preview' && <Preview r={r} all={all} />}
    </div>
  )
}

function Basics({ def, r, onChange }: { def: PanelDef; r: Resource; onChange: (r: Resource) => void }) {
  const { t } = useTranslation()
  const actions = r.actions ?? { create: true, update: true, delete: true }
  return (
    <Card className="space-y-7 p-6">
      <div className="grid gap-4 sm:grid-cols-2">
        <FormRow label={t('panels.key')} hint={t('panels.resource_key_hint')}>
          <Input dir="ltr" className="font-mono" defaultValue={r.key} onBlur={(e) => {
            const v = e.target.value.trim()
            if (v && v !== r.key) onChange({ ...r, key: freshKey(v, def.resources.map((x) => x.key)) })
          }} />
        </FormRow>
        <FormRow label={t('panels.icon')}><IconInput value={r.icon} onChange={(icon) => onChange({ ...r, icon })} /></FormRow>
      </div>
      <Group title={t('panels.plural_label')}><LabelsInput value={r.label} onChange={(label) => onChange({ ...r, label })} /></Group>
      <Group title={t('panels.singular_label')}><LabelsInput value={r.singular} onChange={(singular) => onChange({ ...r, singular })} /></Group>
      <Group title={t('panels.who_sees')} hint={t('panels.who_sees_hint')}><RolesInput value={r.roles} onChange={(roles) => onChange({ ...r, roles })} /></Group>
      <Group title={t('panels.actions')} hint={t('panels.actions_hint')}>
        <div className="flex flex-wrap gap-5">
          {(['create', 'update', 'delete'] as const).map((a) => (
            <Checkbox key={a} label={t(`panels.action_${a}`)} checked={actions[a]} onChange={(e) => onChange({ ...r, actions: { ...actions, [a]: e.target.checked } })} />
          ))}
        </div>
      </Group>
    </Card>
  )
}

const DISPLAYS: Display[] = ['auto', 'badge', 'image', 'relative']

function ListEditor({ r, c, onChange }: { r: Resource; c: Collection; onChange: (r: Resource) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const list = r.list ?? {}
  const setList = (patch: Partial<NonNullable<Resource['list']>>) => onChange({ ...r, list: { ...list, ...patch } })
  const columns = list.columns ?? []
  const setColumns = (cols: Column[]) => setList({ columns: cols.length ? cols : undefined })
  const drag = useDragList((from, to) => setColumns(move(columns, from, to)), 'column')
  const unused = [...c.fields.map((f) => f.name), 'id', 'created_at', 'updated_at'].filter((n) => !columns.some((x) => x.field === n) && !c.fields.some((f) => f.name === n && f.relation?.kind === 'o2m'))
  const sortField = list.sort?.replace(/^-/, '')
  const desc = list.sort?.startsWith('-') ?? false
  const tabs = list.tabs ?? []
  const label = (n: string) => {
    const f = c.fields.find((x) => x.name === n)
    return f ? fieldLabel(f, locale) : n
  }

  return (
    <Card className="space-y-8 p-6">
      <Group title={t('panels.columns')} hint={t('panels.columns_hint')}>
        <div className="space-y-2">
          {columns.map((col, i) => (
            <div key={col.field} {...drag.props(i)} className={cn('flex flex-wrap items-center gap-2 rounded-lg border bg-background p-2', drag.over === i && 'ring-2 ring-primary')}>
              <Grip />
              <span className="min-w-28 text-sm font-medium">{label(col.field)}</span>
              <Select className="w-32" value={col.display ?? 'auto'} onChange={(e) => setColumns(columns.map((x, j) => (j === i ? { ...x, display: e.target.value === 'auto' ? undefined : (e.target.value as Display) } : x)))}>
                {DISPLAYS.map((d) => <option key={d} value={d}>{t(`panels.display_${d}`)}</option>)}
              </Select>
              <div className="min-w-56 flex-1"><LabelsInput value={col.label} placeholder={t('panels.custom_label')} onChange={(lbl) => setColumns(columns.map((x, j) => (j === i ? { ...x, label: lbl } : x)))} /></div>
              <RemoveButton label={t('panels.delete')} onClick={() => setColumns(columns.filter((_, j) => j !== i))} />
            </div>
          ))}
          {!columns.length && <p className="text-xs text-muted-foreground">{t('panels.columns_auto')}</p>}
          <Select className="w-64" value="" onChange={(e) => e.target.value && setColumns([...columns, { field: e.target.value }])}>
            <option value="">+ {t('panels.add_column')}</option>
            {unused.map((n) => <option key={n} value={n}>{label(n)}</option>)}
          </Select>
        </div>
      </Group>

      <div className="grid gap-4 sm:grid-cols-3">
        <FormRow label={t('panels.sort')}>
          <FieldSelect c={c} value={sortField} none={t('panels.default_sort')} filter={(n) => sortable(c, n)} onChange={(v) => setList({ sort: v ? `${desc ? '-' : ''}${v}` : undefined })} />
        </FormRow>
        <FormRow label={t('panels.direction')}>
          <Select value={desc ? 'desc' : 'asc'} disabled={!sortField} onChange={(e) => setList({ sort: `${e.target.value === 'desc' ? '-' : ''}${sortField}` })}>
            <option value="asc">{t('panels.ascending')}</option>
            <option value="desc">{t('panels.descending')}</option>
          </Select>
        </FormRow>
        <FormRow label={t('panels.per_page')}>
          <Select value={String(list.per_page ?? 25)} onChange={(e) => setList({ per_page: Number(e.target.value) })}>
            {[10, 25, 50, 100].map((n) => <option key={n} value={n}>{n}</option>)}
          </Select>
        </FormRow>
      </div>

      <Group title={t('panels.search')} hint={t('panels.search_hint')}>
        <FieldChips c={c} value={list.search ?? []} filter={(n) => searchable(c, n)} onChange={(v) => setList({ search: v.length ? v : undefined })} />
      </Group>
      <Group title={t('panels.quick_filters')} hint={t('panels.quick_filters_hint')}>
        <FieldChips c={c} value={list.filters ?? []} filter={(n) => quickFilterable(c, n)} onChange={(v) => setList({ filters: v.length ? v : undefined })} />
      </Group>
      <Group title={t('panels.base_filter')} hint={t('panels.base_filter_hint')}>
        <JsonInput value={list.filter} onChange={(filter) => setList({ filter })} />
      </Group>
      <Group title={t('panels.list_tabs')} hint={t('panels.list_tabs_hint')}
        action={<Button variant="outline" size="sm" onClick={() => setList({ tabs: [...tabs, { key: freshKey('tab', tabs.map((x) => x.key)), label: { ar: 'تبويب', en: 'Tab' } }] })}><Plus />{t('panels.add_tab')}</Button>}>
        <div className="space-y-3">
          {tabs.map((tb, i) => (
            <div key={i} className="space-y-2 rounded-lg border p-3">
              <div className="flex items-start gap-2">
                <div className="flex-1"><LabelsInput value={tb.label} onChange={(lbl) => setList({ tabs: tabs.map((x, j) => (j === i ? { ...x, label: lbl ?? { en: x.key } } : x)) })} /></div>
                <RemoveButton label={t('panels.delete')} onClick={() => setList({ tabs: tabs.filter((_, j) => j !== i).length ? tabs.filter((_, j) => j !== i) : undefined })} />
              </div>
              <JsonInput value={tb.filter} onChange={(filter) => setList({ tabs: tabs.map((x, j) => (j === i ? { ...x, filter } : x)) })} />
            </div>
          ))}
        </div>
      </Group>
    </Card>
  )
}

/** Tabs, sections and fields of the create / edit form. */
function FormEditor({ r, c, onChange }: { r: Resource; c: Collection; onChange: (r: Resource) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const custom = !!r.form?.tabs?.length
  const tabs: FormTab[] = r.form?.tabs?.length ? r.form.tabs : defaultForm(c).tabs
  const [ti, setTi] = useState(0)
  const tab = tabs[Math.min(ti, tabs.length - 1)]
  const setTabs = (next: FormTab[]) => onChange({ ...r, form: next.length ? { tabs: next } : undefined })
  const setTab = (next: FormTab) => setTabs(tabs.map((x) => (x === tab ? next : x)))
  const used = new Set(tabs.flatMap((x) => x.sections.flatMap((s) => s.fields.map((f) => f.field))))
  const free = plainFields(c).concat(c.fields.filter((f) => f.relation?.kind === 'm2m' || f.relation?.kind === 'o2m')).filter((f) => !used.has(f.name))
  const sectionDrag = useDragList((from, to) => setTab({ ...tab, sections: move(tab.sections, from, to) }), 'section')

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        {tabs.map((x, i) => (
          <button key={i} type="button" onClick={() => setTi(i)}
            className={cn('cursor-pointer rounded-md border px-3 py-1 text-sm', x === tab ? 'border-primary bg-accent font-medium' : 'text-muted-foreground')}>
            {pick(x.label, locale, `${t('panels.form_tab')} ${i + 1}`)}
          </button>
        ))}
        <Button variant="ghost" size="sm" onClick={() => { setTabs([...tabs, { label: { ar: 'تبويب', en: 'Tab' }, sections: [{ columns: 2, fields: [] }] }]); setTi(tabs.length) }}><Plus />{t('panels.add_form_tab')}</Button>
        {custom && <Button variant="ghost" size="sm" className="ms-auto" onClick={() => onChange({ ...r, form: undefined })}>{t('panels.reset_form')}</Button>}
      </div>
      {!custom && <p className="text-xs text-muted-foreground">{t('panels.form_auto')}</p>}
      {tab && (
        <Card className="space-y-3 p-4">
          <div className="flex items-start gap-2">
            <div className="flex-1"><LabelsInput value={tab.label} placeholder={t('panels.tab_label')} onChange={(label) => setTab({ ...tab, label })} /></div>
            {tabs.length > 1 && <RemoveButton label={t('panels.delete')} onClick={() => { setTabs(tabs.filter((x) => x !== tab)); setTi(0) }} />}
          </div>
          {tab.sections.map((s, si) => (
            <div key={si} {...sectionDrag.props(si)} className={cn('rounded-xl border bg-muted/30 p-3', sectionDrag.over === si && 'ring-2 ring-primary')}>
              <SectionEditor
                s={s}
                c={c}
                free={free.map((f) => f.name)}
                others={tab.sections.length}
                onChange={(next) => setTab({ ...tab, sections: tab.sections.map((x, j) => (j === si ? next : x)) })}
                onRemove={() => setTab({ ...tab, sections: tab.sections.filter((_, j) => j !== si) })}
                onMoveField={(ff, to) => {
                  const sections = tab.sections.map((x, j) => (j === si ? { ...x, fields: x.fields.filter((f) => f.field !== ff.field) } : x))
                  sections[to] = { ...sections[to], fields: [...sections[to].fields, ff] }
                  setTab({ ...tab, sections })
                }}
                index={si}
              />
            </div>
          ))}
          <Button variant="outline" size="sm" onClick={() => setTab({ ...tab, sections: [...tab.sections, { label: { ar: 'قسم', en: 'Section' }, columns: 2, fields: [] }] })}><Plus />{t('panels.add_section')}</Button>
        </Card>
      )}
      {free.length > 0 && <p className="text-xs text-muted-foreground">{t('panels.unused_fields')}: {free.map((f) => fieldLabel(f, locale)).join('، ')}</p>}
    </div>
  )
}

const SPAN_COLS: Record<number, string> = { 1: 'col-span-1', 2: 'col-span-2', 3: 'col-span-3', 4: 'col-span-4' }
const GRID_COLS: Record<number, string> = { 1: 'grid-cols-1', 2: 'grid-cols-2', 3: 'grid-cols-3', 4: 'grid-cols-4' }

function SectionEditor({ s, c, free, others, index, onChange, onRemove, onMoveField }: {
  s: Section
  c: Collection
  free: string[]
  others: number
  index: number
  onChange: (s: Section) => void
  onRemove: () => void
  onMoveField: (f: FormField, to: number) => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [open, setOpen] = useState<string | null>(null)
  const drag = useDragList((from, to) => onChange({ ...s, fields: move(s.fields, from, to) }), `field-${index}`)
  const label = (n: string) => {
    const f = c.fields.find((x) => x.name === n)
    return f ? fieldLabel(f, locale) : n
  }
  const setField = (i: number, ff: FormField) => onChange({ ...s, fields: s.fields.map((x, j) => (j === i ? ff : x)) })
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-start gap-2">
        <Grip />
        <div className="min-w-60 flex-1"><LabelsInput value={s.label} placeholder={t('panels.section_label')} onChange={(lbl) => onChange({ ...s, label: lbl })} /></div>
        <Select className="w-28" value={String(s.columns)} onChange={(e) => onChange({ ...s, columns: Number(e.target.value) })} aria-label={t('panels.columns_count')}>
          {[1, 2, 3, 4].map((n) => <option key={n} value={n}>{t('panels.n_columns', { count: n })}</option>)}
        </Select>
        <Checkbox label={t('panels.collapsed')} checked={!!s.collapsed} onChange={(e) => onChange({ ...s, collapsed: e.target.checked || undefined })} />
        <RemoveButton label={t('panels.delete')} onClick={onRemove} />
      </div>
      <div className={cn('grid gap-2', GRID_COLS[s.columns] ?? 'grid-cols-2')}>
        {s.fields.map((ff, i) => {
          const span = Math.min(ff.span ?? s.columns, s.columns)
          return (
            <div key={ff.field} {...drag.props(i)} onDragStart={(e) => { e.stopPropagation(); drag.props(i).onDragStart(e) }}
              className={cn('min-w-0 rounded-lg border bg-card', SPAN_COLS[span], drag.over === i && 'ring-2 ring-primary')}>
              <div className="flex items-center gap-1.5 px-2 py-1.5">
                <Grip />
                <span className="min-w-0 flex-1 truncate text-sm">{pick(ff.label, locale, label(ff.field))}</span>
                {ff.when && <span className="rounded bg-muted px-1 text-[10px] text-muted-foreground">if</span>}
                {ff.readonly && <span className="rounded bg-muted px-1 text-[10px] text-muted-foreground">ro</span>}
                <button type="button" aria-label={t('panels.field_settings')} onClick={() => setOpen(open === ff.field ? null : ff.field)} className="cursor-pointer rounded p-1 text-muted-foreground hover:bg-muted">
                  <ChevronDown className={cn('size-3.5 transition-transform', open === ff.field && 'rotate-180')} />
                </button>
                <RemoveButton label={t('panels.delete')} onClick={() => onChange({ ...s, fields: s.fields.filter((_, j) => j !== i) })} />
              </div>
              {open === ff.field && (
                <FieldSettings ff={ff} s={s} c={c} sections={others} index={index}
                  onChange={(next) => setField(i, next)} onMove={(to) => onMoveField(ff, to)} />
              )}
            </div>
          )
        })}
      </div>
      {free.length > 0 && (
        <Select className="w-64" value="" onChange={(e) => e.target.value && onChange({ ...s, fields: [...s.fields, { field: e.target.value }] })}>
          <option value="">+ {t('panels.add_field')}</option>
          {free.map((n) => <option key={n} value={n}>{label(n)}</option>)}
        </Select>
      )}
    </div>
  )
}

const OPS: ConditionOp[] = ['eq', 'neq', 'in', 'not_in', 'empty', 'not_empty']

function FieldSettings({ ff, s, c, sections, index, onChange, onMove }: {
  ff: FormField
  s: Section
  c: Collection
  sections: number
  index: number
  onChange: (f: FormField) => void
  onMove: (to: number) => void
}) {
  const { t } = useTranslation()
  const w = ff.when
  const setWhen = (next: Condition | undefined) => onChange({ ...ff, when: next })
  return (
    <div className="space-y-3 border-t p-3">
      <FormRow label={t('panels.custom_label')}><LabelsInput value={ff.label} onChange={(label) => onChange({ ...ff, label })} /></FormRow>
      <FormRow label={t('panels.hint')}><LabelsInput value={ff.hint} onChange={(hint) => onChange({ ...ff, hint })} /></FormRow>
      <div className="grid gap-3 sm:grid-cols-2">
        <FormRow label={t('panels.width')}>
          <Select value={String(ff.span ?? s.columns)} onChange={(e) => onChange({ ...ff, span: Number(e.target.value) >= s.columns ? undefined : Number(e.target.value) })}>
            {Array.from({ length: s.columns }, (_, i) => i + 1).map((n) => <option key={n} value={n}>{n === s.columns ? t('panels.full_width') : `${n} / ${s.columns}`}</option>)}
          </Select>
        </FormRow>
        {sections > 1 && (
          <FormRow label={t('panels.move_to_section')}>
            <Select value={String(index)} onChange={(e) => onMove(Number(e.target.value))}>
              {Array.from({ length: sections }, (_, i) => <option key={i} value={i}>{t('panels.section_n', { n: i + 1 })}</option>)}
            </Select>
          </FormRow>
        )}
      </div>
      <div className="flex flex-wrap gap-4">
        <Checkbox label={t('panels.readonly')} checked={!!ff.readonly} onChange={(e) => onChange({ ...ff, readonly: e.target.checked || undefined })} />
        <Checkbox label={t('panels.hidden_on_create')} checked={!!ff.hidden_on_create} onChange={(e) => onChange({ ...ff, hidden_on_create: e.target.checked || undefined })} />
        <Checkbox label={t('panels.hidden_on_edit')} checked={!!ff.hidden_on_edit} onChange={(e) => onChange({ ...ff, hidden_on_edit: e.target.checked || undefined })} />
      </div>
      <FormRow label={t('panels.show_when')} hint={t('panels.show_when_hint')}>
        <div className="flex flex-wrap gap-2">
          <div className="w-48"><FieldSelect c={c} system={false} value={w?.field} none={t('panels.always')} filter={(n) => n !== ff.field} onChange={(field) => setWhen(field ? { field, op: w?.op ?? 'not_empty', value: w?.value } : undefined)} /></div>
          {w && (
            <>
              <Select className="w-36" value={w.op} onChange={(e) => setWhen({ ...w, op: e.target.value as ConditionOp })}>
                {OPS.map((op) => <option key={op} value={op}>{t(`panels.op_${op}`)}</option>)}
              </Select>
              {!['empty', 'not_empty'].includes(w.op) && (
                <Input dir="ltr" className="w-48" placeholder={w.op === 'in' || w.op === 'not_in' ? 'a, b, c' : ''}
                  defaultValue={Array.isArray(w.value) ? w.value.join(', ') : w.value === undefined ? '' : String(w.value)}
                  onBlur={(e) => {
                    const raw = e.target.value
                    const parse = (x: string) => (x === 'true' ? true : x === 'false' ? false : x !== '' && !Number.isNaN(Number(x)) ? Number(x) : x)
                    setWhen({ ...w, value: w.op === 'in' || w.op === 'not_in' ? raw.split(',').map((x) => parse(x.trim())).filter((x) => x !== '') : parse(raw.trim()) })
                  }} />
              )}
            </>
          )}
        </div>
      </FormRow>
    </div>
  )
}

/** The list and an empty create form, as a signed-in user with the admin's access would see them. */
function Preview({ r, all }: { r: Resource; all: Collection[] }) {
  const { t } = useTranslation()
  const [state, setState] = useState<ListState>({})
  const [form, setForm] = useState(false)
  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between gap-2">
        <p className="flex items-center gap-1.5 text-xs text-muted-foreground"><Eye className="size-3.5" />{t('panels.preview_hint')}</p>
        <Tabs<'list' | 'form'> value={form ? 'form' : 'list'} onChange={(v) => setForm(v === 'form')} items={[{ value: 'list', label: t('panels.sub_list') }, { value: 'form', label: t('panels.sub_form') }]} />
      </div>
      <div className="rounded-xl border bg-background p-5">
        {form
          ? <ResourceForm resource={r} all={all} id="new" preview onDone={() => {}} onCreated={() => {}} onBack={() => {}} />
          : <ResourceList resource={r} all={all} state={state} onState={setState} onOpen={() => setForm(true)} onCreate={() => setForm(true)} embedded />}
      </div>
    </div>
  )
}

import { useMutation, useQueryClient } from '@tanstack/react-query'
import { ArrowLeftRight, GitFork, Lock, PencilLine, RotateCcw, Settings2, Sparkles, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask, askText } from '@/components/ui/confirm'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { Badge, ErrorNote } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { Switch } from '@/components/ui/switch'
import { Tabs } from '@/components/ui/tabs'
import { SuggestNotes } from '@/features/assistant/assistant'
import { api, ApiError } from '@/lib/api'
import { useInterfaces } from '@/lib/interfaces'
import { modelName } from '@/lib/naming'
import { languageName, useContentLocales } from '@/lib/server-info'
import { collectionLabel, type FieldPreset, FILES, IDENT_RE, isFileField, presetOf, useCollections } from '@/lib/schema'
import type { Collection, Field, FieldType, OnDelete, Relation } from '@/lib/types'

import { FieldFormSettings } from './form-settings'
import { CHOICE_IFACES, ChoicesEditor, filledChoices, InterfaceSettings, interfaceDefaults } from './interface-settings'
import { backRefs, type RelationNames, suggestNames } from './relation-names'

type Tab = 'basic' | 'display' | 'validation' | 'relation'

function blankField(preset: FieldPreset): Field {
  const base = blankBase(preset)
  const d = interfaceDefaults(preset.iface, base)
  return { ...base, ...(d.rules ? { rules: d.rules } : {}), meta: { ...base.meta, ...(d.options ? { options: d.options } : {}) } }
}

function blankBase(preset: FieldPreset): Field {
  const relation: Relation | null =
    preset.group === 'media' ? { kind: 'm2o', collection: FILES, on_delete: 'set_null' }
    : preset.relation === 'm2o' ? { kind: 'm2o', collection: '', on_delete: 'set_null' }
      : preset.relation === 'o2m' ? { kind: 'o2m', collection: '', field: '' }
        : preset.relation === 'm2m' ? { kind: 'm2m', collection: '' }
          : null
  return {
    name: '',
    type: preset.type,
    nullable: true,
    unique: false,
    default: preset.type === 'boolean' ? false : null,
    meta: { interface: preset.iface, labels: {}, notes: {}, width: 'full' },
    rules: { choices: [] },
    translations: null,
    relation,
  }
}

/** Create a field (when `preset` is given) or edit an existing one (`field`). */
export function FieldSheet({ collection, preset, field, onClose, onChangeType }: {
  collection: Collection
  preset?: FieldPreset | null
  field?: Field | null
  onClose: () => void
  /** Back to the type picker, for a new field. */
  onChangeType?: () => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const { locales: contentLocales, defaultLocale } = useContentLocales()
  const qc = useQueryClient()
  const { data: all = [] } = useCollections()
  const { data: catalog = [] } = useInterfaces()
  const editing = !!field
  const open = !!preset || !!field
  const [tab, setTab] = useState<Tab>('basic')
  const [draft, setDraft] = useState<Field | null>(null)
  // Names the user typed; the others follow the Laravel suggestions.
  const [touched, setTouched] = useState<Set<keyof RelationNames>>(new Set())
  // o2m with no foreign key on the target yet: create one (`fk`) on save.
  const [fk, setFk] = useState('')
  const [createFk, setCreateFk] = useState(true)
  // A new field starts with the few settings most fields need; the tabs hold the rest.
  const [quick, setQuick] = useState(true)

  useEffect(() => {
    if (field) setDraft(structuredClone(field))
    else if (preset) setDraft(blankField(preset))
    setTab('basic')
    setQuick(!field)
    setTouched(new Set())
    setFk('')
    setCreateFk(true)
  }, [field, preset])

  // The sheet focuses its close button when it opens; a new field starts at its name.
  useEffect(() => {
    if (!preset) return
    const id = window.setTimeout(() => document.getElementById('field-quick-label')?.focus(), 60)
    return () => window.clearTimeout(id)
  }, [preset])

  const refresh = () => qc.invalidateQueries({ queryKey: ['collections'] })
  const base = `/admin/collections/${collection.name}/fields`
  const save = useMutation({
    mutationFn: (f: Field) =>
      editing
        ? api.patch(`${base}/${field!.name}`, {
            meta: f.meta, rules: { ...f.rules, choices: filledChoices(f) }, nullable: f.nullable, unique: f.unique, default: f.default ?? null,
            ...(f.translations ? { translations: f.translations } : {}),
          })
        : needsFk(f, collection.name, all)
          // The m2o on the target, with this field as its reverse, creates both.
          ? api.post(`/admin/collections/${f.relation!.collection}/fields`, foreignKeyField(fk, collection.name, f))
          : api.post(base, normalize(f)),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })
  const rename = useMutation({
    mutationFn: (to: string) => api.post(`${base}/${field!.name}/rename`, { to }),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`${base}/${field!.name}`),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })

  if (!draft) return <Sheet open={false} onClose={onClose} title=""><div /></Sheet>

  const p = presetOf(draft)
  const auto = !editing && !!draft.relation && !isFileField(draft)
  /** Fills every name the user has not typed from the Laravel suggestions. */
  const suggest = (next: Field, keep: Set<keyof RelationNames>): Field => {
    if (!auto || !next.relation) return next
    const first = suggestNames(collection, next.relation, next.name, all)
    if (!first) return next
    const name = keep.has('name') ? next.name : first.name
    const s = suggestNames(collection, next.relation, name, all)!
    const rel = { ...next.relation } as Record<string, unknown>
    for (const k of ['reverse', 'field', 'junction', 'here', 'there'] as const) {
      if (s[k] !== undefined && !keep.has(k)) rel[k] = s[k]
    }
    if (s.fk !== undefined && !keep.has('fk')) setFk(s.fk)
    return { ...next, name, relation: rel as unknown as Relation }
  }
  const touch = (keys: (keyof RelationNames)[]) => {
    const next = new Set(touched)
    keys.forEach((k) => next.add(k))
    setTouched(next)
    return next
  }
  const set = (patch: Partial<Field>) => {
    const keep = 'name' in patch ? touch(['name']) : touched
    setDraft(suggest({ ...draft, ...patch }, keep))
  }
  const setMeta = (patch: Partial<NonNullable<Field['meta']>>) => set({ meta: { ...draft.meta, ...patch } })
  const setRules = (patch: Partial<NonNullable<Field['rules']>>) => set({ rules: { ...draft.rules, ...patch } })
  const setRelation = (patch: Partial<Relation>) => {
    // Choosing the related collection re-suggests; any other edit is the user's.
    const keys = Object.keys(patch).filter((k) => k !== 'collection') as (keyof RelationNames)[]
    const keep = keys.length ? touch(keys) : new Set(touched)
    // The o2m back-reference belongs to the old target: pick it again.
    if ('collection' in patch) keep.delete('field')
    setDraft(suggest({ ...draft, relation: { ...draft.relation!, ...patch } as Relation }, keep))
  }
  /** Names in both languages; the English one proposes the key until the key is typed. */
  const setLabel = (lang: 'ar' | 'en', v: string) => {
    const labels = { ...draft.meta?.labels, [lang]: v }
    const patch: Partial<Field> = { meta: { ...draft.meta, labels } }
    if (lang === 'en' && !editing && !touched.has('name') && !draft.relation) patch.name = keyFrom(v)
    setDraft(suggest({ ...draft, ...patch }, touched))
  }
  const resetNames = () => {
    setTouched(new Set())
    setDraft(suggest(draft, new Set()))
  }
  const isRelation = !!draft.relation
  const isAlias = draft.type === 'alias'
  const textual = draft.type === 'string' || draft.type === 'text'
  const error = save.error ?? rename.error ?? remove.error
  const nameTaken = !editing && collection.fields.some((f) => f.name === draft.name)
  const nameValid = IDENT_RE.test(draft.name) && !nameTaken
  const target = all.find((c) => c.name === draft.relation?.collection)
  const namesValid = editing || relationNamesValid(draft.relation, fk, createFk, target, backRefs(collection.name, target).length > 0)
  const relationValid = !isRelation || (!!draft.relation!.collection && namesValid)

  return (
    <Sheet
      open={open}
      onClose={onClose}
      title={
        <span className="flex items-center gap-2">
          <span className="grid size-7 place-items-center rounded-md bg-accent text-accent-foreground"><p.icon className="size-4" /></span>
          {editing ? t('field.edit') : t('field.new')}
          <Badge tone="primary">{t(`field.presets.${p.id}`)}</Badge>
        </span>
      }
      description={editing ? <span dir="ltr" className="font-mono">{collection.name}.{draft.name}</span> : undefined}
      footer={
        <>
          {editing && (
            <Button variant="ghost" className="me-auto text-danger hover:bg-danger/10" onClick={() => void ask(t('field.delete_confirm', { name: field!.name }), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
              <Trash2 />{t('field.delete')}
            </Button>
          )}
          {!editing && quick && onChangeType && (
            <Button variant="ghost" className="me-auto" onClick={onChangeType}><ArrowLeftRight />{t('field.change_type')}</Button>
          )}
          {!editing && quick && <Button variant="outline" onClick={() => setQuick(false)}><Settings2 />{t('field.more_settings')}</Button>}
          <Button variant="outline" onClick={onClose}>{t('field.cancel')}</Button>
          <Button disabled={!nameValid || !relationValid || save.isPending} onClick={() => save.mutate(draft)}>
            {editing ? t('field.save') : t('field.create')}
          </Button>
        </>
      }
    >
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      {!editing && quick && (
        <div className="space-y-5">
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('field.label_ar')}>
              <Input id="field-quick-label" dir="rtl" value={draft.meta?.labels?.ar ?? ''} onChange={(e) => setLabel('ar', e.target.value)} />
            </FormRow>
            <FormRow label={t('field.label_en')}>
              <Input dir="ltr" value={draft.meta?.labels?.en ?? ''} onChange={(e) => setLabel('en', e.target.value)} />
            </FormRow>
          </div>
          {isRelation && !isFileField(draft) && (
            <FormRow label={t('field.related_collection')}>
              <Select value={draft.relation!.collection} onChange={(e) => setRelation({ collection: e.target.value })}>
                <option value="">{t('field.pick_collection')}</option>
                {all.filter((c) => !c.name.startsWith('majan_') && !c.source).map((c) => (
                  <option key={c.name} value={c.name}>{collectionLabel(c, locale)}</option>
                ))}
              </Select>
            </FormRow>
          )}
          <FormRow label={t('field.key')} hint={t('field.key_hint')}>
            <Input dir="ltr" className="font-mono" value={draft.name} onChange={(e) => set({ name: ident(e.target.value) })} />
            {nameTaken && <p className="mt-1 text-xs text-danger">{t('field.name_taken')}</p>}
          </FormRow>
          {CHOICE_IFACES.includes(draft.meta?.interface ?? '') && <ChoicesEditor field={draft} onChange={setDraft} />}
          {!isAlias && (
            <div className="space-y-4 rounded-lg border p-4">
              <Switch checked={!draft.nullable} onChange={(v) => set({ nullable: !v })} label={t('field.required')} />
              {textual && (
                <Switch
                  checked={!!draft.translations}
                  onChange={(v) => set({ translations: v ? { required: draft.nullable ? [] : [defaultLocale] } : null })}
                  label={t('field.translatable')}
                />
              )}
            </div>
          )}
          {!draft.nullable && !isAlias && !isRelation && !draft.translations && draft.type !== 'json' && (
            <FormRow label={t('field.default')} hint={t('field.default_required_hint')}>
              {CHOICE_IFACES.includes(draft.meta?.interface ?? '') && filledChoices(draft).length > 0 ? (
                <Select value={draft.default == null ? '' : String(draft.default)} onChange={(e) => set({ default: e.target.value || null })}>
                  <option value="" />
                  {filledChoices(draft).map((c) => <option key={String(c)} value={String(c)}>{String(c)}</option>)}
                </Select>
              ) : (
                <DefaultInput type={draft.type} value={draft.default} onChange={(v) => set({ default: v })} />
              )}
            </FormRow>
          )}
          {isRelation && !isFileField(draft) && draft.relation!.collection && !namesValid && (
            <ErrorNote>{t('field.names_invalid')}</ErrorNote>
          )}
        </div>
      )}

      {(editing || !quick) && (<>
      <Tabs<Tab>
        value={tab}
        onChange={setTab}
        items={[
          { value: 'basic', label: t('field.tab_basic') },
          { value: 'relation', label: t('field.tab_relation'), hidden: !isRelation || isFileField(draft) },
          { value: 'display', label: t('field.tab_display') },
          { value: 'validation', label: t('field.tab_validation'), hidden: isAlias || draft.type === 'boolean' || draft.type === 'json' },
        ]}
      />

      {tab === 'basic' && (
        <div className="space-y-5">
          <FormRow label={t('field.key')} hint={editing ? undefined : t('field.key_hint')}>
            <div className="flex gap-2">
              <Input
                dir="ltr"
                className="font-mono"
                value={draft.name}
                disabled={editing}
                autoFocus={!editing}
                onChange={(e) => set({ name: ident(e.target.value) })}
              />
              {editing && draft.relation?.kind !== 'm2m' && (
                <Button
                  variant="outline"
                  onClick={async () => {
                    const to = await askText(t('field.rename_prompt'), { initial: draft.name, action: t('field.rename'), ltr: true })
                    if (to && to !== draft.name && IDENT_RE.test(to)) rename.mutate(to)
                  }}
                >
                  <PencilLine />{t('field.rename')}
                </Button>
              )}
            </div>
            {nameTaken && <p className="mt-1 text-xs text-danger">{t('field.name_taken')}</p>}
          </FormRow>
          {auto && <AutoNamesNote onReset={touched.size ? resetNames : undefined} />}
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('field.label_ar')}><Input dir="rtl" value={draft.meta?.labels?.ar ?? ''} onChange={(e) => setMeta({ labels: { ...draft.meta?.labels, ar: e.target.value } })} /></FormRow>
            <FormRow label={t('field.label_en')}><Input dir="ltr" value={draft.meta?.labels?.en ?? ''} onChange={(e) => setMeta({ labels: { ...draft.meta?.labels, en: e.target.value } })} /></FormRow>
          </div>
          {editing && (
            <p className="flex items-center gap-2 rounded-md bg-muted px-3 py-2 text-xs text-muted-foreground"><Lock className="size-3.5" />{t('field.immutable')}</p>
          )}
          {!isAlias && (
            <div className="space-y-4 rounded-lg border p-4">
              <Switch checked={!draft.nullable} onChange={(v) => set({ nullable: !v })} label={t('field.required')} hint={t('field.required_hint')} />
              {draft.relation?.kind !== 'm2o' && (
                <Switch checked={!!draft.unique} onChange={(v) => set({ unique: v })} label={t('field.unique')} hint={t('field.unique_hint')} />
              )}
              {textual && (
                <Switch
                  checked={!!draft.translations}
                  disabled={editing}
                  onChange={(v) => set({ translations: v ? { required: draft.nullable ? [] : [defaultLocale] } : null })}
                  label={t('field.translatable')}
                  hint={t('field.translatable_hint')}
                />
              )}
              {textual && draft.translations && (
                <fieldset className="space-y-2">
                  <legend className="text-sm font-medium">{t('settings.required_languages')}</legend>
                  <p className="text-xs text-muted-foreground">{t('settings.required_languages_hint')}</p>
                  <div className="flex flex-wrap gap-x-4 gap-y-2">
                    {contentLocales.map((l) => {
                      const required = draft.translations?.required ?? []
                      return (
                        <Checkbox
                          key={l}
                          label={languageName(l, locale)}
                          checked={required.includes(l)}
                          onChange={(e) => set({ translations: { ...draft.translations, required: e.target.checked ? [...required, l] : required.filter((x) => x !== l) } })}
                        />
                      )
                    })}
                  </div>
                </fieldset>
              )}
            </div>
          )}
          {!isAlias && !isRelation && !draft.translations && draft.type !== 'json' && (
            <FormRow label={t('field.default')}>
              <DefaultInput type={draft.type} value={draft.default} onChange={(v) => set({ default: v })} />
            </FormRow>
          )}
        </div>
      )}

      {tab === 'relation' && isRelation && !namesValid && draft.relation!.kind !== 'o2m' && (
        <div className="mb-4"><ErrorNote>{t('field.names_invalid')}</ErrorNote></div>
      )}
      {tab === 'relation' && isRelation && (
        <RelationEditor
          collection={collection}
          all={all}
          field={draft}
          editing={editing}
          locale={locale}
          onChange={setRelation}
          fk={fk}
          createFk={createFk}
          onFk={(v) => { touch(['fk']); setFk(v) }}
          onCreateFk={setCreateFk}
          onReset={auto && touched.size ? resetNames : undefined}
        />
      )}

      {tab === 'display' && (
        <div className="space-y-5">
          {(!isRelation || !isFileField(draft)) && <InterfaceSettings field={draft} collection={collection} catalog={catalog} onChange={setDraft} />}
          <FormRow label={t('field.width')}>
            <div className="inline-flex rounded-md border p-0.5">
              {(['full', 'half'] as const).map((w) => (
                <button
                  key={w}
                  type="button"
                  onClick={() => setMeta({ width: w })}
                  className={`cursor-pointer rounded px-3 py-1 text-sm ${(draft.meta?.width ?? 'full') === w ? 'bg-primary text-primary-foreground' : 'text-muted-foreground'}`}
                >
                  {t(`field.${w}`)}
                </button>
              ))}
            </div>
          </FormRow>
          {editing && (
            <div className="-mb-2 flex justify-end">
              <SuggestNotes collection={collection.name} field={draft.name} onFill={(notes) => setMeta({ notes: { ...draft.meta?.notes, ...notes } })} />
            </div>
          )}
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('field.note_ar')}><Input dir="rtl" value={draft.meta?.notes?.ar ?? ''} onChange={(e) => setMeta({ notes: { ...draft.meta?.notes, ar: e.target.value } })} /></FormRow>
            <FormRow label={t('field.note_en')}><Input dir="ltr" value={draft.meta?.notes?.en ?? ''} onChange={(e) => setMeta({ notes: { ...draft.meta?.notes, en: e.target.value } })} /></FormRow>
          </div>
          <div className="space-y-4 rounded-lg border p-4">
            <Switch checked={!!draft.meta?.readonly} onChange={(v) => setMeta({ readonly: v })} label={t('field.readonly')} />
            <Switch checked={!!draft.meta?.hidden} onChange={(v) => setMeta({ hidden: v })} label={t('field.hidden')} />
          </div>
          <FieldFormSettings field={draft} collection={collection} onChange={setMeta} />
        </div>
      )}

      {tab === 'validation' && (
        <div className="space-y-5">
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('field.min')} hint={t('field.min_hint')}>
              <Input type="number" value={draft.rules?.min ?? ''} onChange={(e) => setRules({ min: e.target.value === '' ? null : Number(e.target.value) })} />
            </FormRow>
            <FormRow label={t('field.max')}>
              <Input type="number" value={draft.rules?.max ?? ''} onChange={(e) => setRules({ max: e.target.value === '' ? null : Number(e.target.value) })} />
            </FormRow>
          </div>
          {textual && !draft.translations && (
            <FormRow label={t('field.pattern')} hint={t('field.pattern_hint')}>
              <Input dir="ltr" className="font-mono" value={draft.rules?.pattern ?? ''} onChange={(e) => setRules({ pattern: e.target.value || null })} />
            </FormRow>
          )}
        </div>
      )}
      </>)}
    </Sheet>
  )
}

/** Drops empty optional parts before sending a new field to the server. */
function normalize(f: Field): Field {
  const rules = f.rules ?? {}
  const out: Field = { ...f, rules: { ...rules, choices: filledChoices(f) } }
  if (out.relation) {
    // Empty optional names are left to the server.
    const rel = { ...out.relation } as Record<string, unknown>
    for (const k of ['reverse', 'junction', 'here', 'there']) if (k in rel && !rel[k]) delete rel[k]
    out.relation = rel as unknown as Relation
  }
  if (out.type === 'alias') {
    out.nullable = true
    out.default = null
  }
  return out
}

const ident = (v: string) => v.toLowerCase().replace(/[^a-z0-9_]/g, '_')

/** A field key from an English name: `Unit price` → `unit_price`. */
const keyFrom = (label: string) => {
  const k = label.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 60)
  return /^[0-9]/.test(k) ? `f_${k}` : k
}

/** o2m with no foreign key on the target yet: the m2o is created on save. */
const needsFk = (f: Field, owner: string, all: Collection[]) =>
  f.relation?.kind === 'o2m' && !f.relation.field
  && !backRefs(owner, all.find((c) => c.name === f.relation!.collection)).length

/** The m2o field created on the target for an o2m (`f`) from `owner`. */
function foreignKeyField(name: string, owner: string, f: Field): Field {
  return {
    name,
    type: 'big_integer',
    nullable: true,
    unique: false,
    default: null,
    meta: { interface: 'm2o', labels: {}, notes: {}, width: 'full' },
    rules: { choices: [] },
    translations: null,
    relation: { kind: 'm2o', collection: owner, on_delete: 'set_null', reverse: f.name },
  }
}

function relationNamesValid(rel: Relation | null | undefined, fk: string, createFk: boolean, target: Collection | undefined, hasRefs: boolean): boolean {
  if (!rel) return true
  const ok = (v?: string) => !v || IDENT_RE.test(v)
  if ('reverse' in rel && !ok(rel.reverse)) return false
  if (rel.kind === 'o2m') {
    if (rel.field || hasRefs) return !!rel.field
    return createFk && IDENT_RE.test(fk) && !target?.fields.some((f) => f.name === fk)
  }
  if (rel.kind === 'm2m') {
    if (!ok(rel.junction) || !ok(rel.here) || !ok(rel.there)) return false
    if (rel.here && rel.here === rel.there) return false
  }
  return true
}

function AutoNamesNote({ onReset }: { onReset?: () => void }) {
  const { t } = useTranslation()
  return (
    <p className="flex items-center gap-2 rounded-md bg-accent/60 px-3 py-2 text-xs text-accent-foreground">
      <Sparkles className="size-3.5 shrink-0" />
      <span className="me-auto">{t('field.auto_names')}</span>
      {onReset && (
        <button type="button" className="inline-flex items-center gap-1 font-medium underline-offset-2 hover:underline" onClick={onReset}>
          <RotateCcw className="size-3" />{t('field.reset_names')}
        </button>
      )}
    </p>
  )
}

function DefaultInput({ type, value, onChange }: { type: FieldType; value: unknown; onChange: (v: unknown) => void }) {
  if (type === 'boolean') {
    return (
      <Select value={value === true ? 'true' : value === false ? 'false' : ''} onChange={(e) => onChange(e.target.value === '' ? null : e.target.value === 'true')}>
        <option value="">—</option>
        <option value="true">true</option>
        <option value="false">false</option>
      </Select>
    )
  }
  const numeric = ['integer', 'big_integer', 'decimal'].includes(type)
  return (
    <Input
      type={numeric ? 'number' : type === 'date' ? 'date' : 'text'}
      dir="auto"
      value={value === null || value === undefined ? '' : String(value)}
      onChange={(e) => onChange(e.target.value === '' ? null : numeric ? Number(e.target.value) : e.target.value)}
    />
  )
}

function RelationEditor({ collection, all, field, editing, locale, onChange, fk, createFk, onFk, onCreateFk, onReset }: {
  collection: Collection
  all: Collection[]
  field: Field
  editing: boolean
  locale: string
  onChange: (patch: Partial<Relation>) => void
  fk: string
  createFk: boolean
  onFk: (v: string) => void
  onCreateFk: (v: boolean) => void
  onReset?: () => void
}) {
  const { t } = useTranslation()
  const r = field.relation!
  const target = all.find((c) => c.name === r.collection)
  // For o2m: m2o fields on the target that point back here.
  const refs = useMemo(() => backRefs(collection.name, target), [target, collection.name])
  const nameInput = (value: string | undefined, onValue: (v: string) => void, placeholder?: string) => (
    <Input dir="ltr" className="font-mono" value={value ?? ''} placeholder={placeholder} disabled={editing} onChange={(e) => onValue(ident(e.target.value))} />
  )

  return (
    <div className="space-y-5">
      <div className="flex items-center gap-3 rounded-lg border bg-muted/40 p-4 text-sm">
        <Badge tone="primary">{collectionLabel(collection, locale)}</Badge>
        <GitFork className="size-4 text-muted-foreground rtl:-scale-x-100" />
        <span className="text-muted-foreground">{t(`field.presets.${r.kind}`)}</span>
        <GitFork className="size-4 text-muted-foreground rtl:-scale-x-100" />
        <Badge tone="primary">{target ? collectionLabel(target, locale) : '?'}</Badge>
      </div>
      <FormRow label={t('field.related')}>
        <Select value={r.collection} disabled={editing} onChange={(e) => onChange({ collection: e.target.value })}>
          <option value="">—</option>
          {all.map((c) => <option key={c.name} value={c.name}>{collectionLabel(c, locale)} ({c.name})</option>)}
        </Select>
      </FormRow>
      {r.kind === 'm2o' && (
        <FormRow label={t('field.on_delete')}>
          <Select value={r.on_delete ?? 'set_null'} disabled={editing} onChange={(e) => onChange({ on_delete: e.target.value as OnDelete })}>
            {(['set_null', 'cascade', 'restrict'] as const).map((o) => <option key={o} value={o}>{t(`field.on_delete_${o}`)}</option>)}
          </Select>
        </FormRow>
      )}
      {r.kind === 'o2m' && r.collection && (
        refs.length ? (
          <FormRow label={t('field.o2m_field')}>
            <Select value={r.field} disabled={editing} onChange={(e) => onChange({ field: e.target.value })}>
              <option value="">—</option>
              {refs.map((f) => <option key={f.name} value={f.name}>{f.name}</option>)}
            </Select>
          </FormRow>
        ) : editing ? null : (
          <div className="space-y-3 rounded-lg border p-4">
            <Switch
              checked={createFk}
              onChange={onCreateFk}
              label={t('field.o2m_create_fk')}
              hint={t('field.o2m_create_fk_hint', { fk: fk || '…', target: r.collection })}
            />
            {createFk ? (
              <FormRow label={t('field.fk_name')}>{nameInput(fk, onFk)}</FormRow>
            ) : (
              <ErrorNote>{t('field.o2m_none')}</ErrorNote>
            )}
          </div>
        )
      )}
      {(r.kind === 'm2o' || r.kind === 'm2m') && !editing && (
        <FormRow label={t('field.reverse')} hint={t('field.reverse_hint')}>
          {nameInput(r.reverse, (v) => onChange({ reverse: v }), collection.name)}
        </FormRow>
      )}
      {r.kind === 'm2m' && !editing && r.collection && (
        <div className="grid gap-4 sm:grid-cols-3">
          <FormRow label={t('field.junction')}>{nameInput(r.junction, (v) => onChange({ junction: v }))}</FormRow>
          <FormRow label={t('field.junction_here')}>{nameInput(r.here, (v) => onChange({ here: v }))}</FormRow>
          <FormRow label={t('field.junction_there')}>{nameInput(r.there, (v) => onChange({ there: v }))}</FormRow>
        </div>
      )}
      {r.kind === 'm2m' && editing && r.junction && (
        <p className="text-xs text-muted-foreground">{t('field.junction')}: <span dir="ltr" className="font-mono">{r.junction} ({r.here}, {r.there})</span></p>
      )}
      {!editing && r.collection && <NamingPreview owner={collection.name} field={field} fk={createFk ? fk : ''} onReset={onReset} />}
    </div>
  )
}

/** What the relation will create, written the way Laravel names it. */
function NamingPreview({ owner, field, fk, onReset }: { owner: string; field: Field; fk: string; onReset?: () => void }) {
  const { t } = useTranslation()
  const r = field.relation!
  const [from, to] = [modelName(owner), modelName(r.collection)]
  const rows: [string, string][] = []
  let method = ''
  if (r.kind === 'm2o') {
    method = `${from}::${field.name || '…'}() → belongsTo(${to})`
    rows.push([t('field.naming_column'), `${owner}.${field.name} → ${r.collection}.id`])
    if (r.reverse) rows.push([t('field.naming_reverse'), `${r.collection}.${r.reverse} → hasMany(${from})`])
  } else if (r.kind === 'o2m') {
    method = `${from}::${field.name || '…'}() → hasMany(${to})`
    const key = r.field || fk
    if (key) rows.push([t('field.naming_fk'), `${r.collection}.${key} → ${owner}.id`])
  } else {
    method = `${from}::${field.name || '…'}() → belongsToMany(${to})`
    if (r.junction) rows.push([t('field.naming_pivot'), `${r.junction} (${r.here}, ${r.there})`])
    if (r.reverse) rows.push([t('field.naming_reverse'), `${r.collection}.${r.reverse} → belongsToMany(${from})`])
  }
  return (
    <div className="rounded-lg border bg-muted/40 p-4 text-xs">
      <div className="mb-2 flex items-center gap-2 font-medium">
        <Sparkles className="size-3.5 text-primary" />
        <span className="me-auto">{t('field.naming_title')}</span>
        {onReset && (
          <button type="button" className="inline-flex items-center gap-1 text-muted-foreground hover:text-foreground" onClick={onReset}>
            <RotateCcw className="size-3" />{t('field.reset_names')}
          </button>
        )}
      </div>
      <p dir="ltr" className="text-flow font-mono text-primary">{method}</p>
      <dl className="mt-2 space-y-1">
        {rows.map(([k, v]) => (
          <div key={k} className="flex gap-3">
            <dt className="w-28 shrink-0 text-muted-foreground">{k}</dt>
            <dd dir="ltr" className="text-flow font-mono">{v}</dd>
          </div>
        ))}
      </dl>
    </div>
  )
}

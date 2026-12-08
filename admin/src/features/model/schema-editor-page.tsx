import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Columns2, Database, ExternalLink, EyeOff, GitFork, GripVertical, Languages, Lock, Maximize2, Plus, Settings2, Trash2 } from 'lucide-react'
import { type DragEvent, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useNavigate, useParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { Switch } from '@/components/ui/switch'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { archiveFields, coerce, sortFields } from '@/lib/kinds'
import { collectionLabel, columnFields, fieldLabel, type FieldPreset, isFileField, presetOf, useCollection, useCollections } from '@/lib/schema'
import { type Collection, type Field, SEARCH_LANGUAGES, type SearchLanguage } from '@/lib/types'

import { FieldSheet } from './field-sheet'
import { FieldTypePicker } from './field-type-picker'
import { GroupsEditor } from './form-settings'
import { PresentationEditor } from './presentation-editor'
import { WorkflowEditor } from './workflow-editor'

export function SchemaEditorPage() {
  const { name = '' } = useParams()
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const { data: collection, isLoading } = useCollection(name)
  const [picking, setPicking] = useState(false)
  const [preset, setPreset] = useState<FieldPreset | null>(null)
  const [editing, setEditing] = useState<Field | null>(null)
  const [settings, setSettings] = useState(false)

  if (isLoading) return <Skeleton className="h-96" />
  if (!collection) return <EmptyState icon={Database} title={t('common.error')} />

  return (
    <>
      <PageHeader
        title={collectionLabel(collection, locale)}
        description={
          <>
            <span dir="ltr" className="font-mono text-xs">/api/v1/items/{collection.name}</span>
            {collection.source && (
              <span className="mt-1 block text-xs">
                {t('adopt.editor_note')} <bdi dir="ltr" className="font-mono">{collection.source.schema}.{collection.source.table}</bdi>
              </span>
            )}
          </>
        }
        actions={
          <>
            <Link to={`/content/${collection.name}`}><Button variant="outline"><ExternalLink />{t('model.content')}</Button></Link>
            <Button variant="outline" onClick={() => setSettings(true)}><Settings2 />{t('model.settings')}</Button>
            <Button onClick={() => setPicking(true)}><Plus />{t('model.add_field')}</Button>
          </>
        }
      />

      <div className="grid items-start gap-6 xl:grid-cols-[minmax(0,1fr)_288px]">
        <FieldList collection={collection} locale={locale} onEdit={setEditing} onAdd={() => setPicking(true)} />
        <RelationsPanel collection={collection} locale={locale} />
      </div>

      <FieldTypePicker
        open={picking}
        onClose={() => setPicking(false)}
        onPick={(p) => {
          setPicking(false)
          setPreset(p)
        }}
      />
      <FieldSheet
        collection={collection}
        preset={preset}
        field={editing}
        onClose={() => {
          setPreset(null)
          setEditing(null)
        }}
        onChangeType={() => {
          setPreset(null)
          setPicking(true)
        }}
      />
      <CollectionSettings collection={collection} open={settings} onClose={() => setSettings(false)} />
    </>
  )
}

function FieldList({ collection, locale, onEdit, onAdd }: { collection: Collection; locale: string; onEdit: (f: Field) => void; onAdd: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [order, setOrder] = useState(collection.fields.map((f) => f.name))
  const [dragging, setDragging] = useState<string | null>(null)
  useEffect(() => setOrder(collection.fields.map((f) => f.name)), [collection.fields])

  const width = useMutation({
    mutationFn: ({ field, width }: { field: string; width: 'half' | 'full' }) => {
      const f = collection.fields.find((x) => x.name === field)!
      return api.patch(`/admin/collections/${collection.name}/fields/${field}`, { meta: { ...f.meta, width } })
    },
    onSettled: () => qc.invalidateQueries({ queryKey: ['collections'] }),
  })
  const reorder = useMutation({
    mutationFn: (names: string[]) => api.put(`/admin/collections/${collection.name}/fields-order`, { order: names }),
    onSettled: () => qc.invalidateQueries({ queryKey: ['collections'] }),
  })

  const onDragOver = (e: DragEvent, over: string) => {
    e.preventDefault()
    if (!dragging || dragging === over) return
    const next = order.filter((n) => n !== dragging)
    next.splice(next.indexOf(over) + (order.indexOf(dragging) < order.indexOf(over) ? 1 : 0), 0, dragging)
    setOrder(next)
  }

  const fields = order.map((n) => collection.fields.find((f) => f.name === n)).filter((f): f is Field => !!f)

  if (!fields.length) {
    return <EmptyState icon={Plus} title={t('model.no_fields')} hint={t('model.no_fields_hint')} action={<Button onClick={onAdd}><Plus />{t('model.add_field')}</Button>} />
  }

  return (
    <div>
      <p className="mb-3 flex items-center gap-2 text-xs text-muted-foreground">
        <Lock className="size-3.5" />{t('model.system_fields')}
      </p>
      {/* Same two-column grid as the item form: what you arrange here is what editors see. */}
      <ul className="grid grid-cols-2 gap-2">
        {fields.map((f) => {
          const p = presetOf(f)
          return (
            <li
              key={f.name}
              draggable
              onDragStart={() => setDragging(f.name)}
              onDragOver={(e) => onDragOver(e, f.name)}
              onDragEnd={() => {
                setDragging(null)
                if (order.join() !== collection.fields.map((x) => x.name).join()) reorder.mutate(order)
              }}
              className={cn(
                'group flex min-w-0 items-center gap-3 rounded-lg border bg-card px-3 py-2.5 transition-colors hover:border-primary/40',
                f.meta?.width === 'half' ? 'col-span-2 sm:col-span-1' : 'col-span-2',
                dragging === f.name && 'border-primary bg-accent/60 opacity-70',
              )}
            >
              <GripVertical className="size-4 shrink-0 cursor-grab text-muted-foreground/60" aria-label={t('model.drag')} />
              <span className="grid size-8 shrink-0 place-items-center rounded-md bg-accent text-accent-foreground"><p.icon className="size-4" /></span>
              <button type="button" onClick={() => onEdit(f)} className="min-w-0 flex-1 cursor-pointer text-start">
                <span className="flex items-center gap-2">
                  <span className="truncate font-medium">{fieldLabel(f, locale)}</span>
                  {!f.nullable && f.type !== 'alias' && <span className="text-danger" title={t('field.required')}>*</span>}
                </span>
                <span dir="ltr" className="text-flow block truncate font-mono text-xs text-muted-foreground">{f.name}</span>
              </button>
              <div className="hidden flex-wrap items-center justify-end gap-1 md:flex">
                <Badge>{t(`field.presets.${p.id}`)}</Badge>
                {f.relation && (
                  <Badge tone="primary" className="gap-1"><GitFork className="size-3" />{f.relation.collection}</Badge>
                )}
                {f.translations && <Badge tone="success" className="gap-1"><Languages className="size-3" />i18n</Badge>}
                {f.unique && <Badge>{t('field.unique')}</Badge>}
                {f.meta?.hidden && <Badge className="gap-1"><EyeOff className="size-3" /></Badge>}
              </div>
              <button
                type="button"
                onClick={() => width.mutate({ field: f.name, width: f.meta?.width === 'half' ? 'full' : 'half' })}
                title={t(f.meta?.width === 'half' ? 'model.make_full' : 'model.make_half')}
                aria-label={t(f.meta?.width === 'half' ? 'model.make_full' : 'model.make_half')}
                className="grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground opacity-0 transition-opacity hover:bg-muted hover:text-foreground focus-visible:opacity-100 group-hover:opacity-100"
              >
                {f.meta?.width === 'half' ? <Maximize2 className="size-3.5" /> : <Columns2 className="size-3.5" />}
              </button>
            </li>
          )
        })}
      </ul>
      <button type="button" onClick={onAdd} className="mt-2 flex h-11 w-full items-center justify-center gap-1.5 rounded-lg border border-dashed text-sm text-muted-foreground transition-colors hover:border-primary hover:text-primary">
        <Plus className="size-4" />{t('model.add_field')}
      </button>
    </div>
  )
}

/** Relations from and to this collection, so the model reads as a graph. */
function RelationsPanel({ collection, locale }: { collection: Collection; locale: string }) {
  const { t } = useTranslation()
  const { data: all = [] } = useCollections()
  const out = collection.fields.filter((f) => f.relation && !isFileField(f))
  const incoming = all.flatMap((c) =>
    c.name === collection.name ? [] : c.fields.filter((f) => f.relation?.kind === 'm2o' && f.relation.collection === collection.name).map((f) => ({ c, f })),
  )
  const name = (n: string) => {
    const c = all.find((x) => x.name === n)
    return c ? collectionLabel(c, locale) : n
  }
  return (
    <aside className="space-y-4 xl:sticky xl:top-0">
      <Card className="p-4">
        <h2 className="mb-3 text-sm font-semibold">{t('model.relations')}</h2>
        {!out.length && !incoming.length ? (
          <p className="text-xs leading-5 text-muted-foreground">{t('model.no_relations')}</p>
        ) : (
          <ul className="space-y-2 text-sm">
            {out.map((f) => (
              <li key={f.name} className="flex items-center gap-2">
                <GitFork className="size-3.5 shrink-0 text-primary rtl:-scale-x-100" />
                <span dir="ltr" className="truncate font-mono text-xs">{f.name}</span>
                <span className="ms-auto shrink-0 text-xs text-muted-foreground">{t(`field.presets.${f.relation!.kind}`)}</span>
                <Link to={`/model/${f.relation!.collection}`} className="shrink-0 text-xs font-medium text-primary hover:underline">{name(f.relation!.collection)}</Link>
              </li>
            ))}
            {incoming.map(({ c, f }) => (
              <li key={`${c.name}.${f.name}`} className="flex items-center gap-2 text-muted-foreground">
                <GitFork className="size-3.5 shrink-0 -scale-y-100 rtl:-scale-x-100" />
                <Link to={`/model/${c.name}`} className="truncate text-xs font-medium text-foreground hover:underline">{collectionLabel(c, locale)}</Link>
                <span dir="ltr" className="ms-auto truncate font-mono text-xs">.{f.name}</span>
              </li>
            ))}
          </ul>
        )}
      </Card>
      <Card className="p-4 text-xs leading-5 text-muted-foreground">
        <p className="mb-1 font-medium text-foreground">{t('model.api')}</p>
        <p dir="ltr" className="text-flow font-mono">GET /api/v1/items/{collection.name}</p>
        <p dir="ltr" className="text-flow font-mono">POST /api/v1/items/{collection.name}</p>
        <p dir="ltr" className="text-flow font-mono">PATCH /api/v1/items/{collection.name}/:id</p>
      </Card>
    </aside>
  )
}

function CollectionSettings({ collection, open, onClose }: { collection: Collection; open: boolean; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const navigate = useNavigate()
  const { data: all = [] } = useCollections()
  const [labels, setLabels] = useState(collection.labels ?? {})
  const [meta, setMeta] = useState(collection.meta ?? {})
  const [confirmName, setConfirmName] = useState('')
  useEffect(() => {
    setLabels(collection.labels ?? {})
    setMeta(collection.meta ?? {})
    setConfirmName('')
  }, [collection, open])

  const save = useMutation({
    mutationFn: () => api.patch(`/admin/collections/${collection.name}`, { labels, meta }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['collections'] })
      onClose()
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/collections/${collection.name}`),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['collections'] })
      navigate('/model')
    },
  })
  const error = save.error ?? remove.error
  const referencedBy = all.flatMap((c) =>
    c.name === collection.name ? [] : c.fields.filter((f) => f.relation?.collection === collection.name && f.relation.kind !== 'o2m').map((f) => `${c.name}.${f.name}`),
  )

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={t('model.settings')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={save.isPending} onClick={() => save.mutate()}>{t('model.save')}</Button>
        </>
      }
    >
      <div className="space-y-4">
        {error && <ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote>}
        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('model.label_ar')}><Input dir="rtl" value={labels.ar ?? ''} onChange={(e) => setLabels({ ...labels, ar: e.target.value })} /></FormRow>
          <FormRow label={t('model.label_en')}><Input dir="ltr" value={labels.en ?? ''} onChange={(e) => setLabels({ ...labels, en: e.target.value })} /></FormRow>
        </div>
        <FormRow label={t('model.display_template')} hint={t('model.display_template_hint')}>
          <Input dir="ltr" className="font-mono" value={meta.display_template ?? ''} placeholder="{{title}}" onChange={(e) => setMeta({ ...meta, display_template: e.target.value || null })} />
        </FormRow>
        <FormRow label={t('presentation.title')} hint={t('presentation.hint')}>
          <PresentationEditor collection={collection} value={meta.presentation} onChange={(presentation) => setMeta({ ...meta, presentation })} />
        </FormRow>
        <FormRow label={t('model.sort_field')}>
          <Select value={meta.sort_field ?? ''} onChange={(e) => setMeta({ ...meta, sort_field: e.target.value || null })}>
            <option value="">—</option>
            {['id', 'created_at', 'updated_at', ...columnFields(collection).map((f) => f.name)].flatMap((n) => [
              <option key={n} value={n}>{n} ↑</option>,
              <option key={`-${n}`} value={`-${n}`}>{n} ↓</option>,
            ])}
          </Select>
        </FormRow>

        <FormRow label={t('preview.url')} hint={t('preview.url_hint')}>
          <Input dir="ltr" className="font-mono" value={meta.preview_url ?? ''} placeholder="https://example.com/posts/{{slug}}?preview={{token}}" onChange={(e) => setMeta({ ...meta, preview_url: e.target.value.trim() || null })} />
        </FormRow>

        <Switch checked={!!meta.singleton} onChange={(v) => setMeta({ ...meta, singleton: v })} label={t('kinds.singleton')} hint={t('kinds.singleton_hint')} />
        <FormRow label={t('kinds.sort')} hint={t('kinds.sort_hint')}>
          <Select value={meta.sort ?? ''} onChange={(e) => setMeta({ ...meta, sort: e.target.value || null })}>
            <option value="">—</option>
            {sortFields(collection).map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, i18n.resolvedLanguage ?? 'ar')}</option>)}
          </Select>
        </FormRow>
        <FormRow label={t('kinds.archive')} hint={t('kinds.archive_hint')}>
          <div className="grid gap-2 sm:grid-cols-3">
            <Select aria-label={t('kinds.archive_field')} value={meta.archive?.field ?? ''} onChange={(e) => {
              const f = archiveFields(collection).find((x) => x.name === e.target.value)
              setMeta({ ...meta, archive: f ? { field: f.name, value: f.type === 'boolean' ? true : 'archived', unarchive: f.type === 'boolean' ? false : (f.nullable ? null : '') } : null })
            }}>
              <option value="">{t('kinds.archive_none')}</option>
              {archiveFields(collection).map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, i18n.resolvedLanguage ?? 'ar')}</option>)}
            </Select>
            {meta.archive && (
              <>
                <Input dir="ltr" aria-label={t('kinds.archive_value')} placeholder={t('kinds.archive_value')} value={String(meta.archive.value ?? '')}
                  onChange={(e) => setMeta({ ...meta, archive: { ...meta.archive!, value: coerce(archiveFields(collection).find((x) => x.name === meta.archive!.field), e.target.value) } })} />
                <Input dir="ltr" aria-label={t('kinds.unarchive_value')} placeholder={t('kinds.unarchive_value')} value={meta.archive.unarchive === null || meta.archive.unarchive === undefined ? '' : String(meta.archive.unarchive)}
                  onChange={(e) => {
                    const f = archiveFields(collection).find((x) => x.name === meta.archive!.field)
                    setMeta({ ...meta, archive: { ...meta.archive!, unarchive: e.target.value === '' && f?.nullable ? null : coerce(f, e.target.value) } })
                  }} />
              </>
            )}
          </div>
        </FormRow>

        <FormRow label={t('workflow.title')} hint={t('workflow.hint')}>
          <WorkflowEditor collection={collection} value={meta.workflow} onChange={(workflow) => setMeta({ ...meta, workflow })} />
        </FormRow>

        <Switch checked={!!meta.versioning} onChange={(v) => setMeta({ ...meta, versioning: v })} label={t('model.versioning')} hint={t('model.versioning_hint')} />

        <Switch checked={!!meta.search} onChange={(v) => setMeta({ ...meta, search: v ? { language: 'arabic' } : null })} label={t('model.search')} hint={t('model.search_hint')} />
        {meta.search && (
          <FormRow label={t('model.search_language')} hint={t('model.search_language_hint')}>
            <Select value={meta.search.language ?? 'arabic'} onChange={(e) => setMeta({ ...meta, search: { language: e.target.value as SearchLanguage } })}>
              {SEARCH_LANGUAGES.map((l) => <option key={l} value={l}>{t(`model.search_lang.${l}`)}</option>)}
            </Select>
          </FormRow>
        )}

        <FormRow label={t('form.groups')} hint={t('form.groups_hint')}>
          <GroupsEditor value={meta.groups ?? []} onChange={(groups) => setMeta({ ...meta, groups })} />
        </FormRow>

        <div className="mt-6 rounded-lg border border-danger/30 p-4">
          <p className="text-sm font-medium text-danger">{t('model.delete')}</p>
          {referencedBy.length > 0 ? (
            <p className="text-flow mt-1 text-xs text-muted-foreground" dir="ltr">{referencedBy.join(', ')}</p>
          ) : (
            <>
              <p className="mt-1 text-xs text-muted-foreground">{t('model.delete_confirm', { name: collection.name })}</p>
              <div className="mt-3 flex gap-2">
                <Input dir="ltr" className="font-mono" value={confirmName} onChange={(e) => setConfirmName(e.target.value)} />
                <Button variant="danger" disabled={confirmName !== collection.name || remove.isPending} onClick={() => remove.mutate()}>
                  <Trash2 />{t('model.delete')}
                </Button>
              </div>
            </>
          )}
        </div>
      </div>
    </Dialog>
  )
}

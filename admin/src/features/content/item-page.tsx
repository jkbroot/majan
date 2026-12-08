import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Archive, ArchiveRestore, Check, CircleCheck, Eye, History, Link2, MessageSquare, Trash2, Zap } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useNavigate, useParams, useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { TranslateButton } from '@/features/assistant/assistant'
import { ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { type ItemsEvent, useItemsChanged } from '@/lib/realtime'
import { missingRequired } from '@/lib/form'
import { useItemLabel, viewOf } from '@/lib/display'
import { useCollection } from '@/lib/schema'
import { cn } from '@/lib/cn'
import { useContentLocale, useContentLocales, useServerInfo } from '@/lib/server-info'
import type { Field, Row } from '@/lib/types'
import { useShortcut } from '@/lib/shortcuts'
import { useMedia } from '@/lib/use-media'

import { CommentsSheet, useComments } from './comments'
import { ItemFlowsSheet, useItemFlows } from './item-flows'
import { ItemForm } from './item-form'
import { PresenceAvatars, usePresence } from './presence'
import { PreviewPane } from './preview'
import { isArchived } from '@/lib/kinds'
import { RevisionsSheet } from './revisions'
import { SaveButton } from './save-button'
import { ShareSheet } from './share'
import { type Version, VersionStrip, VersionSwitcher } from './versions'
import { WorkflowBar } from './workflow-bar'

type Values = Record<string, unknown>

/** Converts form values to an API payload: relations become ids, only changed keys are sent. */
export function toPayload(fields: Field[], values: Values, original: Values | null): Values {
  const out: Values = {}
  for (const f of fields) {
    if (!(f.name in values) || f.relation?.kind === 'o2m' || f.meta?.readonly) continue
    let v = values[f.name]
    if (f.relation?.kind === 'm2o') v = v && typeof v === 'object' ? (v as Row).id : (v ?? null)
    if (f.relation?.kind === 'm2m') v = ((v as Row[]) ?? []).map((r) => r.id)
    const before = original?.[f.name]
    const beforeNorm =
      f.relation?.kind === 'm2o' ? (before && typeof before === 'object' ? (before as Row).id : before ?? null)
        : f.relation?.kind === 'm2m' ? ((before as Row[]) ?? []).map((r) => r.id)
          : before
    if (original && JSON.stringify(beforeNorm) === JSON.stringify(v)) continue
    out[f.name] = v
  }
  return out
}

export function ItemPage() {
  const { name = '', id = 'new' } = useParams()
  const isNew = id === 'new'
  const { t } = useTranslation()
  const itemName = useItemLabel()
  const navigate = useNavigate()
  const qc = useQueryClient()
  const { data: collection } = useCollection(name)
  const [params, setParams] = useSearchParams()
  const versioned = !isNew && !!collection?.meta?.versioning
  const versionKey = versioned ? params.get('version') : null
  const pickVersion = (key: string | null) => setParams((p) => {
    if (key) p.set('version', key)
    else p.delete('version')
    return p
  }, { replace: true })
  const [values, setValues] = useState<Values>({})
  const [savedAt, setSavedAt] = useState<number | null>(null)
  // "Save and create new": where to go after the save, the form reset it needs, and the item it made.
  const next = useRef<'new' | null>(null)
  const [fresh, setFresh] = useState(0)
  const [created, setCreated] = useState<string | number | null>(null)
  useEffect(() => {
    if (!isNew) setCreated(null)
  }, [isNew])
  const submitRef = useRef<(then?: 'new') => void>(() => {})
  // Always claimed, so the browser's own save dialog never opens over the form.
  useShortcut('mod+s', () => submitRef.current(), { inFields: true, claim: true })
  useShortcut('mod+shift+s', () => submitRef.current('new'), { inFields: true, claim: true })
  // The side panel open next to the form (`?panel=`); `comments=1` is the old link.
  const panel: Panel | null = isNew ? null
    : (PANELS as readonly string[]).includes(params.get('panel') ?? '') ? params.get('panel') as Panel
      : params.get('comments') === '1' ? 'comments' : null
  const showPanel = (next: Panel | null) => setParams((p) => {
    p.delete('comments')
    if (next) p.set('panel', next)
    else p.delete('panel')
    return p
  }, { replace: true })
  const wide = useWide()
  const comments = useComments(name, id, !isNew)
  const itemFlows = useItemFlows(name, id, !isNew && !!collection)
  const canPreview = !isNew && !!collection?.meta?.preview_url
  const previewOpen = canPreview && params.get('preview') === '1'
  const showPreview = (open: boolean) => setParams((p) => {
    if (open) p.set('preview', '1')
    else p.delete('preview')
    return p
  }, { replace: true })
  const contentLocale = useContentLocale()
  // A field clicked in the preview: its group opens, then it gets the focus.
  const [reveal, setReveal] = useState<{ field: string; at: number } | null>(null)
  const onPreviewEdit = useCallback((field: string) => setReveal({ field, at: Date.now() }), [])
  useEffect(() => {
    if (!reveal) return
    const frame = requestAnimationFrame(() => {
      const box = document.querySelector<HTMLElement>(`[data-field="${CSS.escape(reveal.field)}"]`)
      if (!box) return
      box.scrollIntoView({ behavior: 'smooth', block: 'center' })
      box.querySelector<HTMLElement>('input, textarea, select, [contenteditable="true"], button')?.focus({ preventScroll: true })
    })
    return () => cancelAnimationFrame(frame)
  }, [reveal])
  // The field being edited here, shared with others on the item.
  const [focused, setFocused] = useState<string | null>(null)
  const viewers = usePresence(name, id, focused, !isNew && !!collection)
  const busy = useMemo(() => {
    const out: Record<string, string[]> = {}
    for (const v of viewers) if (v.field) (out[v.field] ??= []).push(v.name)
    return out
  }, [viewers])
  // A field a condition makes required, left empty at the last save attempt.
  const [missing, setMissing] = useState<string | null>(null)
  // Set when someone else changes or deletes this item while it is open.
  const [remote, setRemote] = useState<'changed' | 'deleted' | null>(null)
  const dirtyRef = useRef(false)
  // Our own saves echo back as events; ignore them while saving and just after.
  const ownWriteUntil = useRef(0)

  const fields = useMemo(() => (collection?.fields ?? []).filter((f) => !f.meta?.hidden), [collection])
  // The workflow state moves only through its transitions (the bar above the form).
  const workflow = collection?.meta?.workflow ?? null
  // The model's staff form (`meta.presentation.staff.form`) picks and orders the fields shown.
  const formFields = useMemo(() => {
    const rest = fields.filter((f) => f.name !== workflow?.field)
    const order = viewOf(collection, 'staff')?.form ?? []
    if (!order.length) return rest
    return order.map((n) => rest.find((f) => f.name === n)).filter((f): f is Field => !!f)
  }, [fields, workflow, collection])
  const { locales: contentLocales } = useContentLocales()
  const shareLinks = !!useServerInfo().data?.share_links
  // Relations are loaded as rows so pickers can display them; translations come as full objects.
  const select = useMemo(() => ['*', ...fields.filter((f) => f.relation).map((f) => `${f.name}.*`)].join(','), [fields])

  const item = useQuery({
    queryKey: ['item', name, id, select],
    queryFn: () => api.get<{ data: Row }>(`/admin/items/${name}/${id}`, { fields: select }).then((r) => r.data),
    enabled: !isNew && !!collection,
  })
  // An open version: the item as the version shows it.
  const version = useQuery({
    queryKey: ['version', name, id, versionKey, select],
    queryFn: () => api.get<{ data: Version; item: Row }>(`/admin/items/${name}/${id}/versions/${versionKey}`, { fields: select }),
    enabled: !!versionKey && !!collection,
  })
  const shown = versionKey ? version.data?.item : item.data

  // `?prefill=field:id` (from a one-to-many list) starts a new item pointing at that row.
  const prefill = useMemo(() => {
    const [field, key] = (params.get('prefill') ?? '').split(':')
    const f = fields.find((x) => x.name === field && x.relation?.kind === 'm2o')
    return f && /^\d+$/.test(key ?? '') && f.relation ? { field: f.name, collection: f.relation.collection, id: Number(key) } : null
  }, [params, fields])
  const prefilled = useQuery({
    queryKey: ['item', prefill?.collection, prefill?.id, 'prefill'],
    queryFn: () => api.get<{ data: Row }>(`/admin/items/${prefill!.collection}/${prefill!.id}`).then((r) => r.data),
    enabled: isNew && !!prefill,
  })
  useEffect(() => {
    if (isNew) {
      const defaults: Values = {}
      for (const f of fields) if (f.default !== null && f.default !== undefined) defaults[f.name] = f.default
      if (prefill) defaults[prefill.field] = { id: prefill.id }
      setValues(defaults)
    } else if (shown) setValues(shown)
  }, [isNew, shown, fields, prefill, fresh])
  // The prefilled row arrives later: name it without touching what was typed meanwhile.
  useEffect(() => {
    const row = prefilled.data
    if (!isNew || !prefill || !row) return
    setValues((prev) => ((prev[prefill.field] as Row | null | undefined)?.id === prefill.id ? { ...prev, [prefill.field]: row } : prev))
  }, [isNew, prefill, prefilled.data])

  const onRemote = useCallback((e: ItemsEvent) => {
    if (isNew || Date.now() < ownWriteUntil.current || (e.keys.length > 0 && !e.keys.includes(Number(id)))) return
    if (e.action === 'delete' && e.keys.includes(Number(id))) return setRemote('deleted')
    if (e.action !== 'update') return
    // Without local edits, just show the new version; otherwise let the editor decide.
    if (dirtyRef.current) setRemote('changed')
    else void qc.invalidateQueries({ queryKey: ['item', name, id] })
  }, [isNew, id, name, qc])
  useItemsChanged(name, onRemote)

  const save = useMutation({
    mutationFn: (payload: Values) => {
      if (versionKey) return api.patch<{ data: Row }>(`/admin/items/${name}/${id}/versions/${versionKey}`, { delta: payload })
      ownWriteUntil.current = Number.POSITIVE_INFINITY
      return isNew ? api.post<{ data: Row }>(`/admin/items/${name}`, payload) : api.patch<{ data: Row }>(`/admin/items/${name}/${id}`, payload)
    },
    onSettled: () => {
      ownWriteUntil.current = Date.now() + 2000
    },
    onError: () => {
      next.current = null
    },
    onSuccess: async (res) => {
      await qc.invalidateQueries({ queryKey: ['items', name] })
      if (next.current === 'new') {
        next.current = null
        setMissing(null)
        setSavedAt(null)
        if (isNew) {
          setCreated(res.data.id as string | number)
          setFresh((n) => n + 1)
          window.scrollTo({ top: 0 })
        } else {
          await qc.invalidateQueries({ queryKey: ['item', name, id] })
          navigate(`/content/${name}/new`)
        }
        return
      }
      if (isNew) navigate(`/content/${name}/${res.data.id}`, { replace: true })
      else if (versionKey) {
        await qc.invalidateQueries({ queryKey: ['version', name, id, versionKey] })
        await qc.invalidateQueries({ queryKey: ['versions', name, id] })
        setSavedAt(Date.now())
      } else {
        await qc.invalidateQueries({ queryKey: ['item', name, id] })
        setSavedAt(Date.now())
      }
    },
  })
  const remove = useMutation({
    mutationFn: () => {
      ownWriteUntil.current = Number.POSITIVE_INFINITY
      return api.delete(`/admin/items/${name}/${id}`)
    },
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['items', name] })
      navigate(`/content/${name}`)
    },
  })

  if (!collection || (!isNew && item.isLoading) || (versionKey && version.isLoading)) return <Skeleton className="h-96" />

  let payload = toPayload(fields, values, isNew ? null : (shown ?? null))
  // Versions hold columns only; links in other tables are edited on the published item.
  if (versionKey) payload = Object.fromEntries(Object.entries(payload).filter(([k]) => !fields.find((f) => f.name === k)?.relation || fields.find((f) => f.name === k)?.relation?.kind === 'm2o'))
  const dirty = isNew || Object.keys(payload).length > 0
  dirtyRef.current = dirty && !isNew
  const error = save.error ?? remove.error ?? item.error ?? version.error
  const canSaveNew = !versionKey && !collection.meta?.singleton
  const submit = (then?: 'new') => {
    if (save.isPending || (then === 'new' && !canSaveNew)) return
    if (!dirty) {
      if (then === 'new') navigate(`/content/${name}/new`)
      return
    }
    // Drafts may stay incomplete; publishing checks them on the server.
    const m = versionKey ? undefined : missingRequired(fields, values)
    setMissing(m?.name ?? null)
    if (m) return
    next.current = then ?? null
    save.mutate(payload)
  }
  submitRef.current = submit
  const errorField = error instanceof ApiError ? /field `([a-z0-9_]+)`/.exec(error.message)?.[1] : undefined

  const rail: { id: Panel; icon: typeof History; label: string; count?: number }[] = [
    { id: 'comments', icon: MessageSquare, label: t('comments.title'), count: comments.data?.data.length },
    { id: 'history', icon: History, label: t('history.title') },
    ...(shareLinks ? [{ id: 'share' as const, icon: Link2, label: t('share.open') }] : []),
    ...(itemFlows.data?.length ? [{ id: 'flows' as const, icon: Zap, label: t('item_flows.title'), count: itemFlows.data.length }] : []),
  ]
  // A plain function, not a component: a component defined here would remount
  // (and lose what is typed in it) on every render.
  const renderPanel = (p: Panel, docked?: boolean) => {
    const close = () => showPanel(null)
    if (p === 'comments') return <CommentsSheet collection={name} id={id} open onClose={close} docked={docked} />
    if (p === 'history') return <RevisionsSheet collection={collection} id={id} open onClose={close} dirty={dirty} docked={docked} />
    if (p === 'share') return <ShareSheet collection={collection} id={id} open onClose={close} docked={docked} />
    return <ItemFlowsSheet collection={name} id={id} open onClose={close} docked={docked} />
  }

  const title = isNew ? t('content.new_item') : itemName(collection, values).title
  return (
    <>
      <PageHeader
        title={title}
        description={isNew ? undefined : (
          <span className="flex flex-wrap items-center gap-3">
            {title !== `#${id}` && !title.startsWith(`#${id} `) && <span className="tabular-nums">#{id}</span>}
            <PresenceAvatars viewers={viewers} />
          </span>
        )}
        actions={
          <>
            <TranslateButton collection={name} fields={fields} values={values} locales={contentLocales} onFill={(f, v) => setValues((prev) => ({ ...prev, [f]: v }))} />
            {versioned && <VersionSwitcher collection={name} id={id} current={versionKey} onPick={pickVersion} />}
            {canPreview && (
              <Button variant="outline" aria-pressed={previewOpen} onClick={() => showPreview(!previewOpen)}>
                <Eye />{t('preview.open')}
              </Button>
            )}
            {!isNew && !versionKey && collection.meta?.archive && (
              <Button variant="outline" disabled={dirty || save.isPending} title={dirty ? t('kinds.save_first') : undefined}
                onClick={() => {
                  const a = collection.meta!.archive!
                  save.mutate({ [a.field]: isArchived(a, values) ? (a.unarchive ?? null) : a.value })
                }}>
                {isArchived(collection.meta.archive, values) ? <><ArchiveRestore />{t('kinds.unarchive')}</> : <><Archive />{t('kinds.archive_item')}</>}
              </Button>
            )}
            {!isNew && !versionKey && (
              <Button variant="outline" onClick={() => void ask(t('content.delete_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
                <Trash2 />{t('content.delete')}
              </Button>
            )}
            <SaveButton disabled={!dirty || save.isPending} onSave={() => submit()}
              onSaveNew={canSaveNew ? () => submit('new') : undefined} newDisabled={save.isPending}>
              {savedAt && !dirty ? <Check /> : null}
              {save.isPending ? t('content.saving') : savedAt && !dirty ? t('content.saved') : versionKey ? t('versions.save') : t('content.save')}
            </SaveButton>
          </>
        }
      />
      {versionKey && version.data && (
        <VersionStrip collection={name} id={id} version={version.data.data} dirty={dirty && Object.keys(payload).length > 0} onDone={() => pickVersion(null)} />
      )}
      {remote && !versionKey && (
        <div role="status" className="mb-4 flex items-center gap-3 rounded-lg border border-warning/40 bg-warning/10 px-4 py-3 text-sm">
          <span className="flex-1">{t(remote === 'deleted' ? 'content.remote_deleted' : 'content.remote_changed')}</span>
          {remote === 'changed' && (
            <Button size="sm" variant="outline" onClick={() => { setRemote(null); void qc.invalidateQueries({ queryKey: ['item', name, id] }) }}>
              {t('content.remote_reload')}
            </Button>
          )}
          {remote === 'deleted' && <Button size="sm" variant="outline" onClick={() => navigate(`/content/${name}`)}>{t('content.remote_back')}</Button>}
        </div>
      )}
      {!isNew && !versionKey && workflow && (
        <WorkflowBar collection={name} id={id} workflow={workflow} dirty={dirty}
          onMoved={() => void qc.invalidateQueries({ queryKey: ['item', name, id] })} />
      )}
      {created !== null && isNew && (
        <div role="status" className="mb-4 flex items-center gap-2 rounded-lg border border-success/40 bg-success/10 px-4 py-2.5 text-sm">
          <CircleCheck className="size-4 shrink-0 text-success" />
          <span className="flex-1">{t('content.created_item', { id: created })}</span>
          <Link to={`/content/${name}/${created}`} className="font-medium text-primary hover:underline">{t('content.open_created')}</Link>
        </div>
      )}
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      <div className="flex items-start gap-4">
      <div className={cn('min-w-0 flex-1', previewOpen && 'grid items-start gap-4 lg:grid-cols-2')}>
      <Card className="p-6">
        <ItemForm
          collection={collection}
          item={isNew ? null : id}
          fields={formFields}
          values={values}
          errorField={missing ?? errorField}
          errorMessage={missing ? t('form.required_now') : error instanceof ApiError ? error.message : undefined}
          onChange={(field, v) => {
            if (field === missing) setMissing(null)
            setValues((prev) => ({ ...prev, [field]: v }))
          }}
          busy={busy}
          onFocusField={isNew ? undefined : setFocused}
          reveal={reveal?.field}
        />
      </Card>
      {previewOpen && (
        <PreviewPane collection={name} id={id} version={versionKey} locale={contentLocale} refreshKey={savedAt}
          onEdit={onPreviewEdit} onClose={() => showPreview(false)} />
      )}
      </div>
      {!isNew && (
        <div className="sticky top-0 flex max-h-[calc(100dvh-8rem)] shrink-0 items-stretch gap-2">
          {wide && panel && (
            <div className="flex w-[380px] overflow-hidden rounded-xl border [&>aside]:border-s-0">
              {renderPanel(panel, true)}
            </div>
          )}
          <nav aria-label={t('item_panel.label')} className="flex flex-col gap-1 rounded-xl border bg-card p-1">
            {rail.map((b) => (
              <button key={b.id} type="button" aria-pressed={panel === b.id} title={b.label} aria-label={b.label}
                onClick={() => showPanel(panel === b.id ? null : b.id)}
                className={cn('relative grid size-9 place-items-center rounded-lg text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring [&_svg]:size-4',
                  panel === b.id && 'bg-primary text-primary-foreground hover:bg-primary hover:text-primary-foreground')}>
                <b.icon />
                {!!b.count && (
                  <span className="absolute -end-1 -top-1 min-w-4 rounded-full bg-primary px-1 text-[10px] leading-4 tabular-nums text-primary-foreground ring-2 ring-card">{b.count}</span>
                )}
              </button>
            ))}
          </nav>
        </div>
      )}
      </div>
      {!isNew && !wide && panel && renderPanel(panel)}
    </>
  )
}

const PANELS = ['comments', 'history', 'share', 'flows'] as const
type Panel = (typeof PANELS)[number]

/** True on screens wide enough to dock the side panel next to the form. */
const useWide = () => useMedia('(min-width: 1280px)')

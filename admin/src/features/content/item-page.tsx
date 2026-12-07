import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Archive, ArchiveRestore, Check, Eye, History, Link2, MessageSquare, Trash2 } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate, useParams, useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { TranslateButton } from '@/features/assistant/assistant'
import { ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { type ItemsEvent, useItemsChanged } from '@/lib/realtime'
import { missingRequired } from '@/lib/form'
import { displayRow, useCollection } from '@/lib/schema'
import { useContentLocale, useContentLocales, useServerInfo } from '@/lib/server-info'
import type { Field, Row } from '@/lib/types'

import { CommentsSheet, useComments } from './comments'
import { ItemForm } from './item-form'
import { PresenceAvatars, usePresence } from './presence'
import { PreviewPane } from './preview'
import { isArchived } from '@/lib/kinds'
import { RevisionsSheet } from './revisions'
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
  const [history, setHistory] = useState(false)
  const [sharing, setSharing] = useState(false)
  const commentsOpen = !isNew && params.get('comments') === '1'
  const showComments = (open: boolean) => setParams((p) => {
    if (open) p.set('comments', '1')
    else p.delete('comments')
    return p
  }, { replace: true })
  const comments = useComments(name, id, !isNew)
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
  const formFields = useMemo(() => fields.filter((f) => f.name !== workflow?.field), [fields, workflow])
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

  useEffect(() => {
    if (isNew) {
      const defaults: Values = {}
      for (const f of fields) if (f.default !== null && f.default !== undefined) defaults[f.name] = f.default
      setValues(defaults)
    } else if (shown) setValues(shown)
  }, [isNew, shown, fields])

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
    onSuccess: async (res) => {
      await qc.invalidateQueries({ queryKey: ['items', name] })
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
  const errorField = error instanceof ApiError ? /field `([a-z0-9_]+)`/.exec(error.message)?.[1] : undefined

  return (
    <>
      <PageHeader
        title={isNew ? t('content.new_item') : displayRow(collection, values)}
        description={isNew ? undefined : (
          <span className="flex flex-wrap items-center gap-3">
            <span className="tabular-nums">#{id}</span>
            <PresenceAvatars viewers={viewers} />
          </span>
        )}
        actions={
          <>
            <TranslateButton collection={name} fields={fields} values={values} locales={contentLocales} onFill={(f, v) => setValues((prev) => ({ ...prev, [f]: v }))} />
            {versioned && <VersionSwitcher collection={name} id={id} current={versionKey} onPick={pickVersion} />}
            {!isNew && (
              <Button variant="outline" onClick={() => showComments(true)}>
                <MessageSquare />{t('comments.title')}
                {!!comments.data?.data.length && <span className="rounded-full bg-primary/15 px-1.5 text-xs tabular-nums text-primary">{comments.data.data.length}</span>}
              </Button>
            )}
            {canPreview && (
              <Button variant="outline" aria-pressed={previewOpen} onClick={() => showPreview(!previewOpen)}>
                <Eye />{t('preview.open')}
              </Button>
            )}
            {!isNew && shareLinks && (
              <Button variant="outline" onClick={() => setSharing(true)}>
                <Link2 />{t('share.open')}
              </Button>
            )}
            {!isNew && (
              <Button variant="outline" onClick={() => setHistory(true)}>
                <History />{t('history.title')}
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
              <Button variant="outline" onClick={() => confirm(t('content.delete_confirm')) && remove.mutate()}>
                <Trash2 />{t('content.delete')}
              </Button>
            )}
            <Button disabled={!dirty || save.isPending} onClick={() => {
              // Drafts may stay incomplete; publishing checks them on the server.
              const m = versionKey ? undefined : missingRequired(fields, values)
              setMissing(m?.name ?? null)
              if (!m) save.mutate(payload)
            }}>
              {savedAt && !dirty ? <Check /> : null}
              {save.isPending ? t('content.saving') : savedAt && !dirty ? t('content.saved') : versionKey ? t('versions.save') : t('content.save')}
            </Button>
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
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      <div className={previewOpen ? 'grid items-start gap-4 lg:grid-cols-2' : undefined}>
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
      {!isNew && <CommentsSheet collection={name} id={id} open={commentsOpen} onClose={() => showComments(false)} />}
      {!isNew && <ShareSheet collection={collection} id={id} open={sharing} onClose={() => setSharing(false)} />}
      {!isNew && <RevisionsSheet collection={collection} id={id} open={history} onClose={() => setHistory(false)} dirty={dirty} />}
    </>
  )
}

// Content versions of one item: pick the published item or a draft, start a
// new draft, publish it now or at a set time, or drop it.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { CalendarClock, GitBranch, Send, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask, askText } from '@/components/ui/confirm'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input, Select } from '@/components/ui/input'
import { api, ApiError } from '@/lib/api'

export interface Version {
  id: number
  key: string
  name: string
  delta: Record<string, unknown>
  author: string
  author_name: string | null
  publish_at: string | null
  publish_error: string | null
  created_at: string
  updated_at: string
}

const base = (collection: string, id: string) => `/admin/items/${collection}/${id}/versions`

export function useVersions(collection: string, id: string, enabled: boolean) {
  return useQuery({
    queryKey: ['versions', collection, id],
    queryFn: () => api.get<{ data: Version[] }>(base(collection, id)).then((r) => r.data),
    enabled,
  })
}

/** A free key for a new version: draft, draft-2, … */
function nextKey(versions: Version[]): string {
  const keys = new Set(versions.map((v) => v.key))
  for (let n = 1; ; n++) {
    const k = n === 1 ? 'draft' : `draft-${n}`
    if (!keys.has(k)) return k
  }
}

/** The version picker in the item header. `current` is null for the published item. */
export function VersionSwitcher({ collection, id, current, onPick }: {
  collection: string
  id: string
  current: string | null
  onPick: (key: string | null) => void
}) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const versions = useVersions(collection, id, true)
  const create = useMutation({
    mutationFn: (name: string) => api.post<{ data: Version }>(base(collection, id), { key: nextKey(versions.data ?? []), name }),
    onSuccess: async (r) => {
      await qc.invalidateQueries({ queryKey: ['versions', collection, id] })
      onPick(r.data.key)
    },
  })
  const pick = async (v: string) => {
    if (v !== '+') return onPick(v || null)
    const name = await askText(t('versions.new_name'), { initial: t('versions.default_name') })
    if (name) create.mutate(name)
  }
  return (
    <div className="flex items-center gap-1.5">
      <GitBranch className="size-4 text-muted-foreground" aria-hidden />
      <Select aria-label={t('versions.title')} className="h-9 w-auto min-w-36" value={current ?? ''} onChange={(e) => pick(e.target.value)}>
        <option value="">{t('versions.published')}</option>
        {(versions.data ?? []).map((v) => (
          <option key={v.key} value={v.key}>{v.name}{v.publish_at ? ' ⏱' : ''}{v.publish_error ? ' ⚠' : ''}</option>
        ))}
        <option value="+">{t('versions.new')}</option>
      </Select>
      {create.error && <span className="text-xs text-danger">{create.error instanceof ApiError ? create.error.message : String(create.error)}</span>}
    </div>
  )
}

/** The strip above the form while a version is open, with its actions. */
export function VersionStrip({ collection, id, version, dirty, onDone }: {
  collection: string
  id: string
  version: Version
  dirty: boolean
  onDone: () => void
}) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const [scheduling, setScheduling] = useState(false)
  const url = `${base(collection, id)}/${version.key}`
  const refresh = async () => {
    await qc.invalidateQueries({ queryKey: ['versions', collection, id] })
    await qc.invalidateQueries({ queryKey: ['version', collection, id, version.key] })
  }
  const promote = useMutation({
    mutationFn: () => api.post(`${url}/promote`, {}),
    onSuccess: async () => {
      await refresh()
      await qc.invalidateQueries({ queryKey: ['item', collection, id] })
      await qc.invalidateQueries({ queryKey: ['items', collection] })
      onDone()
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(url),
    onSuccess: async () => {
      await refresh()
      onDone()
    },
  })
  const unschedule = useMutation({ mutationFn: () => api.patch(url, { publish_at: null }), onSuccess: refresh })
  const error = promote.error ?? remove.error ?? unschedule.error
  const when = (iso: string) => new Date(iso).toLocaleString(i18n.language, { dateStyle: 'medium', timeStyle: 'short' })

  return (
    <div className="mb-4 space-y-2 rounded-lg border border-primary/30 bg-primary/5 px-4 py-3 text-sm">
      <div className="flex flex-wrap items-center gap-3">
        <p className="flex-1">
          {t('versions.editing', { name: version.name })}{' '}
          <span className="text-muted-foreground">{t('versions.editing_hint')}</span>
        </p>
        {version.publish_at ? (
          <span className="flex items-center gap-2">
            <CalendarClock className="size-4" />{t('versions.scheduled_for', { when: when(version.publish_at) })}
            <Button size="sm" variant="ghost" onClick={() => unschedule.mutate()}>{t('versions.unschedule')}</Button>
          </span>
        ) : (
          <Button size="sm" variant="outline" disabled={dirty} onClick={() => setScheduling(true)}><CalendarClock />{t('versions.schedule')}</Button>
        )}
        <Button size="sm" disabled={dirty || promote.isPending} onClick={() => void ask(t('versions.publish_confirm', { name: version.name }), { action: t('versions.publish') }).then((ok) => ok && promote.mutate())}>
          <Send />{t('versions.publish')}
        </Button>
        <Button size="sm" variant="ghost" aria-label={t('versions.delete')} onClick={() => void ask(t('versions.delete_confirm', { name: version.name }), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
          <Trash2 />
        </Button>
      </div>
      {dirty && <p className="text-xs text-muted-foreground">{t('versions.save_first')}</p>}
      {version.publish_error && <p className="text-xs text-danger">{t('versions.failed', { error: version.publish_error })}</p>}
      {error && <p className="text-xs text-danger">{error instanceof ApiError ? error.message : String(error)}</p>}
      {scheduling && <ScheduleDialog url={url} onClose={() => setScheduling(false)} onSaved={refresh} />}
    </div>
  )
}

function ScheduleDialog({ url, onClose, onSaved }: { url: string; onClose: () => void; onSaved: () => Promise<void> }) {
  const { t } = useTranslation()
  const [at, setAt] = useState('')
  const save = useMutation({
    mutationFn: () => api.patch(url, { publish_at: new Date(at).toISOString() }),
    onSuccess: async () => {
      await onSaved()
      onClose()
    },
  })
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('versions.schedule')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!at || save.isPending} onClick={() => save.mutate()}>{t('versions.schedule')}</Button>
        </>
      }
    >
      <FormRow label={t('versions.publish_at')} hint={t('versions.publish_at_hint')}>
        <Input type="datetime-local" dir="ltr" value={at} onChange={(e) => setAt(e.target.value)} />
      </FormRow>
      {save.error && <p className="mt-2 text-xs text-danger">{save.error instanceof ApiError ? save.error.message : String(save.error)}</p>}
    </Dialog>
  )
}

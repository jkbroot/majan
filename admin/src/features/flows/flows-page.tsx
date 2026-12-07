import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, Plus, Webhook, Workflow } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { collectionLabel, IDENT_RE, useCollections } from '@/lib/schema'

import { STATUS_TONE } from './run-sheet'
import type { Flow, Trigger } from './types'

interface Listed {
  flow: Flow
  last_run: { status: string; at: string } | null
  waiting: number
}

export function FlowsPage() {
  const { t } = useTranslation()
  const [creating, setCreating] = useState(false)
  const [hooking, setHooking] = useState(false)
  const { data, isLoading } = useQuery({ queryKey: ['flows-list'], queryFn: () => api.get<{ data: Listed[] }>('/admin/flows').then((r) => r.data) })

  return (
    <>
      <PageHeader title={t('flows.title')} description={t('flows.subtitle')} actions={<>
        <Button variant="outline" onClick={() => setHooking(true)}><Webhook />{t('webhooks.new')}</Button>
        <Button onClick={() => setCreating(true)}><Plus />{t('flows.new')}</Button>
      </>} />
      {isLoading ? (
        <Skeleton className="h-40" />
      ) : !data?.length ? (
        <EmptyState icon={Workflow} title={t('flows.empty')} hint={t('flows.empty_hint')} action={<Button onClick={() => setCreating(true)}><Plus />{t('flows.new')}</Button>} />
      ) : (
        <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
          {data.map(({ flow, last_run, waiting }) => (
            <Link key={flow.id} to={`/flows/${flow.id}`}>
              <Card className="h-full p-5 transition-shadow hover:shadow-md">
                <div className="flex items-start justify-between gap-3">
                  <span className="grid size-10 place-items-center rounded-lg bg-accent text-accent-foreground"><Workflow className="size-5" /></span>
                  <div className="flex flex-wrap justify-end gap-1">
                    <Badge tone={flow.active ? 'success' : 'neutral'}>{flow.active ? t('flows.active') : t('flows.inactive')}</Badge>
                    <Badge tone="primary">{t(`flows.triggers.${flow.trigger.type}`)}</Badge>
                    {waiting > 0 && <Badge tone="warning">{t('flows.waiting_count', { count: waiting })}</Badge>}
                  </div>
                </div>
                <p className="mt-4 font-semibold">{flow.name}</p>
                <p dir="ltr" className="text-start font-mono text-xs text-muted-foreground">{flow.id} · v{flow.version}</p>
                <p className="mt-3 text-xs text-muted-foreground">
                  {t('flows.steps_count', { count: Object.keys(flow.nodes).length })}
                  {last_run && <> · <Badge tone={STATUS_TONE[last_run.status]}>{t(`flows.status.${last_run.status}`)}</Badge></>}
                </p>
              </Card>
            </Link>
          ))}
        </div>
      )}
      {creating && <NewFlowDialog onClose={() => setCreating(false)} />}
      {hooking && <NewWebhookDialog onClose={() => setHooking(false)} />}
    </>
  )
}

export function NewFlowDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const navigate = useNavigate()
  const [name, setName] = useState('')
  const [key, setKey] = useState('')
  const [type, setType] = useState<Trigger['type']>('event')
  const triggers: Record<Trigger['type'], Trigger> = {
    event: { type: 'event', collections: [], actions: ['create'], blocking: false },
    schedule: { type: 'schedule', cron: '0 * * * *', timezone: 'UTC' },
    webhook: { type: 'webhook', require_signature: true },
    manual: { type: 'manual', collections: [] },
    flow: { type: 'flow' },
  }
  const create = useMutation({
    mutationFn: () =>
      api.put(`/admin/flows/${key}`, {
        name, active: false, version: 1, trigger: triggers[type], start: 'log_1',
        nodes: { log_1: { op: 'log', message: '{{ $trigger }}', next: {} } },
      }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['flows-list'] })
      navigate(`/flows/${key}`)
    },
  })
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('flows.new')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!name || !IDENT_RE.test(key) || create.isPending} onClick={() => create.mutate()}>{t('model.create')}</Button>
        </>
      }
    >
      <div className="space-y-4">
        {create.error && <ErrorNote>{create.error instanceof ApiError ? create.error.message : String(create.error)}</ErrorNote>}
        <FormRow label={t('flows.name')}>
          <Input dir="auto" value={name} onChange={(e) => {
            setName(e.target.value)
            if (!key || key === toKey(name)) setKey(toKey(e.target.value))
          }} />
        </FormRow>
        <FormRow label={t('flows.key')} hint={t('field.key_hint')}>
          <Input dir="ltr" className="font-mono" value={key} onChange={(e) => setKey(toKey(e.target.value))} />
        </FormRow>
        <FormRow label={t('flows.trigger_type')}>
          <Select value={type} onChange={(e) => setType(e.target.value as Trigger['type'])}>
            {(Object.keys(triggers) as Trigger['type'][]).map((k) => <option key={k} value={k}>{t(`flows.triggers.${k}`)}</option>)}
          </Select>
        </FormRow>
        <p className="text-xs text-muted-foreground">{t(`flows.trigger_hints.${type}`)}</p>
      </div>
    </Dialog>
  )
}

const ACTIONS = ['create', 'update', 'delete'] as const

/**
 * An outgoing webhook without building a flow: item events in the chosen
 * collections send a signed POST (`X-Majan-Signature`) to one address,
 * retried with backoff. It is an ordinary flow, editable afterwards.
 */
export function NewWebhookDialog({ onClose }: { onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const navigate = useNavigate()
  const { data: all = [] } = useCollections()
  const [name, setName] = useState('')
  const [url, setUrl] = useState('https://')
  const [collections, setCollections] = useState<string[]>([])
  const [actions, setActions] = useState<string[]>(['create', 'update', 'delete'])
  const [secret, setSecret] = useState<string | null>(null)
  const key = `webhook_${toKey(name)}`.slice(0, 40).replace(/_+$/, '')
  const validUrl = /^https?:\/\/[^\s/]+/.test(url)
  const create = useMutation({
    mutationFn: async () => {
      await api.put(`/admin/flows/${key}`, {
        name, active: true, version: 1,
        trigger: { type: 'event', collections, actions, blocking: false },
        start: 'send',
        nodes: {
          send: {
            op: 'request', method: 'POST', url, headers: {}, sign: true,
            body: { event: '{{ $trigger.event }}', collection: '{{ $trigger.collection }}', key: '{{ $trigger.key }}', tenant: '{{ $trigger.tenant }}', data: '{{ $trigger.payload }}' },
            retry: { attempts: 5, backoff_ms: 5000 },
            next: {},
          },
        },
      })
      return api.get<{ data: { secret: string | null } }>(`/admin/flows/${key}`).then((r) => r.data.secret)
    },
    onSuccess: async (s) => {
      await qc.invalidateQueries({ queryKey: ['flows-list'] })
      setSecret(s)
    },
  })
  const toggle = (list: string[], v: string, on: boolean) => (on ? [...list, v] : list.filter((x) => x !== v))
  return (
    <Dialog
      open
      wide
      onClose={onClose}
      title={t('webhooks.new')}
      footer={secret ? (
        <>
          <Button variant="outline" onClick={onClose}>{t('webhooks.done')}</Button>
          <Button onClick={() => navigate(`/flows/${key}`)}>{t('webhooks.open_flow')}</Button>
        </>
      ) : (
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!name.trim() || key === 'webhook' || !validUrl || !collections.length || !actions.length || create.isPending} onClick={() => create.mutate()}>{t('model.create')}</Button>
        </>
      )}
    >
      {secret ? (
        <div className="space-y-4">
          <p className="text-sm">{t('webhooks.made')}</p>
          <FormRow label={t('flows.signing_secret')}>
            <div className="flex gap-2">
              <Input dir="ltr" readOnly className="font-mono text-xs" value={secret} />
              <Button variant="outline" size="icon" aria-label="copy" onClick={() => void navigator.clipboard.writeText(secret)}><Copy /></Button>
            </div>
          </FormRow>
          <p className="text-xs text-muted-foreground">{t('webhooks.verify_hint')}</p>
          <pre dir="ltr" className="overflow-x-auto rounded-md bg-muted p-3 text-xs">{'X-Majan-Timestamp: 1767225600\nX-Majan-Signature: sha256=HMAC_SHA256(secret, timestamp + "." + body)'}</pre>
        </div>
      ) : (
        <div className="space-y-4">
          <p className="text-sm text-muted-foreground">{t('webhooks.hint')}</p>
          {create.error && <ErrorNote>{create.error instanceof ApiError ? create.error.message : String(create.error)}</ErrorNote>}
          <FormRow label={t('flows.name')}>
            <Input dir="auto" value={name} onChange={(e) => setName(e.target.value)} placeholder={t('webhooks.name_hint')} />
          </FormRow>
          <FormRow label={t('webhooks.url')} hint={t('webhooks.url_hint')}>
            <Input dir="ltr" type="url" value={url} onChange={(e) => setUrl(e.target.value.trim())} />
          </FormRow>
          <fieldset className="space-y-2">
            <legend className="mb-1 text-sm font-medium">{t('webhooks.collections')}</legend>
            <div className="grid max-h-48 gap-1 overflow-y-auto sm:grid-cols-2">
              {all.filter((c) => !c.meta?.hidden).map((c) => (
                <Checkbox key={c.name} label={collectionLabel(c, i18n.language)} checked={collections.includes(c.name)}
                  onChange={(e) => setCollections((l) => toggle(l, c.name, e.target.checked))} />
              ))}
            </div>
          </fieldset>
          <fieldset className="space-y-2">
            <legend className="mb-1 text-sm font-medium">{t('webhooks.events')}</legend>
            <div className="flex flex-wrap gap-4">
              {ACTIONS.map((a) => (
                <Checkbox key={a} label={t(`webhooks.on_${a}`)} checked={actions.includes(a)} onChange={(e) => setActions((l) => toggle(l, a, e.target.checked))} />
              ))}
            </div>
          </fieldset>
          {!!name.trim() && <p dir="ltr" className="text-start font-mono text-xs text-muted-foreground">{key}</p>}
        </div>
      )}
    </Dialog>
  )
}

const toKey = (s: string) => s.toLowerCase().replace(/[^a-z0-9_]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 40)

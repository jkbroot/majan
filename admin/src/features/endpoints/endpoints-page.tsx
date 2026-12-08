import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, KeyRound, Plus, PlugZap, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Tabs } from '@/components/ui/tabs'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'

import { useAccess } from '../access/use-access'
import { blankEndpoint, EndpointSheet } from './endpoint-sheet'
import { type ApiKey, type Endpoint, METHOD_TONE } from './types'

export function EndpointsPage() {
  const { t } = useTranslation()
  const [tab, setTab] = useState<'endpoints' | 'keys'>('endpoints')
  return (
    <>
      <PageHeader title={t('endpoints.title')} description={t('endpoints.subtitle')} />
      <Tabs value={tab} onChange={setTab} items={[{ value: 'endpoints', label: t('endpoints.tab_endpoints') }, { value: 'keys', label: t('endpoints.tab_keys') }]} />
      {tab === 'endpoints' ? <EndpointList /> : <KeyList />}
    </>
  )
}

function EndpointList() {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const [open, setOpen] = useState<{ endpoint: Endpoint; isNew: boolean } | null>(null)
  const { data, isLoading } = useQuery({ queryKey: ['endpoints'], queryFn: () => api.get<{ data: Endpoint[] }>('/admin/endpoints').then((r) => r.data) })
  const locale = i18n.resolvedLanguage ?? 'ar'

  return (
    <>
      <div className="mb-4 flex justify-end"><Button onClick={() => setOpen({ endpoint: blankEndpoint(), isNew: true })}><Plus />{t('endpoints.new')}</Button></div>
      {isLoading ? <Skeleton className="h-40" /> : !data?.length ? (
        <EmptyState icon={PlugZap} title={t('endpoints.empty')} hint={t('endpoints.empty_hint')} />
      ) : (
        <Card className="overflow-hidden">
          <ul className="divide-y">
            {data.map((e) => (
              <li key={e.id}>
                <button type="button" onClick={() => setOpen({ endpoint: e, isNew: false })} className="flex w-full cursor-pointer items-center gap-3 px-4 py-3 text-start hover:bg-muted/40">
                  <span className={cn('w-16 rounded px-1.5 py-0.5 text-center font-mono text-[11px] font-semibold', METHOD_TONE[e.method])}>{e.method}</span>
                  <code dir="ltr" className="font-mono text-[13px]">/api/v1/x{e.path}</code>
                  <span className="truncate text-sm text-muted-foreground">{e.description?.[locale] ?? ''}</span>
                  <span className="ms-auto flex gap-1">
                    <Badge>{t(`endpoints.auth_${e.auth.type}`)}</Badge>
                    <Badge tone="primary">{t(`endpoints.handler_${e.handler.type}`)}</Badge>
                    {e.cache_seconds ? <Badge tone="success">cache {e.cache_seconds}s</Badge> : null}
                    {e.rate_limit ? <Badge>{e.rate_limit.per_minute}/min</Badge> : null}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </Card>
      )}
      <EndpointSheet
        endpoint={open?.endpoint ?? null}
        isNew={!!open?.isNew}
        onClose={() => setOpen(null)}
        onSaved={() => {
          void qc.invalidateQueries({ queryKey: ['endpoints'] })
          void qc.invalidateQueries({ queryKey: ['openapi'] })
          setOpen(null)
        }}
      />
    </>
  )
}

function KeyList() {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const { data: access } = useAccess()
  const [creating, setCreating] = useState(false)
  const [form, setForm] = useState({ name: '', policy: '', expires_in_days: '', mcp: false, mcp_read_only: false })
  const [created, setCreated] = useState<string | null>(null)
  const keys = useQuery({ queryKey: ['api-keys'], queryFn: () => api.get<{ data: ApiKey[] }>('/admin/api-keys').then((r) => r.data) })
  const create = useMutation({
    mutationFn: () => api.post<{ data: { key: string } }>('/admin/api-keys', { name: form.name, policy: form.policy, expires_in_days: form.expires_in_days ? Number(form.expires_in_days) : null, mcp: form.mcp, mcp_read_only: form.mcp && form.mcp_read_only }),
    onSuccess: (r) => {
      setCreated(r.data.key)
      void qc.invalidateQueries({ queryKey: ['api-keys'] })
    },
  })
  const revoke = useMutation({ mutationFn: (id: number) => api.delete(`/admin/api-keys/${id}`), onSuccess: () => qc.invalidateQueries({ queryKey: ['api-keys'] }) })
  const fmt = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium' })

  return (
    <>
      <div className="mb-4 flex items-center justify-between gap-4">
        <p className="text-sm text-muted-foreground">{t('endpoints.keys_hint')}</p>
        <Button onClick={() => { setCreating(true); setCreated(null); setForm({ name: '', policy: access?.policies[0]?.id ?? '', expires_in_days: '', mcp: false, mcp_read_only: false }) }}><Plus />{t('endpoints.new_key')}</Button>
      </div>
      <Card className="overflow-hidden">
        {!keys.data?.length ? <div className="p-6"><EmptyState icon={KeyRound} title={t('endpoints.no_keys')} /></div> : (
          <ul className="divide-y">
            {keys.data.map((k) => (
              <li key={k.id} className="flex items-center gap-3 px-4 py-3 text-sm">
                <KeyRound className="size-4 text-muted-foreground" />
                <span className="font-medium">{k.name}</span>
                <code dir="ltr" className="font-mono text-xs text-muted-foreground">{k.prefix}…</code>
                <Badge tone="primary">{k.policy_key}</Badge>
                {k.mcp && <Badge>{k.mcp_read_only ? t('endpoints.mcp_read_badge') : 'MCP'}</Badge>}
                {k.expires_at && <Badge>{t('endpoints.expires', { date: fmt.format(new Date(k.expires_at)) })}</Badge>}
                <span className="ms-auto text-xs text-muted-foreground">{k.last_used_at ? t('endpoints.last_used', { date: fmt.format(new Date(k.last_used_at)) }) : t('endpoints.never_used')}</span>
                <Button variant="ghost" size="icon" aria-label={t('endpoints.revoke')} onClick={() => void ask(t('endpoints.revoke_confirm'), { danger: true }).then((ok) => ok && revoke.mutate(k.id))}><Trash2 className="text-muted-foreground" /></Button>
              </li>
            ))}
          </ul>
        )}
      </Card>
      <Dialog
        open={creating}
        onClose={() => setCreating(false)}
        title={t('endpoints.new_key')}
        footer={created ? <Button onClick={() => setCreating(false)}>{t('common.close')}</Button> : (
          <>
            <Button variant="outline" onClick={() => setCreating(false)}>{t('model.cancel')}</Button>
            <Button disabled={!form.name || !form.policy || create.isPending} onClick={() => create.mutate()}>{t('model.create')}</Button>
          </>
        )}
      >
        {created ? (
          <div className="space-y-3">
            <p className="text-sm font-medium text-warning">{t('endpoints.key_once')}</p>
            <div className="flex gap-2">
              <Input dir="ltr" readOnly className="font-mono text-xs" value={created} />
              <Button variant="outline" size="icon" aria-label="copy" onClick={() => void navigator.clipboard.writeText(created)}><Copy /></Button>
            </div>
          </div>
        ) : (
          <div className="space-y-4">
            {create.error && <ErrorNote>{create.error instanceof ApiError ? create.error.message : String(create.error)}</ErrorNote>}
            <FormRow label={t('access.name')}><Input dir="auto" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} /></FormRow>
            <FormRow label={t('endpoints.key_policy')} hint={t('endpoints.key_policy_hint')}>
              <Select value={form.policy} onChange={(e) => setForm({ ...form, policy: e.target.value })}>
                {access?.policies.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
              </Select>
            </FormRow>
            <FormRow label={t('endpoints.expires_in')}><Input type="number" min={1} placeholder="∞" value={form.expires_in_days} onChange={(e) => setForm({ ...form, expires_in_days: e.target.value })} /></FormRow>
            <FormRow label="MCP" hint={t('endpoints.mcp_hint')}>
              <div className="space-y-2">
                <Checkbox label={t('endpoints.mcp')} checked={form.mcp} onChange={(e) => setForm({ ...form, mcp: e.target.checked })} />
                {form.mcp && <Checkbox label={t('endpoints.mcp_read_only')} checked={form.mcp_read_only} onChange={(e) => setForm({ ...form, mcp_read_only: e.target.checked })} />}
              </div>
            </FormRow>
          </div>
        )}
      </Dialog>
    </>
  )
}

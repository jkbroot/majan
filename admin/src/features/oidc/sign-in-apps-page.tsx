import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AppWindow, Copy, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { api, ApiError } from '@/lib/api'
import { useIsPlatformAdmin, useTenants } from '@/features/tenants/use-tenants'

interface Client {
  id: number
  client_id: string
  name: string
  redirect_uris: string[]
  trusted: boolean
  confidential: boolean
  tenant: string | null
  created_at: string
  last_used_at: string | null
}

interface Created { client_id: string; client_secret: string | null; issuer: string | null }

function CopyField({ label, value }: { label: string; value: string }) {
  const { t } = useTranslation()
  return (
    <FormRow label={label}>
      <div className="flex gap-2">
        <Input readOnly dir="ltr" className="font-mono text-xs" value={value} onFocus={(e) => e.target.select()} />
        <Button variant="outline" size="icon" aria-label={t('sign_in_apps.copy')} onClick={() => navigator.clipboard?.writeText(value)}><Copy /></Button>
      </div>
    </FormRow>
  )
}

function NewClientDialog({ onClose }: { onClose: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const tenants = useTenants()
  const shared = !!tenants.data?.shared
  const [name, setName] = useState('')
  const [uris, setUris] = useState('')
  const [confidential, setConfidential] = useState(true)
  const [trusted, setTrusted] = useState(false)
  const [tenant, setTenant] = useState('')
  const [created, setCreated] = useState<Created | null>(null)
  const create = useMutation({
    mutationFn: () => api.post<{ data: Created }>('/admin/oidc/clients', {
      name: name.trim(),
      redirect_uris: uris.split(/\s+/).map((u) => u.trim()).filter(Boolean),
      confidential,
      trusted,
      ...(shared ? { tenant } : {}),
    }),
    onSuccess: async (r) => {
      setCreated(r.data)
      await qc.invalidateQueries({ queryKey: ['oidc-clients'] })
    },
  })

  if (created) {
    return (
      <Dialog open onClose={onClose} title={t('sign_in_apps.created')} footer={<Button onClick={onClose}>{t('sign_in_apps.done')}</Button>}>
        <div className="grid gap-4">
          {created.issuer && <CopyField label={t('sign_in_apps.issuer')} value={created.issuer} />}
          <CopyField label={t('sign_in_apps.client_id')} value={created.client_id} />
          {created.client_secret && (
            <>
              <CopyField label={t('sign_in_apps.client_secret')} value={created.client_secret} />
              <p role="note" className="rounded-lg border border-warning/40 bg-warning/10 px-3 py-2 text-sm">{t('sign_in_apps.secret_once')}</p>
            </>
          )}
        </div>
      </Dialog>
    )
  }
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('sign_in_apps.new')}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>{t('common.cancel')}</Button>
          <Button disabled={create.isPending || !name.trim() || !uris.trim() || (shared && !tenant)} onClick={() => create.mutate()}>{t('sign_in_apps.register')}</Button>
        </>
      }
    >
      <div className="grid gap-4">
        {create.error && <ErrorNote>{create.error instanceof ApiError ? create.error.message : String(create.error)}</ErrorNote>}
        <FormRow label={t('sign_in_apps.name')} hint={t('sign_in_apps.name_hint')}>
          <Input value={name} maxLength={100} onChange={(e) => setName(e.target.value)} />
        </FormRow>
        <FormRow label={t('sign_in_apps.redirect_uris')} hint={t('sign_in_apps.redirect_uris_hint')}>
          <textarea dir="ltr" rows={3} className="w-full rounded-md border bg-background px-3 py-2 font-mono text-xs" value={uris}
            placeholder="https://app.example.com/auth/callback" onChange={(e) => setUris(e.target.value)} />
        </FormRow>
        {shared && (
          <FormRow label={t('sign_in_apps.tenant')} hint={t('sign_in_apps.tenant_hint')}>
            <select className="h-9 w-full rounded-md border bg-background px-2 text-sm" value={tenant} onChange={(e) => setTenant(e.target.value)}>
              <option value="">—</option>
              {(tenants.data?.data ?? []).map((x) => <option key={x.id} value={x.slug}>{x.name} ({x.slug})</option>)}
            </select>
          </FormRow>
        )}
        <Switch checked={confidential} onChange={setConfidential} label={t('sign_in_apps.confidential')} hint={t('sign_in_apps.confidential_hint')} />
        <Switch checked={trusted} onChange={setTrusted} label={t('sign_in_apps.trusted')} hint={t('sign_in_apps.trusted_hint')} />
      </div>
    </Dialog>
  )
}

export function SignInAppsPage() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const platform = useIsPlatformAdmin()
  const [adding, setAdding] = useState(false)
  const list = useQuery({
    queryKey: ['oidc-clients'],
    queryFn: () => api.get<{ data: Client[]; enabled: boolean; issuer: string | null }>('/admin/oidc/clients'),
    enabled: platform,
  })
  const remove = useMutation({
    mutationFn: (c: Client) => api.delete(`/admin/oidc/clients/${c.id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['oidc-clients'] }),
  })
  if (!platform) return <EmptyState icon={AppWindow} title={t('tenants.platform_only')} />
  if (list.isLoading) return <Skeleton className="h-64" />
  const clients = list.data?.data ?? []
  const error = list.error ?? remove.error
  return (
    <>
      <PageHeader title={t('sign_in_apps.title')} description={t('sign_in_apps.subtitle')}
        actions={<Button onClick={() => setAdding(true)}><Plus />{t('sign_in_apps.new')}</Button>} />
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      {list.data && !list.data.enabled && (
        <div role="note" className="mb-4 rounded-lg border bg-muted px-4 py-3 text-sm text-muted-foreground">
          {list.data.issuer ? t('sign_in_apps.off') : t('sign_in_apps.no_app_url')}{' '}
          {list.data.issuer && <Link className="text-primary underline" to="/settings">{t('nav.settings')}</Link>}
        </div>
      )}
      {list.data?.issuer && (
        <p className="mb-4 text-sm text-muted-foreground">
          {t('sign_in_apps.discovery')} <span dir="ltr" className="font-mono">{list.data.issuer}/.well-known/openid-configuration</span>
        </p>
      )}
      {clients.length === 0 ? (
        <EmptyState icon={AppWindow} title={t('sign_in_apps.empty')} hint={t('sign_in_apps.empty_hint')} />
      ) : (
        <Card className="divide-y">
          {clients.map((c) => (
            <div key={c.id} className="flex flex-wrap items-start gap-3 p-4">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2 font-medium">
                  {c.name}
                  <Badge>{c.confidential ? t('sign_in_apps.kind_confidential') : t('sign_in_apps.kind_public')}</Badge>
                  {c.trusted && <Badge>{t('sign_in_apps.kind_trusted')}</Badge>}
                  {c.tenant && <Badge className="font-mono" dir="ltr">{c.tenant}</Badge>}
                </div>
                <div dir="ltr" className="mt-1 font-mono text-xs text-muted-foreground">{c.client_id}</div>
                <ul dir="ltr" className="mt-1 text-xs text-muted-foreground">{c.redirect_uris.map((u) => <li key={u} className="truncate font-mono">{u}</li>)}</ul>
              </div>
              <Button variant="ghost" size="sm" disabled={remove.isPending}
                onClick={() => confirm(t('sign_in_apps.delete_confirm', { name: c.name })) && remove.mutate(c)}>
                <Trash2 />{t('sign_in_apps.delete')}
              </Button>
            </div>
          ))}
        </Card>
      )}
      {adding && <NewClientDialog onClose={() => setAdding(false)} />}
    </>
  )
}

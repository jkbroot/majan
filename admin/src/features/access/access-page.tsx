import { useMutation } from '@tanstack/react-query'
import { Globe, Lock, Plus, ShieldCheck, Trash2, UserCog, Users } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { FormRow, Input, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Tabs } from '@/components/ui/tabs'
import { api, ApiError } from '@/lib/api'
import { useIsSuperAdmin } from '@/providers/auth'

import { PolicySheet } from './policy-sheet'
import { type AccessData, type Policy, useAccess, useRefreshAccess } from './use-access'

type Tab = 'policies' | 'roles'

export function AccessPage() {
  const { t } = useTranslation()
  const superAdmin = useIsSuperAdmin()
  const [tab, setTab] = useState<Tab>('policies')
  const { data, isLoading } = useAccess()

  if (!superAdmin) return <EmptyState icon={Lock} title={t('access.super_only')} />

  return (
    <>
      <PageHeader title={t('access.title')} description={t('access.subtitle')} />
      <Tabs<Tab>
        value={tab}
        onChange={setTab}
        items={[
          { value: 'policies', label: t('access.tab_policies') },
          { value: 'roles', label: t('access.tab_roles') },
        ]}
      />
      {isLoading || !data ? (
        <Skeleton className="h-64" />
      ) : tab === 'policies' ? (
        <PoliciesTab data={data} />
      ) : (
        <RolesTab data={data} />
      )}
    </>
  )
}

function PoliciesTab({ data }: { data: AccessData }) {
  const { t } = useTranslation()
  const [open, setOpen] = useState<Policy | 'new' | null>(null)
  return (
    <>
      <div className="mb-4 flex items-center justify-between gap-4">
        <p className="text-sm text-muted-foreground">{t('access.policies_hint')}</p>
        <Button onClick={() => setOpen('new')}><Plus />{t('access.new_policy')}</Button>
      </div>
      <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
        {data.policies.map((p) => (
          <button key={p.id} type="button" onClick={() => setOpen(p)} className="cursor-pointer text-start">
            <Card className="h-full p-5 transition-shadow hover:shadow-md">
              <div className="flex items-start justify-between gap-3">
                <span className="grid size-10 place-items-center rounded-lg bg-accent text-accent-foreground"><ShieldCheck className="size-5" /></span>
                <div className="flex flex-wrap justify-end gap-1">
                  {p.admin_access && <Badge tone="success">{t('access.badge_admin')}</Badge>}
                  {p.panel_access && <Badge tone="primary">{t('access.badge_panel')}</Badge>}
                  {p.enforce_2fa && <Badge>2FA</Badge>}
                  {p.ip_allowlist.length > 0 && <Badge>IP</Badge>}
                  {p.active_hours && <Badge>{p.active_hours[0]}–{p.active_hours[1]}</Badge>}
                </div>
              </div>
              <p className="mt-4 font-semibold">{p.name}</p>
              <p dir="ltr" className="text-start font-mono text-xs text-muted-foreground">{p.id}</p>
              <p className="mt-3 text-xs text-muted-foreground">{t('access.rules_count', { count: p.rules.length })}</p>
              <div className="mt-2 flex flex-wrap gap-1">
                {p.roles.map((r) => <Badge key={r.scope + r.name} className="gap-1">{r.scope === 'panel' ? <UserCog className="size-3" /> : <Users className="size-3" />}{r.name}</Badge>)}
              </div>
            </Card>
          </button>
        ))}
      </div>
      <PolicySheet policy={open} data={data} onClose={() => setOpen(null)} />
    </>
  )
}

function RolesTab({ data }: { data: AccessData }) {
  const { t } = useTranslation()
  const refresh = useRefreshAccess()
  const [scope, setScope] = useState<'panel' | 'app'>('app')
  const [name, setName] = useState('')
  const [parent, setParent] = useState('')
  const save = useMutation({
    mutationFn: () => api.put('/admin/access/roles', { scope, name, parent: parent || null }),
    onSuccess: async () => {
      setName('')
      setParent('')
      await refresh()
    },
  })
  const remove = useMutation({
    mutationFn: (r: { scope: string; name: string }) => api.delete(`/admin/access/roles/${r.scope}/${r.name}`),
    onSuccess: refresh,
  })
  const error = save.error ?? remove.error
  const policyName = (key: string) => data.policies.find((p) => p.id === key)?.name ?? key

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote>}
      <Card className="flex flex-wrap items-end gap-3 p-4">
        <FormRow label={t('access.scope')} className="w-40">
          <Select value={scope} onChange={(e) => setScope(e.target.value as 'panel' | 'app')}>
            <option value="app">{t('access.scope_app')}</option>
            <option value="panel">{t('access.scope_panel')}</option>
          </Select>
        </FormRow>
        <FormRow label={t('access.role_name')} className="w-48">
          <Input dir="ltr" className="font-mono" value={name} onChange={(e) => setName(e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '_'))} />
        </FormRow>
        <FormRow label={t('access.parent_role')} className="w-48">
          <Select value={parent} onChange={(e) => setParent(e.target.value)}>
            <option value="">—</option>
            {data.roles[scope].map((r) => <option key={r.name} value={r.name}>{r.name}</option>)}
          </Select>
        </FormRow>
        <Button disabled={!name || save.isPending} onClick={() => save.mutate()}><Plus />{t('access.add_role')}</Button>
      </Card>
      <div className="grid gap-4 md:grid-cols-2">
        {(['app', 'panel'] as const).map((s) => (
          <Card key={s} className="overflow-hidden">
            <div className="flex items-center gap-2 border-b bg-muted/40 px-4 py-2.5 text-sm font-semibold">
              {s === 'panel' ? <UserCog className="size-4" /> : <Users className="size-4" />}{t(`access.scope_${s}`)}
            </div>
            <ul className="divide-y">
              {data.roles[s].map((r) => (
                <li key={r.name} className="flex items-start gap-3 px-4 py-3">
                  <div className="min-w-0 flex-1">
                    <p dir="ltr" className="text-start font-mono text-sm font-medium">
                      {r.name}{r.parent && <span className="text-muted-foreground"> ← {r.parent}</span>}
                    </p>
                    <div className="mt-1 flex flex-wrap gap-1">
                      {r.policies.length ? r.policies.map((k) => <Badge key={k} tone="primary">{policyName(k)}</Badge>) : <span className="text-xs text-muted-foreground">{t('access.no_policies')}</span>}
                    </div>
                  </div>
                  {!((s === 'panel' && r.name === 'admin') || (s === 'app' && r.name === 'public')) && (
                    <Button variant="ghost" size="icon" aria-label={t('access.delete')} onClick={() => void ask(t('access.delete_role_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate({ scope: s, name: r.name }))}>
                      <Trash2 className="text-muted-foreground" />
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          </Card>
        ))}
      </div>
      <p className="flex items-center gap-2 text-xs text-muted-foreground"><Globe className="size-3.5" />{t('access.public_hint')}</p>
    </div>
  )
}

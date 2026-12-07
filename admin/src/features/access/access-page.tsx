import { keepPreviousData, useMutation, useQuery } from '@tanstack/react-query'
import { Download, Globe, KeyRound, Lock, Plus, Search, ShieldCheck, Trash2, UserCog, Users, UserX } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { Switch } from '@/components/ui/switch'
import { Tabs } from '@/components/ui/tabs'
import { api, ApiError } from '@/lib/api'
import type { ListResponse } from '@/lib/types'
import { useAuth } from '@/providers/auth'

import { PolicySheet } from './policy-sheet'
import { type AccessData, type Policy, type UserKind, type UserRow, useAccess, useRefreshAccess } from './use-access'

type Tab = 'policies' | 'roles' | 'panel' | 'app'

export function AccessPage() {
  const { t } = useTranslation()
  const { admin } = useAuth()
  const [tab, setTab] = useState<Tab>('policies')
  const { data, isLoading } = useAccess()

  if (!admin?.super_admin) return <EmptyState icon={Lock} title={t('access.super_only')} />

  return (
    <>
      <PageHeader title={t('access.title')} description={t('access.subtitle')} />
      <Tabs<Tab>
        value={tab}
        onChange={setTab}
        items={[
          { value: 'policies', label: t('access.tab_policies') },
          { value: 'roles', label: t('access.tab_roles') },
          { value: 'panel', label: t('access.tab_panel_users') },
          { value: 'app', label: t('access.tab_app_users') },
        ]}
      />
      {isLoading || !data ? (
        <Skeleton className="h-64" />
      ) : tab === 'policies' ? (
        <PoliciesTab data={data} />
      ) : tab === 'roles' ? (
        <RolesTab data={data} />
      ) : (
        <UsersTab kind={tab} data={data} />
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
                    <Button variant="ghost" size="icon" aria-label={t('access.delete')} onClick={() => confirm(t('access.delete_role_confirm')) && remove.mutate({ scope: s, name: r.name })}>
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

function UsersTab({ kind, data }: { kind: UserKind; data: AccessData }) {
  const { t, i18n } = useTranslation()
  const [search, setSearch] = useState('')
  const [editing, setEditing] = useState<UserRow | 'new' | null>(null)
  const users = useQuery({
    queryKey: ['users', kind, search],
    queryFn: () => api.get<ListResponse<UserRow>>(`/admin/users/${kind}`, { search }),
    placeholderData: keepPreviousData,
  })
  const fmt = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium' })

  return (
    <>
      <div className="mb-4 flex items-center gap-3">
        <div className="relative w-full max-w-xs">
          <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input className="ps-9" placeholder={t('content.search')} value={search} onChange={(e) => setSearch(e.target.value)} />
        </div>
        <p className="hidden text-xs text-muted-foreground md:block">{t(kind === 'panel' ? 'access.panel_users_hint' : 'access.app_users_hint')}</p>
        <Button className="ms-auto" onClick={() => setEditing('new')}><Plus />{t('access.new_user')}</Button>
      </div>
      <Card className="overflow-x-auto">
        {users.isLoading ? (
          <div className="p-4"><Skeleton className="h-32" /></div>
        ) : !users.data?.data.length ? (
          <div className="p-6"><EmptyState icon={Users} title={t('access.no_users')} /></div>
        ) : (
          <table className="w-full text-sm">
            <thead className="bg-muted/50 text-muted-foreground">
              <tr>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.user')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.role')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.user_policies')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.status')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.joined')}</th>
              </tr>
            </thead>
            <tbody className="divide-y">
              {users.data.data.map((u) => (
                <tr key={u.id} className="cursor-pointer hover:bg-muted/40" onClick={() => setEditing(u)}>
                  <td className="px-4 py-2.5">
                    <p className="font-medium">{u.name}{u.super_admin && <Badge tone="success" className="ms-2">{t('access.super_admin')}</Badge>}{u.totp_enabled && <Badge className="ms-1">2FA</Badge>}</p>
                    <p dir="ltr" className="text-start text-xs text-muted-foreground">{u.email ?? u.phone}</p>
                  </td>
                  <td dir="ltr" className="px-4 py-2.5 text-start font-mono text-xs">{u.role}</td>
                  <td className="px-4 py-2.5">{u.policies.map((k) => <Badge key={k} className="me-1">{k}</Badge>)}</td>
                  <td className="px-4 py-2.5"><Badge tone={u.active ? 'success' : 'neutral'}>{u.active ? t('access.active') : t('access.inactive')}</Badge></td>
                  <td className="px-4 py-2.5 text-xs text-muted-foreground">{fmt.format(new Date(u.created_at))}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Card>
      {editing === 'new' && <NewUserDialog kind={kind} data={data} onClose={() => setEditing(null)} />}
      <UserSheet kind={kind} user={editing === 'new' ? null : editing} data={data} onClose={() => setEditing(null)} />
    </>
  )
}

function NewUserDialog({ kind, data, onClose }: { kind: UserKind; data: AccessData; onClose: () => void }) {
  const { t } = useTranslation()
  const refresh = useRefreshAccess()
  const roles = data.roles[kind].filter((r) => r.name !== 'public')
  const [form, setForm] = useState({ name: '', email: '', phone: '', password: '', role: roles[0]?.name ?? '', super_admin: false })
  const create = useMutation({
    mutationFn: () => api.post(`/admin/users/${kind}`, form),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })
  const min = kind === 'panel' ? 12 : 8
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('access.new_user')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!form.name || form.password.length < min || create.isPending} onClick={() => create.mutate()}>{t('model.create')}</Button>
        </>
      }
    >
      <div className="space-y-4">
        {create.error && <ErrorNote>{create.error instanceof ApiError ? create.error.message : String(create.error)}</ErrorNote>}
        <FormRow label={t('access.name')}><Input dir="auto" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} /></FormRow>
        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('auth.email')}><Input dir="ltr" type="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} /></FormRow>
          {kind === 'app' && <FormRow label={t('access.phone')}><Input dir="ltr" type="tel" placeholder="05xxxxxxxx" value={form.phone} onChange={(e) => setForm({ ...form, phone: e.target.value })} /></FormRow>}
        </div>
        <FormRow label={t('auth.password')} hint={t('access.password_min', { min })}>
          <Input dir="ltr" type="password" autoComplete="new-password" value={form.password} onChange={(e) => setForm({ ...form, password: e.target.value })} />
        </FormRow>
        <FormRow label={t('access.role')}>
          <Select value={form.role} onChange={(e) => setForm({ ...form, role: e.target.value })}>
            {roles.map((r) => <option key={r.name} value={r.name}>{r.name}</option>)}
          </Select>
        </FormRow>
        {kind === 'panel' && <Switch checked={form.super_admin} onChange={(v) => setForm({ ...form, super_admin: v })} label={t('access.super_admin')} hint={t('access.super_admin_hint')} />}
      </div>
    </Dialog>
  )
}

function UserSheet({ kind, user, data, onClose }: { kind: UserKind; user: UserRow | null; data: AccessData; onClose: () => void }) {
  const { t } = useTranslation()
  const { admin } = useAuth()
  const refresh = useRefreshAccess()
  const [draft, setDraft] = useState<UserRow | null>(null)
  const [password, setPassword] = useState('')
  if (user && draft?.id !== user.id) {
    setDraft(structuredClone(user))
    setPassword('')
  }
  const save = useMutation({
    mutationFn: (u: UserRow) =>
      api.patch(`/admin/users/${kind}/${u.id}`, {
        name: u.name, role: u.role, active: u.active, policies: u.policies,
        ...((u as UserRow & { reset_two_factor?: boolean }).reset_two_factor ? { reset_two_factor: true } : {}),
        ...(kind === 'panel' ? { super_admin: u.super_admin } : {}),
        ...(password ? { password } : {}),
      }),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/users/${kind}/${user!.id}`),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })
  const forget = useMutation({
    mutationFn: () => api.post(`/admin/users/app/${user!.id}/forget`, {}),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })
  const exportData = useMutation({ mutationFn: () => api.download(`/admin/users/app/${user!.id}/export`, {}, `user-${user!.id}.json`) })
  if (!user || !draft) return <Sheet open={false} onClose={onClose} title=""><div /></Sheet>
  const self = kind === 'panel' && admin?.id === user.id
  const error = save.error ?? remove.error ?? forget.error ?? exportData.error

  return (
    <Sheet
      open
      onClose={onClose}
      title={user.name}
      description={<span dir="ltr">{user.email ?? user.phone}</span>}
      footer={
        <>
          {!self && (
            <Button variant="ghost" className="me-auto text-danger hover:bg-danger/10" onClick={() => confirm(t('access.delete_user_confirm')) && remove.mutate()}>
              <Trash2 />{t('access.delete')}
            </Button>
          )}
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={save.isPending} onClick={() => save.mutate(draft)}>{t('model.save')}</Button>
        </>
      }
    >
      <div className="space-y-5">
        {error && <ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote>}
        <FormRow label={t('access.name')}><Input dir="auto" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} /></FormRow>
        <FormRow label={t('access.role')}>
          <Select value={draft.role} onChange={(e) => setDraft({ ...draft, role: e.target.value })}>
            {data.roles[kind].filter((r) => r.name !== 'public').map((r) => <option key={r.name} value={r.name}>{r.name}</option>)}
          </Select>
        </FormRow>
        <div className="space-y-4 rounded-lg border p-4">
          <Switch checked={draft.active} disabled={self} onChange={(v) => setDraft({ ...draft, active: v })} label={t('access.active')} hint={t('access.active_hint')} />
          {kind === 'panel' && (
            <Switch checked={!!draft.super_admin} disabled={self} onChange={(v) => setDraft({ ...draft, super_admin: v })} label={t('access.super_admin')} hint={t('access.super_admin_hint')} />
          )}
        </div>
        <FormRow label={t('access.user_policies')} hint={t('access.user_policies_hint')}>
          <div className="space-y-1.5 rounded-lg border p-3">
            {data.policies.map((p) => (
              <Checkbox key={p.id} label={p.name} checked={draft.policies.includes(p.id)}
                onChange={() => setDraft({ ...draft, policies: draft.policies.includes(p.id) ? draft.policies.filter((k) => k !== p.id) : [...draft.policies, p.id] })} />
            ))}
          </div>
        </FormRow>
        {kind === 'panel' && user.totp_enabled && !self && (
          <div className="flex items-center justify-between gap-3 rounded-lg border p-3">
            <span className="text-sm">{t('access.two_factor_on')}</span>
            <Button variant="outline" size="sm" onClick={() => confirm(t('access.reset_2fa_confirm')) && save.mutate({ ...draft, reset_two_factor: true } as UserRow)}>{t('access.reset_2fa')}</Button>
          </div>
        )}
        <FormRow label={<span className="flex items-center gap-1.5"><KeyRound className="size-3.5" />{t('access.reset_password')}</span>} hint={t('access.reset_password_hint')}>
          <Input dir="ltr" type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />
        </FormRow>
        {kind === 'app' && (
          <div className="space-y-3 rounded-lg border p-4">
            <div>
              <h3 className="text-sm font-medium">{t('access.personal_data')}</h3>
              <p className="text-xs text-muted-foreground">{t('access.personal_data_hint')}</p>
            </div>
            <div className="flex flex-wrap gap-2">
              <Button variant="outline" size="sm" disabled={exportData.isPending} onClick={() => exportData.mutate()}><Download />{t('access.export_data')}</Button>
              <Button variant="outline" size="sm" className="text-danger hover:bg-danger/10" disabled={forget.isPending}
                onClick={() => confirm(t('access.forget_confirm', { name: user.name })) && forget.mutate()}><UserX />{t('access.forget')}</Button>
            </div>
          </div>
        )}
      </div>
    </Sheet>
  )
}

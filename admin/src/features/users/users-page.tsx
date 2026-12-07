import { keepPreviousData, useMutation, useQuery } from '@tanstack/react-query'
import { Download, KeyRound, Plus, Search, Trash2, Users, UserX } from 'lucide-react'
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
import { type Policy, type UserKind, type UserRow, useAccess, useRefreshAccess } from '@/features/access/use-access'
import { useIsPlatformAdmin, useTenants } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import type { ListResponse } from '@/lib/types'
import { useAuth } from '@/providers/auth'

/** What the user forms need: assignable roles, and platform-only extras. */
interface Ctx {
  platform: boolean
  roles: { panel: string[]; app: string[] }
  /** Direct policies: platform admins only. */
  policies: Policy[] | null
  /** Tenant names by id, and by slug: platform admins of a multi-tenant install only. */
  tenants: Map<number, string> | null
  tenantSlugs: Map<string, string>
}

/**
 * Panel and app accounts. Platform admins see every account; tenant admins
 * see and manage the staff and app users of their own tenant (the server
 * scopes every call), never other tenant admins, policies or tenants.
 */
export function UsersPage() {
  const { t } = useTranslation()
  const { admin } = useAuth()
  const platform = useIsPlatformAdmin()
  const [tab, setTab] = useState<UserKind>('panel')
  const roles = useQuery({
    queryKey: ['assignable-roles'],
    queryFn: () => api.get<{ data: { panel: string[]; app: string[] } }>('/admin/users/roles').then((r) => r.data),
    enabled: !!admin?.super_admin,
  })
  const access = useAccess(platform)
  const tenants = useTenants()

  if (!admin?.super_admin) return <EmptyState icon={Users} title={t('access.super_only')} />
  if (!roles.data || (platform && !access.data)) return <Skeleton className="h-64" />

  const shared = platform && tenants.data?.shared
  const ctx: Ctx = {
    platform,
    roles: roles.data,
    policies: platform ? (access.data?.policies ?? []) : null,
    tenants: shared ? new Map(tenants.data!.data.map((x) => [x.id, x.name])) : null,
    tenantSlugs: shared ? new Map(tenants.data!.data.map((x) => [x.slug, x.name])) : new Map(),
  }
  return (
    <>
      <PageHeader title={t('nav.users')} />
      <Tabs<UserKind>
        value={tab}
        onChange={setTab}
        items={[
          { value: 'panel', label: t('access.tab_panel_users') },
          { value: 'app', label: t('access.tab_app_users') },
        ]}
      />
      <UsersTab key={tab} kind={tab} ctx={ctx} />
    </>
  )
}

function UsersTab({ kind, ctx }: { kind: UserKind; ctx: Ctx }) {
  const { t, i18n } = useTranslation()
  const [search, setSearch] = useState('')
  const [editing, setEditing] = useState<UserRow | 'new' | null>(null)
  const users = useQuery({
    queryKey: ['users', kind, search],
    queryFn: () => api.get<ListResponse<UserRow>>(`/admin/users/${kind}`, { search }),
    placeholderData: keepPreviousData,
  })
  const fmt = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium' })
  const { admin } = useAuth()
  // A tenant admin cannot open another tenant admin: the platform manages them.
  const locked = (u: UserRow) => !ctx.platform && kind === 'panel' && !!u.super_admin && u.id !== admin?.id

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
                {ctx.tenants && <th className="px-4 py-2.5 text-start font-medium">{t('access.tenant')}</th>}
                <th className="px-4 py-2.5 text-start font-medium">{t('access.role')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.user_policies')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.status')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('access.joined')}</th>
              </tr>
            </thead>
            <tbody className="divide-y">
              {users.data.data.map((u) => (
                <tr key={u.id} className={cn(!locked(u) && 'cursor-pointer hover:bg-muted/40')} onClick={() => !locked(u) && setEditing(u)}>
                  <td className="px-4 py-2.5">
                    <p className="font-medium">{u.name}{u.super_admin && <Badge tone="success" className="ms-2">{t('access.super_admin')}</Badge>}{u.totp_enabled && <Badge className="ms-1">2FA</Badge>}</p>
                    <p dir="ltr" className="text-start text-xs text-muted-foreground">{u.email ?? u.phone}</p>
                  </td>
                  {ctx.tenants && <td className="px-4 py-2.5 text-xs">{u.tenant_id == null ? t('access.no_tenant') : (ctx.tenants.get(u.tenant_id) ?? u.tenant_id)}</td>}
                  <td dir="ltr" className="px-4 py-2.5 text-start font-mono text-xs">{u.role}</td>
                  <td className="px-4 py-2.5">{locked(u) ? <span className="text-xs text-muted-foreground">{t('access.managed_by_platform')}</span> : u.policies.map((k) => <Badge key={k} className="me-1">{k}</Badge>)}</td>
                  <td className="px-4 py-2.5"><Badge tone={u.active ? 'success' : 'neutral'}>{u.active ? t('access.active') : t('access.inactive')}</Badge></td>
                  <td className="px-4 py-2.5 text-xs text-muted-foreground">{fmt.format(new Date(u.created_at))}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Card>
      {editing === 'new' && <NewUserDialog kind={kind} ctx={ctx} onClose={() => setEditing(null)} />}
      <UserSheet kind={kind} user={editing === 'new' ? null : editing} ctx={ctx} onClose={() => setEditing(null)} />
    </>
  )
}

function NewUserDialog({ kind, ctx, onClose }: { kind: UserKind; ctx: Ctx; onClose: () => void }) {
  const { t } = useTranslation()
  const refresh = useRefreshAccess()
  const roles = ctx.roles[kind]
  const [form, setForm] = useState({ name: '', email: '', phone: '', password: '', role: roles[0] ?? '', super_admin: false,
    // App users always belong to a tenant in a multi-tenant install.
    tenant: kind === 'app' ? ([...ctx.tenantSlugs.keys()][0] ?? '') : '' })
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
            {roles.map((r) => <option key={r} value={r}>{r}</option>)}
          </Select>
        </FormRow>
        {ctx.tenants && (
          <FormRow label={t('access.tenant')}>
            <Select value={form.tenant} onChange={(e) => setForm({ ...form, tenant: e.target.value })}>
              {kind === 'panel' && <option value="">{t('access.no_tenant')}</option>}
              {[...ctx.tenantSlugs].map(([slug, name]) => <option key={slug} value={slug}>{name}</option>)}
            </Select>
          </FormRow>
        )}
        {kind === 'panel' && ctx.platform && <Switch checked={form.super_admin} onChange={(v) => setForm({ ...form, super_admin: v })} label={t('access.super_admin')} hint={t('access.super_admin_hint')} />}
      </div>
    </Dialog>
  )
}

function UserSheet({ kind, user, ctx, onClose }: { kind: UserKind; user: UserRow | null; ctx: Ctx; onClose: () => void }) {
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
        name: u.name, role: u.role, active: u.active,
        // Direct policies and the admin flag are platform matters.
        ...(ctx.platform ? { policies: u.policies } : {}),
        ...((u as UserRow & { reset_two_factor?: boolean }).reset_two_factor ? { reset_two_factor: true } : {}),
        ...(kind === 'panel' && ctx.platform ? { super_admin: u.super_admin } : {}),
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
            {(ctx.roles[kind].includes(draft.role) ? ctx.roles[kind] : [draft.role, ...ctx.roles[kind]]).map((r) => <option key={r} value={r}>{r}</option>)}
          </Select>
        </FormRow>
        <div className="space-y-4 rounded-lg border p-4">
          <Switch checked={draft.active} disabled={self} onChange={(v) => setDraft({ ...draft, active: v })} label={t('access.active')} hint={t('access.active_hint')} />
          {kind === 'panel' && ctx.platform && (
            <Switch checked={!!draft.super_admin} disabled={self} onChange={(v) => setDraft({ ...draft, super_admin: v })} label={t('access.super_admin')} hint={t('access.super_admin_hint')} />
          )}
        </div>
        {ctx.policies && (
        <FormRow label={t('access.user_policies')} hint={t('access.user_policies_hint')}>
          <div className="space-y-1.5 rounded-lg border p-3">
            {ctx.policies.map((p) => (
              <Checkbox key={p.id} label={p.name} checked={draft.policies.includes(p.id)}
                onChange={() => setDraft({ ...draft, policies: draft.policies.includes(p.id) ? draft.policies.filter((k) => k !== p.id) : [...draft.policies, p.id] })} />
            ))}
          </div>
        </FormRow>
        )}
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

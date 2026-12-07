import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Building2, DatabaseZap, Palette, Plus } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { FormRow, Input } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { api, ApiError } from '@/lib/api'

import { BrandingDialog } from './branding-dialog'
import { type Tenant, useIsPlatformAdmin, useTenants } from './use-tenants'

/** Platform admins manage the tenants of a multi-tenant install. */
export function TenantsPage() {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const platform = useIsPlatformAdmin()
  const tenants = useTenants()
  const [slug, setSlug] = useState('')
  const [name, setName] = useState('')
  const [adopted, setAdopted] = useState<string | null>(null)
  const [branding, setBranding] = useState<Tenant | null>(null)
  const perSchema = tenants.data?.mode === 'schema_per_tenant'
  const refresh = () => qc.invalidateQueries({ queryKey: ['tenants'] })

  const create = useMutation({
    mutationFn: () => api.post('/admin/tenants', { slug: slug.trim().toLowerCase(), name: name.trim() }),
    onSuccess: async () => {
      setSlug('')
      setName('')
      await refresh()
    },
  })
  const toggle = useMutation({ mutationFn: (x: Tenant) => api.patch(`/admin/tenants/${x.id}`, { active: !x.active }), onSuccess: refresh })
  const adopt = useMutation({
    mutationFn: (x: Tenant) => api.post<{ data: { collections: number; users: number; files: number } }>(`/admin/tenants/${x.id}/adopt`),
    onSuccess: (r, x) => {
      setAdopted(t('tenants.adopted', { name: x.name, ...r.data }))
      void refresh()
    },
  })

  if (!platform) return <EmptyState icon={Building2} title={t('tenants.platform_only')} />
  if (tenants.isLoading) return <Skeleton className="h-64" />
  if (tenants.data && !tenants.data.shared) {
    return (
      <>
        <PageHeader title={t('tenants.title')} description={t('tenants.subtitle')} />
        <EmptyState icon={Building2} title={t('tenants.single')} hint={<span dir="ltr" className="font-mono text-xs">tenancy = "shared_database" | "schema_per_tenant"</span>} />
      </>
    )
  }
  const error = create.error ?? toggle.error ?? adopt.error ?? tenants.error
  const list = tenants.data?.data ?? []

  return (
    <>
      <PageHeader title={t('tenants.title')} description={t('tenants.subtitle')} />
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      {perSchema && <div role="note" className="mb-4 rounded-lg border bg-muted px-4 py-3 text-sm text-muted-foreground">{t('tenants.per_schema')}</div>}
      {adopted && <div role="status" className="mb-4 rounded-lg border border-success/40 bg-success/10 px-4 py-3 text-sm">{adopted}</div>}

      <Card className="mb-6 p-5">
        <form className="grid gap-4 sm:grid-cols-[1fr_1fr_auto] sm:items-end" onSubmit={(e) => { e.preventDefault(); create.mutate() }}>
          <FormRow label={t('tenants.slug')} hint={t('tenants.slug_hint')}>
            <Input dir="ltr" className="font-mono" value={slug} onChange={(e) => setSlug(e.target.value)} placeholder="acme" pattern="[a-z0-9-]{2,40}" required />
          </FormRow>
          <FormRow label={t('tenants.name')}>
            <Input value={name} onChange={(e) => setName(e.target.value)} required />
          </FormRow>
          <Button type="submit" disabled={create.isPending}><Plus />{t('tenants.create')}</Button>
        </form>
      </Card>

      {list.length === 0 ? (
        <EmptyState icon={Building2} title={t('tenants.empty')} />
      ) : (
        <Card className="overflow-hidden">
          <table className="w-full text-sm">
            <thead className="bg-muted/50 text-xs text-muted-foreground">
              <tr>
                <th className="px-4 py-2.5 text-start font-medium">{t('tenants.name')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('tenants.slug')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('tenants.people')}</th>
                <th className="px-4 py-2.5 text-start font-medium">{t('tenants.active')}</th>
                <th className="px-4 py-2.5" />
              </tr>
            </thead>
            <tbody className="divide-y">
              {list.map((x) => (
                <tr key={x.id}>
                  <td className="px-4 py-3 font-medium">
                    <span className="flex items-center gap-2">
                      {x.logo && <img src={x.logo} alt="" className="size-5 object-contain" />}
                      {x.brand_color && <span className="size-3 rounded-full border" style={{ background: x.brand_color }} />}
                      {x.name}
                      {x.domain && <Badge className="font-mono" dir="ltr">{x.domain}</Badge>}
                    </span>
                  </td>
                  <td className="px-4 py-3"><Badge className="font-mono" dir="ltr">{x.slug}</Badge></td>
                  <td className="px-4 py-3 tabular-nums text-muted-foreground">{t('tenants.counts', { users: x.users, admins: x.admins })}</td>
                  <td className="px-4 py-3"><Switch checked={x.active} disabled={toggle.isPending} onChange={() => toggle.mutate(x)} /></td>
                  <td className="px-4 py-3 text-end">
                    <Button variant="ghost" size="sm" onClick={() => setBranding(x)}><Palette />{t('branding.edit')}</Button>
                    {!perSchema && (
                      <Button variant="ghost" size="sm" title={t('tenants.adopt_hint')} disabled={adopt.isPending}
                        onClick={() => confirm(t('tenants.adopt_confirm', { name: x.name })) && adopt.mutate(x)}>
                        <DatabaseZap />{t('tenants.adopt')}
                      </Button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </Card>
      )}
      {branding && <BrandingDialog tenant={branding} domains={!!tenants.data?.custom_domains} onClose={() => setBranding(null)} />}
    </>
  )
}

import { useMutation, useQueryClient } from '@tanstack/react-query'
import { ImageUp, Trash2 } from 'lucide-react'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { foregroundFor } from '@/lib/branding'
import { SERVER_INFO_KEY } from '@/lib/server-info'

import type { Tenant } from './use-tenants'

const COLOR = /^#[0-9a-f]{6}$/

/** What the branding form edits: a tenant's id, name and current branding. */
export interface BrandingTarget {
  id: number
  name: string
  brand_name: string | null
  brand_color: string | null
  logo: string | null
  domain?: string | null
}

/** State and calls of the branding form, shared by the platform dialog and the tenant admin page. */
export function useBrandingForm(tenant: BrandingTarget, domains: boolean) {
  const qc = useQueryClient()
  const [name, setName] = useState(tenant.brand_name ?? '')
  const [color, setColor] = useState(tenant.brand_color ?? '')
  const [logo, setLogo] = useState(tenant.logo)
  const [domain, setDomain] = useState(tenant.domain ?? '')
  const refresh = () =>
    Promise.all([
      qc.invalidateQueries({ queryKey: ['tenants'] }),
      qc.invalidateQueries({ queryKey: ['branding'] }),
      qc.invalidateQueries({ queryKey: SERVER_INFO_KEY }),
    ])
  const save = useMutation({
    mutationFn: async () => {
      await api.put(`/admin/tenants/${tenant.id}/branding`, { name: name.trim() || null, color: color || null })
      if (domains && domain.trim() !== (tenant.domain ?? '')) {
        await api.put(`/admin/tenants/${tenant.id}/domain`, { domain: domain.trim() || null })
      }
    },
    onSuccess: refresh,
  })
  const upload = useMutation({
    mutationFn: (f: File) => {
      const form = new FormData()
      form.append('file', f)
      return api.upload<{ data: { logo: string } }>(`/admin/tenants/${tenant.id}/logo`, form)
    },
    onSuccess: async (r) => {
      setLogo(r.data.logo)
      await refresh()
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/tenants/${tenant.id}/logo`),
    onSuccess: async () => {
      setLogo(null)
      await refresh()
    },
  })
  const valid = color === '' || COLOR.test(color)
  return { tenant, domains, name, setName, color, setColor, logo, domain, setDomain, save, upload, remove, valid, error: save.error ?? upload.error ?? remove.error }
}

export type BrandingForm = ReturnType<typeof useBrandingForm>

/** The branding fields with a live preview. */
export function BrandingFields({ form }: { form: BrandingForm }) {
  const { t } = useTranslation()
  const file = useRef<HTMLInputElement>(null)
  const { tenant, domains, name, setName, color, setColor, logo, domain, setDomain, upload, remove, valid, error } = form
  const shown = valid && color ? color : undefined
  return (
    <div className="grid gap-5">
      {error && <ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote>}
      <FormRow label={t('branding.name')} hint={t('branding.name_hint')}>
        <Input value={name} maxLength={80} placeholder={tenant.name} onChange={(e) => setName(e.target.value)} />
      </FormRow>
      <FormRow label={t('branding.color')} hint={t('branding.color_hint')}>
        <div className="flex items-center gap-3">
          <input type="color" aria-label={t('branding.color')} className="h-9 w-12 cursor-pointer rounded-md border bg-transparent"
            value={shown ?? '#059669'} onChange={(e) => setColor(e.target.value)} />
          <Input dir="ltr" className="w-32 font-mono" value={color} placeholder="#059669" aria-invalid={!valid}
            onChange={(e) => setColor(e.target.value.trim().toLowerCase())} />
          {color && <Button variant="ghost" size="sm" onClick={() => setColor('')}>{t('branding.reset')}</Button>}
        </div>
      </FormRow>
      <FormRow label={t('branding.logo')} hint={t('branding.logo_hint')}>
        <div className="flex items-center gap-3">
          <div className="grid size-14 place-items-center rounded-lg border bg-muted">
            {logo ? <img src={logo} alt="" className="size-12 object-contain" /> : <ImageUp className="size-5 text-muted-foreground" />}
          </div>
          <input ref={file} type="file" accept="image/png,image/jpeg,image/webp" className="hidden"
            onChange={(e) => { const f = e.target.files?.[0]; if (f) upload.mutate(f); e.target.value = '' }} />
          <Button variant="outline" size="sm" disabled={upload.isPending} onClick={() => file.current?.click()}><ImageUp />{t('branding.upload')}</Button>
          {logo && <Button variant="ghost" size="sm" disabled={remove.isPending} onClick={() => remove.mutate()}><Trash2 />{t('branding.remove')}</Button>}
        </div>
      </FormRow>
      {domains && (
        <FormRow label={t('branding.domain')} hint={t('branding.domain_hint')}>
          <Input dir="ltr" className="font-mono" value={domain} maxLength={253} placeholder="portal.example.com"
            onChange={(e) => setDomain(e.target.value)} />
        </FormRow>
      )}
      <div>
        <div className="mb-2 text-xs text-muted-foreground">{t('branding.preview')}</div>
        <div className="flex items-center gap-3 rounded-lg border p-3">
          {logo && <img src={logo} alt="" className="size-8 object-contain" />}
          <span className="font-semibold">{name.trim() || tenant.name}</span>
          <span className={`ms-auto rounded-md px-3 py-1.5 text-sm font-medium ${shown ? '' : 'bg-primary text-primary-foreground'}`}
            style={shown ? { background: shown, color: foregroundFor(shown) } : undefined}>
            {t('branding.sample')}
          </span>
        </div>
      </div>
    </div>
  )
}

/** Name, colour and logo a tenant's people see in the panel and on sign-in. */
export function BrandingDialog({ tenant, domains, onClose }: { tenant: Tenant; domains: boolean; onClose: () => void }) {
  const { t } = useTranslation()
  const form = useBrandingForm(tenant, domains)
  return (
    <Dialog
      open
      onClose={onClose}
      title={t('branding.title', { name: tenant.name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>{t('common.cancel')}</Button>
          <Button disabled={!form.valid || form.save.isPending} onClick={() => form.save.mutate(undefined, { onSuccess: onClose })}>{t('common.save')}</Button>
        </>
      }
    >
      <BrandingFields form={form} />
    </Dialog>
  )
}

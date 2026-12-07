// Consent for an MCP client that asks to act as the signed-in admin
// (OAuth 2.1, `services::mcp_oauth`). The server parked the request; this
// page only sends the decision.
import { useMutation, useQuery } from '@tanstack/react-query'
import { Building2, Eye, Laptop, PencilLine, PlugZap } from 'lucide-react'
import { useState } from 'react'
import { Trans, useTranslation } from 'react-i18next'
import { useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Checkbox } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { useServerInfo } from '@/lib/server-info'
import { useAuth } from '@/providers/auth'

interface ConsentInfo {
  client_id: string
  client_name: string
  kind: 'dcr' | 'metadata'
  redirect_host: string
  redirect_uri: string
  loopback: boolean
  write: boolean
  /** Shared installs: the tenant an approval binds to, or the platform. */
  binding: { tenant: { id: number; slug: string; name: string } | null; per_schema: boolean } | null
}

export function ConnectPage() {
  const { t } = useTranslation()
  const { admin } = useAuth()
  const [params] = useSearchParams()
  const id = params.get('request') ?? ''
  const project = useServerInfo().data?.name
  const [allowWrite, setAllowWrite] = useState(false)
  const info = useQuery({
    queryKey: ['mcp-consent', id],
    queryFn: () => api.get<{ data: ConsentInfo }>(`/admin/mcp/consent/${encodeURIComponent(id)}`).then((r) => r.data),
    enabled: !!id,
    retry: false,
    staleTime: Infinity,
  })
  const decide = useMutation({
    mutationFn: (approve: boolean) => api.post<{ data: { redirect: string } }>(`/admin/mcp/consent/${encodeURIComponent(id)}`, { approve, allow_write: allowWrite }),
    onSuccess: (r) => window.location.assign(r.data.redirect),
  })
  const c = info.data
  const name = c?.client_name || t('mcp_connect.unnamed')
  const failure = info.error ?? decide.error

  return (
    <div className="grid min-h-dvh place-items-center bg-muted/40 p-4">
      <Card className="w-full max-w-md overflow-hidden shadow-sm">
        <div className="flex items-center gap-3 border-b px-6 py-4">
          <img src="/favicon.svg" alt="" className="size-7" />
          <span className="font-semibold">{project ?? t('app.name')}</span>
          <span className="ms-auto truncate text-xs text-muted-foreground" dir="ltr">{admin?.email}</span>
        </div>
        {!id || (info.isError && !c) ? (
          <div className="space-y-3 p-6">
            <h1 className="text-lg font-semibold">{t('mcp_connect.expired_title')}</h1>
            <p className="text-sm text-muted-foreground">{t('mcp_connect.expired')}</p>
          </div>
        ) : !c ? (
          <div className="p-6 text-sm text-muted-foreground">…</div>
        ) : (
          <div className="space-y-5 p-6">
            <div className="flex items-start gap-3">
              <span className="grid size-10 shrink-0 place-items-center rounded-lg bg-primary/10 text-primary"><PlugZap className="size-5" /></span>
              <div className="min-w-0">
                <h1 className="text-lg font-semibold leading-snug"><Trans i18nKey="mcp_connect.title" values={{ name }} components={{ n: <bdi /> }} /></h1>
                <p className="mt-1 text-sm text-muted-foreground">{t('mcp_connect.subtitle')}</p>
              </div>
            </div>

            <div className="space-y-1 rounded-lg border p-3">
              <p className="text-xs text-muted-foreground">{t('mcp_connect.returns_to')}</p>
              <p dir="ltr" className="break-all text-start font-mono text-sm font-medium">{c.redirect_host}</p>
              {c.kind === 'metadata' && <p dir="ltr" className="break-all text-start font-mono text-xs text-muted-foreground">{c.client_id}</p>}
            </div>

            {c.loopback && (
              <div className="flex gap-2 rounded-lg border border-warning/40 bg-warning/10 p-3 text-sm">
                <Laptop className="mt-0.5 size-4 shrink-0" />
                <span>{t('mcp_connect.loopback')}</span>
              </div>
            )}

            {c.binding && (
              <div className={c.binding.tenant || !c.binding.per_schema ? 'flex gap-2 rounded-lg border p-3 text-sm' : 'flex gap-2 rounded-lg border border-warning/40 bg-warning/10 p-3 text-sm'}>
                <Building2 className="mt-0.5 size-4 shrink-0" />
                <span>{c.binding.tenant ? t('mcp_connect.bound_tenant', { name: c.binding.tenant.name }) : c.binding.per_schema ? t('mcp_connect.bound_platform_schema') : t('mcp_connect.bound_platform')}</span>
              </div>
            )}

            <ul className="space-y-2 text-sm">
              <li className="flex items-center gap-2"><Eye className="size-4 text-muted-foreground" />{t('mcp_connect.read')}</li>
              {c.write && (
                <li className="flex items-start gap-2">
                  <PencilLine className="mt-0.5 size-4 text-muted-foreground" />
                  <div className="space-y-1">
                    <Checkbox label={t('mcp_connect.write')} checked={allowWrite} onChange={(e) => setAllowWrite(e.target.checked)} />
                    <p className="text-xs text-muted-foreground">{t('mcp_connect.write_hint')}</p>
                  </div>
                </li>
              )}
            </ul>
            <p className="text-xs text-muted-foreground">{t('mcp_connect.as_you')}</p>

            {failure && <ErrorNote>{failure instanceof ApiError ? failure.message : String(failure)}</ErrorNote>}

            <div className="flex gap-2">
              <Button className="flex-1" disabled={decide.isPending || decide.isSuccess} onClick={() => decide.mutate(true)}>{t('mcp_connect.allow')}</Button>
              <Button variant="outline" className="flex-1" disabled={decide.isPending || decide.isSuccess} onClick={() => decide.mutate(false)}>{t('mcp_connect.deny')}</Button>
            </div>
          </div>
        )}
      </Card>
    </div>
  )
}

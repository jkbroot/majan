// Sign-in with an identity provider (`[[oauth_providers]]` with `panel = true`).
// Admins are never created here: an identity works once linked to an admin.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound, Link2, Unlink } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card, CardBody, CardHeader } from '@/components/ui/card'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { pkcePair } from '@/lib/pkce'

export interface Provider { id: string; label: string; kind: 'oidc' | 'github' }
const VERIFIER = 'majan.sso_verifier'

export function usePanelProviders() {
  return useQuery({
    queryKey: ['panel-providers'],
    queryFn: () => api.get<{ data: Provider[] }>('/admin/auth/providers').then((r) => r.data),
    staleTime: 300_000,
    retry: false,
  })
}

/** Buttons on the sign-in page; nothing when no provider is offered. */
export function SsoButtons({ disabled }: { disabled?: boolean }) {
  const { t } = useTranslation()
  const { data } = usePanelProviders()
  const start = useMutation({
    mutationFn: async (id: string) => {
      const { verifier, challenge } = await pkcePair()
      sessionStorage.setItem(VERIFIER, verifier)
      const r = await api.post<{ data: { url: string } }>(`/admin/auth/oauth/${encodeURIComponent(id)}/start`, { code_challenge: challenge })
      window.location.assign(r.data.url)
    },
  })
  if (!data?.length) return null
  return (
    <div className="space-y-3">
      <div className="flex items-center gap-3 text-xs text-muted-foreground"><span className="h-px flex-1 bg-border" />{t('auth.or')}<span className="h-px flex-1 bg-border" /></div>
      {start.error && <ErrorNote>{start.error instanceof ApiError ? start.error.message : String(start.error)}</ErrorNote>}
      {data.map((p) => (
        <Button key={p.id} type="button" variant="outline" className="w-full" disabled={disabled || start.isPending} onClick={() => start.mutate(p.id)}>
          <KeyRound />{t('auth.sso_with', { name: p.label })}
        </Button>
      ))}
    </div>
  )
}

/** The provider sent the browser back to `/login/sso`: the code (or error) and this tab's verifier. */
export function takeSsoReturn(): { code?: string; error?: string; verifier?: string } | null {
  if (window.location.pathname !== '/login/sso') return null
  const q = new URLSearchParams(window.location.search)
  const verifier = sessionStorage.getItem(VERIFIER) ?? undefined
  sessionStorage.removeItem(VERIFIER)
  window.history.replaceState(null, '', '/')
  return { code: q.get('code') ?? undefined, error: q.get('error') ?? undefined, verifier }
}

interface Identity { id: number; provider: string; email: string | null; created_at: string; last_used_at: string | null }

/** Account page: identities linked to this admin, and providers to link. */
export function IdentitiesCard() {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const providers = usePanelProviders()
  const list = useQuery({ queryKey: ['admin-identities'], queryFn: () => api.get<{ data: Identity[] }>('/admin/auth/identities').then((r) => r.data) })
  const link = useMutation({
    mutationFn: async (id: string) => window.location.assign((await api.post<{ data: { url: string } }>(`/admin/auth/link/${encodeURIComponent(id)}`)).data.url),
  })
  const unlink = useMutation({ mutationFn: (id: number) => api.delete(`/admin/auth/identities/${id}`), onSuccess: () => qc.invalidateQueries({ queryKey: ['admin-identities'] }) })
  const q = new URLSearchParams(window.location.search)
  const linked = q.get('linked')
  const failed = q.get('error')
  if (!providers.data?.length && !list.data?.length) return null
  const name = (id: string) => providers.data?.find((p) => p.id === id)?.label ?? id
  const fmt = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium' })

  return (
    <Card className="mt-6 max-w-2xl">
      <CardHeader title={<span className="flex items-center gap-2"><KeyRound className="size-4" />{t('account.sso')}</span>} description={t('account.sso_hint')} />
      <CardBody className="space-y-4">
        {linked && <p className="rounded-md bg-success/10 px-3 py-2 text-sm">{t('account.sso_linked', { name: name(linked) })}</p>}
        {failed && <ErrorNote>{t(`auth.sso_error.${failed}`, { defaultValue: t('auth.sso_error.sign_in_failed') })}</ErrorNote>}
        {!!list.data?.length && (
          <ul className="divide-y">
            {list.data.map((i) => (
              <li key={i.id} className="flex flex-wrap items-center gap-3 py-2.5 text-sm">
                <span className="font-medium">{name(i.provider)}</span>
                {i.email && <span dir="ltr" className="text-muted-foreground">{i.email}</span>}
                <span className="ms-auto text-xs text-muted-foreground">{i.last_used_at ? t('endpoints.last_used', { date: fmt.format(new Date(i.last_used_at)) }) : t('endpoints.never_used')}</span>
                <Button variant="ghost" size="sm" disabled={unlink.isPending} onClick={() => void ask(t('account.sso_unlink_confirm', { name: name(i.provider) }), { danger: true }).then((ok) => ok && unlink.mutate(i.id))}><Unlink />{t('account.sso_unlink')}</Button>
              </li>
            ))}
          </ul>
        )}
        <div className="flex flex-wrap gap-2">
          {providers.data?.map((p) => (
            <Button key={p.id} variant="outline" size="sm" disabled={link.isPending} onClick={() => link.mutate(p.id)}><Link2 />{t('account.sso_link', { name: p.label })}</Button>
          ))}
        </div>
      </CardBody>
    </Card>
  )
}

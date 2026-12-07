// Sign-in for other apps (OpenID Connect): the person signs in here, sees
// which app asks and what it learns, and approves or denies. The server
// re-checks everything; this page only carries the decision.
import { useMutation, useQuery } from '@tanstack/react-query'
import { ShieldCheck } from 'lucide-react'
import { useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError, auth } from '@/lib/api'

import { useAppAuth } from './auth'
import { LoginPage, PreferenceButtons } from './login-page'

interface Info {
  client_name: string
  redirect_host: string
  scopes: string[]
  trusted: boolean
  login: boolean
  tenant: string | null
}

const requestId = () => new URLSearchParams(window.location.search).get('request') ?? ''

export function OidcConsent() {
  const { t } = useTranslation()
  const { user, logout } = useAppAuth()
  const id = requestId()
  const info = useQuery({
    queryKey: ['oidc-request', id],
    queryFn: () => api.get<{ data: Info }>(`/oidc/requests/${encodeURIComponent(id)}`).then((r) => r.data),
    retry: false,
    staleTime: Infinity,
  })
  // Header tenancy: sign in to the app's own tenant.
  if (info.data?.tenant && auth.tenant !== info.data.tenant) auth.setTenant(info.data.tenant)
  // prompt=login: sign in again, once per request.
  const forced = useRef(false)
  useEffect(() => {
    const key = `majan.oidc.login.${id}`
    if (info.data?.login && user && !forced.current && !sessionStorage.getItem(key)) {
      forced.current = true
      sessionStorage.setItem(key, '1')
      logout()
    }
  }, [info.data?.login, user, id, logout])

  const decide = useMutation({
    mutationFn: (approve: boolean) => api.post<{ data: { redirect: string } }>(`/oidc/requests/${encodeURIComponent(id)}`, { approve }),
    onSuccess: (r) => window.location.assign(r.data.redirect),
  })
  // Trusted (first-party) apps skip the question.
  const auto = useRef(false)
  useEffect(() => {
    if (info.data?.trusted && user && !auto.current) {
      auto.current = true
      decide.mutate(true)
    }
  }, [info.data?.trusted, user, decide])

  if (info.isLoading) return <div className="grid min-h-dvh place-items-center text-sm text-muted-foreground">…</div>
  if (info.error || !info.data) {
    return (
      <main className="grid min-h-dvh place-items-center p-6">
        <div className="max-w-sm"><ErrorNote>{info.error instanceof ApiError ? info.error.message : t('oidc_consent.expired')}</ErrorNote></div>
      </main>
    )
  }
  const d = info.data
  if (!user) return <LoginPage notice={t('oidc_consent.sign_in_for', { app: d.client_name })} />

  const error = decide.error
  const other = error instanceof ApiError && error.status === 403
  return (
    <main className="flex min-h-dvh flex-col">
      <div className="flex justify-end p-4"><PreferenceButtons /></div>
      <div className="flex flex-1 items-center justify-center px-6 pb-16">
        <div className="w-full max-w-md rounded-xl border bg-card p-6 shadow-sm">
          <div className="mb-4 flex items-center gap-3">
            <span className="grid size-10 place-items-center rounded-lg bg-primary/10 text-primary"><ShieldCheck className="size-5" /></span>
            <div>
              <h1 className="text-lg font-semibold">{t('oidc_consent.title', { app: d.client_name })}</h1>
              <p className="text-sm text-muted-foreground">{t('oidc_consent.as', { name: user.name })}</p>
            </div>
          </div>
          <p className="mb-2 text-sm">{t('oidc_consent.shares')}</p>
          <ul className="mb-4 list-disc space-y-1 ps-5 text-sm">
            <li>{t('oidc_consent.scope.openid')}</li>
            {d.scopes.filter((s) => s !== 'openid').map((s) => <li key={s}>{t(`oidc_consent.scope.${s}`)}</li>)}
          </ul>
          <p className="mb-6 text-xs text-muted-foreground">{t('oidc_consent.goes_to')} <span dir="ltr" className="font-mono">{d.redirect_host}</span></p>
          {error && (
            <div className="mb-4">
              <ErrorNote>{other ? t('oidc_consent.other_workspace') : error instanceof ApiError ? error.message : String(error)}</ErrorNote>
            </div>
          )}
          <div className="flex flex-wrap justify-end gap-2">
            {other && <Button variant="ghost" onClick={logout}>{t('oidc_consent.switch')}</Button>}
            <Button variant="outline" disabled={decide.isPending} onClick={() => decide.mutate(false)}>{t('oidc_consent.deny')}</Button>
            <Button disabled={decide.isPending || other} onClick={() => decide.mutate(true)}>{t('oidc_consent.allow')}</Button>
          </div>
        </div>
      </div>
    </main>
  )
}

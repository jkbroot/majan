import { useQuery } from '@tanstack/react-query'
import { DoorClosed, LayoutGrid } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { createBrowserRouter, Link, Navigate, RouterProvider, useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { AskHost } from '@/components/ui/confirm'
import { EmptyState, ErrorNote, Skeleton } from '@/components/ui/misc'
import { pick } from '@/features/panels/types'
import { api } from '@/lib/api'

import { oauthFinish, useAppAuth } from './auth'
import { OidcConsent } from './oidc-consent'
import { LoginPage, PreferenceButtons } from './login-page'
import { DashboardPage, HomeRedirect, ItemPage, ListPage, PanelShell } from './shell'

interface Entry { key: string; title?: Record<string, string>; color?: string }

export function usePanels() {
  return useQuery({ queryKey: ['panels'], queryFn: () => api.get<{ data: Entry[] }>('/panel').then((r) => r.data) })
}

/** `/app/`: straight into the only panel, or a choice between several. */
function Picker() {
  const { t, i18n } = useTranslation()
  const { user, logout } = useAppAuth()
  const { data, isLoading, error } = usePanels()
  if (isLoading) return <div className="p-10"><Skeleton className="mx-auto h-40 max-w-md" /></div>
  if (data?.length === 1) return <Navigate to={`/${data[0].key}`} replace />
  return (
    <div className="min-h-dvh bg-background">
      <div className="flex justify-end p-4"><PreferenceButtons /></div>
      <div className="mx-auto max-w-lg px-6 pt-10">
        {error && <ErrorNote>{String(error)}</ErrorNote>}
        {!data?.length ? (
          <EmptyState icon={DoorClosed} title={t('app_panel.no_access')} hint={t('app_panel.no_access_hint', { name: user?.name ?? '' })}
            action={<Button variant="outline" onClick={logout}>{t('auth.logout')}</Button>} />
        ) : (
          <>
            <img src={`${import.meta.env.BASE_URL}favicon.svg`} alt="Majan" className="mb-4 size-10" />
            <h1 className="mb-1 text-xl font-semibold">{t('app_panel.choose_panel')}</h1>
            <p className="mb-6 text-sm text-muted-foreground">{user?.name}</p>
            <div className="space-y-2">
              {data.map((p) => (
                <Link key={p.key} to={`/${p.key}`} className="block">
                  <Card className="flex items-center gap-3 p-4 transition-colors hover:border-primary/40">
                    <span className="grid size-10 place-items-center rounded-lg text-white" style={{ background: p.color ?? 'var(--primary)' }}><LayoutGrid className="size-5" /></span>
                    <span className="font-medium">{pick(p.title, i18n.resolvedLanguage ?? 'ar', p.key)}</span>
                  </Card>
                </Link>
              ))}
            </div>
          </>
        )}
      </div>
    </div>
  )
}

/** Where OAuth providers send the browser back to (through Majan). */
function OAuthCallback() {
  const { t } = useTranslation()
  const [params] = useSearchParams()
  const { accept } = useAppAuth()
  const [failed, setFailed] = useState(false)
  const once = useRef(false)
  useEffect(() => {
    if (once.current) return
    once.current = true
    const code = params.get('code')
    if (!code || params.get('error')) return setFailed(true)
    oauthFinish(code, params.get('state'))
      .then((s) => { accept(s); window.location.replace('/app/') })
      .catch(() => setFailed(true))
  }, [params, accept])
  return (
    <div className="grid min-h-dvh place-items-center p-6 text-sm text-muted-foreground">
      {failed ? <div className="space-y-3 text-center"><ErrorNote>{t('app_panel.login_failed')}</ErrorNote><Link to="/" className="underline">{t('app_panel.back_to_sign_in')}</Link></div> : t('common.loading')}
    </div>
  )
}

const router = createBrowserRouter(
  [
    { path: '/auth/callback', element: <OAuthCallback /> },
    { path: '/', element: <Picker /> },
    {
      path: '/:panel',
      element: <PanelShell />,
      children: [
        { index: true, element: <HomeRedirect /> },
        { path: 'd/:dashboard', element: <DashboardPage /> },
        { path: 'r/:resource', element: <ListPage /> },
        { path: 'r/:resource/:id', element: <ItemPage /> },
        { path: '*', element: <Navigate to=".." replace /> },
      ],
    },
  ],
  { basename: '/app' },
)

const callbackRouter = createBrowserRouter([{ path: '*', element: <OAuthCallback /> }], { basename: '/app/auth/callback' })

export function App() {
  const { user, loading } = useAppAuth()
  // Sign-in for other apps has its own page, before the panel's gate.
  if (window.location.pathname.startsWith('/app/oidc')) return loading ? null : <OidcConsent />
  if (loading) return <div className="grid min-h-dvh place-items-center text-sm text-muted-foreground">…</div>
  if (!user) {
    // Signed out, the only page besides sign-in is the OAuth return.
    if (window.location.pathname.startsWith('/app/auth/callback')) return <RouterProvider router={callbackRouter} />
    return <LoginPage />
  }
  return (
    <>
      <RouterProvider router={router} />
      <AskHost />
    </>
  )
}

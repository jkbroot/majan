import { useMutation, useQuery } from '@tanstack/react-query'
import { Fingerprint, Languages, LogIn, Mail, Moon, Smartphone, Sun } from 'lucide-react'
import { type FormEvent, type ReactNode, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { FormRow, Input } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError, auth } from '@/lib/api'
import { cn } from '@/lib/cn'
import { useApplyBranding } from '@/lib/branding'
import { useServerInfo } from '@/lib/server-info'
import { usePreferences } from '@/providers/preferences'

import { type AppUser, oauthStart, passkeyLogin, useAppAuth } from './auth'

type Mode = 'password' | 'otp'

export function PreferenceButtons() {
  const { t } = useTranslation()
  const { theme, setTheme, locale, setLocale } = usePreferences()
  const dark = theme === 'dark' || (theme === 'system' && matchMedia('(prefers-color-scheme: dark)').matches)
  return (
    <div className="flex items-center gap-1">
      <Button variant="ghost" size="icon" aria-label={t('app_panel.switch_language')} onClick={() => setLocale(locale === 'ar' ? 'en' : 'ar')}><Languages /></Button>
      <Button variant="ghost" size="icon" aria-label={t('app_panel.toggle_theme')} onClick={() => setTheme(dark ? 'light' : 'dark')}>{dark ? <Sun /> : <Moon />}</Button>
    </div>
  )
}

/** `notice` explains why sign-in is asked (another app is waiting). */
export function LoginPage({ notice }: { notice?: ReactNode } = {}) {
  const { t } = useTranslation()
  const { accept } = useAppAuth()
  const info = useServerInfo()
  const [mode, setMode] = useState<Mode>('password')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [phone, setPhone] = useState('')
  const [code, setCode] = useState('')
  const [sent, setSent] = useState(false)
  const [tenant, setTenant] = useState(auth.tenant ?? '')
  // A tenant named by the address (subdomain or own domain) needs no workspace field.
  const multi = !!info.data && info.data.tenancy !== 'single' && !info.data.tenant_from_address
  const brand = info.data?.branding ?? null
  useApplyBranding(brand)
  const providers = useQuery({
    queryKey: ['oauth-providers'],
    queryFn: () => api.get<{ data: { id: string; label: string }[] }>('/auth/oauth/providers').then((r) => r.data),
    retry: false,
  })

  const withTenant = () => auth.setTenant(multi && tenant.trim() ? tenant.trim() : null)
  const run = useMutation({
    mutationFn: async (step: 'password' | 'send' | 'verify' | 'passkey' | string) => {
      withTenant()
      if (step === 'password') return accept(await api.post<{ token: string; user: AppUser }>('/auth/login', { email, password }))
      if (step === 'send') {
        await api.post('/auth/otp/send', { phone })
        return setSent(true)
      }
      if (step === 'verify') return accept(await api.post<{ token: string; user: AppUser }>('/auth/otp/verify', { phone, code }))
      if (step === 'passkey') return accept(await passkeyLogin())
      return oauthStart(step)
    },
  })
  const submit = (e: FormEvent) => {
    e.preventDefault()
    run.mutate(mode === 'password' ? 'password' : sent ? 'verify' : 'send')
  }
  const error = run.error
  const message = error instanceof ApiError ? (error.status === 401 ? t('app_panel.login_failed') : error.message) : error ? t('app_panel.login_failed') : null

  return (
    <div className="grid min-h-dvh lg:grid-cols-[1fr_minmax(0,34rem)]">
      <aside className="relative hidden overflow-hidden bg-primary text-primary-foreground lg:block">
        <div className="absolute inset-0 opacity-25 [background:radial-gradient(60rem_30rem_at_120%_-10%,white,transparent_60%),radial-gradient(40rem_25rem_at_-20%_110%,white,transparent_60%)]" />
        <div className="relative flex h-full flex-col justify-between p-12">
          <div className="flex items-center gap-2 text-lg font-semibold">
            <img src={brand?.logo ?? `${import.meta.env.BASE_URL}favicon.svg`} alt="" className="size-9 rounded-lg bg-white object-contain p-1" />
            {brand?.name ?? info.data?.name ?? 'Majan'}
          </div>
          <div className="max-w-md">
            <h1 className="text-4xl font-semibold leading-tight tracking-tight">{t('app_panel.welcome_title')}</h1>
            <p className="mt-4 text-primary-foreground/80">{t('app_panel.welcome_text')}</p>
          </div>
          <p className="text-xs text-primary-foreground/60">Majan</p>
        </div>
      </aside>
      <main className="flex flex-col">
        <div className="flex justify-end p-4"><PreferenceButtons /></div>
        <div className="flex flex-1 items-center justify-center px-6 pb-16">
          <div className="w-full max-w-sm">
            {notice && <div role="note" className="mb-6 rounded-lg border bg-muted px-4 py-3 text-sm">{notice}</div>}
            {brand && (
              <div className="mb-6 flex items-center gap-2 font-semibold lg:hidden">
                {brand.logo && <img src={brand.logo} alt="" className="size-8 object-contain" />}
                {brand.name}
              </div>
            )}
            <h2 className="text-2xl font-semibold tracking-tight">{t('app_panel.sign_in')}</h2>
            <p className="mt-1 text-sm text-muted-foreground">{t('app_panel.sign_in_hint')}</p>

            <div role="tablist" className="mt-6 grid grid-cols-2 rounded-lg bg-muted p-1 text-sm">
              {([['password', Mail, t('app_panel.with_email')], ['otp', Smartphone, t('app_panel.with_phone')]] as const).map(([m, Icon, label]) => (
                <button key={m} role="tab" type="button" aria-selected={mode === m} onClick={() => { setMode(m); run.reset() }}
                  className={cn('flex cursor-pointer items-center justify-center gap-2 rounded-md py-1.5', mode === m ? 'bg-card font-medium shadow-xs' : 'text-muted-foreground')}>
                  <Icon className="size-4" />{label}
                </button>
              ))}
            </div>

            <form className="mt-5 space-y-4" onSubmit={submit}>
              {multi && (
                <FormRow label={t('app_panel.workspace')} hint={t('app_panel.workspace_hint')}>
                  <Input dir="ltr" value={tenant} onChange={(e) => setTenant(e.target.value)} autoComplete="organization" />
                </FormRow>
              )}
              {mode === 'password' ? (
                <>
                  <FormRow label={t('auth.email')}>
                    <Input type="email" dir="ltr" required autoComplete="username" value={email} onChange={(e) => setEmail(e.target.value)} />
                  </FormRow>
                  <FormRow label={t('auth.password')}>
                    <Input type="password" dir="ltr" required autoComplete="current-password" value={password} onChange={(e) => setPassword(e.target.value)} />
                  </FormRow>
                </>
              ) : (
                <>
                  <FormRow label={t('app_panel.phone')}>
                    <Input type="tel" dir="ltr" required autoComplete="tel" value={phone} disabled={sent} onChange={(e) => setPhone(e.target.value)} />
                  </FormRow>
                  {sent && (
                    <FormRow label={t('app_panel.code')} hint={t('app_panel.code_hint')}>
                      <Input inputMode="numeric" dir="ltr" required autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} />
                    </FormRow>
                  )}
                </>
              )}
              {message && <ErrorNote>{message}</ErrorNote>}
              <Button type="submit" className="w-full" size="lg" disabled={run.isPending}>
                <LogIn />{mode === 'otp' && !sent ? t('app_panel.send_code') : t('app_panel.sign_in')}
              </Button>
              {mode === 'otp' && sent && (
                <button type="button" className="w-full cursor-pointer text-xs text-muted-foreground hover:text-foreground" onClick={() => { setSent(false); setCode('') }}>
                  {t('app_panel.change_phone')}
                </button>
              )}
            </form>

            <div className="my-6 flex items-center gap-3 text-xs text-muted-foreground">
              <span className="h-px flex-1 bg-border" />{t('app_panel.or')}<span className="h-px flex-1 bg-border" />
            </div>
            <div className="space-y-2">
              {'credentials' in navigator && window.PublicKeyCredential && (
                <Button variant="outline" className="w-full" disabled={run.isPending} onClick={() => run.mutate('passkey')}>
                  <Fingerprint />{t('app_panel.with_passkey')}
                </Button>
              )}
              {(providers.data ?? []).map((p) => (
                <Button key={p.id} variant="outline" className="w-full" disabled={run.isPending} onClick={() => run.mutate(p.id)}>
                  {t('app_panel.with_provider', { name: p.label })}
                </Button>
              ))}
            </div>
          </div>
        </div>
      </main>
    </div>
  )
}

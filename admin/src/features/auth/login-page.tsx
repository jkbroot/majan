import { ArrowLeft, ArrowRight, Eye, EyeOff, Languages, ShieldCheck } from 'lucide-react'
import { type FormEvent, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Input, Label } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { ApiError } from '@/lib/api'
import { useApplyBranding, useBranding } from '@/lib/branding'
import { useAuth } from '@/providers/auth'
import { usePreferences } from '@/providers/preferences'

import { SsoButtons, takeSsoReturn } from './sso'

export function LoginPage() {
  const branding = useBranding(false)
  useApplyBranding(branding)
  const { t } = useTranslation()
  const { login, loginWithCode, verifyTwoFactor } = useAuth()
  const [challenge, setChallenge] = useState<string | null>(null)
  const [code, setCode] = useState('')
  const [useRecovery, setUseRecovery] = useState(false)
  const { locale, setLocale } = usePreferences()
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [showPassword, setShowPassword] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  // Back from an identity provider: finish signing in (or show why not).
  useEffect(() => {
    const back = takeSsoReturn()
    if (!back) return
    if (!back.code || !back.verifier) {
      setError(t(`auth.sso_error.${back.error ?? 'sign_in_failed'}`, { defaultValue: t('auth.sso_error.sign_in_failed') }))
      return
    }
    setBusy(true)
    loginWithCode(back.code, back.verifier)
      .then((r) => { if (!r.ok) setChallenge(r.challenge) })
      .catch((err) => setError(err instanceof ApiError && err.status === 403 ? err.message : t('auth.sso_error.sign_in_failed')))
      .finally(() => setBusy(false))
  }, [loginWithCode, t])

  async function submit(e: FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      if (challenge) {
        await verifyTwoFactor(challenge, useRecovery ? { recovery_code: code } : { code })
      } else {
        const r = await login(email, password)
        if (!r.ok) setChallenge(r.challenge)
      }
    } catch (err) {
      if (err instanceof ApiError && err.status === 401 && challenge) {
        // The challenge expired or ran out of attempts: start over.
        setChallenge(null)
        setCode('')
        setError(t('auth.challenge_expired'))
      } else {
        setError(err instanceof ApiError && err.status === 429 ? t('auth.throttled') : challenge ? t('auth.invalid_code') : t('auth.invalid'))
      }
    } finally {
      setBusy(false)
    }
  }

  function backToPassword() {
    setChallenge(null)
    setCode('')
    setUseRecovery(false)
    setError(null)
  }

  const Back = locale === 'ar' ? ArrowRight : ArrowLeft

  return (
    <div className="relative flex min-h-dvh flex-col overflow-hidden bg-background">
      {/* A faint brand glow behind the form; decoration only. */}
      <div aria-hidden className="pointer-events-none absolute inset-x-0 top-0 h-[28rem] bg-[radial-gradient(ellipse_at_top,color-mix(in_oklch,var(--primary)_14%,transparent),transparent_70%)]" />

      <header className="relative flex justify-end p-4 md:p-6">
        <Button variant="ghost" size="sm" onClick={() => setLocale(locale === 'ar' ? 'en' : 'ar')}>
          <Languages />
          {locale === 'ar' ? 'English' : 'العربية'}
        </Button>
      </header>

      <main className="relative flex flex-1 items-start justify-center px-4 pb-16 pt-[6vh] md:pt-[10vh]">
        <div className="w-full max-w-[22rem]">
          <div className="mb-8 flex flex-col items-center gap-3">
            <img src={branding?.logo ?? '/favicon.svg'} alt="" className="size-14 object-contain" />
            <h1 className="text-xl font-semibold tracking-tight">{branding?.name ?? t('app.name')}</h1>
          </div>

          <div className="rounded-xl border bg-card p-6 shadow-[0_1px_2px_rgb(0_0_0/0.04),0_8px_24px_-12px_rgb(0_0_0/0.12)]">
            <form onSubmit={submit} className="space-y-4">
              {challenge ? (
                <>
                  <div className="flex flex-col items-center gap-2 text-center">
                    <span className="grid size-10 place-items-center rounded-full bg-accent text-accent-foreground">
                      <ShieldCheck className="size-5" />
                    </span>
                    <h2 className="font-semibold">{t('auth.two_factor_title')}</h2>
                    <p className="text-sm text-muted-foreground">{useRecovery ? t('auth.enter_recovery') : t('auth.enter_code')}</p>
                  </div>
                  {error && <ErrorNote>{error}</ErrorNote>}
                  <Input
                    dir="ltr"
                    autoFocus
                    aria-label={useRecovery ? t('auth.enter_recovery') : t('auth.enter_code')}
                    inputMode={useRecovery ? 'text' : 'numeric'}
                    autoComplete="one-time-code"
                    className="h-12 text-center font-mono text-lg tracking-[0.4em]"
                    maxLength={useRecovery ? 11 : 6}
                    value={code}
                    onChange={(e) => setCode(useRecovery ? e.target.value : e.target.value.replace(/\D/g, ''))}
                  />
                  <Button type="submit" size="lg" className="w-full" disabled={busy || code.length < 6}>
                    {busy ? t('auth.signing_in') : t('auth.verify')}
                  </Button>
                  <div className="flex items-center justify-between gap-3 text-xs">
                    <button type="button" className="inline-flex cursor-pointer items-center gap-1 rounded text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring" onClick={backToPassword}>
                      <Back className="size-3.5" />{t('auth.back')}
                    </button>
                    <button type="button" className="cursor-pointer rounded text-primary hover:underline focus-visible:outline-2 focus-visible:outline-ring" onClick={() => { setUseRecovery(!useRecovery); setCode('') }}>
                      {useRecovery ? t('auth.use_app') : t('auth.use_recovery')}
                    </button>
                  </div>
                </>
              ) : (
                <>
                  <h2 className="sr-only">{t('auth.title')}</h2>
                  {error && <ErrorNote>{error}</ErrorNote>}
                  <div className="space-y-1.5">
                    <Label htmlFor="email">{t('auth.email')}</Label>
                    <Input id="email" type="email" dir="ltr" autoComplete="username" autoFocus required className="h-10" value={email} onChange={(e) => setEmail(e.target.value)} />
                  </div>
                  <div className="space-y-1.5">
                    <Label htmlFor="password">{t('auth.password')}</Label>
                    {/* The field is LTR, so its wrapper is too: the toggle and the padding stay on the same side. */}
                    <div className="relative" dir="ltr">
                      <Input
                        id="password"
                        type={showPassword ? 'text' : 'password'}
                        dir="ltr"
                        autoComplete="current-password"
                        required
                        className="h-10 pe-10"
                        value={password}
                        onChange={(e) => setPassword(e.target.value)}
                      />
                      <button
                        type="button"
                        aria-label={showPassword ? t('auth.hide_password') : t('auth.show_password')}
                        aria-pressed={showPassword}
                        className="absolute inset-y-0 end-0 grid w-10 cursor-pointer place-items-center rounded-e-md text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
                        onClick={() => setShowPassword(!showPassword)}
                      >
                        {showPassword ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
                      </button>
                    </div>
                  </div>
                  <Button type="submit" size="lg" className="w-full" disabled={busy}>
                    {busy ? t('auth.signing_in') : t('auth.submit')}
                  </Button>
                  <SsoButtons disabled={busy} />
                </>
              )}
            </form>
          </div>
        </div>
      </main>
    </div>
  )
}

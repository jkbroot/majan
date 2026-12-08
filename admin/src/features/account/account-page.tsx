import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Copy, ShieldCheck, ShieldOff } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card, CardBody, CardHeader } from '@/components/ui/card'
import { FormRow, Input } from '@/components/ui/input'
import { Badge, ErrorNote, PageHeader } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { IdentitiesCard } from '@/features/auth/sso'
import { McpConnectionsCard } from '@/features/mcp/connections-card'
import { useAuth } from '@/providers/auth'

interface Setup {
  secret: string
  uri: string
  qr_svg: string
}

/** The signed-in panel user's own security settings. */
export function AccountPage() {
  const { t } = useTranslation()
  const { admin } = useAuth()
  const qc = useQueryClient()
  const [setup, setSetup] = useState<Setup | null>(null)
  const [code, setCode] = useState('')
  const [recovery, setRecovery] = useState<string[] | null>(null)
  const refresh = () => qc.invalidateQueries({ queryKey: ['me'] })

  const start = useMutation({ mutationFn: () => api.post<Setup>('/admin/auth/2fa/setup'), onSuccess: (s) => { setSetup(s); setCode('') } })
  const enable = useMutation({
    mutationFn: () => api.post<{ recovery_codes: string[] }>('/admin/auth/2fa/enable', { code }),
    onSuccess: (r) => { setRecovery(r.recovery_codes); setSetup(null); setCode(''); void refresh() },
  })
  const disable = useMutation({
    mutationFn: () => api.post('/admin/auth/2fa/disable', { code }),
    // Disabling signs out every session, including this one.
    onSuccess: () => window.location.reload(),
  })
  const error = start.error ?? enable.error ?? disable.error
  if (!admin) return null

  return (
    <>
      <PageHeader title={t('account.title')} description={admin.email} />
      <Card className="max-w-2xl">
        <CardHeader
          title={<span className="flex items-center gap-2"><ShieldCheck className="size-4" />{t('account.two_factor')}</span>}
          description={t('account.two_factor_hint')}
          action={<Badge tone={admin.totp_enabled ? 'success' : 'neutral'}>{admin.totp_enabled ? t('account.enabled') : t('account.disabled')}</Badge>}
        />
        <CardBody className="space-y-4">
          {error && <ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote>}

          {recovery && (
            <div className="space-y-3 rounded-lg border border-warning/40 bg-warning/10 p-4">
              <p className="text-sm font-medium">{t('account.recovery_title')}</p>
              <p className="text-xs text-muted-foreground">{t('account.recovery_hint')}</p>
              <div dir="ltr" className="grid grid-cols-2 gap-1.5 font-mono text-sm">{recovery.map((c) => <span key={c}>{c}</span>)}</div>
              <Button variant="outline" size="sm" onClick={() => void navigator.clipboard.writeText(recovery.join('\n'))}><Copy />{t('files.copy')}</Button>
            </div>
          )}

          {!admin.totp_enabled && !setup && (
            <Button onClick={() => start.mutate()} disabled={start.isPending}><ShieldCheck />{t('account.enable')}</Button>
          )}

          {setup && (
            <div className="grid gap-5 sm:grid-cols-[200px_1fr]">
              <img alt="QR" className="size-[200px] rounded-lg border bg-white p-2" src={`data:image/svg+xml;base64,${btoa(setup.qr_svg)}`} />
              <div className="space-y-3">
                <p className="text-sm">{t('account.scan')}</p>
                <FormRow label={t('account.manual_key')}>
                  <Input dir="ltr" readOnly className="font-mono text-xs" value={setup.secret} />
                </FormRow>
                <FormRow label={t('account.code')}>
                  <Input dir="ltr" inputMode="numeric" autoComplete="one-time-code" className="font-mono tracking-[0.3em]" maxLength={6} value={code} onChange={(e) => setCode(e.target.value.replace(/\D/g, ''))} />
                </FormRow>
                <Button disabled={code.length !== 6 || enable.isPending} onClick={() => enable.mutate()}>{t('account.confirm')}</Button>
              </div>
            </div>
          )}

          {admin.totp_enabled && (
            <div className="flex flex-wrap items-end gap-3">
              <FormRow label={t('account.code_to_disable')}>
                <Input dir="ltr" inputMode="numeric" className="w-40 font-mono tracking-[0.3em]" maxLength={6} value={code} onChange={(e) => setCode(e.target.value.replace(/\D/g, ''))} />
              </FormRow>
              <Button variant="outline" disabled={code.length !== 6 || disable.isPending} onClick={() => void ask(t('account.disable_confirm'), { danger: true }).then((ok) => ok && disable.mutate())}>
                <ShieldOff />{t('account.disable')}
              </Button>
            </div>
          )}
        </CardBody>
      </Card>
      <IdentitiesCard />
      <McpConnectionsCard />
    </>
  )
}

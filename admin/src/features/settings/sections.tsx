// The tabs of the settings page. Each edits part of the flat values; the
// page saves them together.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, CloudUpload, DatabaseBackup, Lock, Mail, Plus, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { FormRow, Input, Select, Textarea } from '@/components/ui/input'
import { Badge, ErrorNote } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { useAccess } from '@/features/access/use-access'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { languageName } from '@/lib/server-info'

import { type ImagePreset, MB, type SectionProps, type TransformPolicy, type UploadRule } from './types'

/** Same rule as the server: `fr`, `pt-BR`, `zh-Hans`. */
const LOCALE_RE = /^[a-z]{2,3}(-[A-Za-z0-9]{2,8}){0,2}$/
/** Offered first when adding a language; any code can be typed. */
const COMMON = ['ar', 'en', 'fr', 'tr', 'ur', 'fa', 'id', 'ms', 'es', 'de', 'it', 'pt', 'ru', 'zh', 'hi', 'bn', 'sw', 'he', 'ja', 'ko']
// Mirrors majan_core::settings::is_rtl, for languages not saved yet.
const RTL = ['ar', 'fa', 'ur', 'he', 'ps', 'sd', 'ug', 'yi', 'dv', 'ckb', 'syr', 'arc']
const isRtl = (code: string) => {
  const [lang, script = ''] = code.split('-')
  if (['latn', 'cyrl'].includes(script.toLowerCase())) return false
  return RTL.includes(lang) || ['arab', 'hebr'].includes(script.toLowerCase())
}

function Section({ title, hint, icon, children }: { title: ReactNode; hint?: ReactNode; icon?: ReactNode; children: ReactNode }) {
  return (
    <Card className="space-y-4 p-5">
      <div>
        <h2 className="flex items-center gap-2 font-semibold">{icon}{title}</h2>
        {hint && <p className="mt-1 text-sm text-muted-foreground">{hint}</p>}
      </div>
      {children}
    </Card>
  )
}

/** A number input that keeps the draft a number. */
function NumberInput({ value, onChange, min, max, step, suffix, className }: {
  value: number
  onChange: (n: number) => void
  min?: number
  max?: number
  step?: number
  suffix?: string
  className?: string
}) {
  return (
    <div className={cn('flex items-center gap-2', className)}>
      <Input type="number" dir="ltr" className="w-32" value={Number.isFinite(value) ? value : ''} min={min} max={max} step={step ?? 1} onChange={(e) => onChange(e.target.valueAsNumber)} />
      {suffix && <span className="text-sm text-muted-foreground">{suffix}</span>}
    </div>
  )
}

function DefaultHint({ value }: { value: ReactNode }) {
  const { t } = useTranslation()
  return <>{t('settings.default_value', { value })}</>
}

const mb = (bytes: number) => Math.round((bytes / MB) * 100) / 100

// ---- general ------------------------------------------------------------------

export function GeneralSection({ draft, set, defaults }: SectionProps) {
  const { t, i18n } = useTranslation()
  const ui = i18n.resolvedLanguage ?? 'ar'
  const [code, setCode] = useState('')
  const newCode = code.trim()
  const codeError = newCode && (!LOCALE_RE.test(newCode) ? t('settings.bad_code') : draft.locales.includes(newCode) ? t('settings.listed') : null)
  const add = (c: string) => {
    if (!LOCALE_RE.test(c) || draft.locales.includes(c)) return
    set({ locales: [...draft.locales, c] })
    setCode('')
  }
  const move = (i: number, by: number) => {
    const next = [...draft.locales]
    ;[next[i], next[i + by]] = [next[i + by], next[i]]
    set({ locales: next })
  }
  return (
    <>
      <Section title={t('settings.general')}>
        <FormRow label={t('settings.project_name')} hint={t('settings.from_file', { value: defaults.project_name })}>
          <Input dir="auto" maxLength={100} value={draft.project_name} onChange={(e) => set({ project_name: e.target.value })} />
        </FormRow>
      </Section>

      <Section title={t('settings.languages')} hint={t('settings.languages_hint')}>
        <ol className="divide-y rounded-lg border">
          {draft.locales.map((l, i) => {
            const isDefault = draft.default_locale === l
            return (
              <li key={l} className="flex items-center gap-3 px-3 py-2">
                <span className="w-16 font-mono text-xs uppercase text-muted-foreground" dir="ltr">{l}</span>
                <span className="flex min-w-0 flex-1 items-baseline gap-2 truncate text-sm">
                  <span>{languageName(l, ui)}</span>
                  {languageName(l, l) !== languageName(l, ui) && <bdi className="text-muted-foreground" lang={l}>{languageName(l, l)}</bdi>}
                </span>
                <Badge>{isRtl(l) ? t('settings.rtl') : t('settings.ltr')}</Badge>
                <label className={cn('flex cursor-pointer items-center gap-1.5 text-xs', isDefault ? 'font-medium text-primary' : 'text-muted-foreground')}>
                  <input type="radio" name="default-locale" checked={isDefault} onChange={() => set({ default_locale: l })} className="accent-primary" />
                  {t('settings.default')}
                </label>
                <div className="flex">
                  <Button variant="ghost" size="icon" aria-label={t('settings.move_up')} disabled={i === 0} onClick={() => move(i, -1)}><ArrowUp /></Button>
                  <Button variant="ghost" size="icon" aria-label={t('settings.move_down')} disabled={i === draft.locales.length - 1} onClick={() => move(i, 1)}><ArrowDown /></Button>
                  <Button variant="ghost" size="icon" aria-label={t('settings.remove_language', { name: languageName(l, ui) })} disabled={isDefault || draft.locales.length === 1} title={isDefault ? t('settings.default_stays') : undefined} onClick={() => set({ locales: draft.locales.filter((x) => x !== l) })}><Trash2 /></Button>
                </div>
              </li>
            )
          })}
        </ol>
        <form className="flex flex-wrap items-start gap-2" onSubmit={(e) => { e.preventDefault(); add(newCode) }}>
          <div className="w-56">
            <Input dir="ltr" list="language-codes" placeholder={t('settings.code_placeholder')} value={code} onChange={(e) => setCode(e.target.value)} aria-label={t('settings.add_language')} />
            <datalist id="language-codes">
              {COMMON.filter((c) => !draft.locales.includes(c)).map((c) => <option key={c} value={c}>{languageName(c, ui)}</option>)}
            </datalist>
          </div>
          <Button type="submit" variant="outline" disabled={!newCode || !!codeError}><Plus />{t('settings.add_language')}</Button>
          <span className="w-full text-xs text-muted-foreground">
            {codeError || (newCode && LOCALE_RE.test(newCode) ? languageName(newCode, ui) : t('settings.code_hint'))}
          </span>
        </form>
        <p className="text-xs text-muted-foreground">{t('settings.order_hint')}</p>
      </Section>
    </>
  )
}

// ---- security -----------------------------------------------------------------

export function SecuritySection({ data, draft, set, defaults }: SectionProps) {
  const { t } = useTranslation()
  const l = data.limits
  return (
    <>
      <Section title={t('settings.sessions')} hint={t('settings.sessions_hint')}>
        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('settings.admin_session')} hint={<DefaultHint value={defaults.admin_session_minutes} />}>
            <NumberInput value={draft.admin_session_minutes} min={l.admin_session_minutes[0]} max={l.admin_session_minutes[1]} suffix={t('settings.minutes')} onChange={(n) => set({ admin_session_minutes: n })} />
          </FormRow>
          <FormRow label={t('settings.app_session')} hint={<DefaultHint value={defaults.app_session_minutes} />}>
            <NumberInput value={draft.app_session_minutes} min={l.app_session_minutes[0]} max={l.app_session_minutes[1]} suffix={t('settings.minutes')} onChange={(n) => set({ app_session_minutes: n })} />
          </FormRow>
        </div>
      </Section>
      <Section title={t('settings.passwords')} hint={t('settings.passwords_hint')}>
        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('settings.admin_password_min')} hint={t('settings.at_least', { n: l.admin_password_min[0] })}>
            <NumberInput value={draft.admin_password_min} min={l.admin_password_min[0]} max={l.admin_password_min[1]} suffix={t('settings.characters')} onChange={(n) => set({ admin_password_min: n })} />
          </FormRow>
          <FormRow label={t('settings.app_password_min')} hint={t('settings.at_least', { n: l.app_password_min[0] })}>
            <NumberInput value={draft.app_password_min} min={l.app_password_min[0]} max={l.app_password_min[1]} suffix={t('settings.characters')} onChange={(n) => set({ app_password_min: n })} />
          </FormRow>
        </div>
      </Section>
      <Section title={t('settings.phone_sign_in')}>
        <Switch checked={draft.otp_signup} onChange={(v) => set({ otp_signup: v })} label={t('settings.otp_signup')} hint={t('settings.otp_signup_hint')} />
        <FormRow label={t('settings.country_code')} hint={t('settings.country_code_hint')}>
          <div className="flex w-fit items-center gap-1" dir="ltr">
            <span className="text-muted-foreground">+</span>
            <Input className="w-24" inputMode="numeric" maxLength={4} value={draft.default_country_code} onChange={(e) => set({ default_country_code: e.target.value.replace(/\D/g, '') })} />
          </div>
        </FormRow>
      </Section>
      <EmailSignInSection draft={draft} set={set} />
      <Section title={t('settings.mcp_title')} hint={t('settings.mcp_hint')}>
        <Switch checked={draft.mcp_oauth} onChange={(v) => set({ mcp_oauth: v })} label={t('settings.mcp_oauth')} hint={t('settings.mcp_oauth_hint')} />
      </Section>
      <Section title={t('settings.share_title')}>
        <Switch checked={draft.share_links} onChange={(v) => set({ share_links: v })} label={t('settings.share_links')} hint={t('settings.share_links_hint')} />
      </Section>
      <Section title={t('settings.oidc_title')}>
        <Switch checked={draft.oidc_provider} onChange={(v) => set({ oidc_provider: v })} label={t('settings.oidc_provider')} hint={t('settings.oidc_provider_hint')} />
      </Section>
    </>
  )
}

/** One entry per line; the raw text is kept so typing a new line works. */
function LinesInput({ value, onChange, placeholder }: { value: string[]; onChange: (v: string[]) => void; placeholder?: string }) {
  const [text, setText] = useState(value.join('\n'))
  return (
    <Textarea
      dir="ltr"
      rows={3}
      className="font-mono text-xs"
      placeholder={placeholder}
      value={text}
      onChange={(e) => {
        setText(e.target.value)
        onChange(e.target.value.split('\n').map((l) => l.trim()).filter(Boolean))
      }}
    />
  )
}

function EmailSignInSection({ draft, set }: Pick<SectionProps, 'draft' | 'set'>) {
  const { t } = useTranslation()
  const access = useAccess()
  const roles = (access.data?.roles.app ?? []).map((r) => r.name).filter((n) => n !== 'public')
  if (!roles.includes(draft.email_signup_role)) roles.unshift(draft.email_signup_role)
  return (
    <Section title={t('settings.email_sign_in')} hint={t('settings.email_sign_in_hint')}>
      <Switch checked={draft.email_signup} onChange={(v) => set({ email_signup: v })} label={t('settings.email_signup')} hint={t('settings.email_signup_hint')} />
      <Switch checked={draft.email_code_login} onChange={(v) => set({ email_code_login: v })} label={t('settings.email_code_login')} hint={t('settings.email_code_login_hint')} />
      <div className="grid gap-4 sm:grid-cols-2">
        <FormRow label={t('settings.signup_role')} hint={t('settings.signup_role_hint')}>
          <Select value={draft.email_signup_role} onChange={(e) => set({ email_signup_role: e.target.value })}>
            {roles.map((r) => <option key={r} value={r}>{r}</option>)}
          </Select>
        </FormRow>
        <FormRow label={t('settings.signup_domains')} hint={t('settings.signup_domains_hint')}>
          <LinesInput value={draft.email_signup_domains} placeholder="example.com" onChange={(v) => set({ email_signup_domains: v.map((d) => d.toLowerCase().replace(/^@/, '')) })} />
        </FormRow>
      </div>
      <FormRow label={t('settings.redirect_urls')} hint={t('settings.redirect_urls_hint')}>
        <LinesInput value={draft.auth_redirect_urls} placeholder="https://app.example.com/auth" onChange={(v) => set({ auth_redirect_urls: v })} />
      </FormRow>
    </Section>
  )
}

// ---- files --------------------------------------------------------------------

export function FilesSection({ data, draft, set, defaults }: SectionProps) {
  const { t } = useTranslation()
  const disks = data.fixed.disks
  const limit = mb(data.limits.upload_bytes[1])
  const rules = draft.upload_rules
  const setRule = (i: number, patch: Partial<UploadRule>) => set({ upload_rules: rules.map((r, j) => (j === i ? { ...r, ...patch } : r)) })
  const presets = draft.image_presets
  const setPreset = (i: number, patch: Partial<ImagePreset>) => set({ image_presets: presets.map((p, j) => (j === i ? { ...p, ...patch } : p)) })
  const num = (v: string) => (v === '' ? null : Number(v))

  return (
    <>
      <Section title={t('settings.uploads')}>
        <div className="grid gap-4 sm:grid-cols-3">
          <FormRow label={t('settings.default_disk')} hint={<DefaultHint value={defaults.default_disk} />}>
            <Select value={draft.default_disk} onChange={(e) => set({ default_disk: e.target.value })}>
              {disks.map((d) => <option key={d.name} value={d.name}>{d.name} · {d.driver} · {t(`settings.visibility.${d.visibility}`)}</option>)}
            </Select>
          </FormRow>
          <FormRow label={t('settings.max_upload')} hint={t('settings.max_upload_hint', { n: limit })}>
            <NumberInput value={mb(draft.max_upload_bytes)} min={0.01} max={limit} step={0.5} suffix="MB" onChange={(n) => set({ max_upload_bytes: Math.round(n * MB) })} />
          </FormRow>
          <FormRow label={t('settings.signed_links')} hint={t('settings.signed_links_hint')}>
            <NumberInput value={draft.signed_url_seconds} min={data.limits.signed_url_seconds[0]} max={data.limits.signed_url_seconds[1]} suffix={t('settings.seconds')} onChange={(n) => set({ signed_url_seconds: n })} />
          </FormRow>
        </div>
      </Section>

      <Section title={t('settings.folder_rules')} hint={t('settings.folder_rules_hint')}>
        {rules.length > 0 && (
          <div className="overflow-x-auto rounded-lg border">
            <table className="w-full text-sm">
              <thead className="bg-muted/50 text-xs text-muted-foreground">
                <tr>
                  <th className="px-3 py-2 text-start font-medium">{t('settings.folder')}</th>
                  <th className="px-3 py-2 text-start font-medium">{t('settings.disk')}</th>
                  <th className="px-3 py-2 text-start font-medium">{t('settings.max_size')}</th>
                  <th className="px-3 py-2 text-start font-medium">{t('settings.allowed_types')}</th>
                  <th />
                </tr>
              </thead>
              <tbody className="divide-y">
                {rules.map((r, i) => (
                  <tr key={i}>
                    <td className="px-2 py-1.5"><Input dir="ltr" className="min-w-28" placeholder="avatars" value={r.folder} onChange={(e) => setRule(i, { folder: e.target.value.toLowerCase() })} /></td>
                    <td className="px-2 py-1.5">
                      <Select className="min-w-24" value={r.disk} onChange={(e) => setRule(i, { disk: e.target.value, visibility: null })}>
                        {disks.map((d) => <option key={d.name} value={d.name}>{d.name}</option>)}
                      </Select>
                    </td>
                    <td className="px-2 py-1.5">
                      <Input type="number" dir="ltr" className="w-24" min={0.01} max={mb(draft.max_upload_bytes)} step={0.5} placeholder={String(mb(draft.max_upload_bytes))} value={r.max_bytes ? mb(r.max_bytes) : ''} onChange={(e) => setRule(i, { max_bytes: e.target.value === '' ? null : Math.round(Number(e.target.value) * MB) })} />
                    </td>
                    <td className="px-2 py-1.5">
                      <Input dir="ltr" className="min-w-40" placeholder="image/*, application/pdf" value={(r.allowed_types ?? []).join(', ')} onChange={(e) => setRule(i, { allowed_types: e.target.value.split(',').map((s) => s.trim()).filter(Boolean) })} />
                    </td>
                    <td className="px-1"><Button variant="ghost" size="icon" aria-label={t('settings.remove')} onClick={() => set({ upload_rules: rules.filter((_, j) => j !== i) })}><Trash2 /></Button></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        <Button variant="outline" onClick={() => set({ upload_rules: [...rules, { folder: '', disk: draft.default_disk, allowed_types: [] }] })}><Plus />{t('settings.add_rule')}</Button>
      </Section>

      <Section title={t('settings.image_transforms')} hint={t('settings.image_transforms_hint')}>
        <div className="grid gap-2 sm:grid-cols-3">
          {(['all', 'presets', 'none'] as TransformPolicy[]).map((p) => (
            <label key={p} className={cn('cursor-pointer rounded-lg border p-3 text-sm', draft.image_transforms === p ? 'border-primary bg-primary/5' : 'hover:bg-muted/50')}>
              <span className="flex items-center gap-2 font-medium">
                <input type="radio" name="image-transforms" className="accent-primary" checked={draft.image_transforms === p} onChange={() => set({ image_transforms: p })} />
                {t(`settings.transforms.${p}`)}
              </span>
              <span className="mt-1 block text-xs text-muted-foreground">{t(`settings.transforms.${p}_hint`)}</span>
            </label>
          ))}
        </div>
        <div className="space-y-2">
          <div className="text-sm font-medium">{t('settings.presets')}</div>
          {presets.length > 0 && (
            <div className="overflow-x-auto rounded-lg border">
              <table className="w-full text-sm">
                <thead className="bg-muted/50 text-xs text-muted-foreground">
                  <tr>
                    {['key', 'width', 'height', 'fit', 'format', 'quality'].map((h) => <th key={h} className="px-3 py-2 text-start font-medium">{t(`settings.preset.${h}`)}</th>)}
                    <th />
                  </tr>
                </thead>
                <tbody className="divide-y">
                  {presets.map((p, i) => (
                    <tr key={i}>
                      <td className="px-2 py-1.5"><Input dir="ltr" className="min-w-24" placeholder="thumb" value={p.key} onChange={(e) => setPreset(i, { key: e.target.value.toLowerCase() })} /></td>
                      <td className="px-2 py-1.5"><Input type="number" dir="ltr" className="w-20" min={1} max={4000} value={p.width ?? ''} onChange={(e) => setPreset(i, { width: num(e.target.value) })} /></td>
                      <td className="px-2 py-1.5"><Input type="number" dir="ltr" className="w-20" min={1} max={4000} value={p.height ?? ''} onChange={(e) => setPreset(i, { height: num(e.target.value) })} /></td>
                      <td className="px-2 py-1.5">
                        <Select className="min-w-28" value={p.fit ?? ''} onChange={(e) => setPreset(i, { fit: (e.target.value || null) as ImagePreset['fit'] })}>
                          <option value="">contain</option><option value="cover">cover</option>
                        </Select>
                      </td>
                      <td className="px-2 py-1.5">
                        <Select className="min-w-24" value={p.format ?? ''} onChange={(e) => setPreset(i, { format: (e.target.value || null) as ImagePreset['format'] })}>
                          <option value="">{t('settings.preset.same')}</option><option value="webp">webp</option><option value="jpeg">jpeg</option><option value="png">png</option>
                        </Select>
                      </td>
                      <td className="px-2 py-1.5"><Input type="number" dir="ltr" className="w-20" min={1} max={100} placeholder="80" value={p.quality ?? ''} onChange={(e) => setPreset(i, { quality: num(e.target.value) })} /></td>
                      <td className="px-1"><Button variant="ghost" size="icon" aria-label={t('settings.remove')} onClick={() => set({ image_presets: presets.filter((_, j) => j !== i) })}><Trash2 /></Button></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <Button variant="outline" onClick={() => set({ image_presets: [...presets, { key: '', width: 400, fit: null, format: 'webp' }] })}><Plus />{t('settings.add_preset')}</Button>
          <p className="text-xs text-muted-foreground">{t('settings.presets_hint')} <code dir="ltr" className="font-mono">/api/v1/assets/ID?key=thumb</code></p>
        </div>
      </Section>
    </>
  )
}

// ---- backups ------------------------------------------------------------------

interface BackupList {
  data: { name: string; bytes: number; local: boolean; offsite: boolean }[]
  dir: string
  offsite: { disk: string | null; error: string | null }
}

type Offsite = { status: 'off' } | { status: 'stored'; disk: string } | { status: 'failed'; disk: string; error: string }

export function BackupsSection({ data, draft, set }: SectionProps) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const list = useQuery({ queryKey: ['backups'], queryFn: () => api.get<BackupList>('/admin/backups') })
  const now = useMutation({
    mutationFn: () => api.post<{ data: { name: string; offsite: Offsite } }>('/admin/backups', {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['backups'] }),
  })
  const daily = draft.backup_at !== 'off'
  const size = (b: number) => new Intl.NumberFormat(i18n.resolvedLanguage, { style: 'unit', unit: b > MB ? 'megabyte' : 'kilobyte', unitDisplay: 'short', maximumFractionDigits: 1 }).format(b > MB ? b / MB : b / 1024)
  // majan-20261206-030000.dump → a date in the panel's language.
  const when = (name: string) => {
    const m = name.match(/(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})/)
    if (!m) return name
    const d = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6]))
    return new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium', timeStyle: 'short' }).format(d)
  }

  return (
    <>
      <Section title={t('settings.schedule')} hint={t('settings.schedule_hint')}>
        <Switch checked={daily} onChange={(v) => set({ backup_at: v ? '03:00' : 'off' })} label={t('settings.daily_backup')} />
        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('settings.backup_time')} hint={t('settings.utc')}>
            <Input type="time" dir="ltr" className="w-32" disabled={!daily} value={daily ? draft.backup_at : ''} onChange={(e) => e.target.value && set({ backup_at: e.target.value })} />
          </FormRow>
          <FormRow label={t('settings.backup_keep')}>
            <NumberInput value={draft.backup_keep} min={data.limits.backup_keep[0]} max={data.limits.backup_keep[1]} suffix={t('settings.copies')} onChange={(n) => set({ backup_keep: n })} />
          </FormRow>
        </div>
      </Section>
      <Section title={t('settings.retention')} hint={t('settings.retention_hint', { min: data.limits.retention_days[0], max: data.limits.retention_days[1] })}>
        <div className="grid gap-4 sm:grid-cols-3">
          {(['activity_days', 'revision_days', 'flow_run_days'] as const).map((k) => (
            <FormRow key={k} label={t(`settings.${k}`)}>
              <NumberInput value={draft[k]} min={0} max={data.limits.retention_days[1]} suffix={t('settings.days')} onChange={(n) => set({ [k]: n })} />
            </FormRow>
          ))}
        </div>
      </Section>
      <Section title={t('settings.offsite')} icon={<CloudUpload className="size-4 text-muted-foreground" />} hint={t('settings.offsite_hint')}>
        <FormRow label={t('settings.offsite_disk')} hint={t('settings.offsite_disk_hint')}>
          <Select value={draft.backup_disk} onChange={(e) => set({ backup_disk: e.target.value })} className="max-w-xs">
            <option value="off">{t('settings.offsite_off')}</option>
            {data.fixed.disks.filter((d) => d.visibility === 'private').map((d) => (
              <option key={d.name} value={d.name}>{d.name} ({d.driver})</option>
            ))}
          </Select>
        </FormRow>
        {draft.backup_disk !== 'off' && data.fixed.disks.find((d) => d.name === draft.backup_disk)?.driver === 'local' && (
          <p className="text-xs text-warning">{t('settings.offsite_local')}</p>
        )}
        {list.data?.offsite.error && <ErrorNote>{t('settings.offsite_unreachable', { disk: list.data.offsite.disk })}</ErrorNote>}
      </Section>
      <Section
        title={t('settings.backups')}
        icon={<DatabaseBackup className="size-4 text-muted-foreground" />}
        hint={<>{t('settings.backups_hint')} <code dir="ltr" className="font-mono text-xs">{list.data?.dir ?? data.fixed.backup_dir}</code></>}
      >
        <div className="flex items-center gap-2">
          <Button variant="outline" disabled={now.isPending} onClick={() => now.mutate()}>{now.isPending ? t('settings.backing_up') : t('settings.backup_now')}</Button>
          {now.isSuccess && now.data.data.offsite.status !== 'failed' && (
            <span className="text-sm text-success">{now.data.data.offsite.status === 'stored' ? t('settings.backup_done_offsite', { disk: now.data.data.offsite.disk }) : t('settings.backup_done')}</span>
          )}
        </div>
        {now.isSuccess && now.data.data.offsite.status === 'failed' && (
          <ErrorNote>{t('settings.offsite_failed', { disk: now.data.data.offsite.disk, error: now.data.data.offsite.error })}</ErrorNote>
        )}
        {now.error && <ErrorNote>{now.error instanceof ApiError ? now.error.message : String(now.error)}</ErrorNote>}
        {list.data && (list.data.data.length === 0
          ? <p className="text-sm text-muted-foreground">{t('settings.no_backups')}</p>
          : (
            <ul className="divide-y rounded-lg border text-sm">
              {list.data.data.map((b) => (
                <li key={b.name} className="flex items-center gap-3 px-3 py-2">
                  <span className="flex-1">{when(b.name)}</span>
                  <span className="flex gap-1">
                    {b.local && <span className="rounded bg-muted px-1.5 py-0.5 text-[11px] text-muted-foreground">{t('settings.here')}</span>}
                    {b.offsite && <span className="rounded bg-primary/10 px-1.5 py-0.5 text-[11px] text-primary">{t('settings.offsite_badge')}</span>}
                  </span>
                  <span className="font-mono text-xs text-muted-foreground" dir="ltr">{b.name}</span>
                  <span className="w-24 whitespace-nowrap text-end tabular-nums text-muted-foreground">{size(b.bytes)}</span>
                </li>
              ))}
            </ul>
          ))}
        <p className="text-xs text-muted-foreground">{t('settings.restore_hint')} <code dir="ltr" className="font-mono">majan backup:restore NAME --force [--disk DISK]</code></p>
      </Section>
    </>
  )
}

// ---- mail ---------------------------------------------------------------------

export function MailSection({ data, draft, set, defaults, dirty }: SectionProps) {
  const { t } = useTranslation()
  const test = useMutation({ mutationFn: () => api.post<{ data: { to: string[] } }>('/admin/settings/mail-test', {}) })
  return (
    <Section title={t('settings.mail')} icon={<Mail className="size-4 text-muted-foreground" />} hint={t('settings.mail_hint')}>
      <div className="grid gap-4 sm:grid-cols-2">
        <FormRow label={t('settings.from_address')} hint={defaults.mail_from_address ? <DefaultHint value={defaults.mail_from_address} /> : t('settings.from_mailer')}>
          <Input type="email" dir="ltr" placeholder={defaults.mail_from_address || 'no-reply@example.com'} value={draft.mail_from_address} onChange={(e) => set({ mail_from_address: e.target.value })} />
        </FormRow>
        <FormRow label={t('settings.from_name')} hint={defaults.mail_from_name ? <DefaultHint value={defaults.mail_from_name} /> : undefined}>
          <Input dir="auto" maxLength={100} placeholder={defaults.mail_from_name || draft.project_name} value={draft.mail_from_name} onChange={(e) => set({ mail_from_name: e.target.value })} />
        </FormRow>
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
        <dt className="text-muted-foreground">{t('settings.mailer')}</dt><dd dir="ltr" className="text-start font-mono text-xs">{data.fixed.mailer}</dd>
      </dl>
      <div className="flex flex-wrap items-center gap-2 border-t pt-4">
        <Button variant="outline" disabled={test.isPending || dirty} onClick={() => test.mutate()}>{t('settings.send_test')}</Button>
        <span className="text-xs text-muted-foreground">{dirty ? t('settings.save_first') : t('settings.send_test_hint')}</span>
        {test.isSuccess && <span className="text-sm text-success">{t('settings.test_sent', { to: test.data.data.to.join(', ') })}</span>}
      </div>
      {test.error && <ErrorNote>{test.error instanceof ApiError ? test.error.message : String(test.error)}</ErrorNote>}
    </Section>
  )
}

// ---- system (read only) -------------------------------------------------------

export function SystemSection({ data }: SectionProps) {
  const { t } = useTranslation()
  const f = data.fixed
  const row = (label: string, value: ReactNode) => (
    <>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0 text-start">{value}</dd>
    </>
  )
  const mono = (v: ReactNode) => <span dir="ltr" className="font-mono text-xs">{v}</span>
  return (
    <Section title={t('settings.fixed')} icon={<Lock className="size-4 text-muted-foreground" />} hint={t('settings.fixed_hint')}>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-3 text-sm">
        {row(t('settings.tenancy'), mono(`${f.tenancy} (${f.tenant_resolution})`))}
        {row(t('settings.features'), <span className="flex flex-wrap gap-1">{f.features.map((x) => <Badge key={x}>{x}</Badge>)}</span>)}
        {row(t('settings.disks'), (
          <span className="flex flex-wrap gap-1">
            {f.disks.map((d) => <Badge key={d.name} tone={d.visibility === 'public' ? 'primary' : 'neutral'}>{d.name} · {d.driver} · {t(`settings.visibility.${d.visibility}`)}</Badge>)}
          </span>
        ))}
        {row(t('settings.mailer'), mono(f.mailer))}
        {row(t('settings.sms_provider'), mono(f.sms_provider))}
        {row(t('settings.cors'), f.cors_origins.length ? <span className="flex flex-wrap gap-1">{f.cors_origins.map((o) => <Badge key={o}>{mono(o)}</Badge>)}</span> : <span className="text-muted-foreground">—</span>)}
        {row(t('settings.api_rate'), f.api_rate_per_minute ? t('settings.per_minute', { n: f.api_rate_per_minute }) : t('settings.framework_default'))}
        {row(t('settings.trusted_proxies'), f.trusted_proxies ? t('settings.configured') : t('settings.not_configured'))}
        {row(t('settings.backup_dir'), mono(f.backup_dir))}
      </dl>
      <p className="text-xs text-muted-foreground">{t('settings.secrets_hint')}</p>
    </Section>
  )
}

// System settings changed from the panel. Values equal to the install's
// defaults (majan.toml and the environment) are not stored, so they keep
// following them; the rest is stored and applied without a restart.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Tabs } from '@/components/ui/tabs'
import { api, ApiError } from '@/lib/api'
import { SERVER_INFO_KEY } from '@/lib/server-info'
import { useIsSuperAdmin } from '@/providers/auth'

import { UiTextsSection } from './ui-texts'
import { BackupsSection, FilesSection, GeneralSection, MailSection, SecuritySection, SystemSection } from './sections'
import { flatten, type SettingsData, type Values } from './types'

const TABS = ['general', 'security', 'files', 'backups', 'mail', 'texts', 'system'] as const
type Tab = (typeof TABS)[number]

export function SettingsPage() {
  const { t } = useTranslation()
  const superAdmin = useIsSuperAdmin()
  const q = useQuery({
    queryKey: ['settings'],
    queryFn: () => api.get<{ data: SettingsData }>('/admin/settings').then((r) => r.data),
    enabled: superAdmin,
  })
  if (!superAdmin) return <><PageHeader title={t('settings.title')} /><ErrorNote>{t('settings.platform_only')}</ErrorNote></>
  return (
    <>
      <PageHeader title={t('settings.title')} description={t('settings.description')} />
      {q.error && <ErrorNote>{q.error instanceof ApiError ? q.error.message : String(q.error)}</ErrorNote>}
      {q.isLoading && <Skeleton className="h-64" />}
      {q.data && <SettingsForm data={q.data} />}
    </>
  )
}

/** Keys whose value differs from the install's default; the rest is left out. */
function changes(v: Values, defaults: Values): Partial<Values> {
  const out: Record<string, unknown> = {}
  for (const key of Object.keys(v) as (keyof Values)[]) {
    let value: unknown = v[key]
    if (typeof value === 'string') value = value.trim()
    // An empty sender follows the environment.
    if ((key === 'mail_from_address' || key === 'mail_from_name') && value === '') continue
    if (JSON.stringify(value) !== JSON.stringify(defaults[key])) out[key] = value
  }
  return out as Partial<Values>
}

function SettingsForm({ data }: { data: SettingsData }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [params, setParams] = useSearchParams()
  const tab: Tab = (TABS as readonly string[]).includes(params.get('tab') ?? '') ? (params.get('tab') as Tab) : 'general'
  const current = flatten(data.effective)
  const defaults = flatten(data.defaults)
  const [draft, setDraft] = useState<Values>(current)
  const set = (patch: Partial<Values>) => setDraft((d) => ({ ...d, ...patch }))

  const save = useMutation({
    mutationFn: () => api.put<{ data: SettingsData }>('/admin/settings', changes(draft, defaults)),
    onSuccess: async (r) => {
      qc.setQueryData(['settings'], r.data)
      setDraft(flatten(r.data.effective))
      await Promise.all([qc.invalidateQueries({ queryKey: SERVER_INFO_KEY }), qc.invalidateQueries({ queryKey: ['items'] })])
    },
  })
  const dirty = JSON.stringify(draft) !== JSON.stringify(current)
  const props = { data, draft, set, defaults, dirty }

  return (
    <div className="max-w-4xl">
      <Tabs
        value={tab}
        onChange={(v) => setParams((p) => { p.set('tab', v); return p }, { replace: true })}
        items={TABS.map((v) => ({ value: v, label: t(`settings.tabs.${v}`) }))}
      />
      <div className="space-y-6">
        {tab === 'general' && <GeneralSection {...props} />}
        {tab === 'security' && <SecuritySection {...props} />}
        {tab === 'files' && <FilesSection {...props} />}
        {tab === 'backups' && <BackupsSection {...props} />}
        {tab === 'mail' && <MailSection {...props} />}
        {tab === 'texts' && <UiTextsSection />}
        {tab === 'system' && <SystemSection {...props} />}
      </div>
      {tab !== 'system' && tab !== 'texts' && (
        <div className="sticky bottom-0 mt-6 flex items-center gap-2 border-t bg-background/95 py-3 backdrop-blur">
          <Button disabled={!dirty || save.isPending || !draft.project_name.trim()} onClick={() => save.mutate()}>{save.isPending ? t('settings.saving') : t('settings.save')}</Button>
          {dirty && <Button variant="ghost" onClick={() => setDraft(current)}>{t('settings.discard')}</Button>}
          {dirty && <span className="text-xs text-muted-foreground">{t('settings.unsaved')}</span>}
          {save.isSuccess && !dirty && <span className="text-sm text-success">{t('settings.saved')}</span>}
          {save.error && <span className="min-w-0 flex-1 truncate text-sm text-danger" title={save.error.message}>{save.error instanceof ApiError ? save.error.message : String(save.error)}</span>}
        </div>
      )}
    </div>
  )
}

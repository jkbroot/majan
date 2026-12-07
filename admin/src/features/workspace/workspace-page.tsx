import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { Building, Check, History } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { EmptyState, PageHeader, Skeleton } from '@/components/ui/misc'
import { Tabs } from '@/components/ui/tabs'
import { BrandingFields, type BrandingTarget, useBrandingForm } from '@/features/tenants/branding-dialog'
import { api } from '@/lib/api'
import { collectionLabel, useCollections } from '@/lib/schema'

type Tab = 'branding' | 'activity'

/** A tenant admin's own tenant: its identity and what happened in it. */
export function WorkspacePage() {
  const { t } = useTranslation()
  const [tab, setTab] = useState<Tab>('branding')
  return (
    <>
      <PageHeader title={t('nav.workspace')} />
      <Tabs<Tab>
        value={tab}
        onChange={setTab}
        items={[
          { value: 'branding', label: t('workspace.branding') },
          { value: 'activity', label: t('workspace.activity') },
        ]}
      />
      {tab === 'branding' ? <BrandingTab /> : <ActivityTab />}
    </>
  )
}

function BrandingTab() {
  const { t } = useTranslation()
  const current = useQuery({
    queryKey: ['branding', 'editable'],
    queryFn: () => api.get<{ editable: BrandingTarget | null }>('/admin/branding').then((r) => r.editable),
  })
  if (current.isLoading) return <Skeleton className="h-64" />
  if (!current.data) return <EmptyState icon={Building} title={t('workspace.no_tenant')} />
  return <BrandingCard target={current.data} />
}

function BrandingCard({ target }: { target: BrandingTarget }) {
  const { t } = useTranslation()
  const form = useBrandingForm(target, false)
  return (
    <Card className="max-w-2xl p-6">
      <BrandingFields form={form} />
      <div className="mt-6 flex items-center justify-end gap-3">
        {form.save.isSuccess && <span className="flex items-center gap-1 text-sm text-muted-foreground"><Check className="size-4" />{t('workspace.saved')}</span>}
        <Button disabled={!form.valid || form.save.isPending} onClick={() => form.save.mutate()}>{t('common.save')}</Button>
      </div>
    </Card>
  )
}

interface Entry {
  id: number
  actor_kind: 'admin' | 'user' | 'platform' | 'system'
  actor_name: string | null
  action: string
  collection: string
  item: number | null
  created_at: string | null
}

const SYSTEM_TARGETS = ['users', 'majan_admins', 'majan_files', 'majan_tenants', 'majan_flows']
const KNOWN_ACTIONS = ['create', 'update', 'delete', 'branding', 'domain', 'revert', 'export', 'forget', 'version_create', 'version_save', 'version_promote', 'version_delete', 'comment_update', 'comment_delete', 'flow_save', 'flow_delete', 'flow_run']

function ActivityTab() {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const collections = useCollections()
  const log = useInfiniteQuery({
    queryKey: ['activity'],
    initialPageParam: null as number | null,
    queryFn: ({ pageParam }) =>
      api.get<{ data: Entry[] }>('/admin/activity', { limit: 50, ...(pageParam ? { before: pageParam } : {}) }).then((r) => r.data),
    getNextPageParam: (last) => (last.length === 50 ? last[last.length - 1].id : null),
  })
  const fmt = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' })
  const rows = log.data?.pages.flat() ?? []
  const target = (name: string) => {
    if (SYSTEM_TARGETS.includes(name)) return t(`workspace.targets.${name}`)
    const c = collections.data?.find((x) => x.name === name)
    return c ? collectionLabel(c, locale) : name
  }
  const who = (e: Entry) =>
    e.actor_kind === 'platform' ? t('workspace.actor_platform') : e.actor_kind === 'system' ? t('workspace.actor_system') : (e.actor_name ?? t('workspace.actor_removed'))

  if (log.isLoading) return <Skeleton className="h-64" />
  if (log.isError)
    return (
      <EmptyState
        icon={History}
        title={t('common.error')}
        action={<Button variant="outline" onClick={() => log.refetch()}>{t('common.retry')}</Button>}
      />
    )
  if (!rows.length) return <EmptyState icon={History} title={t('workspace.no_activity')} />
  return (
    <>
      <Card className="overflow-x-auto">
        <table className="w-full text-sm">
          <thead className="bg-muted/50 text-muted-foreground">
            <tr>
              <th className="px-4 py-2.5 text-start font-medium">{t('workspace.when')}</th>
              <th className="px-4 py-2.5 text-start font-medium">{t('workspace.who')}</th>
              <th className="px-4 py-2.5 text-start font-medium">{t('workspace.what')}</th>
              <th className="px-4 py-2.5 text-start font-medium">{t('workspace.where')}</th>
            </tr>
          </thead>
          <tbody className="divide-y">
            {rows.map((e) => (
              <tr key={e.id}>
                <td className="whitespace-nowrap px-4 py-2.5 text-xs text-muted-foreground">{e.created_at ? fmt.format(new Date(e.created_at)) : ''}</td>
                <td className="px-4 py-2.5">{who(e)}</td>
                <td className="px-4 py-2.5">{KNOWN_ACTIONS.includes(e.action) ? t(`workspace.actions.${e.action}`) : e.action}</td>
                <td className="px-4 py-2.5">{target(e.collection)}{e.item != null && e.collection !== 'majan_tenants' && <span className="ms-1 text-xs text-muted-foreground">#{e.item}</span>}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </Card>
      {log.hasNextPage && (
        <div className="mt-4 flex justify-center">
          <Button variant="outline" disabled={log.isFetchingNextPage} onClick={() => log.fetchNextPage()}>{t('workspace.more')}</Button>
        </div>
      )}
    </>
  )
}

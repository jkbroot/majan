// The app panel builder: the list of panels and the editor of one.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ExternalLink, LayoutPanelLeft, Plus, Save, Wand2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useNavigate, useParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input, Textarea } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Tabs } from '@/components/ui/tabs'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { useCollections } from '@/lib/schema'
import { useIsSuperAdmin } from '@/providers/auth'

import { emptyPanel, type NavGroup, type PanelDef, pick } from '../types'
import { Grip, Group, IconInput, LabelsInput, move, RemoveButton, RolesInput, TargetInput, useDragList } from './controls'
import { DashboardsEditor } from './dashboards-editor'
import { autoNavigation, freshKey } from './defaults'
import { ResourcesEditor } from './resources-editor'

interface Summary { key: string; title?: Record<string, string>; roles?: string[]; resources: number; dashboards: number; version: number }

const message = (e: unknown) => (e instanceof ApiError ? e.message : e instanceof Error ? e.message : String(e))

export function PanelsPage() {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const superAdmin = useIsSuperAdmin()
  const navigate = useNavigate()
  const qc = useQueryClient()
  const [creating, setCreating] = useState(false)
  const [key, setKey] = useState('')
  const [title, setTitle] = useState<Record<string, string> | undefined>()
  const list = useQuery({
    queryKey: ['admin-panels'],
    queryFn: () => api.get<{ data: Summary[] }>('/admin/panels').then((r) => r.data),
    enabled: superAdmin,
  })
  const create = useMutation({
    mutationFn: () => api.put(`/admin/panels/${key}`, { panel: { ...emptyPanel(), title }, version: null }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['admin-panels'] })
      navigate(`/panels/${key}`)
    },
  })
  const remove = useMutation({
    mutationFn: (k: string) => api.delete(`/admin/panels/${k}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['admin-panels'] }),
  })

  if (!superAdmin) return <EmptyState icon={LayoutPanelLeft} title={t('panels.platform_only')} />
  const open = () => {
    setKey(freshKey('app', (list.data ?? []).map((p) => p.key)))
    setTitle({ ar: 'لوحة التطبيق', en: 'App panel' })
    create.reset()
    setCreating(true)
  }
  return (
    <div>
      <PageHeader title={t('panels.title')} description={t('panels.description')} actions={<Button onClick={open}><Plus />{t('panels.new')}</Button>} />
      {list.error && <ErrorNote>{message(list.error)}</ErrorNote>}
      {list.isLoading ? <Skeleton className="h-40" /> : !list.data?.length ? (
        <EmptyState icon={LayoutPanelLeft} title={t('panels.empty')} hint={t('panels.empty_hint')} action={<Button onClick={open}><Plus />{t('panels.new')}</Button>} />
      ) : (
        <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
          {list.data.map((p) => (
            <Card key={p.key} className="flex flex-col gap-3 p-5">
              <div className="flex items-start justify-between gap-2">
                <Link to={`/panels/${p.key}`} className="min-w-0">
                  <div className="truncate font-semibold hover:underline">{pick(p.title, locale, p.key)}</div>
                  <div className="text-flow font-mono text-xs text-muted-foreground" dir="ltr">/app/{p.key}</div>
                </Link>
                <RemoveButton label={t('panels.delete')} onClick={() => void ask(t('panels.delete_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate(p.key))} />
              </div>
              <div className="flex flex-wrap gap-1.5 text-xs">
                <Badge>{t('panels.resources_count', { count: p.resources })}</Badge>
                <Badge>{t('panels.dashboards_count', { count: p.dashboards })}</Badge>
                {p.roles?.length ? p.roles.map((r) => <Badge key={r} tone="primary">{r}</Badge>) : <Badge tone="success">{t('panels.everyone')}</Badge>}
              </div>
              <div className="mt-auto flex gap-2">
                <Button variant="outline" size="sm" onClick={() => navigate(`/panels/${p.key}`)}>{t('panels.edit')}</Button>
                <Button variant="ghost" size="sm" onClick={() => window.open(`/app/${p.key}`, '_blank', 'noopener')}><ExternalLink />{t('panels.open')}</Button>
              </div>
            </Card>
          ))}
        </div>
      )}
      <Dialog open={creating} onClose={() => setCreating(false)} title={t('panels.new')}
        footer={<><Button variant="ghost" onClick={() => setCreating(false)}>{t('panels.cancel')}</Button><Button disabled={!key || create.isPending} onClick={() => create.mutate()}>{t('panels.create')}</Button></>}>
        <div className="space-y-4">
          <FormRow label={t('panels.key')} hint={t('panels.key_hint')}>
            <Input dir="ltr" className="font-mono" value={key} onChange={(e) => setKey(e.target.value.toLowerCase())} />
          </FormRow>
          <FormRow label={t('panels.panel_title')}><LabelsInput value={title} onChange={setTitle} /></FormRow>
          {create.error && <ErrorNote>{message(create.error)}</ErrorNote>}
        </div>
      </Dialog>
    </div>
  )
}

type Tab = 'general' | 'navigation' | 'resources' | 'dashboards' | 'json'

export function PanelEditorPage() {
  const { key = '' } = useParams()
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const superAdmin = useIsSuperAdmin()
  const qc = useQueryClient()
  const collections = useCollections()
  const [tab, setTab] = useState<Tab>('general')
  const [def, setDef] = useState<PanelDef | null>(null)
  const [version, setVersion] = useState<number | null>(null)
  const [dirty, setDirty] = useState(false)
  const stored = useQuery({
    queryKey: ['admin-panel', key],
    queryFn: () => api.get<{ data: { key: string; version: number; panel: PanelDef } }>(`/admin/panels/${key}`).then((r) => r.data),
    enabled: superAdmin,
  })
  useEffect(() => {
    if (stored.data && !dirty) {
      setDef({ ...emptyPanel(), ...stored.data.panel })
      setVersion(stored.data.version)
    }
  }, [stored.data, dirty])
  useEffect(() => {
    if (!dirty) return
    const warn = (e: BeforeUnloadEvent) => e.preventDefault()
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [dirty])

  const save = useMutation({
    mutationFn: (panel: PanelDef) => api.put<{ data: { version: number; panel: PanelDef } }>(`/admin/panels/${key}`, { panel, version }).then((r) => r.data),
    onSuccess: async (r) => {
      setVersion(r.version)
      setDef({ ...emptyPanel(), ...r.panel })
      setDirty(false)
      await qc.invalidateQueries({ queryKey: ['admin-panels'] })
      qc.setQueryData(['admin-panel', key], { key, version: r.version, panel: r.panel })
    },
  })

  if (!superAdmin) return <EmptyState icon={LayoutPanelLeft} title={t('panels.platform_only')} />
  if (stored.error) return <ErrorNote>{message(stored.error)}</ErrorNote>
  if (!def || !collections.data) return <Skeleton className="h-96" />
  const update = (next: PanelDef) => {
    setDef(next)
    setDirty(true)
  }
  const conflict = save.error instanceof ApiError && save.error.status === 409

  return (
    <div>
      <PageHeader
        title={<span className="flex items-center gap-2"><span className="size-3 rounded-full" style={{ background: def.color ?? 'var(--primary)' }} />{pick(def.title, locale, key)}</span>}
        description={<span className="font-mono" dir="ltr">/app/{key}</span>}
        actions={
          <>
            <Button variant="ghost" onClick={() => window.open(`/app/${key}`, '_blank', 'noopener')}><ExternalLink />{t('panels.open')}</Button>
            <Button disabled={!dirty || save.isPending} onClick={() => save.mutate(def)}><Save />{save.isPending ? t('panels.saving') : t('panels.save')}</Button>
          </>
        }
      />
      {save.error && (
        <div className="mb-4">
          <ErrorNote>
            {conflict ? t('panels.conflict') : message(save.error)}
            {conflict && <button type="button" className="ms-2 cursor-pointer underline" onClick={() => { setDirty(false); save.reset(); stored.refetch() }}>{t('panels.reload')}</button>}
          </ErrorNote>
        </div>
      )}
      <Tabs<Tab> value={tab} onChange={setTab} items={[
        { value: 'general', label: t('panels.tab_general') },
        { value: 'navigation', label: t('panels.tab_navigation') },
        { value: 'resources', label: `${t('panels.tab_resources')} (${def.resources.length})` },
        { value: 'dashboards', label: `${t('panels.tab_dashboards')} (${def.dashboards.length})` },
        { value: 'json', label: 'JSON' },
      ]} />
      {tab === 'general' && <GeneralEditor def={def} onChange={update} />}
      {tab === 'navigation' && <NavigationEditor def={def} onChange={update} />}
      {tab === 'resources' && <ResourcesEditor def={def} all={collections.data} onChange={update} />}
      {tab === 'dashboards' && <DashboardsEditor def={def} all={collections.data} onChange={update} />}
      {tab === 'json' && <JsonEditor def={def} onChange={update} />}
    </div>
  )
}

function GeneralEditor({ def, onChange }: { def: PanelDef; onChange: (d: PanelDef) => void }) {
  const { t } = useTranslation()
  return (
    <Card className="max-w-3xl space-y-8 p-6">
      <Group title={t('panels.panel_title')}><LabelsInput value={def.title} onChange={(title) => onChange({ ...def, title })} /></Group>
      <Group title={t('panels.who_enters')} hint={t('panels.who_enters_hint')}>
        <RolesInput value={def.roles} onChange={(roles) => onChange({ ...def, roles })} />
      </Group>
      <Group title={t('panels.color')} hint={t('panels.color_hint')}>
        <div className="flex items-center gap-3">
          <input type="color" aria-label={t('panels.color')} className="h-9 w-14 cursor-pointer rounded border bg-transparent" value={def.color ?? '#059669'} onChange={(e) => onChange({ ...def, color: e.target.value })} />
          {def.color && <Button variant="ghost" size="sm" onClick={() => onChange({ ...def, color: undefined })}>{t('panels.default_color')}</Button>}
        </div>
      </Group>
      <Group title={t('panels.home')} hint={t('panels.home_hint')}>
        <TargetInput def={def} value={def.home} allowNone onChange={(home) => onChange({ ...def, home })} />
      </Group>
    </Card>
  )
}

function NavigationEditor({ def, onChange }: { def: PanelDef; onChange: (d: PanelDef) => void }) {
  const { t } = useTranslation()
  const groups = def.navigation
  const set = (navigation: NavGroup[]) => onChange({ ...def, navigation })
  const setGroup = (i: number, g: NavGroup) => set(groups.map((x, j) => (j === i ? g : x)))
  const drag = useDragList((from, to) => set(move(groups, from, to)), 'nav-group')
  const fallback = !groups.length
  return (
    <div className="max-w-4xl space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">{fallback ? t('panels.nav_auto_hint') : t('panels.nav_hint')}</p>
        <div className="flex gap-2">
          <Button variant="outline" onClick={() => set(autoNavigation(def))}><Wand2 />{t('panels.nav_generate')}</Button>
          <Button variant="outline" onClick={() => set([...groups, { label: { ar: 'مجموعة', en: 'Group' }, items: [] }])}><Plus />{t('panels.add_group')}</Button>
        </div>
      </div>
      {groups.map((g, gi) => (
        <Card key={gi} {...drag.props(gi)} className={cn('space-y-3 p-4', drag.over === gi && 'ring-2 ring-primary')}>
          <div className="flex items-start gap-2">
            <Grip />
            <div className="grid flex-1 gap-2 sm:grid-cols-[1fr_12rem]">
              <LabelsInput value={g.label} placeholder={t('panels.group_label')} onChange={(label) => setGroup(gi, { ...g, label })} />
              <IconInput value={g.icon} onChange={(icon) => setGroup(gi, { ...g, icon })} />
            </div>
            <RemoveButton label={t('panels.delete')} onClick={() => set(groups.filter((_, j) => j !== gi))} />
          </div>
          <NavItems def={def} group={g} gi={gi} onChange={(g2) => setGroup(gi, g2)} />
        </Card>
      ))}
    </div>
  )
}

function NavItems({ def, group, gi, onChange }: { def: PanelDef; group: NavGroup; gi: number; onChange: (g: NavGroup) => void }) {
  const { t } = useTranslation()
  const items = group.items
  const drag = useDragList((from, to) => onChange({ ...group, items: move(items, from, to) }), `nav-item-${gi}`)
  const setItem = (i: number, item: NavGroup['items'][number]) => onChange({ ...group, items: items.map((x, j) => (j === i ? item : x)) })
  return (
    <div className="space-y-2 ps-6">
      {items.map((it, i) => (
        <div key={i} {...drag.props(i)} onDragStart={(e) => { e.stopPropagation(); drag.props(i).onDragStart(e) }}
          className={cn('flex flex-wrap items-center gap-2 rounded-lg border bg-background p-2', drag.over === i && 'ring-2 ring-primary')}>
          <Grip />
          <div className="min-w-64 flex-1"><TargetInput def={def} value={it.target} onChange={(target) => target && setItem(i, { ...it, target })} /></div>
          <details className="w-full sm:w-auto">
            <summary className="cursor-pointer text-xs text-muted-foreground">{t('panels.more')}</summary>
            <div className="mt-2 w-full space-y-2 sm:w-96">
              <LabelsInput value={it.label} placeholder={t('panels.custom_label')} onChange={(label) => setItem(i, { ...it, label })} />
              <IconInput value={it.icon} onChange={(icon) => setItem(i, { ...it, icon })} />
              <RolesInput value={it.roles} onChange={(roles) => setItem(i, { ...it, roles })} />
            </div>
          </details>
          <RemoveButton label={t('panels.delete')} onClick={() => onChange({ ...group, items: items.filter((_, j) => j !== i) })} />
        </div>
      ))}
      <Button variant="ghost" size="sm"
        onClick={() => onChange({ ...group, items: [...items, { target: def.resources[0] ? { type: 'resource', key: def.resources[0].key } : def.dashboards[0] ? { type: 'dashboard', key: def.dashboards[0].key } : { type: 'url', url: 'https://' } }] })}>
        <Plus />{t('panels.add_item')}
      </Button>
    </div>
  )
}

function JsonEditor({ def, onChange }: { def: PanelDef; onChange: (d: PanelDef) => void }) {
  const { t } = useTranslation()
  const [text, setText] = useState(() => JSON.stringify(def, null, 2))
  const [error, setError] = useState<string | null>(null)
  return (
    <div className="space-y-3">
      <p className="text-sm text-muted-foreground">{t('panels.json_hint')}</p>
      <Textarea dir="ltr" rows={28} className="font-mono text-xs" value={text} onChange={(e) => setText(e.target.value)} />
      {error && <ErrorNote>{error}</ErrorNote>}
      <Button variant="outline" onClick={() => {
        try {
          const v = JSON.parse(text) as PanelDef
          if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error(t('panels.bad_json'))
          onChange({ ...emptyPanel(), ...v })
          setError(null)
        } catch (e) {
          setError(e instanceof Error ? e.message : String(e))
        }
      }}>{t('panels.apply_json')}</Button>
    </div>
  )
}

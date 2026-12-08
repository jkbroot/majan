import { useMutation } from '@tanstack/react-query'
import { Check, Minus, Plus, Radio, Settings2, ShieldCheck, Trash2, X } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Dialog } from '@/components/ui/dialog'
import { Checkbox, FormRow, Input, Select, Textarea } from '@/components/ui/input'
import { Badge, ErrorNote } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { Switch } from '@/components/ui/switch'
import { Tabs } from '@/components/ui/tabs'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { collectionLabel, columnFields, fieldLabel, FILES, IDENT_RE, useCollections } from '@/lib/schema'
import type { Collection } from '@/lib/types'

import { type AccessData, type Action, ACTIONS, type ChannelGrant, type Policy, type Rule, useRefreshAccess } from './use-access'

type Tab = 'general' | 'permissions' | 'channels' | 'guards'

const blank = (): Policy => ({
  id: '', name: '', admin_access: false, panel_access: false, ip_allowlist: [], enforce_2fa: false, active_hours: null, rules: [], channels: [], roles: [],
})

/** "all" = every field and row; "custom" = narrowed by fields, filter or presets. */
function cellState(rule: Rule | undefined): 'none' | 'all' | 'custom' {
  if (!rule) return 'none'
  const allFields = !rule.fields || rule.fields.includes('*')
  const hasPresets = rule.presets && Object.keys(rule.presets).length > 0
  return allFields && !rule.filter && !hasPresets ? 'all' : 'custom'
}

export function PolicySheet({ policy, data, onClose }: { policy: Policy | 'new' | null; data: AccessData; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const refresh = useRefreshAccess()
  const { data: collections = [] } = useCollections()
  const isNew = policy === 'new'
  const [draft, setDraft] = useState<Policy>(blank())
  const [tab, setTab] = useState<Tab>('general')
  const [editing, setEditing] = useState<{ collection: string; action: Action } | null>(null)

  useEffect(() => {
    if (policy === 'new') setDraft(blank())
    else if (policy) setDraft(structuredClone(policy))
    setTab('general')
  }, [policy])

  const save = useMutation({
    mutationFn: (p: Policy) => api.put(`/admin/access/policies/${p.id}`, p),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/access/policies/${draft.id}`),
    onSuccess: async () => {
      await refresh()
      onClose()
    },
  })

  const targets = useMemo(
    () => [...collections, { name: FILES, labels: { ar: 'الملفات', en: 'Files' }, fields: [] } as Collection],
    [collections],
  )
  const ruleFor = (collection: string, action: Action) => draft.rules.find((r) => r.collection === collection && r.action === action)
  const setRule = (collection: string, action: Action, rule: Rule | null) =>
    setDraft((d) => ({
      ...d,
      rules: [...d.rules.filter((r) => !(r.collection === collection && r.action === action)), ...(rule ? [rule] : [])],
    }))
  const toggleCell = (collection: string, action: Action) =>
    setRule(collection, action, ruleFor(collection, action) ? null : { collection, action, fields: null, filter: null, presets: {} })
  const toggleRow = (collection: string) => {
    const full = ACTIONS.every((a) => ruleFor(collection, a))
    setDraft((d) => ({
      ...d,
      rules: [
        ...d.rules.filter((r) => r.collection !== collection),
        ...(full ? [] : ACTIONS.map((action) => ({ collection, action, fields: null, filter: null, presets: {} }))),
      ],
    }))
  }
  const hasRole = (scope: 'panel' | 'app', name: string) => draft.roles.some((r) => r.scope === scope && r.name === name)
  const toggleRole = (scope: 'panel' | 'app', name: string) =>
    setDraft((d) => ({ ...d, roles: hasRole(scope, name) ? d.roles.filter((r) => !(r.scope === scope && r.name === name)) : [...d.roles, { scope, name }] }))

  const error = save.error ?? remove.error
  const valid = IDENT_RE.test(draft.id) && draft.name.trim().length > 0
    && (draft.channels ?? []).every((g) => PATTERN_RE.test(g.pattern) && (g.read || g.publish))

  return (
    <Sheet
      open={!!policy}
      onClose={onClose}
      title={<span className="flex items-center gap-2"><ShieldCheck className="size-5 text-primary" />{isNew ? t('access.new_policy') : draft.name}</span>}
      description={!isNew ? <span dir="ltr" className="font-mono">{draft.id}</span> : undefined}
      footer={
        <>
          {!isNew && draft.id !== 'administrator' && (
            <Button variant="ghost" className="me-auto text-danger hover:bg-danger/10" onClick={() => void ask(t('access.delete_policy_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
              <Trash2 />{t('access.delete')}
            </Button>
          )}
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!valid || save.isPending} onClick={() => save.mutate(draft)}>{t('model.save')}</Button>
        </>
      }
    >
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      <Tabs<Tab>
        value={tab}
        onChange={setTab}
        items={[
          { value: 'general', label: t('access.tab_general') },
          { value: 'permissions', label: t('access.tab_permissions') },
          { value: 'channels', label: t('access.tab_channels') },
          { value: 'guards', label: t('access.tab_guards') },
        ]}
      />

      {tab === 'general' && (
        <div className="space-y-5">
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('access.policy_name')}>
              <Input dir="auto" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
            </FormRow>
            <FormRow label={t('access.policy_key')} hint={isNew ? t('field.key_hint') : undefined}>
              <Input dir="ltr" className="font-mono" disabled={!isNew} value={draft.id} onChange={(e) => setDraft({ ...draft, id: e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '_') })} />
            </FormRow>
          </div>
          <div className="space-y-4 rounded-lg border p-4">
            <Switch checked={draft.admin_access} onChange={(v) => setDraft({ ...draft, admin_access: v })} label={t('access.admin_access')} hint={t('access.admin_access_hint')} />
            <Switch checked={draft.panel_access} onChange={(v) => setDraft({ ...draft, panel_access: v })} label={t('access.panel_access')} hint={t('access.panel_access_hint')} />
          </div>
          <FormRow label={t('access.attached_roles')} hint={t('access.attached_roles_hint')}>
            <div className="grid gap-4 rounded-lg border p-4 sm:grid-cols-2">
              {(['panel', 'app'] as const).map((scope) => (
                <div key={scope}>
                  <p className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t(`access.scope_${scope}`)}</p>
                  <div className="space-y-1.5">
                    {data.roles[scope].map((r) => (
                      <Checkbox key={r.name} label={r.name} checked={hasRole(scope, r.name)} onChange={() => toggleRole(scope, r.name)} />
                    ))}
                  </div>
                </div>
              ))}
            </div>
          </FormRow>
        </div>
      )}

      {tab === 'permissions' && (
        draft.admin_access ? (
          <p className="rounded-lg border border-success/30 bg-success/10 p-4 text-sm">{t('access.admin_access_covers')}</p>
        ) : (
          <div className="overflow-hidden rounded-lg border">
            <table className="w-full text-sm">
              <thead className="bg-muted/50 text-xs text-muted-foreground">
                <tr>
                  <th className="px-3 py-2 text-start font-medium">{t('nav.collections')}</th>
                  {ACTIONS.map((a) => <th key={a} className="w-16 px-1 py-2 text-center font-medium">{t(`access.action_${a}`)}</th>)}
                </tr>
              </thead>
              <tbody className="divide-y">
                {targets.map((c) => (
                  <tr key={c.name} className="hover:bg-muted/30">
                    <td className="px-3 py-2">
                      <button type="button" onClick={() => toggleRow(c.name)} className="cursor-pointer text-start">
                        <span className="block font-medium">{collectionLabel(c, locale)}</span>
                        <span dir="ltr" className="text-flow block font-mono text-[11px] text-muted-foreground">{c.name}</span>
                      </button>
                    </td>
                    {ACTIONS.map((a) => {
                      const state = cellState(ruleFor(c.name, a))
                      return (
                        <td key={a} className="px-1 py-2 text-center">
                          <div className="inline-flex items-center gap-0.5">
                            <button
                              type="button"
                              title={t(`access.state_${state}`)}
                              onClick={() => toggleCell(c.name, a)}
                              className={cn(
                                'grid size-7 cursor-pointer place-items-center rounded-md border transition-colors',
                                state === 'all' && 'border-success/40 bg-success/15 text-success',
                                state === 'custom' && 'border-warning/50 bg-warning/20 text-foreground',
                                state === 'none' && 'text-muted-foreground/50 hover:bg-muted',
                              )}
                            >
                              {state === 'all' ? <Check className="size-4" /> : state === 'custom' ? <Minus className="size-4" /> : <X className="size-3.5" />}
                            </button>
                            {state !== 'none' && c.name !== FILES && (
                              <button type="button" aria-label={t('access.customize')} onClick={() => setEditing({ collection: c.name, action: a })} className="cursor-pointer rounded p-0.5 text-muted-foreground hover:text-foreground">
                                <Settings2 className="size-3.5" />
                              </button>
                            )}
                          </div>
                        </td>
                      )
                    })}
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="flex flex-wrap gap-3 border-t bg-muted/30 px-3 py-2 text-[11px] text-muted-foreground">
              <span className="inline-flex items-center gap-1"><Check className="size-3 text-success" />{t('access.state_all')}</span>
              <span className="inline-flex items-center gap-1"><Minus className="size-3" />{t('access.state_custom')}</span>
              <span className="inline-flex items-center gap-1"><X className="size-3" />{t('access.state_none')}</span>
            </div>
          </div>
        )
      )}

      {tab === 'channels' && (
        draft.admin_access ? (
          <p className="rounded-lg border border-success/30 bg-success/10 p-4 text-sm">{t('access.channels_admin_access')}</p>
        ) : (
          <ChannelGrants grants={draft.channels ?? []} onChange={(channels) => setDraft({ ...draft, channels })} />
        )
      )}

      {tab === 'guards' && (
        <div className="space-y-5">
          <p className="text-sm text-muted-foreground">{t('access.guards_hint')}</p>
          <FormRow label={t('access.ip_allowlist')} hint={t('access.ip_allowlist_hint')}>
            <Textarea dir="ltr" rows={4} className="font-mono text-[13px]" value={draft.ip_allowlist.join('\n')}
              onChange={(e) => setDraft({ ...draft, ip_allowlist: e.target.value.split('\n').map((s) => s.trim()).filter(Boolean) })} />
          </FormRow>
          <Switch checked={draft.enforce_2fa} onChange={(v) => setDraft({ ...draft, enforce_2fa: v })} label={t('access.enforce_2fa')} hint={t('access.enforce_2fa_hint')} />
          <FormRow label={t('access.active_hours')} hint={t('access.active_hours_hint')}>
            <div className="flex items-center gap-2">
              <Switch checked={!!draft.active_hours} onChange={(v) => setDraft({ ...draft, active_hours: v ? [8, 17] : null })} />
              {draft.active_hours && (
                <>
                  <Select className="w-24" value={draft.active_hours[0]} onChange={(e) => setDraft({ ...draft, active_hours: [Number(e.target.value), draft.active_hours![1]] })}>
                    {Array.from({ length: 24 }, (_, h) => <option key={h} value={h}>{String(h).padStart(2, '0')}:00</option>)}
                  </Select>
                  <span className="text-muted-foreground">→</span>
                  <Select className="w-24" value={draft.active_hours[1]} onChange={(e) => setDraft({ ...draft, active_hours: [draft.active_hours![0], Number(e.target.value)] })}>
                    {Array.from({ length: 24 }, (_, h) => h + 1).map((h) => <option key={h} value={h}>{String(h % 24).padStart(2, '0')}:00</option>)}
                  </Select>
                  <Badge>UTC</Badge>
                </>
              )}
            </div>
          </FormRow>
        </div>
      )}

      {editing && (
        <RuleDialog
          collection={collections.find((c) => c.name === editing.collection)!}
          rule={ruleFor(editing.collection, editing.action)!}
          locale={locale}
          onClose={() => setEditing(null)}
          onSave={(r) => {
            setRule(editing.collection, editing.action, r)
            setEditing(null)
          }}
        />
      )}
    </Sheet>
  )
}

/** Fine-grained rule: readable/writable fields, row filter and presets. */
const PATTERN_RE = /^(?:[A-Za-z0-9_-]{1,64}|\{user\})(?:\.(?:[A-Za-z0-9_-]{1,64}|\{user\}))*(?:\.\*)?$|^\*$/

/** WebSocket channel grants: deny by default, one row per pattern. */
function ChannelGrants({ grants, onChange }: { grants: ChannelGrant[]; onChange: (g: ChannelGrant[]) => void }) {
  const { t } = useTranslation()
  const update = (i: number, patch: Partial<ChannelGrant>) => onChange(grants.map((g, j) => (j === i ? { ...g, ...patch } : g)))
  return (
    <div className="space-y-4">
      <p className="text-sm text-muted-foreground">{t('access.channels_hint')}</p>
      {grants.length === 0 ? (
        <div className="flex flex-col items-center gap-2 rounded-lg border border-dashed p-6 text-center text-sm text-muted-foreground">
          <Radio className="size-5" />
          {t('access.channels_empty')}
        </div>
      ) : (
        <div className="divide-y rounded-lg border">
          {grants.map((g, i) => {
            const bad = !PATTERN_RE.test(g.pattern) || (!g.read && !g.publish)
            return (
              <div key={i} className="flex flex-wrap items-center gap-3 p-3">
                <Input
                  dir="ltr"
                  aria-label={t('access.channel_pattern')}
                  placeholder="room.*"
                  className={cn('min-w-48 flex-1 font-mono text-[13px]', bad && g.pattern && 'border-danger')}
                  value={g.pattern}
                  onChange={(e) => update(i, { pattern: e.target.value.trim() })}
                />
                <Checkbox label={t('access.channel_read')} checked={g.read} onChange={() => update(i, { read: !g.read })} />
                <Checkbox label={t('access.channel_publish')} checked={g.publish} onChange={() => update(i, { publish: !g.publish })} />
                <Button variant="ghost" size="icon" aria-label={t('access.delete')} onClick={() => onChange(grants.filter((_, j) => j !== i))}>
                  <Trash2 />
                </Button>
              </div>
            )
          })}
        </div>
      )}
      <Button variant="outline" onClick={() => onChange([...grants, { pattern: '', read: true, publish: false }])}>
        <Plus />{t('access.channel_add')}
      </Button>
      <ul className="space-y-1 rounded-lg bg-muted/40 p-3 text-xs text-muted-foreground">
        <li><bdi dir="ltr" className="font-mono">room.*</bdi>: {t('access.channel_example_wild')}</li>
        <li><bdi dir="ltr" className="font-mono">inbox.{'{user}'}</bdi>: {t('access.channel_example_user')}</li>
        <li><bdi dir="ltr" className="font-mono">lobby</bdi>: {t('access.channel_example_exact')}</li>
      </ul>
    </div>
  )
}

function RuleDialog({ collection, rule, locale, onClose, onSave }: {
  collection: Collection
  rule: Rule
  locale: string
  onClose: () => void
  onSave: (r: Rule) => void
}) {
  const { t } = useTranslation()
  const all = ['id', 'created_at', 'updated_at', ...collection.fields.map((f) => f.name)]
  const [fields, setFields] = useState<string[] | null>(rule.fields && !rule.fields.includes('*') ? rule.fields : null)
  const [filter, setFilter] = useState(rule.filter ? JSON.stringify(rule.filter, null, 2) : '')
  const [presets, setPresets] = useState(rule.presets && Object.keys(rule.presets).length ? JSON.stringify(rule.presets, null, 2) : '')
  const [error, setError] = useState<string | null>(null)
  const owners = columnFields(collection).filter((f) => f.relation?.kind === 'm2o' || f.type === 'big_integer')

  const submit = () => {
    try {
      onSave({
        ...rule,
        fields,
        filter: filter.trim() ? JSON.parse(filter) : null,
        presets: presets.trim() ? JSON.parse(presets) : {},
      })
    } catch {
      setError(t('content.invalid_json'))
    }
  }

  return (
    <Dialog
      open
      onClose={onClose}
      title={`${collectionLabel(collection, locale)} · ${t(`access.action_${rule.action}`)}`}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button onClick={submit}>{t('model.save')}</Button>
        </>
      }
    >
      <div className="space-y-5">
        {error && <ErrorNote>{error}</ErrorNote>}
        <FormRow label={t('access.rule_fields')}>
          <div className="space-y-2 rounded-lg border p-3">
            <Switch checked={fields === null} onChange={(v) => setFields(v ? null : [...all])} label={t('access.all_fields')} />
            {fields !== null && (
              <div className="grid grid-cols-2 gap-1.5 border-t pt-2 sm:grid-cols-3">
                {all.map((name) => {
                  const f = collection.fields.find((x) => x.name === name)
                  return (
                    <Checkbox key={name} label={f ? fieldLabel(f, locale) : name} checked={fields.includes(name)}
                      onChange={() => setFields(fields.includes(name) ? fields.filter((x) => x !== name) : [...fields, name])} />
                  )
                })}
              </div>
            )}
          </div>
        </FormRow>
        {rule.action !== 'create' && (
          <FormRow label={t('access.rule_filter')} hint={t('access.rule_filter_hint')}>
            {owners.length > 0 && (
              <div className="mb-2 flex flex-wrap gap-1.5">
                {owners.map((f) => (
                  <button key={f.name} type="button" className="cursor-pointer rounded-md border px-2 py-0.5 text-xs hover:bg-muted"
                    onClick={() => setFilter(JSON.stringify({ [f.name]: { _eq: '$CURRENT_USER' } }, null, 2))}>
                    {t('access.own_items', { field: f.name })}
                  </button>
                ))}
              </div>
            )}
            <Textarea dir="ltr" rows={5} className="font-mono text-[13px]" placeholder='{"status": {"_eq": "published"}}' value={filter} onChange={(e) => setFilter(e.target.value)} />
          </FormRow>
        )}
        {rule.action !== 'read' && rule.action !== 'delete' && (
          <FormRow label={t('access.rule_presets')} hint={t('access.rule_presets_hint')}>
            <Textarea dir="ltr" rows={3} className="font-mono text-[13px]" placeholder='{"owner": "$CURRENT_USER"}' value={presets} onChange={(e) => setPresets(e.target.value)} />
          </FormRow>
        )}
      </div>
    </Dialog>
  )
}

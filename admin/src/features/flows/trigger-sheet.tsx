import { Copy } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { Sheet } from '@/components/ui/sheet'
import { Switch } from '@/components/ui/switch'
import { collectionLabel, useCollections } from '@/lib/schema'

import type { Flow, Trigger } from './types'

const ACTIONS = ['create', 'update', 'delete'] as const

export function TriggerSheet({ open, flow, secret, hook, policies, onChange, onClose, docked }: {
  open: boolean
  flow: Flow
  secret: string | null
  hook?: string
  policies: { id: string; name: string }[]
  onChange: (f: Flow) => void
  onClose: () => void
  docked?: boolean
}) {
  const { t, i18n } = useTranslation()
  const { data: collections = [] } = useCollections()
  const tr = flow.trigger
  const setTrigger = (trigger: Trigger) => onChange({ ...flow, trigger })
  const hookUrl = `${location.origin}/api/v1${hook ?? `/flows/hooks/${flow.id}`}`

  const pickType = (type: Trigger['type']) => {
    const fresh: Record<Trigger['type'], Trigger> = {
      event: { type: 'event', collections: [], actions: ['create'], blocking: false },
      schedule: { type: 'schedule', cron: '0 * * * *', timezone: 'UTC' },
      webhook: { type: 'webhook', require_signature: true },
      manual: { type: 'manual', collections: [] },
      flow: { type: 'flow' },
    }
    setTrigger(fresh[type])
  }

  return (
    <Sheet open={open} docked={docked} onClose={onClose} title={t('flows.trigger')} footer={<Button onClick={onClose}>{t('common.close')}</Button>}>
      <div className="space-y-5">
        <FormRow label={t('flows.trigger_type')}>
          <Select value={tr.type} onChange={(e) => pickType(e.target.value as Trigger['type'])}>
            {(['event', 'schedule', 'webhook', 'manual', 'flow'] as const).map((k) => <option key={k} value={k}>{t(`flows.triggers.${k}`)}</option>)}
          </Select>
        </FormRow>
        <p className="text-sm text-muted-foreground">{t(`flows.trigger_hints.${tr.type}`)}</p>

        {tr.type === 'event' && (
          <>
            <FormRow label={t('nav.collections')}>
              <div className="grid grid-cols-2 gap-1.5 rounded-lg border p-3">
                {collections.map((c) => (
                  <Checkbox key={c.name} label={collectionLabel(c, i18n.resolvedLanguage ?? 'ar')} checked={tr.collections.includes(c.name)}
                    onChange={(e) => setTrigger({ ...tr, collections: e.target.checked ? [...tr.collections, c.name] : tr.collections.filter((x) => x !== c.name) })} />
                ))}
              </div>
            </FormRow>
            <FormRow label={t('flows.events')}>
              <div className="flex gap-4">
                {ACTIONS.map((a) => (
                  <Checkbox key={a} label={t(`access.action_${a}`)} checked={tr.actions.includes(a)}
                    onChange={(e) => setTrigger({ ...tr, actions: e.target.checked ? [...tr.actions, a] : tr.actions.filter((x) => x !== a) })} />
                ))}
              </div>
            </FormRow>
            <Switch checked={!!tr.blocking} onChange={(v) => setTrigger({ ...tr, blocking: v })} label={t('flows.blocking')} hint={t('flows.blocking_hint')} />
          </>
        )}
        {tr.type === 'schedule' && (
          <FormRow label="Cron (UTC)" hint={t('flows.cron_hint')}>
            <Input dir="ltr" className="font-mono" value={tr.cron} onChange={(e) => setTrigger({ ...tr, cron: e.target.value })} />
          </FormRow>
        )}
        {tr.type === 'webhook' && (
          <>
            <FormRow label="URL">
              <div className="flex gap-2">
                <Input dir="ltr" readOnly className="font-mono text-xs" value={hookUrl} />
                <Button variant="outline" size="icon" aria-label="copy" onClick={() => void navigator.clipboard.writeText(hookUrl)}><Copy /></Button>
              </div>
            </FormRow>
            <Switch checked={!!tr.require_signature} onChange={(v) => setTrigger({ ...tr, require_signature: v })} label={t('flows.signature')} hint={t('flows.signature_hint')} />
            {tr.require_signature && secret && (
              <FormRow label={t('flows.secret')}><Input dir="ltr" readOnly className="font-mono text-xs" value={secret} /></FormRow>
            )}
          </>
        )}

        {tr.type !== 'webhook' && secret && Object.values(flow.nodes).some((n) => n.op === 'request' && n.sign) && (
          <FormRow label={t('flows.signing_secret')} hint={t('flows.signing_secret_hint')}>
            <div className="flex gap-2">
              <Input dir="ltr" readOnly className="font-mono text-xs" value={secret} />
              <Button variant="outline" size="icon" aria-label="copy" onClick={() => void navigator.clipboard.writeText(secret)}><Copy /></Button>
            </div>
          </FormRow>
        )}

        <div className="space-y-3 rounded-lg border p-4">
          <p className="text-sm font-semibold">{t('flows.run_as')}</p>
          <Select value={flow.run_as ?? 'trigger'} onChange={(e) => onChange({ ...flow, run_as: e.target.value as Flow['run_as'] })}>
            <option value="trigger">{t('flows.run_as_trigger')}</option>
            <option value="flow_policy">{t('flows.run_as_policy')}</option>
          </Select>
          {flow.run_as === 'flow_policy' && (
            <Select value={flow.policy ?? ''} onChange={(e) => onChange({ ...flow, policy: e.target.value || null })}>
              <option value="">—</option>
              {policies.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
            </Select>
          )}
          <p className="text-xs text-muted-foreground">{t('flows.run_as_hint')}</p>
        </div>
      </div>
    </Sheet>
  )
}

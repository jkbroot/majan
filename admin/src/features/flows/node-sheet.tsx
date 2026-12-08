import { Plus, Trash2, X } from 'lucide-react'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Checkbox, FormRow, Input, Select, Textarea } from '@/components/ui/input'
import { Badge } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { useAccess } from '@/features/access/use-access'
import { localized, usePlugins } from '@/features/plugins/use-plugins'
import { collectionLabel, useCollections } from '@/lib/schema'

import { useBranchPrompt } from './branch-dialog'
import { JsonField } from './json-field'
import { type Flow, type FlowNode, OPS } from './types'

/** Edits one step: its parameters, where it goes next, and its retry policy. */
const TEMPLATE_SAMPLES = ['{{ $trigger.payload.total }}', '{{ $trigger.key }}', '{{ $vars.name }}', '{{ $last }}', '{{ step_id.field }}']

export function NodeSheet({ flow, id, flows, onChange, onDelete, onClose, docked }: {
  flow: Flow
  id: string | null
  flows: string[]
  onChange: (node: FlowNode) => void
  onDelete: () => void
  onClose: () => void
  docked?: boolean
}) {
  const { t, i18n } = useTranslation()
  const { data: collections = [] } = useCollections()
  const { data: access } = useAccess()
  const { data: plugins = [] } = usePlugins()
  const [branchDialog, askBranch] = useBranchPrompt()
  const node = id ? flow.nodes[id] : null
  if (!id || !node) return <Sheet open={false} onClose={onClose} title=""><div /></Sheet>
  const meta = OPS[node.op]
  const others = Object.keys(flow.nodes).filter((n) => n !== id)
  const set = (patch: Record<string, unknown>) => onChange({ ...node, ...patch } as FlowNode)
  const setNext = (patch: Partial<NonNullable<FlowNode['next']>>) => set({ next: { ...node.next, ...patch } })
  const str = (k: string) => (node[k] as string) ?? ''

  const collectionSelect = (
    <FormRow label={t('nav.collections')}>
      <Select value={str('collection')} onChange={(e) => set({ collection: e.target.value })}>
        <option value="">—</option>
        {collections.map((c) => <option key={c.name} value={c.name}>{collectionLabel(c, i18n.resolvedLanguage ?? 'ar')} ({c.name})</option>)}
      </Select>
    </FormRow>
  )
  const json = (key: string, label: ReactNode, hint?: ReactNode, rows?: number) => (
    <FormRow label={label} hint={hint}><JsonField rows={rows} value={node[key]} onChange={(v) => set({ [key]: v })} /></FormRow>
  )
  const text = (key: string, label: ReactNode, hint?: ReactNode, ltr = true) => (
    <FormRow label={label} hint={hint}><Input dir={ltr ? 'ltr' : 'auto'} className={ltr ? 'font-mono text-[13px]' : ''} value={str(key)} onChange={(e) => set({ [key]: e.target.value })} /></FormRow>
  )
  const area = (key: string, label: ReactNode, rows = 4, hint?: ReactNode) => (
    <FormRow label={label} hint={hint}>
      <Textarea dir="auto" rows={rows} value={str(key)} onChange={(e) => set({ [key]: e.target.value })} />
    </FormRow>
  )
  const policies = access?.policies ?? []
  const policySelect = (key: string, label: ReactNode, hint?: ReactNode) => (
    <FormRow label={label} hint={hint}>
      <Select value={str(key)} onChange={(e) => set({ [key]: e.target.value })}>
        {!policies.some((p) => p.id === str(key)) && <option value={str(key)}>{str(key) || '—'}</option>}
        {policies.map((p) => <option key={p.id} value={p.id}>{p.name} ({p.id})</option>)}
      </Select>
    </FormRow>
  )
  const nodeSelect = (value: string | null | undefined, onPick: (v: string | null) => void) => (
    <Select value={value ?? ''} onChange={(e) => onPick(e.target.value || null)}>
      <option value="">{t('flows.end')}</option>
      {others.map((n) => <option key={n} value={n}>{n}</option>)}
    </Select>
  )

  return (
    <Sheet
      open
      docked={docked}
      onClose={onClose}
      title={<span className="flex items-center gap-2"><meta.icon className="size-5 text-primary" />{t(`flows.ops.${node.op}`)}</span>}
      description={<span dir="ltr" className="font-mono">{id}</span>}
      footer={
        <>
          <Button variant="ghost" className="me-auto text-danger hover:bg-danger/10" onClick={onDelete}><Trash2 />{t('flows.delete_step')}</Button>
          <Button onClick={onClose}>{t('common.close')}</Button>
        </>
      }
    >
      <div className="space-y-5">
        {node.op !== 'script' && (
          <div className="space-y-1.5 rounded-md bg-muted px-3 py-2 text-xs text-muted-foreground">
            <p>{t('flows.template_hint')}</p>
            <div dir="ltr" className="flex flex-wrap gap-1">
              {TEMPLATE_SAMPLES.map((x) => <code key={x} className="rounded bg-background px-1.5 py-0.5 font-mono text-[11px] text-foreground">{x}</code>)}
            </div>
          </div>
        )}

        {node.op === 'condition' && json('filter', t('flows.f.filter'), t('flows.f.filter_hint'), 7)}
        {node.op === 'switch' && text('value', t('flows.f.value'))}
        {(node.op === 'transform' || node.op === 'set_variable') && (
          <>
            {node.op === 'set_variable' && text('name', t('flows.f.name'), t('flows.f.payload_var_hint'))}
            {json('value', t('flows.f.value'), undefined, 6)}
          </>
        )}
        {node.op === 'throw' && (
          <>
            {text('message', t('flows.f.message'), undefined, false)}
            <FormRow label={t('flows.f.status')}><Input type="number" value={(node.status as number) ?? 400} onChange={(e) => set({ status: Number(e.target.value) })} /></FormRow>
          </>
        )}
        {node.op === 'read_items' && (<>{collectionSelect}{json('query', t('flows.f.query'), t('flows.f.query_hint'))}</>)}
        {node.op === 'create_item' && (<>{collectionSelect}{json('payload', t('flows.f.payload'))}</>)}
        {node.op === 'update_items' && (<>{collectionSelect}{json('filter', t('flows.f.filter'))}{json('payload', t('flows.f.payload'))}</>)}
        {node.op === 'delete_items' && (<>{collectionSelect}{json('filter', t('flows.f.filter'))}</>)}
        {node.op === 'request' && (
          <>
            <div className="grid grid-cols-[120px_1fr] gap-3">
              <FormRow label={t('flows.f.method')}>
                <Select value={str('method')} onChange={(e) => set({ method: e.target.value })}>
                  {['GET', 'POST', 'PUT', 'PATCH', 'DELETE'].map((m) => <option key={m}>{m}</option>)}
                </Select>
              </FormRow>
              {text('url', 'URL')}
            </div>
            {json('headers', t('flows.f.headers'), undefined, 3)}
            {json('body', t('flows.f.body'))}
            <Checkbox label={t('flows.f.sign')} checked={Boolean(node.sign)} onChange={(e) => set({ sign: e.target.checked })} />
            <p className="text-xs text-muted-foreground">{t('flows.f.sign_hint')}</p>
          </>
        )}
        {node.op === 'send_sms' && (<>{text('to', t('flows.f.to'))}{text('body', t('flows.f.message'), undefined, false)}</>)}
        {node.op === 'script' && (
          <FormRow label={t('flows.f.script')} hint={t('flows.f.script_hint')}>
            <Textarea dir="ltr" rows={14} spellCheck={false} className="font-mono text-[13px]" value={str('source')} onChange={(e) => set({ source: e.target.value, language: 'javascript' })} />
          </FormRow>
        )}
        {node.op === 'plugin' && (() => {
          const chosen = plugins.find((p) => p.plugin.id === str('plugin'))
          const op = chosen?.plugin.operations[str('operation')]
          const lang = i18n.resolvedLanguage ?? 'ar'
          return (
            <>
              <FormRow label={t('flows.f.plugin')} hint={plugins.length ? undefined : t('flows.f.no_plugins')}>
                <Select value={str('plugin')} onChange={(e) => set({ plugin: e.target.value, operation: '' })}>
                  <option value="">—</option>
                  {!chosen && str('plugin') && <option value={str('plugin')}>{str('plugin')}</option>}
                  {plugins.map((p) => <option key={p.plugin.id} value={p.plugin.id}>{localized(p.plugin.name, lang, p.plugin.id)} ({p.plugin.id}){p.enabled ? '' : ` · ${t('flows.f.disabled')}`}</option>)}
                </Select>
              </FormRow>
              <FormRow label={t('plugins.operation')}>
                <Select value={str('operation')} onChange={(e) => set({ operation: e.target.value })}>
                  <option value="">—</option>
                  {!op && str('operation') && <option value={str('operation')}>{str('operation')}</option>}
                  {Object.entries(chosen?.plugin.operations ?? {}).map(([k, o]) => <option key={k} value={k}>{localized(o.label, lang, k)} ({k})</option>)}
                </Select>
              </FormRow>
              {op?.input && Object.keys(op.input).length > 0 && (
                <div className="flex flex-wrap gap-1.5">
                  {Object.entries(op.input).map(([k, f]) => <Badge key={k} className="font-mono" dir="ltr">{k}: {f.type}{f.required ? ' *' : ''}</Badge>)}
                </div>
              )}
              {json('input', t('plugins.input'), t('flows.f.plugin_input_hint'), 6)}
            </>
          )
        })()}
        {node.op === 'log' && text('message', t('flows.f.message'), undefined, false)}
        {node.op === 'delay' && text('duration', t('flows.f.duration'), t('flows.f.duration_hint'))}
        {node.op === 'wait_for_approval' && (
          <>
            {policySelect('policy', t('flows.f.approvers'), t('flows.f.approvers_hint'))}
            {text('message', t('flows.f.message'), t('flows.f.approval_hint'), false)}
          </>
        )}
        {node.op === 'send_email' && (
          <>
            {text('to', t('flows.f.email_to'), t('flows.f.email_to_hint'))}
            {text('subject', t('flows.f.subject'), undefined, false)}
            {area('body', t('flows.f.body'))}
          </>
        )}
        {node.op === 'send_whatsapp' && (
          <>
            {text('to', t('flows.f.to'))}
            {text('template', t('flows.f.template'), t('flows.f.template_hint'))}
            {json('params', t('flows.f.params'), t('flows.f.params_hint'), 3)}
          </>
        )}
        {node.op === 'notify' && (
          <>
            {json('admins', t('flows.f.recipients'), t('flows.f.recipients_hint'), 2)}
            {policies.length > 0 && (
              <div className="flex flex-wrap gap-1.5">
                <Button variant="outline" size="sm" onClick={() => set({ admins: 'super' })}>{t('flows.f.super_admins')}</Button>
                {policies.map((p) => <Button key={p.id} variant="outline" size="sm" onClick={() => set({ admins: { policy: p.id } })}>{p.name}</Button>)}
              </div>
            )}
            {text('title', t('flows.f.title'), undefined, false)}
            {area('message', t('flows.f.message'))}
            {text('link', t('flows.f.link'), t('flows.f.link_hint'))}
          </>
        )}
        {node.op === 'ai' && (
          <>
            <p className="rounded-md border border-dashed px-3 py-2 text-xs text-muted-foreground">{t('flows.f.ai_hint')}</p>
            {area('prompt', t('flows.f.prompt'), 6)}
            {area('system', t('flows.f.system'), 3, t('flows.f.system_hint'))}
            {text('model', t('flows.f.model'), t('flows.f.model_hint'))}
            <Checkbox label={t('flows.f.json_reply')} checked={Boolean(node.json)} onChange={(e) => set({ json: e.target.checked })} />
            {json('schema', t('flows.f.schema'), t('flows.f.schema_hint'), 6)}
          </>
        )}
        {(node.op === 'run_flow' || node.op === 'for_each') && (
          <FormRow label={t('flows.f.flow')}>
            <Select value={str(node.op === 'run_flow' ? 'flow' : 'body_flow')} onChange={(e) => set({ [node.op === 'run_flow' ? 'flow' : 'body_flow']: e.target.value })}>
              <option value="">—</option>
              {flows.filter((f) => f !== flow.id).map((f) => <option key={f} value={f}>{f}</option>)}
            </Select>
          </FormRow>
        )}
        {node.op === 'run_flow' && json('payload', t('flows.f.payload'))}
        {node.op === 'for_each' && (
          <>
            {json('items', t('flows.f.items'), t('flows.f.items_hint'), 2)}
            <FormRow label={t('flows.f.concurrency')}><Input type="number" min={1} max={50} value={(node.concurrency as number) ?? 1} onChange={(e) => set({ concurrency: Number(e.target.value) })} /></FormRow>
          </>
        )}
        {node.op === 'parallel' && (
          <FormRow label={t('flows.f.branches')} hint={t('flows.f.parallel_hint')}>
            <div className="space-y-1.5 rounded-lg border p-3">
              {others.map((n) => (
                <Checkbox key={n} label={n} checked={((node.branches as string[]) ?? []).includes(n)}
                  onChange={(e) => set({ branches: e.target.checked ? [...((node.branches as string[]) ?? []), n] : ((node.branches as string[]) ?? []).filter((b) => b !== n) })} />
              ))}
            </div>
          </FormRow>
        )}

        <div className="space-y-3 rounded-lg border p-4">
          <p className="text-sm font-semibold">{t('flows.next')}</p>
          {node.op === 'switch' ? (
            <>
              {Object.entries(node.next?.branches ?? {}).map(([k, v]) => (
                <div key={k} className="flex items-center gap-2">
                  <Badge className="font-mono">{k}</Badge>
                  <span className="text-muted-foreground">→</span>
                  <div className="flex-1">{nodeSelect(v, (to) => {
                    const b = { ...node.next?.branches }
                    if (to) b[k] = to
                    else delete b[k]
                    setNext({ branches: b })
                  })}</div>
                  <Button variant="ghost" size="icon" aria-label="remove" onClick={() => { const b = { ...node.next?.branches }; delete b[k]; setNext({ branches: b }) }}><X /></Button>
                </div>
              ))}
              <Button variant="outline" size="sm" onClick={async () => {
                const k = await askBranch(Object.keys(node.next?.branches ?? {}))
                if (k) setNext({ branches: { ...node.next?.branches, [k]: others[0] ?? '' } })
              }}><Plus />{t('flows.add_branch')}</Button>
              {branchDialog}
              <FormRow label={t('flows.otherwise')}>{nodeSelect(node.next?.default, (v) => setNext({ default: v }))}</FormRow>
            </>
          ) : (
            <>
              <FormRow label={node.op === 'condition' ? t('flows.if_true') : t('flows.on_success')}>{nodeSelect(node.next?.success, (v) => setNext({ success: v }))}</FormRow>
              <FormRow label={node.op === 'condition' ? t('flows.if_false') : node.op === 'wait_for_approval' ? t('flows.on_reject') : t('flows.on_failure')}>
                {nodeSelect(node.next?.failure, (v) => setNext({ failure: v }))}
              </FormRow>
            </>
          )}
        </div>

        {!['condition', 'switch', 'wait_for_approval', 'delay'].includes(node.op) && (
          <div className="grid grid-cols-3 gap-3 rounded-lg border p-4">
            <FormRow label={t('flows.attempts')}><Input type="number" min={1} max={10} value={node.retry?.attempts ?? 1} onChange={(e) => set({ retry: { backoff_ms: node.retry?.backoff_ms ?? 1000, attempts: Number(e.target.value) } })} /></FormRow>
            <FormRow label={t('flows.backoff')}><Input type="number" min={100} step={100} value={node.retry?.backoff_ms ?? 1000} onChange={(e) => set({ retry: { attempts: node.retry?.attempts ?? 1, backoff_ms: Number(e.target.value) } })} /></FormRow>
            <FormRow label={t('flows.timeout')}><Input type="number" min={1000} step={1000} value={node.timeout_ms ?? ''} placeholder="15000" onChange={(e) => set({ timeout_ms: e.target.value ? Number(e.target.value) : null })} /></FormRow>
          </div>
        )}
      </div>
    </Sheet>
  )
}

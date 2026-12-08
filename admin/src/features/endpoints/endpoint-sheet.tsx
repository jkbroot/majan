import { useMutation, useQuery } from '@tanstack/react-query'
import { Plus, Send, Trash2, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask, askText } from '@/components/ui/confirm'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { Badge, ErrorNote } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { Tabs } from '@/components/ui/tabs'
import { api, ApiError, auth } from '@/lib/api'
import { cn } from '@/lib/cn'
import { collectionLabel, IDENT_RE, useCollections } from '@/lib/schema'

import { useAccess } from '../access/use-access'
import { JsonField } from '../flows/json-field'
import { localized, usePlugins } from '../plugins/use-plugins'
import { type Endpoint, type EndpointAuth, type Handler, type InputType, METHOD_TONE, type Method } from './types'

const INPUT_TYPES: InputType[] = ['string', 'integer', 'number', 'boolean', 'phone', 'email', 'object', 'array']

export const blankEndpoint = (): Endpoint => ({
  id: '', method: 'GET', path: '/', auth: { type: 'public' }, input: {}, handler: { type: 'query', collection: '', query: { limit: 20 } },
  rate_limit: { per_minute: 60, by: 'ip' }, cache_seconds: null, response: null, description: {},
})

type Tab = 'route' | 'input' | 'handler' | 'test'

export function EndpointSheet({ endpoint, isNew, onClose, onSaved }: { endpoint: Endpoint | null; isNew: boolean; onClose: () => void; onSaved: () => void }) {
  const { t, i18n } = useTranslation()
  const { data: collections = [] } = useCollections()
  const { data: access } = useAccess()
  const plugins = usePlugins()
  const flows = useQuery({ queryKey: ['flows'], queryFn: () => api.get<{ data: { flow: { id: string } }[] }>('/admin/flows').then((r) => r.data.map((x) => x.flow.id)) })
  const [draft, setDraft] = useState<Endpoint>(blankEndpoint())
  const [tab, setTab] = useState<Tab>('route')
  useEffect(() => {
    if (endpoint) setDraft(structuredClone(endpoint))
    setTab('route')
  }, [endpoint])

  const save = useMutation({ mutationFn: (e: Endpoint) => api.put(`/admin/endpoints/${e.id}`, e), onSuccess: onSaved })
  const remove = useMutation({ mutationFn: () => api.delete(`/admin/endpoints/${draft.id}`), onSuccess: onSaved })
  const params = [...draft.path.matchAll(/\{([a-z_][a-z0-9_]*)\}/g)].map((m) => m[1])
  const error = save.error ?? remove.error
  const valid = IDENT_RE.test(draft.id) && draft.path.startsWith('/') && params.every((p) => draft.input[p])

  const setInput = (name: string, patch: Partial<Endpoint['input'][string]> | null) => {
    const input = { ...draft.input }
    if (patch === null) delete input[name]
    else input[name] = { ...input[name], ...patch } as Endpoint['input'][string]
    setDraft({ ...draft, input })
  }

  return (
    <Sheet
      open={!!endpoint}
      onClose={onClose}
      title={
        <span className="flex items-center gap-2" dir="ltr">
          <span className={cn('rounded px-1.5 py-0.5 font-mono text-[11px] font-semibold', METHOD_TONE[draft.method])}>{draft.method}</span>
          <span className="font-mono text-sm">/api/v1/x{draft.path}</span>
        </span>
      }
      footer={
        <>
          {!isNew && <Button variant="ghost" className="me-auto text-danger hover:bg-danger/10" onClick={() => void ask(t('endpoints.delete_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}><Trash2 />{t('access.delete')}</Button>}
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!valid || save.isPending} onClick={() => save.mutate(draft)}>{t('model.save')}</Button>
        </>
      }
    >
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}
      <Tabs<Tab> value={tab} onChange={setTab} items={[
        { value: 'route', label: t('endpoints.tab_route') },
        { value: 'input', label: `${t('endpoints.tab_input')} (${Object.keys(draft.input).length})` },
        { value: 'handler', label: t('endpoints.tab_handler') },
        { value: 'test', label: t('endpoints.tab_test'), hidden: isNew },
      ]} />

      {tab === 'route' && (
        <div className="space-y-5">
          <FormRow label={t('endpoints.key')} hint={isNew ? t('field.key_hint') : undefined}>
            <Input dir="ltr" className="font-mono" disabled={!isNew} value={draft.id} onChange={(e) => setDraft({ ...draft, id: e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '_') })} />
          </FormRow>
          <div className="grid grid-cols-[120px_1fr] gap-3">
            <FormRow label={t('flows.f.method')}>
              <Select value={draft.method} onChange={(e) => setDraft({ ...draft, method: e.target.value as Method, cache_seconds: e.target.value === 'GET' ? draft.cache_seconds : null })}>
                {(['GET', 'POST', 'PUT', 'PATCH', 'DELETE'] as Method[]).map((m) => <option key={m}>{m}</option>)}
              </Select>
            </FormRow>
            <FormRow label={t('endpoints.path')} hint={t('endpoints.path_hint')}>
              <div className="flex items-center rounded-md border border-input bg-card" dir="ltr">
                <span className="ps-3 font-mono text-xs text-muted-foreground">/api/v1/x</span>
                <Input className="border-0 font-mono shadow-none" value={draft.path} onChange={(e) => setDraft({ ...draft, path: e.target.value.toLowerCase().replace(/[^a-z0-9_/{}-]/g, '') })} />
              </div>
            </FormRow>
          </div>
          {params.filter((p) => !draft.input[p]).length > 0 && (
            <ErrorNote>{t('endpoints.missing_params', { params: params.filter((p) => !draft.input[p]).join(', ') })}</ErrorNote>
          )}
          <div className="grid gap-4 sm:grid-cols-2">
            <FormRow label={t('model.label_ar')}><Input dir="rtl" value={draft.description?.ar ?? ''} onChange={(e) => setDraft({ ...draft, description: { ...draft.description, ar: e.target.value } })} /></FormRow>
            <FormRow label={t('model.label_en')}><Input dir="ltr" value={draft.description?.en ?? ''} onChange={(e) => setDraft({ ...draft, description: { ...draft.description, en: e.target.value } })} /></FormRow>
          </div>
          <FormRow label={t('endpoints.auth')}>
            <Select value={draft.auth.type} onChange={(e) => setDraft({ ...draft, auth: (e.target.value === 'policies' ? { type: 'policies', any_of: [] } : { type: e.target.value }) as EndpointAuth })}>
              {(['public', 'app_user', 'admin', 'api_key', 'policies'] as const).map((a) => <option key={a} value={a}>{t(`endpoints.auth_${a}`)}</option>)}
            </Select>
          </FormRow>
          {draft.auth.type === 'policies' && (
            <div className="space-y-1.5 rounded-lg border p-3">
              {access?.policies.map((p) => (
                <Checkbox key={p.id} label={p.name} checked={(draft.auth as { any_of: string[] }).any_of.includes(p.id)}
                  onChange={(e) => {
                    const cur = (draft.auth as { any_of: string[] }).any_of
                    setDraft({ ...draft, auth: { type: 'policies', any_of: e.target.checked ? [...cur, p.id] : cur.filter((x) => x !== p.id) } })
                  }} />
              ))}
            </div>
          )}
          <div className="grid gap-4 rounded-lg border p-4 sm:grid-cols-3">
            <FormRow label={t('endpoints.rate_limit')}>
              <Input type="number" min={0} value={draft.rate_limit?.per_minute ?? ''} placeholder="—"
                onChange={(e) => setDraft({ ...draft, rate_limit: e.target.value ? { per_minute: Number(e.target.value), by: draft.rate_limit?.by ?? 'ip' } : null })} />
            </FormRow>
            <FormRow label={t('endpoints.rate_by')}>
              <Select value={draft.rate_limit?.by ?? 'ip'} disabled={!draft.rate_limit} onChange={(e) => draft.rate_limit && setDraft({ ...draft, rate_limit: { ...draft.rate_limit, by: e.target.value } })}>
                <option value="ip">IP</option>
                <option value="user">{t('access.user')}</option>
              </Select>
            </FormRow>
            <FormRow label={t('endpoints.cache')} hint={draft.method !== 'GET' ? t('endpoints.cache_get_only') : undefined}>
              <Input type="number" min={0} disabled={draft.method !== 'GET'} value={draft.cache_seconds ?? ''} placeholder="—"
                onChange={(e) => setDraft({ ...draft, cache_seconds: e.target.value ? Number(e.target.value) : null })} />
            </FormRow>
          </div>
        </div>
      )}

      {tab === 'input' && (
        <div className="space-y-3">
          <p className="text-sm text-muted-foreground">{t('endpoints.input_hint')}</p>
          {Object.entries(draft.input).map(([name, f]) => (
            <div key={name} className="space-y-3 rounded-lg border p-3">
              <div className="flex items-center gap-2">
                <span dir="ltr" className="font-mono text-sm font-semibold">{name}</span>
                {params.includes(name) && <Badge tone="primary">{t('endpoints.route_param')}</Badge>}
                <Button variant="ghost" size="icon" className="ms-auto" aria-label="remove" onClick={() => setInput(name, null)}><X /></Button>
              </div>
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                <Select value={f.type} onChange={(e) => setInput(name, { type: e.target.value as InputType })}>
                  {INPUT_TYPES.map((it) => <option key={it} value={it}>{it}</option>)}
                </Select>
                <Input type="number" placeholder={t('field.min')} value={f.min ?? ''} onChange={(e) => setInput(name, { min: e.target.value === '' ? null : Number(e.target.value) })} />
                <Input type="number" placeholder={t('field.max')} value={f.max ?? ''} onChange={(e) => setInput(name, { max: e.target.value === '' ? null : Number(e.target.value) })} />
                <Checkbox label={t('field.required')} checked={!!f.required} onChange={(e) => setInput(name, { required: e.target.checked })} />
              </div>
              <Input dir="ltr" placeholder={t('endpoints.one_of')} value={(f.one_of ?? []).join(', ')}
                onChange={(e) => setInput(name, { one_of: e.target.value.split(',').map((s) => s.trim()).filter(Boolean) })} />
            </div>
          ))}
          <Button variant="outline" onClick={async () => {
            const n = (await askText(t('endpoints.input_name'), { action: t('endpoints.add_input'), ltr: true }))?.toLowerCase().replace(/[^a-z0-9_]/g, '_')
            if (n && IDENT_RE.test(n) && !draft.input[n]) setInput(n, { type: 'string', required: params.includes(n) })
          }}><Plus />{t('endpoints.add_input')}</Button>
        </div>
      )}

      {tab === 'handler' && (
        <div className="space-y-5">
          <FormRow label={t('endpoints.handler')}>
            <Select value={draft.handler.type} onChange={(e) => {
              const fresh: Record<Handler['type'], Handler> = {
                query: { type: 'query', collection: '', query: { limit: 20 } },
                flow: { type: 'flow', flow: '' },
                aggregate: { type: 'aggregate', query: { collection: '', aggregate: 'count' } },
                rust: { type: 'rust', name: 'server_time' },
                plugin: { type: 'plugin', plugin: '', operation: '' },
              }
              setDraft({ ...draft, handler: fresh[e.target.value as Handler['type']] })
            }}>
              {(['query', 'flow', 'aggregate', 'plugin', 'rust'] as const).map((h) => <option key={h} value={h}>{t(`endpoints.handler_${h}`)}</option>)}
            </Select>
          </FormRow>
          <p className="text-sm text-muted-foreground">{t(`endpoints.handler_hint_${draft.handler.type}`)}</p>
          {draft.handler.type === 'query' && (
            <>
              <FormRow label={t('nav.collections')}>
                <Select value={draft.handler.collection} onChange={(e) => setDraft({ ...draft, handler: { ...(draft.handler as { type: 'query'; query: unknown }), collection: e.target.value } })}>
                  <option value="">—</option>
                  {collections.map((c) => <option key={c.name} value={c.name}>{collectionLabel(c, i18n.resolvedLanguage ?? 'ar')}</option>)}
                </Select>
              </FormRow>
              <FormRow label={t('flows.f.query')} hint={t('endpoints.template_hint')}>
                <JsonField rows={8} value={draft.handler.query} onChange={(v) => setDraft({ ...draft, handler: { ...(draft.handler as { type: 'query'; collection: string }), query: v } })} />
              </FormRow>
            </>
          )}
          {draft.handler.type === 'flow' && (
            <FormRow label={t('flows.f.flow')} hint={t('endpoints.flow_hint')}>
              <Select value={draft.handler.flow} onChange={(e) => setDraft({ ...draft, handler: { type: 'flow', flow: e.target.value } })}>
                <option value="">—</option>
                {(flows.data ?? []).map((f) => <option key={f} value={f}>{f}</option>)}
              </Select>
            </FormRow>
          )}
          {draft.handler.type === 'aggregate' && (
            <FormRow label={t('flows.f.query')} hint={t('endpoints.template_hint')}>
              <JsonField rows={8} value={draft.handler.query} onChange={(v) => setDraft({ ...draft, handler: { type: 'aggregate', query: v } })} />
            </FormRow>
          )}
          {draft.handler.type === 'rust' && (
            <FormRow label={t('flows.f.name')} hint={t('endpoints.rust_hint')}>
              <Input dir="ltr" className="font-mono" value={draft.handler.name} onChange={(e) => setDraft({ ...draft, handler: { type: 'rust', name: e.target.value } })} />
            </FormRow>
          )}
          {draft.handler.type === 'plugin' && (() => {
            const h = draft.handler
            const chosen = (plugins.data ?? []).find((p) => p.plugin.id === h.plugin)
            const lang = i18n.resolvedLanguage ?? 'ar'
            return (
              <div className="grid gap-4 sm:grid-cols-2">
                <FormRow label={t('flows.f.plugin')}>
                  <Select value={h.plugin} onChange={(e) => setDraft({ ...draft, handler: { type: 'plugin', plugin: e.target.value, operation: '' } })}>
                    <option value="">—</option>
                    {!chosen && h.plugin && <option value={h.plugin}>{h.plugin}</option>}
                    {(plugins.data ?? []).map((p) => <option key={p.plugin.id} value={p.plugin.id}>{localized(p.plugin.name, lang, p.plugin.id)}</option>)}
                  </Select>
                </FormRow>
                <FormRow label={t('plugins.operation')}>
                  <Select value={h.operation} onChange={(e) => setDraft({ ...draft, handler: { ...h, operation: e.target.value } })}>
                    <option value="">—</option>
                    {Object.keys(chosen?.plugin.operations ?? {}).map((k) => <option key={k} value={k}>{k}</option>)}
                  </Select>
                </FormRow>
              </div>
            )
          })()}
          <FormRow label={t('endpoints.response')} hint={t('endpoints.response_hint')}>
            <JsonField rows={5} value={draft.response ?? null} onChange={(v) => setDraft({ ...draft, response: v })} />
          </FormRow>
        </div>
      )}

      {tab === 'test' && <Tester endpoint={draft} params={params} />}
    </Sheet>
  )
}

/** Calls the saved endpoint for real and shows status, timing, cache and body. */
function Tester({ endpoint, params }: { endpoint: Endpoint; params: string[] }) {
  const { t } = useTranslation()
  const [values, setValues] = useState<Record<string, string>>({})
  const [body, setBody] = useState<unknown>({})
  const [key, setKey] = useState('')
  const [result, setResult] = useState<{ status: number; ms: number; cache: string | null; body: unknown } | null>(null)
  const [busy, setBusy] = useState(false)

  const send = async () => {
    setBusy(true)
    let path = endpoint.path
    for (const p of params) path = path.replace(`{${p}}`, encodeURIComponent(values[p] ?? ''))
    const url = new URL(`/api/v1/x${path}`, location.origin)
    if (endpoint.method === 'GET') {
      for (const [k, v] of Object.entries(values)) if (!params.includes(k) && v !== '') url.searchParams.set(k, v)
    }
    const headers: Record<string, string> = { Accept: 'application/json', 'Content-Type': 'application/json' }
    if (endpoint.auth.type === 'api_key' && key) headers['X-Api-Key'] = key
    if ((endpoint.auth.type === 'admin' || endpoint.auth.type === 'policies') && auth.token) headers.Authorization = `Bearer ${auth.token}`
    if (endpoint.auth.type === 'app_user' && key) headers.Authorization = `Bearer ${key}`
    const started = performance.now()
    const res = await fetch(url, { method: endpoint.method, headers, body: endpoint.method === 'GET' ? undefined : JSON.stringify(body) })
    const text = await res.text()
    let parsed: unknown = text
    try { parsed = JSON.parse(text) } catch { /* not JSON */ }
    setResult({ status: res.status, ms: Math.round(performance.now() - started), cache: res.headers.get('x-cache'), body: parsed })
    setBusy(false)
  }

  return (
    <div className="space-y-4">
      <p className="text-sm text-muted-foreground">{t('endpoints.test_hint')}</p>
      {(endpoint.auth.type === 'api_key' || endpoint.auth.type === 'app_user') && (
        <FormRow label={endpoint.auth.type === 'api_key' ? 'X-Api-Key' : t('endpoints.app_token')}>
          <Input dir="ltr" className="font-mono text-xs" value={key} onChange={(e) => setKey(e.target.value)} />
        </FormRow>
      )}
      {Object.keys(endpoint.input).filter((n) => params.includes(n) || endpoint.method === 'GET').map((n) => (
        <FormRow key={n} label={<span dir="ltr" className="font-mono">{n}</span>}>
          <Input dir="ltr" value={values[n] ?? ''} onChange={(e) => setValues({ ...values, [n]: e.target.value })} />
        </FormRow>
      ))}
      {endpoint.method !== 'GET' && <FormRow label={t('flows.f.body')}><JsonField rows={6} value={body} onChange={setBody} /></FormRow>}
      <Button disabled={busy} onClick={() => void send()}><Send />{t('endpoints.send')}</Button>
      {result && (
        <div className="space-y-2">
          <div className="flex items-center gap-2 text-sm">
            <Badge tone={result.status < 300 ? 'success' : result.status < 500 ? 'warning' : 'neutral'}>{result.status}</Badge>
            <span className="tabular-nums text-muted-foreground">{result.ms} ms</span>
            {result.cache && <Badge>cache: {result.cache}</Badge>}
          </div>
          <pre dir="ltr" className="max-h-96 overflow-auto rounded-md bg-muted p-3 text-[12px]">{JSON.stringify(result.body, null, 2)}</pre>
        </div>
      )}
    </div>
  )
}

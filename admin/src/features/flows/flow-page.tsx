import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { FlaskConical, Play, Plus, Save } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { FormRow } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, Skeleton } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { useIsPlatformAdmin } from '../tenants/use-tenants'

import { useAccess } from '../access/use-access'
import { FlowCanvas, Palette, PLATFORM_ONLY_OPS, positionsOf, withPositions } from './flow-canvas'
import { JsonField } from './json-field'
import { nextId, TRIGGER_ID } from './layout'
import { NodeSheet } from './node-sheet'
import { RunSheet, STATUS_TONE } from './run-sheet'
import { TriggerSheet } from './trigger-sheet'
import { type Flow, type FlowNode, type OpType, OPS, type RunDetail, type RunSummary } from './types'

const HISTORY_LIMIT = 100

/** JSON with sorted keys: jsonb storage reorders keys, so plain stringify would see false changes. */
function stable(v: unknown): string {
  if (Array.isArray(v)) return `[${v.map(stable).join(',')}]`
  if (v && typeof v === 'object') {
    return `{${Object.keys(v).sort().filter((k) => (v as Record<string, unknown>)[k] !== undefined).map((k) => `${JSON.stringify(k)}:${stable((v as Record<string, unknown>)[k])}`).join(',')}}`
  }
  return JSON.stringify(v ?? null)
}

/** Undo/redo history for the flow being edited. */
function useHistory(initial: Flow | null) {
  const [state, setState] = useState<{ past: Flow[]; present: Flow | null; future: Flow[] }>({ past: [], present: initial, future: [] })
  const set = useCallback((next: Flow) => {
    setState((s) => (s.present && stable(s.present) === stable(next) ? s : { past: [...s.past, ...(s.present ? [s.present] : [])].slice(-HISTORY_LIMIT), present: next, future: [] }))
  }, [])
  const reset = useCallback((f: Flow) => setState({ past: [], present: f, future: [] }), [])
  const undo = useCallback(() => setState((s) => (s.past.length && s.present ? { past: s.past.slice(0, -1), present: s.past[s.past.length - 1], future: [s.present, ...s.future] } : s)), [])
  const redo = useCallback(() => setState((s) => (s.future.length && s.present ? { past: [...s.past, s.present], present: s.future[0], future: s.future.slice(1) } : s)), [])
  return { flow: state.present, set, reset, undo, redo, canUndo: state.past.length > 0, canRedo: state.future.length > 0 }
}

/** A sample trigger for test runs, shaped like the real one. */
function sampleTrigger(flow: Flow): unknown {
  const tr = flow.trigger
  if (tr.type === 'event') return { event: tr.actions[0] ?? 'create', collection: tr.collections[0] ?? '', key: 1, payload: {} }
  if (tr.type === 'schedule') return { at: Math.floor(Date.now() / 1000) }
  return { payload: {} }
}

export function FlowPage() {
  const { key = '' } = useParams()
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [tab, setTab] = useState<'editor' | 'runs'>('editor')
  const [selected, setSelected] = useState<string | null>(null)
  const [run, setRun] = useState<number | null>(null)
  const [testing, setTesting] = useState(false)
  const [testInput, setTestInput] = useState<unknown>({})
  const [palette, setPalette] = useState(() => localStorage.getItem('majan.flows.palette') !== '0')
  useEffect(() => localStorage.setItem('majan.flows.palette', palette ? '1' : '0'), [palette])
  const history = useHistory(null)
  const draft = history.flow
  const platform = useIsPlatformAdmin()
  const { data: access } = useAccess(platform)

  const loaded = useQuery({
    queryKey: ['flow', key],
    queryFn: () => api.get<{ data: { flow: Flow; secret: string | null; hook?: string } }>(`/admin/flows/${key}`).then((r) => r.data),
  })
  const list = useQuery({ queryKey: ['flows'], queryFn: () => api.get<{ data: { flow: Flow }[] }>('/admin/flows').then((r) => r.data.map((x) => x.flow.id)) })
  const runs = useQuery({
    queryKey: ['runs', key],
    queryFn: () => api.get<{ data: RunSummary[] }>(`/admin/flows/${key}/runs`).then((r) => r.data),
    refetchInterval: 4000,
  })
  // Step statuses of the latest run, painted on the canvas.
  const latest = runs.data?.[0]?.id
  const lastRun = useQuery({
    queryKey: ['run', latest],
    queryFn: () => api.get<{ data: RunDetail }>(`/admin/flows/runs/${latest}`).then((r) => r.data),
    enabled: !!latest,
  })
  const stepStatus = Object.fromEntries((lastRun.data?.steps ?? []).map((s) => [s.node, s.status]))

  const loadedOnce = useRef(false)
  useEffect(() => {
    if (loaded.data && !loadedOnce.current) {
      loadedOnce.current = true
      history.reset(structuredClone(loaded.data.flow))
    }
  }, [loaded.data, history])

  const save = useMutation({
    mutationFn: (f: Flow) => api.put<{ data: Flow }>(`/admin/flows/${key}`, f),
    onSuccess: async (r) => {
      history.reset(r.data)
      await qc.invalidateQueries({ queryKey: ['flow', key] })
      await qc.invalidateQueries({ queryKey: ['flows'] })
    },
  })
  const trigger = useMutation({
    mutationFn: (body: unknown) => api.post<{ data: { run: number } }>(`/admin/flows/${key}/run`, body),
    onSuccess: (r) => {
      setTesting(false)
      setRun(r.data.run)
      void qc.invalidateQueries({ queryKey: ['runs', key] })
    },
  })

  const dirty = !!draft && !!loaded.data && stable(draft) !== stable(loaded.data.flow)

  // Keyboard: undo / redo / save (ignored while typing in a field).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = e.target instanceof Element ? e.target : null
      if (el?.closest('input, textarea, select, [contenteditable]')) return
      const mod = e.metaKey || e.ctrlKey
      if (mod && e.key.toLowerCase() === 'z') {
        e.preventDefault()
        if (e.shiftKey) history.redo()
        else history.undo()
      } else if (mod && e.key.toLowerCase() === 'y') {
        e.preventDefault()
        history.redo()
      } else if (mod && e.key.toLowerCase() === 's') {
        e.preventDefault()
        if (draft && dirty) save.mutate(draft)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [history, draft, dirty, save])

  if (loaded.isLoading || !draft) return <div className="p-6"><Skeleton className="h-96" /></div>

  const addStep = (op: OpType, at?: { x: number; y: number }) => {
    const id = nextId(draft, op)
    const node = { op, ...structuredClone(OPS[op].defaults), next: {} } as FlowNode
    const nodes = { ...draft.nodes, [id]: node }
    const positions = positionsOf(draft)
    const anchor = selected && positions[selected]
    positions[id] = at ?? (anchor ? { x: anchor.x, y: anchor.y + 150 } : { x: 0, y: (Object.keys(nodes).length + 1) * 140 })
    // Clicking a palette item chains it after the selected step.
    if (!at && selected && selected !== TRIGGER_ID && nodes[selected] && !nodes[selected].next?.success && nodes[selected].op !== 'switch') {
      nodes[selected] = { ...nodes[selected], next: { ...nodes[selected].next, success: id } }
    }
    const first = Object.keys(draft.nodes).length === 0
    history.set(withPositions({ ...draft, nodes, start: first ? id : draft.start }, positions))
    setSelected(id)
  }
  const deleteStep = (id: string) => {
    const nodes = { ...draft.nodes }
    delete nodes[id]
    for (const [k, n] of Object.entries(nodes)) {
      const next = { ...n.next }
      if (next.success === id) next.success = null
      if (next.failure === id) next.failure = null
      if (next.default === id) next.default = null
      next.branches = Object.fromEntries(Object.entries(next.branches ?? {}).filter(([, v]) => v !== id))
      nodes[k] = { ...n, next, ...(n.op === 'parallel' ? { branches: ((n.branches as string[]) ?? []).filter((b) => b !== id) } : {}) }
    }
    const start = draft.start === id ? Object.keys(nodes)[0] ?? '' : draft.start
    history.set({ ...draft, nodes, start })
    setSelected(null)
  }

  const error = save.error ?? trigger.error
  const inspecting = tab === 'editor' && !!selected

  return (
    <div className="flex h-full flex-col">
      <div className="flex min-h-14 shrink-0 flex-wrap items-center gap-x-4 gap-y-2 border-b bg-background px-4 py-2">
        <div className="min-w-0">
          <h1 className="truncate text-base font-semibold leading-tight">{draft.name}</h1>
          <p dir="ltr" className="truncate text-start font-mono text-[11px] text-muted-foreground">
            {draft.id} · v{draft.version}
            {dirty && <span className="ms-2 font-sans text-warning">● {t('flows.unsaved')}</span>}
          </p>
        </div>
        <div role="tablist" className="flex rounded-lg bg-muted p-0.5 text-sm">
          {(['editor', 'runs'] as const).map((v) => (
            <button
              key={v}
              type="button"
              role="tab"
              aria-selected={tab === v}
              onClick={() => setTab(v)}
              className={cn('rounded-md px-3 py-1 transition-colors', tab === v ? 'bg-background font-medium shadow-sm' : 'text-muted-foreground hover:text-foreground')}
            >
              {v === 'editor' ? t('flows.editor') : `${t('flows.runs')}${runs.data?.length ? ` · ${runs.data.length}` : ''}`}
            </button>
          ))}
        </div>
        <div className="ms-auto flex items-center gap-2">
          <Switch checked={draft.active} onChange={(v) => history.set({ ...draft, active: v })} label={t('flows.active')} />
          <Button variant="outline" size="sm" disabled={dirty || trigger.isPending} title={dirty ? t('flows.save_first') : undefined}
            onClick={() => { setTestInput(sampleTrigger(draft)); setTesting(true) }}>
            <FlaskConical />{t('flows.test')}
          </Button>
          {draft.trigger.type === 'manual' && (
            <Button variant="outline" size="sm" disabled={dirty || trigger.isPending} onClick={() => trigger.mutate({})}><Play />{t('flows.run_now')}</Button>
          )}
          <Button size="sm" disabled={!dirty || save.isPending} onClick={() => save.mutate(draft)} title="Ctrl+S"><Save />{t('model.save')}</Button>
        </div>
      </div>
      {error && <div className="border-b px-4 py-2"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}

      {tab === 'editor' ? (
        <div className="flex min-h-0 flex-1">
          {palette ? (
            <Palette onAdd={(op) => addStep(op)} onCollapse={() => setPalette(false)} hide={platform ? [] : PLATFORM_ONLY_OPS} />
          ) : (
            <div className="flex shrink-0 flex-col items-center border-e bg-sidebar p-1.5">
              <Button variant="ghost" size="icon" onClick={() => setPalette(true)} aria-label={t('flows.show_palette')} title={t('flows.show_palette')}>
                <Plus />
              </Button>
            </div>
          )}
          <div className="relative min-w-0 flex-1">
            <FlowCanvas
              flow={draft}
              flowIds={list.data ?? []}
              selected={selected}
              stepStatus={stepStatus}
              canUndo={history.canUndo}
              canRedo={history.canRedo}
              onChange={history.set}
              onSelect={setSelected}
              onAdd={addStep}
              onDelete={deleteStep}
              onUndo={history.undo}
              onRedo={history.redo}
            />
            {!Object.keys(draft.nodes).length && (
              <div className="pointer-events-none absolute inset-x-0 bottom-8 flex justify-center">
                <p className="rounded-full border bg-card px-4 py-2 text-sm text-muted-foreground shadow-sm">{t('flows.empty_canvas')}</p>
              </div>
            )}
          </div>
          {inspecting && selected === TRIGGER_ID && (
            <TriggerSheet
              docked
              open
              flow={draft}
              secret={loaded.data?.secret ?? null}
              hook={loaded.data?.hook}
              policies={access?.policies.map((p) => ({ id: p.id, name: p.name })) ?? []}
              onChange={history.set}
              onClose={() => setSelected(null)}
            />
          )}
          {inspecting && selected !== TRIGGER_ID && (
            <NodeSheet
              docked
              flow={draft}
              id={selected}
              flows={list.data ?? []}
              onChange={(n) => selected && history.set({ ...draft, nodes: { ...draft.nodes, [selected]: n } })}
              onDelete={() => selected && deleteStep(selected)}
              onClose={() => setSelected(null)}
            />
          )}
        </div>
      ) : (
        <div className="min-h-0 flex-1 overflow-y-auto p-4 md:p-6">
          <Card className="mx-auto max-w-5xl overflow-hidden">
            {!runs.data?.length ? (
              <div className="p-6"><EmptyState icon={Play} title={t('flows.no_runs')} /></div>
            ) : (
              <ul className="divide-y">
                {runs.data.map((r) => (
                  <li key={r.id}>
                    <button type="button" onClick={() => setRun(r.id)} className="flex w-full cursor-pointer items-center gap-3 px-4 py-3 text-start hover:bg-muted/40">
                      <span className="font-mono text-sm tabular-nums text-muted-foreground">#{r.id}</span>
                      <Badge tone={STATUS_TONE[r.status]}>{t(`flows.status.${r.status}`)}</Badge>
                      {r.waiting_for && <Badge tone="warning">{t(`flows.waiting.${r.waiting_for}`)}</Badge>}
                      <span className="truncate text-xs text-danger">{r.error}</span>
                      <span className="ms-auto text-xs text-muted-foreground">{t('flows.steps_count', { count: r.step_count })} · v{r.flow_version}</span>
                      <span className="text-xs text-muted-foreground">{new Date(r.created_at).toLocaleString()}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </Card>
        </div>
      )}

      <Dialog
        open={testing}
        onClose={() => setTesting(false)}
        title={t('flows.test')}
        footer={
          <>
            <Button variant="outline" onClick={() => setTesting(false)}>{t('model.cancel')}</Button>
            <Button disabled={trigger.isPending} onClick={() => trigger.mutate({ test: true, trigger: testInput })}><FlaskConical />{t('flows.test_run')}</Button>
          </>
        }
      >
        <div className="space-y-3">
          <p className="text-sm text-muted-foreground">{t('flows.test_hint')}</p>
          <FormRow label={t('flows.trigger_data')}><JsonField rows={12} value={testInput} onChange={setTestInput} /></FormRow>
        </div>
      </Dialog>

      <RunSheet id={run} onClose={() => { setRun(null); void qc.invalidateQueries({ queryKey: ['runs', key] }) }} />
    </div>
  )
}

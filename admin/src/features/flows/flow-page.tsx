import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { FlaskConical, History, Play, Plus, Save } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { FormRow } from '@/components/ui/input'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { api, ApiError } from '@/lib/api'
import { useMedia } from '@/lib/use-media'

import { useAccess } from '../access/use-access'
import { FlowCanvas, link, Palette, positionsOf, withPositions } from './flow-canvas'
import { JsonField } from './json-field'
import { nextId, TRIGGER_ID } from './layout'
import { NodeSheet } from './node-sheet'
import { RunLog } from './run-log'
import { RunSheet, useRun } from './run-sheet'
import { TriggerSheet } from './trigger-sheet'
import { type Flow, type FlowNode, type OpType, OPS, type RunSummary } from './types'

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
  const [showRuns, setShowRuns] = useState(() => localStorage.getItem('majan.flows.runs') === '1')
  useEffect(() => localStorage.setItem('majan.flows.runs', showRuns ? '1' : '0'), [showRuns])
  const [openRun, setOpenRun] = useState<number | null>(null)
  // Below 1536 px the palette steps aside while an inspector or the run log is open (see paletteShown).
  const roomy = useMedia('(min-width: 1536px)')
  const [focus, setFocus] = useState<{ id: string; n: number } | null>(null)
  const [selected, setSelected] = useState<string | null>(null)
  const [run, setRun] = useState<number | null>(null)
  const [testing, setTesting] = useState(false)
  const [testInput, setTestInput] = useState<unknown>({})
  const [palette, setPalette] = useState(() => localStorage.getItem('majan.flows.palette') !== '0')
  useEffect(() => localStorage.setItem('majan.flows.palette', palette ? '1' : '0'), [palette])
  const history = useHistory(null)
  const draft = history.flow
  const { data: access } = useAccess()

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
  // Step statuses of the open run (else the latest), painted on the canvas.
  const shown = useRun(openRun ?? runs.data?.[0]?.id ?? null)
  const stepStatus = Object.fromEntries((shown.data?.steps ?? []).map((s) => [s.node, s.status]))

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
      setShowRuns(true)
      setSelected(null)
      setOpenRun(r.data.run)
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

  const addStep = (op: OpType, at?: { x: number; y: number }, from?: { source: string; handle: string | null }) => {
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
    let next: Flow = withPositions({ ...draft, nodes, start: first ? id : draft.start }, positions)
    if (from) next = link(next, from.source, from.handle, id, () => null)
    history.set(next)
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
  const inspecting = !!selected
  const paletteShown = palette && (roomy || (!inspecting && !showRuns))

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
        <div className="ms-auto flex items-center gap-2">
          <Button
            variant={showRuns && !selected ? 'secondary' : 'ghost'}
            size="sm"
            aria-pressed={showRuns}
            onClick={() => {
              if (showRuns && !selected) {
                setShowRuns(false)
                setOpenRun(null)
              } else {
                setShowRuns(true)
                setSelected(null)
              }
            }}
          >
            <History />{t('flows.runs')}
            {!!runs.data?.length && <span className="rounded-full bg-muted px-1.5 text-[11px] tabular-nums text-muted-foreground">{runs.data.length}</span>}
          </Button>
          <span className="h-5 w-px bg-border" aria-hidden />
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

      <div className="flex min-h-0 flex-1">
          {paletteShown ? (
            <Palette onAdd={(op) => addStep(op)} onCollapse={() => setPalette(false)} />
          ) : (
            <div className="flex shrink-0 flex-col items-center border-e bg-sidebar p-1.5">
              <Button variant="ghost" size="icon" onClick={() => {
                setPalette(true)
                if (!roomy) {
                  setSelected(null)
                  setShowRuns(false)
                  setOpenRun(null)
                }
              }} aria-label={t('flows.show_palette')} title={t('flows.show_palette')}>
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
              focus={focus}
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
          {!inspecting && showRuns && (
            <RunLog
              runs={runs.data ?? []}
              loading={runs.isLoading}
              open={openRun}
              onOpen={setOpenRun}
              onDetails={setRun}
              onStep={(id) => setFocus((f) => ({ id, n: (f?.n ?? 0) + 1 }))}
              onClose={() => {
                setShowRuns(false)
                setOpenRun(null)
              }}
            />
          )}
        </div>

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

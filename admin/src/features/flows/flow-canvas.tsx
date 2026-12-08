import '@xyflow/react/dist/style.css'

import {
  Background, BackgroundVariant, type Connection, Controls, type Edge, type FinalConnectionState, Handle, MarkerType, MiniMap,
  type Node, type NodeProps, Panel, Position, ReactFlow, ReactFlowProvider, useNodesState, useReactFlow,
} from '@xyflow/react'
import { AlertTriangle, LayoutGrid, PanelLeftClose, Redo2, Search, Undo2, Zap } from 'lucide-react'
import { type CSSProperties, type DragEvent, useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { cn } from '@/lib/cn'

import { layout, targets, TRIGGER_ID } from './layout'
import { useBranchPrompt } from './branch-dialog'
import { StepPicker } from './step-picker'
import { type Flow, type FlowNode, OP_GROUPS, type OpType, OPS } from './types'

export const DRAG_MIME = 'application/x-majan-op'

type Pos = { x: number; y: number }

interface CardData extends Record<string, unknown> {
  kind: 'trigger' | 'step'
  title: string
  id: string
  summary: string
  op?: OpType
  node?: FlowNode
  issue?: string
  status?: string
  isStart?: boolean
}

const STATUS_COLOR: Record<string, string> = {
  ok: 'bg-success', matched: 'bg-success', not_matched: 'bg-warning', branch: 'bg-success', approved: 'bg-success',
  failed: 'bg-danger', rejected: 'bg-danger', waiting: 'bg-warning',
}

/** Output handles of a step, by operation. */
function outputs(node: FlowNode | undefined, kind: CardData['kind']): { id: string; label: string; tone: 'ok' | 'bad' | 'branch' | 'parallel' }[] {
  if (kind === 'trigger') return [{ id: 'start', label: '', tone: 'ok' }]
  if (!node) return []
  if (node.op === 'switch') {
    return [
      ...Object.keys(node.next?.branches ?? {}).map((k) => ({ id: `branch:${k}`, label: k, tone: 'branch' as const })),
      { id: 'default', label: '*', tone: 'branch' },
      { id: 'branch:+', label: '+', tone: 'branch' },
    ]
  }
  if (node.op === 'condition') return [{ id: 'success', label: '✓', tone: 'ok' }, { id: 'failure', label: '✗', tone: 'bad' }]
  if (node.op === 'wait_for_approval') return [{ id: 'success', label: '✓', tone: 'ok' }, { id: 'failure', label: '✗', tone: 'bad' }]
  if (node.op === 'parallel') return [{ id: 'parallel', label: '∥', tone: 'parallel' }, { id: 'success', label: '', tone: 'ok' }, { id: 'failure', label: '!', tone: 'bad' }]
  return [{ id: 'success', label: '', tone: 'ok' }, { id: 'failure', label: '!', tone: 'bad' }]
}

/** Accent per operation group, so a long flow reads at a glance. */
export const GROUP_TONE: Record<string, string> = {
  logic: 'var(--chart-1)', data: 'var(--chart-2)', integration: 'var(--chart-4)', timing: 'var(--chart-3)', flow: 'var(--chart-5)',
}

const HANDLE_TONE = { ok: '!bg-success', bad: '!bg-danger', branch: '!bg-primary', parallel: '!bg-chart-2' }

function StepCard({ data, selected }: NodeProps<Node<CardData>>) {
  const Icon = data.op ? OPS[data.op].icon : Zap
  const outs = outputs(data.node, data.kind)
  const tone = data.kind === 'trigger' ? 'var(--primary)' : GROUP_TONE[OPS[data.op!].group]
  return (
    <div
      style={{ '--tone': tone } as CSSProperties}
      className={cn(
        'group relative w-64 rounded-xl border bg-card text-card-foreground shadow-[0_1px_2px_rgb(0_0_0/0.06),0_4px_12px_-4px_rgb(0_0_0/0.08)] transition-[box-shadow,border-color]',
        'hover:border-[color-mix(in_oklch,var(--tone)_45%,var(--border))]',
        selected && 'border-[var(--tone)] shadow-[0_0_0_3px_color-mix(in_oklch,var(--tone)_22%,transparent)]',
        data.issue && !selected && 'border-warning',
      )}
    >
      {/* The operation's colour runs along the top edge. */}
      <span className="absolute inset-x-3 top-0 h-[3px] rounded-b-full bg-[var(--tone)]" aria-hidden />
      {data.kind === 'step' && <Handle type="target" position={Position.Top} className="!size-3 !border-2 !border-card !bg-muted-foreground" />}
      <div className="flex items-center gap-3 px-3.5 pt-3.5 pb-3">
        <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-[color-mix(in_oklch,var(--tone)_14%,transparent)] text-[var(--tone)]">
          <Icon className="size-[18px]" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <p className="truncate text-sm font-semibold">{data.title}</p>
            {data.isStart && <span className="rounded bg-primary/15 px-1 text-[10px] font-medium text-primary">START</span>}
            {data.status && <span title={data.status} className={cn('ms-auto size-2.5 shrink-0 rounded-full ring-2 ring-card', STATUS_COLOR[data.status] ?? 'bg-muted-foreground')} />}
          </div>
          <p className="truncate font-mono text-[11px] text-muted-foreground">{data.id}</p>
        </div>
      </div>
      {data.summary && <p className="mx-3.5 mb-3 truncate rounded-md bg-muted/60 px-2 py-1 font-mono text-[11px] text-muted-foreground" title={data.summary}>{data.summary}</p>}
      {data.issue && (
        <p className="flex items-center gap-1.5 rounded-b-xl border-t border-warning/40 bg-warning/12 px-3.5 py-1.5 text-[11px]"><AlertTriangle className="size-3 shrink-0" />{data.issue}</p>
      )}
      {outs.map((h, i) => {
        const left = `${((i + 1) / (outs.length + 1)) * 100}%`
        return (
          <div key={h.id}>
            <Handle id={h.id} type="source" position={Position.Bottom} style={{ left }} className={cn('!size-3 !border-2 !border-card', HANDLE_TONE[h.tone])} />
            {h.label && (
              <span className="pointer-events-none absolute -bottom-5 -translate-x-1/2 font-mono text-[10px] text-muted-foreground" style={{ left }}>{h.label}</span>
            )}
          </div>
        )
      })}
    </div>
  )
}

const nodeTypes = { card: StepCard }

/** One-line description of what a step does, shown on its card. */
function summarize(n: FlowNode): string {
  const s = (k: string) => (typeof n[k] === 'string' ? (n[k] as string) : '')
  switch (n.op) {
    case 'condition': return JSON.stringify(n.filter).slice(0, 80)
    case 'switch': return s('value')
    case 'read_items': case 'create_item': case 'update_items': case 'delete_items': return s('collection') || '—'
    case 'request': return `${s('method')} ${s('url')}`
    case 'send_sms': case 'send_email': case 'send_whatsapp': return `→ ${s('to')}`
    case 'notify': return typeof n.admins === 'string' ? `→ ${n.admins}` : `→ ${JSON.stringify(n.admins).slice(0, 60)}`
    case 'ai': return s('prompt').slice(0, 80)
    case 'delay': return s('duration')
    case 'set_variable': return `$vars.${s('name')}`
    case 'script': return s('source').split('\n').find((l) => l.trim())?.trim().slice(0, 80) ?? ''
    case 'plugin': return `${s('plugin')}.${s('operation')}`
    case 'run_flow': return s('flow')
    case 'for_each': return `${s('body_flow')} ×${String(n.concurrency ?? 1)}`
    case 'parallel': return ((n.branches as string[]) ?? []).join(' ∥ ')
    case 'throw': return s('message')
    case 'log': return s('message')
    default: return ''
  }
}

/** Problems the server would reject, or that would fail at run time. */
function issueOf(n: FlowNode, flowIds: string[], t: (k: string) => string): string | undefined {
  const needCollection = ['read_items', 'create_item', 'update_items', 'delete_items'].includes(n.op)
  if (needCollection && !n.collection) return t('flows.issue_collection')
  if (n.op === 'request' && !/^https?:\/\/[^/]+/.test(String(n.url ?? ''))) return t('flows.issue_url')
  if ((n.op === 'run_flow' && !flowIds.includes(String(n.flow))) || (n.op === 'for_each' && !flowIds.includes(String(n.body_flow)))) return t('flows.issue_flow')
  if ((n.op === 'send_email' || n.op === 'send_whatsapp') && !String(n.to ?? '').trim()) return t('flows.issue_to')
  if (n.op === 'send_email' && !String(n.subject ?? '').trim()) return t('flows.issue_subject')
  if (n.op === 'send_whatsapp' && !/^[A-Za-z0-9_]+$/.test(String(n.template ?? ''))) return t('flows.issue_template')
  if (n.op === 'script' && !String(n.source ?? '').trim()) return t('flows.issue_script')
  if (n.op === 'plugin' && (!n.plugin || !n.operation)) return t('flows.issue_plugin')
  if ((n.op === 'notify' && !String(n.message ?? '').trim()) || (n.op === 'ai' && !String(n.prompt ?? '').trim())) return t('flows.issue_message')
  if (n.op === 'notify' && n.link && !/^\/(?!\/)/.test(String(n.link))) return t('flows.issue_link')
  if (n.op === 'parallel' && !((n.branches as string[]) ?? []).length) return t('flows.issue_branches')
  return undefined
}

function reachable(flow: Flow): Set<string> {
  const seen = new Set<string>()
  const todo = [flow.start]
  while (todo.length) {
    const id = todo.pop()!
    if (seen.has(id) || !flow.nodes[id]) continue
    seen.add(id)
    for (const tg of targets(flow.nodes[id])) todo.push(tg.to)
  }
  return seen
}

/** True when linking `from` → `to` would create a cycle. */
function wouldCycle(flow: Flow, from: string, to: string): boolean {
  const seen = new Set<string>()
  const todo = [to]
  while (todo.length) {
    const id = todo.pop()!
    if (id === from) return true
    if (seen.has(id) || !flow.nodes[id]) continue
    seen.add(id)
    for (const tg of targets(flow.nodes[id])) todo.push(tg.to)
  }
  return false
}

export function positionsOf(flow: Flow): Record<string, Pos> {
  const saved = ((flow.ui as { positions?: Record<string, Pos> } | undefined)?.positions) ?? {}
  const auto = layout(flow)
  const out: Record<string, Pos> = {}
  for (const id of [TRIGGER_ID, ...Object.keys(flow.nodes)]) out[id] = saved[id] ?? auto[id] ?? { x: 0, y: 0 }
  return out
}

export const withPositions = (flow: Flow, positions: Record<string, Pos>): Flow => ({ ...flow, ui: { ...(flow.ui as object), positions } })

/** Updates `flow` for a new link from a source handle. */
export function link(flow: Flow, source: string, handle: string | null, target: string, askBranch: () => string | null): Flow {
  if (source === TRIGGER_ID) return { ...flow, start: target }
  const node = flow.nodes[source]
  if (!node) return flow
  const next = { ...node.next }
  let extra: Partial<FlowNode> = {}
  if (handle === 'failure') next.failure = target
  else if (handle === 'default') next.default = target
  else if (handle === 'parallel') extra = { branches: [...new Set([...((node.branches as string[]) ?? []), target])] }
  else if (handle?.startsWith('branch:')) {
    const key = handle === 'branch:+' ? askBranch() : handle.slice(7)
    if (!key) return flow
    next.branches = { ...next.branches, [key]: target }
  } else next.success = target
  return { ...flow, nodes: { ...flow.nodes, [source]: { ...node, ...extra, next } as FlowNode } }
}

/** Removes the link drawn by an edge. */
export function unlink(flow: Flow, source: string, handle: string, target: string): Flow {
  if (source === TRIGGER_ID) return flow
  const node = flow.nodes[source]
  if (!node) return flow
  const next = { ...node.next }
  let extra: Partial<FlowNode> = {}
  if (handle === 'failure') next.failure = null
  else if (handle === 'default') next.default = null
  else if (handle === 'parallel') extra = { branches: ((node.branches as string[]) ?? []).filter((b) => b !== target) }
  else if (handle.startsWith('branch:')) next.branches = Object.fromEntries(Object.entries(next.branches ?? {}).filter(([k]) => k !== handle.slice(7)))
  else next.success = null
  return { ...flow, nodes: { ...flow.nodes, [source]: { ...node, ...extra, next } as FlowNode } }
}

interface CanvasProps {
  flow: Flow
  flowIds: string[]
  selected: string | null
  stepStatus: Record<string, string>
  /** Centers the view on a step; `n` changes on every request. */
  focus?: { id: string; n: number } | null
  canUndo: boolean
  canRedo: boolean
  onChange: (f: Flow) => void
  onSelect: (id: string | null) => void
  onAdd: (op: OpType, at?: Pos, from?: { source: string; handle: string | null }) => void
  onDelete: (id: string) => void
  onUndo: () => void
  onRedo: () => void
}

function Canvas(p: CanvasProps) {
  const { t } = useTranslation()
  const rf = useReactFlow()
  const { flow } = p
  const reach = useMemo(() => reachable(flow), [flow])

  const buildNodes = useCallback((): Node<CardData>[] => {
    const pos = positionsOf(flow)
    const tr = flow.trigger
    return [
      {
        id: TRIGGER_ID, type: 'card', position: pos[TRIGGER_ID], selected: p.selected === TRIGGER_ID, deletable: false,
        data: {
          kind: 'trigger', id: tr.type, title: t(`flows.triggers.${tr.type}`),
          summary: tr.type === 'schedule' ? tr.cron : tr.type === 'event' ? `${tr.actions.join('/')} · ${tr.collections.join(', ') || '—'}${tr.blocking ? ' · blocking' : ''}` : '',
        },
      },
      ...Object.entries(flow.nodes).map(([id, n]) => ({
        id, type: 'card', position: pos[id], selected: p.selected === id,
        data: {
          kind: 'step' as const, id, op: n.op, node: n, title: t(`flows.ops.${n.op}`), summary: summarize(n),
          isStart: id === flow.start, status: p.stepStatus[id],
          issue: !reach.has(id) ? t('flows.issue_unreachable') : issueOf(n, p.flowIds, t),
        },
      })),
    ]
  }, [flow, p.selected, p.stepStatus, p.flowIds, reach, t])

  // Local copy so dragging is smooth; committed to the flow on drag stop.
  const [nodes, setNodes, onNodesChange] = useNodesState<Node<CardData>>(buildNodes())
  useEffect(() => setNodes(buildNodes()), [buildNodes, setNodes])

  const edges = useMemo<Edge[]>(() => {
    const color = { success: 'var(--success)', failure: 'var(--danger)', branch: 'var(--primary)', parallel: 'var(--chart-2)' }
    const list: Edge[] = flow.nodes[flow.start]
      ? [{ id: `${TRIGGER_ID}|start|${flow.start}`, type: 'smoothstep', source: TRIGGER_ID, sourceHandle: 'start', target: flow.start, animated: true, deletable: false, style: { strokeWidth: 2, stroke: 'var(--primary)' } }]
      : []
    for (const [id, n] of Object.entries(flow.nodes)) {
      for (const tg of targets(n)) {
        if (!flow.nodes[tg.to]) continue
        const handle = tg.kind === 'branch' ? (tg.label === '*' ? 'default' : `branch:${tg.label}`) : tg.kind
        const c = color[tg.kind]
        list.push({
          id: `${id}|${handle}|${tg.to}`, source: id, sourceHandle: handle, target: tg.to, label: tg.kind === 'branch' ? tg.label : undefined,
          type: 'smoothstep',
          style: { stroke: c, strokeWidth: 2, strokeDasharray: tg.kind === 'parallel' ? '6 4' : undefined },
          markerEnd: { type: MarkerType.ArrowClosed, color: c },
          labelStyle: { fontFamily: 'monospace', fontSize: 11 },
        })
      }
    }
    return list
  }, [flow])

  const commitPositions = () => {
    const positions = Object.fromEntries(nodes.map((n) => [n.id, { x: Math.round(n.position.x), y: Math.round(n.position.y) }]))
    p.onChange(withPositions(flow, positions))
  }

  const [branchDialog, askBranch] = useBranchPrompt()
  // A switch's "+" output names its branch first; null means cancelled.
  const resolveHandle = async (source: string, handle: string | null) => {
    if (handle !== 'branch:+') return handle
    const value = await askBranch(Object.keys(flow.nodes[source]?.next?.branches ?? {}))
    return value ? `branch:${value}` : null
  }

  const onConnect = async (c: Connection) => {
    if (!c.source || !c.target) return
    const handle = await resolveHandle(c.source, c.sourceHandle ?? null)
    if (c.sourceHandle === 'branch:+' && !handle) return
    p.onChange(link(flow, c.source, handle, c.target, () => null))
  }

  const isValidConnection = (c: Connection | Edge) =>
    !!c.target && c.target !== TRIGGER_ID && c.source !== c.target && (c.source === TRIGGER_ID || !wouldCycle(flow, c.source, c.target))

  // A link dropped on empty canvas opens the step chooser there; the new step is linked from that output.
  const [pending, setPending] = useState<{ screen: Pos; at: Pos; source: string; handle: string | null } | null>(null)
  const onConnectEnd = (e: MouseEvent | TouchEvent, s: FinalConnectionState) => {
    if (s.isValid || s.toNode || !s.fromNode || s.fromHandle?.type !== 'source') return
    // On touch the event target is where the touch began, so look up what lies under the release point.
    const pt = 'changedTouches' in e ? e.changedTouches[0] : e
    if (!pt || !document.elementFromPoint(pt.clientX, pt.clientY)?.classList.contains('react-flow__pane')) return
    setPending({
      screen: { x: pt.clientX, y: pt.clientY },
      at: rf.screenToFlowPosition({ x: pt.clientX - 120, y: pt.clientY }),
      source: s.fromNode.id,
      handle: s.fromHandle.id ?? null,
    })
  }

  useEffect(() => {
    if (!p.focus) return
    const n = rf.getNode(p.focus.id)
    if (n) void rf.fitView({ nodes: [n], maxZoom: 1, duration: 300, padding: 1.5 })
  }, [p.focus, rf])

  const onDrop = (e: DragEvent) => {
    e.preventDefault()
    const op = e.dataTransfer.getData(DRAG_MIME) as OpType
    if (!op || !OPS[op]) return
    p.onAdd(op, rf.screenToFlowPosition({ x: e.clientX - 120, y: e.clientY - 30 }))
  }

  return (
    <ReactFlow
      nodes={nodes}
      edges={edges}
      nodeTypes={nodeTypes}
      onNodesChange={onNodesChange}
      onNodeDragStop={commitPositions}
      onConnect={onConnect}
      onConnectEnd={onConnectEnd}
      isValidConnection={isValidConnection}
      onEdgesDelete={(es) => {
        let f = flow
        for (const e of es) f = unlink(f, e.source, e.sourceHandle ?? 'success', e.target)
        p.onChange(f)
      }}
      onNodesDelete={(ns) => ns.forEach((n) => n.id !== TRIGGER_ID && p.onDelete(n.id))}
      onNodeClick={(_, n) => p.onSelect(n.id)}
      onPaneClick={() => p.onSelect(null)}
      onDragOver={(e) => {
        e.preventDefault()
        e.dataTransfer.dropEffect = 'move'
      }}
      onDrop={onDrop}
      deleteKeyCode={['Delete', 'Backspace']}
      fitView
      fitViewOptions={{ padding: 0.25, maxZoom: 1 }}
      minZoom={0.2}
      snapToGrid
      snapGrid={[10, 10]}
      proOptions={{ hideAttribution: true }}
    >
      <Background variant={BackgroundVariant.Dots} gap={18} size={1.2} />
      <MiniMap pannable zoomable className="!hidden !rounded-lg !border !bg-card 2xl:!block" maskColor="color-mix(in oklch, var(--muted) 60%, transparent)" nodeColor={(n) => (n.id === TRIGGER_ID ? 'var(--primary)' : 'var(--muted-foreground)')} />
      <Controls showInteractive={false} className="!rounded-lg !border !shadow-sm" />
      <Panel position="top-right" className="flex gap-1.5">
        <Button variant="outline" size="icon" disabled={!p.canUndo} onClick={p.onUndo} title={`${t('flows.undo')} (Ctrl+Z)`}><Undo2 /></Button>
        <Button variant="outline" size="icon" disabled={!p.canRedo} onClick={p.onRedo} title={`${t('flows.redo')} (Ctrl+Shift+Z)`}><Redo2 /></Button>
        <Button
          variant="outline"
          size="icon"
          title={t('flows.auto_layout')}
          onClick={() => {
            p.onChange(withPositions(flow, layout(flow)))
            setTimeout(() => rf.fitView({ padding: 0.25, maxZoom: 1, duration: 300 }), 50)
          }}
        >
          <LayoutGrid />
        </Button>
      </Panel>
      {pending && (
        <StepPicker
          at={pending.screen}
          onClose={() => setPending(null)}
          onPick={async (op) => {
            setPending(null)
            const handle = await resolveHandle(pending.source, pending.handle)
            if (pending.handle === 'branch:+' && !handle) return
            p.onAdd(op, pending.at, { source: pending.source, handle })
          }}
        />
      )}
      {branchDialog}
    </ReactFlow>
  )
}

/** Operation palette: drag onto the canvas, or click to add after the selected step. */
export function Palette({ onAdd, onCollapse }: { onAdd: (op: OpType) => void; onCollapse: () => void }) {
  const { t } = useTranslation()
  const [q, setQ] = useState('')
  const s = q.trim().toLowerCase()
  const match = (o: OpType) => !s || o.includes(s) || t(`flows.ops.${o}`).toLowerCase().includes(s)
  return (
    <aside className="flex w-60 shrink-0 flex-col border-e bg-sidebar">
      <div className="flex items-center gap-1 p-2">
        <label className="flex h-8 min-w-0 flex-1 items-center gap-2 rounded-md border bg-background px-2 text-sm focus-within:ring-2 focus-within:ring-ring">
          <Search className="size-3.5 shrink-0 text-muted-foreground" />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('flows.find_step')} className="min-w-0 flex-1 bg-transparent outline-none placeholder:text-muted-foreground" />
        </label>
        <Button variant="ghost" size="icon" onClick={onCollapse} aria-label={t('flows.hide_palette')} title={t('flows.hide_palette')}>
          <PanelLeftClose className="rtl:-scale-x-100" />
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-3">
        {OP_GROUPS.map((g) => {
          const ops = (Object.keys(OPS) as OpType[]).filter((o) => OPS[o].group === g && match(o))
          if (!ops.length) return null
          return (
            <section key={g} className="mt-3">
              <h3 className="mb-1 flex items-center gap-2 px-1.5 text-xs font-medium text-muted-foreground">
                <span className="size-2 rounded-full" style={{ background: GROUP_TONE[g] }} aria-hidden />
                {t(`flows.groups.${g}`)}
              </h3>
              <div className="space-y-0.5">
                {ops.map((o) => {
                  const Icon = OPS[o].icon
                  return (
                    <button
                      key={o}
                      type="button"
                      draggable
                      onDragStart={(e) => {
                        e.dataTransfer.setData(DRAG_MIME, o)
                        e.dataTransfer.effectAllowed = 'move'
                      }}
                      onClick={() => onAdd(o)}
                      title={t(`flows.op_hints.${o}`)}
                      className="flex w-full cursor-grab items-center gap-2.5 rounded-md px-2 py-1.5 text-start text-sm transition-colors hover:bg-muted active:cursor-grabbing"
                    >
                      <span className="grid size-6 shrink-0 place-items-center rounded-md" style={{ background: `color-mix(in oklch, ${GROUP_TONE[g]} 14%, transparent)`, color: GROUP_TONE[g] }}>
                        <Icon className="size-3.5" />
                      </span>
                      <span className="truncate">{t(`flows.ops.${o}`)}</span>
                    </button>
                  )
                })}
              </div>
            </section>
          )
        })}
      </div>
      <p className="border-t p-3 text-xs leading-5 text-muted-foreground">{t('flows.palette_hint')}</p>
    </aside>
  )
}

export function FlowCanvas(props: CanvasProps) {
  return (
    <div className="majan-flow relative h-full" dir="ltr">
      <ReactFlowProvider>
        <Canvas {...props} />
      </ReactFlowProvider>
    </div>
  )
}

import type { Flow } from './types'

export const TRIGGER_ID = '__trigger__'

export function targets(node: Flow['nodes'][string]): { to: string; kind: 'success' | 'failure' | 'branch' | 'parallel'; label?: string }[] {
  const out: { to: string; kind: 'success' | 'failure' | 'branch' | 'parallel'; label?: string }[] = []
  const n = node.next ?? {}
  if (n.success) out.push({ to: n.success, kind: 'success' })
  if (n.failure) out.push({ to: n.failure, kind: 'failure' })
  for (const [k, v] of Object.entries(n.branches ?? {})) out.push({ to: v, kind: 'branch', label: k })
  if (n.default) out.push({ to: n.default, kind: 'branch', label: '*' })
  if (node.op === 'parallel') for (const b of (node.branches as string[]) ?? []) out.push({ to: b, kind: 'parallel' })
  return out
}

/** Layered layout: each node sits one row below its deepest parent (the graph is a DAG). */
export function layout(flow: Flow, width = 260, height = 120): Record<string, { x: number; y: number }> {
  const depth: Record<string, number> = { [flow.start]: 1 }
  const ids = Object.keys(flow.nodes)
  // Longest-path relaxation; bounded by the node count because cycles are rejected on save.
  for (let round = 0; round < ids.length; round++) {
    let changed = false
    for (const id of ids) {
      if (depth[id] === undefined) continue
      for (const t of targets(flow.nodes[id])) {
        if (flow.nodes[t.to] && (depth[t.to] ?? 0) < depth[id] + 1) {
          depth[t.to] = depth[id] + 1
          changed = true
        }
      }
    }
    if (!changed) break
  }
  let orphanRow = Math.max(1, ...Object.values(depth)) + 1
  for (const id of ids) if (depth[id] === undefined) depth[id] = orphanRow++
  const rows: Record<number, string[]> = {}
  for (const id of ids) (rows[depth[id]] ??= []).push(id)
  const pos: Record<string, { x: number; y: number }> = { [TRIGGER_ID]: { x: 0, y: 0 } }
  for (const [row, list] of Object.entries(rows)) {
    list.forEach((id, i) => {
      pos[id] = { x: (i - (list.length - 1) / 2) * width, y: Number(row) * height }
    })
  }
  return pos
}

export function nextId(flow: Flow, op: string) {
  let i = 1
  while (flow.nodes[`${op}_${i}`]) i++
  return `${op}_${i}`
}

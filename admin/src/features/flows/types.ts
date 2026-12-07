import {
  Ban, Bell, Clock, FileEdit, FilePlus2, FileSearch, FileX2, GitBranch, Globe, Hand, Layers, Mail, MessageCircle, Puzzle, Repeat, ScrollText, Shuffle,
  Smartphone, Sparkles, SquareCode, SquareFunction, Variable, Workflow, type LucideIcon,
} from 'lucide-react'

export type OpType =
  | 'condition' | 'switch' | 'read_items' | 'create_item' | 'update_items' | 'delete_items' | 'request' | 'transform'
  | 'set_variable' | 'script' | 'plugin' | 'log' | 'throw' | 'send_sms' | 'send_email' | 'send_whatsapp' | 'notify' | 'ai' | 'delay' | 'wait_for_approval' | 'run_flow' | 'for_each' | 'parallel'

export type Operation = { op: OpType } & Record<string, unknown>

export interface Edges {
  success?: string | null
  failure?: string | null
  branches?: Record<string, string>
  default?: string | null
}

export interface FlowNode extends Operation {
  next?: Edges
  retry?: { attempts: number; backoff_ms: number }
  timeout_ms?: number | null
}

export type Trigger =
  | { type: 'event'; collections: string[]; actions: string[]; blocking?: boolean }
  | { type: 'schedule'; cron: string; timezone?: string }
  | { type: 'webhook'; require_signature?: boolean }
  | { type: 'manual'; collections: string[]; confirm?: boolean }
  | { type: 'flow' }

export interface Flow {
  id: string
  name: string
  active: boolean
  version: number
  trigger: Trigger
  start: string
  nodes: Record<string, FlowNode>
  run_as?: 'trigger' | 'flow_policy'
  policy?: string | null
  concurrency?: number
  /** Editor-only data such as node positions. */
  ui?: { positions?: Record<string, { x: number; y: number }> } | null
}

export interface StepLog {
  node: string
  status: string
  output: unknown
  error?: string | null
  attempt: number
  ms: number
  at: number
}

export interface RunSummary {
  id: number
  flow_version: number
  status: 'running' | 'waiting' | 'done' | 'failed'
  waiting_for: string | null
  resume_at: string | null
  current_node: string | null
  error: string | null
  created_at: string
  updated_at: string
  step_count: number
}

export interface RunDetail extends Omit<RunSummary, 'step_count'> {
  flow_key: string
  context: Record<string, unknown>
  steps: StepLog[]
  output: unknown
}

export interface OpMeta {
  icon: LucideIcon
  group: 'logic' | 'data' | 'integration' | 'timing' | 'flow'
  defaults: Record<string, unknown>
}

export const OPS: Record<OpType, OpMeta> = {
  condition: { icon: GitBranch, group: 'logic', defaults: { filter: { '$trigger': { payload: { status: { _eq: 'paid' } } } } } },
  switch: { icon: Shuffle, group: 'logic', defaults: { value: '{{ $trigger.payload.status }}' } },
  transform: { icon: SquareFunction, group: 'logic', defaults: { value: { total: '{{ $trigger.payload.total }}' } } },
  set_variable: { icon: Variable, group: 'logic', defaults: { name: 'payload', value: '{{ $trigger.payload }}' } },
  script: {
    icon: SquareCode,
    group: 'logic',
    defaults: { language: 'javascript', source: 'const order = input.$trigger.payload\nreturn { total: order.qty * order.price }' },
  },
  plugin: { icon: Puzzle, group: 'logic', defaults: { plugin: '', operation: '', input: {} } },
  throw: { icon: Ban, group: 'logic', defaults: { message: 'Not allowed', status: 400 } },
  read_items: { icon: FileSearch, group: 'data', defaults: { collection: '', query: { limit: 10 } } },
  create_item: { icon: FilePlus2, group: 'data', defaults: { collection: '', payload: {} } },
  update_items: { icon: FileEdit, group: 'data', defaults: { collection: '', filter: { id: { _eq: '{{ $trigger.key }}' } }, payload: {} } },
  delete_items: { icon: FileX2, group: 'data', defaults: { collection: '', filter: { id: { _eq: '{{ $trigger.key }}' } } } },
  request: { icon: Globe, group: 'integration', defaults: { method: 'POST', url: 'https://', headers: {}, body: { event: '{{ $trigger.event }}' } } },
  send_sms: { icon: Smartphone, group: 'integration', defaults: { to: '{{ $trigger.payload.phone }}', body: '' } },
  send_email: { icon: Mail, group: 'integration', defaults: { to: '{{ $trigger.payload.email }}', subject: '', body: '' } },
  send_whatsapp: { icon: MessageCircle, group: 'integration', defaults: { to: '{{ $trigger.payload.phone }}', template: '', params: [] } },
  notify: { icon: Bell, group: 'integration', defaults: { admins: 'super', title: '', message: '', link: '' } },
  ai: { icon: Sparkles, group: 'integration', defaults: { prompt: '', system: '', json: false, schema: null } },
  log: { icon: ScrollText, group: 'integration', defaults: { message: '{{ $trigger.key }}' } },
  delay: { icon: Clock, group: 'timing', defaults: { duration: '10m' } },
  wait_for_approval: { icon: Hand, group: 'timing', defaults: { policy: 'administrator', message: '' } },
  run_flow: { icon: Workflow, group: 'flow', defaults: { flow: '', payload: '{{ $trigger.payload }}' } },
  for_each: { icon: Repeat, group: 'flow', defaults: { items: '{{ $last }}', body_flow: '', concurrency: 3 } },
  parallel: { icon: Layers, group: 'flow', defaults: { branches: [] } },
}

export const OP_GROUPS: OpMeta['group'][] = ['logic', 'data', 'integration', 'timing', 'flow']


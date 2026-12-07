export type Method = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE'
export type InputType = 'string' | 'integer' | 'number' | 'boolean' | 'phone' | 'email' | 'object' | 'array'

export interface InputField {
  type: InputType
  required?: boolean
  min?: number | null
  max?: number | null
  one_of?: unknown[]
  default?: unknown
}

export type EndpointAuth =
  | { type: 'public' }
  | { type: 'app_user' }
  | { type: 'admin' }
  | { type: 'api_key' }
  | { type: 'policies'; any_of: string[] }

export type Handler =
  | { type: 'flow'; flow: string }
  | { type: 'query'; collection: string; query: unknown }
  | { type: 'aggregate'; query: unknown }
  | { type: 'rust'; name: string }
  | { type: 'plugin'; plugin: string; operation: string }

export interface Endpoint {
  id: string
  method: Method
  path: string
  auth: EndpointAuth
  input: Record<string, InputField>
  handler: Handler
  rate_limit?: { per_minute: number; by?: string } | null
  cache_seconds?: number | null
  response?: unknown
  description?: Record<string, string>
}

export interface ApiKey {
  id: number
  name: string
  prefix: string
  policy_key: string
  active: boolean
  mcp: boolean
  mcp_read_only: boolean
  expires_at: string | null
  last_used_at: string | null
  created_at: string
}

export const METHOD_TONE: Record<Method, string> = {
  GET: 'bg-success/15 text-success',
  POST: 'bg-accent text-accent-foreground',
  PUT: 'bg-warning/20 text-foreground',
  PATCH: 'bg-warning/20 text-foreground',
  DELETE: 'bg-danger/15 text-danger',
}

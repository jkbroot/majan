/**
 * @majan/plugin-sdk: write Majan plugins in JavaScript.
 *
 * A plugin is a set of named operations. Each operation declares its input
 * contract and a `run(input)` function. `buildManifest` turns the definition
 * into the JSON manifest the server installs: the function's own source text
 * becomes the operation code, so `run` must be self-contained (no imports, no
 * variables from outside the function). On the server the code runs in the
 * flow script sandbox: no network, files, environment, real clock or data
 * access, and only the validated input.
 *
 * A plugin may also carry panel extensions (`panel`): field interfaces,
 * layouts and modules that run in sandboxed frames in the admin panel. See
 * `./panel.ts` and the `@majan/plugin-sdk/panel` types.
 */
import { runInNewContext } from 'node:vm'

import { buildPanel, type ManifestPanel, type PanelDefinition } from './panel.js'

export * from './panel.js'
export * from './marketplace.js'

export const FORMAT = 1
export const MAX_OPERATIONS = 50
export const MAX_SOURCE_BYTES = 64 * 1024
export const MAX_TOTAL_SOURCE_BYTES = 512 * 1024
export const MAX_INPUT_FIELDS = 50
export const MAX_TIMEOUT_MS = 10_000
export const DEFAULT_TIMEOUT_MS = 2_000

export type InputType = 'string' | 'integer' | 'number' | 'boolean' | 'phone' | 'email' | 'object' | 'array'
export type Localized = Record<string, string>

export interface InputField {
  type: InputType
  required?: boolean
  /** Minimum value, text length or list length. */
  min?: number
  max?: number
  one_of?: unknown[]
  default?: unknown
}

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }

export interface OperationDefinition<I = Record<string, unknown>, O = unknown> {
  label?: Localized
  description?: Localized
  input?: Record<string, InputField>
  /** Wall-clock budget on the server (1-10000 ms, default 2000). */
  timeout_ms?: number
  /** Self-contained: it may use only `input` and standard JavaScript. */
  run: (input: I) => O
}

export interface PluginDefinition {
  id: string
  /** `major.minor.patch`. */
  version: string
  name?: Localized
  description?: Localized
  author?: string
  /** May be empty or left out when the plugin has panel extensions. */
  operations?: Record<string, OperationDefinition<any, any>>
  /** Panel extensions: interfaces, layouts and modules. */
  panel?: PanelDefinition
}

export interface ManifestOperation {
  label: Localized
  description: Localized
  input: Record<string, InputField>
  language: 'javascript'
  source: string
  timeout_ms?: number
}

export interface Manifest {
  format: number
  id: string
  version: string
  name: Localized
  description: Localized
  author?: string
  operations: Record<string, ManifestOperation>
  panel?: ManifestPanel
}

export interface BuildOptions {
  /**
   * Directory that panel `file` sources are read from. The CLI passes the
   * plugin file's directory.
   */
  root?: string
}

export class PluginError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'PluginError'
  }
}

const IDENT = /^[a-z][a-z0-9_]{0,62}$/
const INPUT_TYPES: InputType[] = ['string', 'integer', 'number', 'boolean', 'phone', 'email', 'object', 'array']

/** Identity helper that gives editors the types. */
export function definePlugin<T extends PluginDefinition>(plugin: T): T {
  return plugin
}

/** Identity helper that types `run`'s input. */
export function operation<I = Record<string, unknown>, O = unknown>(op: OperationDefinition<I, O>): OperationDefinition<I, O> {
  return op
}

/**
 * The operation code the server runs: a function body where `input` is the
 * validated input and `return` gives the result.
 */
export function functionSource(fn: (...args: any[]) => unknown, name = 'run'): string {
  if (typeof fn !== 'function') throw new PluginError(`operation \`${name}\`: run must be a function`)
  let text = Function.prototype.toString.call(fn).trim()
  if (text.includes('[native code]')) throw new PluginError(`operation \`${name}\`: run cannot be a bound or built-in function`)
  if (/^async\b/.test(text) || /^function\s*\*/.test(text) || /^\*/.test(text)) {
    throw new PluginError(`operation \`${name}\`: run must be a plain synchronous function (no async or generators)`)
  }
  if (/^class\b/.test(text)) throw new PluginError(`operation \`${name}\`: run cannot be a class`)
  const isArrow = /^(\([^)]*\)|[A-Za-z_$][\w$]*)\s*=>/.test(text)
  if (!isArrow && !/^function\b/.test(text)) {
    // Method shorthand: `run(input) { ... }`.
    if (!/^[A-Za-z_$][\w$]*\s*\(/.test(text)) throw new PluginError(`operation \`${name}\`: cannot read the source of run`)
    text = `function ${text}`
  }
  return `return (${text})(input);`
}

function checkLocalized(where: string, m: unknown): Localized {
  if (m === undefined) return {}
  if (typeof m !== 'object' || m === null || Array.isArray(m)) throw new PluginError(`${where} must be an object of locale → text`)
  for (const [k, v] of Object.entries(m)) {
    if (typeof v !== 'string') throw new PluginError(`${where}.${k} must be text`)
    if ([...v].length > 500) throw new PluginError(`${where}.${k} is longer than 500 characters`)
  }
  return m as Localized
}

function checkInput(where: string, input: unknown): Record<string, InputField> {
  if (input === undefined) return {}
  if (typeof input !== 'object' || input === null || Array.isArray(input)) throw new PluginError(`${where}.input must be an object`)
  const entries = Object.entries(input as Record<string, InputField>)
  if (entries.length > MAX_INPUT_FIELDS) throw new PluginError(`${where} declares more than ${MAX_INPUT_FIELDS} inputs`)
  for (const [k, f] of entries) {
    if (!IDENT.test(k)) throw new PluginError(`${where}: input name \`${k}\` must be lower_snake_case`)
    if (!f || !INPUT_TYPES.includes(f.type)) throw new PluginError(`${where}: input \`${k}\` needs a type (${INPUT_TYPES.join(', ')})`)
  }
  return input as Record<string, InputField>
}

/** Checks a definition and builds the manifest installed on the server. */
export function buildManifest(def: PluginDefinition, options: BuildOptions = {}): Manifest {
  if (!def || typeof def !== 'object') throw new PluginError('the plugin module must export a plugin definition')
  if (!IDENT.test(def.id ?? '') || def.id.startsWith('majan_')) {
    throw new PluginError('id must be lower_snake_case, up to 63 characters, and not start with majan_')
  }
  if (!/^\d{1,6}\.\d{1,6}\.\d{1,6}$/.test(def.version ?? '')) throw new PluginError('version must look like 1.2.3')
  const ops = Object.entries(def.operations ?? {})
  const panel =
    def.panel === undefined ? undefined : buildPanel(def.panel, { root: options.root, fail: (m) => new PluginError(m) })
  if (ops.length === 0 && !panel) throw new PluginError('a plugin needs at least one operation or panel extension')
  if (ops.length > MAX_OPERATIONS) throw new PluginError(`a plugin may hold at most ${MAX_OPERATIONS} operations`)
  const operations: Record<string, ManifestOperation> = {}
  let total = 0
  for (const [name, op] of ops) {
    const where = `operation \`${name}\``
    if (!IDENT.test(name)) throw new PluginError(`${where}: names must be lower_snake_case`)
    const source = functionSource(op.run, name)
    const bytes = Buffer.byteLength(source)
    if (bytes > MAX_SOURCE_BYTES) throw new PluginError(`${where}: source is larger than ${MAX_SOURCE_BYTES} bytes`)
    total += bytes
    if (op.timeout_ms !== undefined && (!Number.isInteger(op.timeout_ms) || op.timeout_ms < 1 || op.timeout_ms > MAX_TIMEOUT_MS)) {
      throw new PluginError(`${where}: timeout_ms must be 1-${MAX_TIMEOUT_MS}`)
    }
    // Compile once so syntax errors show here, not on the server.
    try {
      new Function('input', source)
    } catch (e) {
      throw new PluginError(`${where}: ${(e as Error).message}`)
    }
    operations[name] = {
      label: checkLocalized(`${where}.label`, op.label),
      description: checkLocalized(`${where}.description`, op.description),
      input: checkInput(where, op.input),
      language: 'javascript',
      source,
      ...(op.timeout_ms !== undefined ? { timeout_ms: op.timeout_ms } : {}),
    }
  }
  if (total > MAX_TOTAL_SOURCE_BYTES) throw new PluginError(`plugin source is larger than ${MAX_TOTAL_SOURCE_BYTES} bytes`)
  return {
    format: FORMAT,
    id: def.id,
    version: def.version,
    name: checkLocalized('name', def.name),
    description: checkLocalized('description', def.description),
    ...(def.author ? { author: def.author } : {}),
    operations,
    ...(panel ? { panel } : {}),
  }
}

const bad = (field: string, reason: string) => new PluginError(`invalid value for \`${field}\`: ${reason}`)

/**
 * Applies an input contract like the server does: defaults, required fields,
 * text-to-number coercion, ranges and allowed values. Unknown keys are dropped.
 * Phones are only checked to be text here; the server normalizes them.
 */
export function checkContract(contract: Record<string, InputField>, raw: Record<string, unknown> | null | undefined): Record<string, unknown> {
  if (raw !== null && raw !== undefined && (typeof raw !== 'object' || Array.isArray(raw))) throw bad('input', 'must be an object')
  const out: Record<string, unknown> = {}
  for (const [name, spec] of Object.entries(contract)) {
    let v = raw?.[name]
    if (v === undefined || v === null) {
      if (spec.default !== undefined) v = spec.default
      else if (spec.required) throw bad(name, 'required')
      else continue
    }
    const num = (x: unknown) => (typeof x === 'number' ? x : typeof x === 'string' && x.trim() !== '' ? Number(x) : NaN)
    switch (spec.type) {
      case 'string':
      case 'phone':
        if (typeof v !== 'string') throw bad(name, `expected ${spec.type === 'phone' ? 'phone' : 'text'}`)
        break
      case 'integer':
        v = num(v)
        if (!Number.isInteger(v)) throw bad(name, 'expected integer')
        break
      case 'number':
        v = num(v)
        if (!Number.isFinite(v)) throw bad(name, 'expected number')
        break
      case 'boolean':
        if (v === 'true' || v === 'false') v = v === 'true'
        if (typeof v !== 'boolean') throw bad(name, 'expected boolean')
        break
      case 'email': {
        if (typeof v !== 'string') throw bad(name, 'expected email')
        const s = v.trim().toLowerCase()
        const at = s.indexOf('@')
        const domain = s.slice(at + 1)
        if (s.length > 254 || at < 1 || !domain.includes('.') || domain.startsWith('.')) throw bad(name, 'invalid email')
        v = s
        break
      }
      case 'object':
        if (typeof v !== 'object' || Array.isArray(v)) throw bad(name, 'wrong type')
        break
      case 'array':
        if (!Array.isArray(v)) throw bad(name, 'wrong type')
        break
    }
    const measure = typeof v === 'string' ? [...v].length : typeof v === 'number' ? v : Array.isArray(v) ? v.length : undefined
    if (measure !== undefined && ((spec.min != null && measure < spec.min) || (spec.max != null && measure > spec.max))) throw bad(name, 'out of range')
    if (spec.one_of?.length && !spec.one_of.some((o) => JSON.stringify(o) === JSON.stringify(v))) throw bad(name, 'not an allowed value')
    out[name] = v
  }
  return out
}

/**
 * Runs one operation of a manifest locally, the way the server does: the
 * input is checked against the contract, then the code runs in a fresh
 * context without Node globals (`require`, `process`, `fetch`) and with the
 * operation's time limit. A `ReferenceError` here usually means `run` uses
 * something from outside the function.
 */
export function runLocal(manifest: Manifest, operationName: string, input: Record<string, unknown> | null = {}): unknown {
  const op = manifest.operations[operationName]
  if (!op) throw new PluginError(`plugin \`${manifest.id}\` has no operation \`${operationName}\``)
  const checked = checkContract(op.input ?? {}, input)
  const code =
    `(function () { 'use strict'; const input = JSON.parse(${JSON.stringify(JSON.stringify(checked))}); ` +
    `const __r = (function (input) {\n${op.source}\n})(input); ` +
    `return JSON.stringify(__r === undefined ? null : __r); })()`
  const out = runInNewContext(code, Object.create(null), { timeout: Math.min(op.timeout_ms ?? DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS) }) as string
  return JSON.parse(out)
}

export interface InstallOptions {
  /** The panel or API origin, e.g. https://cms.example.com (the /api/v1 prefix is added). */
  url: string
  /** A platform super admin's panel token. */
  token: string
  fetch?: typeof fetch
}

/** Installs or upgrades the plugin on a server (platform super admins only). */
export async function install(manifest: Manifest, options: InstallOptions): Promise<unknown> {
  const f = options.fetch ?? fetch
  const base = options.url.replace(/\/+$/, '').replace(/\/api\/v1$/, '')
  const res = await f(`${base}/api/v1/admin/plugins/${encodeURIComponent(manifest.id)}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json', Accept: 'application/json', Authorization: `Bearer ${options.token}` },
    body: JSON.stringify(manifest),
  })
  const body = await res.json().catch(() => ({}))
  if (!res.ok) throw new PluginError(`install failed (${res.status}): ${(body as { message?: string }).message ?? res.statusText}`)
  return body
}

/**
 * Panel extensions: field interfaces, layouts and modules carried in the
 * plugin manifest under `panel`. Each extension is a classic script (no
 * imports or exports) that the server serves inside a sandboxed frame without
 * fetch or XHR; it talks to the panel only through `window.majan`.
 */
import { readFileSync } from 'node:fs'
import { isAbsolute, resolve } from 'node:path'
import { Script } from 'node:vm'

export const MAX_PANEL_ENTRIES = 20
export const MAX_PANEL_LABEL_CHARS = 80
export const MAX_PANEL_LABEL_LOCALES = 20
export const MAX_PANEL_ACCESS = 50
export const MAX_PANEL_SOURCE_BYTES = 1024 * 1024

/**
 * Field types an interface may edit: the server's scalar `FieldType` names,
 * without relations (`alias`) and without `encrypted` (its plain value is
 * never handed to extension code).
 */
export const PANEL_FIELD_TYPES = [
  'string',
  'text',
  'integer',
  'big_integer',
  'decimal',
  'boolean',
  'date',
  'date_time',
  'json',
  'uuid',
] as const
export type PanelFieldType = (typeof PANEL_FIELD_TYPES)[number]

export type PanelKind = 'interfaces' | 'layouts' | 'modules'
const KINDS: PanelKind[] = ['interfaces', 'layouts', 'modules']

const ENTRY_NAME = /^[a-z][a-z0-9_]{0,39}$/
const ICON = /^[a-z0-9-]{1,40}$/
const COLLECTION = /^[a-z_][a-z0-9_]{0,62}$/
const LOCALE = /^[A-Za-z0-9-]{1,10}$/

/** Either inline JavaScript or a file read relative to the plugin file at build time. */
export type PanelSource = { source: string; file?: undefined } | { file: string; source?: undefined }

interface PanelBase {
  /** Locale → text: 1-20 locales (codes like `ar`, `en-GB`), at most 80 characters each. */
  label: Record<string, string>
}

export type PanelInterfaceDefinition = PanelBase & PanelSource & { types: PanelFieldType[] }
export type PanelLayoutDefinition = PanelBase & PanelSource
export type PanelModuleDefinition = PanelBase & PanelSource & { icon: string }

export interface PanelAccess {
  /** Collections the extension may read, or `"*"` for all user collections (never `majan_*`). */
  read?: string[]
  /** Collections it may create, update and delete in (write implies read), or `"*"` (never `majan_*`). */
  write?: string[]
}

export interface PanelDefinition {
  access?: PanelAccess
  interfaces?: Record<string, PanelInterfaceDefinition>
  layouts?: Record<string, PanelLayoutDefinition>
  modules?: Record<string, PanelModuleDefinition>
}

export interface ManifestPanelInterface {
  label: Record<string, string>
  types: PanelFieldType[]
  source: string
}
export interface ManifestPanelLayout {
  label: Record<string, string>
  source: string
}
export interface ManifestPanelModule {
  label: Record<string, string>
  icon: string
  source: string
}

export interface ManifestPanel {
  access: { read: string[]; write: string[] }
  interfaces?: Record<string, ManifestPanelInterface>
  layouts?: Record<string, ManifestPanelLayout>
  modules?: Record<string, ManifestPanelModule>
}

/** Identity helper: a field interface for the listed field types. */
export function panelInterface(def: PanelInterfaceDefinition): PanelInterfaceDefinition {
  return def
}

/** Identity helper: a collection layout. */
export function panelLayout(def: PanelLayoutDefinition): PanelLayoutDefinition {
  return def
}

/** Identity helper: a panel module with its own page and a lucide icon. */
export function panelModule(def: PanelModuleDefinition): PanelModuleDefinition {
  return def
}

/** Identity helper: the collections the extensions may reach through `majan.request`. */
export function access(def: PanelAccess): PanelAccess {
  return def
}

export interface PanelBuildOptions {
  /** Directory `file` sources are read from (the plugin file's directory). */
  root?: string
  /** Error constructor, so failures share the SDK's error type. */
  fail: (message: string) => Error
}

function plainObject(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v)
}

function checkLabel(where: string, label: unknown, fail: PanelBuildOptions['fail']): Record<string, string> {
  if (!plainObject(label)) throw fail(`${where}.label must be an object of locale → text`)
  const entries = Object.entries(label)
  if (entries.length === 0) throw fail(`${where}.label needs at least one locale`)
  if (entries.length > MAX_PANEL_LABEL_LOCALES) throw fail(`${where}.label holds at most ${MAX_PANEL_LABEL_LOCALES} locales`)
  for (const [locale, text] of entries) {
    if (!LOCALE.test(locale)) throw fail(`${where}.label: \`${locale}\` is not a locale code (letters, digits and -, at most 10)`)
    if (typeof text !== 'string') throw fail(`${where}.label.${locale} must be text`)
    if ([...text].length > MAX_PANEL_LABEL_CHARS) {
      throw fail(`${where}.label.${locale} is longer than ${MAX_PANEL_LABEL_CHARS} characters`)
    }
  }
  return { ...(label as Record<string, string>) }
}

function checkAccessList(where: string, list: unknown, fail: PanelBuildOptions['fail']): string[] {
  if (list === undefined) return []
  if (!Array.isArray(list)) throw fail(`${where} must be a list of collection names or "*"`)
  if (list.length > MAX_PANEL_ACCESS) throw fail(`${where} may list at most ${MAX_PANEL_ACCESS} entries`)
  const out: string[] = []
  for (const c of list) {
    if (typeof c !== 'string' || (c !== '*' && !COLLECTION.test(c))) {
      throw fail(`${where}: \`${String(c)}\` is not a collection name or "*"`)
    }
    // System tables are never reachable from extensions; "*" means user collections only.
    if (c.startsWith('majan_')) throw fail(`${where}: \`${c}\` is a system collection (majan_*), which extensions cannot reach`)
    if (!out.includes(c)) out.push(c)
  }
  return out
}

function readSource(where: string, def: Record<string, unknown>, opts: PanelBuildOptions): string {
  const hasSource = def.source !== undefined
  const hasFile = def.file !== undefined
  if (hasSource === hasFile) throw opts.fail(`${where} needs exactly one of \`source\` or \`file\``)
  if (hasSource) {
    if (typeof def.source !== 'string') throw opts.fail(`${where}.source must be text`)
    return def.source
  }
  if (typeof def.file !== 'string' || def.file === '') throw opts.fail(`${where}.file must be a path`)
  if (!opts.root && !isAbsolute(def.file)) {
    throw opts.fail(`${where}.file needs a root directory (build with \`majan-plugin build\` or pass { root })`)
  }
  const path = resolve(opts.root ?? '', def.file)
  try {
    return readFileSync(path, 'utf8')
  } catch (e) {
    throw opts.fail(`${where}: cannot read ${def.file}: ${(e as Error).message}`)
  }
}

function checkScript(where: string, source: string, fail: PanelBuildOptions['fail']): void {
  if (source.trim() === '') throw fail(`${where}: source is empty`)
  // Compile (not run) as a classic script, the way the frame loads it.
  try {
    new Script(source, { filename: where })
  } catch (e) {
    const msg = (e as Error).message
    const hint = /import|export/.test(msg) ? ' (panel sources are classic scripts: no imports or exports)' : ''
    throw fail(`${where}: ${msg}${hint}`)
  }
}

/** Checks the `panel` section, inlines `file` sources and returns the manifest form. */
export function buildPanel(panel: unknown, opts: PanelBuildOptions): ManifestPanel {
  const { fail } = opts
  if (!plainObject(panel)) throw fail('panel must be an object')
  for (const key of Object.keys(panel)) {
    if (key !== 'access' && !KINDS.includes(key as PanelKind)) {
      throw fail(`panel: unknown key \`${key}\` (expected access, interfaces, layouts, modules)`)
    }
  }
  const acc = panel.access === undefined ? {} : panel.access
  if (!plainObject(acc)) throw fail('panel.access must be an object with read and write lists')
  for (const key of Object.keys(acc)) {
    if (key !== 'read' && key !== 'write') throw fail(`panel.access: unknown key \`${key}\` (expected read, write)`)
  }
  const out: ManifestPanel = {
    access: {
      read: checkAccessList('panel.access.read', acc.read, fail),
      write: checkAccessList('panel.access.write', acc.write, fail),
    },
  }
  let entries = 0
  let total = 0
  for (const kind of KINDS) {
    const group = panel[kind]
    if (group === undefined) continue
    if (!plainObject(group)) throw fail(`panel.${kind} must be an object of name → definition`)
    const names = Object.keys(group)
    if (names.length > MAX_PANEL_ENTRIES) throw fail(`panel.${kind} may hold at most ${MAX_PANEL_ENTRIES} entries`)
    const built: Record<string, any> = {}
    for (const name of names) {
      const where = `panel.${kind}.${name}`
      if (!ENTRY_NAME.test(name)) {
        throw fail(`${where}: names must be lower_snake_case, start with a letter and be at most 40 characters`)
      }
      const def = group[name]
      if (!plainObject(def)) throw fail(`${where} must be an object`)
      const allowed = ['label', 'source', 'file', ...(kind === 'interfaces' ? ['types'] : []), ...(kind === 'modules' ? ['icon'] : [])]
      for (const key of Object.keys(def)) {
        if (!allowed.includes(key)) throw fail(`${where}: unknown key \`${key}\``)
      }
      const label = checkLabel(where, def.label, fail)
      const source = readSource(where, def, opts)
      checkScript(where, source, fail)
      total += Buffer.byteLength(source)
      if (kind === 'interfaces') {
        const types = def.types
        if (!Array.isArray(types) || types.length === 0) {
          throw fail(`${where}.types must list at least one field type (${PANEL_FIELD_TYPES.join(', ')})`)
        }
        for (const t of types) {
          if (!PANEL_FIELD_TYPES.includes(t as PanelFieldType)) {
            throw fail(`${where}.types: \`${String(t)}\` is not a scalar field type (${PANEL_FIELD_TYPES.join(', ')})`)
          }
        }
        if (new Set(types).size !== types.length) throw fail(`${where}.types lists a type twice`)
        built[name] = { label, types: [...types], source }
      } else if (kind === 'modules') {
        if (typeof def.icon !== 'string' || !ICON.test(def.icon)) {
          throw fail(`${where}.icon must be a lucide icon name (a-z, 0-9 and -, at most 40 characters)`)
        }
        built[name] = { label, icon: def.icon, source }
      } else {
        built[name] = { label, source }
      }
      entries++
    }
    if (names.length > 0) out[kind] = built
  }
  if (entries === 0) throw fail('panel needs at least one interface, layout or module')
  if (total > MAX_PANEL_SOURCE_BYTES) {
    throw fail(`panel sources total ${total} bytes, more than ${MAX_PANEL_SOURCE_BYTES} (1 MiB)`)
  }
  return out
}

// Panel extensions from enabled plugins: field interfaces, collection
// layouts and modules. Each runs in a sandboxed frame (`extension-frame.tsx`).
import { useQuery } from '@tanstack/react-query'

import { adminApi, api } from '@/lib/api'
import type { Field } from '@/lib/types'

import type { Access, ExtensionKind } from './bridge'

export type { Access, ExtensionKind }

export interface Extension {
  plugin: string
  version: string
  kind: ExtensionKind
  name: string
  label: Record<string, string>
  /** Field types an interface fits. */
  types?: string[]
  /** A lucide icon name for a module. */
  icon?: string | null
  access: Access
}

/** Enabled extensions. Off in the app panel, whose API paths are rewritten. */
export function useExtensions() {
  return useQuery({
    queryKey: ['extensions'],
    queryFn: () => api.get<{ data: Extension[] }>('/admin/extensions').then((r) => r.data.map(normalize)),
    enabled: adminApi(),
    staleTime: 60_000,
  })
}

// A malformed entry must never widen access: missing lists are empty.
const list = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [])
const normalize = (e: Extension): Extension => ({
  ...e,
  label: e.label && typeof e.label === 'object' ? e.label : {},
  types: list(e.types),
  access: { read: list(e.access?.read), write: list(e.access?.write) },
})

/** `plugin.name`, the way the data model names an extension. */
export const extensionRef = (e: Pick<Extension, 'plugin' | 'name'>) => `${e.plugin}.${e.name}`

/** The extension a `plugin.name` reference names, of one kind. */
export function findExtension(all: Extension[] | undefined, ref: string | null | undefined, kind: ExtensionKind): Extension | undefined {
  if (!all || !ref) return undefined
  return all.find((e) => e.kind === kind && extensionRef(e) === ref)
}

export const extensionsOfKind = (all: Extension[] | undefined, kind: ExtensionKind) => (all ?? []).filter((e) => e.kind === kind)

/** The label in the panel language, else English, else the reference. */
export function extensionLabel(e: Pick<Extension, 'plugin' | 'name' | 'label'>, locale: string): string {
  return e.label[locale] || e.label.en || e.label.ar || extensionRef(e)
}

export const EXT_PREFIX = 'ext:'

/** The `plugin.name` of a field's extension interface, or null. */
export function interfaceRef(field: Field): string | null {
  const id = field.meta?.interface
  return typeof id === 'string' && id.startsWith(EXT_PREFIX) ? id.slice(EXT_PREFIX.length) : null
}

/** Interface extensions that fit a non-relation, non-translated field. */
export function interfacesForField(all: Extension[] | undefined, field: Field): Extension[] {
  if (field.relation || field.translations) return []
  return extensionsOfKind(all, 'interface').filter((e) => e.types?.includes(field.type))
}

/** The frame document of an extension, served with its own strict CSP. */
export const frameUrl = (e: Pick<Extension, 'plugin' | 'kind' | 'name'>) =>
  `/api/v1/extensions/${encodeURIComponent(e.plugin)}/${e.kind}/${encodeURIComponent(e.name)}`

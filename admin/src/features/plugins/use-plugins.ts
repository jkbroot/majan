import { useQuery } from '@tanstack/react-query'

import type { InputField } from '@/features/endpoints/types'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api } from '@/lib/api'

export interface PluginOperation {
  label?: Record<string, string>
  description?: Record<string, string>
  input?: Record<string, InputField>
  language?: string
  source: string
  timeout_ms?: number | null
}

export interface Plugin {
  format?: number
  id: string
  version: string
  name?: Record<string, string>
  description?: Record<string, string>
  author?: string | null
  operations: Record<string, PluginOperation>
}

export interface InstalledPlugin {
  plugin: Plugin
  enabled: boolean
  used_by: { by: string; operation: string }[]
}

/** Text in the panel language, else English, else any. */
export function localized(m: Record<string, string> | undefined, lang: string, fallback = ''): string {
  if (!m) return fallback
  return m[lang] ?? m.en ?? Object.values(m)[0] ?? fallback
}

export function usePlugins() {
  const platform = useIsPlatformAdmin()
  return useQuery({
    queryKey: ['plugins'],
    queryFn: () => api.get<{ data: InstalledPlugin[] }>('/admin/plugins').then((r) => r.data),
    enabled: platform,
  })
}

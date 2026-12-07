// Plugin marketplace: a signed remote index of plugins, each version pinned by
// sha256. Listing, checking one version and installing are platform-only.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'

import type { PluginPanel } from './use-plugins'

export interface MarketVersion {
  version: string
  url: string
  sha256: string
  size: number
  published_at?: string | null
}

export interface MarketPlugin {
  id: string
  name?: Record<string, string>
  description?: Record<string, string>
  author?: string | null
  homepage?: string | null
  license?: string | null
  tags?: string[]
  versions: MarketVersion[]
  /** The highest version in the index. */
  latest: string
  installed: null | { version: string; enabled: boolean; from_marketplace: boolean; sha256: string | null }
}

export type Marketplace =
  | { enabled: false }
  | { enabled: true; signed: boolean; index: { name: string; updated_at: string }; plugins: MarketPlugin[] }

/** One verified version, as the panel shows it before install. */
export interface MarketDetails {
  id: string
  version: string
  sha256: string
  size: number
  operations: string[]
  panel: null | {
    interfaces?: { name: string; label?: Record<string, string>; types?: string[] }[]
    layouts?: { name: string; label?: Record<string, string> }[]
    modules?: { name: string; label?: Record<string, string>; icon?: string | null }[]
    access?: { read?: string[]; write?: string[] }
  }
}

/** Error codes the marketplace endpoints send. */
export const MARKET_CODES = [
  'index_unreachable', 'index_signature', 'index_invalid', 'index_stale', 'downgrade', 'branch', 'changed',
  'disabled', 'not_found', 'artifact_unreachable', 'artifact_invalid',
] as const

const path = (id: string, version: string) => `/admin/marketplace/${encodeURIComponent(id)}/${encodeURIComponent(version)}`
const fetchIndex = (refresh?: boolean) => api.get<Marketplace>('/admin/marketplace', refresh ? { refresh: 1 } : undefined)

export function useMarketplace() {
  const platform = useIsPlatformAdmin()
  return useQuery({
    queryKey: ['marketplace'],
    queryFn: () => fetchIndex(),
    enabled: platform,
    // Index failures are answered at once; retrying only delays the message.
    retry: false,
    staleTime: 60_000,
  })
}

/** Reloads the index past the server cache and stores it under the same key. */
export function useRefreshMarketplace() {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: () => fetchIndex(true),
    onSuccess: (data) => {
      qc.setQueryData(['marketplace'], data)
      // Details and access of a release may have changed with the index.
      return qc.invalidateQueries({ queryKey: ['marketplace'], predicate: (q) => q.queryKey.length > 1 })
    },
  })
}

export function useMarketDetails(id: string | null, version: string | null) {
  return useQuery({
    queryKey: ['marketplace', id, version],
    queryFn: () => api.get<MarketDetails>(path(id!, version!)),
    enabled: Boolean(id && version),
    retry: false,
    staleTime: 5 * 60_000,
  })
}

export function useMarketInstall() {
  const qc = useQueryClient()
  return useMutation({
    // The sha256 of the details shown, so the server installs exactly what was reviewed.
    mutationFn: ({ id, version, sha256 }: { id: string; version: string; sha256: string }) =>
      api.post(`${path(id, version)}/install`, { sha256 }),
    onSuccess: () => Promise.all([
      qc.invalidateQueries({ queryKey: ['plugins'] }),
      // New interfaces, layouts and modules show up without a reload.
      qc.invalidateQueries({ queryKey: ['extensions'] }),
      qc.invalidateQueries({ queryKey: ['marketplace'] }),
    ]),
    // The release changed since it was shown: reload what the dialog shows.
    onError: (e) => {
      if (e instanceof ApiError && e.code === 'changed') return qc.invalidateQueries({ queryKey: ['marketplace'] })
    },
  })
}

/** True when a 502 says the marketplace is on but its index failed. */
export const indexFailed = (e: unknown) => e instanceof ApiError && typeof e.code === 'string' && e.code.startsWith('index_')

/** Numeric `MAJOR.MINOR.PATCH` comparison; negative when `a` is lower. */
export function compareVersions(a: string, b: string): number {
  const pa = a.split('.').map((n) => Number.parseInt(n, 10) || 0)
  const pb = b.split('.').map((n) => Number.parseInt(n, 10) || 0)
  for (let i = 0; i < 3; i++) if ((pa[i] ?? 0) !== (pb[i] ?? 0)) return (pa[i] ?? 0) - (pb[i] ?? 0)
  return 0
}

// A malformed entry must never widen access: missing lists are empty.
const strings = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [])
const entries = <T extends { name: string }>(v: unknown) => (Array.isArray(v) ? v.filter((x): x is T => Boolean(x) && typeof x.name === 'string') : [])
const labels = (v: unknown) => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, string>) : undefined)

/** The details' panel section in the shape `PanelSummary` takes. */
export function toPanel(p: MarketDetails['panel']): PluginPanel | null {
  if (!p || typeof p !== 'object') return null
  type I = NonNullable<NonNullable<MarketDetails['panel']>['interfaces']>[number]
  type M = NonNullable<NonNullable<MarketDetails['panel']>['modules']>[number]
  return {
    access: { read: strings(p.access?.read), write: strings(p.access?.write) },
    interfaces: Object.fromEntries(entries<I>(p.interfaces).map((e) => [e.name, { label: labels(e.label), types: strings(e.types) }])),
    layouts: Object.fromEntries(entries<{ name: string; label?: Record<string, string> }>(p.layouts).map((e) => [e.name, { label: labels(e.label) }])),
    modules: Object.fromEntries(entries<M>(p.modules).map((e) => [e.name, { label: labels(e.label), icon: typeof e.icon === 'string' ? e.icon : null }])),
  }
}

/** An https homepage, or nothing. */
export function safeHomepage(v: unknown): string | null {
  if (typeof v !== 'string') return null
  try {
    const u = new URL(v)
    return u.protocol === 'https:' ? u.href : null
  } catch {
    return null
  }
}

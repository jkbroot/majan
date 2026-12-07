import { useQuery, useQueryClient } from '@tanstack/react-query'

import { api } from '@/lib/api'

export type Action = 'create' | 'read' | 'update' | 'delete'
export const ACTIONS: Action[] = ['create', 'read', 'update', 'delete']

export interface Rule {
  collection: string
  action: Action
  /** null / ['*'] = every field */
  fields?: string[] | null
  filter?: unknown
  presets?: Record<string, unknown>
}

export interface RoleRef {
  scope: 'panel' | 'app'
  name: string
}

export interface Policy {
  id: string
  name: string
  admin_access: boolean
  panel_access: boolean
  ip_allowlist: string[]
  enforce_2fa: boolean
  active_hours: [number, number] | null
  rules: Rule[]
  /** WebSocket channel grants: `read` joins, `publish` broadcasts and shares presence. */
  channels?: ChannelGrant[]
  roles: RoleRef[]
}

export interface ChannelGrant {
  pattern: string
  read: boolean
  publish: boolean
}

export interface Role {
  name: string
  parent: string | null
  policies: string[]
}

export interface AccessData {
  policies: Policy[]
  roles: { panel: Role[]; app: Role[] }
}

/** Policies and roles: platform admins only (`enabled` false skips the call). */
export function useAccess(enabled = true) {
  return useQuery({ queryKey: ['access'], queryFn: () => api.get<{ data: AccessData }>('/admin/access').then((r) => r.data), enabled })
}

export function useRefreshAccess() {
  const qc = useQueryClient()
  return () => Promise.all([qc.invalidateQueries({ queryKey: ['access'] }), qc.invalidateQueries({ queryKey: ['users'] })])
}

export interface UserRow {
  id: number
  name: string
  email: string | null
  phone?: string | null
  role: string
  active: boolean
  super_admin?: boolean
  totp_enabled?: boolean
  last_login_at?: string | null
  created_at: string
  policies: string[]
  /** `null`: a platform account (or a single-tenant install). */
  tenant_id?: number | null
}

export type UserKind = 'panel' | 'app'

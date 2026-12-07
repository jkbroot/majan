import { useQuery } from '@tanstack/react-query'

import { api } from '@/lib/api'
import { useAuth } from '@/providers/auth'

export interface Tenant {
  id: number
  slug: string
  name: string
  active: boolean
  created_at: string
  users: number
  admins: number
  domain: string | null
  brand_name: string | null
  brand_color: string | null
  logo: string | null
}

/** True for super admins without a tenant: they manage the whole platform. */
export function useIsPlatformAdmin(): boolean {
  const { admin } = useAuth()
  return Boolean(admin?.super_admin && admin.tenant_id === null)
}

/** Tenants of a multi-tenant install; `shared` is false on single installs. */
export function useTenants() {
  const platform = useIsPlatformAdmin()
  return useQuery({
    queryKey: ['tenants'],
    queryFn: () => api.get<{ data: Tenant[]; shared: boolean; mode?: 'single' | 'shared_database' | 'schema_per_tenant'; custom_domains?: boolean }>('/admin/tenants'),
    enabled: platform,
    staleTime: 60_000,
  })
}

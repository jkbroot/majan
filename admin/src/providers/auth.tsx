import { useQuery, useQueryClient } from '@tanstack/react-query'
import { createContext, type ReactNode, useCallback, useContext, useEffect, useMemo } from 'react'

import { api, auth } from '@/lib/api'
import type { Admin } from '@/lib/types'

/** Result of the password step: signed in, or a two-factor challenge to answer. */
export type LoginResult = { ok: true } | { ok: false; challenge: string }

interface AuthState {
  admin: Admin | null
  loading: boolean
  login: (email: string, password: string) => Promise<LoginResult>
  /** Sign-in with an identity provider: the one-time code and this tab's PKCE verifier. */
  loginWithCode: (code: string, verifier: string) => Promise<LoginResult>
  verifyTwoFactor: (challenge: string, answer: { code?: string; recovery_code?: string }) => Promise<void>
  logout: () => Promise<void>
}

const Ctx = createContext<AuthState | null>(null)

export function AuthProvider({ children }: { children: ReactNode }) {
  const qc = useQueryClient()
  const me = useQuery({
    queryKey: ['me'],
    queryFn: () => api.get<Admin>('/admin/auth/me'),
    enabled: !!auth.token,
    retry: false,
    staleTime: 60_000,
  })

  useEffect(() => auth.onUnauthorized(() => qc.setQueryData(['me'], null)), [qc])

  const finish = useCallback(
    (res: { token?: string; user?: Admin; two_factor_required?: boolean; challenge?: string }): LoginResult => {
      if (res.two_factor_required && res.challenge) return { ok: false, challenge: res.challenge }
      auth.set(res.token!)
      qc.setQueryData(['me'], res.user)
      return { ok: true }
    },
    [qc],
  )

  const login = useCallback(
    async (email: string, password: string) => finish(await api.post('/admin/auth/login', { email, password })),
    [finish],
  )

  const loginWithCode = useCallback(
    async (code: string, verifier: string) => finish(await api.post('/admin/auth/oauth/exchange', { code, code_verifier: verifier })),
    [finish],
  )

  const verifyTwoFactor = useCallback(
    async (challenge: string, answer: { code?: string; recovery_code?: string }) => {
      const res = await api.post<{ token: string; user: Admin }>('/admin/auth/2fa/verify', { challenge, ...answer })
      auth.set(res.token)
      qc.setQueryData(['me'], res.user)
    },
    [qc],
  )

  const logout = useCallback(async () => {
    try {
      await api.post('/admin/auth/logout')
    } finally {
      auth.set(null)
      qc.clear()
    }
  }, [qc])

  const value = useMemo<AuthState>(
    () => ({ admin: auth.token ? (me.data ?? null) : null, loading: !!auth.token && me.isLoading, login, loginWithCode, verifyTwoFactor, logout }),
    [me.data, me.isLoading, login, loginWithCode, verifyTwoFactor, logout],
  )
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>
}

export function useAuth() {
  const ctx = useContext(Ctx)
  if (!ctx) throw new Error('useAuth must be used inside AuthProvider')
  return ctx
}

/** Super admins manage the backend itself: model, flows, access, settings. */
export function useIsSuperAdmin(): boolean {
  return Boolean(useAuth().admin?.super_admin)
}

// App user sign-in for the panel: password, phone one-time codes, passkeys
// and OAuth providers, all through the app API (`/auth/*`).
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { createContext, type ReactNode, useCallback, useContext, useEffect, useMemo } from 'react'

import { api, auth } from '@/lib/api'

export interface AppUser {
  id: number
  name: string
  email: string | null
  phone: string | null
  role: string
  tenant_id: number | null
}

interface Session { token: string; user: AppUser }

interface AuthState {
  user: AppUser | null
  loading: boolean
  /** Stores a session returned by any sign-in method. */
  accept: (s: Session) => void
  logout: () => void
}

const Ctx = createContext<AuthState | null>(null)

export function AppAuthProvider({ children }: { children: ReactNode }) {
  const qc = useQueryClient()
  const me = useQuery({
    queryKey: ['app-me'],
    queryFn: () => api.get<AppUser>('/auth/me'),
    enabled: !!auth.token,
    retry: false,
    staleTime: 60_000,
  })
  useEffect(() => auth.onUnauthorized(() => qc.setQueryData(['app-me'], null)), [qc])

  const accept = useCallback((s: Session) => {
    auth.set(s.token)
    qc.setQueryData(['app-me'], s.user)
  }, [qc])

  const logout = useCallback(() => {
    auth.set(null)
    qc.clear()
  }, [qc])

  const value = useMemo<AuthState>(
    () => ({ user: auth.token ? (me.data ?? null) : null, loading: !!auth.token && me.isLoading, accept, logout }),
    [me.data, me.isLoading, accept, logout],
  )
  return <Ctx.Provider value={value}>{children}</Ctx.Provider>
}

export function useAppAuth() {
  const ctx = useContext(Ctx)
  if (!ctx) throw new Error('useAppAuth must be used inside AppAuthProvider')
  return ctx
}

// ---- passkeys and OAuth helpers ---------------------------------------------

const b64url = (buf: ArrayBuffer) => btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
const unb64url = (s: string) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/') + '==='.slice((s.length + 3) % 4)), (c) => c.charCodeAt(0))

/** Signs in with a passkey (discoverable credential, no username). */
export async function passkeyLogin(): Promise<Session> {
  const { data } = await api.post<{ data: { rpId: string; challenge: string; timeout: number; userVerification: UserVerificationRequirement } }>('/auth/passkeys/login/options')
  const cred = (await navigator.credentials.get({
    publicKey: { rpId: data.rpId, challenge: unb64url(data.challenge), timeout: data.timeout, userVerification: data.userVerification, allowCredentials: [] },
  })) as PublicKeyCredential | null
  if (!cred) throw new Error('cancelled')
  const r = cred.response as AuthenticatorAssertionResponse
  return api.post<Session>('/auth/passkeys/login', {
    id: cred.id,
    response: {
      clientDataJSON: b64url(r.clientDataJSON),
      authenticatorData: b64url(r.authenticatorData),
      signature: b64url(r.signature),
      userHandle: r.userHandle ? b64url(r.userHandle) : undefined,
    },
  })
}

const VERIFIER = 'majan.app.oauth'
export const oauthRedirect = () => `${window.location.origin}/app/auth/callback`

/** Starts OAuth with PKCE: the verifier stays in this tab, the browser goes to the provider. */
export async function oauthStart(provider: string) {
  const bytes = crypto.getRandomValues(new Uint8Array(32))
  const verifier = b64url(bytes.buffer)
  const challenge = b64url(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier)))
  const state = b64url(crypto.getRandomValues(new Uint8Array(16)).buffer)
  sessionStorage.setItem(VERIFIER, JSON.stringify({ verifier, state }))
  const { data } = await api.post<{ data: { url: string } }>(`/auth/oauth/${provider}/start`, { redirect_uri: oauthRedirect(), code_challenge: challenge, state })
  window.location.assign(data.url)
}

/** Finishes OAuth: exchanges the one-time code with this tab's verifier. */
export async function oauthFinish(code: string, state: string | null): Promise<Session> {
  const saved = JSON.parse(sessionStorage.getItem(VERIFIER) ?? 'null') as { verifier: string; state: string } | null
  sessionStorage.removeItem(VERIFIER)
  if (!saved || (state !== null && state !== saved.state)) throw new Error('state')
  return api.post<Session>('/auth/oauth/exchange', { code, code_verifier: saved.verifier })
}

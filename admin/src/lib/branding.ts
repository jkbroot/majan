// Tenant branding (`services/branding.rs`): name, colour and logo of the
// tenant the panel works in. Before sign-in it comes from `/server/info`
// (the tenant named by host, path or header); after sign-in from
// `/admin/branding`. Without branding the panel keeps its own identity.
import { useQuery } from '@tanstack/react-query'
import { useEffect } from 'react'

import { api, auth } from './api'
import { useServerInfo } from './server-info'

export interface Branding {
  name: string
  color: string | null
  logo: string | null
}

export function useBranding(signedIn: boolean): Branding | null {
  const info = useServerInfo()
  const own = useQuery({
    queryKey: ['branding', auth.tenant],
    queryFn: () => api.get<{ data: Branding | null }>('/admin/branding').then((r) => r.data),
    enabled: signedIn,
    staleTime: 60_000,
  })
  return signedIn ? (own.data ?? null) : (info.data?.branding ?? null)
}

const HEX = /^#[0-9a-f]{6}$/i

/** Black or white, whichever reads better on the colour (WCAG luminance). */
export function foregroundFor(hex: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  })
  const l = 0.2126 * r + 0.7152 * g + 0.0722 * b
  return (l + 0.05) / 0.05 > 1.05 / (l + 0.05) ? '#111111' : '#ffffff'
}

const PROPS = ['--primary', '--primary-foreground', '--ring'] as const

/** Sets the primary colour tokens from the branding, and removes them when it goes. */
export function useApplyBranding(branding: Branding | null) {
  const color = branding?.color && HEX.test(branding.color) ? branding.color : null
  useEffect(() => {
    const root = document.documentElement.style
    if (!color) return
    root.setProperty('--primary', color)
    root.setProperty('--primary-foreground', foregroundFor(color))
    root.setProperty('--ring', `${color}59`)
    return () => PROPS.forEach((p) => root.removeProperty(p))
  }, [color])
  const name = branding?.name
  useEffect(() => {
    if (!name) return
    const before = document.title
    document.title = name
    return () => {
      document.title = before
    }
  }, [name])
}

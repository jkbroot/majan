// The page a share link opens, outside the panel shell and without sign-in.
// The token is in the fragment; it goes to the server only in the
// `X-Majan-Share` header, so it never appears in a URL the server logs.
import { useQuery } from '@tanstack/react-query'
import { Link2Off } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Card } from '@/components/ui/card'
import { Skeleton } from '@/components/ui/misc'
import { fieldLabel } from '@/lib/schema'
import { useServerInfo } from '@/lib/server-info'
import type { Field } from '@/lib/types'

import { DisplayValue } from './interfaces/displays'

interface Shared {
  collection: string
  labels: Record<string, string>
  fields: (Omit<Field, 'relation'> & { relation: boolean })[]
  data: Record<string, unknown>
}

const LONG = new Set(['textarea', 'markdown', 'code'])

export function SharedPage() {
  const { t, i18n } = useTranslation()
  const project = useServerInfo().data?.name
  const [token, setToken] = useState(() => window.location.hash.slice(1))
  useEffect(() => {
    const on = () => setToken(window.location.hash.slice(1))
    window.addEventListener('hashchange', on)
    return () => window.removeEventListener('hashchange', on)
  }, [])
  const shared = useQuery({
    queryKey: ['shared', token],
    queryFn: async () => {
      const res = await fetch('/api/v1/shared', { headers: { Accept: 'application/json', 'X-Majan-Share': token } })
      if (!res.ok) throw new Error(String(res.status))
      return (await res.json()) as Shared
    },
    enabled: !!token,
    retry: false,
    staleTime: Infinity,
  })
  const locale = i18n.language
  const title = shared.data ? (shared.data.labels[locale] ?? Object.values(shared.data.labels)[0] ?? shared.data.collection) : ''

  return (
    <main className="min-h-dvh bg-muted/40 px-4 py-10">
      <div className="mx-auto max-w-2xl space-y-4">
        {project && <p className="text-sm text-muted-foreground">{project}</p>}
        {(!token || shared.isError) && (
          <Card className="flex flex-col items-center gap-3 p-10 text-center">
            <Link2Off className="size-8 text-muted-foreground" />
            <h1 className="text-lg font-semibold">{t('share.gone_title')}</h1>
            <p className="text-sm text-muted-foreground">{t('share.gone_hint')}</p>
          </Card>
        )}
        {shared.isLoading && <Skeleton className="h-64" />}
        {shared.data && (
          <Card className="p-6">
            <h1 className="mb-5 text-xl font-semibold">{title} <span className="text-muted-foreground tabular-nums">#{String(shared.data.data.id ?? '')}</span></h1>
            <dl className="divide-y">
              {shared.data.fields.map((f) => {
                const field = { ...f, relation: null } as Field
                const value = shared.data.data[f.name]
                const long = LONG.has(f.meta?.interface ?? '') && typeof value === 'string'
                return (
                  <div key={f.name} className="grid gap-1 py-3 sm:grid-cols-3 sm:gap-4">
                    <dt className="text-sm text-muted-foreground">{fieldLabel(field, locale)}</dt>
                    <dd className="text-sm sm:col-span-2">
                      {f.relation
                        ? <span className="tabular-nums">{value == null ? '—' : Array.isArray(value) ? value.map((v) => `#${String(v)}`).join(' ') : `#${String(value)}`}</span>
                        : long
                          ? <p dir="auto" className="whitespace-pre-wrap">{value as string}</p>
                          : <DisplayValue field={field} value={value} locale={locale} all={[]} />}
                    </dd>
                  </div>
                )
              })}
            </dl>
          </Card>
        )}
      </div>
    </main>
  )
}

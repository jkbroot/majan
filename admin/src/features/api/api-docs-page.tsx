import { useQuery } from '@tanstack/react-query'
import { Download } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Badge, PageHeader, Skeleton } from '@/components/ui/misc'
import { Tabs } from '@/components/ui/tabs'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'

import { GraphqlConsole } from './graphql-console'

interface Spec {
  info: { title: string; version: string }
  paths: Record<string, Record<string, { tags?: string[]; operationId?: string } | unknown>>
  components: { schemas: Record<string, { title?: string; properties?: Record<string, Record<string, unknown>>; required?: string[] }> }
}

const METHOD_TONE: Record<string, string> = {
  get: 'bg-success/15 text-success',
  post: 'bg-accent text-accent-foreground',
  patch: 'bg-warning/20 text-foreground',
  delete: 'bg-danger/15 text-danger',
}

function typeOf(s: Record<string, unknown>): string {
  if (Array.isArray(s.anyOf)) return `${typeOf(s.anyOf[0] as Record<string, unknown>)}?`
  if (Array.isArray(s.oneOf)) return (s.oneOf as Record<string, unknown>[]).map(typeOf).join(' | ')
  if (typeof s.$ref === 'string') return s.$ref.split('/').pop()!
  if (s.type === 'array') return `${typeOf((s.items ?? {}) as Record<string, unknown>)}[]`
  const t = Array.isArray(s.type) ? s.type.join(' | ') : (s.type as string | undefined) ?? 'any'
  return s.format ? `${t} (${s.format})` : t
}

/** Live API reference generated from the data model. */
export function ApiDocsPage() {
  const { t } = useTranslation()
  const { data: spec, isLoading } = useQuery({ queryKey: ['openapi'], queryFn: () => api.get<Spec>('/admin/openapi.json') })
  const [open, setOpen] = useState<string | null>(null)
  const [tab, setTab] = useState<'rest' | 'graphql'>('rest')

  if (isLoading || !spec) return <Skeleton className="h-96" />

  const endpoints = Object.entries(spec.paths).flatMap(([path, ops]) =>
    Object.entries(ops)
      .filter(([m]) => m !== 'parameters')
      .map(([method, op]) => ({ path, method, tag: ((op as { tags?: string[] }).tags ?? ['API'])[0] })),
  )
  const tags = [...new Set(endpoints.map((e) => e.tag))]

  return (
    <>
      <PageHeader
        title={t('apidocs.title')}
        description={t('apidocs.subtitle')}
        actions={
          tab === 'rest' && <Button
            variant="outline"
            onClick={() => {
              const href = URL.createObjectURL(new Blob([JSON.stringify(spec, null, 2)], { type: 'application/json' }))
              Object.assign(document.createElement('a'), { href, download: 'openapi.json' }).click()
              URL.revokeObjectURL(href)
            }}
          >
            <Download />openapi.json
          </Button>
        }
      />
      <Tabs value={tab} onChange={setTab} items={[{ value: 'rest', label: 'REST' }, { value: 'graphql', label: 'GraphQL' }]} />
      {tab === 'graphql' && <GraphqlConsole />}
      <div className={cn('space-y-4', tab !== 'rest' && 'hidden')}>
        {tags.map((tag) => (
          <Card key={tag} className="overflow-hidden">
            <div className="border-b bg-muted/40 px-4 py-2.5 text-sm font-semibold">{tag}</div>
            <ul className="divide-y" dir="ltr">
              {endpoints.filter((e) => e.tag === tag).map((e) => (
                <li key={e.method + e.path} className="flex items-center gap-3 px-4 py-2 text-sm">
                  <span className={cn('w-16 rounded px-1.5 py-0.5 text-center font-mono text-[11px] font-semibold uppercase', METHOD_TONE[e.method])}>{e.method}</span>
                  <code className="font-mono text-[13px]">/api/v1{e.path}</code>
                </li>
              ))}
            </ul>
          </Card>
        ))}
        <h2 className="pt-4 text-sm font-semibold">{t('apidocs.schemas')}</h2>
        {Object.entries(spec.components.schemas).filter(([n]) => !n.endsWith('Input')).map(([name, schema]) => (
          <Card key={name} className="overflow-hidden">
            <button type="button" onClick={() => setOpen(open === name ? null : name)} className="flex w-full cursor-pointer items-center justify-between px-4 py-2.5 text-start">
              <span className="font-mono text-sm font-semibold" dir="ltr">{name}</span>
              <Badge>{Object.keys(schema.properties ?? {}).length} {t('model.fields')}</Badge>
            </button>
            {open === name && (
              <table className="w-full border-t text-sm" dir="ltr">
                <tbody className="divide-y">
                  {Object.entries(schema.properties ?? {}).map(([prop, s]) => (
                    <tr key={prop}>
                      <td className="w-1/3 px-4 py-2 font-mono text-[13px]">{prop}</td>
                      <td className="px-4 py-2 font-mono text-xs text-muted-foreground">{typeOf(s)}</td>
                      <td className="px-4 py-2 text-xs text-muted-foreground">{Array.isArray(s.enum) ? (s.enum as unknown[]).join(' · ') : ''}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </Card>
        ))}
      </div>
    </>
  )
}

import { useMutation, useQuery } from '@tanstack/react-query'
import { Download, Play } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { FormRow, Textarea } from '@/components/ui/input'
import { api } from '@/lib/api'

interface GraphqlResponse {
  data?: unknown
  errors?: { message: string; extensions?: { code?: string } }[]
}

const SAMPLE = `# Ask for exactly the fields you need, relations included.
# Root fields: <collection>, <collection>_by_id,
# create_/update_/delete_<collection>_item.
{
  __schema {
    queryType { fields { name } }
  }
}`

/** Runs GraphQL as the signed-in admin (same policies and tenant as the panel). */
export function GraphqlConsole() {
  const { t } = useTranslation()
  const [query, setQuery] = useState(SAMPLE)
  const [variables, setVariables] = useState('')
  const [varsError, setVarsError] = useState(false)
  const sdl = useQuery({
    queryKey: ['graphql-sdl'],
    queryFn: () => api.get<{ data: { sdl: string } }>('/admin/graphql/schema').then((r) => r.data.sdl),
  })
  const run = useMutation({
    mutationFn: (body: { query: string; variables?: unknown }) => api.post<GraphqlResponse>('/admin/graphql', body),
  })

  const submit = () => {
    let vars: unknown
    if (variables.trim()) {
      try {
        vars = JSON.parse(variables)
      } catch {
        setVarsError(true)
        return
      }
    }
    setVarsError(false)
    run.mutate({ query, variables: vars })
  }

  const result = run.data ?? (run.error ? { errors: [{ message: (run.error as Error).message }] } : undefined)

  return (
    <Card className="p-4">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm text-muted-foreground">{t('apidocs.graphql_hint')}</p>
        <div className="flex gap-2">
          <Button
            variant="outline"
            disabled={!sdl.data}
            onClick={() => {
              const href = URL.createObjectURL(new Blob([sdl.data ?? ''], { type: 'text/plain' }))
              Object.assign(document.createElement('a'), { href, download: 'schema.graphql' }).click()
              URL.revokeObjectURL(href)
            }}
          >
            <Download />schema.graphql
          </Button>
          <Button onClick={submit} disabled={run.isPending || !query.trim()}>
            <Play />{run.isPending ? t('apidocs.running') : t('apidocs.run')}
          </Button>
        </div>
      </div>
      <div className="grid gap-4 lg:grid-cols-2">
        <div className="space-y-3">
          <FormRow label={t('apidocs.query')}>
            <Textarea
              dir="ltr"
              rows={16}
              spellCheck={false}
              className="font-mono text-[13px]"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if ((e.metaKey || e.ctrlKey) && e.key === 'Enter') submit()
              }}
            />
          </FormRow>
          <FormRow label={t('apidocs.variables')} error={varsError ? t('apidocs.variables_invalid') : undefined}>
            <Textarea dir="ltr" rows={4} spellCheck={false} className="font-mono text-[13px]" placeholder='{ "id": 1 }' value={variables} onChange={(e) => setVariables(e.target.value)} />
          </FormRow>
        </div>
        <FormRow label={t('apidocs.result')}>
          <pre dir="ltr" data-testid="graphql-result" className="min-h-[20rem] overflow-auto rounded-md border bg-muted/40 p-3 font-mono text-[12px] leading-relaxed">
            {result ? JSON.stringify(result, null, 2) : t('apidocs.no_result')}
          </pre>
        </FormRow>
      </div>
    </Card>
  )
}

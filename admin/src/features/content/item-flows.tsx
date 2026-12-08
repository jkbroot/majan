import { useMutation, useQuery } from '@tanstack/react-query'
import { Check, Play } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { api, ApiError } from '@/lib/api'

export type ItemFlow = { key: string; name: string; confirm: boolean }

/** Active manual flows offered on this item (any admin who reads it). */
export function useItemFlows(collection: string, id: string, enabled: boolean) {
  return useQuery({
    queryKey: ['item-flows', collection, id],
    queryFn: () => api.get<{ data: ItemFlow[] }>(`/admin/items/${collection}/${id}/flows`).then((r) => r.data),
    enabled,
    staleTime: 60_000,
  })
}

export function ItemFlowsSheet({ collection, id, open, onClose, docked }: {
  collection: string
  id: string
  open: boolean
  onClose: () => void
  docked?: boolean
}) {
  const { t } = useTranslation()
  const flows = useItemFlows(collection, id, open)
  const [started, setStarted] = useState<string[]>([])
  const run = useMutation({
    mutationFn: (key: string) => api.post(`/admin/items/${collection}/${id}/flows/${key}`),
    onSuccess: (_, key) => setStarted((s) => [...s, key]),
  })
  const onRun = async (f: ItemFlow) => {
    if (f.confirm && !(await ask(t('item_flows.confirm', { name: f.name })))) return
    run.mutate(f.key)
  }
  const rows = flows.data ?? []

  return (
    <Sheet open={open} onClose={onClose} docked={docked} title={t('item_flows.title')}>
      {flows.isLoading && <Skeleton className="h-16" />}
      {flows.error && <ErrorNote>{flows.error instanceof ApiError ? flows.error.message : String(flows.error)}</ErrorNote>}
      {flows.data && rows.length === 0 && <p className="py-10 text-center text-sm text-muted-foreground">{t('item_flows.empty')}</p>}
      <ul className="space-y-2">
        {rows.map((f) => {
          const done = started.includes(f.key)
          return (
            <li key={f.key} className="flex items-center gap-3 rounded-lg border p-3">
              <span className="min-w-0 flex-1 truncate text-sm font-medium" dir="auto">{f.name}</span>
              <Button size="sm" variant={done ? 'outline' : 'primary'} disabled={run.isPending && run.variables === f.key}
                onClick={() => onRun(f)}>
                {done ? <Check /> : <Play />}{done ? t('item_flows.started') : t('item_flows.run')}
              </Button>
            </li>
          )
        })}
      </ul>
      {run.error && <div className="mt-3"><ErrorNote>{run.error instanceof ApiError ? run.error.message : String(run.error)}</ErrorNote></div>}
    </Sheet>
  )
}

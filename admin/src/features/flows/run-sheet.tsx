import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, CircleAlert, Clock, Hand, RotateCcw, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Badge, ErrorNote, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'

import type { RunDetail } from './types'

export const STATUS_TONE: Record<string, 'success' | 'warning' | 'neutral' | 'primary'> = {
  done: 'success', waiting: 'warning', running: 'primary', failed: 'neutral',
}

export function RunSheet({ id, onClose }: { id: number | null; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const run = useQuery({
    queryKey: ['run', id],
    queryFn: () => api.get<{ data: RunDetail }>(`/admin/flows/runs/${id}`).then((r) => r.data),
    enabled: !!id,
    refetchInterval: (q) => (q.state.data?.status === 'running' ? 1500 : false),
  })
  const act = useMutation({
    mutationFn: (a: { kind: 'approve' | 'retry'; approved?: boolean }) =>
      a.kind === 'approve' ? api.post(`/admin/flows/runs/${id}/approve`, { approved: a.approved }) : api.post(`/admin/flows/runs/${id}/retry`),
    onSuccess: () => setTimeout(() => {
      void qc.invalidateQueries({ queryKey: ['run', id] })
      void qc.invalidateQueries({ queryKey: ['runs'] })
    }, 600),
  })
  const r = run.data
  const time = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'short', timeStyle: 'medium' })

  return (
    <Sheet
      open={!!id}
      onClose={onClose}
      title={<span className="flex items-center gap-2">{t('flows.run')} #{id}{r && <Badge tone={STATUS_TONE[r.status]}>{t(`flows.status.${r.status}`)}</Badge>}</span>}
      description={r && time.format(new Date(r.created_at))}
      footer={
        <>
          {r?.status === 'waiting' && r.waiting_for === 'approval' && (
            <>
              <Button variant="outline" className="me-auto" onClick={() => act.mutate({ kind: 'approve', approved: false })}><X />{t('flows.reject')}</Button>
              <Button onClick={() => act.mutate({ kind: 'approve', approved: true })}><Check />{t('flows.approve')}</Button>
            </>
          )}
          {r?.status === 'failed' && <Button variant="outline" onClick={() => act.mutate({ kind: 'retry' })}><RotateCcw />{t('flows.retry')}</Button>}
          <Button variant="outline" onClick={onClose}>{t('common.close')}</Button>
        </>
      }
    >
      {!r ? (
        <Skeleton className="h-64" />
      ) : (
        <div className="space-y-4">
          {act.error && <ErrorNote>{act.error instanceof ApiError ? act.error.message : String(act.error)}</ErrorNote>}
          {r.error && <ErrorNote>{r.error}</ErrorNote>}
          {r.status === 'waiting' && (
            <p className="flex items-center gap-2 rounded-md bg-warning/15 px-3 py-2 text-sm">
              {r.waiting_for === 'approval' ? <Hand className="size-4" /> : <Clock className="size-4" />}
              {r.waiting_for === 'approval' ? t('flows.waiting_approval') : t('flows.waiting_until', { at: r.resume_at ? time.format(new Date(r.resume_at)) : '' })}
            </p>
          )}
          <ol className="relative space-y-3 border-s ps-5">
            {r.steps.map((s, i) => (
              <li key={i} className="relative">
                <span className={cn('absolute -start-[27px] top-1 grid size-4 place-items-center rounded-full ring-4 ring-card',
                  s.status === 'failed' || s.status === 'rejected' ? 'bg-danger' : s.status === 'waiting' ? 'bg-warning' : 'bg-success')}>
                  {s.status === 'failed' ? <CircleAlert className="size-3 text-white" /> : <Check className="size-2.5 text-white" />}
                </span>
                <div className="flex items-center gap-2 text-sm">
                  <span dir="ltr" className="font-mono font-medium">{s.node}</span>
                  <Badge>{t(`flows.step_status.${s.status}`, { defaultValue: s.status })}</Badge>
                  {s.attempt > 1 && <Badge tone="warning">#{s.attempt}</Badge>}
                  <span className="ms-auto text-xs text-muted-foreground tabular-nums">{s.ms} ms</span>
                </div>
                {s.error && <p className="mt-1 text-xs text-danger">{s.error}</p>}
                {s.output !== null && s.output !== undefined && s.status !== 'waiting' && (
                  <pre dir="ltr" className="mt-1 max-h-40 overflow-auto rounded-md bg-muted p-2 text-[11.5px] leading-relaxed">{JSON.stringify(s.output, null, 2)}</pre>
                )}
              </li>
            ))}
          </ol>
          <details className="rounded-md border">
            <summary className="cursor-pointer px-3 py-2 text-sm font-medium">{t('flows.trigger_data')}</summary>
            <pre dir="ltr" className="max-h-64 overflow-auto border-t p-3 text-[11.5px]">{JSON.stringify(r.context['$trigger'], null, 2)}</pre>
          </details>
        </div>
      )}
    </Sheet>
  )
}

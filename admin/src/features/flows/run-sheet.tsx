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

/** One run, refreshed while it is running. */
export function useRun(id: number | null) {
  return useQuery({
    queryKey: ['run', id],
    queryFn: () => api.get<{ data: RunDetail }>(`/admin/flows/runs/${id}`).then((r) => r.data),
    enabled: !!id,
    refetchInterval: (q) => (q.state.data?.status === 'running' ? 1500 : false),
  })
}

/** Approve, reject or retry a run. */
export function useRunAction(id: number | null) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (a: { kind: 'approve' | 'retry'; approved?: boolean }) =>
      a.kind === 'approve' ? api.post(`/admin/flows/runs/${id}/approve`, { approved: a.approved }) : api.post(`/admin/flows/runs/${id}/retry`),
    onSuccess: () => setTimeout(() => {
      void qc.invalidateQueries({ queryKey: ['run', id] })
      void qc.invalidateQueries({ queryKey: ['runs'] })
    }, 600),
  })
}

/** Buttons for a run that waits for approval or has failed. */
export function RunActions({ run, act, size }: { run: RunDetail; act: ReturnType<typeof useRunAction>; size?: 'sm' }) {
  const { t } = useTranslation()
  return (
    <>
      {run.status === 'waiting' && run.waiting_for === 'approval' && (
        <>
          <Button size={size} variant="outline" disabled={act.isPending} onClick={() => act.mutate({ kind: 'approve', approved: false })}><X />{t('flows.reject')}</Button>
          <Button size={size} disabled={act.isPending} onClick={() => act.mutate({ kind: 'approve', approved: true })}><Check />{t('flows.approve')}</Button>
        </>
      )}
      {run.status === 'failed' && <Button size={size} variant="outline" disabled={act.isPending} onClick={() => act.mutate({ kind: 'retry' })}><RotateCcw />{t('flows.retry')}</Button>}
    </>
  )
}

/** Step timeline of a run. `compact` folds outputs; `onStep` makes steps clickable. */
export function RunSteps({ run, compact, onStep }: { run: RunDetail; compact?: boolean; onStep?: (node: string) => void }) {
  const { t, i18n } = useTranslation()
  const time = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'short', timeStyle: 'medium' })
  return (
    <div className="space-y-3">
      {run.error && <ErrorNote>{run.error}</ErrorNote>}
      {run.status === 'waiting' && (
        <p className="flex items-center gap-2 rounded-md bg-warning/15 px-3 py-2 text-sm">
          {run.waiting_for === 'approval' ? <Hand className="size-4 shrink-0" /> : <Clock className="size-4 shrink-0" />}
          {run.waiting_for === 'approval' ? t('flows.waiting_approval') : t('flows.waiting_until', { at: run.resume_at ? time.format(new Date(run.resume_at)) : '' })}
        </p>
      )}
      <ol className="relative space-y-3 border-s ps-5">
        {run.steps.map((s, i) => {
          const output = s.output !== null && s.output !== undefined && s.status !== 'waiting'
          const json = output ? JSON.stringify(s.output, null, 2) : ''
          return (
            <li key={i} className="relative">
              <span className={cn('absolute -start-[27px] top-1 grid size-4 place-items-center rounded-full ring-4 ring-card',
                s.status === 'failed' || s.status === 'rejected' ? 'bg-danger' : s.status === 'waiting' ? 'bg-warning' : 'bg-success')}>
                {s.status === 'failed' ? <CircleAlert className="size-3 text-white" /> : <Check className="size-2.5 text-white" />}
              </span>
              <div className="flex min-w-0 items-center gap-2 text-sm">
                {onStep ? (
                  <button type="button" dir="ltr" onClick={() => onStep(s.node)} className="truncate rounded font-mono font-medium hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">{s.node}</button>
                ) : (
                  <span dir="ltr" className="truncate font-mono font-medium">{s.node}</span>
                )}
                <Badge>{t(`flows.step_status.${s.status}`, { defaultValue: s.status })}</Badge>
                {s.attempt > 1 && <Badge tone="warning">#{s.attempt}</Badge>}
                <span className="ms-auto shrink-0 text-xs text-muted-foreground tabular-nums">{s.ms} ms</span>
              </div>
              {s.error && <p className="mt-1 break-words text-xs text-danger">{s.error}</p>}
              {output && (compact ? (
                <details className="mt-1 text-xs">
                  <summary className="cursor-pointer text-muted-foreground hover:text-foreground">{t('flows.output')}</summary>
                  <pre dir="ltr" className="mt-1 max-h-40 overflow-auto rounded-md bg-muted p-2 text-[11px] leading-relaxed">{json}</pre>
                </details>
              ) : (
                <pre dir="ltr" className="mt-1 max-h-40 overflow-auto rounded-md bg-muted p-2 text-[11.5px] leading-relaxed">{json}</pre>
              ))}
            </li>
          )
        })}
      </ol>
    </div>
  )
}

export function RunSheet({ id, onClose }: { id: number | null; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const run = useRun(id)
  const act = useRunAction(id)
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
          {r && <span className="me-auto flex gap-2"><RunActions run={r} act={act} /></span>}
          <Button variant="outline" onClick={onClose}>{t('common.close')}</Button>
        </>
      }
    >
      {!r ? (
        <Skeleton className="h-64" />
      ) : (
        <div className="space-y-4">
          {act.error && <ErrorNote>{act.error instanceof ApiError ? act.error.message : String(act.error)}</ErrorNote>}
          <RunSteps run={r} />
          <details className="rounded-md border">
            <summary className="cursor-pointer px-3 py-2 text-sm font-medium">{t('flows.trigger_data')}</summary>
            <pre dir="ltr" className="max-h-64 overflow-auto border-t p-3 text-[11.5px]">{JSON.stringify(r.context['$trigger'], null, 2)}</pre>
          </details>
        </div>
      )}
    </Sheet>
  )
}

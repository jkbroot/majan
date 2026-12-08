import { ChevronDown, Maximize2, Play } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Badge, EmptyState, ErrorNote, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'

import { RunActions, RunSteps, STATUS_TONE, useRun, useRunAction } from './run-sheet'
import type { RunSummary } from './types'

const DOT: Record<RunSummary['status'], string> = {
  done: 'bg-success', failed: 'bg-danger', waiting: 'bg-warning', running: 'bg-primary animate-pulse',
}

/** Runs of a flow, docked beside the canvas; the open run paints its step statuses on the canvas. */
export function RunLog({ runs, loading, open, onOpen, onDetails, onStep, onClose }: {
  runs: RunSummary[]
  loading: boolean
  open: number | null
  onOpen: (id: number | null) => void
  onDetails: (id: number) => void
  onStep: (node: string) => void
  onClose: () => void
}) {
  const { t, i18n } = useTranslation()
  const time = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'short', timeStyle: 'short' })

  return (
    <Sheet docked narrow open onClose={onClose} title={t('flows.runs')} description={runs.length ? t('flows.runs_shown', { count: runs.length }) : undefined}>
      {loading ? (
        <div className="space-y-2"><Skeleton className="h-12" /><Skeleton className="h-12" /><Skeleton className="h-12" /></div>
      ) : !runs.length ? (
        <EmptyState icon={Play} title={t('flows.no_runs')} />
      ) : (
        <ul className="-mx-4 divide-y border-y">
          {runs.map((r) => {
            const expanded = open === r.id
            return (
              <li key={r.id} className={cn(expanded && 'bg-muted/30')}>
                <button
                  type="button"
                  aria-expanded={expanded}
                  onClick={() => onOpen(expanded ? null : r.id)}
                  className="flex w-full items-center gap-2.5 px-4 py-2.5 text-start text-sm hover:bg-muted/50 focus-visible:bg-muted/50 focus-visible:outline-none"
                >
                  <span className={cn('size-2 shrink-0 rounded-full', DOT[r.status])} aria-hidden />
                  <span className="font-mono tabular-nums text-muted-foreground">#{r.id}</span>
                  <span className="truncate">{t(`flows.status.${r.status}`)}</span>
                  <span className="ms-auto shrink-0 text-xs tabular-nums text-muted-foreground">{time.format(new Date(r.created_at))}</span>
                  <ChevronDown className={cn('size-4 shrink-0 text-muted-foreground transition-transform', expanded && 'rotate-180')} />
                </button>
                {expanded && <RunDetailPane id={r.id} summary={r} onDetails={() => onDetails(r.id)} onStep={onStep} />}
              </li>
            )
          })}
        </ul>
      )}
    </Sheet>
  )
}

function RunDetailPane({ id, summary, onDetails, onStep }: { id: number; summary: RunSummary; onDetails: () => void; onStep: (node: string) => void }) {
  const { t } = useTranslation()
  const run = useRun(id)
  const act = useRunAction(id)
  const r = run.data
  return (
    <div className="space-y-3 px-4 pb-4 pt-1">
      <div className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
        <Badge tone={STATUS_TONE[summary.status]}>{t(`flows.status.${summary.status}`)}</Badge>
        {summary.waiting_for && <Badge tone="warning">{t(`flows.waiting.${summary.waiting_for}`)}</Badge>}
        <span>{t('flows.steps_count', { count: summary.step_count })}</span>
        <span dir="ltr">v{summary.flow_version}</span>
      </div>
      {!r ? (
        <Skeleton className="h-24" />
      ) : (
        <>
          {act.error && <ErrorNote>{act.error instanceof ApiError ? act.error.message : String(act.error)}</ErrorNote>}
          <RunSteps run={r} compact onStep={onStep} />
          <div className="flex flex-wrap items-center gap-2">
            <RunActions run={r} act={act} size="sm" />
            <Button variant="ghost" size="sm" className="ms-auto" onClick={onDetails}><Maximize2 />{t('flows.run_details')}</Button>
          </div>
        </>
      )}
    </div>
  )
}

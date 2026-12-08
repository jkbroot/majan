// What a model change would do, as the server's schema diff reports it.
// Shared by the snapshot sync page and the branch promote flow, so both read the same.
import { AlertTriangle, ArrowRightLeft } from 'lucide-react'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Badge } from '@/components/ui/misc'
import { cn } from '@/lib/cn'

export type DiffAction = 'create_collection' | 'update_collection' | 'delete_collection' | 'add_field' | 'update_field' | 'delete_field' | 'reorder_fields'

export interface DiffChange {
  action: DiffAction
  collection: string
  field?: string
  destructive: boolean
  skipped: boolean
}

/** The JSON of `POST /admin/schema/diff`. */
export interface SchemaDiff {
  hash: string
  changes: DiffChange[]
  conflicts: { collection: string; field: string; reason: string }[]
}

const TONE: Record<DiffAction, string> = {
  create_collection: 'text-success',
  add_field: 'text-success',
  update_collection: 'text-primary',
  update_field: 'text-primary',
  reorder_fields: 'text-muted-foreground',
  delete_collection: 'text-danger',
  delete_field: 'text-danger',
}

/** Translation keys a caller may swap for its own wording. */
export interface DiffText {
  conflicts: string
  up_to_date: string
  apply: string
  applying: string
  kept: string
}

const SYNC_TEXT: DiffText = {
  conflicts: 'sync.conflicts',
  up_to_date: 'sync.up_to_date',
  apply: 'sync.apply',
  applying: 'sync.applying',
  kept: 'sync.kept',
}

/**
 * Conflicts, or the pending changes with an apply button, then what is kept.
 * `children` sits between the two (an "applied" note, for example).
 */
export function SchemaDiffView({ diff, applying, onApply, text, children }: {
  diff: SchemaDiff
  applying: boolean
  onApply: () => void
  text?: Partial<DiffText>
  children?: ReactNode
}) {
  const { t } = useTranslation()
  const k = { ...SYNC_TEXT, ...text }
  const pending = diff.changes.filter((c) => !c.skipped)
  const kept = diff.changes.filter((c) => c.skipped)
  const destructive = pending.filter((c) => c.destructive)

  return (
    <>
      {diff.conflicts.length > 0 && (
        <div className="space-y-2 rounded-lg border border-danger/40 bg-danger/5 p-3">
          <p className="flex items-center gap-2 text-sm font-medium text-danger"><AlertTriangle className="size-4" />{t(k.conflicts)}</p>
          <ul className="space-y-1 text-sm">
            {diff.conflicts.map((c, i) => <li key={i}><code dir="ltr" className="font-mono text-xs">{c.collection}{c.field && `.${c.field}`}</code> — <span dir="ltr">{c.reason}</span></li>)}
          </ul>
        </div>
      )}

      {diff.conflicts.length === 0 && (
        pending.length === 0
          ? <p className="rounded-lg border bg-muted/40 p-3 text-sm">{t(k.up_to_date)}</p>
          : (
            <div className="space-y-3">
              <ul className="divide-y rounded-lg border text-sm">
                {pending.map((c, i) => (
                  <li key={i} className="flex items-center gap-3 px-3 py-2">
                    <span className={cn('w-28 shrink-0 text-xs font-medium sm:w-40', TONE[c.action])}>{t(`sync.actions.${c.action}`)}</span>
                    <code dir="ltr" className="min-w-0 flex-1 break-all font-mono text-xs">{c.collection}{c.field && `.${c.field}`}</code>
                    {c.destructive && <Badge tone="warning">{t('sync.data_lost')}</Badge>}
                  </li>
                ))}
              </ul>
              <div className="flex flex-wrap items-center gap-3">
                <Button
                  variant={destructive.length ? 'danger' : 'primary'}
                  disabled={applying}
                  onClick={async () => (!destructive.length || await ask(t('sync.confirm_delete', { count: destructive.length }), { danger: true })) && onApply()}
                >
                  <ArrowRightLeft />{applying ? t(k.applying) : t(k.apply, { count: pending.length })}
                </Button>
                <span className="text-xs text-muted-foreground">{t('sync.one_transaction')}</span>
              </div>
            </div>
          )
      )}
      {children}
      {kept.length > 0 && (
        <details className="text-sm">
          <summary className="cursor-pointer text-muted-foreground">{t(k.kept, { count: kept.length })}</summary>
          <ul className="mt-2 space-y-1">
            {kept.map((c, i) => <li key={i}><code dir="ltr" className="font-mono text-xs">{c.collection}{c.field && `.${c.field}`}</code></li>)}
          </ul>
        </details>
      )}
    </>
  )
}

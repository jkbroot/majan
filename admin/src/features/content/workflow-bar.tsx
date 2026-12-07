// The item's workflow state and the transitions the signed-in admin may take
// from it. A transition is an ordinary update of the state field; the server
// checks it (`majan_core::workflow`).
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Lock } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { api, ApiError } from '@/lib/api'
import { label } from '@/lib/schema'
import type { Workflow } from '@/lib/types'
import { stateLabel, stateOf } from '@/lib/workflow'

interface Info {
  field: string
  state: string
  locked: boolean
  transitions: { to: string; labels?: Record<string, string> }[]
}

export function WorkflowBar({ collection, id, workflow, dirty, onMoved }: {
  collection: string
  id: string
  workflow: Workflow
  /** Unsaved edits: moving first would leave them behind. */
  dirty: boolean
  onMoved: () => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const info = useQuery({
    queryKey: ['workflow', collection, id],
    queryFn: () => api.get<{ data: Info }>(`/admin/items/${collection}/${id}/workflow`).then((r) => r.data),
  })
  const move = useMutation({
    mutationFn: (to: string) => api.patch(`/admin/items/${collection}/${id}`, { [workflow.field]: to }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['workflow', collection, id] })
      await qc.invalidateQueries({ queryKey: ['items', collection] })
      onMoved()
    },
  })
  if (!info.data) return null
  const state = stateOf(workflow, info.data.state)
  const color = state.color ?? '#78716c'

  return (
    <div className="mb-4 flex flex-wrap items-center gap-3 rounded-lg border bg-card px-4 py-2.5">
      <span className="text-sm text-muted-foreground">{t('workflow.state')}</span>
      <span className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-sm font-medium"
        style={{ backgroundColor: `${color}1f`, color }}>
        <span className="size-2 rounded-full" style={{ backgroundColor: color }} />
        {stateLabel(state, locale)}
        {info.data.locked && <Lock className="size-3.5" aria-label={t('workflow.locked')} />}
      </span>
      {info.data.locked && <span className="text-xs text-muted-foreground">{t('workflow.locked_note')}</span>}
      <span className="flex-1" />
      {move.error && <span role="alert" className="text-xs text-danger">{move.error instanceof ApiError ? move.error.message : String(move.error)}</span>}
      {info.data.transitions.map((x) => {
        const target = stateOf(workflow, x.to)
        return (
          <Button key={x.to} size="sm" variant="outline" disabled={dirty || move.isPending} title={dirty ? t('kinds.save_first') : undefined}
            onClick={() => move.mutate(x.to)}>
            {label(x.labels, locale, t('workflow.move_to', { state: stateLabel(target, locale) }))}
          </Button>
        )
      })}
    </div>
  )
}

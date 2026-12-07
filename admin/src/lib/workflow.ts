// Editorial workflow (rules in `majan_core::workflow`): items move between
// states only along transitions, some of them limited to access policies.
import { label } from './schema'
import type { Collection, Field, Workflow, WorkflowState } from './types'

/** Fields that can hold the state: plain string columns. */
export const workflowFields = (c: Collection): Field[] =>
  c.fields.filter((f) => f.type === 'string' && !f.relation && !f.translations)

/** The state a stored value stands for; unknown values count as the initial state. */
export function stateOf(w: Workflow, value: unknown): WorkflowState {
  return w.states.find((s) => s.value === value) ?? w.states.find((s) => s.value === w.initial) ?? w.states[0]
}

export const stateLabel = (s: WorkflowState, locale: string) => label(s.labels, locale, s.value)

/** A starting point: draft, in review, published (locked). */
export function editorialWorkflow(field: string): Workflow {
  return {
    field,
    initial: 'draft',
    states: [
      { value: 'draft', labels: { ar: 'مسودة', en: 'Draft' }, color: '#78716c' },
      { value: 'review', labels: { ar: 'قيد المراجعة', en: 'In review' }, color: '#d97706' },
      { value: 'published', labels: { ar: 'منشور', en: 'Published' }, color: '#059669', locked: true },
    ],
    transitions: [
      { from: 'draft', to: 'review', labels: { ar: 'إرسال للمراجعة', en: 'Send for review' } },
      { from: 'review', to: 'draft', labels: { ar: 'إعادة للكاتب', en: 'Send back' } },
      { from: 'review', to: 'published', labels: { ar: 'اعتماد ونشر', en: 'Approve and publish' } },
      { from: 'published', to: 'draft', labels: { ar: 'سحب النشر', en: 'Unpublish' } },
    ],
  }
}

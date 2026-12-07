// The panel assistant. It acts as the signed-in admin through the same tools
// as MCP: reads run at once, changes come back as a plan the admin approves.
// Replies are shown as plain text (no Markdown, links or images), since item
// content the model read may have been written by anyone.
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Check, Languages, Send, Sparkles, Trash2, X } from 'lucide-react'
import { type KeyboardEvent, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useLocation } from 'react-router'

import { Button } from '@/components/ui/button'
import { Textarea } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { api } from '@/lib/api'
import { cn } from '@/lib/cn'
import { useServerInfo } from '@/lib/server-info'
import type { Field } from '@/lib/types'

interface ModelStep { action: string; collection: string; field?: string }
interface Change {
  action: 'create' | 'update' | 'delete' | 'model'
  collection?: string
  id?: number
  data?: Record<string, unknown>
  /** Model changes: the collection definitions and what the diff found. */
  collections?: { name: string }[]
  summary?: ModelStep[]
}
interface Plan { id: string; changes: Change[]; expires_in: number }
interface Step { tool: string; collection?: string; error: boolean }
interface Answer { reply: string; status: 'done' | 'cut' | 'unfinished'; plan: Plan | null; steps: Step[] }
interface StepResult { status: 'done' | 'failed' | 'skipped'; error?: string }
interface Applied { results: StepResult[]; done: number; failed: boolean }

type Entry =
  | { role: 'user'; text: string }
  | { role: 'assistant'; text: string; status: Answer['status']; steps: Step[]; plan: Plan | null; outcome?: 'applied' | 'discarded'; applied?: Applied }

const MAX = 8000

export function useAssistantEnabled(): boolean {
  return !!useServerInfo().data?.assistant
}

/** The collection and item of the page the admin has open, if any. */
function pageOf(pathname: string): { collection?: string; item?: number } {
  const m = /^\/content\/([a-z0-9_]+)(?:\/(\d+))?/.exec(pathname)
  if (!m) return {}
  return { collection: m[1], item: m[2] ? Number(m[2]) : undefined }
}

/** The text of an entry as sent back to the server: never empty. */
function turnText(e: Entry, t: (k: string) => string): string {
  if (e.role === 'user') return e.text
  return e.text.trim() || (e.plan ? t('assistant.plan_only') : '…')
}

export function AssistantButton() {
  const { t } = useTranslation()
  const enabled = useAssistantEnabled()
  const [open, setOpen] = useState(false)
  const [entries, setEntries] = useState<Entry[]>([])
  if (!enabled) return null
  return (
    <>
      <Button variant="ghost" size="icon" onClick={() => setOpen(true)} aria-label={t('assistant.title')} title={t('assistant.title')}>
        <Sparkles />
      </Button>
      <AssistantSheet open={open} onClose={() => setOpen(false)} entries={entries} setEntries={setEntries} />
    </>
  )
}

function AssistantSheet({ open, onClose, entries, setEntries }: {
  open: boolean
  onClose: () => void
  entries: Entry[]
  setEntries: (f: (prev: Entry[]) => Entry[]) => void
}) {
  const { t } = useTranslation()
  const { pathname } = useLocation()
  const [text, setText] = useState('')
  // A note for the next turn, after the admin approved or discarded a plan.
  const [note, setNote] = useState('')
  const end = useRef<HTMLDivElement>(null)

  const ask = useMutation({
    mutationFn: (list: Entry[]) => {
      const messages = list.map((e) => ({ role: e.role, text: turnText(e, t) }))
      return api.post<Answer>('/admin/assistant', { messages, ...pageOf(pathname) })
    },
    onSuccess: (a) => setEntries((prev) => [...prev, { role: 'assistant', text: a.reply, status: a.status, steps: a.steps, plan: a.plan }]),
    onError: () => setEntries((prev) => prev.slice(0, -1)),
  })

  useEffect(() => { end.current?.scrollIntoView({ block: 'end' }) }, [entries.length, ask.isPending])

  const send = () => {
    const body = text.trim()
    if (!body || ask.isPending) return
    const full = note ? `${note}\n\n${body}` : body
    const next: Entry[] = [...entries, { role: 'user', text: full }]
    setEntries(() => next)
    setText('')
    setNote('')
    ask.mutate(next)
  }
  const onKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault()
      send()
    }
  }
  const settle = (index: number, outcome: 'applied' | 'discarded', applied?: Applied) => {
    setEntries((prev) => prev.map((e, i) => (i === index && e.role === 'assistant' ? { ...e, outcome, applied } : e)))
    setNote(outcome === 'applied'
      ? t('assistant.note_applied', { done: applied?.done ?? 0, total: applied?.results.length ?? 0 })
      : t('assistant.note_discarded'))
  }

  return (
    <Sheet
      open={open}
      onClose={onClose}
      title={<span className="flex items-center gap-2"><Sparkles className="size-4 text-primary" />{t('assistant.title')}</span>}
      description={t('assistant.description')}
      footer={
        <div className="w-full space-y-2">
          {ask.error && <ErrorNote>{ask.error.message}</ErrorNote>}
          <Textarea
            rows={3}
            value={text}
            maxLength={MAX}
            // Empty, it follows the page direction so the placeholder reads right.
            dir={text ? 'auto' : undefined}
            placeholder={t('assistant.placeholder')}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={onKey}
            disabled={ask.isPending}
          />
          <div className="flex items-center justify-between gap-2">
            <Button variant="ghost" size="sm" disabled={!entries.length || ask.isPending} onClick={() => { setEntries(() => []); setNote('') }}>
              <Trash2 />{t('assistant.clear')}
            </Button>
            <Button size="sm" disabled={!text.trim() || ask.isPending} onClick={send}>
              <Send className="rtl:-scale-x-100" />{t('assistant.send')}
            </Button>
          </div>
        </div>
      }
    >
      <div className="space-y-4">
        {!entries.length && <p className="text-sm text-muted-foreground">{t('assistant.empty')}</p>}
        {entries.map((e, i) => (e.role === 'user' ? (
          <div key={i} className="ms-8 whitespace-pre-wrap rounded-lg bg-primary/10 px-3 py-2 text-sm" dir="auto">{e.text}</div>
        ) : (
          <div key={i} className="space-y-2">
            {!!e.steps.length && (
              <div className="flex flex-wrap gap-1">
                {e.steps.map((s, j) => (
                  <span key={j} className={cn('rounded bg-muted px-1.5 py-0.5 font-mono text-[11px] text-muted-foreground', s.error && 'text-danger')}>
                    {s.tool}{s.collection ? ` · ${s.collection}` : ''}
                  </span>
                ))}
              </div>
            )}
            {e.text && <div className="whitespace-pre-wrap text-sm leading-relaxed" dir="auto">{e.text}</div>}
            {e.status !== 'done' && <p className="text-xs text-warning">{t(`assistant.status_${e.status}`)}</p>}
            {e.plan && <PlanCard plan={e.plan} outcome={e.outcome} applied={e.applied} onSettled={(o, a) => settle(i, o, a)} />}
          </div>
        )))}
        {ask.isPending && <p className="animate-pulse text-sm text-muted-foreground">{t('assistant.thinking')}</p>}
        <div ref={end} />
      </div>
    </Sheet>
  )
}

function PlanCard({ plan, outcome, applied, onSettled }: {
  plan: Plan
  outcome?: 'applied' | 'discarded'
  applied?: Applied
  onSettled: (o: 'applied' | 'discarded', a?: Applied) => void
}) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const apply = useMutation({
    mutationFn: () => api.post<Applied>(`/admin/assistant/plans/${plan.id}/apply`),
    onSuccess: (a) => {
      onSettled('applied', a)
      void qc.invalidateQueries({ queryKey: ['items'] })
      void qc.invalidateQueries({ queryKey: ['item'] })
    },
  })
  const discard = useMutation({
    mutationFn: () => api.delete(`/admin/assistant/plans/${plan.id}`),
    onSettled: () => onSettled('discarded'),
  })
  return (
    <div className="rounded-lg border bg-card">
      <div className="border-b px-3 py-2 text-xs font-medium">{t('assistant.plan', { count: plan.changes.length })}</div>
      <ol className="divide-y">
        {plan.changes.map((c, i) => {
          const r = applied?.results[i]
          return (
            <li key={i} className="space-y-1 px-3 py-2 text-xs">
              <div className="flex items-center gap-2">
                <span className={cn('rounded px-1.5 py-0.5 font-medium',
                  c.action === 'delete' ? 'bg-danger/15 text-danger' : c.action === 'create' ? 'bg-success/15 text-success' : c.action === 'model' ? 'bg-warning/15 text-warning' : 'bg-primary/15 text-primary')}>
                  {t(`assistant.action_${c.action}`)}
                </span>
                <span className="font-mono">{c.action === 'model' ? (c.collections ?? []).map((x) => x.name).join('، ') : `${c.collection}${c.id ? ` #${c.id}` : ''}`}</span>
                {r && <span className={cn('ms-auto', r.status === 'done' ? 'text-success' : r.status === 'failed' ? 'text-danger' : 'text-muted-foreground')}>{t(`assistant.result_${r.status}`)}</span>}
              </div>
              {c.summary && (
                <ul className="space-y-0.5 ps-1">
                  {c.summary.map((m, j) => (
                    <li key={j} className="font-mono text-[11px] text-muted-foreground">
                      {t(`assistant.model_${m.action}`, { defaultValue: m.action })} · {m.collection}{m.field ? `.${m.field}` : ''}
                    </li>
                  ))}
                </ul>
              )}
              {c.data && <pre dir="ltr" className="max-h-40 overflow-auto rounded bg-muted p-2 font-mono text-[11px]">{JSON.stringify(c.data, null, 2)}</pre>}
              {r?.error && <p className="text-danger" dir="auto">{r.error}</p>}
            </li>
          )
        })}
      </ol>
      <div className="flex items-center justify-end gap-2 border-t px-3 py-2">
        {apply.error && <span className="me-auto text-xs text-danger">{apply.error.message}</span>}
        {outcome === 'discarded' && <span className="text-xs text-muted-foreground">{t('assistant.discarded')}</span>}
        {outcome === 'applied' && <span className="text-xs text-muted-foreground">{t('assistant.applied', { done: applied?.done ?? 0, total: plan.changes.length })}</span>}
        {!outcome && (
          <>
            <Button size="sm" variant="ghost" disabled={apply.isPending || discard.isPending} onClick={() => discard.mutate()}>
              <X />{t('assistant.discard')}
            </Button>
            <Button size="sm" disabled={apply.isPending || discard.isPending} onClick={() => apply.mutate()}>
              <Check />{apply.isPending ? t('assistant.applying') : t('assistant.approve')}
            </Button>
          </>
        )}
      </div>
    </div>
  )
}

/** Translatable fields with text in some language and none in another. */
function lacking(fields: Field[], values: Record<string, unknown>, locales: string[]): Record<string, Record<string, string>> {
  const out: Record<string, Record<string, string>> = {}
  for (const f of fields) {
    if (!f.translations || f.meta?.readonly) continue
    const v = values[f.name]
    if (!v || typeof v !== 'object') continue
    const map = v as Record<string, unknown>
    const only = f.translations.only?.length ? locales.filter((l) => f.translations!.only!.includes(l)) : locales
    const filled = only.filter((l) => typeof map[l] === 'string' && (map[l] as string).trim())
    if (filled.length && filled.length < only.length) out[f.name] = Object.fromEntries(Object.entries(map).filter(([, s]) => typeof s === 'string')) as Record<string, string>
  }
  return out
}

/**
 * Fills the missing languages of translatable fields in the unsaved form.
 * Nothing is saved: the admin reviews the text and saves the form.
 */
export function TranslateButton({ collection, fields, values, locales, onFill }: {
  collection: string
  fields: Field[]
  values: Record<string, unknown>
  locales: string[]
  onFill: (field: string, value: Record<string, string>) => void
}) {
  const { t } = useTranslation()
  const enabled = useAssistantEnabled()
  const todo = lacking(fields, values, locales)
  const run = useMutation({
    mutationFn: () => api.post<{ fields: Record<string, Record<string, string>> }>('/admin/assistant/translate', { collection, values: todo }),
    onSuccess: (r) => {
      for (const [name, filled] of Object.entries(r.fields)) onFill(name, { ...todo[name], ...filled })
    },
  })
  if (!enabled || !Object.keys(todo).length) return null
  return (
    <Button variant="outline" disabled={run.isPending} onClick={() => run.mutate()} title={run.error?.message ?? t('assistant.translate_hint')}>
      <Languages />{run.isPending ? t('assistant.translating') : t('assistant.translate')}
    </Button>
  )
}

/** Suggests help text for a collection or field (platform admins). */
export function SuggestNotes({ collection, field, onFill }: {
  collection: string
  field?: string
  onFill: (notes: Record<string, string>) => void
}) {
  const { t } = useTranslation()
  const enabled = useAssistantEnabled()
  const run = useMutation({
    mutationFn: () => api.post<{ notes: Record<string, string> }>('/admin/assistant/describe', { collection, field }),
    onSuccess: (r) => onFill(r.notes),
  })
  if (!enabled) return null
  return (
    <Button type="button" size="sm" variant="ghost" disabled={run.isPending} onClick={() => run.mutate()} title={run.error?.message}>
      <Sparkles />{run.isPending ? t('assistant.suggesting') : t('assistant.suggest_notes')}
    </Button>
  )
}

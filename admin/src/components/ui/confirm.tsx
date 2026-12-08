// The panel's own confirm and prompt, in place of the browser's: `await ask(...)`
// and `await askText(...)` from anywhere, shown by one <AskHost /> at the root.
import { type FormEvent, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from './button'
import { Dialog } from './dialog'
import { FormRow, Input } from './input'

export interface AskOptions {
  /** Deletes or takes something away: a red action, with the focus on Cancel. */
  danger?: boolean
  /** The action's label; "Confirm" when absent. */
  action?: string
  title?: string
  /** A notice with one button (no Cancel). */
  notice?: boolean
}

interface TextOptions {
  initial?: string
  placeholder?: string
  action?: string
  title?: string
  /** An empty answer is an answer (`''`), not a cancel. */
  allowEmpty?: boolean
  /** Keys, links and code read left to right in any language. */
  ltr?: boolean
}

type Request =
  | { id: number; kind: 'confirm'; message: string; options: AskOptions; done: (ok: boolean) => void }
  | { id: number; kind: 'text'; label: string; options: TextOptions; done: (value: string | null) => void }

let current: Request | null = null
let seq = 0
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((l) => l())
const subscribe = (l: () => void) => {
  listeners.add(l)
  return () => listeners.delete(l)
}

function open(r: Request) {
  r.id = ++seq
  // A second question answers the first as cancelled.
  if (current) current.kind === 'confirm' ? current.done(false) : current.done(null)
  current = r
  emit()
}

function finish(r: Request) {
  if (current !== r) return
  current = null
  emit()
}

/** Asks for a yes; resolves false when cancelled or closed. */
export function ask(message: string, options: AskOptions = {}): Promise<boolean> {
  return new Promise((resolve) => open({ id: 0, kind: 'confirm', message, options, done: resolve }))
}

/** Shows a notice with one button. */
export function tell(message: string, title?: string): Promise<void> {
  return ask(message, { notice: true, title }).then(() => undefined)
}

/** Asks for one line of text; resolves null when cancelled or left empty. */
export function askText(label: string, options: TextOptions = {}): Promise<string | null> {
  return new Promise((resolve) => open({ id: 0, kind: 'text', label, options, done: resolve }))
}

export function AskHost() {
  const r = useSyncExternalStore(subscribe, () => current)
  if (!r) return null
  return r.kind === 'confirm' ? <Confirm key={r.id} r={r} /> : <TextAsk key={r.id} r={r} />
}

function Confirm({ r }: { r: Extract<Request, { kind: 'confirm' }> }) {
  const { t } = useTranslation()
  const cancel = useRef<HTMLButtonElement>(null)
  const go = useRef<HTMLButtonElement>(null)
  const { danger, action, title, notice } = r.options
  useEffect(() => {
    // After the dialog's own first focus: Cancel for a danger, else the action.
    const frame = requestAnimationFrame(() => (danger ? cancel : go).current?.focus())
    return () => cancelAnimationFrame(frame)
  }, [danger])
  const answer = (yes: boolean) => {
    r.done(yes)
    finish(r)
  }
  return (
    <Dialog
      open
      small
      onClose={() => answer(false)}
      title={title ?? (notice ? t('common.notice') : t('common.confirm_title'))}
      footer={
        <>
          {!notice && <Button ref={cancel} variant="outline" onClick={() => answer(false)}>{t('common.cancel')}</Button>}
          <Button ref={go} variant={danger ? 'danger' : 'primary'} onClick={() => answer(true)}>{action ?? (notice ? t('common.ok') : t('common.confirm'))}</Button>
        </>
      }
    >
      <p className="text-sm leading-relaxed">{r.message}</p>
    </Dialog>
  )
}

function TextAsk({ r }: { r: Extract<Request, { kind: 'text' }> }) {
  const { t } = useTranslation()
  const [text, setText] = useState(r.options.initial ?? '')
  const empty = !text.trim() && !r.options.allowEmpty
  const answer = (yes: boolean) => {
    r.done(yes && !empty ? text.trim() : null)
    finish(r)
  }
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (!empty) answer(true)
  }
  return (
    <Dialog
      open
      small
      onClose={() => answer(false)}
      title={r.options.title ?? r.label}
      footer={
        <>
          <Button variant="outline" onClick={() => answer(false)}>{t('common.cancel')}</Button>
          <Button type="submit" form="ask-text" disabled={empty}>{r.options.action ?? t('common.confirm')}</Button>
        </>
      }
    >
      <form id="ask-text" onSubmit={submit}>
        <FormRow label={r.options.title ? r.label : undefined}>
          <Input value={text} dir={r.options.ltr ? 'ltr' : undefined} onFocus={(e) => e.target.select()} placeholder={r.options.placeholder} aria-label={r.options.title ? undefined : r.label} onChange={(e) => setText(e.target.value)} />
        </FormRow>
      </form>
    </Dialog>
  )
}

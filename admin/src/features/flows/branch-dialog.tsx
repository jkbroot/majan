import { type FormEvent, type ReactNode, useCallback, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input } from '@/components/ui/input'

/** Asks for the value of a new switch branch; resolves to null when cancelled. */
export function useBranchPrompt(): [ReactNode, (taken: string[]) => Promise<string | null>] {
  const { t } = useTranslation()
  const [state, setState] = useState<{ taken: string[] } | null>(null)
  const [value, setValue] = useState('')
  const resolve = useRef<((v: string | null) => void) | null>(null)

  const ask = useCallback((taken: string[]) => {
    resolve.current?.(null)
    setValue('')
    setState({ taken })
    return new Promise<string | null>((r) => { resolve.current = r })
  }, [])

  const finish = (v: string | null) => {
    resolve.current?.(v)
    resolve.current = null
    setState(null)
  }

  const v = value.trim()
  const error = !v ? null : v === '*' ? t('flows.branch_reserved') : state?.taken.includes(v) ? t('flows.branch_taken') : null
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (v && !error) finish(v)
  }

  const node = (
    <Dialog
      small
      open={!!state}
      onClose={() => finish(null)}
      title={t('flows.add_branch')}
      footer={
        <>
          <Button variant="outline" onClick={() => finish(null)}>{t('model.cancel')}</Button>
          <Button type="submit" form="branch-form" disabled={!v || !!error}>{t('flows.add_branch')}</Button>
        </>
      }
    >
      <form id="branch-form" onSubmit={submit}>
        <FormRow label={t('flows.branch_value')} error={error ?? undefined}>
          <Input dir="auto" value={value} onChange={(e) => setValue(e.target.value)} />
        </FormRow>
      </form>
    </Dialog>
  )
  // Portaled so it takes the page direction, not the canvas's forced LTR.
  return [state ? createPortal(node, document.body) : null, ask]
}

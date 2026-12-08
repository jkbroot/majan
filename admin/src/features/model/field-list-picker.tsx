// An ordered pick of fields: chips that move and go, and a menu to add one.
import { ArrowLeft, ArrowRight, X } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Select } from '@/components/ui/input'

export interface FieldChoice { name: string; label: string }

export function FieldListPicker({ choices, value, onChange, max, placeholder }: {
  choices: FieldChoice[]
  value: string[]
  onChange: (next: string[]) => void
  max?: number
  placeholder?: string
}) {
  const { t, i18n } = useTranslation()
  const rtl = i18n.dir() === 'rtl'
  const labelOf = (n: string) => choices.find((c) => c.name === n)?.label ?? n
  const move = (i: number, by: number) => {
    const next = [...value]
    const [x] = next.splice(i, 1)
    next.splice(i + by, 0, x)
    onChange(next)
  }
  const left = value.filter((n) => !choices.some((c) => c.name === n))
  const free = choices.filter((c) => !value.includes(c.name))
  const full = max !== undefined && value.length >= max
  // Earlier means toward the reading start: the right in Arabic.
  const Earlier = rtl ? ArrowRight : ArrowLeft
  const Later = rtl ? ArrowLeft : ArrowRight
  return (
    <div className="flex flex-wrap items-center gap-1.5 rounded-md border border-input bg-card p-1.5 shadow-xs">
      {value.map((n, i) => (
        <span key={n} className="inline-flex items-center gap-0.5 rounded-md bg-accent py-0.5 ps-2 pe-1 text-xs font-medium text-accent-foreground">
          <span className="me-1 text-[10px] text-muted-foreground tabular-nums">{i + 1}</span>
          <bdi className={left.includes(n) ? 'text-danger line-through' : undefined}>{labelOf(n)}</bdi>
          <button type="button" disabled={i === 0} aria-label={t('presentation.earlier')} onClick={() => move(i, -1)} className="cursor-pointer rounded p-0.5 hover:bg-card disabled:invisible"><Earlier className="size-3" /></button>
          <button type="button" disabled={i === value.length - 1} aria-label={t('presentation.later')} onClick={() => move(i, 1)} className="cursor-pointer rounded p-0.5 hover:bg-card disabled:invisible"><Later className="size-3" /></button>
          <button type="button" aria-label={`${t('presentation.remove')} ${labelOf(n)}`} onClick={() => onChange(value.filter((x) => x !== n))} className="cursor-pointer rounded p-0.5 hover:bg-card"><X className="size-3" /></button>
        </span>
      ))}
      {!full && free.length > 0 && (
        <Select aria-label={placeholder ?? t('presentation.add_field')} className="h-7 w-auto min-w-36 border-dashed text-xs shadow-none" value=""
          onChange={(e) => e.target.value && onChange([...value, e.target.value])}>
          <option value="">+ {placeholder ?? t('presentation.add_field')}</option>
          {free.map((c) => <option key={c.name} value={c.name}>{c.label}</option>)}
        </Select>
      )}
      {!value.length && (full || !free.length) && <span className="px-1.5 text-xs text-muted-foreground">—</span>}
    </div>
  )
}

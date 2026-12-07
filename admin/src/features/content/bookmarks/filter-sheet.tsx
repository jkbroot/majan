// Narrowing the list: conditions on fields, all of which must hold.
import { Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Input, Select } from '@/components/ui/input'
import { Sheet } from '@/components/ui/sheet'
import { choiceLabel } from '@/lib/interfaces'
import { fieldLabel } from '@/lib/schema'
import type { Collection, Field } from '@/lib/types'

import { type Condition, filterFields, type FilterJson, fromFilter, needsValue, type Op, opsFor, toFilter, typed } from './bookmarks'

export function FilterSheet({ open, onClose, collection: c, filter, onApply, locale }: {
  open: boolean
  onClose: () => void
  collection: Collection
  filter: FilterJson | null
  onApply: (f: FilterJson | null) => void
  locale: string
}) {
  const { t } = useTranslation()
  const fields = filterFields(c)
  const parsed = fromFilter(filter)
  const [rows, setRows] = useState<Condition[]>(parsed ?? [])
  const [prevOpen, setPrevOpen] = useState(open)
  // Each opening starts from the filter in use.
  if (open !== prevOpen) {
    setPrevOpen(open)
    if (open) setRows(fromFilter(filter) ?? [])
  }
  const fieldOf = (n: string) => fields.find((f) => f.name === n)
  const add = () => {
    const f = fields.find((x) => x.name !== 'id') ?? fields[0]
    if (f) setRows([...rows, { field: f.name, op: opsFor(f)[0], value: '' }])
  }
  const put = (i: number, next: Partial<Condition>) => setRows(rows.map((r, j) => (j === i ? { ...r, ...next } : r)))

  return (
    <Sheet
      open={open}
      onClose={onClose}
      title={t('bookmarks.filter')}
      description={t('bookmarks.filter_hint')}
      footer={
        <>
          <Button variant="ghost" className="me-auto" onClick={() => { onApply(null); onClose() }}>{t('bookmarks.clear_filter')}</Button>
          <Button onClick={() => { onApply(toFilter(rows.map((r) => { const f = fieldOf(r.field); return f ? { ...r, value: typed(f, r.value) } : r }))); onClose() }}>{t('bookmarks.apply')}</Button>
        </>
      }
    >
      {parsed === null && <p className="mb-3 rounded-md border border-warning/40 bg-warning/10 p-3 text-xs">{t('bookmarks.custom_filter')}</p>}
      <ul className="space-y-3">
        {rows.map((r, i) => {
          const f = fieldOf(r.field)
          return (
            <li key={i} className="space-y-2 rounded-lg border p-3">
              <div className="flex gap-2">
                <Select
                  aria-label={t('bookmarks.field')}
                  value={r.field}
                  onChange={(e) => { const nf = fieldOf(e.target.value); if (nf) put(i, { field: nf.name, op: opsFor(nf)[0], value: '' }) }}
                >
                  {fields.map((x) => <option key={x.name} value={x.name}>{fieldLabel(x, locale)}</option>)}
                </Select>
                <Button variant="ghost" size="icon" aria-label={t('bookmarks.remove_condition')} onClick={() => setRows(rows.filter((_, j) => j !== i))}><Trash2 /></Button>
              </div>
              {f && (
                <div className="flex gap-2">
                  <Select aria-label={t('bookmarks.operator')} className="w-40 shrink-0" value={r.op} onChange={(e) => put(i, { op: e.target.value as Op })}>
                    {opsFor(f).map((op) => <option key={op} value={op}>{t(`bookmarks.ops.${op}`)}</option>)}
                  </Select>
                  {needsValue(r.op) && <ValueInput field={f} value={r.value} onChange={(value) => put(i, { value })} locale={locale} />}
                </div>
              )}
            </li>
          )
        })}
      </ul>
      {!rows.length && <p className="py-4 text-center text-sm text-muted-foreground">{t('bookmarks.no_conditions')}</p>}
      <Button variant="outline" size="sm" className="mt-3" onClick={add} disabled={!fields.length}><Plus />{t('bookmarks.add_condition')}</Button>
    </Sheet>
  )
}

function ValueInput({ field: f, value, onChange, locale }: { field: Field; value: unknown; onChange: (v: unknown) => void; locale: string }) {
  const { t } = useTranslation()
  const label = t('bookmarks.value')
  const choices = f.rules?.choices ?? []
  if (f.type === 'boolean') {
    return (
      <Select aria-label={label} value={value === '' || value == null ? '' : String(value)} onChange={(e) => onChange(e.target.value === '' ? '' : e.target.value === 'true')}>
        <option value="" />
        <option value="true">{t('bookmarks.yes')}</option>
        <option value="false">{t('bookmarks.no')}</option>
      </Select>
    )
  }
  if (choices.length) {
    return (
      <Select aria-label={label} value={value == null ? '' : String(value)} onChange={(e) => onChange(e.target.value === '' ? '' : typed(f, e.target.value))}>
        <option value="" />
        {choices.map((ch) => <option key={String(ch)} value={String(ch)}>{choiceLabel(f, ch, locale)}</option>)}
      </Select>
    )
  }
  if (f.type === 'date') {
    return <Input aria-label={label} type="date" dir="ltr" value={String(value ?? '')} onChange={(e) => onChange(e.target.value)} />
  }
  if (f.type === 'date_time') {
    // Picked in local time, compared as an instant.
    const local = typeof value === 'string' && value ? toLocalInput(value) : ''
    return <Input aria-label={label} type="datetime-local" dir="ltr" value={local} onChange={(e) => onChange(e.target.value ? new Date(e.target.value).toISOString() : '')} />
  }
  const numeric = !!f.relation || ['integer', 'big_integer', 'decimal'].includes(f.type)
  return (
    <Input
      aria-label={label}
      dir="auto"
      inputMode={numeric ? 'decimal' : undefined}
      value={value == null ? '' : String(value)}
      onChange={(e) => onChange(e.target.value)}
    />
  )
}

function toLocalInput(iso: string): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return ''
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`
}

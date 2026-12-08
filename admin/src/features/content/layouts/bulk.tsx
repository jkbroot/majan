// Table helpers: actions on selected rows (one batch request, all or
// nothing) and editing a cell in place (an ordinary item update). The server
// checks every write against the caller's policies and the workflow.
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Pencil, Trash2, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Select } from '@/components/ui/input'
import { api, ApiError } from '@/lib/api'
import { fieldLabel } from '@/lib/schema'
import type { Collection, Field, Row } from '@/lib/types'
import { stateLabel } from '@/lib/workflow'

import { FieldInput } from '../field-input'

const SCALAR = ['string', 'integer', 'big_integer', 'decimal', 'boolean']

/** Fields a table cell can edit in place: plain scalar columns. */
export function inlineEditable(f: Field): boolean {
  return SCALAR.includes(f.type) && !f.relation && !f.translations && !f.meta?.readonly
}

/** Fields the bulk editor offers: columns and many-to-one links. */
function bulkEditable(c: Collection): Field[] {
  return c.fields.filter((f) => f.type !== 'alias' && !f.meta?.readonly && !f.meta?.hidden && (!f.relation || f.relation.kind === 'm2o'))
}

/** The fixed values a field may take: workflow states or `rules.choices`. */
function choicesOf(c: Collection, f: Field, locale: string): { value: unknown; label: string }[] | null {
  const w = c.meta?.workflow
  if (w && w.field === f.name) return w.states.map((s) => ({ value: s.value, label: stateLabel(s, locale) }))
  const list = f.rules?.choices
  return list?.length ? list.map((v) => ({ value: v, label: String(v) })) : null
}

function errorText(e: unknown) {
  return e instanceof ApiError ? e.message : String(e)
}

export function BulkBar({ collection: c, keys, onClear }: { collection: Collection; keys: number[]; onClear: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [editing, setEditing] = useState(false)
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/items/${c.name}`, { keys }),
    onSuccess: async () => {
      onClear()
      await qc.invalidateQueries({ queryKey: ['items', c.name] })
    },
  })
  return (
    <div role="region" aria-label={t('bulk.selected', { count: keys.length })}
      className="flex flex-wrap items-center gap-2 border-b bg-primary/5 px-3 py-2">
      <span className="text-sm font-medium tabular-nums">{t('bulk.selected', { count: keys.length })}</span>
      <Button size="sm" variant="outline" onClick={() => setEditing(true)}><Pencil />{t('bulk.edit')}</Button>
      <Button size="sm" variant="outline" disabled={remove.isPending}
        onClick={() => void ask(t('bulk.delete_confirm', { count: keys.length }), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
        <Trash2 />{t('bulk.delete')}
      </Button>
      {remove.error && <span role="alert" className="text-xs text-danger">{errorText(remove.error)}</span>}
      <Button size="sm" variant="ghost" className="ms-auto" onClick={onClear}><X />{t('bulk.clear')}</Button>
      {editing && <BulkEditDialog collection={c} keys={keys} onClose={() => setEditing(false)} onDone={onClear} />}
    </div>
  )
}

function BulkEditDialog({ collection: c, keys, onClose, onDone }: { collection: Collection; keys: number[]; onClose: () => void; onDone: () => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const fields = bulkEditable(c)
  const [name, setName] = useState(fields[0]?.name ?? '')
  const [value, setValue] = useState<unknown>(null)
  const field = fields.find((f) => f.name === name)
  const choices = field ? choicesOf(c, field, locale) : null
  const save = useMutation({
    mutationFn: () => api.patch(`/admin/items/${c.name}`, { keys, data: { [name]: value } }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['items', c.name] })
      onDone()
      onClose()
    },
  })
  return (
    <Dialog open onClose={onClose} title={t('bulk.edit_title', { count: keys.length })}
      footer={<>
        <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
        <Button disabled={!field || save.isPending} onClick={() => save.mutate()}>{t('bulk.apply')}</Button>
      </>}>
      <div className="space-y-4">
        <FormRow label={t('bulk.field')}>
          <Select value={name} onChange={(e) => { setName(e.target.value); setValue(null) }}>
            {fields.map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>)}
          </Select>
        </FormRow>
        {field && (choices ? (
          <FormRow label={t('bulk.value')}>
            <Select value={choices.findIndex((x) => x.value === value)} onChange={(e) => setValue(choices[Number(e.target.value)]?.value ?? null)}>
              <option value={-1}>—</option>
              {choices.map((x, i) => <option key={i} value={i}>{x.label}</option>)}
            </Select>
          </FormRow>
        ) : (
          <FieldInput key={field.name} field={field} value={value} onChange={setValue} />
        ))}
        <p className="text-xs text-muted-foreground">{t('bulk.all_or_nothing')}</p>
        {save.error && <p role="alert" className="text-sm text-danger">{errorText(save.error)}</p>}
      </div>
    </Dialog>
  )
}

/** Reads typed text as the field's type; empty is null for nullable fields. */
function parse(f: Field, text: string): unknown {
  if (text === '' && f.nullable) return null
  if (f.type === 'integer' || f.type === 'big_integer') return /^-?\d+$/.test(text.trim()) ? Number(text) : text
  if (f.type === 'decimal') return text.trim() !== '' && !Number.isNaN(Number(text)) ? Number(text) : text
  return text
}

/** A cell that turns into an editor on double-click or Enter; Enter or leaving saves, Escape cancels. */
export function InlineCell({ collection: c, field: f, row, children }: { collection: Collection; field: Field; row: Row; children: React.ReactNode }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const [editing, setEditing] = useState(false)
  const [text, setText] = useState('')
  const box = useRef<HTMLInputElement & HTMLSelectElement>(null)
  const choices = choicesOf(c, f, locale)
  const save = useMutation({
    mutationFn: (v: unknown) => api.patch(`/admin/items/${c.name}/${row.id}`, { [f.name]: v }),
    onSuccess: async () => {
      setEditing(false)
      await qc.invalidateQueries({ queryKey: ['items', c.name] })
    },
  })
  useEffect(() => {
    if (!editing) return
    box.current?.focus()
    // Typing replaces the old value.
    if (box.current instanceof HTMLInputElement) box.current.select()
  }, [editing])
  const open = () => {
    save.reset()
    const v = row[f.name]
    setText(v === null || v === undefined ? '' : String(v))
    setEditing(true)
  }
  const commit = (v: unknown) => {
    if (JSON.stringify(v) === JSON.stringify(row[f.name] ?? null)) return setEditing(false)
    save.mutate(v)
  }
  const keys = (e: React.KeyboardEvent) => {
    e.stopPropagation()
    if (e.key === 'Escape') setEditing(false)
  }

  if (!editing) {
    return (
      // A click stays in the cell (the rest of the row opens the item).
      <div tabIndex={0} title={t('bulk.edit_hint')}
        className="-mx-1.5 min-h-5 cursor-text truncate rounded px-1.5 outline-offset-2 hover:bg-accent/60 focus-visible:outline-2 focus-visible:outline-primary"
        onClick={(e) => e.stopPropagation()}
        onDoubleClick={(e) => { e.stopPropagation(); open() }}
        onKeyDown={(e) => { if (e.key === 'Enter' || e.key === 'F2') { e.preventDefault(); e.stopPropagation(); open() } }}>
        {children}
      </div>
    )
  }
  const shell = 'h-8 w-full min-w-24 rounded-md border bg-background px-2 text-sm'
  return (
    <div onClick={(e) => e.stopPropagation()} className="space-y-1">
      {f.type === 'boolean' ? (
        <select ref={box} className={shell} defaultValue={String(row[f.name] ?? '')} disabled={save.isPending} onKeyDown={keys}
          onChange={(e) => commit(e.target.value === '' ? null : e.target.value === 'true')} onBlur={() => !save.isPending && setEditing(false)}>
          {f.nullable && <option value="">—</option>}
          <option value="true">{t('bulk.yes')}</option>
          <option value="false">{t('bulk.no')}</option>
        </select>
      ) : choices ? (
        <select ref={box} className={shell} defaultValue={choices.findIndex((x) => x.value === row[f.name])} disabled={save.isPending} onKeyDown={keys}
          onChange={(e) => commit(choices[Number(e.target.value)]?.value ?? null)} onBlur={() => !save.isPending && setEditing(false)}>
          {(f.nullable || choices.findIndex((x) => x.value === row[f.name]) < 0) && <option value={-1}>—</option>}
          {choices.map((x, i) => <option key={i} value={i}>{x.label}</option>)}
        </select>
      ) : (
        <input ref={box} className={shell} dir="auto" value={text} disabled={save.isPending}
          inputMode={f.type === 'string' ? undefined : 'decimal'}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => { keys(e); if (e.key === 'Enter') commit(parse(f, text)) }}
          onBlur={() => !save.isPending && !save.isError && commit(parse(f, text))} />
      )}
      {save.error && <p role="alert" className="whitespace-normal text-xs text-danger">{errorText(save.error)}</p>}
    </div>
  )
}

import { ExternalLink, Languages, Plus } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'

import { FormRow, Input, Textarea } from '@/components/ui/input'
import { ExtensionField } from '@/features/extensions/extension-field'
import { interfaceRef } from '@/features/extensions/use-extensions'
import { adminApi } from '@/lib/api'
import { optionsOf } from '@/lib/interfaces'
import { cn } from '@/lib/cn'
import { interfaceOf, type ValueInterface } from '@/lib/interfaces'
import { displayFieldsOf, useItemLabel, useLocales, valueText } from '@/lib/display'
import { fieldLabel, isFileField, label, useCollection } from '@/lib/schema'
import type { Field } from '@/lib/types'
import { languageName, useContentLocales } from '@/lib/server-info'

import { FileInput } from '../files/file-input'
import { EDITORS } from './interfaces/editors'
import { M2MPicker, M2OPicker } from './relation-picker'


type Item = Record<string, unknown> & { id: number }

/** Picks the field's editor from its interface (`lib/interfaces.ts`). */
export function FieldInput({ field, value, onChange, error, values, onFocus, notice }: {
  field: Field
  value: unknown
  onChange: (v: unknown) => void
  error?: string
  /** The whole form, for interfaces that read another field. */
  values?: Record<string, unknown>
  /** Called when focus enters the field's editor. */
  onFocus?: () => void
  /** A note under the editor, such as who else is editing the field. */
  notice?: ReactNode
}) {
  const { i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const readonly = !!field.meta?.readonly
  const title = (
    <span className="flex items-center gap-1.5">
      {fieldLabel(field, locale)}
      {/* A switch always holds a value, so it is never marked required. */}
      {!field.nullable && field.type !== 'alias' && field.type !== 'boolean' && <span className="text-danger">*</span>}
      {field.translations && <Languages className="size-3.5 text-muted-foreground" />}
    </span>
  )
  const hint = label(field.meta?.notes, locale, '') || undefined
  const width = field.meta?.width === 'half' ? 'sm:col-span-1' : 'sm:col-span-2'

  return (
    <FormRow label={field.type === 'boolean' ? undefined : title} hint={hint} error={error} className={cn('col-span-2', width)}>
      <div data-field={field.name} onFocusCapture={onFocus} className={cn(notice && 'rounded-lg ring-2 ring-warning/50 ring-offset-2 ring-offset-card')}>
        <Control field={field} value={value} onChange={onChange} readonly={readonly} title={title} values={values} />
      </div>
      {notice}
    </FormRow>
  )
}

function Control({ field, value, onChange, readonly, title, values }: {
  field: Field
  value: unknown
  onChange: (v: unknown) => void
  readonly: boolean
  title: ReactNode
  values?: Record<string, unknown>
}) {
  const iface = field.meta?.interface
  const r = field.relation

  if (isFileField(field)) {
    return <FileInput value={(value as Item) ?? null} onChange={onChange} image={iface === 'image'} disabled={readonly} />
  }
  if (r?.kind === 'm2o') return <M2OPicker field={field} collection={r.collection} value={(value as Item) ?? null} onChange={onChange} disabled={readonly} />
  if (r?.kind === 'm2m') return <M2MPicker field={field} collection={r.collection} value={(value as Item[]) ?? []} onChange={onChange} disabled={readonly} />
  if (r?.kind === 'o2m') return <O2MList field={field} collection={r.collection} back={r.field} owner={values?.id} value={(value as Item[]) ?? []} />

  if (field.translations) return <TranslationsInput field={field} value={value} onChange={onChange} readonly={readonly} />

  // An extension interface falls back to the type's default editor
  // (`interfaceOf` ignores `ext:` ids); the app panel always uses that.
  const Editor = EDITORS[interfaceOf(field) as ValueInterface] ?? EDITORS.input
  const editor = <Editor field={field} value={value} onChange={onChange} readonly={readonly} values={values} title={title} />
  if (interfaceRef(field) && adminApi()) return <ExtensionField field={field} value={value} onChange={onChange} readonly={readonly} fallback={editor} />
  return editor
}

function TranslationsInput({ field, value, onChange, readonly }: { field: Field; value: unknown; onChange: (v: unknown) => void; readonly: boolean }) {
  const { t, i18n } = useTranslation()
  const { locales: all, defaultLocale, rtl } = useContentLocales()
  const only = field.translations?.only ?? []
  const locales = only.length ? all.filter((l) => only.includes(l)) : all
  const [picked, setActive] = useState<string | null>(null)
  const active = picked && locales.includes(picked) ? picked : locales.includes(defaultLocale) ? defaultLocale : locales[0]
  const obj = (value && typeof value === 'object' ? value : {}) as Record<string, string>
  // Values kept from languages no longer in use are shown, never sent back.
  const retired = Object.keys(obj).filter((l) => !all.includes(l) && obj[l])
  const write = (text: string) => onChange(Object.fromEntries([...locales.filter((l) => l in obj).map((l) => [l, obj[l]]), [active, text]]))
  const required = field.translations?.required ?? []
  const long = field.type === 'text'
  const ui = i18n.resolvedLanguage ?? 'ar'
  const Editor = long ? Textarea : Input
  return (
    <div className="rounded-md border border-input bg-card shadow-xs">
      <div role="tablist" className="flex flex-wrap gap-1 border-b px-1.5 pt-1.5">
        {locales.map((l) => (
          <button
            key={l}
            type="button"
            role="tab"
            aria-selected={active === l}
            title={languageName(l, ui)}
            onClick={() => setActive(l)}
            className={cn(
              '-mb-px flex cursor-pointer items-center gap-1.5 rounded-t-md border border-b-0 px-2.5 py-1 text-xs font-medium uppercase',
              active === l ? 'border-input bg-card text-foreground' : 'border-transparent text-muted-foreground',
            )}
          >
            {l}
            {required.includes(l) && <span className="text-danger">*</span>}
            <span className={cn('size-1.5 rounded-full', obj[l] ? 'bg-success' : 'bg-muted-foreground/30')} />
          </button>
        ))}
      </div>
      <Editor
        key={active}
        lang={active}
        dir={rtl(active) ? 'rtl' : 'ltr'}
        aria-label={languageName(active, ui)}
        disabled={readonly}
        className="rounded-t-none border-0 shadow-none"
        value={obj[active] ?? ''}
        onChange={(e: { target: { value: string } }) => write(e.target.value)}
      />
      {retired.length > 0 && (
        <p className="border-t px-3 py-1.5 text-[11px] text-muted-foreground">
          {t('settings.retired_values', { langs: new Intl.ListFormat(ui).format(retired.map((l) => languageName(l, ui))) })}
        </p>
      )}
    </div>
  )
}

/**
 * One-to-many: the related items as a small table of their display fields
 * (or a list), each opening in its own form, and a link that starts a new one
 * already pointing here. Links exist in the admin panel only; the items are
 * edited from their own collection, never through this form.
 */
function O2MList({ field, collection, back, owner, value }: { field: Field; collection: string; back?: string; owner?: unknown; value: Item[] }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const { data: target } = useCollection(collection)
  const name = useItemLabel()
  const loc = useLocales()
  const admin = adminApi()
  const columns = displayFieldsOf(target, field)
  const asTable = optionsOf(field).control !== 'list' && columns.length > 0
  const add = admin && back && (typeof owner === 'number' || typeof owner === 'string') ? (
    <Link to={`/content/${collection}/new?prefill=${encodeURIComponent(`${back}:${owner}`)}`}
      className="inline-flex items-center gap-1 text-xs font-medium text-primary hover:underline">
      <Plus className="size-3.5" />{t('relations.add_related')}
    </Link>
  ) : null
  const open = (row: Item) => admin && (
    <Link to={`/content/${collection}/${row.id}`} className="text-muted-foreground hover:text-foreground" aria-label={t('content.open')}>
      <ExternalLink className="size-4" />
    </Link>
  )
  if (!value.length) {
    return (
      <div className="flex flex-col items-center gap-2 rounded-md border border-dashed px-3 py-4 text-center text-sm text-muted-foreground">
        {t('content.no_related')}
        {add}
      </div>
    )
  }
  const colField = (n: string) => target?.fields.find((f) => f.name === n)
  return (
    <div className="overflow-hidden rounded-md border">
      {asTable ? (
        <div className="overflow-x-auto">
          <table className="w-full text-sm">
            <thead className="bg-muted/50 text-xs text-muted-foreground">
              <tr>
                {columns.map((n) => {
                  const f = colField(n)
                  return <th key={n} className="px-3 py-2 text-start font-medium">{f ? fieldLabel(f, locale) : t(`relations.system.${n}`, { defaultValue: n })}</th>
                })}
                <th className="w-8" />
              </tr>
            </thead>
            <tbody className="divide-y">
              {value.map((row) => (
                <tr key={row.id}>
                  {columns.map((n) => <td key={n} dir="auto" className="max-w-56 truncate px-3 py-2">{valueText(target, n, row[n], loc) || '—'}</td>)}
                  <td className="px-2">{open(row)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <ul className="divide-y">
          {value.map((row) => {
            const l = name(target, row, field)
            return (
              <li key={row.id} className="flex items-center gap-2 px-3 py-2 text-sm">
                <span className="min-w-0 flex-1">
                  <span dir="auto" className="block truncate">{l.title}</span>
                  {l.detail.length > 0 && <span dir="auto" className="block truncate text-xs text-muted-foreground">{l.detail.join(' · ')}</span>}
                </span>
                {l.title !== `#${row.id}` && <span className="text-xs text-muted-foreground tabular-nums">#{row.id}</span>}
                {open(row)}
              </li>
            )
          })}
        </ul>
      )}
      <div className="flex items-center justify-between gap-2 border-t bg-muted/30 px-3 py-1.5 text-xs text-muted-foreground">
        <span>{t('relations.count', { count: value.length })}</span>
        {add}
      </div>
    </div>
  )
}

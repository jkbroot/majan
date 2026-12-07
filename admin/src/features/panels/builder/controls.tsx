// Small editors the panel builder is made of.
import { GripVertical, X } from 'lucide-react'
import { type DragEvent, type ReactNode, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Input, Select, Textarea } from '@/components/ui/input'
import { useAccess } from '@/features/access/use-access'
import { ICONS } from '@/features/content/interfaces/icons'
import { cn } from '@/lib/cn'
import { collectionLabel, fieldLabel } from '@/lib/schema'
import type { Collection } from '@/lib/types'

import type { Labels, PanelDef, Target } from '../types'
import { pick } from '../types'

/** Arabic and English side by side; empty values are dropped. */
export function LabelsInput({ value, onChange, multiline, placeholder }: { value?: Labels; onChange: (v: Labels | undefined) => void; multiline?: boolean; placeholder?: string }) {
  const set = (lang: string, text: string) => {
    const next = { ...(value ?? {}), [lang]: text }
    if (!text) delete next[lang]
    onChange(Object.keys(next).length ? next : undefined)
  }
  const Field = multiline ? Textarea : Input
  return (
    <div className={cn('grid gap-2', multiline ? 'grid-cols-1' : 'sm:grid-cols-2')}>
      {(['ar', 'en'] as const).map((lang) => (
        <div key={lang} dir={lang === 'ar' ? 'rtl' : 'ltr'} className="relative">
          <span className="pointer-events-none absolute end-2 top-2 rounded bg-muted px-1 text-[10px] font-semibold uppercase text-muted-foreground">{lang}</span>
          <Field
            dir={lang === 'ar' ? 'rtl' : 'ltr'}
            lang={lang}
            placeholder={placeholder}
            className="pe-9"
            value={value?.[lang] ?? ''}
            onChange={(e: { target: { value: string } }) => set(lang, e.target.value)}
          />
        </div>
      ))}
    </div>
  )
}

/** App roles as toggle chips; nothing picked means everyone. */
export function RolesInput({ value, onChange }: { value?: string[]; onChange: (v: string[] | undefined) => void }) {
  const { t } = useTranslation()
  const { data } = useAccess()
  const roles = data?.roles.app.map((r) => r.name) ?? []
  const picked = value ?? []
  return (
    <div className="flex flex-wrap gap-1.5">
      {roles.map((r) => (
        <button key={r} type="button" onClick={() => {
          const next = picked.includes(r) ? picked.filter((x) => x !== r) : [...picked, r]
          onChange(next.length ? next : undefined)
        }}
          className={cn('cursor-pointer rounded-full border px-2.5 py-0.5 text-xs', picked.includes(r) ? 'border-primary bg-accent font-medium text-accent-foreground' : 'text-muted-foreground hover:text-foreground')}>
          {r}
        </button>
      ))}
      {!roles.length && <span className="text-xs text-muted-foreground">{t('panels.no_app_roles')}</span>}
      {roles.length > 0 && !picked.length && <span className="self-center text-xs text-muted-foreground">· {t('panels.everyone')}</span>}
    </div>
  )
}

export function IconInput({ value, onChange }: { value?: string; onChange: (v: string | undefined) => void }) {
  const { t } = useTranslation()
  return (
    <Select value={value ?? ''} onChange={(e) => onChange(e.target.value || undefined)}>
      <option value="">{t('panels.default_icon')}</option>
      {Object.keys(ICONS).map((name) => <option key={name} value={name}>{name}</option>)}
    </Select>
  )
}

/** A resource, a dashboard or a web link. */
export function TargetInput({ value, onChange, def, allowNone }: { value?: Target; onChange: (v: Target | undefined) => void; def: PanelDef; allowNone?: boolean }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const kind = value?.type ?? ''
  return (
    <div className="flex gap-2">
      <Select className="w-36 shrink-0" value={kind} onChange={(e) => {
        const k = e.target.value
        if (!k) return onChange(undefined)
        if (k === 'url') return onChange({ type: 'url', url: 'https://' })
        const first = k === 'resource' ? def.resources[0]?.key : def.dashboards[0]?.key
        onChange(first ? { type: k as 'resource' | 'dashboard', key: first } : undefined)
      }}>
        {allowNone && <option value="">—</option>}
        <option value="resource" disabled={!def.resources.length}>{t('panels.resource')}</option>
        <option value="dashboard" disabled={!def.dashboards.length}>{t('panels.dashboard')}</option>
        <option value="url">{t('panels.link')}</option>
      </Select>
      {value?.type === 'url' ? (
        <Input dir="ltr" value={value.url} onChange={(e) => onChange({ type: 'url', url: e.target.value })} />
      ) : value ? (
        <Select value={value.key} onChange={(e) => onChange({ ...value, key: e.target.value })}>
          {(value.type === 'resource' ? def.resources : def.dashboards).map((x) => <option key={x.key} value={x.key}>{pick(x.label, locale, x.key)}</option>)}
        </Select>
      ) : null}
    </div>
  )
}

/** Picks one field of a collection (system columns too). */
export function FieldSelect({ c, value, onChange, filter, none, system = true }: {
  c?: Collection
  value?: string
  onChange: (v: string | undefined) => void
  filter?: (name: string) => boolean
  none?: string
  system?: boolean
}) {
  const { i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const names = [...(c?.fields.map((f) => f.name) ?? []), ...(system ? ['id', 'created_at', 'updated_at'] : [])].filter((n) => !filter || filter(n))
  return (
    <Select value={value ?? ''} onChange={(e) => onChange(e.target.value || undefined)}>
      {none !== undefined && <option value="">{none}</option>}
      {names.map((n) => {
        const f = c?.fields.find((x) => x.name === n)
        return <option key={n} value={n}>{f ? `${fieldLabel(f, locale)} (${n})` : n}</option>
      })}
    </Select>
  )
}

/** Several fields as toggle chips, in the order picked. */
export function FieldChips({ c, value, onChange, filter }: { c?: Collection; value: string[]; onChange: (v: string[]) => void; filter?: (name: string) => boolean }) {
  const { i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const names = [...(c?.fields.map((f) => f.name) ?? []), 'id', 'created_at', 'updated_at'].filter((n) => !filter || filter(n))
  return (
    <div className="flex flex-wrap gap-1.5">
      {names.map((n) => {
        const f = c?.fields.find((x) => x.name === n)
        const on = value.includes(n)
        return (
          <button key={n} type="button" onClick={() => onChange(on ? value.filter((x) => x !== n) : [...value, n])}
            className={cn('cursor-pointer rounded-full border px-2.5 py-0.5 text-xs', on ? 'border-primary bg-accent font-medium text-accent-foreground' : 'text-muted-foreground hover:text-foreground')}>
            {on && <span className="me-1 tabular-nums">{value.indexOf(n) + 1}</span>}
            {f ? fieldLabel(f, locale) : n}
          </button>
        )
      })}
    </div>
  )
}

/** A JSON value (filters); applied when it parses. */
export function JsonInput({ value, onChange, rows = 3 }: { value: unknown; onChange: (v: unknown) => void; rows?: number }) {
  const { t } = useTranslation()
  const shown = value === undefined || value === null ? '' : JSON.stringify(value, null, 2)
  const [text, setText] = useState(shown)
  const [bad, setBad] = useState(false)
  useEffect(() => setText(shown), [shown])
  return (
    <div>
      <Textarea
        dir="ltr"
        rows={rows}
        className={cn('font-mono text-xs', bad && 'border-danger')}
        placeholder='{"status": {"_eq": "paid"}}'
        value={text}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          if (!text.trim()) {
            setBad(false)
            return onChange(undefined)
          }
          try {
            onChange(JSON.parse(text))
            setBad(false)
          } catch {
            setBad(true)
          }
        }}
      />
      {bad && <p className="mt-1 text-xs text-danger">{t('panels.bad_json')}</p>}
    </div>
  )
}

export function collectionName(c: Collection | undefined, locale: string) {
  return c ? collectionLabel(c, locale) : ''
}

/** A titled block of settings. */
export function Group({ title, hint, children, action }: { title: ReactNode; hint?: ReactNode; children: ReactNode; action?: ReactNode }) {
  return (
    <section className="space-y-3">
      <div className="flex items-end justify-between gap-3">
        <div>
          <h3 className="text-sm font-semibold">{title}</h3>
          {hint && <p className="mt-0.5 text-xs text-muted-foreground">{hint}</p>}
        </div>
        {action}
      </div>
      {children}
    </section>
  )
}

/** Moves `list[from]` to `to`. */
export function move<T>(list: T[], from: number, to: number): T[] {
  const next = [...list]
  const [item] = next.splice(from, 1)
  next.splice(to, 0, item)
  return next
}

/** Native drag and drop to reorder rows of one list. */
export function useDragList(onMove: (from: number, to: number) => void, scope: string) {
  const [over, setOver] = useState<number | null>(null)
  const props = (i: number) => ({
    draggable: true,
    onDragStart: (e: DragEvent) => {
      e.dataTransfer.setData('text/x-majan-' + scope, String(i))
      e.dataTransfer.effectAllowed = 'move'
    },
    onDragOver: (e: DragEvent) => {
      if (!e.dataTransfer.types.includes('text/x-majan-' + scope)) return
      e.preventDefault()
      setOver(i)
    },
    onDragLeave: () => setOver(null),
    onDrop: (e: DragEvent) => {
      const from = Number(e.dataTransfer.getData('text/x-majan-' + scope))
      setOver(null)
      if (!Number.isNaN(from) && from !== i) onMove(from, i)
    },
  })
  return { props, over }
}

export function Grip() {
  return <GripVertical className="size-4 shrink-0 cursor-grab text-muted-foreground active:cursor-grabbing" />
}

export function RemoveButton({ onClick, label }: { onClick: () => void; label: string }) {
  return (
    <button type="button" aria-label={label} onClick={onClick} className="cursor-pointer rounded p-1 text-muted-foreground hover:bg-muted hover:text-danger">
      <X className="size-3.5" />
    </button>
  )
}

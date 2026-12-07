// One editor per value interface. Relation editors (image, file, m2o, o2m,
// m2m) and translatable fields are handled in `field-input.tsx`.
import { ArrowDown, ArrowUp, Blocks, Bold, Code2, Eye, EyeOff, Heading2, Italic, Link2, List, LocateFixed, MapPinned, Plus, Sparkles, Star, Trash2, X } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Input, Select, Textarea } from '@/components/ui/input'
import { Switch } from '@/components/ui/switch'
import { cn } from '@/lib/cn'
import { type Block, blockTypesOf, choiceLabel, formatDate, optionsOf, pickLabel, slugify, type Subfield, subfieldsOf, type ValueInterface } from '@/lib/interfaces'
import type { Field } from '@/lib/types'

import { iconFor, ICONS } from './icons'
import { Markdown } from './markdown'

// Tiptap is large: load it only when a rich text field is on screen.
const LazyRichText = lazy(() => import('./rich-text').then((m) => ({ default: m.RichTextEditor })))
function RichTextEditor(p: Parameters<typeof LazyRichText>[0]) {
  return <Suspense fallback={<div className="h-28 animate-pulse rounded-md border bg-muted/40" />}><LazyRichText {...p} /></Suspense>
}

export interface EditorProps {
  field: Field
  value: unknown
  onChange: (v: unknown) => void
  readonly: boolean
  /** The whole form, for interfaces that read another field (slug). */
  values?: Record<string, unknown>
  title: ReactNode
}

const str = (v: unknown) => (v === null || v === undefined ? '' : String(v))
const numeric = (f: Field) => ['integer', 'big_integer', 'decimal'].includes(f.type)
const toNumber = (f: Field, raw: string) => (raw === '' ? null : f.type === 'decimal' ? Number(raw) : Math.trunc(Number(raw)))

function InputEditor({ field, value, onChange, readonly }: EditorProps) {
  const { t } = useTranslation()
  const o = optionsOf(field)
  const num = numeric(field)
  const sealed = field.type === 'encrypted'
  const [shown, setShown] = useState(false)
  const control = (
    <Input
      type={num ? 'number' : sealed && !shown ? 'password' : 'text'}
      autoComplete={sealed ? 'off' : undefined}
      step={field.type === 'decimal' ? 'any' : undefined}
      dir={field.type === 'uuid' || o.monospace ? 'ltr' : 'auto'}
      disabled={readonly}
      className={cn(o.monospace === true && 'font-mono text-[13px]', !!(o.prefix || o.suffix) && 'border-0 shadow-none focus-visible:border-0')}
      value={str(value)}
      onChange={(e) => onChange(e.target.value === '' ? null : num ? toNumber(field, e.target.value) : e.target.value)}
    />
  )
  if (sealed) {
    return (
      <div className="flex items-center gap-1.5">
        {control}
        <Button type="button" variant="ghost" size="icon" aria-label={t(shown ? 'iface.hide_value' : 'iface.show_value')} onClick={() => setShown((s) => !s)}>
          {shown ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
        </Button>
      </div>
    )
  }
  if (!o.prefix && !o.suffix) return control
  return (
    <div className="flex items-center rounded-md border border-input bg-card shadow-xs focus-within:border-primary">
      {typeof o.prefix === 'string' && o.prefix && <span className="ps-3 text-sm text-muted-foreground">{o.prefix}</span>}
      {control}
      {typeof o.suffix === 'string' && o.suffix && <span className="pe-3 text-sm text-muted-foreground">{o.suffix}</span>}
    </div>
  )
}

function TextareaEditor({ field, value, onChange, readonly }: EditorProps) {
  const rows = Number(optionsOf(field).rows) || 5
  return <Textarea dir="auto" rows={rows} disabled={readonly} value={str(value)} onChange={(e) => onChange(e.target.value)} />
}

function MarkdownEditor({ value, onChange, readonly }: EditorProps) {
  const { t } = useTranslation()
  const [preview, setPreview] = useState(false)
  const ref = useRef<HTMLTextAreaElement>(null)
  const text = str(value)
  const wrap = (before: string, after = before, line = false) => {
    const el = ref.current
    if (!el) return
    const { selectionStart: a, selectionEnd: b } = el
    const start = line ? text.lastIndexOf('\n', a - 1) + 1 : a
    const next = line ? text.slice(0, start) + before + text.slice(start) : text.slice(0, a) + before + text.slice(a, b) + after + text.slice(b)
    onChange(next)
    requestAnimationFrame(() => {
      el.focus()
      const shift = before.length
      el.setSelectionRange(a + shift, b + shift)
    })
  }
  const tools: [ReactNode, string, () => void][] = [
    [<Bold key="b" />, 'bold', () => wrap('**')],
    [<Italic key="i" />, 'italic', () => wrap('*')],
    [<Heading2 key="h" />, 'heading', () => wrap('## ', '', true)],
    [<List key="l" />, 'list', () => wrap('- ', '', true)],
    [<Code2 key="c" />, 'code', () => wrap('`')],
    [<Link2 key="a" />, 'link', () => wrap('[', '](https://)')],
  ]
  return (
    <div className="overflow-hidden rounded-md border border-input bg-card shadow-xs focus-within:border-primary">
      <div className="flex items-center gap-0.5 border-b px-1.5 py-1">
        {!preview && !readonly && tools.map(([icon, name, run]) => (
          <button key={name} type="button" onClick={run} title={t(`iface.ui.md_${name}`)} aria-label={t(`iface.ui.md_${name}`)}
            className="grid size-7 cursor-pointer place-items-center rounded text-muted-foreground hover:bg-accent hover:text-foreground [&_svg]:size-4">
            {icon}
          </button>
        ))}
        <div className="ms-auto inline-flex rounded-md bg-muted p-0.5 text-xs">
          {([false, true] as const).map((p) => (
            <button key={String(p)} type="button" onClick={() => setPreview(p)}
              className={cn('cursor-pointer rounded px-2.5 py-1', preview === p ? 'bg-card font-medium shadow-xs' : 'text-muted-foreground')}>
              {t(p ? 'iface.ui.preview' : 'iface.ui.write')}
            </button>
          ))}
        </div>
      </div>
      {preview
        ? <div className="min-h-40 px-3 py-2.5">{text.trim() ? <Markdown source={text} /> : <p className="text-sm text-muted-foreground">—</p>}</div>
        : <textarea ref={ref} dir="auto" rows={10} disabled={readonly} value={text} onChange={(e) => onChange(e.target.value)}
            className="block w-full resize-y bg-transparent px-3 py-2 text-sm leading-relaxed outline-none" />}
    </div>
  )
}

function CodeEditor({ field, value, onChange, readonly }: EditorProps) {
  const { t } = useTranslation()
  const lang = String(optionsOf(field).language ?? 'plain')
  const text = str(value)
  const lines = Math.max(text.split('\n').length, 8)
  const badJson = lang === 'json' && text.trim() !== '' && (() => { try { JSON.parse(text); return false } catch { return true } })()
  return (
    <div dir="ltr" className={cn('overflow-hidden rounded-md border border-input bg-card shadow-xs focus-within:border-primary', badJson && 'border-danger')}>
      <div className="flex items-center justify-between border-b bg-muted/50 px-3 py-1 text-[11px] text-muted-foreground">
        <span className="font-mono">{lang}</span>
        {badJson && <span className="text-danger">{t('content.invalid_json')}</span>}
      </div>
      <div className="flex max-h-96 overflow-auto">
        <pre aria-hidden className="select-none border-e bg-muted/30 px-2 py-2 text-end font-mono text-[12px] leading-[1.6] text-muted-foreground">
          {Array.from({ length: lines }, (_, i) => i + 1).join('\n')}
        </pre>
        <textarea
          spellCheck={false}
          disabled={readonly}
          rows={lines}
          value={text}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Tab' || e.shiftKey) return
            e.preventDefault()
            const el = e.currentTarget
            const { selectionStart: a, selectionEnd: b } = el
            onChange(text.slice(0, a) + '  ' + text.slice(b))
            requestAnimationFrame(() => el.setSelectionRange(a + 2, a + 2))
          }}
          className="block min-w-0 flex-1 resize-none bg-transparent px-3 py-2 font-mono text-[12px] leading-[1.6] whitespace-pre outline-none"
        />
      </div>
    </div>
  )
}

function SlugEditor({ field, value, onChange, readonly, values }: EditorProps) {
  const { t } = useTranslation()
  const o = optionsOf(field)
  const arabic = o.arabic === true
  const source = typeof o.source === 'string' ? o.source : ''
  const raw = values?.[source]
  const sourceText = typeof raw === 'string' ? raw : raw && typeof raw === 'object' ? Object.values(raw).find((x) => typeof x === 'string') as string | undefined : undefined
  return (
    <div className="flex gap-2">
      <Input dir={arabic ? 'auto' : 'ltr'} className={cn(!arabic && 'font-mono text-[13px]')} disabled={readonly} value={str(value)}
        onChange={(e) => onChange(e.target.value === '' ? null : e.target.value.toLowerCase().replace(/\s+/g, '-'))}
        onBlur={(e) => e.target.value && onChange(slugify(e.target.value, arabic) || null)} />
      {source && !readonly && (
        <Button type="button" variant="outline" disabled={!sourceText} onClick={() => onChange(slugify(sourceText ?? '', arabic) || null)}>
          <Sparkles />{t('iface.ui.generate')}
        </Button>
      )}
    </div>
  )
}

function ColorEditor({ field, value, onChange, readonly }: EditorProps) {
  const presets = (optionsOf(field).presets as string[] | undefined) ?? []
  const v = str(value)
  return (
    <div className="space-y-2">
      <div className="flex gap-2">
        <input type="color" disabled={readonly} aria-label={field.name} className="h-9 w-12 cursor-pointer rounded-md border border-input bg-card"
          value={/^#[0-9a-f]{6}/i.test(v) ? v.slice(0, 7) : '#0f7a63'} onChange={(e) => onChange(e.target.value)} />
        <Input dir="ltr" className="font-mono text-[13px]" placeholder="#0f7a63" disabled={readonly} value={v} onChange={(e) => onChange(e.target.value || null)} />
      </div>
      {presets.length > 0 && (
        <div className="flex flex-wrap gap-1.5">
          {presets.map((c) => (
            <button key={c} type="button" disabled={readonly} onClick={() => onChange(c)} title={c} aria-label={c}
              className={cn('size-6 cursor-pointer rounded-full border shadow-xs', v.toLowerCase() === c.toLowerCase() && 'ring-2 ring-primary ring-offset-2 ring-offset-card')}
              style={{ background: c }} />
          ))}
        </div>
      )}
    </div>
  )
}

function IconEditor({ value, onChange, readonly }: EditorProps) {
  const { t } = useTranslation()
  const [q, setQ] = useState('')
  const [open, setOpen] = useState(false)
  const Current = iconFor(value)
  const names = Object.keys(ICONS).filter((n) => n.includes(q.trim().toLowerCase()))
  return (
    <div className="space-y-2">
      <div className="flex gap-2">
        <button type="button" disabled={readonly} onClick={() => setOpen((o) => !o)}
          className="flex h-9 flex-1 cursor-pointer items-center gap-2 rounded-md border border-input bg-card px-3 text-sm shadow-xs">
          {Current ? <Current className="size-4 text-primary" /> : null}
          <span className={cn('font-mono text-[13px]', !Current && 'text-muted-foreground')}>{str(value) || t('iface.ui.choose_icon')}</span>
        </button>
        {!!value && !readonly && <Button type="button" variant="outline" size="icon" aria-label={t('iface.ui.clear')} onClick={() => onChange(null)}><X /></Button>}
      </div>
      {open && !readonly && (
        <div className="rounded-md border bg-card p-2 shadow-sm">
          <Input autoFocus placeholder={t('iface.ui.search')} value={q} onChange={(e) => setQ(e.target.value)} className="mb-2 h-8" />
          <div className="grid max-h-48 grid-cols-8 gap-1 overflow-y-auto">
            {names.map((n) => {
              const I = ICONS[n]
              return (
                <button key={n} type="button" title={n} aria-label={n} onClick={() => { onChange(n); setOpen(false) }}
                  className={cn('grid aspect-square cursor-pointer place-items-center rounded hover:bg-accent', n === value && 'bg-primary text-primary-foreground hover:bg-primary')}>
                  <I className="size-4" />
                </button>
              )
            })}
          </div>
        </div>
      )}
    </div>
  )
}

/** Choice values with their stored type kept (numbers stay numbers). */
function useChoices(field: Field) {
  const { i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  return (field.rules?.choices ?? []).map((c) => ({ value: c, label: choiceLabel(field, c, locale) }))
}

function SelectEditor({ field, value, onChange, readonly }: EditorProps) {
  const choices = useChoices(field)
  return (
    <Select disabled={readonly} value={str(value)} onChange={(e) => {
      if (e.target.value === '') return onChange(null)
      onChange(choices.find((c) => String(c.value) === e.target.value)?.value ?? e.target.value)
    }}>
      <option value="">—</option>
      {choices.map((c) => <option key={String(c.value)} value={String(c.value)}>{c.label}</option>)}
    </Select>
  )
}

function RadioEditor({ field, value, onChange, readonly }: EditorProps) {
  const choices = useChoices(field)
  return (
    <div role="radiogroup" className="space-y-1.5">
      {choices.map((c) => (
        <label key={String(c.value)} className="flex cursor-pointer items-center gap-2 text-sm">
          <input type="radio" name={field.name} disabled={readonly} checked={value === c.value} onChange={() => onChange(c.value)}
            className="size-4 shrink-0 cursor-pointer appearance-none rounded-full border border-input bg-card transition-all checked:border-[5px] checked:border-primary focus-visible:ring-2 focus-visible:ring-primary/40" />
          {c.label}
        </label>
      ))}
    </div>
  )
}

function ButtonsEditor({ field, value, onChange, readonly }: EditorProps) {
  const choices = useChoices(field)
  return (
    <div role="radiogroup" className="grid grid-cols-2 gap-2 sm:grid-cols-3">
      {choices.map((c) => {
        const on = value === c.value
        return (
          <button key={String(c.value)} type="button" role="radio" aria-checked={on} disabled={readonly}
            onClick={() => onChange(on && field.nullable ? null : c.value)}
            className={cn('cursor-pointer rounded-lg border px-3 py-2.5 text-start text-sm transition-colors',
              on ? 'border-primary bg-primary/10 font-medium text-foreground' : 'bg-card hover:border-primary/50')}>
            {c.label}
          </button>
        )
      })}
    </div>
  )
}

function CheckboxesEditor({ field, value, onChange, readonly }: EditorProps) {
  const choices = useChoices(field)
  const list = Array.isArray(value) ? value : []
  return (
    <div className="grid gap-1.5 sm:grid-cols-2">
      {choices.map((c) => {
        const on = list.includes(c.value)
        return (
          <label key={String(c.value)} className="flex cursor-pointer items-center gap-2 text-sm">
            <input type="checkbox" disabled={readonly} checked={on} className="size-4 rounded accent-[var(--primary)]"
              onChange={() => onChange(on ? list.filter((x) => x !== c.value) : [...list, c.value])} />
            {c.label}
          </label>
        )
      })}
    </div>
  )
}

function TagsEditor({ field, value, onChange, readonly }: EditorProps) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [draft, setDraft] = useState('')
  const tags = Array.isArray(value) ? (value as string[]) : []
  const allowed = (field.rules?.choices ?? []).map(String)
  const presets = allowed.length ? allowed : ((optionsOf(field).presets as string[] | undefined) ?? [])
  const add = (raw: string) => {
    const tag = raw.trim()
    if (!tag || tags.includes(tag) || (allowed.length && !allowed.includes(tag))) return
    onChange([...tags, tag])
    setDraft('')
  }
  const left = presets.filter((p) => !tags.includes(p))
  return (
    <div className="space-y-2">
      <div className="flex min-h-9 flex-wrap items-center gap-1.5 rounded-md border border-input bg-card px-2 py-1.5 shadow-xs focus-within:border-primary">
        {tags.map((tag) => (
          <span key={tag} className="inline-flex items-center gap-1 rounded-md bg-accent px-2 py-0.5 text-xs font-medium text-accent-foreground">
            {choiceLabel(field, tag, locale)}
            {!readonly && <button type="button" aria-label={t('iface.ui.remove')} onClick={() => onChange(tags.filter((x) => x !== tag))} className="cursor-pointer opacity-60 hover:opacity-100"><X className="size-3" /></button>}
          </span>
        ))}
        {!readonly && (
          <input dir="auto" value={draft} placeholder={tags.length ? '' : t('iface.ui.add_tag')} onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' || e.key === ',' || e.key === '،') { e.preventDefault(); add(draft) }
              else if (e.key === 'Backspace' && !draft && tags.length) onChange(tags.slice(0, -1))
            }}
            onBlur={() => add(draft)}
            className="min-w-24 flex-1 bg-transparent text-sm outline-none" />
        )}
      </div>
      {!readonly && left.length > 0 && (
        <div className="flex flex-wrap gap-1">
          {left.map((p) => (
            <button key={p} type="button" onClick={() => add(p)} className="cursor-pointer rounded-md border border-dashed px-2 py-0.5 text-xs text-muted-foreground hover:border-primary hover:text-foreground">
              + {choiceLabel(field, p, locale)}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

function ToggleEditor({ field, value, onChange, readonly, title }: EditorProps) {
  const { i18n } = useTranslation()
  const o = optionsOf(field)
  const state = pickLabel(value ? o.label_on : o.label_off, i18n.resolvedLanguage ?? 'ar')
  return <Switch checked={!!value} onChange={onChange} label={title} hint={state} disabled={readonly} />
}

function SliderEditor({ field, value, onChange, readonly }: EditorProps) {
  const min = field.rules?.min ?? 0
  const max = field.rules?.max ?? 100
  const step = Number(optionsOf(field).step) || (field.type === 'decimal' ? 0.1 : 1)
  const n = typeof value === 'number' ? value : null
  return (
    <div className="flex items-center gap-3">
      <input type="range" min={min} max={max} step={step} disabled={readonly} value={n ?? min}
        onChange={(e) => onChange(toNumber(field, e.target.value))} className="h-2 flex-1 cursor-pointer accent-[var(--primary)]" />
      <Input type="number" min={min} max={max} step={step} disabled={readonly} className="w-24" value={n ?? ''}
        onChange={(e) => onChange(toNumber(field, e.target.value))} />
    </div>
  )
}

function RatingEditor({ field, value, onChange, readonly }: EditorProps) {
  const { t } = useTranslation()
  const max = Math.min(Math.max(field.rules?.max ?? 5, 1), 10)
  const n = typeof value === 'number' ? value : 0
  const [hover, setHover] = useState(0)
  return (
    <div className="flex items-center gap-1" onMouseLeave={() => setHover(0)}>
      {Array.from({ length: max }, (_, i) => i + 1).map((s) => (
        <button key={s} type="button" disabled={readonly} aria-label={`${s} / ${max}`} onMouseEnter={() => setHover(s)}
          onClick={() => onChange(s === n && field.nullable ? null : s)} className="cursor-pointer p-0.5">
          <Star className={cn('size-6 transition-colors', s <= (hover || n) ? 'fill-amber-400 text-amber-400' : 'text-muted-foreground/40')} />
        </button>
      ))}
      {n > 0 && <span className="ms-2 text-sm text-muted-foreground">{n} / {max}</span>}
      {n > 0 && !readonly && field.nullable && <button type="button" onClick={() => onChange(null)} className="ms-1 cursor-pointer text-xs text-muted-foreground underline">{t('iface.ui.clear')}</button>}
    </div>
  )
}

function DatetimeEditor({ field, value, onChange, readonly }: EditorProps) {
  const { i18n } = useTranslation()
  const withTime = field.type === 'date_time'
  const hijri = optionsOf(field).hijri === true
  const v = typeof value === 'string' && value ? value : ''
  const local = withTime && v ? toLocalInput(v) : v
  return (
    <div className="space-y-1">
      <Input type={withTime ? 'datetime-local' : 'date'} disabled={readonly} value={local}
        onChange={(e) => onChange(e.target.value ? (withTime ? new Date(e.target.value).toISOString() : e.target.value) : null)} />
      {hijri && v && <p className="text-xs text-muted-foreground">{formatDate(v, i18n.resolvedLanguage ?? 'ar', withTime, true)}</p>}
    </div>
  )
}

/** ISO time to the `datetime-local` format in the browser's time zone. */
function toLocalInput(iso: string) {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return ''
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`
}

export function JsonEditor({ value, onChange, readonly }: EditorProps) {
  const { t } = useTranslation()
  const [text, setText] = useState(() => (value === null || value === undefined ? '' : JSON.stringify(value, null, 2)))
  const [bad, setBad] = useState(false)
  return (
    <>
      <Textarea dir="ltr" rows={6} disabled={readonly} className={cn('font-mono text-[13px]', bad && 'border-danger')} value={text}
        onChange={(e) => {
          setText(e.target.value)
          try {
            onChange(e.target.value.trim() ? JSON.parse(e.target.value) : null)
            setBad(false)
          } catch {
            setBad(true)
          }
        }} />
      {bad && <p className="text-xs text-danger">{t('content.invalid_json')}</p>}
    </>
  )
}

function SubInput({ sf, value, onChange, readonly }: { sf: Subfield; value: unknown; onChange: (v: unknown) => void; readonly: boolean }) {
  switch (sf.kind) {
    case 'rich_text':
      return <RichTextEditor compact value={value} onChange={onChange} readonly={readonly} />
    case 'boolean':
      return <Switch checked={!!value} onChange={onChange} disabled={readonly} />
    case 'number':
      return <Input type="number" step="any" disabled={readonly} value={str(value)} onChange={(e) => onChange(e.target.value === '' ? null : Number(e.target.value))} />
    case 'date':
      return <Input type="date" disabled={readonly} value={str(value)} onChange={(e) => onChange(e.target.value || null)} />
    case 'text':
      return <Textarea dir="auto" rows={2} className="min-h-0" disabled={readonly} value={str(value)} onChange={(e) => onChange(e.target.value || null)} />
    default:
      return <Input dir="auto" disabled={readonly} value={str(value)} onChange={(e) => onChange(e.target.value || null)} />
  }
}

function ListEditor({ field, value, onChange, readonly }: EditorProps) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const subs = subfieldsOf(field)
  const max = Number(optionsOf(field).max_items) || 100
  const rows = Array.isArray(value) ? (value as Record<string, unknown>[]) : []
  const set = (next: Record<string, unknown>[]) => onChange(next.length ? next : field.nullable ? null : [])
  const move = (i: number, d: number) => {
    const next = [...rows]
    ;[next[i], next[i + d]] = [next[i + d], next[i]]
    set(next)
  }
  if (!subs.length) return <JsonEditor field={field} value={value} onChange={onChange} readonly={readonly} title={null} />
  return (
    <div className="space-y-2">
      {rows.map((row, i) => (
        <div key={i} className="rounded-lg border bg-card p-3">
          <div className="mb-2 flex items-center gap-1">
            <span className="grid size-5 place-items-center rounded bg-muted text-[11px] font-medium text-muted-foreground">{i + 1}</span>
            {!readonly && (
              <span className="ms-auto flex gap-0.5">
                <Button type="button" variant="ghost" size="icon" className="size-7" disabled={i === 0} aria-label={t('iface.ui.move_up')} onClick={() => move(i, -1)}><ArrowUp /></Button>
                <Button type="button" variant="ghost" size="icon" className="size-7" disabled={i === rows.length - 1} aria-label={t('iface.ui.move_down')} onClick={() => move(i, 1)}><ArrowDown /></Button>
                <Button type="button" variant="ghost" size="icon" className="size-7 text-danger" aria-label={t('iface.ui.remove')} onClick={() => set(rows.filter((_, j) => j !== i))}><Trash2 /></Button>
              </span>
            )}
          </div>
          <div className="grid gap-3 sm:grid-cols-2">
            {subs.map((sf) => (
              <label key={sf.name} className={cn('space-y-1', (sf.kind === 'text' || sf.kind === 'rich_text') && 'sm:col-span-2')}>
                <span className="block text-xs font-medium text-muted-foreground">{pickLabel(sf.labels, locale) ?? sf.name}</span>
                <SubInput sf={sf} value={row[sf.name]} readonly={readonly}
                  onChange={(v) => set(rows.map((r, j) => (j === i ? { ...r, [sf.name]: v } : r)))} />
              </label>
            ))}
          </div>
        </div>
      ))}
      {!readonly && rows.length < max && (
        <Button type="button" variant="outline" className="w-full border-dashed" onClick={() => set([...rows, {}])}><Plus />{t('iface.ui.add_item')}</Button>
      )}
    </div>
  )
}

function newBlockId() {
  return `b${Math.random().toString(36).slice(2, 10)}`
}

function BlocksEditor({ field, value, onChange, readonly }: EditorProps) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const types = blockTypesOf(field)
  const max = Number(optionsOf(field).max_items) || 100
  const blocks = Array.isArray(value) ? (value as Block[]) : []
  const [adding, setAdding] = useState(false)
  const set = (next: Block[]) => onChange(next.length ? next : field.nullable ? null : [])
  const move = (i: number, d: number) => {
    const next = [...blocks]
    ;[next[i], next[i + d]] = [next[i + d], next[i]]
    set(next)
  }
  const label = (type: string) => pickLabel(types.find((b) => b.type === type)?.labels, locale) ?? type
  if (!types.length) return <JsonEditor field={field} value={value} onChange={onChange} readonly={readonly} title={null} />
  return (
    <div className="space-y-2">
      {blocks.map((block, i) => {
        const def = types.find((b) => b.type === block.type)
        const subs = def?.fields ?? []
        const data = block.data ?? {}
        return (
          <section key={block.id ?? i} className="rounded-lg border bg-card" aria-label={label(block.type)}>
            <header className="flex items-center gap-2 border-b bg-muted/30 px-3 py-1.5">
              <Blocks className="size-4 text-primary" aria-hidden />
              <span className="text-sm font-medium">{label(block.type)}</span>
              {!def && <span className="text-xs text-danger">{t('iface.ui.unknown_block')}</span>}
              {!readonly && (
                <span className="ms-auto flex gap-0.5">
                  <Button type="button" variant="ghost" size="icon" className="size-7" disabled={i === 0} aria-label={t('iface.ui.move_up')} onClick={() => move(i, -1)}><ArrowUp /></Button>
                  <Button type="button" variant="ghost" size="icon" className="size-7" disabled={i === blocks.length - 1} aria-label={t('iface.ui.move_down')} onClick={() => move(i, 1)}><ArrowDown /></Button>
                  <Button type="button" variant="ghost" size="icon" className="size-7 text-danger" aria-label={t('iface.ui.remove')} onClick={() => set(blocks.filter((_, j) => j !== i))}><Trash2 /></Button>
                </span>
              )}
            </header>
            {subs.length > 0 && (
              <div className="grid gap-3 p-3 sm:grid-cols-2">
                {subs.map((sf) => (
                  <label key={sf.name} className={cn('space-y-1', (sf.kind === 'text' || sf.kind === 'rich_text') && 'sm:col-span-2')}>
                    <span className="block text-xs font-medium text-muted-foreground">{pickLabel(sf.labels, locale) ?? sf.name}</span>
                    <SubInput sf={sf} value={data[sf.name]} readonly={readonly}
                      onChange={(v) => set(blocks.map((b, j) => {
                        if (j !== i) return b
                        const nextData = { ...b.data, [sf.name]: v }
                        if (v === null || v === undefined) delete nextData[sf.name]
                        return { ...b, data: nextData }
                      }))} />
                  </label>
                ))}
              </div>
            )}
          </section>
        )
      })}
      {!readonly && blocks.length < max && (adding ? (
        <div className="flex flex-wrap gap-2 rounded-lg border border-dashed p-2">
          {types.map((b) => (
            <Button key={b.type} type="button" variant="outline" size="sm"
              onClick={() => { set([...blocks, { id: newBlockId(), type: b.type, data: {} }]); setAdding(false) }}>
              {pickLabel(b.labels, locale) ?? b.type}
            </Button>
          ))}
          <Button type="button" variant="ghost" size="sm" className="ms-auto" onClick={() => setAdding(false)}>{t('model.cancel')}</Button>
        </div>
      ) : (
        <Button type="button" variant="outline" className="w-full border-dashed" onClick={() => types.length === 1 ? set([...blocks, { id: newBlockId(), type: types[0].type, data: {} }]) : setAdding(true)}>
          <Plus />{t('iface.ui.add_block')}
        </Button>
      ))}
    </div>
  )
}

function RichTextField({ field, value, onChange, readonly }: EditorProps) {
  return <RichTextEditor value={value} onChange={onChange} readonly={readonly} images={optionsOf(field).images === true} nullable={field.nullable} />
}

function GeoPointEditor({ value, onChange, readonly }: EditorProps) {
  const { t } = useTranslation()
  const p = (value && typeof value === 'object' ? value : {}) as { lat?: number; lng?: number }
  const [busy, setBusy] = useState(false)
  const set = (k: 'lat' | 'lng', raw: string) => {
    const next = { lat: p.lat ?? null, lng: p.lng ?? null, [k]: raw === '' ? null : Number(raw) }
    onChange(next.lat === null && next.lng === null ? null : next)
  }
  const has = typeof p.lat === 'number' && typeof p.lng === 'number'
  const url = useMemo(() => (has ? `https://www.openstreetmap.org/?mlat=${p.lat}&mlon=${p.lng}#map=16/${p.lat}/${p.lng}` : ''), [has, p.lat, p.lng])
  return (
    <div className="space-y-2">
      <div className="grid grid-cols-2 gap-2">
        <label className="space-y-1"><span className="block text-xs text-muted-foreground">{t('iface.ui.lat')}</span>
          <Input dir="ltr" type="number" step="any" min={-90} max={90} disabled={readonly} value={str(p.lat)} onChange={(e) => set('lat', e.target.value)} /></label>
        <label className="space-y-1"><span className="block text-xs text-muted-foreground">{t('iface.ui.lng')}</span>
          <Input dir="ltr" type="number" step="any" min={-180} max={180} disabled={readonly} value={str(p.lng)} onChange={(e) => set('lng', e.target.value)} /></label>
      </div>
      <div className="flex flex-wrap gap-2">
        {!readonly && 'geolocation' in navigator && (
          <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => {
            setBusy(true)
            navigator.geolocation.getCurrentPosition(
              (pos) => { setBusy(false); onChange({ lat: +pos.coords.latitude.toFixed(6), lng: +pos.coords.longitude.toFixed(6) }) },
              () => setBusy(false),
              { timeout: 10000 },
            )
          }}><LocateFixed />{t('iface.ui.my_location')}</Button>
        )}
        {has && <a href={url} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1.5 rounded-md border px-3 py-1.5 text-sm hover:bg-accent"><MapPinned className="size-4" />{t('iface.ui.open_map')}</a>}
      </div>
    </div>
  )
}

export const EDITORS: Record<ValueInterface, (p: EditorProps) => ReactNode> = {
  input: InputEditor,
  textarea: TextareaEditor,
  markdown: MarkdownEditor,
  rich_text: RichTextField,
  code: CodeEditor,
  slug: SlugEditor,
  color: ColorEditor,
  icon: IconEditor,
  select: SelectEditor,
  radio: RadioEditor,
  buttons: ButtonsEditor,
  checkboxes: CheckboxesEditor,
  tags: TagsEditor,
  toggle: ToggleEditor,
  slider: SliderEditor,
  rating: RatingEditor,
  datetime: DatetimeEditor,
  json: JsonEditor,
  list: ListEditor,
  blocks: BlocksEditor,
  geo_point: GeoPointEditor,
}

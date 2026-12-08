// How each interface shows a value in tables and lists.
import { Star } from 'lucide-react'
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'

import { cn } from '@/lib/cn'
import { choiceLabel, formatDate, type InterfaceId, interfaceOf, optionsOf, pickLabel } from '@/lib/interfaces'
import { oneLine, useItemLabel } from '@/lib/display'
import type { Collection, Field, Row } from '@/lib/types'

import { iconFor } from './icons'
import { markdownSummary } from './markdown'
import { richTextSummary } from './rich-text-summary'

interface DisplayProps { field: Field; value: unknown; locale: string; all: Collection[] }

const Dash = () => <span className="text-muted-foreground">—</span>

function Chips({ items }: { items: string[] }) {
  const shown = items.slice(0, 3)
  return (
    <span className="inline-flex items-center gap-1">
      {shown.map((s, i) => <span key={i} className="rounded bg-accent px-1.5 py-0.5 text-xs text-accent-foreground">{s}</span>)}
      {items.length > shown.length && <span className="text-xs text-muted-foreground">+{items.length - shown.length}</span>}
    </span>
  )
}

const plain = ({ value }: DisplayProps) => <span dir="auto">{String(value)}</span>
/** Related items named as the field asks (`lib/display.ts`), in the content language. */
function Related({ field, value, all }: DisplayProps) {
  const name = useItemLabel()
  const target = all.find((c) => c.name === field.relation?.collection)
  if (Array.isArray(value)) {
    if (!value.length) return <Dash />
    const labels = value.map((r) => name(target, r as Row, field))
    return <span title={labels.map(oneLine).join('\n')}><Chips items={labels.map((l) => l.title)} /></span>
  }
  if (typeof value !== 'object') return <span className="tabular-nums text-muted-foreground">#{String(value)}</span>
  const l = name(target, value as Row, field)
  return (
    <span dir="auto" title={oneLine(l)}>
      {l.title}
      {l.detail.length > 0 && <span className="text-muted-foreground"> · {l.detail.join(' · ')}</span>}
    </span>
  )
}
const related = (p: DisplayProps) => <Related {...p} />
const choice = ({ field, value, locale }: DisplayProps) => <span dir="auto">{choiceLabel(field, value, locale)}</span>
const list = ({ field, value, locale }: DisplayProps) =>
  Array.isArray(value) && value.length ? <Chips items={value.map((v) => choiceLabel(field, v, locale))} /> : <Dash />

export const DISPLAYS: Record<InterfaceId, (p: DisplayProps) => ReactNode> = {
  input: ({ field, value, locale }) => {
    const o = optionsOf(field)
    const unit = !!(o.prefix || o.suffix)
    // Numbers get grouping; a decimal with a unit (a price) always shows two places.
    const text = typeof value === 'number' && !o.monospace
      ? new Intl.NumberFormat(locale, field.type === 'decimal' && unit ? { minimumFractionDigits: 2, maximumFractionDigits: 6 } : { maximumFractionDigits: 6 }).format(value)
      : String(value)
    return <span dir="auto" className={cn(o.monospace === true && 'font-mono text-xs', typeof value === 'number' && 'tabular-nums')}>{[o.prefix, text, o.suffix].filter((x) => typeof x === 'string' && x).join(' ')}</span>
  },
  textarea: plain,
  markdown: ({ value }) => <span dir="auto">{markdownSummary(String(value))}</span>,
  rich_text: ({ value }) => <span dir="auto">{richTextSummary(value) || '—'}</span>,
  code: ({ value }) => <span dir="ltr" className="font-mono text-xs">{String(value).split('\n')[0]}</span>,
  slug: ({ field, value }) => <span dir="auto" className={cn(optionsOf(field).arabic !== true && 'font-mono text-xs')}>{String(value)}</span>,
  color: ({ value }) => (
    <span className="inline-flex items-center gap-1.5">
      <span className="size-3.5 rounded-full border" style={{ background: /^#[0-9a-f]{6,8}$/i.test(String(value)) ? String(value) : undefined }} />
      <span dir="ltr" className="font-mono text-xs">{String(value)}</span>
    </span>
  ),
  icon: ({ value }) => {
    const I = iconFor(value)
    return <span className="inline-flex items-center gap-1.5">{I && <I className="size-4 text-primary" />}<span className="font-mono text-xs">{String(value)}</span></span>
  },
  select: choice,
  radio: choice,
  buttons: choice,
  checkboxes: list,
  tags: list,
  toggle: function Toggle({ field, value, locale }) {
    const { t } = useTranslation()
    const o = optionsOf(field)
    const text = pickLabel(value ? o.label_on : o.label_off, locale) ?? t(value ? 'iface.ui.on' : 'iface.ui.off')
    return <span className={cn('inline-flex items-center gap-1.5 text-xs', value ? 'text-success' : 'text-muted-foreground')}>
      <span className={cn('size-2 rounded-full', value ? 'bg-success' : 'bg-muted-foreground/40')} />{text}
    </span>
  },
  slider: ({ field, value }) => {
    const min = field.rules?.min ?? 0
    const max = field.rules?.max ?? 100
    const pct = Math.max(0, Math.min(100, ((Number(value) - min) / (max - min || 1)) * 100))
    return <span className="inline-flex items-center gap-2"><span className="h-1.5 w-16 overflow-hidden rounded-full bg-muted"><span className="block h-full bg-primary" style={{ width: `${pct}%` }} /></span><span className="tabular-nums">{String(value)}</span></span>
  },
  rating: ({ field, value }) => {
    const max = Math.min(Math.max(field.rules?.max ?? 5, 1), 10)
    return <span className="inline-flex" aria-label={`${String(value)} / ${max}`}>{Array.from({ length: max }, (_, i) => <Star key={i} className={cn('size-3.5', i < Number(value) ? 'fill-amber-400 text-amber-400' : 'text-muted-foreground/30')} />)}</span>
  },
  datetime: ({ field, value, locale }) => <span className="tabular-nums">{formatDate(String(value), locale, field.type === 'date_time', optionsOf(field).hijri === true)}</span>,
  json: ({ value }) => <span dir="ltr" className="font-mono text-xs">{JSON.stringify(value)}</span>,
  list: function ListCount({ value }) {
    const { t } = useTranslation()
    return <span className="text-muted-foreground">{t('iface.ui.items', { count: Array.isArray(value) ? value.length : 0 })}</span>
  },
  blocks: function BlockCount({ value }) {
    const { t } = useTranslation()
    return <span className="text-muted-foreground">{t('iface.ui.blocks', { count: Array.isArray(value) ? value.length : 0 })}</span>
  },
  geo_point: ({ value }) => {
    const p = value as { lat?: number; lng?: number }
    return <span dir="ltr" className="font-mono text-xs tabular-nums">{p?.lat?.toFixed?.(4)}, {p?.lng?.toFixed?.(4)}</span>
  },
  image: related,
  file: related,
  m2o: related,
  o2m: related,
  m2m: related,
}

/** A field's value as its interface shows it. */
export function DisplayValue({ field, value, locale, all }: DisplayProps) {
  if (value === null || value === undefined || value === '' || (Array.isArray(value) && !value.length && !field.relation)) return <Dash />
  const id = interfaceOf(field)
  // Translatable values arrive already resolved to one locale.
  if (field.translations && typeof value === 'object') return <span dir="auto">{pickLabel(value, locale) ?? '—'}</span>
  // Encrypted values stay hidden in lists; the item form shows them.
  if (field.type === 'encrypted') return <span className="tracking-widest text-muted-foreground" aria-label="••••••">••••••</span>
  const Show = DISPLAYS[id]
  return <Show field={field} value={value} locale={locale} all={all} />
}

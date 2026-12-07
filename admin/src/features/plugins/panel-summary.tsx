// What a plugin adds to the panel and which collections its frames may read
// and write, so a platform admin sees it before turning the plugin on.
import { Columns3, LayoutGrid, type LucideIcon, Puzzle, ShieldAlert, TextCursorInput } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Badge } from '@/components/ui/misc'
import { cn } from '@/lib/cn'

import { localized, type PluginPanel } from './use-plugins'

const KINDS: { key: 'interfaces' | 'layouts' | 'modules'; icon: LucideIcon }[] = [
  { key: 'interfaces', icon: TextCursorInput },
  { key: 'layouts', icon: Columns3 },
  { key: 'modules', icon: LayoutGrid },
]

export function PanelSummary({ panel }: { panel: PluginPanel }) {
  const { t, i18n } = useTranslation()
  const lang = i18n.resolvedLanguage ?? 'ar'
  const entries = KINDS.flatMap(({ key, icon }) => Object.entries(panel[key] ?? {}).map(([name, e]) => ({ kind: key, icon, name, e })))
  if (!entries.length) return null
  // System collections are refused by the bridge, so they are not listed as reachable.
  const reachable = (list?: string[]) => (list ?? []).filter((c) => !c.toLowerCase().startsWith('majan_'))
  const read = reachable(panel.access?.read)
  const write = reachable(panel.access?.write)
  // `write` implies read; list each collection once, under its strongest right.
  const readOnly = read.filter((c) => !write.includes(c))
  const wide = read.includes('*') || write.includes('*')

  const list = (names: string[]) => names.length
    ? names.map((c) => c === '*'
      ? <Badge key={c} tone="warning">{t('extensions.all_collections')}</Badge>
      : <Badge key={c} className="font-mono" dir="ltr">{c}</Badge>)
    : <span className="text-muted-foreground">{t('extensions.none')}</span>

  return (
    <section className="space-y-2 rounded-lg border p-3 text-sm">
      <h3 className="flex items-center gap-1.5 text-xs font-semibold text-muted-foreground">
        <Puzzle className="size-3.5" />{t('extensions.panel_title')}
      </h3>
      <ul className="space-y-1">
        {entries.map(({ kind, icon: Icon, name, e }) => (
          <li key={`${kind}:${name}`} className="flex flex-wrap items-center gap-1.5">
            <Icon className="size-3.5 shrink-0 text-muted-foreground" />
            <span>{localized(e.label, lang, name)}</span>
            <span className="text-xs text-muted-foreground">· {t(`extensions.kinds.${kind}`)}</span>
            {kind === 'interfaces' && !!e.types?.length && <span dir="ltr" className="font-mono text-[11px] text-muted-foreground">{e.types.join(', ')}</span>}
          </li>
        ))}
      </ul>
      <div className={cn('space-y-1.5 rounded-md px-2.5 py-2', wide ? 'bg-warning/15' : 'bg-muted')}>
        <p className="flex items-center gap-1.5 text-xs font-medium">
          {wide && <ShieldAlert className="size-3.5 shrink-0 text-warning" />}
          {t('extensions.access_title')}
        </p>
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          <span className="text-muted-foreground">{t('extensions.can_write')}</span>{list(write)}
        </div>
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          <span className="text-muted-foreground">{t('extensions.can_read')}</span>{list(readOnly)}
        </div>
        <p className="text-[11px] text-muted-foreground">{t('extensions.access_note')}</p>
        <p className="text-[11px] font-medium">{t('extensions.trust_warning')}</p>
      </div>
    </section>
  )
}

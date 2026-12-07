import { LayoutDashboard } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { EmptyState } from '@/components/ui/misc'
import type { Collection } from '@/lib/types'

import { type Dashboard, type PanelDef, pick } from '../types'
import { type Linker, spanClass, WidgetView, type WidgetSource } from './widget-view'

/** A dashboard: its widgets in reading order on a 12-column grid. */
export function DashboardView({ dashboard: d, def, source, all, linker, heading = true }: {
  dashboard: Dashboard
  def: PanelDef
  source: (d: Dashboard) => WidgetSource
  all: Collection[]
  linker: Linker
  heading?: boolean
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  return (
    <div>
      {heading && <h1 className="mb-5 text-xl font-semibold tracking-tight">{pick(d.label, locale, d.key)}</h1>}
      {d.widgets.length === 0 ? (
        <EmptyState icon={LayoutDashboard} title={t('app_panel.empty_dashboard')} />
      ) : (
        <div className="grid grid-cols-12 gap-4">
          {d.widgets.map((w) => (
            <div key={w.id} className={spanClass(w.span)}>
              <WidgetView w={w} def={def} source={source(d)} all={all} linker={linker} />
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

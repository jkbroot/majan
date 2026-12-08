import { Fragment, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Dialog } from '@/components/ui/dialog'
import { Kbd } from '@/components/ui/kbd'
import { SHORTCUTS, useShortcut } from '@/lib/shortcuts'

const SCOPES = ['global', 'list', 'item', 'flow', 'dashboard'] as const

export const openShortcuts = () => window.dispatchEvent(new Event('majan:shortcuts'))

/** The panel's shortcuts, opened with `?`. */
export function ShortcutsHelp() {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  useShortcut('shift+/', () => setOpen(true))
  useEffect(() => {
    const show = () => setOpen(true)
    window.addEventListener('majan:shortcuts', show)
    return () => window.removeEventListener('majan:shortcuts', show)
  }, [])
  return (
    <Dialog open={open} onClose={() => setOpen(false)} title={t('shortcuts.title')} small>
      <div className="space-y-5">
        {SCOPES.map((scope) => (
          <section key={scope}>
            <h3 className="mb-2 text-xs font-medium text-muted-foreground">{t(`shortcuts.scope.${scope}`)}</h3>
            <dl className="grid grid-cols-[1fr_auto] items-center gap-x-4 gap-y-2 text-sm">
              {SHORTCUTS.filter((s) => s.scope === scope).map((s) => (
                <Fragment key={s.combo}>
                  <dt>{t(s.label)}</dt>
                  <dd><Kbd combo={s.combo} /></dd>
                </Fragment>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  )
}

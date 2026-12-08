import { X } from 'lucide-react'
import { type ReactNode, useEffect, useRef } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from './button'
import { RowScope } from './input'

/**
 * A side panel on the inline-end edge (right in LTR, left in RTL), built on <dialog>.
 * `docked` renders it inside the layout instead, without covering the page
 * (an inspector next to a canvas).
 */
export function Sheet({ open, onClose, title, description, children, footer, docked, narrow }: {
  open: boolean
  onClose: () => void
  title: ReactNode
  description?: ReactNode
  children: ReactNode
  footer?: ReactNode
  docked?: boolean
  /** Docked only: a slimmer panel (a log beside a canvas). */
  narrow?: boolean
}) {
  if (docked) {
    if (!open) return null
    return (
      <aside className={`flex h-full ${narrow ? 'w-[min(340px,100%)]' : 'w-[min(440px,100%)]'} shrink-0 flex-col border-s bg-card text-card-foreground`} aria-label={typeof title === 'string' ? title : undefined}>
        <SheetBody onClose={onClose} title={title} description={description} footer={footer} compact>{children}</SheetBody>
      </aside>
    )
  }
  return <ModalSheet open={open} onClose={onClose} title={title} description={description} footer={footer}>{children}</ModalSheet>
}

function ModalSheet({ open, onClose, title, description, children, footer }: {
  open: boolean
  onClose: () => void
  title: ReactNode
  description?: ReactNode
  children: ReactNode
  footer?: ReactNode
}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const d = ref.current
    if (!d) return
    if (open && !d.open) d.showModal()
    if (!open && d.open) d.close()
  }, [open])

  return (
    <dialog
      ref={ref}
      onClose={onClose}
      className="fixed inset-y-0 end-0 start-auto m-0 h-dvh max-h-none w-[min(620px,100vw)] max-w-none border-s bg-card p-0 text-card-foreground shadow-2xl backdrop:bg-black/40 backdrop:backdrop-blur-[2px]"
    >
      <SheetBody onClose={onClose} title={title} description={description} footer={footer}>{children}</SheetBody>
    </dialog>
  )
}

function SheetBody({ onClose, title, description, children, footer, compact }: {
  onClose: () => void
  title: ReactNode
  description?: ReactNode
  children: ReactNode
  footer?: ReactNode
  compact?: boolean
}) {
  const { t } = useTranslation()
  const pad = compact ? 'px-4' : 'px-6'
  return (
    <RowScope>
      <div className="flex h-full min-h-0 flex-col">
        <div className={`flex items-start justify-between gap-4 border-b ${pad} ${compact ? 'py-3' : 'py-4'}`}>
          <div className="min-w-0">
            <h2 className="text-base font-semibold">{title}</h2>
            {description && <p className="mt-0.5 truncate text-sm text-muted-foreground">{description}</p>}
          </div>
          <Button variant="ghost" size="icon" onClick={onClose} aria-label={t('common.close')}><X /></Button>
        </div>
        <div className={`min-h-0 flex-1 overflow-y-auto ${pad} py-5`}>{children}</div>
        {footer && <div className={`flex items-center justify-end gap-2 border-t bg-muted/40 ${pad} py-3`}>{footer}</div>}
      </div>
    </RowScope>
  )
}

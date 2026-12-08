import { ChevronDown, FilePlus2 } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Kbd } from '@/components/ui/kbd'
import { ariaKeys } from '@/lib/shortcuts'

/** The item's save button, with "save and create new" in a menu beside it. */
export function SaveButton({ children, disabled, onSave, onSaveNew, newDisabled }: {
  children: ReactNode
  disabled: boolean
  onSave: () => void
  /** Absent where a new item cannot follow (versions, singletons). */
  onSaveNew?: () => void
  newDisabled?: boolean
}) {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const away = (e: PointerEvent) => !box.current?.contains(e.target as Node) && setOpen(false)
    const esc = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false)
    document.addEventListener('pointerdown', away)
    document.addEventListener('keydown', esc)
    return () => {
      document.removeEventListener('pointerdown', away)
      document.removeEventListener('keydown', esc)
    }
  }, [open])

  const main = (
    <Button disabled={disabled} onClick={onSave} aria-keyshortcuts={ariaKeys('mod+s')} className={onSaveNew ? 'rounded-e-none' : undefined}>
      {children}
      <Kbd combo="mod+s" inset />
    </Button>
  )
  if (!onSaveNew) return main
  return (
    <div ref={box} className="relative flex">
      {main}
      <Button
        size="icon"
        className="w-8 rounded-s-none border-s border-primary-foreground/20"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t('content.save_options')}
        onClick={() => setOpen((o) => !o)}
      >
        <ChevronDown />
      </Button>
      {open && (
        <div role="menu" className="absolute end-0 top-full z-30 mt-1 min-w-56 rounded-lg border bg-card p-1 shadow-lg">
          <button
            type="button"
            role="menuitem"
            disabled={newDisabled}
            aria-keyshortcuts={ariaKeys('mod+shift+s')}
            className="flex w-full items-center gap-3 whitespace-nowrap rounded px-2 py-1.5 text-start text-sm hover:bg-muted disabled:pointer-events-none disabled:opacity-50 [&_svg]:size-4 [&_svg]:text-muted-foreground"
            onClick={() => {
              setOpen(false)
              onSaveNew()
            }}
          >
            <FilePlus2 />
            <span className="flex-1">{t('content.save_and_new')}</span>
            <Kbd combo="mod+shift+s" />
          </button>
        </div>
      )}
    </div>
  )
}

import { cn } from '@/lib/cn'
import { comboText } from '@/lib/shortcuts'

/** A key combo as the reader's platform writes it; `inset` sits inside a button. */
export function Kbd({ combo, inset, className }: { combo: string; inset?: boolean; className?: string }) {
  return (
    <kbd
      dir="ltr"
      aria-hidden
      className={cn(
        'inline-flex h-5 min-w-5 items-center justify-center rounded px-1 font-sans text-[10px] font-medium leading-none tracking-wide',
        inset ? 'hidden border border-current/25 opacity-75 sm:inline-flex' : 'border bg-muted text-muted-foreground',
        className,
      )}
    >
      {comboText(combo)}
    </kbd>
  )
}

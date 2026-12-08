import { createContext, forwardRef, useContext, useId, type InputHTMLAttributes, type LabelHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from 'react'

import { cn } from '@/lib/cn'

const field =
  'h-9 w-full rounded-md border border-input bg-card px-3 text-sm shadow-xs transition-colors placeholder:text-muted-foreground focus-visible:border-primary disabled:opacity-50'

/** The label and note of the enclosing `FormRow`, named on its controls. */
const RowContext = createContext<{ label?: string; note?: string }>({})

/** Starts a new naming scope: dialogs and sheets opened from inside a row are not named by it. */
export function RowScope({ children }: { children: ReactNode }) {
  return <RowContext.Provider value={{}}>{children}</RowContext.Provider>
}

/** `aria-labelledby` and `aria-describedby` from the row, unless the control is named its own way. */
function useRowNames(props: { id?: string; 'aria-label'?: string; 'aria-labelledby'?: string; 'aria-describedby'?: string }) {
  const row = useContext(RowContext)
  const named = props.id !== undefined || props['aria-label'] !== undefined || props['aria-labelledby'] !== undefined
  return {
    'aria-labelledby': named ? props['aria-labelledby'] : row.label,
    'aria-describedby': props['aria-describedby'] ?? row.note,
  }
}

export const Input = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement>>(({ className, ...props }, ref) => (
  <input ref={ref} className={cn(field, className)} {...props} {...useRowNames(props)} />
))
Input.displayName = 'Input'

export const Select = forwardRef<HTMLSelectElement, SelectHTMLAttributes<HTMLSelectElement>>(({ className, ...props }, ref) => (
  <select ref={ref} className={cn(field, 'pe-8', className)} {...props} {...useRowNames(props)} />
))
Select.displayName = 'Select'

export function Label({ className, ...props }: LabelHTMLAttributes<HTMLLabelElement>) {
  return <label className={cn('text-sm font-medium text-foreground', className)} {...props} />
}

export function Checkbox({ label, ...props }: InputHTMLAttributes<HTMLInputElement> & { label: string }) {
  return (
    <label className="inline-flex cursor-pointer items-center gap-2 text-sm">
      <input type="checkbox" className="size-4 rounded border-input accent-[var(--primary)]" {...props} />
      {label}
    </label>
  )
}

export const Textarea = forwardRef<HTMLTextAreaElement, TextareaHTMLAttributes<HTMLTextAreaElement>>(({ className, ...props }, ref) => (
  <textarea ref={ref} className={cn(field, 'h-auto min-h-24 py-2 leading-relaxed', className)} {...props} {...useRowNames(props)} />
))
Textarea.displayName = 'Textarea'

/** Label + control + optional hint/error, the building block of every form. */
export function FormRow({ label, hint, error, children, className }: {
  label?: ReactNode
  hint?: ReactNode
  error?: ReactNode
  children: ReactNode
  className?: string
}) {
  const id = useId()
  const note = error || hint ? `${id}n` : undefined
  return (
    <RowContext.Provider value={{ label: label ? `${id}l` : undefined, note }}>
      <div className={cn('space-y-1.5', className)}>
        {label && (
          // Clicking the label focuses the row's first control, as a <label for> would.
          <div id={`${id}l`} className="text-sm font-medium" onClick={(e) => e.currentTarget.parentElement?.querySelector<HTMLElement>('input:not([type=checkbox]), select, textarea')?.focus()}>
            {label}
          </div>
        )}
        {children}
        {error ? <p id={note} className="text-xs text-danger">{error}</p> : hint ? <p id={note} className="text-xs text-muted-foreground">{hint}</p> : null}
      </div>
    </RowContext.Provider>
  )
}

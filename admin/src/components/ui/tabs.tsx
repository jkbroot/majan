import { cn } from '@/lib/cn'

export function Tabs<T extends string>({ value, onChange, items }: {
  value: T
  onChange: (v: T) => void
  items: { value: T; label: string; hidden?: boolean }[]
}) {
  return (
    <div role="tablist" className="mb-5 flex gap-1 border-b">
      {items.filter((i) => !i.hidden).map((i) => (
        <button
          key={i.value}
          role="tab"
          type="button"
          aria-selected={value === i.value}
          onClick={() => onChange(i.value)}
          className={cn(
            '-mb-px cursor-pointer border-b-2 px-3 py-2 text-sm transition-colors',
            value === i.value ? 'border-primary font-medium text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground',
          )}
        >
          {i.label}
        </button>
      ))}
    </div>
  )
}

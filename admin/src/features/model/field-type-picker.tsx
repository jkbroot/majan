import { Search } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Dialog } from '@/components/ui/dialog'
import { FIELD_PRESETS, type FieldPreset } from '@/lib/schema'

const GROUPS: FieldPreset['group'][] = ['text', 'number', 'choice', 'date', 'media', 'relation', 'advanced']

export function FieldTypePicker({ open, onClose, onPick }: { open: boolean; onClose: () => void; onPick: (p: FieldPreset) => void }) {
  const { t } = useTranslation()
  const [q, setQ] = useState('')
  const s = q.trim().toLowerCase()
  const fits = (p: FieldPreset) => !s || p.id.includes(s) || t(`field.presets.${p.id}`).toLowerCase().includes(s) || t(`field.groups.${p.group}`).toLowerCase().includes(s)
  return (
    <Dialog open={open} onClose={() => { setQ(''); onClose() }} title={t('field.choose_type')}>
      <label className="mb-4 flex h-9 items-center gap-2 rounded-md border bg-background px-2 text-sm focus-within:ring-2 focus-within:ring-ring">
        <Search className="size-4 shrink-0 text-muted-foreground" />
        <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t('field.search_types')} className="min-w-0 flex-1 bg-transparent outline-none"
          onKeyDown={(e) => { if (e.key === 'Enter') e.preventDefault() }}
          // On release, so the key never reaches the field sheet that opens next.
          onKeyUp={(e) => {
            const only = FIELD_PRESETS.filter(fits)
            if (e.key === 'Enter' && only.length === 1) { setQ(''); onPick(only[0]) }
          }} />
      </label>
      <div className="space-y-5">
        {GROUPS.filter((g) => FIELD_PRESETS.some((p) => p.group === g && fits(p))).map((g) => (
          <section key={g}>
            <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t(`field.groups.${g}`)}</h3>
            <div className="grid gap-2 sm:grid-cols-3">
              {FIELD_PRESETS.filter((p) => p.group === g && fits(p)).map((p) => (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => { setQ(''); onPick(p) }}
                  className="flex cursor-pointer items-start gap-3 rounded-lg border bg-card p-3 text-start transition-colors hover:border-primary hover:bg-accent/50"
                >
                  <span className="grid size-8 shrink-0 place-items-center rounded-md bg-accent text-accent-foreground"><p.icon className="size-4" /></span>
                  <span className="min-w-0">
                    <span className="block text-sm font-medium">{t(`field.presets.${p.id}`)}</span>
                    {((p.relation && p.group === 'relation') || p.id === 'encrypted') && <span className="mt-0.5 block text-xs leading-snug text-muted-foreground">{t(`field.preset_hints.${p.id}`)}</span>}
                  </span>
                </button>
              ))}
            </div>
          </section>
        ))}
      </div>
    </Dialog>
  )
}

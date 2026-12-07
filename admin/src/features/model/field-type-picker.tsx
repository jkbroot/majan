import { useTranslation } from 'react-i18next'

import { Dialog } from '@/components/ui/dialog'
import { FIELD_PRESETS, type FieldPreset } from '@/lib/schema'

const GROUPS: FieldPreset['group'][] = ['text', 'number', 'choice', 'date', 'media', 'relation', 'advanced']

export function FieldTypePicker({ open, onClose, onPick }: { open: boolean; onClose: () => void; onPick: (p: FieldPreset) => void }) {
  const { t } = useTranslation()
  return (
    <Dialog open={open} onClose={onClose} title={t('field.choose_type')}>
      <div className="space-y-5">
        {GROUPS.map((g) => (
          <section key={g}>
            <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">{t(`field.groups.${g}`)}</h3>
            <div className="grid gap-2 sm:grid-cols-3">
              {FIELD_PRESETS.filter((p) => p.group === g).map((p) => (
                <button
                  key={p.id}
                  type="button"
                  onClick={() => onPick(p)}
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

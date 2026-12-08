// Per-collection defaults for each audience (`majan_core::layout::Presentation`):
// table columns, form fields and the fields that name an item, for panel
// staff and for app users. Presentation only: policies still decide what
// each reader sees.
import i18next from 'i18next'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { FormRow } from '@/components/ui/input'
import { Tabs } from '@/components/ui/tabs'
import type { Audience } from '@/lib/display'
import { fieldLabel } from '@/lib/schema'
import type { Collection, Presentation, PresentationView } from '@/lib/types'

import { type FieldChoice, FieldListPicker } from './field-list-picker'

const SYSTEM = ['id', 'created_at', 'updated_at'] as const

function systemChoices(): FieldChoice[] {
  return SYSTEM.map((n) => ({ name: n, label: i18next.t(`relations.system.${n}`) }))
}

/** Fields that can name an item of `c`: columns that print as text (as `majan_core::display::fits`). */
export function displayChoices(c: Collection | undefined, locale: string): FieldChoice[] {
  if (!c) return []
  const own = c.fields
    .filter((f) => f.type !== 'alias' && f.type !== 'json' && f.type !== 'encrypted')
    .map((f) => ({ name: f.name, label: fieldLabel(f, locale) }))
  return [...own, ...systemChoices()]
}

/** Fields a table may show: everything but one-to-many lists (as `layout::shown`). */
const columnChoices = (c: Collection, locale: string): FieldChoice[] => [
  ...c.fields.filter((f) => f.relation?.kind !== 'o2m').map((f) => ({ name: f.name, label: fieldLabel(f, locale) })),
  ...systemChoices(),
]

const formChoices = (c: Collection, locale: string): FieldChoice[] => c.fields.map((f) => ({ name: f.name, label: fieldLabel(f, locale) }))

export function PresentationEditor({ collection, value, onChange }: {
  collection: Collection
  value: Presentation | null | undefined
  onChange: (next: Presentation | null) => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [who, setWho] = useState<Audience>('staff')
  const view: PresentationView = value?.[who] ?? {}
  const set = (key: keyof PresentationView, list: string[]) => {
    const nextView: PresentationView = { ...view, [key]: list }
    if (!list.length) delete nextView[key]
    const next: Presentation = { ...value, [who]: Object.keys(nextView).length ? nextView : null }
    if (!next.staff) delete next.staff
    if (!next.app) delete next.app
    onChange(next.staff || next.app ? next : null)
  }
  return (
    <div className="rounded-lg border p-4">
      <Tabs<Audience> value={who} onChange={setWho} items={[
        { value: 'staff', label: t('presentation.staff') },
        { value: 'app', label: t('presentation.app') },
      ]} />
      <p className="-mt-2 mb-4 text-xs text-muted-foreground">{t(`presentation.${who}_hint`)}</p>
      <div className="space-y-4">
        <FormRow label={t('presentation.columns')} hint={t('presentation.columns_hint')}>
          <FieldListPicker max={12} choices={columnChoices(collection, locale)} value={view.columns ?? []} onChange={(l) => set('columns', l)} />
        </FormRow>
        <FormRow label={t('presentation.form')} hint={t('presentation.form_hint')}>
          <FieldListPicker choices={formChoices(collection, locale)} value={view.form ?? []} onChange={(l) => set('form', l)} />
        </FormRow>
        <FormRow label={t('presentation.display')} hint={t('presentation.display_hint')}>
          <FieldListPicker max={5} choices={displayChoices(collection, locale)} value={view.display ?? []} onChange={(l) => set('display', l)} />
        </FormRow>
      </div>
    </div>
  )
}

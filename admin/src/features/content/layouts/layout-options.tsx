// Picking a layout and its fields. Readers keep their pick in this browser;
// platform admins can also make it the collection's default for everyone.
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { CalendarDays, Columns3, LayoutGrid, type LucideIcon, Map as MapIcon, Puzzle, Table2 } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { FormRow, Select } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { extensionLabel, extensionRef, extensionsOfKind, findExtension, useExtensions } from '@/features/extensions/use-extensions'
import { JsonField } from '@/features/flows/json-field'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { fieldLabel } from '@/lib/schema'
import type { Collection, Field } from '@/lib/types'

import { dateFields, fileFields, geoFields, groupFields, type Layout, LAYOUT_TYPES, type LayoutType, MAX_COLUMNS, shownFields, suggest } from './layout'

export const LAYOUT_ICONS: Record<LayoutType, LucideIcon> = { table: Table2, cards: LayoutGrid, kanban: Columns3, calendar: CalendarDays, map: MapIcon }

const switchClass = 'grid size-8 cursor-pointer place-items-center rounded text-muted-foreground transition-colors hover:text-foreground disabled:cursor-not-allowed disabled:opacity-40'

/**
 * Buttons that switch layout; types the collection has no field for are
 * disabled. Layouts from enabled plugins follow the built-in ones.
 */
export function LayoutSwitcher({ collection, layout, onChange }: { collection: Collection; layout: Layout; onChange: (l: Layout) => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const extensions = extensionsOfKind(useExtensions().data, 'layout')
  const preset = collection.meta?.layout
  return (
    <div role="radiogroup" aria-label={t('layouts.title')} className="inline-flex rounded-md border p-0.5">
      {LAYOUT_TYPES.map((type) => {
        const Icon = LAYOUT_ICONS[type]
        const next = type === layout.type ? layout : (collection.meta?.layout?.type === type ? collection.meta.layout : suggest(collection, type))
        const label = t(`layouts.${type}`)
        return (
          <button
            key={type}
            type="button"
            role="radio"
            aria-checked={layout.type === type}
            aria-label={label}
            title={next ? label : t(`layouts.unavailable_${type}`)}
            disabled={!next}
            onClick={() => next && onChange(next)}
            className={cn(switchClass, layout.type === type && 'bg-primary text-primary-foreground hover:text-primary-foreground')}
          >
            <Icon className="size-4" />
          </button>
        )
      })}
      {extensions.map((e) => {
        const ref = extensionRef(e)
        const on = layout.type === 'extension' && layout.extension === ref
        const label = extensionLabel(e, locale)
        const next: Layout = on ? layout : preset?.type === 'extension' && preset.extension === ref ? preset : { type: 'extension', extension: ref, options: {} }
        return (
          <button
            key={ref}
            type="button"
            role="radio"
            aria-checked={on}
            aria-label={label}
            title={`${label} · ${t('extensions.from_plugin', { plugin: e.plugin })}`}
            onClick={() => onChange(next)}
            className={cn(switchClass, on && 'bg-primary text-primary-foreground hover:text-primary-foreground')}
          >
            <Puzzle className="size-4" />
          </button>
        )
      })}
    </div>
  )
}

function FieldSelect({ label, value, options, locale, onChange, optional = true }: {
  label: string; value?: string; options: Field[]; locale: string; onChange: (v: string | undefined) => void; optional?: boolean
}) {
  const { t } = useTranslation()
  return (
    <FormRow label={label}>
      <Select value={value ?? ''} onChange={(e) => onChange(e.target.value || undefined)}>
        {optional && <option value="">{t('layouts.automatic')}</option>}
        {options.map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>)}
      </Select>
    </FormRow>
  )
}

export function LayoutOptions({ open, onClose, collection: c, layout, custom, onChange, onReset, locale }: {
  open: boolean; onClose: () => void; collection: Collection; layout: Layout; custom: boolean
  onChange: (l: Layout) => void; onReset: () => void; locale: string
}) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const platform = useIsPlatformAdmin()
  const { data: extensions } = useExtensions()
  const shown = shownFields(c)
  const ext = layout.type === 'extension' ? findExtension(extensions, layout.extension, 'layout') : undefined
  const save = useMutation({
    mutationFn: () => api.patch(`/admin/collections/${c.name}`, { meta: { ...c.meta, layout } }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['collections'] })
      onReset()
    },
  })
  const isDefault = JSON.stringify(c.meta?.layout ?? { type: 'table' }) === JSON.stringify(layout)

  return (
    <Sheet
      open={open}
      onClose={onClose}
      title={t('layouts.options')}
      description={layout.type === 'extension' ? (ext ? extensionLabel(ext, locale) : layout.extension) : t(`layouts.${layout.type}`)}
      footer={
        <div className="flex w-full flex-wrap gap-2">
          {custom && <Button variant="outline" onClick={onReset}>{t('layouts.use_default')}</Button>}
          {platform && (
            <Button className="ms-auto" disabled={isDefault || save.isPending} onClick={() => save.mutate()}>{t('layouts.save_default')}</Button>
          )}
        </div>
      }
    >
      <div className="space-y-4">
        {save.error && <ErrorNote>{save.error instanceof ApiError ? save.error.message : String(save.error)}</ErrorNote>}
        <p className="text-xs text-muted-foreground">{platform ? t('layouts.hint_platform') : t('layouts.hint')}</p>

        {layout.type === 'table' && (
          <FormRow label={t('layouts.columns')} hint={t('layouts.columns_hint', { max: MAX_COLUMNS })}>
            <div className="max-h-80 space-y-1 overflow-y-auto rounded-md border p-2">
              {shown.filter((f) => f.name !== 'id').map((f) => {
                const cols = layout.columns ?? []
                const on = cols.includes(f.name)
                return (
                  <label key={f.name} className="flex cursor-pointer items-center gap-2 rounded px-1 py-1 text-sm hover:bg-muted/50">
                    <input
                      type="checkbox"
                      checked={on}
                      disabled={!on && cols.length >= MAX_COLUMNS}
                      onChange={() => onChange({ type: 'table', columns: on ? cols.filter((x) => x !== f.name) : [...cols, f.name] })}
                    />
                    {fieldLabel(f, locale)}
                  </label>
                )
              })}
            </div>
          </FormRow>
        )}
        {layout.type === 'cards' && (
          <>
            <FieldSelect label={t('layouts.card_title')} value={layout.title} options={shown} locale={locale} onChange={(v) => onChange({ ...layout, title: v })} />
            <FieldSelect label={t('layouts.card_subtitle')} value={layout.subtitle} options={shown} locale={locale} onChange={(v) => onChange({ ...layout, subtitle: v })} />
            <FormRow label={t('layouts.card_image')}>
              <Select value={layout.image ?? ''} onChange={(e) => onChange({ ...layout, image: e.target.value || undefined })}>
                <option value="">{t('layouts.no_image')}</option>
                {fileFields(c).map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>)}
              </Select>
            </FormRow>
          </>
        )}
        {layout.type === 'kanban' && (
          <>
            <FieldSelect label={t('layouts.group_by')} value={layout.group} options={groupFields(c)} locale={locale} optional={false} onChange={(v) => v && onChange({ ...layout, group: v })} />
            <FieldSelect label={t('layouts.card_title')} value={layout.title} options={shown} locale={locale} onChange={(v) => onChange({ ...layout, title: v })} />
          </>
        )}
        {layout.type === 'calendar' && (
          <>
            <FieldSelect label={t('layouts.start')} value={layout.start} options={dateFields(c)} locale={locale} optional={false}
              onChange={(v) => v && onChange({ ...layout, start: v, end: layout.end === v ? undefined : layout.end })} />
            <FormRow label={t('layouts.end')}>
              <Select value={layout.end ?? ''} onChange={(e) => onChange({ ...layout, end: e.target.value || undefined })}>
                <option value="">{t('layouts.no_end')}</option>
                {dateFields(c).filter((f) => f.name !== layout.start).map((f) => <option key={f.name} value={f.name}>{fieldLabel(f, locale)}</option>)}
              </Select>
            </FormRow>
            <FieldSelect label={t('layouts.card_title')} value={layout.title} options={shown} locale={locale} onChange={(v) => onChange({ ...layout, title: v })} />
          </>
        )}
        {layout.type === 'extension' && (
          <>
            {ext && <p className="text-xs text-muted-foreground">{t('extensions.from_plugin', { plugin: ext.plugin })}</p>}
            <FormRow label={t('extensions.options')} hint={t('extensions.options_hint')}>
              <JsonField rows={8} value={layout.options ?? {}} onChange={(v) => {
                if (v && typeof v === 'object' && !Array.isArray(v)) onChange({ ...layout, options: v as Record<string, unknown> })
              }} />
            </FormRow>
          </>
        )}
        {layout.type === 'map' && (
          <>
            <FieldSelect label={t('layouts.location')} value={layout.field} options={geoFields(c)} locale={locale} optional={false} onChange={(v) => v && onChange({ ...layout, field: v })} />
            <FieldSelect label={t('layouts.card_title')} value={layout.title} options={shown} locale={locale} onChange={(v) => onChange({ ...layout, title: v })} />
          </>
        )}
      </div>
    </Sheet>
  )
}

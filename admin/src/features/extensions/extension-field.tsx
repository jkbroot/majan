// A field whose interface is an extension (`meta.interface = "ext:plugin.name"`).
import { Puzzle } from 'lucide-react'
import { createContext, type ReactNode, useContext } from 'react'
import { useTranslation } from 'react-i18next'

import { Skeleton } from '@/components/ui/misc'
import { optionsOf } from '@/lib/interfaces'
import type { Field } from '@/lib/types'

import { ExtensionFrame } from './extension-frame'
import { extensionRef, findExtension, interfaceRef, useExtensions } from './use-extensions'

/** The item a form edits, for the frame's context. */
export const ItemContext = createContext<{ collection: string; item: string | number | null } | null>(null)

/**
 * The extension's frame, or the type's default editor (`fallback`) with a
 * note when the extension is missing, disabled or no longer fits the type.
 */
export function ExtensionField({ field, value, onChange, readonly, fallback }: {
  field: Field
  value: unknown
  onChange: (v: unknown) => void
  readonly: boolean
  fallback: ReactNode
}) {
  const { t } = useTranslation()
  const item = useContext(ItemContext)
  const extensions = useExtensions()
  const ref = interfaceRef(field) ?? ''
  if (extensions.isLoading) return <Skeleton className="h-24" />
  const ext = findExtension(extensions.data, ref, 'interface')
  if (!ext || !ext.types?.includes(field.type)) {
    return (
      <div className="space-y-1.5">
        {fallback}
        <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <Puzzle className="size-3.5 shrink-0" />
          <span>{t('extensions.missing_interface')} <bdi dir="ltr" className="font-mono">{ref}</bdi></span>
        </p>
      </div>
    )
  }
  return (
    <ExtensionFrame
      // A changed read-only state starts the frame again (the context has it).
      key={`${ext.kind}:${extensionRef(ext)}@${ext.version}:${readonly}`}
      extension={ext}
      context={{
        collection: item?.collection ?? null,
        field: { name: field.name, type: field.type, options: optionsOf(field) },
        item: item?.item ?? null,
      }}
      value={value}
      onValue={onChange}
      readonly={readonly}
      initialHeight={96}
    />
  )
}

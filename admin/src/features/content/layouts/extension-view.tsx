// A collection layout from a plugin, in a sandboxed frame. It reads the items
// itself through the bridge (`request`), within the plugin's access.
import { Puzzle } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Skeleton } from '@/components/ui/misc'
import { ExtensionFrame } from '@/features/extensions/extension-frame'
import { extensionRef, findExtension, useExtensions } from '@/features/extensions/use-extensions'

import { TableView, type ViewProps } from './paged-views'

/** The value after it has stayed the same for `ms` (typing in the search box). */
function useSettled<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value)
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), ms)
    return () => clearTimeout(timer)
  }, [value, ms])
  return settled
}

export function ExtensionView({ extension: ref, options, ...props }: ViewProps & { extension: string; options?: Record<string, unknown> }) {
  const { t } = useTranslation()
  const extensions = useExtensions()
  const query = JSON.stringify({ filter: props.filter ?? null, search: props.search, sort: props.sort })
  const settled = useSettled(query, 400)
  const ext = findExtension(extensions.data, ref, 'layout')
  if (extensions.isLoading) return <div className="p-4"><Skeleton className="h-64" /></div>
  if (!ext) {
    return (
      <>
        <p role="status" className="flex items-center gap-1.5 border-b bg-muted/50 px-4 py-2 text-xs text-muted-foreground">
          <Puzzle className="size-3.5 shrink-0" />
          <span>{t('extensions.missing_layout')} <bdi dir="ltr" className="font-mono">{ref}</bdi></span>
        </p>
        <TableView {...props} />
      </>
    )
  }
  return (
    <div className="p-3">
      <ExtensionFrame
        // The context carries the query: a new filter, search or sort starts the frame again.
        key={`${ext.kind}:${extensionRef(ext)}@${ext.version}:${settled}:${JSON.stringify(options ?? {})}`}
        extension={ext}
        context={{ collection: props.collection.name, options: options ?? {}, query: JSON.parse(settled) as unknown }}
        initialHeight={480}
      />
    </div>
  )
}

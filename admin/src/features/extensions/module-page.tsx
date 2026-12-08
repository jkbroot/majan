// A module from a plugin at `/x/:plugin/:name/*`, in a full-height frame. It
// needs no super admin rights: the server's policies limit what its requests read.
import { Puzzle } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { useLocation, useParams } from 'react-router'

import { EmptyState, Skeleton } from '@/components/ui/misc'
import { iconFor } from '@/features/content/interfaces/icons'

import { ExtensionFrame } from './extension-frame'
import { type Extension, extensionRef, findExtension, useExtensions } from './use-extensions'

/** A module's rail icon: a lucide name from the curated set, else a puzzle. */
export const moduleIcon = (e: Pick<Extension, 'icon'>) => iconFor(e.icon) ?? Puzzle

/** Where a module lives in the panel. */
export const modulePath = (e: Pick<Extension, 'plugin' | 'name'>) => `/x/${encodeURIComponent(e.plugin)}/${encodeURIComponent(e.name)}`

/** The module a panel path belongs to, if any. */
export function moduleAt(all: Extension[] | undefined, pathname: string): Extension | undefined {
  if (!pathname.startsWith('/x/')) return undefined
  const [plugin = '', name = ''] = pathname.slice(3).split('/')
  return findExtension(all, `${decodeURIComponent(plugin)}.${decodeURIComponent(name)}`, 'module')
}

export function ExtensionModulePage() {
  const { t } = useTranslation()
  const { plugin = '', name = '' } = useParams()
  const { pathname } = useLocation()
  const extensions = useExtensions()
  const ext = findExtension(extensions.data, `${plugin}.${name}`, 'module')
  if (extensions.isLoading) return <div className="p-6"><Skeleton className="h-96" /></div>
  if (!ext) {
    return (
      <div className="p-6">
        <EmptyState icon={Puzzle} title={t('extensions.missing_module')} hint={<bdi dir="ltr" className="font-mono text-xs">{`${plugin}.${name}`}</bdi>} />
      </div>
    )
  }
  const base = modulePath(ext)
  const path = pathname.startsWith(base) ? pathname.slice(base.length) : ''
  return (
    <div className="h-full p-2">
      {/* The context carries the path, so a new path starts the frame again. */}
      <ExtensionFrame key={`${ext.kind}:${extensionRef(ext)}@${ext.version}:${path}`} extension={ext} context={{ path }} fill />
    </div>
  )
}

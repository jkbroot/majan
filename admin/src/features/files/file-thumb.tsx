import { FileText } from 'lucide-react'

import { cn } from '@/lib/cn'
import type { FileItem } from '@/lib/types'

import { assetUrl, isImage } from './use-files'

/** Square crop for grids; `contain` keeps the whole picture (detail views). */
export function FileThumb({ file, className, size = 320, fit = 'cover' }: { file: FileItem; className?: string; size?: number; fit?: 'cover' | 'contain' }) {
  if (isImage(file)) {
    // Request twice the CSS size for sharp thumbnails on high-density screens.
    const src = assetUrl(file, fit === 'cover' ? { width: size, height: size, fit } : { width: size })
    return <img src={src} alt={file.original_name} loading="lazy" decoding="async" className={cn('size-full object-cover', className)} />
  }
  const ext = file.original_name.split('.').pop()?.slice(0, 4).toUpperCase()
  return (
    <div className={cn('grid size-full place-items-center bg-muted text-muted-foreground', className)}>
      <div className="flex flex-col items-center gap-1">
        <FileText className="size-7" />
        {ext && <span className="text-[10px] font-semibold">{ext}</span>}
      </div>
    </div>
  )
}

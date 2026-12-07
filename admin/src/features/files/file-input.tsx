import { FolderOpen, Upload, X } from 'lucide-react'
import { useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { ApiError } from '@/lib/api'
import { formatBytes } from '@/lib/schema'

import { FileThumb } from './file-thumb'
import { FileBrowser } from './library-page'
import { useFile, useUpload } from './use-files'

type Ref = { id: number } | null

/** Editor for file / image fields: upload, choose from the library, or clear. */
export function FileInput({ value, onChange, image, disabled }: { value: Ref; onChange: (v: Ref) => void; image: boolean; disabled?: boolean }) {
  const { t, i18n } = useTranslation()
  const id = value && typeof value === 'object' ? value.id : (value as number | null)
  const { data: file, isLoading } = useFile(id)
  const [browsing, setBrowsing] = useState(false)
  const input = useRef<HTMLInputElement>(null)
  const upload = useUpload()

  return (
    <div className="rounded-md border border-input bg-card p-2 shadow-xs">
      {id && isLoading ? (
        <Skeleton className="h-20" />
      ) : file ? (
        <div className="flex items-center gap-3">
          <a href={file.url} target="_blank" rel="noreferrer" className={image ? 'block size-20 overflow-hidden rounded-md border' : 'block size-12 overflow-hidden rounded-md border'}>
            <FileThumb file={file} size={160} />
          </a>
          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium">{file.original_name}</p>
            <p className="text-xs text-muted-foreground"><span dir="ltr">{formatBytes(file.size, i18n.resolvedLanguage)}</span> · <span dir="ltr">{file.content_type}</span></p>
          </div>
          {!disabled && <Button variant="ghost" size="icon" aria-label={t('content.clear')} onClick={() => onChange(null)}><X /></Button>}
        </div>
      ) : (
        <p className="px-1 py-2 text-sm text-muted-foreground">{t('content.none')}</p>
      )}
      {!disabled && (
        <div className="mt-2 flex gap-2 border-t pt-2">
          <input
            ref={input}
            type="file"
            hidden
            accept={image ? 'image/*' : undefined}
            onChange={(e) => {
              const f = e.target.files?.[0]
              if (f) upload.mutate({ files: [f] }, { onSuccess: (out) => onChange({ id: out[0].id }) })
              e.target.value = ''
            }}
          />
          <Button variant="outline" size="sm" disabled={upload.isPending} onClick={() => input.current?.click()}>
            <Upload />{upload.isPending ? (upload.progress != null ? t('files.uploading_progress', { n: upload.progress }) : t('files.uploading')) : t('files.upload')}
          </Button>
          <Button variant="outline" size="sm" onClick={() => setBrowsing(true)}><FolderOpen />{t('files.choose')}</Button>
        </div>
      )}
      {upload.error && <div className="mt-2"><ErrorNote>{upload.error instanceof ApiError ? upload.error.message : String(upload.error)}</ErrorNote></div>}
      <Dialog wide open={browsing} onClose={() => setBrowsing(false)} title={t('files.choose')}>
        {browsing && (
          <FileBrowser
            kind={image ? 'image' : undefined}
            onPick={(f) => {
              onChange({ id: f.id })
              setBrowsing(false)
            }}
          />
        )}
      </Dialog>
    </div>
  )
}

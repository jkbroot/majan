import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Crosshair } from 'lucide-react'
import { type MouseEvent, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import type { FileItem } from '@/lib/types'

import { assetUrl } from './use-files'

type Point = { x: number; y: number }

const round = (v: number) => Math.round(Math.min(1, Math.max(0, v)) * 1000) / 1000

/**
 * Click the image to choose what `fit=cover` crops keep in view. The crops
 * below are rendered by the server, so they show exactly what apps get.
 */
export function FocalPicker({ file: initial }: { file: FileItem }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  // The sheet holds the file as it was when opened; follow saves here.
  const [file, setFile] = useState(initial)
  const saved: Point | null = file.focal_x != null && file.focal_y != null ? { x: file.focal_x, y: file.focal_y } : null
  const [point, setPoint] = useState<Point | null>(saved)
  const dirty = point?.x !== saved?.x || point?.y !== saved?.y
  const save = useMutation({
    mutationFn: (focal: Point | null) => api.patch<{ data: FileItem }>(`/admin/files/${file.id}`, { focal }),
    onSuccess: (r) => {
      setFile(r.data)
      setPoint(r.data.focal_x != null && r.data.focal_y != null ? { x: r.data.focal_x, y: r.data.focal_y } : null)
      return qc.invalidateQueries({ queryKey: ['files'] })
    },
  })

  const pick = (e: MouseEvent<HTMLButtonElement>) => {
    const r = e.currentTarget.getBoundingClientRect()
    setPoint({ x: round((e.clientX - r.left) / r.width), y: round((e.clientY - r.top) / r.height) })
  }

  return (
    <div className="space-y-3">
      <div className="grid place-items-center overflow-hidden rounded-lg border bg-muted/40 p-2">
        <button type="button" onClick={pick} aria-label={t('files.focal_pick')} className="relative block cursor-crosshair focus-visible:outline-2 focus-visible:outline-ring">
          <img src={assetUrl(file, { width: 1200 })} alt={file.original_name} className="block max-h-80 w-auto" draggable={false} />
          {point && (
            <span
              className="pointer-events-none absolute size-6 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-[0_0_0_2px_rgb(0_0_0/0.45)]"
              style={{ left: `${point.x * 100}%`, top: `${point.y * 100}%` }}
            />
          )}
        </button>
      </div>
      <p className="flex items-center gap-1.5 text-xs text-muted-foreground"><Crosshair className="size-3.5" />{t('files.focal_hint')}</p>
      {saved && !dirty && (
        <div className="flex items-end gap-3">
          <img src={assetUrl(file, { width: 96, height: 96, fit: 'cover' })} alt="" className="size-16 rounded-md border object-cover" />
          <img src={assetUrl(file, { width: 192, height: 96, fit: 'cover' })} alt="" className="h-16 w-32 rounded-md border object-cover" />
          <img src={assetUrl(file, { width: 72, height: 128, fit: 'cover' })} alt="" className="h-16 w-9 rounded-md border object-cover" />
        </div>
      )}
      {save.error && <ErrorNote>{save.error instanceof ApiError ? save.error.message : String(save.error)}</ErrorNote>}
      <div className="flex gap-2">
        <Button variant="outline" disabled={!dirty || !point || save.isPending} onClick={() => save.mutate(point)}>{t('files.focal_save')}</Button>
        {saved && <Button variant="ghost" disabled={save.isPending} onClick={() => { setPoint(null); save.mutate(null) }}>{t('files.focal_clear')}</Button>}
      </div>
    </div>
  )
}

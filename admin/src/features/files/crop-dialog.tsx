import { useMutation, useQueryClient } from '@tanstack/react-query'
import { RotateCcw, RotateCw } from 'lucide-react'
import { type PointerEvent, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import type { FileItem } from '@/lib/types'

/** Types the browser can re-encode without losing anything else (GIF frames, SVG code). */
export const CROPPABLE = ['image/png', 'image/jpeg', 'image/webp']

type Rect = { x: number; y: number; w: number; h: number }
const RATIOS = [null, 1, 16 / 9, 4 / 3] as const

/** Same-origin path of a file URL, so the canvas can read its pixels. */
const localPath = (url: string) => {
  const u = new URL(url, window.location.origin)
  return u.pathname + u.search
}

/** Draws `img` turned by `quarter` × 90° clockwise. */
function rotated(img: HTMLImageElement, quarter: number): HTMLCanvasElement {
  const c = document.createElement('canvas')
  const turn = ((quarter % 4) + 4) % 4
  c.width = turn % 2 ? img.naturalHeight : img.naturalWidth
  c.height = turn % 2 ? img.naturalWidth : img.naturalHeight
  const g = c.getContext('2d')!
  g.translate(c.width / 2, c.height / 2)
  g.rotate((turn * Math.PI) / 2)
  g.drawImage(img, -img.naturalWidth / 2, -img.naturalHeight / 2)
  return c
}

/**
 * Crop and rotate in the browser, then replace the file's content: the file
 * keeps its id, so every item that uses it shows the new picture.
 */
export function CropDialog({ file, open, onClose, onDone }: { file: FileItem; open: boolean; onClose: () => void; onDone: (f: FileItem) => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [img, setImg] = useState<HTMLImageElement | null>(null)
  const [quarter, setQuarter] = useState(0)
  const [ratio, setRatio] = useState<number | null>(null)
  const [rect, setRect] = useState<Rect | null>(null)
  const [source, setSource] = useState<HTMLCanvasElement | null>(null)
  const view = useRef<HTMLCanvasElement>(null)
  const drag = useRef<{ x: number; y: number } | null>(null)

  useEffect(() => {
    if (!open) return
    const i = new Image()
    i.onload = () => setImg(i)
    i.src = localPath(file.url)
    return () => { i.onload = null }
  }, [open, file.url])

  useEffect(() => {
    if (!img) return
    const c = rotated(img, quarter)
    setSource(c)
    setRect(null)
    const v = view.current
    if (!v) return
    v.width = c.width
    v.height = c.height
    v.getContext('2d')!.drawImage(c, 0, 0)
  }, [img, quarter])

  // Pointer position in source pixels.
  const at = (e: PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect()
    const sx = e.currentTarget.width / r.width
    const sy = e.currentTarget.height / r.height
    return { x: Math.min(Math.max(0, (e.clientX - r.left) * sx), e.currentTarget.width), y: Math.min(Math.max(0, (e.clientY - r.top) * sy), e.currentTarget.height) }
  }
  const move = (e: PointerEvent<HTMLCanvasElement>) => {
    if (!drag.current || !source) return
    const p = at(e)
    let w = p.x - drag.current.x
    let h = p.y - drag.current.y
    if (ratio) h = Math.sign(h || 1) * Math.abs(w) / ratio
    const x = Math.max(0, Math.min(drag.current.x, drag.current.x + w))
    const y = Math.max(0, Math.min(drag.current.y, drag.current.y + h))
    setRect({ x, y, w: Math.min(Math.abs(w), source.width - x), h: Math.min(Math.abs(h), source.height - y) })
  }

  const save = useMutation({
    mutationFn: async () => {
      if (!source) throw new Error('image not loaded')
      const r = rect && rect.w >= 2 && rect.h >= 2 ? rect : { x: 0, y: 0, w: source.width, h: source.height }
      const out = document.createElement('canvas')
      out.width = Math.round(r.w)
      out.height = Math.round(r.h)
      out.getContext('2d')!.drawImage(source, Math.round(r.x), Math.round(r.y), out.width, out.height, 0, 0, out.width, out.height)
      const blob = await new Promise<Blob | null>((ok) => out.toBlob(ok, file.content_type, 0.92))
      if (!blob) throw new Error('could not encode the image')
      const form = new FormData()
      form.append('file', new File([blob], file.original_name, { type: file.content_type }))
      return (await api.upload<{ data: FileItem }>(`/admin/files/${file.id}/replace`, form)).data
    },
    onSuccess: async (f) => {
      await qc.invalidateQueries({ queryKey: ['files'] })
      onDone(f)
      onClose()
    },
  })

  const pct = (v: number, of: number) => `${(v / of) * 100}%`
  return (
    <Dialog
      wide
      open={open}
      onClose={onClose}
      title={t('files.crop_title')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('common.cancel')}</Button>
          <Button disabled={!source || save.isPending} onClick={() => save.mutate()}>{t('files.crop_save')}</Button>
        </>
      }
    >
      <div className="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <Button variant="outline" size="icon" aria-label={t('files.rotate_left')} onClick={() => setQuarter((q) => q - 1)}><RotateCcw /></Button>
          <Button variant="outline" size="icon" aria-label={t('files.rotate_right')} onClick={() => setQuarter((q) => q + 1)}><RotateCw /></Button>
          <div className="ms-auto flex gap-1" role="group" aria-label={t('files.crop_ratio')}>
            {RATIOS.map((r) => (
              <Button key={String(r)} size="sm" variant={ratio === r ? 'primary' : 'outline'} onClick={() => { setRatio(r); setRect(null) }}>
                {r === null ? t('files.crop_free') : r === 1 ? '1:1' : r > 1.5 ? '16:9' : '4:3'}
              </Button>
            ))}
          </div>
        </div>
        <div className="grid place-items-center rounded-lg border bg-muted/40 p-2">
          <div className="relative inline-block overflow-hidden">
            <canvas
              ref={view}
              className="block max-h-[55vh] max-w-full cursor-crosshair touch-none"
              onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); drag.current = at(e); setRect(null) }}
              onPointerMove={move}
              onPointerUp={() => { drag.current = null }}
            />
            {rect && source && (
              <span
                className={cn('pointer-events-none absolute border-2 border-white shadow-[0_0_0_9999px_rgb(0_0_0/0.45)]')}
                style={{ left: pct(rect.x, source.width), top: pct(rect.y, source.height), width: pct(rect.w, source.width), height: pct(rect.h, source.height) }}
              />
            )}
          </div>
        </div>
        <p className="text-xs text-muted-foreground">
          {rect && source ? t('files.crop_size', { w: Math.round(rect.w), h: Math.round(rect.h) }) : t('files.crop_hint')}
        </p>
        {save.error && <ErrorNote>{save.error instanceof ApiError ? save.error.message : String(save.error)}</ErrorNote>}
      </div>
    </Dialog>
  )
}

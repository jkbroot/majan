// A slippy map (Web Mercator tiles) with each item at its geo point. The
// items shown are those inside the visible box, read with `_within_box`.
import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { Crosshair, MapPin, Minus, Plus, X } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { displayRow, fieldLabel } from '@/lib/schema'
import { useServerInfo } from '@/lib/server-info'
import type { ListResponse, Row } from '@/lib/types'

import { withFilter } from '../bookmarks/bookmarks'
import { DisplayValue } from '../interfaces/displays'
import { fieldOf, shownFields } from './layout'
import { fieldsParam, type ViewProps } from './paged-views'

/** At most this many items are placed on the map at once. */
const CAP = 500
const TILE = 256
const MIN_ZOOM = 1
const MAX_ZOOM = 18
const MAX_LAT = 85.05112878
const OSM = 'https://tile.openstreetmap.org/{z}/{x}/{y}.png'

interface View { lat: number; lng: number; zoom: number }

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v))
const worldSize = (z: number) => TILE * 2 ** z

/** World pixel of a point at a zoom. */
function project(lat: number, lng: number, z: number): [number, number] {
  const s = Math.sin((clamp(lat, -MAX_LAT, MAX_LAT) * Math.PI) / 180)
  const size = worldSize(z)
  return [((lng + 180) / 360) * size, (0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI)) * size]
}

/** The point at a world pixel. */
function unproject(x: number, y: number, z: number): [number, number] {
  const size = worldSize(z)
  const lng = (x / size) * 360 - 180
  const n = Math.PI - (2 * Math.PI * y) / size
  return [(180 / Math.PI) * Math.atan(Math.sinh(n)), lng]
}

/** A longitude brought into -180..180. */
const wrapLng = (lng: number) => ((((lng + 180) % 360) + 360) % 360) - 180

/** The `{lat, lng}` of a stored value, when it is one. */
function pointOf(v: unknown): [number, number] | null {
  if (!v || typeof v !== 'object') return null
  const { lat, lng } = v as { lat?: unknown; lng?: unknown }
  return typeof lat === 'number' && typeof lng === 'number' && Number.isFinite(lat) && Number.isFinite(lng) ? [lat, lng] : null
}

/** The visible box as the server's `_within_box` value. */
function boxOf(v: View, w: number, h: number) {
  const [cx, cy] = project(v.lat, v.lng, v.zoom)
  const size = worldSize(v.zoom)
  const [north] = unproject(cx, clamp(cy - h / 2, 0, size), v.zoom)
  const [south] = unproject(cx, clamp(cy + h / 2, 0, size), v.zoom)
  if (w >= size) return { south, west: -180, north, east: 180 }
  const west = wrapLng(unproject(cx - w / 2, cy, v.zoom)[1])
  const east = wrapLng(unproject(cx + w / 2, cy, v.zoom)[1])
  // Round outwards a little so the cache key does not change on every pixel.
  const r = (n: number, up: boolean) => (up ? Math.ceil(n * 1e4) : Math.floor(n * 1e4)) / 1e4
  return { south: r(south, false), west: r(west, false), north: r(north, true), east: r(east, true) }
}

/** A view that shows every point, or the whole world when there are none. */
function fit(points: [number, number][], w: number, h: number): View {
  if (points.length === 0 || w === 0) return { lat: 20, lng: 0, zoom: 2 }
  const lats = points.map((p) => p[0])
  const lngs = points.map((p) => p[1])
  const [n, s, e, wst] = [Math.max(...lats), Math.min(...lats), Math.max(...lngs), Math.min(...lngs)]
  let zoom = MAX_ZOOM - 3
  for (; zoom > MIN_ZOOM; zoom--) {
    const [x1, y1] = project(n, wst, zoom)
    const [x2, y2] = project(s, e, zoom)
    if (x2 - x1 <= w - 80 && y2 - y1 <= h - 80) break
  }
  const [x1, y1] = project(n, wst, zoom)
  const [x2, y2] = project(s, e, zoom)
  const [lat, lng] = unproject((x1 + x2) / 2, (y1 + y2) / 2, zoom)
  return { lat, lng, zoom }
}

function tileUrl(template: string, z: number, x: number, y: number) {
  return template.replace('{z}', String(z)).replace('{x}', String(x)).replace('{y}', String(y))
}

export function MapView({ collection: c, all, locale, contentLocale, search, sort, filter: viewFilter, field: fieldName, title: titleName }: ViewProps & { field: string; title?: string }) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const tiles = useServerInfo().data?.map_tiles ?? OSM
  const box = useRef<HTMLDivElement>(null)
  const [size, setSize] = useState({ w: 0, h: 0 })
  const [view, setView] = useState<View | null>(null)
  const [selected, setSelected] = useState<number | null>(null)
  const drag = useRef<{ x: number; y: number; cx: number; cy: number; moved: boolean } | null>(null)
  const field = fieldOf(c, fieldName)
  const title = fieldOf(c, titleName)

  useEffect(() => {
    const el = box.current
    if (!el) return
    const ro = new ResizeObserver(([e]) => setSize({ w: Math.round(e.contentRect.width), h: Math.round(e.contentRect.height) }))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  // Until the map is framed, items are read without a box so it can fit them all.
  const live = view && size.w > 0 ? JSON.stringify(boxOf(view, size.w, size.h)) : null
  // Read again only once the map rests, not on every step of a drag.
  const [settled, setSettled] = useState<string | null>(null)
  useEffect(() => {
    if (live === null) { setSettled(null); return }
    const id = setTimeout(() => setSettled(live), 250)
    return () => clearTimeout(id)
  }, [live])
  const bounds = live && settled ? JSON.parse(settled) as ReturnType<typeof boxOf> : null
  const geo = bounds ? { [fieldName]: { _within_box: bounds } } : { [fieldName]: { _nnull: true } }
  const filter = withFilter(geo, viewFilter)
  const fields = fieldsParam(c, [fieldName, title?.name, ...(title ? [] : shownFields(c).filter((f) => !f.relation).map((f) => f.name))])
  const q = useQuery({
    queryKey: ['items', c.name, 'map', search, sort, contentLocale, fields, JSON.stringify(filter)],
    queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${c.name}`, { search, sort, locale: contentLocale, fields, limit: CAP, filter: JSON.stringify(filter) }),
    placeholderData: keepPreviousData,
  })

  const placed = useMemo(() => (q.data?.data ?? []).flatMap((row) => {
    const p = pointOf(row[fieldName])
    return p ? [{ row, lat: p[0], lng: p[1] }] : []
  }), [q.data, fieldName])

  // Frame the items once, when the first unboxed read arrives.
  useEffect(() => {
    if (!view && q.data && !q.isPlaceholderData && size.w > 0) setView(fit(placed.map((p) => [p.lat, p.lng]), size.w, size.h))
  }, [view, q.data, q.isPlaceholderData, placed, size])

  const zoomBy = (d: number, ax = size.w / 2, ay = size.h / 2) => {
    if (!view) return
    const zoom = clamp(view.zoom + d, MIN_ZOOM, MAX_ZOOM)
    if (zoom === view.zoom) return
    // Keep the point under the cursor in place.
    const [cx, cy] = project(view.lat, view.lng, view.zoom)
    const [px, py] = [cx + ax - size.w / 2, cy + ay - size.h / 2]
    const k = 2 ** (zoom - view.zoom)
    const [lat, lng] = unproject(px * k - (ax - size.w / 2), py * k - (ay - size.h / 2), zoom)
    setView({ lat: clamp(lat, -MAX_LAT, MAX_LAT), lng: wrapLng(lng), zoom })
  }

  // Wheel zoom needs a non-passive listener to stop the page from scrolling.
  const zoomRef = useRef(zoomBy)
  zoomRef.current = zoomBy
  useEffect(() => {
    const el = box.current
    if (!el) return
    let last = 0
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const now = Date.now()
      if (now - last < 120) return
      last = now
      const r = el.getBoundingClientRect()
      zoomRef.current(e.deltaY < 0 ? 1 : -1, e.clientX - r.left, e.clientY - r.top)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [])

  const pan = (dx: number, dy: number) => {
    if (!view) return
    const [cx, cy] = project(view.lat, view.lng, view.zoom)
    const size = worldSize(view.zoom)
    const [lat, lng] = unproject(cx + dx, clamp(cy + dy, 0, size), view.zoom)
    setView({ ...view, lat, lng: wrapLng(lng) })
  }

  const onKey = (e: React.KeyboardEvent) => {
    const step = 80
    const keys: Record<string, () => void> = {
      ArrowLeft: () => pan(-step, 0), ArrowRight: () => pan(step, 0), ArrowUp: () => pan(0, -step), ArrowDown: () => pan(0, step),
      '+': () => zoomBy(1), '=': () => zoomBy(1), '-': () => zoomBy(-1),
    }
    const run = keys[e.key]
    if (run) { e.preventDefault(); run() }
  }

  let layer: React.ReactNode = null
  let markers: React.ReactNode = null
  if (view && size.w > 0) {
    const z = view.zoom
    const n = 2 ** z
    const [cx, cy] = project(view.lat, view.lng, z)
    const left = cx - size.w / 2
    const top = cy - size.h / 2
    const imgs: React.ReactNode[] = []
    for (let tx = Math.floor(left / TILE); tx <= Math.floor((left + size.w) / TILE); tx++) {
      for (let ty = Math.max(0, Math.floor(top / TILE)); ty <= Math.min(n - 1, Math.floor((top + size.h) / TILE)); ty++) {
        const wx = ((tx % n) + n) % n
        imgs.push(
          <img key={`${z}/${tx}/${ty}`} src={tileUrl(tiles, z, wx, ty)} alt="" draggable={false} loading="lazy"
            className="absolute size-64 max-w-none select-none" style={{ left: tx * TILE - left, top: ty * TILE - top }} />,
        )
      }
    }
    layer = imgs
    const world = worldSize(z)
    markers = placed.map(({ row, lat, lng }) => {
      const [px, py] = project(lat, lng, z)
      // The copy of the world nearest the centre.
      const x = px - left - Math.round((px - cx) / world) * world
      const y = py - top
      if (x < -20 || x > size.w + 20 || y < -40 || y > size.h + 10) return null
      const on = selected === row.id
      return (
        <button key={row.id} type="button" aria-label={labelText(row)} title={labelText(row)}
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => setSelected(on ? null : row.id)}
          className={cn('absolute -translate-x-1/2 -translate-y-full cursor-pointer drop-shadow focus-visible:outline-2 focus-visible:outline-ring', on ? 'z-20 text-foreground' : 'z-10 text-primary hover:text-foreground')}
          style={{ left: x, top: y }}>
          <MapPin className="size-7 fill-background" strokeWidth={2.25} />
        </button>
      )
    })
  }

  function labelText(row: Row): string {
    const v = title ? row[title.name] : undefined
    if (title && v !== null && v !== undefined && v !== '') return typeof v === 'object' ? displayRow(c, row) : String(v)
    return title ? `#${row.id}` : displayRow(c, row)
  }

  const chosen = placed.find((p) => p.row.id === selected)
  const shown = q.data?.data.length ?? 0
  const total = q.data?.meta.total ?? 0

  return (
    <div className="p-3">
      <div className="mb-3 flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        {field && <span>{t('layouts.by_location', { field: fieldLabel(field, locale) })}</span>}
        <span className="tabular-nums">{t('layouts.on_map', { count: placed.length })}</span>
        {total > shown && <span className="text-warning">{t('layouts.capped', { shown, total })}</span>}
      </div>
      {q.error && <div className="mb-3"><ErrorNote>{q.error instanceof ApiError ? q.error.message : String(q.error)}</ErrorNote></div>}
      {/* Maps read west to east whatever the panel's direction. */}
      <div
        ref={box}
        dir="ltr"
        tabIndex={0}
        role="application"
        aria-label={t('layouts.map_label')}
        onKeyDown={onKey}
        onPointerDown={(e) => {
          if (!view || e.button !== 0) return
          const [cx, cy] = project(view.lat, view.lng, view.zoom)
          drag.current = { x: e.clientX, y: e.clientY, cx, cy, moved: false }
          e.currentTarget.setPointerCapture(e.pointerId)
        }}
        onPointerMove={(e) => {
          const d = drag.current
          if (!d || !view) return
          const dx = e.clientX - d.x
          const dy = e.clientY - d.y
          if (Math.abs(dx) + Math.abs(dy) > 3) d.moved = true
          const size = worldSize(view.zoom)
          const [lat, lng] = unproject(d.cx - dx, clamp(d.cy - dy, 0, size), view.zoom)
          setView({ ...view, lat, lng: wrapLng(lng) })
        }}
        onPointerUp={(e) => {
          const d = drag.current
          drag.current = null
          if (d && !d.moved && e.target === e.currentTarget) setSelected(null)
        }}
        onDoubleClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          zoomBy(1, e.clientX - r.left, e.clientY - r.top)
        }}
        className="relative h-[60vh] min-h-80 touch-none cursor-grab overflow-hidden rounded-lg border bg-muted outline-none select-none focus-visible:ring-2 focus-visible:ring-ring active:cursor-grabbing"
      >
        <div className="pointer-events-none absolute inset-0">{layer}</div>
        {markers}
        <div className="absolute right-2 top-2 z-30 flex flex-col overflow-hidden rounded-md border bg-background shadow-sm">
          <button type="button" aria-label={t('layouts.zoom_in')} title={t('layouts.zoom_in')} onPointerDown={(e) => e.stopPropagation()} onClick={() => zoomBy(1)}
            className="grid size-8 cursor-pointer place-items-center hover:bg-muted"><Plus className="size-4" /></button>
          <button type="button" aria-label={t('layouts.zoom_out')} title={t('layouts.zoom_out')} onPointerDown={(e) => e.stopPropagation()} onClick={() => zoomBy(-1)}
            className="grid size-8 cursor-pointer place-items-center border-t hover:bg-muted"><Minus className="size-4" /></button>
          <button type="button" aria-label={t('layouts.fit')} title={t('layouts.fit')} onPointerDown={(e) => e.stopPropagation()} onClick={() => { setSettled(null); setView(null) }}
            className="grid size-8 cursor-pointer place-items-center border-t hover:bg-muted"><Crosshair className="size-4" /></button>
        </div>
        {chosen && (
          <div className="absolute left-2 top-2 z-30 w-64 rounded-lg border bg-background p-3 text-sm shadow-md" onPointerDown={(e) => e.stopPropagation()}>
            <div dir="auto" className="mb-2 flex items-start gap-2">
              <div className="min-w-0 flex-1 truncate font-medium">
                {title && chosen.row[title.name] !== null && chosen.row[title.name] !== undefined && chosen.row[title.name] !== ''
                  ? <DisplayValue field={title} value={chosen.row[title.name]} locale={locale} all={all} />
                  : labelText(chosen.row)}
              </div>
              <button type="button" aria-label={t('common.close')} onClick={() => setSelected(null)} className="cursor-pointer text-muted-foreground hover:text-foreground"><X className="size-4" /></button>
            </div>
            <p className="text-flow mb-2 font-mono text-xs text-muted-foreground tabular-nums" dir="ltr">{chosen.lat.toFixed(5)}, {chosen.lng.toFixed(5)}</p>
            <Button size="sm" dir="auto" onClick={() => navigate(`/content/${c.name}/${chosen.row.id}`)}>{t('layouts.open_item')}</Button>
          </div>
        )}
        <div className="absolute bottom-0 right-0 z-30 bg-background/80 px-1.5 py-0.5 text-[11px] text-muted-foreground">
          {tiles === OSM
            ? <>© <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer noopener" className="underline" onPointerDown={(e) => e.stopPropagation()}>OpenStreetMap</a></>
            : t('layouts.map_tiles_credit')}
        </div>
      </div>
    </div>
  )
}

import { Search } from 'lucide-react'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useTranslation } from 'react-i18next'

import { cn } from '@/lib/cn'

import { GROUP_TONE } from './flow-canvas'
import { OP_GROUPS, type OpType, OPS } from './types'

const WIDTH = 256
const HEIGHT = 340

/** Floating step chooser opened where a link from an output was dropped on empty canvas. */
export function StepPicker({ at, onPick, onClose }: { at: { x: number; y: number }; onPick: (op: OpType) => void; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const [q, setQ] = useState('')
  const [active, setActive] = useState(0)
  const box = useRef<HTMLDivElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLInputElement>(null)

  const s = q.trim().toLowerCase()
  const groups = useMemo(
    () =>
      OP_GROUPS.map((g) => ({
        g,
        ops: (Object.keys(OPS) as OpType[]).filter((o) => OPS[o].group === g && (!s || o.includes(s) || t(`flows.ops.${o}`).toLowerCase().includes(s))),
      })).filter((x) => x.ops.length),
    [s, t],
  )
  const flat = groups.flatMap((x) => x.ops)

  useEffect(() => setActive(0), [s])
  useLayoutEffect(() => {
    list.current?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [active])
  // The click that ends the drag lands after mount and blurs; focus once it has passed.
  useEffect(() => {
    const id = window.setTimeout(() => input.current?.focus(), 0)
    return () => window.clearTimeout(id)
  }, [])
  useEffect(() => {
    const away = (e: PointerEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) onClose()
    }
    document.addEventListener('pointerdown', away, true)
    return () => document.removeEventListener('pointerdown', away, true)
  }, [onClose])

  // Open below the drop point, or above it near the bottom edge; never off screen.
  const x = i18n.dir() === 'rtl' ? at.x - WIDTH : at.x
  const left = Math.max(8, Math.min(x, window.innerWidth - WIDTH - 8))
  const below = at.y + 8 + HEIGHT <= window.innerHeight - 8
  const place = below ? { top: at.y + 8 } : { bottom: window.innerHeight - at.y + 8 }

  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === 'Escape') {
      e.preventDefault()
      onClose()
    } else if (e.key === 'ArrowDown') {
      e.preventDefault()
      setActive((i) => Math.min(i + 1, flat.length - 1))
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      setActive((i) => Math.max(i - 1, 0))
    } else if (e.key === 'Enter') {
      e.preventDefault()
      if (flat[active]) onPick(flat[active])
    }
  }

  let index = -1
  return createPortal(
    <div
      ref={box}
      dir={i18n.dir()}
      role="dialog"
      aria-label={t('flows.add_step')}
      onKeyDown={onKey}
      style={{ left, ...place, width: WIDTH, maxHeight: Math.min(HEIGHT, window.innerHeight - 16) }}
      className="fixed z-50 flex flex-col overflow-hidden rounded-lg border bg-card text-card-foreground shadow-xl"
    >
      <label className="flex h-10 shrink-0 items-center gap-2 border-b px-3 text-sm">
        <Search className="size-3.5 shrink-0 text-muted-foreground" />
        <input
          ref={input}
          value={q}
          onChange={(e) => setQ(e.target.value)}
          placeholder={t('flows.find_step')}
          role="combobox"
          aria-expanded
          aria-controls="step-picker-list"
          aria-activedescendant={flat[active] ? `step-picker-${flat[active]}` : undefined}
          className="min-w-0 flex-1 bg-transparent outline-none placeholder:text-muted-foreground"
        />
      </label>
      <div ref={list} id="step-picker-list" role="listbox" className="min-h-0 flex-1 overflow-y-auto p-1">
        {!flat.length && <p className="px-3 py-6 text-center text-sm text-muted-foreground">{t('flows.no_step_match')}</p>}
        {groups.map(({ g, ops }) => (
          <div key={g} role="group" aria-label={t(`flows.groups.${g}`)}>
            <div className="flex items-center gap-2 px-2 pb-1 pt-2 text-xs font-medium text-muted-foreground">
              <span className="size-2 rounded-full" style={{ background: GROUP_TONE[g] }} aria-hidden />
              {t(`flows.groups.${g}`)}
            </div>
            {ops.map((o) => {
              index += 1
              const i = index
              const Icon = OPS[o].icon
              return (
                <div
                  key={o}
                  id={`step-picker-${o}`}
                  role="option"
                  aria-selected={i === active}
                  data-index={i}
                  onPointerMove={() => setActive(i)}
                  onClick={() => onPick(o)}
                  title={t(`flows.op_hints.${o}`)}
                  className={cn('flex cursor-pointer items-center gap-2.5 rounded-md px-2 py-1.5 text-sm', i === active && 'bg-accent text-accent-foreground')}
                >
                  <span className="grid size-6 shrink-0 place-items-center rounded-md" style={{ background: `color-mix(in oklch, ${GROUP_TONE[g]} 14%, transparent)`, color: GROUP_TONE[g] }}>
                    <Icon className="size-3.5" />
                  </span>
                  <span className="truncate">{t(`flows.ops.${o}`)}</span>
                </div>
              )
            })}
          </div>
        ))}
      </div>
    </div>,
    document.body,
  )
}

// Keyboard shortcuts. Combos are written `mod+shift+s`: `mod` is ⌘ on Apple
// devices and Ctrl elsewhere. Keys match on `KeyboardEvent.code`, the physical
// key, so they work the same on an Arabic layout (where `key` is a letter
// such as Arabic `sin`).
import { useEffect, useRef } from 'react'

export const isApple = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)

interface Parsed { mod: boolean; shift: boolean; alt: boolean; key: string }

function parse(combo: string): Parsed {
  const parts = combo.toLowerCase().split('+')
  const key = parts.pop() ?? ''
  return { mod: parts.includes('mod'), shift: parts.includes('shift'), alt: parts.includes('alt'), key }
}

const CODES: Record<string, string> = { enter: 'Enter', escape: 'Escape', '/': 'Slash', '.': 'Period', ',': 'Comma' }

const codeOf = (key: string) =>
  CODES[key] ?? (/^[a-z]$/.test(key) ? `Key${key.toUpperCase()}` : /^[0-9]$/.test(key) ? `Digit${key}` : key)

export function matches(e: KeyboardEvent, combo: string): boolean {
  const p = parse(combo)
  const mod = isApple ? e.metaKey : e.ctrlKey
  // The other modifier must be up, so ⌃S on a Mac stays the system's.
  const other = isApple ? e.ctrlKey : e.metaKey
  return e.code === codeOf(p.key) && mod === p.mod && !other && e.shiftKey === p.shift && e.altKey === p.alt
}

/** The keys as shown to the reader: `⇧⌘S` on Apple devices, `Ctrl+Shift+S` elsewhere. */
export function comboText(combo: string): string {
  const p = parse(combo)
  // Shift with the slash key is a question mark on the layouts the panel speaks.
  if (p.key === '/' && p.shift && !p.mod && !p.alt) return '?'
  const key = p.key === '/' ? '/' : p.key === 'enter' ? (isApple ? '↵' : 'Enter') : p.key === 'escape' ? 'Esc' : p.key.toUpperCase()
  if (isApple) return `${p.alt ? '⌥' : ''}${p.shift ? '⇧' : ''}${p.mod ? '⌘' : ''}${key}`
  return [p.mod && 'Ctrl', p.alt && 'Alt', p.shift && 'Shift', key].filter(Boolean).join('+')
}

/** The `aria-keyshortcuts` value. */
export function ariaKeys(combo: string): string {
  const p = parse(combo)
  return [p.mod && (isApple ? 'Meta' : 'Control'), p.alt && 'Alt', p.shift && 'Shift', p.key.length === 1 ? p.key.toUpperCase() : codeOf(p.key)].filter(Boolean).join('+')
}

/** Focus is in a place that takes typing. */
export function typing(target: EventTarget | null): boolean {
  const el = target instanceof Element ? target : null
  return !!el?.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"], .cm-editor')
}

/** A modal dialog or sheet is open over the page. */
const modalOpen = () => !!document.querySelector('dialog[open]')

export interface ShortcutOptions {
  /** Off while false (for example when the matching button is disabled or hidden). */
  enabled?: boolean
  /** Also while typing in a field (save, not single letters). */
  inFields?: boolean
  /** Also while a modal is open (the modal's own shortcuts). */
  inModal?: boolean
  /** Keep the browser's own action off even when skipped (its save dialog for mod+s). */
  claim?: boolean
}

/** Runs `handler` on `combo`, like the button it stands for. */
export function useShortcut(combo: string, handler: (e: KeyboardEvent) => void, { enabled = true, inFields = false, inModal = false, claim = false }: ShortcutOptions = {}) {
  const ref = useRef(handler)
  ref.current = handler
  useEffect(() => {
    if (!enabled) return
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || !matches(e, combo)) return
      const skip = (!inFields && typing(e.target)) || (!inModal && modalOpen())
      if (skip) {
        if (claim) e.preventDefault()
        return
      }
      e.preventDefault()
      if (!e.repeat) ref.current(e)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [combo, enabled, inFields, inModal, claim])
}

/** Every shortcut of the panel, for the help sheet. */
export const SHORTCUTS: { combo: string; label: string; scope: 'global' | 'item' | 'list' | 'flow' | 'dashboard' }[] = [
  { combo: 'mod+k', label: 'shortcuts.palette', scope: 'global' },
  { combo: 'mod+b', label: 'shortcuts.sidebar', scope: 'global' },
  { combo: 'shift+/', label: 'shortcuts.help', scope: 'global' },
  { combo: 'n', label: 'shortcuts.new_item', scope: 'list' },
  { combo: 'mod+s', label: 'shortcuts.save', scope: 'item' },
  { combo: 'mod+shift+s', label: 'shortcuts.save_new', scope: 'item' },
  { combo: 'mod+s', label: 'shortcuts.save', scope: 'flow' },
  { combo: 'mod+z', label: 'shortcuts.undo', scope: 'flow' },
  { combo: 'mod+shift+z', label: 'shortcuts.redo', scope: 'flow' },
  { combo: 'mod+s', label: 'shortcuts.save', scope: 'dashboard' },
]

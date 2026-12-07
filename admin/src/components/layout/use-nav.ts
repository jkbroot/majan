import { useCallback, useEffect, useState } from 'react'

const KEY = 'majan.nav.open'

/** Whether the contextual sidebar is open; remembered, toggled with Ctrl/Cmd+B. */
export function useNavOpen() {
  const [open, setOpen] = useState(() => localStorage.getItem(KEY) !== '0' && window.innerWidth >= 1024)
  const toggle = useCallback(() => {
    setOpen((o) => {
      localStorage.setItem(KEY, o ? '0' : '1')
      return !o
    })
  }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'b') {
        e.preventDefault()
        toggle()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [toggle])
  return { open, toggle, setOpen }
}

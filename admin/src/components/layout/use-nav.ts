import { useCallback, useState } from 'react'

import { useShortcut } from '@/lib/shortcuts'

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
  useShortcut('mod+b', toggle)
  return { open, toggle, setOpen }
}

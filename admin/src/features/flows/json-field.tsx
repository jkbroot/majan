import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Textarea } from '@/components/ui/input'
import { cn } from '@/lib/cn'

/** A JSON value editor: keeps the text while invalid, emits only valid values. */
export function JsonField({ value, onChange, rows = 5 }: { value: unknown; onChange: (v: unknown) => void; rows?: number }) {
  const { t } = useTranslation()
  const [text, setText] = useState(() => JSON.stringify(value ?? null, null, 2))
  const [bad, setBad] = useState(false)
  useEffect(() => {
    // Sync when another node is selected.
    setText(JSON.stringify(value ?? null, null, 2))
    setBad(false)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [JSON.stringify(value)])
  return (
    <>
      <Textarea
        dir="ltr"
        rows={rows}
        spellCheck={false}
        className={cn('font-mono text-[12.5px]', bad && 'border-danger')}
        value={text}
        onChange={(e) => {
          setText(e.target.value)
          try {
            onChange(JSON.parse(e.target.value))
            setBad(false)
          } catch {
            setBad(true)
          }
        }}
      />
      {bad && <p className="text-xs text-danger">{t('content.invalid_json')}</p>}
    </>
  )
}

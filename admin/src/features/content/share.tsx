// Public share links for one item (`services/shares.rs`). A link reads as
// the admin who made it, limited to the chosen fields; the token is shown
// once, in the link's fragment so it never reaches server logs.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, Link2, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Checkbox, FormRow, Input, Select } from '@/components/ui/input'
import { Badge, ErrorNote } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { api, ApiError } from '@/lib/api'
import { fieldLabel } from '@/lib/schema'
import type { Collection } from '@/lib/types'

interface Share {
  id: number
  name: string
  fields: string[] | null
  creator: string | null
  expires_at: string | null
  max_uses: number | null
  uses: number
  revoked_at: string | null
  created_at: string
  active: boolean
}

const EXPIRY = [24, 24 * 7, 24 * 30, 0] as const

/** The address a token opens; the token travels in the fragment. */
export const shareUrl = (token: string) => `${window.location.origin}/share#${token}`

export function ShareSheet({ collection, id, open, onClose, docked }: { collection: Collection; id: string; open: boolean; onClose: () => void; docked?: boolean }) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const key = ['shares', collection.name, id]
  const list = useQuery({
    queryKey: key,
    queryFn: () => api.get<{ data: Share[] }>(`/admin/items/${collection.name}/${id}/shares`).then((r) => r.data),
    enabled: open,
  })
  const shown = collection.fields.filter((f) => f.name !== 'id' && !f.meta?.hidden)
  const [name, setName] = useState('')
  const [all, setAll] = useState(true)
  const [picked, setPicked] = useState<string[]>([])
  const [hours, setHours] = useState<number>(24 * 7)
  const [maxUses, setMaxUses] = useState('')
  const [made, setMade] = useState<string | null>(null)
  const create = useMutation({
    mutationFn: () => api.post<{ id: number; token: string }>(`/admin/items/${collection.name}/${id}/shares`, {
      name: name.trim() || null,
      fields: all ? null : picked,
      expires_in_hours: hours || null,
      max_uses: maxUses ? Number(maxUses) : null,
    }),
    onSuccess: (r) => {
      setMade(shareUrl(r.token))
      setName('')
      void qc.invalidateQueries({ queryKey: key })
    },
  })
  const revoke = useMutation({
    mutationFn: (share: number) => api.delete(`/admin/shares/${share}`),
    onSuccess: () => void qc.invalidateQueries({ queryKey: key }),
  })
  const date = (s: string) => new Date(s).toLocaleString(i18n.language)
  const close = () => {
    setMade(null)
    onClose()
  }

  return (
    <Sheet open={open} onClose={close} docked={docked} title={t('share.title')} description={t('share.hint')}>
      <div className="space-y-6">
        {made ? (
          <div className="space-y-2 rounded-lg border border-primary/40 bg-primary/5 p-3">
            <p className="text-sm font-medium">{t('share.made')}</p>
            <div className="flex gap-2">
              <Input readOnly dir="ltr" value={made} onFocus={(e) => e.currentTarget.select()} aria-label={t('share.link')} />
              <Button variant="outline" size="icon" aria-label={t('files.copy')} onClick={() => void navigator.clipboard.writeText(made)}><Copy /></Button>
            </div>
            <p className="text-xs text-muted-foreground">{t('share.once')}</p>
            <Button variant="outline" size="sm" onClick={() => setMade(null)}>{t('share.another')}</Button>
          </div>
        ) : (
          <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); create.mutate() }}>
            <FormRow label={t('share.name')}>
              <Input value={name} maxLength={120} onChange={(e) => setName(e.target.value)} placeholder={t('share.name_hint')} />
            </FormRow>
            <fieldset className="space-y-2">
              <legend className="mb-1 text-sm font-medium">{t('share.fields')}</legend>
              <Checkbox label={t('share.all_fields')} checked={all} onChange={(e) => setAll(e.target.checked)} />
              {!all && (
                <div className="grid gap-1 ps-6 sm:grid-cols-2">
                  {shown.map((f) => (
                    <Checkbox key={f.name} label={fieldLabel(f, i18n.language)} checked={picked.includes(f.name)}
                      onChange={(e) => setPicked((p) => (e.target.checked ? [...p, f.name] : p.filter((x) => x !== f.name)))} />
                  ))}
                </div>
              )}
            </fieldset>
            <div className="grid gap-3 sm:grid-cols-2">
              <FormRow label={t('share.expires')}>
                <Select value={hours} onChange={(e) => setHours(Number(e.target.value))}>
                  {EXPIRY.map((h) => <option key={h} value={h}>{t(`share.expiry_${h}`)}</option>)}
                </Select>
              </FormRow>
              <FormRow label={t('share.max_uses')}>
                <Input type="number" min={1} inputMode="numeric" value={maxUses} onChange={(e) => setMaxUses(e.target.value)} placeholder={t('share.unlimited')} />
              </FormRow>
            </div>
            {create.error && <ErrorNote>{(create.error as ApiError).message}</ErrorNote>}
            <Button type="submit" disabled={create.isPending || (!all && !picked.length)}><Link2 />{t('share.create')}</Button>
          </form>
        )}

        <section className="space-y-2">
          <h3 className="text-sm font-medium">{t('share.links')}</h3>
          {list.error && <ErrorNote>{(list.error as ApiError).message}</ErrorNote>}
          {list.data && !list.data.length && <p className="text-sm text-muted-foreground">{t('share.none')}</p>}
          {!!list.data?.length && <ul className="divide-y rounded-lg border">
            {list.data?.map((s) => (
              <li key={s.id} className="flex items-start gap-3 p-3 text-sm">
                <div className="min-w-0 flex-1 space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-medium">{s.name || t('share.untitled')}</span>
                    <Badge tone={s.active ? 'success' : 'neutral'}>{s.active ? t('share.active') : s.revoked_at ? t('share.revoked') : t('share.ended')}</Badge>
                  </div>
                  <p className="text-xs text-muted-foreground">
                    {s.fields
                      ? s.fields.map((n) => { const f = collection.fields.find((x) => x.name === n); return f ? fieldLabel(f, i18n.language) : n }).join(i18n.dir() === 'rtl' ? '\u060C ' : ', ')
                      : t('share.all_fields')}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    {t('share.opened', { count: s.uses })}{s.max_uses ? ` / ${s.max_uses}` : ''}
                    {' · '}{s.expires_at ? t('share.until', { date: date(s.expires_at) }) : t('share.expiry_0')}
                    {s.creator ? ` · ${s.creator}` : ''}
                  </p>
                </div>
                {!s.revoked_at && (
                  <Button variant="ghost" size="icon" aria-label={t('share.revoke')} title={t('share.revoke')}
                    disabled={revoke.isPending} onClick={() => void ask(t('share.revoke_confirm'), { danger: true, action: t('share.revoke') }).then((ok) => ok && revoke.mutate(s.id))}>
                    <Trash2 />
                  </Button>
                )}
              </li>
            ))}
          </ul>}
          {revoke.error && <ErrorNote>{(revoke.error as ApiError).message}</ErrorNote>}
        </section>
      </div>
    </Sheet>
  )
}

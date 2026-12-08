import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, Eye, EyeOff, FolderPlus, Trash2, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { Input, Select } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { collectionLabel, label, useCollections } from '@/lib/schema'
import type { Collection } from '@/lib/types'

export interface Folder {
  key: string
  labels: Record<string, string>
  icon?: string
  collections: string[]
}

export function useContentFolders() {
  return useQuery({
    queryKey: ['content-folders'],
    queryFn: () => api.get<{ data: Folder[] }>('/admin/content/folders').then((r) => r.data),
  })
}

export const folderLabel = (f: Folder, locale: string) => label(f.labels, locale, f.key)

const move = <T,>(list: T[], i: number, by: number) => {
  const j = i + by
  if (j < 0 || j >= list.length) return list
  const next = [...list]
  ;[next[i], next[j]] = [next[j], next[i]]
  return next
}

function newKey(taken: Folder[]) {
  for (let n = taken.length + 1; ; n++) {
    const k = `folder-${n}`
    if (!taken.some((f) => f.key === k)) return k
  }
}

/** Super admins arrange folders, their collections and which collections the sidebar hides. */
export function OrganizeDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const { data: collections = [] } = useCollections()
  const current = useContentFolders()
  const [draft, setDraft] = useState<Folder[] | null>(null)
  const folders = draft ?? current.data ?? []
  const set = (next: Folder[]) => setDraft(next)
  const placed = new Set(folders.flatMap((f) => f.collections))
  const free = collections.filter((c) => !placed.has(c.name) && !c.name.startsWith('majan_'))
  const byName = new Map(collections.map((c) => [c.name, c]))

  const save = useMutation({
    mutationFn: () => api.put('/admin/content/folders', { data: folders }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['content-folders'] })
      setDraft(null)
      onClose()
    },
  })
  const hide = useMutation({
    mutationFn: (c: Collection) => api.patch(`/admin/collections/${c.name}`, { meta: { ...c.meta, hidden: !c.meta?.hidden } }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['collections'] }),
  })

  const failed = save.error ?? hide.error
  const update = (i: number, f: Partial<Folder>) => set(folders.map((x, j) => (j === i ? { ...x, ...f } : x)))
  const setLabel = (i: number, lang: string, v: string) => {
    const labels = { ...folders[i].labels }
    if (v.trim()) labels[lang] = v.trim()
    else delete labels[lang]
    update(i, { labels })
  }

  const row = (c: Collection | undefined, name: string, extra: ReactNode) => (
    <li key={name} className="flex items-center gap-1.5 py-1 text-sm">
      <span className="min-w-0 flex-1 truncate" dir="auto">{c ? collectionLabel(c, locale) : name}</span>
      {c && (
        <button type="button" className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground"
          aria-label={c.meta?.hidden ? t('folders.show') : t('folders.hide')} title={c.meta?.hidden ? t('folders.show') : t('folders.hide')}
          onClick={() => hide.mutate(c)}>
          {c.meta?.hidden ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
        </button>
      )}
      {extra}
    </li>
  )
  const icon = (label: string, onClick: () => void, Icon: typeof ArrowUp, disabled?: boolean) => (
    <button type="button" aria-label={label} title={label} disabled={disabled} onClick={onClick}
      className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-30">
      <Icon className="size-3.5" />
    </button>
  )

  return (
    <Dialog open={open} onClose={() => { setDraft(null); onClose() }} title={t('folders.title')} wide
      footer={
        <>
          <Button variant="outline" onClick={() => { setDraft(null); onClose() }}>{t('common.cancel')}</Button>
          <Button disabled={!draft || save.isPending} onClick={() => save.mutate()}>{t('common.save')}</Button>
        </>
      }>
      {failed && <div className="mb-3"><ErrorNote>{failed instanceof ApiError ? failed.message : String(failed)}</ErrorNote></div>}
      <div className="space-y-3">
        {folders.map((f, i) => (
          <section key={f.key} className="rounded-lg border p-3">
            <div className="flex flex-wrap items-center gap-2">
              <Input className="h-8 min-w-0 flex-1" dir="rtl" placeholder={t('folders.name_ar')} aria-label={t('folders.name_ar')}
                value={f.labels.ar ?? ''} onChange={(e) => setLabel(i, 'ar', e.target.value)} />
              <Input className="h-8 min-w-0 flex-1" dir="ltr" placeholder={t('folders.name_en')} aria-label={t('folders.name_en')}
                value={f.labels.en ?? ''} onChange={(e) => setLabel(i, 'en', e.target.value)} />
              {icon(t('folders.up'), () => set(move(folders, i, -1)), ArrowUp, i === 0)}
              {icon(t('folders.down'), () => set(move(folders, i, 1)), ArrowDown, i === folders.length - 1)}
              {icon(t('folders.delete'), () => set(folders.filter((_, j) => j !== i)), Trash2)}
            </div>
            <ul className="mt-2 divide-y ps-1">
              {f.collections.map((name, k) =>
                row(byName.get(name), name, (
                  <>
                    {icon(t('folders.up'), () => update(i, { collections: move(f.collections, k, -1) }), ArrowUp, k === 0)}
                    {icon(t('folders.down'), () => update(i, { collections: move(f.collections, k, 1) }), ArrowDown, k === f.collections.length - 1)}
                    {icon(t('folders.remove'), () => update(i, { collections: f.collections.filter((x) => x !== name) }), X)}
                  </>
                )))}
            </ul>
            {free.length > 0 && (
              <Select className="mt-2 h-8 w-full" value="" aria-label={t('folders.add')}
                onChange={(e) => e.target.value && update(i, { collections: [...f.collections, e.target.value] })}>
                <option value="">{t('folders.add')}</option>
                {free.map((c) => <option key={c.name} value={c.name}>{collectionLabel(c, locale)}</option>)}
              </Select>
            )}
          </section>
        ))}
        <Button variant="outline" size="sm" onClick={() => set([...folders, { key: newKey(folders), labels: {}, collections: [] }])}>
          <FolderPlus />{t('folders.new')}
        </Button>
        {free.length > 0 && (
          <section>
            <h3 className="mb-1 text-xs font-medium text-muted-foreground">{t('folders.loose')}</h3>
            <ul className="divide-y">
              {free.map((c) => row(c, c.name, (
                folders.length > 0 && (
                  <Select className="h-7 w-36 text-xs" value="" aria-label={t('folders.move_to')}
                    onChange={(e) => {
                      const i = folders.findIndex((f) => f.key === e.target.value)
                      if (i >= 0) update(i, { collections: [...folders[i].collections, c.name] })
                    }}>
                    <option value="">{t('folders.move_to')}</option>
                    {folders.map((f) => <option key={f.key} value={f.key}>{label(f.labels, locale, f.key)}</option>)}
                  </Select>
                )
              )))}
            </ul>
          </section>
        )}
      </div>
    </Dialog>
  )
}

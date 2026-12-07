// Saving the current listing as a named view, or renaming one.
import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input, Select } from '@/components/ui/input'
import { ErrorNote } from '@/components/ui/misc'
import type { AccessData } from '@/features/access/use-access'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'

import type { Bookmark, BookmarkScope, BookmarkView } from './bookmarks'
import { useBookmarkMutations } from './bookmarks'

export function SaveViewDialog({ open, onClose, collection, view, editing, onSaved }: {
  open: boolean
  onClose: () => void
  collection: string
  view: BookmarkView
  /** Renames this view instead of making a new one. */
  editing?: Bookmark
  onSaved: (b: Bookmark) => void
}) {
  const { t } = useTranslation()
  const platform = useIsPlatformAdmin()
  const { create, update } = useBookmarkMutations()
  const [name, setName] = useState(editing?.name ?? '')
  const [scope, setScope] = useState<BookmarkScope>('personal')
  const [role, setRole] = useState('')
  // Only platform admins share views, and only they may read the roles.
  const access = useQuery({
    queryKey: ['access'],
    queryFn: () => api.get<{ data: AccessData }>('/admin/access').then((r) => r.data),
    enabled: platform && open && !editing,
  })
  const roles = access.data?.roles.panel ?? []
  const busy = create.isPending || update.isPending
  const failed = create.error ?? update.error
  const ready = name.trim().length > 0 && (scope !== 'role' || role !== '')

  const save = () => {
    if (!ready) return
    const done = (b: Bookmark) => { onSaved(b); onClose() }
    if (editing) update.mutate({ id: editing.id, name: name.trim() }, { onSuccess: done })
    else create.mutate({ collection, name: name.trim(), scope, role: scope === 'role' ? role : undefined, view }, { onSuccess: done })
  }

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={editing ? t('bookmarks.rename') : t('bookmarks.save_new')}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>{t('bookmarks.cancel')}</Button>
          <Button onClick={save} disabled={!ready || busy}>{t('bookmarks.save')}</Button>
        </>
      }
    >
      <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); save() }}>
        <FormRow label={t('bookmarks.name')}>
          <Input autoFocus dir="auto" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} placeholder={t('bookmarks.name_placeholder')} />
        </FormRow>
        {!editing && (
          <FormRow label={t('bookmarks.shared_with')} hint={platform ? undefined : t('bookmarks.personal_hint')}>
            <Select value={scope} disabled={!platform} onChange={(e) => setScope(e.target.value as BookmarkScope)}>
              <option value="personal">{t('bookmarks.scopes.personal')}</option>
              {platform && <option value="role">{t('bookmarks.scopes.role')}</option>}
              {platform && <option value="everyone">{t('bookmarks.scopes.everyone')}</option>}
            </Select>
          </FormRow>
        )}
        {scope === 'role' && (
          <FormRow label={t('bookmarks.role')}>
            <Select value={role} onChange={(e) => setRole(e.target.value)}>
              <option value="" />
              {roles.map((r) => <option key={r.name} value={r.name}>{r.name}</option>)}
            </Select>
          </FormRow>
        )}
        {failed && <ErrorNote>{failed instanceof ApiError ? failed.message : String(failed)}</ErrorNote>}
      </form>
    </Dialog>
  )
}

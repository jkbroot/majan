// Comments on an item, with @mentions. The server checks that the reader can
// read the item, and notifies only mentioned admins who can read it too.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AtSign, Pencil, Send, Trash2 } from 'lucide-react'
import { type KeyboardEvent, useCallback, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Textarea } from '@/components/ui/input'
import { ErrorNote, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { useItemEvent } from '@/lib/realtime'
import { ago } from '@/lib/time'

export interface Comment {
  id: number
  author: number | null
  author_name: string | null
  body: string
  mentions: number[]
  created_at: number
  edited_at: number | null
}

interface CommentList { data: Comment[]; meta: { me: number; moderator: boolean } }
interface Person { id: number; name: string }

const MAX = 5000
const key = (collection: string, id: string) => ['comments', collection, id]

export function useComments(collection: string, id: string, enabled: boolean) {
  const qc = useQueryClient()
  const q = useQuery({
    queryKey: key(collection, id),
    queryFn: () => api.get<CommentList>(`/admin/items/${collection}/${id}/comments`),
    enabled,
  })
  const refresh = useCallback(() => void qc.invalidateQueries({ queryKey: key(collection, id) }), [qc, collection, id])
  useItemEvent('comments', collection, Number(id), refresh)
  return q
}

export function Avatar({ name, className }: { name: string | null; className?: string }) {
  const letter = (name ?? '?').trim().charAt(0).toUpperCase() || '?'
  return (
    <span aria-hidden className={cn('flex size-7 shrink-0 items-center justify-center rounded-full bg-primary/15 text-xs font-semibold text-primary', className)}>
      {letter}
    </span>
  )
}

/** The `@word` being typed right before the caret, if any. */
function mentionQuery(text: string, caret: number): { start: number; q: string } | null {
  const m = /(^|\s)@([^\s@]{0,30})$/.exec(text.slice(0, caret))
  return m ? { start: caret - m[2].length - 1, q: m[2] } : null
}

function Composer({ collection, id, onSent }: { collection: string; id: string; onSent: () => void }) {
  const { t } = useTranslation()
  const ref = useRef<HTMLTextAreaElement>(null)
  const [body, setBody] = useState('')
  const [picked, setPicked] = useState<Person[]>([])
  const [typing, setTyping] = useState<{ start: number; q: string } | null>(null)
  const [active, setActive] = useState(0)
  const people = useQuery({
    queryKey: ['mentionable', collection, id, typing?.q],
    queryFn: () => api.get<{ data: Person[] }>(`/admin/items/${collection}/${id}/mentionable`, { q: typing?.q ?? '' }).then((r) => r.data),
    enabled: typing !== null,
    staleTime: 30_000,
  })
  const send = useMutation({
    mutationFn: () => {
      // Only people whose @name is still in the text are mentioned.
      const mentions = picked.filter((p) => body.includes(`@${p.name}`)).map((p) => p.id)
      return api.post(`/admin/items/${collection}/${id}/comments`, { body, mentions })
    },
    onSuccess: () => {
      setBody('')
      setPicked([])
      onSent()
    },
  })
  const choices = typing ? people.data ?? [] : []

  const pick = (p: Person) => {
    if (!typing) return
    const caret = ref.current?.selectionStart ?? body.length
    const next = `${body.slice(0, typing.start)}@${p.name} ${body.slice(caret)}`
    setBody(next)
    setPicked((list) => (list.some((x) => x.id === p.id) ? list : [...list, p]))
    setTyping(null)
    requestAnimationFrame(() => {
      const at = typing.start + p.name.length + 2
      ref.current?.focus()
      ref.current?.setSelectionRange(at, at)
    })
  }

  const onKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (choices.length) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault()
        setActive((a) => (a + (e.key === 'ArrowDown' ? 1 : choices.length - 1)) % choices.length)
        return
      }
      if (e.key === 'Enter' || e.key === 'Tab') {
        e.preventDefault()
        pick(choices[Math.min(active, choices.length - 1)])
        return
      }
      if (e.key === 'Escape') {
        e.preventDefault()
        setTyping(null)
        return
      }
    }
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && body.trim()) {
      e.preventDefault()
      send.mutate()
    }
  }

  return (
    <div className="w-full space-y-2">
      <div className="relative">
        <Textarea
          ref={ref}
          dir="auto"
          rows={3}
          maxLength={MAX}
          value={body}
          placeholder={t('comments.placeholder')}
          aria-label={t('comments.placeholder')}
          onKeyDown={onKey}
          onChange={(e) => {
            setBody(e.target.value)
            setActive(0)
            setTyping(mentionQuery(e.target.value, e.target.selectionStart ?? e.target.value.length))
          }}
        />
        {typing && (
          <ul role="listbox" aria-label={t('comments.mention')} className="absolute inset-x-0 bottom-full z-10 mb-1 max-h-56 overflow-y-auto rounded-lg border bg-card p-1 shadow-lg">
            {people.isLoading && <li className="px-3 py-2 text-xs text-muted-foreground">{t('common.loading')}</li>}
            {!people.isLoading && choices.length === 0 && <li className="px-3 py-2 text-xs text-muted-foreground">{t('comments.no_people')}</li>}
            {choices.map((p, i) => (
              <li key={p.id} role="option" aria-selected={i === active}>
                <button type="button" onMouseDown={(e) => { e.preventDefault(); pick(p) }}
                  className={cn('flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-start text-sm', i === active ? 'bg-accent' : 'hover:bg-accent/60')}>
                  <Avatar name={p.name} className="size-6" />
                  <bdi>{p.name}</bdi>
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="flex items-center justify-between gap-2">
        <p className="flex items-center gap-1 text-xs text-muted-foreground"><AtSign className="size-3.5" />{t('comments.hint')}</p>
        <Button size="sm" disabled={!body.trim() || send.isPending} onClick={() => send.mutate()}>
          <Send />{t('comments.send')}
        </Button>
      </div>
      {send.error && <ErrorNote>{send.error instanceof ApiError ? send.error.message : String(send.error)}</ErrorNote>}
    </div>
  )
}

function CommentRow({ c, me, moderator, collection, id, onChanged }: {
  c: Comment; me: number; moderator: boolean; collection: string; id: string; onChanged: () => void
}) {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [editing, setEditing] = useState<string | null>(null)
  const mine = c.author === me
  const path = `/admin/items/${collection}/${id}/comments/${c.id}`
  const edit = useMutation({
    mutationFn: (body: string) => api.patch(path, { body }),
    onSuccess: () => { setEditing(null); onChanged() },
  })
  const remove = useMutation({ mutationFn: () => api.delete(path), onSuccess: onChanged })
  const error = edit.error ?? remove.error

  return (
    <li className="flex gap-3 py-3">
      <Avatar name={c.author_name} />
      <div className="min-w-0 flex-1 space-y-1">
        <div className="flex flex-wrap items-baseline gap-x-2">
          <span className="text-sm font-medium"><bdi>{c.author_name ?? t('comments.deleted_user')}</bdi></span>
          <span className="text-xs text-muted-foreground">{ago(c.created_at, locale)}</span>
          {c.edited_at && <span className="text-xs text-muted-foreground">({t('comments.edited')})</span>}
        </div>
        {editing === null ? (
          <p dir="auto" className="whitespace-pre-wrap break-words text-sm">{c.body}</p>
        ) : (
          <div className="space-y-2">
            <Textarea dir="auto" rows={3} maxLength={MAX} value={editing} onChange={(e) => setEditing(e.target.value)} aria-label={t('comments.edit')} />
            <div className="flex gap-2">
              <Button size="sm" disabled={!editing.trim() || edit.isPending} onClick={() => edit.mutate(editing)}>{t('common.save')}</Button>
              <Button size="sm" variant="ghost" onClick={() => setEditing(null)}>{t('common.cancel')}</Button>
            </div>
          </div>
        )}
        {error && <ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote>}
      </div>
      {editing === null && (mine || moderator) && (
        <div className="flex shrink-0 items-start gap-0.5">
          {mine && (
            <Button variant="ghost" size="icon" className="size-7" aria-label={t('comments.edit')} title={t('comments.edit')} onClick={() => setEditing(c.body)}>
              <Pencil />
            </Button>
          )}
          <Button variant="ghost" size="icon" className="size-7 text-danger" aria-label={t('comments.delete')} title={t('comments.delete')}
            disabled={remove.isPending} onClick={() => void ask(t('comments.delete_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
            <Trash2 />
          </Button>
        </div>
      )}
    </li>
  )
}

export function CommentsSheet({ collection, id, open, onClose, docked }: { collection: string; id: string; open: boolean; onClose: () => void; docked?: boolean }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const list = useComments(collection, id, open)
  const refresh = () => void qc.invalidateQueries({ queryKey: key(collection, id) })
  const rows = list.data?.data ?? []

  return (
    <Sheet open={open} onClose={onClose} docked={docked} title={t('comments.title')} description={t('comments.description')}
      footer={<Composer collection={collection} id={id} onSent={refresh} />}>
      {list.isLoading && <Skeleton className="h-24" />}
      {list.error && <ErrorNote>{list.error instanceof ApiError ? list.error.message : String(list.error)}</ErrorNote>}
      {!list.isLoading && rows.length === 0 && <p className="py-10 text-center text-sm text-muted-foreground">{t('comments.empty')}</p>}
      <ul className="divide-y">
        {rows.map((c) => (
          <CommentRow key={c.id} c={c} me={list.data!.meta.me} moderator={list.data!.meta.moderator} collection={collection} id={id} onChanged={refresh} />
        ))}
      </ul>
    </Sheet>
  )
}

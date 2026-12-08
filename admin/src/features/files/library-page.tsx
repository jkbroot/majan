import { useMutation, useQueryClient } from '@tanstack/react-query'
import { Copy, Crop, FolderOpen, Globe, Lock, Replace, Search, Trash2, Upload } from 'lucide-react'
import { type DragEvent, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { FormRow, Input } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Sheet } from '@/components/ui/sheet'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { formatBytes } from '@/lib/schema'
import type { FileItem } from '@/lib/types'

import { CROPPABLE, CropDialog } from './crop-dialog'
import { FileThumb } from './file-thumb'
import { FocalPicker } from './focal-picker'
import { useFiles, useUpload } from './use-files'

const PAGE = 48

/** Grid of files with search, type filter and drag-and-drop upload. Also used as a picker. */
export function FileBrowser({ onPick, kind: fixedKind }: { onPick?: (f: FileItem) => void; kind?: string }) {
  const { t, i18n } = useTranslation()
  const [search, setSearch] = useState('')
  const [kind, setKind] = useState(fixedKind ?? '')
  const [folder, setFolder] = useState('')
  const [page, setPage] = useState(0)
  const [over, setOver] = useState(false)
  const [selected, setSelected] = useState<FileItem | null>(null)
  const input = useRef<HTMLInputElement>(null)
  const upload = useUpload()
  const { data, isLoading } = useFiles({ search, kind: kind || undefined, limit: PAGE, offset: page * PAGE })
  const total = data?.meta.total ?? 0

  const send = (list: FileList | null) => {
    if (list?.length) upload.mutate({ files: Array.from(list), folder: folder.trim() || undefined }, { onSuccess: (out) => onPick && out[0] && onPick(out[0]) })
  }
  const onDrop = (e: DragEvent) => {
    e.preventDefault()
    setOver(false)
    send(e.dataTransfer.files)
  }

  return (
    <div onDragOver={(e) => { e.preventDefault(); setOver(true) }} onDragLeave={() => setOver(false)} onDrop={onDrop} className="relative">
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <div className="relative w-full max-w-xs">
          <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input className="ps-9" placeholder={t('content.search')} value={search} onChange={(e) => { setSearch(e.target.value); setPage(0) }} />
        </div>
        {!fixedKind && (
          <div className="inline-flex rounded-md border p-0.5">
            {[['', t('files.all')], ['image', t('files.images')], ['application', t('files.documents')]].map(([v, l]) => (
              <button key={v} type="button" onClick={() => { setKind(v); setPage(0) }} className={cn('cursor-pointer rounded px-3 py-1 text-sm', kind === v ? 'bg-primary text-primary-foreground' : 'text-muted-foreground')}>
                {l}
              </button>
            ))}
          </div>
        )}
        <Input dir="ltr" className="w-40" placeholder={t('files.folder')} value={folder} onChange={(e) => setFolder(e.target.value.toLowerCase().replace(/[^a-z0-9/_-]/g, ''))} />
        <input ref={input} type="file" multiple hidden onChange={(e) => { send(e.target.files); e.target.value = '' }} />
        <Button className="ms-auto" disabled={upload.isPending} onClick={() => input.current?.click()}>
          <Upload />{upload.isPending ? (upload.progress != null ? t('files.uploading_progress', { n: upload.progress }) : t('files.uploading')) : t('files.upload')}
        </Button>
      </div>
      {upload.error && <div className="mb-3"><ErrorNote>{upload.error instanceof ApiError ? upload.error.message : String(upload.error)}</ErrorNote></div>}

      {isLoading ? (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4 lg:grid-cols-6">{Array.from({ length: 12 }, (_, i) => <Skeleton key={i} className="aspect-square" />)}</div>
      ) : !data?.data.length ? (
        <EmptyState icon={FolderOpen} title={t('files.empty')} hint={t('files.drop_hint')} />
      ) : (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4 lg:grid-cols-6">
          {data.data.map((f) => (
            <button
              key={f.id}
              type="button"
              onClick={() => (onPick ? onPick(f) : setSelected(f))}
              className="group cursor-pointer overflow-hidden rounded-lg border bg-card text-start transition-shadow hover:shadow-md"
            >
              <div className="aspect-square overflow-hidden"><FileThumb file={f} className="transition-transform group-hover:scale-105" /></div>
              <div className="flex items-center gap-1.5 border-t px-2 py-1.5">
                {f.visibility === 'public' ? <Globe className="size-3 shrink-0 text-success" /> : <Lock className="size-3 shrink-0 text-muted-foreground" />}
                <span className="truncate text-xs">{f.original_name}</span>
              </div>
              <div className="px-2 pb-1.5 text-start text-[11px] text-muted-foreground"><span dir="ltr">{formatBytes(f.size, i18n.resolvedLanguage)}</span></div>
            </button>
          ))}
        </div>
      )}
      {total > PAGE && (
        <div className="mt-4 flex justify-end gap-2">
          <Button variant="outline" size="sm" disabled={page === 0} onClick={() => setPage(page - 1)}>{t('items.prev')}</Button>
          <Button variant="outline" size="sm" disabled={(page + 1) * PAGE >= total} onClick={() => setPage(page + 1)}>{t('items.next')}</Button>
        </div>
      )}
      {over && (
        <div className="pointer-events-none absolute inset-0 grid place-items-center rounded-xl border-2 border-dashed border-primary bg-accent/70 text-sm font-medium text-accent-foreground">
          {t('files.drop_hint')}
        </div>
      )}
      <FileDetails file={selected} onClose={() => setSelected(null)} onChange={setSelected} />
    </div>
  )
}

export function LibraryPage() {
  const { t } = useTranslation()
  return (
    <>
      <PageHeader title={t('files.title')} description={t('files.subtitle')} />
      <FileBrowser />
    </>
  )
}

function FileDetails({ file, onClose, onChange }: { file: FileItem | null; onClose: () => void; onChange: (f: FileItem) => void }) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const [name, setName] = useState('')
  const [copied, setCopied] = useState(false)
  const [cropping, setCropping] = useState(false)
  const picker = useRef<HTMLInputElement>(null)
  const replace = useMutation({
    mutationFn: (f: File) => {
      const form = new FormData()
      form.append('file', f)
      return api.upload<{ data: FileItem }>(`/admin/files/${file!.id}/replace`, form).then((r) => r.data)
    },
    onSuccess: async (f) => {
      await qc.invalidateQueries({ queryKey: ['files'] })
      onChange(f)
    },
  })
  const rename = useMutation({
    mutationFn: () => api.patch(`/admin/files/${file!.id}`, { original_name: name }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['files'] }),
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/files/${file!.id}`),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['files'] })
      onClose()
    },
  })
  if (!file) return <Sheet open={false} onClose={onClose} title=""><div /></Sheet>
  const error = rename.error ?? remove.error ?? replace.error

  return (
    <Sheet
      open
      onClose={onClose}
      title={file.original_name}
      description={<span className="tabular-nums">#{file.id} · <span dir="ltr">{formatBytes(file.size, i18n.resolvedLanguage)}</span></span>}
      footer={
        <>
          <Button variant="ghost" className="me-auto text-danger hover:bg-danger/10" onClick={() => void ask(t('files.delete_confirm'), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate())}>
            <Trash2 />{t('files.delete')}
          </Button>
          <Button variant="outline" onClick={onClose}>{t('common.close')}</Button>
        </>
      }
    >
      <div className="space-y-5" key={`${file.id}:${file.key}`}>
        {error && <ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote>}
        {file.asset ? (
          <FocalPicker file={file} />
        ) : (
          <div className="overflow-hidden rounded-lg border"><div className="aspect-video"><FileThumb file={file} size={1200} fit="contain" className="object-contain" /></div></div>
        )}
        <div className="flex flex-wrap gap-2">
          <input ref={picker} type="file" className="hidden" onChange={(e) => { const f = e.target.files?.[0]; if (f) void ask(t('files.replace_confirm')).then((ok) => ok && replace.mutate(f)); e.target.value = '' }} />
          <Button variant="outline" size="sm" disabled={replace.isPending} onClick={() => picker.current?.click()}>
            <Replace />{replace.isPending ? t('files.uploading') : t('files.replace')}
          </Button>
          {CROPPABLE.includes(file.content_type) && (
            <Button variant="outline" size="sm" onClick={() => setCropping(true)}><Crop />{t('files.crop')}</Button>
          )}
        </div>
        {cropping && <CropDialog file={file} open onClose={() => setCropping(false)} onDone={onChange} />}
        <FormRow label={t('files.name')}>
          <div className="flex gap-2">
            <Input dir="auto" defaultValue={file.original_name} onChange={(e) => setName(e.target.value)} />
            <Button variant="outline" disabled={!name || rename.isPending} onClick={() => rename.mutate()}>{t('model.save')}</Button>
          </div>
        </FormRow>
        <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
          <dt className="text-muted-foreground">{t('files.visibility')}</dt>
          <dd><Badge tone={file.visibility === 'public' ? 'success' : 'neutral'}>{t(`files.${file.visibility}`)}</Badge></dd>
          <dt className="text-muted-foreground">{t('files.type')}</dt><dd dir="ltr" className="text-start font-mono text-xs">{file.content_type}</dd>
          <dt className="text-muted-foreground">{t('files.disk')}</dt><dd dir="ltr" className="text-start font-mono text-xs">{file.disk}</dd>
          <dt className="text-muted-foreground">{t('files.folder')}</dt><dd dir="ltr" className="text-start font-mono text-xs">{file.folder || '/'}</dd>
        </dl>
        <FormRow label={t('files.url')} hint={file.visibility === 'private' ? t('files.signed_hint') : undefined}>
          <div className="flex gap-2">
            <Input dir="ltr" readOnly value={file.url} className="font-mono text-xs" />
            <Button variant="outline" size="icon" aria-label={t('files.copy')} onClick={async () => { await navigator.clipboard.writeText(new URL(file.url, location.origin).href); setCopied(true) }}>
              <Copy />
            </Button>
          </div>
          {copied && <p className="text-xs text-success">{t('files.copied')}</p>}
        </FormRow>
      </div>
    </Sheet>
  )
}

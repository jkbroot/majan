// Database branches: copies of the main database to try model changes on,
// each with its own preview server. A branch's model is compared with main
// and promoted through the same plan as a snapshot apply.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AlertTriangle, Check, Copy, GitBranch, GitCompareArrows, Loader2, Plus, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { formatDate } from '@/lib/interfaces'
import type { DatabaseBranch } from '@/lib/types'

import { type SchemaDiff, SchemaDiffView } from './schema-diff'

/** Same rule as the server: a short lowercase identifier. */
const NAME_RE = /^[a-z][a-z0-9_]{0,29}$/

const BRANCHES_KEY = ['branches']

interface BranchList {
  data: DatabaseBranch[]
  /** The branch this server runs on, or null on the main server. */
  current: string | null
}

interface BranchDiff {
  data: SchemaDiff
  branch_hash: string
}

const message = (e: unknown) => (e instanceof ApiError ? e.message : String(e))

export function BranchesPage() {
  const { t } = useTranslation()
  const platform = useIsPlatformAdmin()
  const [open, setOpen] = useState<string | null>(null)
  const [removing, setRemoving] = useState<DatabaseBranch | null>(null)
  // The branch the preview command names: the one open, else the newest made here.
  const [made, setMade] = useState<string | null>(null)

  const list = useQuery({
    queryKey: BRANCHES_KEY,
    queryFn: () => api.get<BranchList>('/admin/branches'),
    enabled: platform,
  })

  if (!platform) return <><PageHeader title={t('branches.title')} /><ErrorNote>{t('settings.platform_only')}</ErrorNote></>

  const current = list.data?.current ?? null
  const branches = list.data?.data ?? []
  // Only a branch that still exists names the preview command.
  const listed = (n: string | null) => (n && branches.some((b) => b.name === n) ? n : null)
  const shown = listed(open) ?? listed(made) ?? branches[0]?.name ?? null

  return (
    <>
      <PageHeader title={t('branches.title')} description={t('branches.description')} />
      <div className="grid max-w-4xl grid-cols-1 gap-6">
        {current && (
          <div className="flex items-start gap-3 rounded-lg border border-warning/50 bg-warning/10 p-4 text-sm">
            <GitBranch className="mt-0.5 size-4 shrink-0" />
            <p>{t('branches.on_branch', { name: current })}</p>
          </div>
        )}

        {!current && <CreateBranch onCreated={setMade} />}

        {list.error && <ErrorNote>{message(list.error)}</ErrorNote>}
        {list.isLoading ? (
          <Skeleton className="h-32" />
        ) : !branches.length ? (
          !list.error && <EmptyState icon={GitBranch} title={t('branches.empty')} hint={t('branches.empty_hint')} />
        ) : (
          <Card className="divide-y">
            {branches.map((b) => (
              <BranchRow
                key={b.name}
                branch={b}
                open={open === b.name}
                onToggle={() => setOpen((o) => (o === b.name ? null : b.name))}
                onDelete={() => setRemoving(b)}
              />
            ))}
          </Card>
        )}

        <PreviewHelp name={shown} />
      </div>
      <DeleteBranch branch={removing} onClose={() => setRemoving(null)} onDeleted={(name) => open === name && setOpen(null)} />
    </>
  )
}

function CreateBranch({ onCreated }: { onCreated: (name: string) => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [name, setName] = useState('')
  const [data, setData] = useState<'model' | 'copy'>('model')
  const [touched, setTouched] = useState(false)
  const valid = NAME_RE.test(name)

  const create = useMutation({
    mutationFn: () => api.post<{ data: DatabaseBranch }>('/admin/branches', { name, data }).then((r) => r.data),
    onSuccess: async (b) => {
      await qc.invalidateQueries({ queryKey: BRANCHES_KEY })
      setName('')
      setTouched(false)
      onCreated(b.name)
    },
  })
  const elapsed = useElapsed(create.isPending)

  return (
    <Card className="space-y-4 p-5">
      <div>
        <h2 className="font-semibold">{t('branches.new')}</h2>
        <p className="mt-1 text-sm text-muted-foreground">{t('branches.new_hint')}</p>
      </div>
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault()
          setTouched(true)
          if (valid && !create.isPending) create.mutate()
        }}
      >
        <FormRow label={t('branches.name')} hint={t('branches.name_hint')} error={touched && name && !valid ? t('branches.name_invalid') : undefined}>
          <Input
            dir="ltr"
            value={name}
            maxLength={30}
            disabled={create.isPending}
            onChange={(e) => { setName(e.target.value.trim()); create.reset() }}
            onBlur={() => setTouched(true)}
            placeholder="new_pricing"
            className="font-mono sm:max-w-xs"
          />
        </FormRow>
        <fieldset className="space-y-2" disabled={create.isPending}>
          <legend className="mb-1.5 text-sm font-medium">{t('branches.data')}</legend>
          <div className="grid gap-2 sm:grid-cols-2">
            {(['model', 'copy'] as const).map((v) => (
              <label
                key={v}
                className={cn(
                  'flex cursor-pointer items-start gap-3 rounded-lg border p-3 text-sm transition-colors',
                  data === v ? 'border-primary bg-accent/60' : 'hover:bg-muted/50',
                )}
              >
                <input type="radio" name="branch-data" value={v} checked={data === v} onChange={() => setData(v)} className="mt-0.5 accent-[var(--primary)]" />
                <span>
                  <span className="block font-medium">{t(`branches.data_${v}`)}</span>
                  <span className="block text-xs text-muted-foreground">{t(`branches.data_${v}_hint`)}</span>
                </span>
              </label>
            ))}
          </div>
          {data === 'copy' && (
            <p className="flex items-center gap-2 text-xs text-foreground"><AlertTriangle className="size-3.5 shrink-0 text-warning" />{t('branches.copy_warning')}</p>
          )}
        </fieldset>
        {create.error && <ErrorNote>{message(create.error)}</ErrorNote>}
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" disabled={create.isPending || (touched && !valid)}>
            {create.isPending ? <Loader2 className="animate-spin" /> : <Plus />}
            {create.isPending ? t('branches.creating') : t('branches.create')}
          </Button>
          {create.isPending && (
            <span className="text-xs text-muted-foreground" aria-live="polite">
              {t('branches.creating_hint')} <span dir="ltr" className="font-mono tabular-nums">{clock(elapsed)}</span>
            </span>
          )}
        </div>
      </form>
    </Card>
  )
}

function BranchRow({ branch, open, onToggle, onDelete }: { branch: DatabaseBranch; open: boolean; onToggle: () => void; onDelete: () => void }) {
  const { t, i18n } = useTranslation()
  const qc = useQueryClient()
  const [allowDelete, setAllowDelete] = useState(false)
  const path = `/admin/branches/${encodeURIComponent(branch.name)}`

  const diff = useMutation({
    mutationFn: (allow_delete: boolean) => api.post<BranchDiff>(`${path}/diff`, { allow_delete }),
  })
  const promote = useMutation({
    mutationFn: () => api.post<{ data: SchemaDiff }>(`${path}/promote`, {
      allow_delete: allowDelete,
      hash: diff.data?.data.hash,
      branch_hash: diff.data?.branch_hash,
    }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['collections'] })
      diff.mutate(allowDelete)
    },
  })

  const compare = (allow = allowDelete) => {
    promote.reset()
    diff.mutate(allow)
  }
  const toggle = () => {
    if (!open) compare()
    onToggle()
  }
  const toggleDelete = (v: boolean) => {
    setAllowDelete(v)
    compare(v)
  }

  // 409: main or the branch moved on since the comparison.
  const stale = promote.error instanceof ApiError && promote.error.status === 409
  const d = diff.data?.data
  const applied = promote.isSuccess && <p className="text-sm text-success">{t('branches.promoted')}</p>

  return (
    <div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 p-4">
        <div className="min-w-56 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <GitBranch className="size-4 shrink-0 text-muted-foreground" />
            <span dir="ltr" className="min-w-0 truncate font-mono text-sm font-medium">{branch.name}</span>
            <Badge tone={branch.data === 'copy' ? 'warning' : 'neutral'}>{t(`branches.data_${branch.data}`)}</Badge>
          </div>
          <p className="mt-1 text-xs text-muted-foreground">
            {formatDate(branch.created_at, i18n.resolvedLanguage ?? 'ar', true, false)}
            {branch.created_by !== null && branch.created_by !== '' && <> · <span dir="auto">{String(branch.created_by)}</span></>}
            {' · '}<code dir="ltr" className="font-mono">{branch.database}</code>
          </p>
          {!branch.exists && (
            <p className="mt-1.5 flex items-center gap-1.5 text-xs text-danger"><AlertTriangle className="size-3.5 shrink-0" />{t('branches.missing')}</p>
          )}
        </div>
        <div className="flex items-center gap-2">
          <Button variant={open ? 'secondary' : 'outline'} size="sm" disabled={!branch.exists} onClick={toggle} aria-expanded={open}>
            <GitCompareArrows />{t('branches.compare')}
          </Button>
          <Button variant="ghost" size="icon" aria-label={t('branches.delete')} title={t('branches.delete')} onClick={onDelete}>
            <Trash2 className="text-danger" />
          </Button>
        </div>
      </div>

      {open && (
        <div className="space-y-4 border-t bg-muted/20 p-4">
          <Switch checked={allowDelete} onChange={toggleDelete} label={t('branches.allow_delete')} hint={t('branches.allow_delete_hint')} />
          {diff.error && <ErrorNote>{message(diff.error)}</ErrorNote>}
          {promote.error && (
            <div className="space-y-2">
              <ErrorNote>{stale ? t('branches.stale') : message(promote.error)}</ErrorNote>
              {stale && <Button variant="outline" size="sm" disabled={diff.isPending} onClick={() => compare()}><GitCompareArrows />{t('branches.compare_again')}</Button>}
            </div>
          )}
          {diff.isPending && <p className="text-sm text-muted-foreground">{t('sync.comparing')}</p>}
          {d && !diff.isPending && !stale
            ? (
              <SchemaDiffView
                diff={d}
                applying={promote.isPending}
                onApply={() => promote.mutate()}
                text={{ conflicts: 'branches.conflicts', up_to_date: 'branches.up_to_date', apply: 'branches.promote', applying: 'branches.promoting', kept: 'branches.kept' }}
              >
                {applied}
              </SchemaDiffView>
            )
            : applied}
        </div>
      )}
    </div>
  )
}

function DeleteBranch({ branch, onClose, onDeleted }: { branch: DatabaseBranch | null; onClose: () => void; onDeleted: (name: string) => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const remove = useMutation({
    mutationFn: (name: string) => api.delete(`/admin/branches/${encodeURIComponent(name)}`),
    onSuccess: async (_, name) => {
      await qc.invalidateQueries({ queryKey: BRANCHES_KEY })
      onDeleted(name)
      onClose()
    },
  })
  const close = () => {
    remove.reset()
    onClose()
  }

  return (
    <Dialog
      open={!!branch}
      onClose={close}
      title={t('branches.delete_title', { name: branch?.name ?? '' })}
      footer={<>
        <Button variant="ghost" onClick={close}>{t('common.cancel')}</Button>
        <Button variant="danger" disabled={remove.isPending} onClick={() => branch && remove.mutate(branch.name)}>
          {remove.isPending ? <Loader2 className="animate-spin" /> : <Trash2 />}{t('branches.delete')}
        </Button>
      </>}
    >
      {branch && (
        <div className="space-y-3 text-sm">
          <p>{t('branches.delete_body')}</p>
          <code dir="ltr" className="block rounded-md border bg-muted/50 px-3 py-2 font-mono text-xs">{branch.database}</code>
          {remove.error && <ErrorNote>{message(remove.error)}</ErrorNote>}
        </div>
      )}
    </Dialog>
  )
}

function PreviewHelp({ name }: { name: string | null }) {
  const { t } = useTranslation()
  const [copied, setCopied] = useState(false)
  const command = `MAJAN_BRANCH=${name ?? '<name>'} MAJAN_BRANCH_APP_KEY=<new key> docker compose --profile branch up -d branch`

  useEffect(() => setCopied(false), [command])

  return (
    <Card className="space-y-3 p-5">
      <div>
        <h2 className="font-semibold">{t('branches.preview')}</h2>
        <p className="mt-1 text-sm text-muted-foreground">{t('branches.preview_hint')}</p>
      </div>
      <div className="flex items-start gap-2">
        <pre dir="ltr" className="min-w-0 flex-1 overflow-x-auto rounded-md border bg-muted/50 px-3 py-2 font-mono text-xs leading-relaxed whitespace-pre-wrap break-words">{command}</pre>
        <Button
          variant="outline"
          size="icon"
          aria-label={t('files.copy')}
          title={t('files.copy')}
          onClick={async () => { await navigator.clipboard?.writeText(command); setCopied(true) }}
        >
          {copied ? <Check className="text-success" /> : <Copy />}
        </Button>
      </div>
    </Card>
  )
}

/** Seconds since `running` turned true; 0 while it is false. */
function useElapsed(running: boolean) {
  const [seconds, setSeconds] = useState(0)
  useEffect(() => {
    if (!running) return
    const start = Date.now()
    setSeconds(0)
    const id = setInterval(() => setSeconds(Math.floor((Date.now() - start) / 1000)), 1000)
    return () => clearInterval(id)
  }, [running])
  return running ? seconds : 0
}

const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`

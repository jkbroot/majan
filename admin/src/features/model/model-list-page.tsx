import { useMutation, useQueryClient } from '@tanstack/react-query'
import { ArrowRightLeft, Database, DatabaseZap, FileCode, GitBranch, GitFork, Languages, Plus } from 'lucide-react'
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useNavigate } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input } from '@/components/ui/input'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { Switch } from '@/components/ui/switch'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { api, ApiError } from '@/lib/api'
import { collectionLabel, IDENT_RE, useCollections } from '@/lib/schema'
import type { Collection } from '@/lib/types'

export function ModelListPage() {
  const { t, i18n } = useTranslation()
  const [creating, setCreating] = useState(false)
  const { data, isLoading } = useCollections()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const platform = useIsPlatformAdmin()

  return (
    <>
      <PageHeader title={t('model.title')} description={t('model.subtitle')} actions={<>{platform && <Button variant="outline" title={t('model.types_hint')} onClick={() => void api.download('/admin/types.ts', {}, 'majan.d.ts')}><FileCode />{t('model.types')}</Button>}{platform && <Link to="/model/~adopt"><Button variant="outline"><DatabaseZap />{t('adopt.title')}</Button></Link>}{platform && <Link to="/model/~branches"><Button variant="outline"><GitBranch />{t('branches.title')}</Button></Link>}<Link to="/model/~sync"><Button variant="outline"><ArrowRightLeft />{t('sync.title')}</Button></Link><Button onClick={() => setCreating(true)}><Plus />{t('model.new')}</Button></>} />
      {isLoading ? (
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">{[0, 1, 2].map((i) => <Skeleton key={i} className="h-36" />)}</div>
      ) : !data?.length ? (
        <EmptyState icon={Database} title={t('model.empty')} hint={t('model.empty_hint')} action={<Button onClick={() => setCreating(true)}><Plus />{t('model.new')}</Button>} />
      ) : (
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
          {data.map((c) => {
            const relations = c.fields.filter((f) => f.relation)
            return (
              <Link key={c.name} to={`/model/${c.name}`} className="group">
                <Card className="h-full p-5 transition-all group-hover:-translate-y-0.5 group-hover:shadow-md">
                  <div className="flex items-start justify-between gap-3">
                    <div className="grid size-10 place-items-center rounded-lg bg-accent text-accent-foreground"><Database className="size-5" /></div>
                    <div className="flex gap-1">
                      <Badge tone="primary">{c.fields.length} {t('model.fields')}</Badge>
                      {relations.length > 0 && <Badge className="gap-1"><GitFork className="size-3" />{relations.length}</Badge>}
                    </div>
                  </div>
                  <p className="mt-4 font-semibold">{collectionLabel(c, locale)}</p>
                  <p className="mt-0.5 font-mono text-xs text-muted-foreground" dir="ltr">{c.name}</p>
                  <div className="mt-3 flex flex-wrap gap-1">
                    {c.fields.slice(0, 6).map((f) => (
                      <Badge key={f.name} className="gap-1">
                        {f.translations && <Languages className="size-3" />}
                        {f.relation && <GitFork className="size-3" />}
                        {f.name}
                      </Badge>
                    ))}
                    {c.fields.length > 6 && <Badge>+{c.fields.length - 6}</Badge>}
                  </div>
                </Card>
              </Link>
            )
          })}
        </div>
      )}
      <NewCollectionDialog open={creating} onClose={() => setCreating(false)} />
    </>
  )
}

export function NewCollectionDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const navigate = useNavigate()
  const [name, setName] = useState('')
  const [labels, setLabels] = useState({ ar: '', en: '' })
  const [softDelete, setSoftDelete] = useState(false)
  const create = useMutation({
    mutationFn: (c: Collection) => api.post('/admin/collections', c),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['collections'] })
      onClose()
      navigate(`/model/${name}`)
      setName('')
      setLabels({ ar: '', en: '' })
    },
  })
  const valid = IDENT_RE.test(name)

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={t('model.new')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button disabled={!valid || create.isPending} onClick={() => create.mutate({ name, labels, soft_delete: softDelete, fields: [] })}>{t('model.create')}</Button>
        </>
      }
    >
      <div className="space-y-4">
        {create.error && <ErrorNote>{create.error instanceof ApiError ? create.error.message : String(create.error)}</ErrorNote>}
        <FormRow label={t('model.name')} hint={t('model.name_hint')}>
          <Input dir="ltr" autoFocus value={name} placeholder="products" onChange={(e) => setName(e.target.value.toLowerCase().replace(/[^a-z0-9_]/g, '_'))} />
        </FormRow>
        <div className="grid gap-4 sm:grid-cols-2">
          <FormRow label={t('model.label_ar')}><Input dir="rtl" value={labels.ar} onChange={(e) => setLabels({ ...labels, ar: e.target.value })} /></FormRow>
          <FormRow label={t('model.label_en')}><Input dir="ltr" value={labels.en} onChange={(e) => setLabels({ ...labels, en: e.target.value })} /></FormRow>
        </div>
        <Switch checked={softDelete} onChange={setSoftDelete} label={t('model.soft_delete')} hint={t('model.soft_delete_hint')} />
        <p className="text-xs text-muted-foreground">{t('model.system_fields')}</p>
      </div>
    </Dialog>
  )
}

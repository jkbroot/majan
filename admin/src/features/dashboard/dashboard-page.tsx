import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowLeft, ArrowRight, Copy, Database, LayoutDashboard, Pencil, Plus, Settings2, Trash2 } from 'lucide-react'
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { Dialog } from '@/components/ui/dialog'
import { FormRow, Input, Select } from '@/components/ui/input'
import { Kbd } from '@/components/ui/kbd'
import { EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { cn } from '@/lib/cn'
import { ariaKeys, useShortcut } from '@/lib/shortcuts'
import type { Collection } from '@/lib/types'
import { useIsSuperAdmin } from '@/providers/auth'

import { SettingsDialog } from './settings-dialog'
import { type Dashboard, type DashboardEntry, pickLabel, readValues, type Values, type WidgetDef, writeValue } from './types'
import { VariableBar } from './variable-bar'
import { Widget } from './widget'
import { blankWidget, WidgetEditor } from './widget-editor'

const MAIN = 'main'
const KEY = /^[a-z][a-z0-9_]{0,62}$/

/** Lays widgets out in order on the 12-column grid, row by row. */
function pack(widgets: WidgetDef[]): WidgetDef[] {
  let x = 0
  let y = 0
  let rowH = 0
  return widgets.map((w) => {
    if (x + w.w > 12) {
      x = 0
      y += rowH
      rowH = 0
    }
    const placed = { ...w, x, y }
    x += w.w
    rowH = Math.max(rowH, w.h)
    return placed
  })
}

const ordered = (ws: WidgetDef[]) => [...ws].sort((a, b) => a.y - b.y || a.x - b.x)

/** Column span on the grid (static strings so Tailwind keeps them). */
const SPAN: Record<number, string> = {
  1: 'lg:col-span-1', 2: 'lg:col-span-2', 3: 'lg:col-span-3', 4: 'lg:col-span-4', 5: 'lg:col-span-5', 6: 'lg:col-span-6',
  7: 'lg:col-span-7', 8: 'lg:col-span-8', 9: 'lg:col-span-9', 10: 'lg:col-span-10', 11: 'lg:col-span-11', 12: 'lg:col-span-12',
}
const span = (w: number) => cn('col-span-12', w <= 6 ? 'md:col-span-6' : 'md:col-span-12', SPAN[w] ?? 'lg:col-span-12')

export function DashboardPage() {
  const { t, i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const qc = useQueryClient()
  const [params, setParams] = useSearchParams()
  const key = params.get('d') || MAIN
  const editable = useIsSuperAdmin()
  const [draft, setDraft] = useState<Dashboard | null>(null)
  const [editing, setEditing] = useState<{ index: number | null; widget: WidgetDef } | null>(null)
  const [settings, setSettings] = useState(false)
  const [creating, setCreating] = useState(false)
  const [deleting, setDeleting] = useState(false)

  const collections = useQuery({ queryKey: ['collections'], queryFn: () => api.get<{ data: Collection[] }>('/admin/collections').then((r) => r.data) })
  const boards = useQuery({ queryKey: ['dashboards'], queryFn: () => api.get<{ data: DashboardEntry[] }>('/admin/dashboards').then((r) => r.data) })
  const dashboard = useQuery({
    queryKey: ['dashboard', key],
    queryFn: () => api.get<{ data: Dashboard }>(`/admin/dashboards/${key}`).then((r) => r.data),
  })
  const save = useMutation({
    mutationFn: (d: Dashboard) => api.put<{ data: Dashboard }>(`/admin/dashboards/${key}`, { ...d, widgets: pack(d.widgets) }),
    onSuccess: async () => {
      setDraft(null)
      await qc.invalidateQueries({ queryKey: ['dashboard', key] })
      await qc.invalidateQueries({ queryKey: ['dashboards'] })
    },
  })
  const remove = useMutation({
    mutationFn: () => api.delete(`/admin/dashboards/${key}`),
    onSuccess: async () => {
      setDeleting(false)
      setDraft(null)
      setParams({})
      await qc.invalidateQueries({ queryKey: ['dashboards'] })
    },
  })

  useShortcut('mod+s', () => {
    if (draft && !save.isPending) save.mutate(draft)
  }, { enabled: !!draft, inFields: true, claim: true })

  const all = useMemo(() => collections.data ?? [], [collections.data])
  const stored = dashboard.data
  // Suggestions on an empty home dashboard until someone designs it.
  const suggested = useMemo<WidgetDef[]>(() => {
    if (key !== MAIN || !all.length) return []
    const metrics = all.slice(0, 4).map((c, i): WidgetDef => ({
      kind: 'metric', title: { ar: c.labels?.ar ?? c.name, en: c.labels?.en ?? c.name },
      query: { collection: c.name, aggregate: 'count' }, x: i * 3, y: 0, w: 3, h: 3,
    }))
    return [...metrics, { kind: 'line', title: { ar: t('dashboard.growth'), en: t('dashboard.growth') }, query: { collection: all[0].name, aggregate: 'count', time_bucket: 'month' }, x: 0, y: 3, w: 12, h: 6 }]
  }, [key, all, t])
  const live: Dashboard = draft ?? (stored ? { ...stored, widgets: stored.widgets.length ? ordered(stored.widgets) : suggested } : { widgets: [] })
  const vars = live.variables ?? []
  const values = readValues(params, vars)
  const changedValues = vars.some((v) => params.has(`v.${v.key}`))

  const setValue = (k: string, value: Values[string]) => {
    const v = vars.find((x) => x.key === k)
    if (!v) return
    const next = new URLSearchParams(params)
    const raw = writeValue(value)
    if (raw === writeValue(v.default ?? null)) next.delete(`v.${k}`)
    else next.set(`v.${k}`, raw)
    setParams(next, { replace: true })
  }
  const resetValues = () => {
    const next = new URLSearchParams(params)
    for (const v of vars) next.delete(`v.${v.key}`)
    setParams(next, { replace: true })
  }
  const go = (d: string) => {
    setDraft(null)
    setParams(d === MAIN ? {} : { d })
  }

  const startEdit = () => setDraft(structuredClone(live))
  const edit = (patch: Partial<Dashboard>) => draft && setDraft({ ...draft, ...patch })
  const widgets = live.widgets
  const move = (i: number, by: number) => {
    const next = [...widgets]
    const [w] = next.splice(i, 1)
    next.splice(i + by, 0, w)
    edit({ widgets: next })
  }
  // A new widget reads where the board already looks: its last data widget, a choice variable, or the first collection.
  const firstCollection = () =>
    [...widgets].reverse().find((x) => x.query)?.query?.collection ??
    vars.find((v) => v.kind === 'choice')?.collection ??
    all[0]?.name ?? ''
  const addWidget = () => setEditing({ index: null, widget: blankWidget('metric', firstCollection(), vars) })

  const title = pickLabel(live.name, locale, key === MAIN ? t('dashboard.title') : key)
  const list = boards.data ?? []
  const rtl = i18n.dir() === 'rtl'
  const error = save.error ?? remove.error

  return (
    <>
      <PageHeader
        title={title}
        description={key === MAIN && !draft ? t('dashboard.subtitle') : undefined}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            {!draft && (list.length > 1 || editable) && (
              <Select className="h-9 w-48" aria-label={t('dashboard.switch')} value={key} onChange={(e) => (e.target.value === '+' ? setCreating(true) : go(e.target.value))}>
                {list.map((b) => <option key={b.key} value={b.key}>{pickLabel(b.name, locale, b.key === MAIN ? t('dashboard.title') : b.key)}</option>)}
                {editable && <option value="+">{t('dashboard.new')}…</option>}
              </Select>
            )}
            {editable && !draft && all.length > 0 && <Button variant="outline" onClick={startEdit}><Pencil />{t('dashboard.edit')}</Button>}
            {draft && (
              <>
                <Button variant="outline" onClick={addWidget}><Plus />{t('dashboard.add_widget')}</Button>
                <Button variant="outline" onClick={() => setSettings(true)}><Settings2 />{t('dashboard.settings')}</Button>
                {key !== MAIN && <Button variant="ghost" className="text-danger" onClick={() => setDeleting(true)}><Trash2 />{t('dashboard.delete')}</Button>}
                <span className="mx-1 h-6 w-px bg-border" aria-hidden />
                <Button variant="outline" onClick={() => setDraft(null)}>{t('model.cancel')}</Button>
                <Button disabled={save.isPending} onClick={() => save.mutate(draft)} aria-keyshortcuts={ariaKeys('mod+s')}>{t('model.save')}<Kbd combo="mod+s" inset /></Button>
              </>
            )}
          </div>
        }
      />
      {error && <div className="mb-4"><ErrorNote>{error instanceof ApiError ? error.message : String(error)}</ErrorNote></div>}

      {collections.isLoading || dashboard.isLoading ? (
        <div className="grid grid-cols-12 gap-4">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="col-span-12 h-28 sm:col-span-6 lg:col-span-3" />)}</div>
      ) : all.length === 0 ? (
        <EmptyState icon={Database} title={t('dashboard.empty')} action={editable && <Link to="/model"><Button>{t('model.new')}</Button></Link>} />
      ) : (
        <>
          <VariableBar vars={vars} values={values} all={all} onChange={setValue} onReset={resetValues} changed={changedValues} />
          {!widgets.length ? (
            <EmptyState
              icon={LayoutDashboard}
              title={t('dashboard.no_widgets')}
              action={draft ? <Button onClick={addWidget}><Plus />{t('dashboard.add_widget')}</Button> : editable && <Button variant="outline" onClick={startEdit}><Pencil />{t('dashboard.edit')}</Button>}
            />
          ) : (
            <div className="grid grid-cols-12 gap-4">
              {widgets.map((w, i) => (
                <div key={i} className={cn('min-w-0', span(w.w))}>
                  <Widget
                    def={w}
                    vars={vars}
                    values={values}
                    all={all}
                    toolbar={draft && (
                      <div className="-me-2 flex shrink-0 items-center">
                        <Button variant="ghost" size="icon" className="size-7" disabled={i === 0} onClick={() => move(i, -1)} aria-label={t('dashboard.move_earlier')} title={t('dashboard.move_earlier')}>
                          {rtl ? <ArrowRight /> : <ArrowLeft />}
                        </Button>
                        <Button variant="ghost" size="icon" className="size-7" disabled={i === widgets.length - 1} onClick={() => move(i, 1)} aria-label={t('dashboard.move_later')} title={t('dashboard.move_later')}>
                          {rtl ? <ArrowLeft /> : <ArrowRight />}
                        </Button>
                        <Button variant="ghost" size="icon" className="size-7" onClick={() => setEditing({ index: i, widget: w })} aria-label={t('dashboard.edit_widget')} title={t('dashboard.edit_widget')}><Pencil /></Button>
                        <Button variant="ghost" size="icon" className="size-7" disabled={widgets.length >= 60} onClick={() => edit({ widgets: [...widgets.slice(0, i + 1), structuredClone(w), ...widgets.slice(i + 1)] })} aria-label={t('dashboard.duplicate')} title={t('dashboard.duplicate')}><Copy /></Button>
                        <Button variant="ghost" size="icon" className="size-7 text-danger" onClick={() => edit({ widgets: widgets.filter((_, j) => j !== i) })} aria-label={t('dashboard.remove_widget')} title={t('dashboard.remove_widget')}><Trash2 /></Button>
                      </div>
                    )}
                  />
                </div>
              ))}
            </div>
          )}
        </>
      )}

      {editing && (
        <WidgetEditor
          initial={editing.widget}
          isNew={editing.index === null}
          vars={vars}
          all={all}
          onClose={() => setEditing(null)}
          onSave={(w) => {
            const next = [...widgets]
            if (editing.index === null) next.push(w)
            else next[editing.index] = w
            edit({ widgets: next })
            setEditing(null)
          }}
        />
      )}
      {settings && draft && (
        <SettingsDialog
          initial={draft}
          all={all}
          onClose={() => setSettings(false)}
          onSave={({ name, variables, renamed }) => {
            // Bindings follow renamed variables and go with removed ones.
            const next = draft.widgets.map((w) => {
              if (!w.bind) return w
              const bind: Record<string, string> = {}
              for (const [k, f] of Object.entries(w.bind)) {
                const to = k in renamed ? renamed[k] : k
                if (to) bind[to] = f
              }
              return { ...w, bind }
            })
            setDraft({ ...draft, name, variables, widgets: next })
            setSettings(false)
          }}
        />
      )}
      {creating && <NewDashboard taken={list.map((b) => b.key)} onClose={() => setCreating(false)} onCreated={(k) => { setCreating(false); go(k) }} />}
      <Dialog
        small
        open={deleting}
        onClose={() => setDeleting(false)}
        title={t('dashboard.delete')}
        footer={
          <>
            <Button variant="outline" onClick={() => setDeleting(false)}>{t('model.cancel')}</Button>
            <Button variant="danger" disabled={remove.isPending} onClick={() => remove.mutate()}><Trash2 />{t('dashboard.delete')}</Button>
          </>
        }
      >
        <p className="text-sm">{t('dashboard.delete_confirm', { name: title })}</p>
      </Dialog>
    </>
  )
}

function NewDashboard({ taken, onClose, onCreated }: { taken: string[]; onClose: () => void; onCreated: (key: string) => void }) {
  const { t } = useTranslation()
  const qc = useQueryClient()
  const [ar, setAr] = useState('')
  const [en, setEn] = useState('')
  const [key, setKey] = useState('')
  const [touched, setTouched] = useState(false)
  // The key follows the English name until it is typed.
  const auto = en.trim().toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^[^a-z]+/, '').replace(/_+$/, '').slice(0, 63)
  const k = touched ? key : auto
  const err = !k ? null : !KEY.test(k) ? t('dashboard.key_hint') : taken.includes(k) ? t('dashboard.key_taken') : null
  const create = useMutation({
    mutationFn: () => api.put(`/admin/dashboards/${k}`, { name: Object.fromEntries(Object.entries({ ar, en }).filter(([, v]) => v.trim())), widgets: [] }),
    onSuccess: async () => {
      await qc.invalidateQueries({ queryKey: ['dashboards'] })
      onCreated(k)
    },
  })
  const ready = !!k && !err && !!(ar.trim() || en.trim())
  return (
    <Dialog
      small
      open
      onClose={onClose}
      title={t('dashboard.new')}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>{t('model.cancel')}</Button>
          <Button type="submit" form="new-dashboard" disabled={!ready || create.isPending}>{t('dashboard.create')}</Button>
        </>
      }
    >
      <form id="new-dashboard" className="space-y-4" onSubmit={(e) => { e.preventDefault(); if (ready) create.mutate() }}>
        {create.error && <ErrorNote>{create.error instanceof ApiError ? create.error.message : String(create.error)}</ErrorNote>}
        <FormRow label={t('dashboard.name_ar')}><Input dir="rtl" value={ar} onChange={(e) => setAr(e.target.value)} /></FormRow>
        <FormRow label={t('dashboard.name_en')}><Input dir="ltr" value={en} onChange={(e) => setEn(e.target.value)} /></FormRow>
        <FormRow label={t('dashboard.key')} error={err ?? undefined}>
          <Input dir="ltr" className="font-mono" value={k} onChange={(e) => { setTouched(true); setKey(e.target.value.toLowerCase()) }} />
        </FormRow>
      </form>
    </Dialog>
  )
}

import { Archive, ArchiveRestore, BookmarkPlus, Download, Filter, Inbox, Languages, Pencil, Plus, Search, Settings2, SlidersHorizontal, Trash2, Undo2, Upload } from 'lucide-react'
import { useQuery } from '@tanstack/react-query'
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Link, useNavigate, useParams, useSearchParams } from 'react-router'

import { Button } from '@/components/ui/button'
import { ask } from '@/components/ui/confirm'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Kbd } from '@/components/ui/kbd'
import { Badge, EmptyState, ErrorNote, PageHeader, Skeleton } from '@/components/ui/misc'
import { api, ApiError } from '@/lib/api'
import { collectionLabel, useCollection, useCollections } from '@/lib/schema'
import { useContentLocale } from '@/lib/server-info'
import { notArchived } from '@/lib/kinds'
import { ariaKeys, useShortcut } from '@/lib/shortcuts'
import type { Collection, ListResponse, Row } from '@/lib/types'

import { type Bookmark, type BookmarkView, filterParam, type FilterJson, fromFilter, normalized, sameView, useBookmarkMutations, useBookmarks } from './bookmarks/bookmarks'
import { FilterSheet } from './bookmarks/filter-sheet'
import { SaveViewDialog } from './bookmarks/save-dialog'
import { ImportDialog } from './csv-dialog'
import { TranslationsDialog, translatableText } from './translations-dialog'
import { DeletedSheet } from './deleted-items'
import { CalendarView } from './layouts/calendar-view'
import { ExtensionView } from './layouts/extension-view'
import { KanbanView } from './layouts/kanban-view'
import { MapView } from './layouts/map-view'
import { fits, type Layout, useLayout } from './layouts/layout'
import { LayoutOptions, LayoutSwitcher } from './layouts/layout-options'
import { CardsView, TableView, type ViewProps } from './layouts/paged-views'

export function ItemsPage() {
  const { name = '' } = useParams()
  const { i18n } = useTranslation()
  const locale = i18n.resolvedLanguage ?? 'ar'
  const [params] = useSearchParams()
  const bookmarkId = Number(params.get('bookmark')) || null
  const { data: collection } = useCollection(name)
  const bookmarks = useBookmarks()
  // Bumped to drop unsaved changes to a view.
  const [round, setRound] = useState(0)
  const bookmark = bookmarkId ? bookmarks.data?.find((b) => b.id === bookmarkId && b.collection === name) : undefined

  if (collection?.meta?.singleton) return <SingleItem collection={collection} />
  if (!collection || (bookmarkId !== null && bookmarks.isLoading)) {
    return (
      <>
        <PageHeader title={name} />
        <Card><div className="space-y-2 p-4">{[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-9" />)}</div></Card>
      </>
    )
  }
  return (
    <CollectionPage
      key={`${collection.name}:${bookmark?.id ?? ''}:${round}`}
      collection={collection}
      bookmark={bookmark}
      missing={bookmarkId !== null && !bookmark}
      onDiscard={() => setRound(round + 1)}
      locale={locale}
    />
  )
}

/** A single-item collection opens its item, or the form for it. */
function SingleItem({ collection: c }: { collection: Collection }) {
  const navigate = useNavigate()
  const first = useQuery({
    queryKey: ['items', c.name, 'single'],
    queryFn: () => api.get<ListResponse<Row>>(`/admin/items/${c.name}`, { limit: 1, fields: 'id' }),
  })
  const id = first.data?.data[0]?.id
  useEffect(() => {
    if (first.data) navigate(`/content/${c.name}/${id ?? 'new'}`, { replace: true })
  }, [first.data, id, c.name, navigate])
  if (first.error) return <ErrorNote>{first.error instanceof ApiError ? first.error.message : String(first.error)}</ErrorNote>
  return <Skeleton className="h-96" />
}

/** What a saved view shows, without parts that no longer fit. */
function savedView(c: Collection, b: Bookmark): BookmarkView {
  return normalized({ ...b.view, layout: b.view.layout && fits(c, b.view.layout) ? b.view.layout : undefined })
}

function CollectionPage({ collection: c, bookmark, missing, onDiscard, locale }: {
  collection: Collection
  bookmark?: Bookmark
  missing: boolean
  onDiscard: () => void
  locale: string
}) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  useShortcut('n', () => navigate(`/content/${c.name}/new`))
  const { data: all = [] } = useCollections()
  const contentLocale = useContentLocale()
  const saved = bookmark ? savedView(c, bookmark) : undefined
  const [search, setSearch] = useState(saved?.search ?? '')
  const [sort, setSort] = useState<string[]>(saved?.sort ?? [])
  const [filter, setFilter] = useState<FilterJson | null>(saved?.filter ?? null)
  // On a saved view the layout belongs to the view; elsewhere to this browser.
  const base = useLayout(c)
  const [own, setOwn] = useState<Layout | null>(saved?.layout ?? null)
  const layout = bookmark ? own ?? base.layout : base.layout
  const setLayout = (l: Layout | null) => (bookmark ? setOwn(l) : base.set(l))

  const [importing, setImporting] = useState(false)
  const [translating, setTranslating] = useState(false)
  const [showDeleted, setShowDeleted] = useState(false)
  const [options, setOptions] = useState(false)
  const [filtering, setFiltering] = useState(false)
  const [saving, setSaving] = useState<'new' | 'rename' | null>(null)
  const { update, remove } = useBookmarkMutations()

  const current = normalized({ layout: bookmark ? own ?? undefined : layout, search, sort, filter: filter ?? undefined })
  const dirty = !!saved && !sameView(current, saved)
  // With full-text search and no chosen sort, the server orders by relevance.
  const effectiveSort = sort.join(',') || (search.trim() && c.meta?.search ? '' : c.meta?.sort || c.meta?.sort_field || '-id')
  // Archived items stay out of the list unless asked for.
  const [showArchived, setShowArchived] = useState(false)
  const archive = c.meta?.archive ?? null
  const shownFilter = archive && !showArchived ? (filter ? { _and: [filter, notArchived(archive)] } : notArchived(archive)) : filter
  const conditions = filter ? fromFilter(filter)?.length ?? 1 : 0
  const failed = update.error ?? remove.error

  const props: ViewProps = {
    collection: c, all, locale, contentLocale, search, sort: effectiveSort, filter: shownFilter,
    onSort: (f) => setSort([effectiveSort === f ? `-${f}` : f]),
    onSortTo: (v) => setSort([v]),
    empty: filter || search
      ? <EmptyState icon={Filter} title={t('bookmarks.no_match')} action={<Button variant="outline" onClick={() => { setFilter(null); setSearch('') }}>{t('bookmarks.clear_all')}</Button>} />
      : <EmptyState icon={Inbox} title={t('items.empty')} action={<Link to={`/content/${c.name}/new`}><Button><Plus />{t('content.new_item')}</Button></Link>} />,
  }

  return (
    <>
      <PageHeader
        title={bookmark
          ? (
            <span className="flex items-center gap-2">
              <span className="truncate">{bookmark.name}</span>
              <Badge tone={bookmark.scope === 'personal' ? 'neutral' : 'primary'}>
                {bookmark.scope === 'role' ? `${t('bookmarks.scopes.role')}: ${bookmark.role}` : t(`bookmarks.scopes.${bookmark.scope}`)}
              </Badge>
            </span>
          )
          : collectionLabel(c, locale)}
        description={bookmark
          ? <Link to={`/content/${c.name}`} className="text-xs text-muted-foreground hover:text-foreground">{collectionLabel(c, locale)}</Link>
          : <span dir="ltr" className="font-mono text-xs">GET /api/v1/items/{c.name}</span>}
        actions={
          <>
            <Link to={`/model/${c.name}`}><Button variant="outline" size="icon" aria-label={t('model.settings')}><Settings2 /></Button></Link>
            <Button variant="outline" onClick={() => void api.download(`/admin/items/${c.name}/export`, { search, filter: filterParam(filter) }, `${c.name}.csv`)}>
              <Download />{t('csv.export')}
            </Button>
            <Button variant="outline" onClick={() => setImporting(true)}><Upload />{t('csv.import')}</Button>
            {translatableText(c).length > 0 && (
              <Button variant="outline" onClick={() => setTranslating(true)}><Languages />{t('translations.open')}</Button>
            )}
            <Button variant="outline" size="icon" aria-label={t('deleted.title')} title={t('deleted.title')} onClick={() => setShowDeleted(true)}><ArchiveRestore /></Button>
            <Button onClick={() => navigate(`/content/${c.name}/new`)} aria-keyshortcuts={ariaKeys('n')}>
              <Plus />{t('content.new_item')}<Kbd combo="n" inset />
            </Button>
          </>
        }
      />
      {missing && <div className="mb-4"><ErrorNote>{t('bookmarks.missing')}</ErrorNote></div>}
      {failed && <div className="mb-4"><ErrorNote>{failed instanceof ApiError ? failed.message : String(failed)}</ErrorNote></div>}
      <Card>
        <div className="flex flex-wrap items-center gap-2 border-b p-3">
          <div className="relative w-full max-w-xs">
            <Search className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input className="ps-9" placeholder={t('content.search')} value={search} onChange={(e) => setSearch(e.target.value)} />
          </div>
          <Button variant="outline" onClick={() => setFiltering(true)} className={conditions ? 'border-primary text-primary' : undefined}>
            <Filter />{t('bookmarks.filter')}
            {conditions > 0 && <span className="rounded-full bg-primary px-1.5 text-[11px] text-primary-foreground tabular-nums">{conditions}</span>}
          </Button>
          {archive && (
            <Button variant="outline" aria-pressed={showArchived} onClick={() => setShowArchived(!showArchived)} className={showArchived ? 'border-primary text-primary' : undefined}>
              <Archive />{t('kinds.show_archived')}
            </Button>
          )}
          <div className="ms-auto flex flex-wrap items-center gap-2">
            {dirty && <span className="text-xs text-muted-foreground">{t('bookmarks.unsaved')}</span>}
            {dirty && <Button variant="ghost" size="sm" onClick={onDiscard}><Undo2 />{t('bookmarks.discard')}</Button>}
            {dirty && bookmark?.can_manage && (
              <Button size="sm" disabled={update.isPending} onClick={() => update.mutate({ id: bookmark.id, view: current })}>{t('bookmarks.save_changes')}</Button>
            )}
            {bookmark?.can_manage && (
              <>
                <Button variant="ghost" size="icon" aria-label={t('bookmarks.rename')} title={t('bookmarks.rename')} onClick={() => setSaving('rename')}><Pencil /></Button>
                <Button
                  variant="ghost" size="icon" aria-label={t('bookmarks.delete')} title={t('bookmarks.delete')}
                  onClick={() => void ask(t('bookmarks.delete_confirm', { name: bookmark.name }), { danger: true, action: t('common.delete') }).then((ok) => ok && remove.mutate(bookmark.id, { onSuccess: () => navigate(`/content/${c.name}`) }))}
                ><Trash2 /></Button>
              </>
            )}
            <Button variant="outline" size="icon" aria-label={t('bookmarks.save_new')} title={t('bookmarks.save_new')} onClick={() => setSaving('new')}><BookmarkPlus /></Button>
            <LayoutSwitcher collection={c} layout={layout} onChange={setLayout} />
            <Button variant="outline" size="icon" aria-label={t('layouts.options')} onClick={() => setOptions(true)}><SlidersHorizontal /></Button>
          </div>
        </div>
        {layout.type === 'table' && <TableView {...props} columns={layout.columns} onColumns={(columns) => setLayout({ type: 'table', columns })} />}
        {layout.type === 'cards' && <CardsView {...props} title={layout.title} subtitle={layout.subtitle} image={layout.image} />}
        {layout.type === 'kanban' && <KanbanView {...props} group={layout.group} title={layout.title} />}
        {layout.type === 'calendar' && <CalendarView {...props} start={layout.start} end={layout.end} title={layout.title} />}
        {layout.type === 'map' && <MapView {...props} field={layout.field} title={layout.title} />}
        {layout.type === 'extension' && <ExtensionView {...props} extension={layout.extension} options={layout.options} />}
      </Card>
      <LayoutOptions
        open={options} onClose={() => setOptions(false)} collection={c} layout={layout}
        custom={bookmark ? own !== null : base.custom}
        onChange={setLayout} onReset={() => setLayout(null)} locale={locale}
      />
      <FilterSheet open={filtering} onClose={() => setFiltering(false)} collection={c} filter={filter} onApply={setFilter} locale={locale} />
      {saving && (
        <SaveViewDialog
          open onClose={() => setSaving(null)} collection={c.name}
          view={normalized({ layout, search, sort, filter: filter ?? undefined })}
          editing={saving === 'rename' ? bookmark : undefined}
          onSaved={(b) => { if (saving === 'new') navigate(`/content/${c.name}?bookmark=${b.id}`) }}
        />
      )}
      <ImportDialog collection={c.name} open={importing} onClose={() => setImporting(false)} />
      {translating && <TranslationsDialog collection={c} open onClose={() => setTranslating(false)} />}
      {showDeleted && <DeletedSheet collection={c} open onClose={() => setShowDeleted(false)} />}
    </>
  )
}

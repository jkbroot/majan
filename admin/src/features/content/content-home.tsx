import { Database, FileText } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Link } from 'react-router'

import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { EmptyState, PageHeader, Skeleton } from '@/components/ui/misc'
import { collectionLabel, useCollections } from '@/lib/schema'

export function ContentHome() {
  const { t, i18n } = useTranslation()
  const { data, isLoading } = useCollections()
  const locale = i18n.resolvedLanguage ?? 'ar'
  return (
    <>
      <PageHeader title={t('content.title')} description={t('content.subtitle')} />
      {isLoading ? (
        <Skeleton className="h-40" />
      ) : !data?.length ? (
        <EmptyState icon={Database} title={t('model.empty')} action={<Link to="/model"><Button>{t('model.new')}</Button></Link>} />
      ) : (
        <Card>
          <ul className="divide-y">
            {data.filter((c) => !c.meta?.hidden).map((c) => (
              <li key={c.name}>
                <Link to={`/content/${c.name}`} className="flex items-center gap-3 px-4 py-3 hover:bg-muted/40">
                  <span className="grid size-8 place-items-center rounded-md bg-accent text-accent-foreground"><FileText className="size-4" /></span>
                  <span className="flex-1 font-medium">{collectionLabel(c, locale)}</span>
                  <span dir="ltr" className="font-mono text-xs text-muted-foreground">{c.name}</span>
                </Link>
              </li>
            ))}
          </ul>
        </Card>
      )}
    </>
  )
}

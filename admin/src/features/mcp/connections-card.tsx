// The apps connected to the MCP server through OAuth, with a disconnect.
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { PlugZap, Unplug } from 'lucide-react'
import { useTranslation } from 'react-i18next'

import { Button } from '@/components/ui/button'
import { Card, CardBody, CardHeader } from '@/components/ui/card'
import { Badge } from '@/components/ui/misc'
import { api } from '@/lib/api'
import { useAuth } from '@/providers/auth'

interface Connection {
  id: number
  client_id: string
  client_name: string
  scope: string
  admin_id: number
  admin_email: string
  tenant_slug: string | null
  created_at: string
  last_used_at: string | null
}

export function McpConnectionsCard() {
  const { t, i18n } = useTranslation()
  const { admin } = useAuth()
  const qc = useQueryClient()
  const list = useQuery({
    queryKey: ['mcp-connections'],
    queryFn: () => api.get<{ data: Connection[]; enabled: boolean }>('/admin/mcp/connections'),
  })
  const drop = useMutation({
    mutationFn: (id: number) => api.delete(`/admin/mcp/connections/${id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['mcp-connections'] }),
  })
  const fmt = new Intl.DateTimeFormat(i18n.resolvedLanguage, { dateStyle: 'medium', timeStyle: 'short' })
  const rows = list.data?.data ?? []
  if (!list.data || (!list.data.enabled && !rows.length)) return null

  return (
    <Card className="mt-6 max-w-2xl">
      <CardHeader
        title={<span className="flex items-center gap-2"><PlugZap className="size-4" />{t('mcp_connect.connections')}</span>}
        description={t('mcp_connect.connections_hint')}
      />
      <CardBody>
        {!rows.length ? <p className="text-sm text-muted-foreground">{t('mcp_connect.none')}</p> : (
          <ul className="divide-y">
            {rows.map((c) => (
              <li key={c.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-3 text-sm">
                <span className="font-medium">{c.client_name}</span>
                <Badge tone={c.scope.includes('mcp:write') ? 'warning' : 'neutral'}>{c.scope.includes('mcp:write') ? t('mcp_connect.read_write') : t('mcp_connect.read_only')}</Badge>
                {c.tenant_slug && <Badge dir="ltr">{c.tenant_slug}</Badge>}
                {c.admin_id !== admin?.id && <span dir="ltr" className="text-xs text-muted-foreground">{c.admin_email}</span>}
                <span className="ms-auto text-xs text-muted-foreground">
                  {c.last_used_at ? t('endpoints.last_used', { date: fmt.format(new Date(c.last_used_at)) }) : t('endpoints.never_used')}
                </span>
                <Button variant="ghost" size="sm" disabled={drop.isPending} onClick={() => confirm(t('mcp_connect.disconnect_confirm', { name: c.client_name })) && drop.mutate(c.id)}>
                  <Unplug />{t('mcp_connect.disconnect')}
                </Button>
              </li>
            ))}
          </ul>
        )}
      </CardBody>
    </Card>
  )
}

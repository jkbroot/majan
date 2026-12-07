import type { LucideIcon } from 'lucide-react'
import { AppWindow, BookOpen, Building2, Database, FileText, FolderOpen, Gauge, KeyRound, LayoutPanelLeft, LayoutTemplate, PlugZap, Puzzle, ScrollText, Settings, Store, Users, Workflow } from 'lucide-react'

export type ModuleId = 'dashboard' | 'content' | 'files' | 'model' | 'flows' | 'endpoints' | 'panels' | 'plugins' | 'templates' | 'access' | 'sign_in_apps' | 'api_docs' | 'tenants' | 'logs' | 'settings' | 'users' | 'workspace'

export type Audience = 'everyone' | 'admins' | 'tenant_admins' | 'builders' | 'platform'

export interface Module {
  id: ModuleId
  to: string
  icon: LucideIcon
  /** Rail section: everyday work, building the backend, or the platform. */
  group: 'work' | 'build' | 'platform'
  /**
   * Who sees it: `everyone` (policies decide what is inside), `admins`
   * (super admins, platform or tenant: they manage their own accounts), or
   * `tenant_admins` (super admins of a tenant: their own workspace), or
   * `builders` (platform super admins, and tenant admins where each tenant
   * has its own schema: they build on their own tenant), or
   * `platform` (platform super admins only: the backend itself).
   */
  audience: Audience
  /** Has a list for the contextual sidebar; modules without one get no sidebar. */
  nav?: boolean
}

export const MODULES: Module[] = [
  { id: 'dashboard', to: '/', icon: Gauge, group: 'work', audience: 'everyone' },
  { id: 'content', nav: true, to: '/content', icon: FileText, group: 'work', audience: 'everyone' },
  { id: 'files', to: '/library', icon: FolderOpen, group: 'work', audience: 'everyone' },
  { id: 'users', to: '/users', icon: Users, group: 'work', audience: 'admins' },
  { id: 'workspace', to: '/workspace', icon: Store, group: 'work', audience: 'tenant_admins' },
  { id: 'model', nav: true, to: '/model', icon: Database, group: 'build', audience: 'platform' },
  { id: 'flows', nav: true, to: '/flows', icon: Workflow, group: 'build', audience: 'builders' },
  { id: 'endpoints', to: '/endpoints', icon: PlugZap, group: 'build', audience: 'platform' },
  { id: 'panels', to: '/panels', icon: LayoutPanelLeft, group: 'build', audience: 'platform' },
  { id: 'plugins', to: '/plugins', icon: Puzzle, group: 'build', audience: 'platform' },
  { id: 'templates', to: '/templates', icon: LayoutTemplate, group: 'build', audience: 'platform' },
  { id: 'access', to: '/access', icon: KeyRound, group: 'platform', audience: 'platform' },
  { id: 'sign_in_apps', to: '/sign-in-apps', icon: AppWindow, group: 'platform', audience: 'platform' },
  { id: 'api_docs', to: '/api-docs', icon: BookOpen, group: 'platform', audience: 'platform' },
  { id: 'tenants', to: '/tenants', icon: Building2, group: 'platform', audience: 'platform' },
  { id: 'logs', to: '/logs', icon: ScrollText, group: 'platform', audience: 'platform' },
  { id: 'settings', to: '/settings', icon: Settings, group: 'platform', audience: 'platform' },
]

/** Whether an account sees a module. */
export function mayOpen(audience: Audience, who: { platform: boolean; superAdmin: boolean; perSchema?: boolean }): boolean {
  if (audience === 'everyone') return true
  if (audience === 'builders') return who.platform || (who.superAdmin && !!who.perSchema)
  if (audience === 'admins') return who.superAdmin
  if (audience === 'tenant_admins') return who.superAdmin && !who.platform
  return who.platform
}

/** The module a path belongs to. */
export function moduleOf(path: string): Module {
  if (path === '/') return MODULES[0]
  return MODULES.find((m) => m.to !== '/' && (path === m.to || path.startsWith(`${m.to}/`))) ?? MODULES[0]
}

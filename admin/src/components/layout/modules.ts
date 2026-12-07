import type { LucideIcon } from 'lucide-react'
import { AppWindow, BookOpen, Building2, Database, FileText, FolderOpen, Gauge, KeyRound, LayoutPanelLeft, LayoutTemplate, PlugZap, Puzzle, ScrollText, Settings, Workflow } from 'lucide-react'

export type ModuleId = 'dashboard' | 'content' | 'files' | 'model' | 'flows' | 'endpoints' | 'panels' | 'plugins' | 'templates' | 'access' | 'sign_in_apps' | 'api_docs' | 'tenants' | 'logs' | 'settings'

export interface Module {
  id: ModuleId
  to: string
  icon: LucideIcon
  /** Rail section: everyday work, building the backend, or the platform. */
  group: 'work' | 'build' | 'platform'
  /** Shown only to platform super admins (no tenant). */
  platformOnly?: boolean
  /** Has a list for the contextual sidebar; modules without one get no sidebar. */
  nav?: boolean
}

export const MODULES: Module[] = [
  { id: 'dashboard', to: '/', icon: Gauge, group: 'work' },
  { id: 'content', nav: true, to: '/content', icon: FileText, group: 'work' },
  { id: 'files', to: '/library', icon: FolderOpen, group: 'work' },
  { id: 'model', nav: true, to: '/model', icon: Database, group: 'build' },
  { id: 'flows', nav: true, to: '/flows', icon: Workflow, group: 'build' },
  { id: 'endpoints', to: '/endpoints', icon: PlugZap, group: 'build' },
  { id: 'panels', to: '/panels', icon: LayoutPanelLeft, group: 'build', platformOnly: true },
  { id: 'plugins', to: '/plugins', icon: Puzzle, group: 'build', platformOnly: true },
  { id: 'templates', to: '/templates', icon: LayoutTemplate, group: 'build', platformOnly: true },
  { id: 'access', to: '/access', icon: KeyRound, group: 'platform' },
  { id: 'sign_in_apps', to: '/sign-in-apps', icon: AppWindow, group: 'platform', platformOnly: true },
  { id: 'api_docs', to: '/api-docs', icon: BookOpen, group: 'platform' },
  { id: 'tenants', to: '/tenants', icon: Building2, group: 'platform' },
  { id: 'logs', to: '/logs', icon: ScrollText, group: 'platform', platformOnly: true },
  { id: 'settings', to: '/settings', icon: Settings, group: 'platform', platformOnly: true },
]

/** The module a path belongs to. */
export function moduleOf(path: string): Module {
  if (path === '/') return MODULES[0]
  return MODULES.find((m) => m.to !== '/' && (path === m.to || path.startsWith(`${m.to}/`))) ?? MODULES[0]
}

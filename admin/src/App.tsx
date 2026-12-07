import { lazy, Suspense } from 'react'
import { createBrowserRouter, Navigate, Outlet, RouterProvider } from 'react-router'

import { AppShell } from '@/components/layout/app-shell'
import { LoginPage } from '@/features/auth/login-page'
import { ContentHome } from '@/features/content/content-home'
import { ItemPage } from '@/features/content/item-page'
import { ItemsPage } from '@/features/content/items-page'
import { AccessPage } from '@/features/access/access-page'
import { AccountPage } from '@/features/account/account-page'
import { EndpointsPage } from '@/features/endpoints/endpoints-page'
import { FlowPage } from '@/features/flows/flow-page'
import { FlowsPage } from '@/features/flows/flows-page'
import { ApiDocsPage } from '@/features/api/api-docs-page'
import { LibraryPage } from '@/features/files/library-page'
import { ModelListPage } from '@/features/model/model-list-page'
import { SchemaEditorPage } from '@/features/model/schema-editor-page'
import { SchemaSyncPage } from '@/features/model/schema-sync-page'
import { AdoptPage } from '@/features/model/adopt-page'
import { BranchesPage } from '@/features/model/branches-page'
import { PluginsPage } from '@/features/plugins/plugins-page'
import { ExtensionModulePage } from '@/features/extensions/module-page'
import { SettingsPage } from '@/features/settings/settings-page'
import { TemplatesPage } from '@/features/templates/templates-page'
import { SignInAppsPage } from '@/features/oidc/sign-in-apps-page'
import { TenantsPage } from '@/features/tenants/tenants-page'
import { LogsPage } from '@/features/logs/logs-page'
import { useIsPlatformAdmin } from '@/features/tenants/use-tenants'
import { UsersPage } from '@/features/users/users-page'
import { WorkspacePage } from '@/features/workspace/workspace-page'
import { ConnectPage } from '@/features/mcp/connect-page'
import { SharedPage } from '@/features/content/shared-page'
import { useAuth } from '@/providers/auth'

// Charts are heavy: load the dashboard on demand.
const DashboardPage = lazy(() => import('@/features/dashboard/dashboard-page').then((m) => ({ default: m.DashboardPage })))

// The panel builder previews widgets with charts too.
const PanelsPage = lazy(() => import('@/features/panels/builder/panels-page').then((m) => ({ default: m.PanelsPage })))
const PanelEditorPage = lazy(() => import('@/features/panels/builder/panels-page').then((m) => ({ default: m.PanelEditorPage })))

const router = createBrowserRouter([
  // Consent for MCP clients: outside the shell, like a sign-in page.
  { path: 'mcp/connect', element: <ConnectPage /> },
  {
    element: <AppShell />,
    children: [
      { index: true, element: <Suspense fallback={null}><DashboardPage /></Suspense> },
      { path: 'content', element: <ContentHome /> },
      { path: 'content/:name', element: <ItemsPage /> },
      { path: 'content/:name/:id', element: <ItemPage /> },
      { path: 'library', element: <LibraryPage /> },
      { path: 'account', element: <AccountPage /> },
      { path: 'users', element: <UsersPage /> },
      { path: 'workspace', element: <WorkspacePage /> },
      // Platform admins build base flows; tenant admins their own (the server decides).
      { path: 'flows', element: <FlowsPage /> },
      { path: 'flows/:key', element: <FlowPage />, handle: { bleed: true } },
      // The backend itself: platform super admins only (the server refuses the rest too).
      {
        element: <PlatformOnly />,
        children: [
          { path: 'access', element: <AccessPage /> },
          { path: 'endpoints', element: <EndpointsPage /> },
          { path: 'api-docs', element: <ApiDocsPage /> },
          { path: 'tenants', element: <TenantsPage /> },
          { path: 'sign-in-apps', element: <SignInAppsPage /> },
          { path: 'panels', element: <Suspense fallback={null}><PanelsPage /></Suspense> },
          { path: 'panels/:key', element: <Suspense fallback={null}><PanelEditorPage /></Suspense> },
          { path: 'plugins', element: <PluginsPage /> },
          { path: 'templates', element: <TemplatesPage /> },
          { path: 'settings', element: <SettingsPage /> },
          { path: 'logs', element: <LogsPage /> },
          { path: 'model', element: <ModelListPage /> },
          { path: 'model/~sync', element: <SchemaSyncPage /> },
          { path: 'model/~adopt', element: <AdoptPage /> },
          { path: 'model/~branches', element: <BranchesPage /> },
          { path: 'model/:name', element: <SchemaEditorPage /> },
        ],
      },
      // Modules from plugins, each in a sandboxed frame.
      { path: 'x/:plugin/:name/*', element: <ExtensionModulePage />, handle: { bleed: true } },
      { path: '*', element: <Navigate to="/" replace /> },
    ],
  },
])

export function App() {
  // A public share link opens without signing in.
  if (window.location.pathname === `${import.meta.env.BASE_URL}share`) return <SharedPage />
  return <Panel />
}

/** Sends tenant accounts back home from platform pages. */
function PlatformOnly() {
  return useIsPlatformAdmin() ? <Outlet /> : <Navigate to="/" replace />
}

function Panel() {
  const { admin, loading } = useAuth()
  if (loading) return <div className="grid min-h-dvh place-items-center text-sm text-muted-foreground">…</div>
  if (!admin) return <LoginPage />
  return <RouterProvider router={router} />
}

import '@/index.css'
import '@/i18n'

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'

import { configureApi } from '@/lib/api'
import { PreferencesProvider } from '@/providers/preferences'

import { App } from './app'
import { AppAuthProvider } from './auth'

// The panel's session lives under its own keys, apart from the admin's.
configureApi({ storagePrefix: 'majan.app' })

const queryClient = new QueryClient({
  defaultOptions: { queries: { refetchOnWindowFocus: false, retry: 1 } },
})

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <PreferencesProvider>
        <AppAuthProvider>
          <App />
        </AppAuthProvider>
      </PreferencesProvider>
    </QueryClientProvider>
  </StrictMode>,
)

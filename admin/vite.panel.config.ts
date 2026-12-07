// The app panel: a second front end built from this package so it shares the
// admin's components, design tokens and one copy of React. Served under /app/.
import tailwindcss from '@tailwindcss/vite'
import react from '@vitejs/plugin-react'
import { fileURLToPath } from 'node:url'
import { defineConfig, type Plugin } from 'vite'

import { proxy } from './vite.proxy'

/** In development, every /app/... page gets the panel's index.html (the router takes it from there). */
function spaFallback(): Plugin {
  return {
    name: 'majan-app-fallback',
    configureServer(server) {
      server.middlewares.use((req, _res, next) => {
        const url = req.url ?? ''
        if (req.method === 'GET' && url.startsWith('/app') && !url.includes('.') && !url.startsWith('/app/@') && (req.headers.accept ?? '').includes('text/html')) {
          req.url = '/app/index.html'
        }
        next()
      })
    },
  }
}

export default defineConfig({
  root: fileURLToPath(new URL('./panel', import.meta.url)),
  base: '/app/',
  publicDir: fileURLToPath(new URL('./public', import.meta.url)),
  plugins: [react(), tailwindcss(), spaFallback()],
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  server: {
    port: 5176,
    proxy,
  },
  build: {
    outDir: fileURLToPath(new URL('./dist/app', import.meta.url)),
    emptyOutDir: true,
    sourcemap: false,
    chunkSizeWarningLimit: 900,
  },
})

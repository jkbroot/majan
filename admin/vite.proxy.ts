// The dev servers proxy the API so the panels and the API share one origin.
// MAJAN_API points them at another server (for example http://127.0.0.1:8100);
// it is then called with the Host the server trusts.
const api = process.env.MAJAN_API
const to = api ? { target: api, headers: { host: 'localhost:8080' } } : { target: 'http://localhost:8000' }

// `ws: true` forwards WebSocket upgrades (`/api/v1/ws`, `/api/v1/admin/ws`).
export const proxy = { '/api/': { ...to, ws: true }, '/storage/': to, '/files/': to }

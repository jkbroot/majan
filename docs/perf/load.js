// Load test for an Majan server (k6). Creates `perf_items` with ROWS rows,
// then runs reads and writes in parallel scenarios and checks latency.
//
//   docker run --rm --network majan_default -v "$PWD/docs/perf:/perf" \
//     -e BASE=http://server:8000 -e HOST=localhost:8080 \
//     -e MAJAN_ADMIN_EMAIL=... -e MAJAN_ADMIN_PASSWORD=... grafana/k6 run /perf/load.js
//
// All virtual users share one address, so run the server under test with a
// high MAJAN_API_RATE_PER_MINUTE. Routes with their own per-minute throttle
// (GraphQL, MCP, sign-in) run below it.
import http from 'k6/http'
import { check, fail } from 'k6'

const BASE = (__ENV.BASE || 'http://localhost:8080') + '/api/v1'
const HOST = __ENV.HOST || ''
const ROWS = Number(__ENV.ROWS || 10000)
const VUS = Number(__ENV.VUS || 50)
const DURATION = __ENV.DURATION || '30s'

export const options = {
  setupTimeout: '5m',
  scenarios: {
    list_filtered: { executor: 'constant-vus', vus: VUS, duration: DURATION, exec: 'listFiltered' },
    get_by_id: { executor: 'constant-vus', vus: VUS, duration: DURATION, exec: 'getById', startTime: DURATION },
    search: { executor: 'constant-vus', vus: Math.ceil(VUS / 2), duration: DURATION, exec: 'search', startTime: `${2 * parseInt(DURATION)}s` },
    create: { executor: 'constant-vus', vus: Math.ceil(VUS / 2), duration: DURATION, exec: 'create', startTime: `${3 * parseInt(DURATION)}s` },
    mixed_public: { executor: 'constant-vus', vus: VUS, duration: DURATION, exec: 'publicList', startTime: `${4 * parseInt(DURATION)}s` },
    graphql: { executor: 'constant-arrival-rate', rate: 4, timeUnit: '1s', duration: DURATION, preAllocatedVUs: 4, exec: 'graphql', startTime: `${4 * parseInt(DURATION)}s` },
  },
  thresholds: {
    http_req_failed: ['rate<0.01'],
    'http_req_duration{scenario:list_filtered}': ['p(95)<300'],
    'http_req_duration{scenario:get_by_id}': ['p(95)<150'],
    'http_req_duration{scenario:search}': ['p(95)<500'],
    'http_req_duration{scenario:create}': ['p(95)<300'],
    'http_req_duration{scenario:mixed_public}': ['p(95)<300'],
    // GraphQL builds its schema per request and runs during the public burst.
    'http_req_duration{scenario:graphql}': ['p(95)<500'],
  },
}

function headers(token) {
  const h = { 'Content-Type': 'application/json', Accept: 'application/json' }
  if (HOST) h.Host = HOST
  if (token) h.Authorization = `Bearer ${token}`
  return { headers: h }
}

export function setup() {
  const login = http.post(`${BASE}/admin/auth/login`, JSON.stringify({ email: __ENV.MAJAN_ADMIN_EMAIL, password: __ENV.MAJAN_ADMIN_PASSWORD }), headers())
  if (login.status !== 200) fail(`admin login: ${login.status}`)
  const token = login.json('token')
  http.del(`${BASE}/admin/collections/perf_items`, null, headers(token))
  const made = http.post(`${BASE}/admin/collections`, JSON.stringify({
    name: 'perf_items',
    fields: [
      { name: 'title', type: 'string' },
      { name: 'price', type: 'integer' },
      { name: 'status', type: 'string' },
      { name: 'notes', type: 'text', nullable: true },
    ],
  }), headers(token))
  if (made.status !== 201 && made.status !== 200) fail(`collection: ${made.status} ${made.body}`)
  // Seed through the CSV import in batches (one request per 1000 rows).
  for (let start = 0; start < ROWS; start += 1000) {
    let csv = 'title,price,status,notes\n'
    for (let i = start; i < Math.min(start + 1000, ROWS); i++) csv += `Item ${i},${i % 1000},${i % 3 ? 'published' : 'draft'},note number ${i}\n`
    const h = headers(token)
    h.headers['Content-Type'] = 'multipart/form-data; boundary=perfb'
    const body = `--perfb\r\nContent-Disposition: form-data; name="file"; filename="rows.csv"\r\nContent-Type: text/csv\r\n\r\n${csv}\r\n--perfb--\r\n`
    const res = http.post(`${BASE}/admin/items/perf_items/import`, body, h)
    if (res.status >= 300) fail(`import: ${res.status} ${res.body}`)
  }
  // Anonymous callers may read published rows (the public role).
  const pol = http.put(`${BASE}/admin/access/policies/perf_public`, JSON.stringify({
    name: 'perf public', roles: [{ scope: 'app', name: 'public' }],
    rules: [{ collection: 'perf_items', action: 'read', fields: ['id', 'title', 'price'], filter: { status: { _eq: 'published' } } }],
  }), headers(token))
  if (pol.status !== 204) fail(`policy: ${pol.status} ${pol.body}`)
  const ids = http.get(`${BASE}/admin/items/perf_items?fields=id&limit=500`, headers(token)).json('data').map((r) => r.id)
  return { token, ids }
}

export function listFiltered(d) {
  const min = Math.floor(Math.random() * 900)
  const filter = encodeURIComponent(JSON.stringify({ price: { _gt: min }, status: { _eq: 'published' } }))
  const r = http.get(`${BASE}/admin/items/perf_items?filter=${filter}&sort=-price&limit=50&fields=id,title,price`, headers(d.token))
  check(r, { 'list 200': (x) => x.status === 200 })
}

export function getById(d) {
  const id = d.ids[Math.floor(Math.random() * d.ids.length)]
  const r = http.get(`${BASE}/admin/items/perf_items/${id}`, headers(d.token))
  check(r, { 'get 200': (x) => x.status === 200 })
}

export function search(d) {
  const r = http.get(`${BASE}/admin/items/perf_items?search=number%20${Math.floor(Math.random() * 9999)}&limit=20`, headers(d.token))
  check(r, { 'search 200': (x) => x.status === 200 })
}

export function create(d) {
  const r = http.post(`${BASE}/admin/items/perf_items`, JSON.stringify({ title: 'load', price: 1, status: 'draft' }), headers(d.token))
  check(r, { 'create 201': (x) => x.status === 201 })
}

export function publicList() {
  const r = http.get(`${BASE}/items/perf_items?limit=20&sort=-price`, headers())
  check(r, { 'public 200': (x) => x.status === 200 })
}

export function graphql(d) {
  const q = '{ perf_items(limit: 20, sort: ["-price"], filter: {status: {_eq: "published"}}) { id title price } }'
  const r = http.post(`${BASE}/admin/graphql`, JSON.stringify({ query: q }), headers(d.token))
  check(r, { 'graphql ok': (x) => x.status === 200 && !x.json('errors') })
}

export function teardown(d) {
  http.del(`${BASE}/admin/access/policies/perf_public`, null, headers(d.token))
  http.del(`${BASE}/admin/collections/perf_items`, null, headers(d.token))
}

/// <reference path="../../../types/majan-panel.d.ts" />
// Module: item counts for the collections the plugin may read.
// plugin.js prepends `var STATS_CONFIG = {read, fallback}` (its access.read
// and a configured list). With "*" the module asks GET /admin/collections,
// which the bridge may refuse; then it counts the configured list instead.
;(function () {
  'use strict'

  /** @type {{read: string[], fallback: string[]}} */
  var config = /** @type {any} */ (window).STATS_CONFIG || { read: ['*'], fallback: [] }
  var PARALLEL = 4
  var TEXT = {
    ar: { title: 'إحصاءات المحتوى', total: 'إجمالي العناصر', refresh: 'تحديث', loading: 'جارٍ العدّ…', denied: 'غير مسموح', failed: 'تعذّر العدّ', none: 'لا توجد مجموعات للعدّ.', fallback: 'قائمة المجموعات غير مسموحة لهذه الإضافة، فتُعرض المجموعات المضبوطة فيها.', updated: 'آخر تحديث' },
    en: { title: 'Content stats', total: 'Total items', refresh: 'Refresh', loading: 'Counting…', denied: 'Not allowed', failed: 'Could not count', none: 'No collections to count.', fallback: 'Showing the list configured in the plugin; it may not list collections.', updated: 'Updated' },
  }

  var style = document.createElement('style')
  style.textContent = [
    'html,body{margin:0;background:var(--majan-bg);color:var(--majan-fg);font:14px/1.5 system-ui,-apple-system,"Segoe UI",Tahoma,sans-serif}',
    '.wrap{padding:20px;max-width:1100px}',
    'header{display:flex;align-items:center;gap:12px;flex-wrap:wrap;margin-bottom:16px}',
    'h1{font-size:20px;margin:0;flex:1}',
    '.meta{color:var(--majan-muted);font-size:12px}',
    'button{font:inherit;color:var(--majan-fg);background:transparent;border:1px solid var(--majan-border);border-radius:8px;padding:6px 14px;cursor:pointer}',
    'button:hover{border-color:var(--majan-primary)}',
    'button:focus-visible,.card:focus-visible{outline:2px solid var(--majan-primary);outline-offset:2px}',
    '.summary{border:1px solid var(--majan-border);border-radius:12px;padding:16px;margin-bottom:16px;display:flex;align-items:baseline;gap:12px}',
    '.summary strong{font-size:28px;color:var(--majan-primary);font-variant-numeric:tabular-nums}',
    '.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(180px,1fr));gap:12px}',
    '.card{all:unset;box-sizing:border-box;cursor:pointer;border:1px solid var(--majan-border);border-radius:12px;padding:14px;display:flex;flex-direction:column;gap:4px}',
    '.card:hover{border-color:var(--majan-primary)}',
    '.name{color:var(--majan-muted);font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}',
    '.count{font-size:24px;font-weight:600;font-variant-numeric:tabular-nums}',
    '.count.off{font-size:14px;font-weight:400;color:var(--majan-muted)}',
    '.bar{height:4px;border-radius:2px;background:var(--majan-border);overflow:hidden}',
    '.bar span{display:block;height:100%;background:var(--majan-primary)}',
    '.note{color:var(--majan-muted);font-size:13px;margin:0 0 12px}',
  ].join('\n')
  document.head.appendChild(style)

  var wrap = document.createElement('div')
  wrap.className = 'wrap'
  document.body.appendChild(wrap)

  /** @type {Majan.ModuleContext | null} */
  var ctx = null
  /** @type {{name: string, labels: Record<string, string>, count: number | null, status: string}[]} */
  var rows = []
  var usedFallback = false
  var busy = false
  var updatedAt = null

  function text() {
    return TEXT[(ctx && ctx.locale) || 'en'] || TEXT.en
  }

  function el(tag, cls, content) {
    var n = document.createElement(tag)
    if (cls) n.className = cls
    if (content !== undefined) n.textContent = content
    return n
  }

  function number(n) {
    return new Intl.NumberFormat(ctx && ctx.locale === 'ar' ? 'ar' : 'en').format(n)
  }

  function render() {
    var t = text()
    wrap.textContent = ''
    var header = el('header')
    header.appendChild(el('h1', '', t.title))
    if (updatedAt) header.appendChild(el('span', 'meta', t.updated + ' ' + new Intl.DateTimeFormat(ctx.locale, { timeStyle: 'short' }).format(updatedAt)))
    var refresh = el('button', '', busy ? t.loading : t.refresh)
    refresh.disabled = busy
    refresh.addEventListener('click', load)
    header.appendChild(refresh)
    wrap.appendChild(header)

    if (usedFallback) wrap.appendChild(el('p', 'note', t.fallback))
    if (!busy && rows.length === 0) return void wrap.appendChild(el('p', 'note', t.none))

    var counted = rows.filter(function (r) { return r.count !== null })
    var sum = counted.reduce(function (a, r) { return a + /** @type {number} */ (r.count) }, 0)
    var max = counted.reduce(function (a, r) { return Math.max(a, /** @type {number} */ (r.count)) }, 0)
    var summary = el('div', 'summary')
    summary.appendChild(el('strong', '', number(sum)))
    summary.appendChild(el('span', 'meta', t.total))
    wrap.appendChild(summary)

    var grid = el('div', 'grid')
    rows.forEach(function (r) {
      var card = el('button', 'card')
      card.type = 'button'
      var name = r.labels[ctx.locale] || r.labels.en || r.labels.ar || r.name
      card.appendChild(el('span', 'name', name))
      if (r.count === null) {
        card.appendChild(el('span', 'count off', r.status === 'loading' ? t.loading : r.status === 'denied' ? t.denied : t.failed))
      } else {
        card.appendChild(el('span', 'count', number(r.count)))
        var bar = el('div', 'bar')
        var fill = el('span')
        fill.style.width = (max ? Math.round((r.count / max) * 100) : 0) + '%'
        bar.appendChild(fill)
        card.appendChild(bar)
      }
      card.setAttribute('aria-label', name + ': ' + (r.count === null ? '—' : number(r.count)))
      card.addEventListener('click', function () {
        majan.navigate('/content/' + r.name)
      })
      grid.appendChild(card)
    })
    wrap.appendChild(grid)
  }

  /** Collections to count: the read access, or with "*" the server's list (or the configured one). */
  function collections() {
    var explicit = config.read.filter(function (c) { return c !== '*' })
    if (config.read.indexOf('*') === -1) {
      return Promise.resolve(explicit.map(function (n) { return { name: n, labels: {} } }))
    }
    return majan.request('GET', '/admin/collections').then(
      function (res) {
        if (res.status === 200 && res.body && Array.isArray(res.body.data)) {
          usedFallback = false
          return res.body.data
            .filter(function (c) { return !(c.meta && c.meta.hidden) })
            .map(function (c) { return { name: c.name, labels: c.labels || {} } })
        }
        usedFallback = true
        var names = explicit.concat(config.fallback.filter(function (n) { return explicit.indexOf(n) === -1 }))
        return names.map(function (n) { return { name: n, labels: {} } })
      },
    )
  }

  function count(row) {
    return majan
      .request('GET', '/admin/items/' + row.name + '/aggregate', { query: { aggregate: 'count' } })
      .then(function (res) {
        var data = res.body && res.body.data
        if (res.status === 200 && Array.isArray(data) && data[0]) {
          row.count = Number(data[0].value) || 0
          row.status = 'ok'
        } else {
          row.status = res.status === 403 ? 'denied' : 'failed'
        }
      })
      .catch(function () {
        row.status = 'failed'
      })
      .then(render)
  }

  function load() {
    if (busy) return
    busy = true
    render()
    collections()
      .then(function (list) {
        rows = list.map(function (c) { return { name: c.name, labels: c.labels, count: null, status: 'loading' } })
        render()
        // A few at a time: the bridge allows 8 requests in flight.
        var queue = rows.slice()
        function next() {
          var row = queue.shift()
          return row ? count(row).then(next) : Promise.resolve()
        }
        var workers = []
        for (var i = 0; i < PARALLEL; i++) workers.push(next())
        return Promise.all(workers)
      })
      .catch(function () {})
      .then(function () {
        busy = false
        updatedAt = new Date()
        render()
      })
  }

  function applyTheme(t) {
    document.documentElement.lang = t.locale
    document.documentElement.dir = t.dir
    document.documentElement.style.colorScheme = t.theme
  }

  majan.ready(function (c) {
    if (c.kind !== 'module') return
    ctx = c
    applyTheme(c)
    load()
  })
  majan.on('theme', function (t) {
    if (!ctx) return
    ctx.locale = t.locale
    ctx.dir = t.dir
    ctx.theme = t.theme
    applyTheme(t)
    render()
  })
})()

/// <reference path="../../../types/majan-panel.d.ts" />
// Layout: the collection's items on a timeline, newest first, by the date
// field named in `options.field` (default `created_at`). The title comes from
// `options.title`, else the first text field. Clicking an item opens it.
;(function () {
  'use strict'

  var PAGE = 30
  var TEXT = {
    ar: { loading: 'جارٍ التحميل…', empty: 'لا توجد عناصر.', more: 'المزيد', denied: 'لا تملك هذه الإضافة صلاحية قراءة هذه المجموعة.', failed: 'تعذّر تحميل العناصر', undated: 'بلا تاريخ' },
    en: { loading: 'Loading…', empty: 'No items.', more: 'Load more', denied: 'This extension may not read this collection.', failed: 'Could not load the items', undated: 'No date' },
  }

  var style = document.createElement('style')
  style.textContent = [
    'html,body{margin:0;background:var(--majan-bg);color:var(--majan-fg);font:14px/1.5 system-ui,-apple-system,"Segoe UI",Tahoma,sans-serif}',
    '.wrap{padding:16px}',
    '.day{margin:0 0 6px;font-size:12px;font-weight:600;color:var(--majan-muted);text-transform:uppercase;letter-spacing:.02em}',
    'ol{list-style:none;margin:0 0 18px;padding:0;border-inline-start:2px solid var(--majan-border)}',
    'li{position:relative;padding-inline-start:16px}',
    'li::before{content:"";position:absolute;inset-inline-start:-6px;top:14px;width:10px;height:10px;border-radius:50%;background:var(--majan-bg);border:2px solid var(--majan-primary);box-sizing:border-box}',
    'a{display:flex;gap:12px;align-items:baseline;padding:7px 10px;border-radius:8px;color:inherit;text-decoration:none}',
    'a:hover{background:color-mix(in srgb,var(--majan-primary) 10%,transparent)}',
    'a:focus-visible{outline:2px solid var(--majan-primary);outline-offset:1px}',
    '.time{color:var(--majan-muted);font-size:12px;font-variant-numeric:tabular-nums;min-width:4.5em}',
    '.title{font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}',
    '.note{color:var(--majan-muted);padding:8px 0}',
    '.error{color:var(--majan-fg);font-weight:600}',
    'button{font:inherit;color:var(--majan-fg);background:transparent;border:1px solid var(--majan-border);border-radius:8px;padding:6px 14px;cursor:pointer}',
    'button:hover{border-color:var(--majan-primary)}',
  ].join('\n')
  document.head.appendChild(style)

  var wrap = document.createElement('div')
  wrap.className = 'wrap'
  document.body.appendChild(wrap)

  /** @type {Majan.LayoutContext | null} */
  var ctx = null
  var items = []
  var total = null
  var titleField = null
  var state = 'loading'
  var error = ''

  function text() {
    return TEXT[(ctx && ctx.locale) || 'en'] || TEXT.en
  }

  function dateField() {
    var f = ctx && ctx.options && ctx.options.field
    return typeof f === 'string' && f ? f : 'created_at'
  }

  function el(tag, cls, content) {
    var n = document.createElement(tag)
    if (cls) n.className = cls
    if (content !== undefined) n.textContent = content
    return n
  }

  function label(item) {
    var v = titleField ? item[titleField] : null
    if (v && typeof v === 'object') {
      // Translatable value: { ar: '…', en: '…' }.
      v = v[ctx.locale] || v.ar || v.en || Object.values(v)[0]
    }
    return v === null || v === undefined || v === '' ? '#' + item.id : String(v)
  }

  function render() {
    var t = text()
    wrap.textContent = ''
    if (state === 'loading' && items.length === 0) return void wrap.appendChild(el('p', 'note', t.loading))
    if (state === 'error') return void wrap.appendChild(el('p', 'note error', error))
    if (items.length === 0) return void wrap.appendChild(el('p', 'note', t.empty))

    var lang = ctx.locale === 'ar' ? 'ar' : 'en'
    var dayFmt = new Intl.DateTimeFormat(lang, { dateStyle: 'full' })
    var timeFmt = new Intl.DateTimeFormat(lang, { timeStyle: 'short' })
    var field = dateField()
    var list = null
    var lastDay = null
    items.forEach(function (item) {
      var raw = item[field]
      var d = raw ? new Date(raw) : null
      var valid = d && !isNaN(d.getTime())
      var day = valid ? dayFmt.format(d) : t.undated
      if (day !== lastDay) {
        wrap.appendChild(el('h3', 'day', day))
        list = el('ol')
        wrap.appendChild(list)
        lastDay = day
      }
      var li = el('li')
      var a = el('a')
      a.href = '#'
      a.appendChild(el('span', 'time', valid && /T|\d:\d/.test(String(raw)) ? timeFmt.format(d) : ''))
      a.appendChild(el('span', 'title', label(item)))
      a.addEventListener('click', function (e) {
        e.preventDefault()
        majan.navigate('/content/' + ctx.collection + '/' + item.id)
      })
      li.appendChild(a)
      list.appendChild(li)
    })
    if (total !== null && items.length < total) {
      var more = el('button', '', state === 'loading' ? t.loading : t.more)
      more.disabled = state === 'loading'
      more.addEventListener('click', load)
      wrap.appendChild(more)
    }
  }

  function fail(res) {
    state = 'error'
    error = res && res.status === 403 ? text().denied : text().failed + (res ? ' (' + res.status + ')' : '')
    render()
  }

  function findTitleField() {
    var opt = ctx.options && ctx.options.title
    if (typeof opt === 'string' && opt) {
      titleField = opt
      return Promise.resolve()
    }
    return majan.request('GET', '/admin/collections/' + ctx.collection).then(function (res) {
      if (res.status !== 200 || !res.body || !res.body.data) return
      var fields = res.body.data.fields || []
      var pick = fields.find(function (f) {
        return (f.type === 'string' || f.type === 'text') && !f.relation && f.name !== dateField()
      })
      titleField = pick ? pick.name : null
    })
  }

  function load() {
    state = 'loading'
    render()
    var field = dateField()
    var query = { sort: '-' + field, limit: PAGE, offset: items.length }
    var q = ctx.query || {}
    if (q.filter) query.filter = JSON.stringify(q.filter)
    if (q.search) query.search = q.search
    return majan
      .request('GET', '/admin/items/' + ctx.collection, { query: query })
      .then(function (res) {
        if (res.status !== 200) return fail(res)
        var body = res.body || {}
        items = items.concat(body.data || [])
        total = body.meta && typeof body.meta.total === 'number' ? body.meta.total : items.length
        state = 'ready'
        render()
      })
      .catch(function () {
        fail(null)
      })
  }

  function applyTheme(t) {
    document.documentElement.lang = t.locale
    document.documentElement.dir = t.dir
    document.documentElement.style.colorScheme = t.theme
  }

  majan.ready(function (c) {
    if (c.kind !== 'layout') return
    ctx = c
    applyTheme(c)
    render()
    findTitleField()
      .catch(function () {})
      .then(load)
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

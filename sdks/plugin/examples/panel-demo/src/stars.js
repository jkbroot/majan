/// <reference path="../../../types/majan-panel.d.ts" />
// Field interface: a 0-5 star rating for integer fields.
// The value is 0 (not rated) to 5. Keyboard: arrows move along the stars
// (following the reading direction), Home/0 clears, End sets 5, digits 1-5
// jump. Click the current star to clear.
;(function () {
  'use strict'

  var MAX = 5
  var TEXT = {
    ar: { group: 'التقييم', of: function (n) { return n + ' من ' + MAX }, none: 'بلا تقييم', clear: 'مسح' },
    en: { group: 'Rating', of: function (n) { return n + ' of ' + MAX }, none: 'Not rated', clear: 'Clear' },
  }

  var style = document.createElement('style')
  style.textContent = [
    'html,body{margin:0;background:transparent;color:var(--majan-fg);font:14px/1.4 system-ui,-apple-system,"Segoe UI",Tahoma,sans-serif}',
    '.stars{display:flex;align-items:center;gap:4px;padding:4px 0}',
    '.star{all:unset;cursor:pointer;width:28px;height:28px;display:grid;place-items:center;border-radius:6px;color:var(--majan-border)}',
    '.star svg{width:22px;height:22px;fill:currentColor}',
    '.star.on{color:var(--majan-primary)}',
    '.star:focus-visible{outline:2px solid var(--majan-primary);outline-offset:1px}',
    '.stars[aria-readonly="true"] .star{cursor:default}',
    '.stars:not([aria-readonly="true"]) .star:hover{background:color-mix(in srgb,var(--majan-primary) 12%,transparent)}',
    '.caption{margin-inline-start:8px;color:var(--majan-muted);font-size:13px;min-width:5em}',
    '.clear{all:unset;cursor:pointer;color:var(--majan-muted);font-size:12px;text-decoration:underline;margin-inline-start:4px}',
    '.clear:focus-visible{outline:2px solid var(--majan-primary);border-radius:3px}',
    '.clear[hidden]{display:none}',
  ].join('\n')
  document.head.appendChild(style)

  var STAR = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 2.5l2.9 6.1 6.6.8-4.9 4.6 1.3 6.6L12 17.3l-5.9 3.3 1.3-6.6L2.5 9.4l6.6-.8z"/></svg>'

  var root = document.createElement('div')
  root.className = 'stars'
  root.setAttribute('role', 'radiogroup')
  var buttons = []
  for (var i = 1; i <= MAX; i++) {
    var b = document.createElement('button')
    b.type = 'button'
    b.className = 'star'
    b.setAttribute('role', 'radio')
    b.dataset.value = String(i)
    b.innerHTML = STAR
    root.appendChild(b)
    buttons.push(b)
  }
  var caption = document.createElement('span')
  caption.className = 'caption'
  caption.setAttribute('aria-live', 'polite')
  var clear = document.createElement('button')
  clear.type = 'button'
  clear.className = 'clear'
  root.appendChild(caption)
  root.appendChild(clear)
  document.body.appendChild(root)

  var value = 0
  var readonly = true
  var locale = 'en'

  function text() {
    return TEXT[locale] || TEXT.en
  }

  function clamp(v) {
    var n = typeof v === 'number' ? v : typeof v === 'string' && v.trim() !== '' ? Number(v) : 0
    if (!isFinite(n)) return 0
    return Math.max(0, Math.min(MAX, Math.round(n)))
  }

  function paint() {
    var t = text()
    root.setAttribute('aria-label', t.group)
    root.setAttribute('aria-readonly', String(readonly))
    // Roving tab stop: the checked star, or the first one when nothing is set.
    var focusAt = value > 0 ? value : 1
    buttons.forEach(function (b, idx) {
      var n = idx + 1
      b.classList.toggle('on', n <= value)
      b.setAttribute('aria-checked', String(n === value))
      b.setAttribute('aria-label', t.of(n))
      b.tabIndex = n === focusAt ? 0 : -1
      if (readonly) b.setAttribute('aria-disabled', 'true')
      else b.removeAttribute('aria-disabled')
    })
    caption.textContent = value > 0 ? t.of(value) : t.none
    clear.textContent = t.clear
    clear.hidden = readonly || value === 0
  }

  function set(next, focus) {
    next = clamp(next)
    if (readonly) return
    if (next !== value) {
      value = next
      majan.setValue(value)
    }
    paint()
    if (focus) buttons[(value > 0 ? value : 1) - 1].focus()
  }

  root.addEventListener('click', function (e) {
    var target = e.target instanceof Element ? e.target.closest('.star') : null
    if (!target) return
    var n = Number(/** @type {HTMLElement} */ (target).dataset.value)
    set(n === value ? 0 : n, true)
  })
  clear.addEventListener('click', function () {
    set(0, true)
  })
  root.addEventListener('keydown', function (e) {
    if (readonly || !(e.target instanceof Element) || !e.target.classList.contains('star')) return
    var rtl = document.documentElement.dir === 'rtl'
    var next = null
    switch (e.key) {
      case 'ArrowRight': next = value + (rtl ? -1 : 1); break
      case 'ArrowLeft': next = value + (rtl ? 1 : -1); break
      case 'ArrowUp': next = value + 1; break
      case 'ArrowDown': next = value - 1; break
      case 'Home': case '0': case 'Delete': case 'Backspace': next = 0; break
      case 'End': next = MAX; break
      default:
        if (/^[1-5]$/.test(e.key)) next = Number(e.key)
    }
    if (next === null) return
    e.preventDefault()
    set(next, true)
  })

  function applyTheme(t) {
    locale = t.locale
    document.documentElement.lang = t.locale
    document.documentElement.dir = t.dir
    document.documentElement.style.colorScheme = t.theme
  }

  majan.ready(function (ctx) {
    if (ctx.kind !== 'interface') return
    applyTheme(ctx)
    readonly = !!ctx.readonly
    value = clamp(ctx.value)
    paint()
  })
  majan.on('value', function (v) {
    value = clamp(v)
    paint()
  })
  majan.on('theme', function (t) {
    applyTheme(t)
    paint()
  })
})()

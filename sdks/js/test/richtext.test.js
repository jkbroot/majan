import assert from 'node:assert/strict'
import { test } from 'node:test'

import { renderRichText, richTextToPlain } from '../dist/index.js'

const doc = (content) => ({ type: 'doc', content })
const p = (...content) => ({ type: 'paragraph', content })
const text = (t, marks) => ({ type: 'text', text: t, marks })

test('renders the editor document as HTML', () => {
  const html = renderRichText(doc([
    { type: 'heading', attrs: { level: 2, textAlign: 'center' }, content: [text('عنوان')] },
    p(text('bold', [{ type: 'bold' }]), { type: 'hardBreak' }, text('link', [{ type: 'link', attrs: { href: 'https://majan.dev', target: '_blank' } }])),
    { type: 'bulletList', content: [{ type: 'listItem', content: [p(text('a'))] }] },
    { type: 'orderedList', attrs: { start: 3 }, content: [{ type: 'listItem', content: [p(text('b'))] }] },
    { type: 'codeBlock', attrs: { language: 'js' }, content: [text('a < b')] },
    { type: 'image', attrs: { src: '/api/v1/assets/1', alt: 'x' } },
    { type: 'horizontalRule' },
  ]))
  assert.match(html, /^<h2 dir="auto" style="text-align:center">عنوان<\/h2>/)
  assert.match(html, /<strong>bold<\/strong><br><a href="https:\/\/majan.dev" target="_blank" rel="noopener noreferrer nofollow">link<\/a>/)
  assert.match(html, /<ol start="3"><li><p dir="auto">b<\/p><\/li><\/ol>/)
  assert.match(html, /<pre dir="ltr"><code class="language-js">a &lt; b<\/code><\/pre>/)
  assert.match(html, /<img src="\/api\/v1\/assets\/1" alt="x" loading="lazy"><hr>$/)
  assert.equal(richTextToPlain(doc([p(text('a')), p(text('b'))])), 'a\nb')
})

test('escapes text and drops unsafe links, images and unknown nodes', () => {
  const html = renderRichText(doc([
    p(text('<script>alert(1)</script>'), text('x', [{ type: 'link', attrs: { href: 'javascript:alert(1)' } }]), text('"q"', [{ type: 'link', attrs: { href: 'https://a.io/"onmouseover="x' } }])),
    { type: 'image', attrs: { src: 'data:image/svg+xml,<svg onload=alert(1)>' } },
    { type: 'image', attrs: { src: '//evil.io/a.png' } },
    { type: 'iframe', attrs: { src: 'https://evil.io' } },
    { type: 'paragraph', attrs: { textAlign: 'x;background:url(evil)', dir: '"><b>' }, content: [text('y')] },
    { type: 'codeBlock', attrs: { language: '"><script>' }, content: [text('z')] },
  ]))
  assert.ok(!html.includes('<script>'), html)
  assert.ok(!/javascript:|data:|evil\.io\/a|iframe|onmouseover="x/.test(html), html)
  assert.match(html, /&lt;script&gt;alert\(1\)&lt;\/script&gt;x/)
  assert.match(html, /href="https:\/\/a.io\/&quot;onmouseover=&quot;x"/)
  assert.match(html, /<p dir="auto">y<\/p>/)
  assert.equal(renderRichText('<p>x</p>'), '')
  assert.equal(renderRichText(null), '')
})

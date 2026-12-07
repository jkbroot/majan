import assert from 'node:assert/strict'
import { test } from 'node:test'

import { createClient, editable, enableVisualEditing } from '../dist/index.js'

test('reads a preview with the token in a header, never in the URL', async () => {
  const calls = []
  const fetch = async (url, init) => {
    calls.push({ url: new URL(url), init })
    return new Response(JSON.stringify({ collection: 'posts', id: 3, data: { title: 'x' }, version: 'draft' }), { status: 200 })
  }
  const majan = createClient({ url: 'http://majan.test', fetch })
  const out = await majan.preview('tok123', { fields: ['title'] })
  assert.equal(out.data.title, 'x')
  assert.equal(calls[0].url.pathname, '/api/v1/preview')
  assert.equal(calls[0].url.searchParams.get('fields'), 'title')
  assert.equal(calls[0].url.search.includes('tok123'), false)
  assert.equal(calls[0].init.headers['X-Majan-Preview'], 'tok123')
})

test('marks fields and checks names', () => {
  assert.deepEqual(editable('posts', 7, 'title'), { 'data-majan': 'posts:7:title' })
  assert.throws(() => editable('posts', 7, 'x:y'))
  assert.throws(() => editable('Posts"', 7, 'title'))
})

/** Just enough of a DOM for the click handler. */
function fakeDom(framed) {
  const listeners = {}
  const posted = []
  const win = {}
  win.parent = framed ? { postMessage: (msg, origin) => posted.push({ msg, origin }) } : win
  const doc = {
    defaultView: win,
    head: { appendChild: () => {} },
    createElement: () => ({ remove() {}, textContent: '' }),
    addEventListener: (type, fn) => { listeners[type] = fn },
    removeEventListener: (type) => { delete listeners[type] },
  }
  const element = (mark) => ({ closest: () => ({ getAttribute: () => mark }) })
  return { doc, listeners, posted, element }
}

test('click-to-edit posts to the panel origin only, inside a frame only', () => {
  const dom = fakeDom(true)
  const off = enableVisualEditing({ panelOrigin: 'https://admin.example.com/some/path', document: dom.doc })
  let prevented = false
  dom.listeners.click({ target: dom.element('posts:7:title'), preventDefault: () => { prevented = true }, stopPropagation() {} })
  assert.equal(prevented, true)
  assert.deepEqual(dom.posted, [{ msg: { type: 'majan:edit', collection: 'posts', id: '7', field: 'title' }, origin: 'https://admin.example.com' }])
  dom.listeners.click({ target: dom.element('posts:7:title:extra'), preventDefault() {}, stopPropagation() {} })
  assert.equal(dom.posted.length, 1)
  off()
  assert.equal(dom.listeners.click, undefined)

  const top = fakeDom(false)
  enableVisualEditing({ panelOrigin: 'https://admin.example.com', document: top.doc })
  assert.equal(top.listeners.click, undefined)
  assert.throws(() => enableVisualEditing({ panelOrigin: 'not a url', document: fakeDom(true).doc }))
})

import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

import demo from '../examples/panel-demo/plugin.js'
import { buildManifest, MAX_PANEL_SOURCE_BYTES, PANEL_FIELD_TYPES, PluginError } from '../dist/index.js'

const here = dirname(fileURLToPath(import.meta.url))
const demoRoot = join(here, '../examples/panel-demo')
const cli = join(here, '../dist/cli.js')

const label = { ar: 'نجوم', en: 'Stars' }
const src = 'majan.ready(function () {})'
const base = (panel, extra = {}) => ({ id: 'ext', version: '1.0.0', panel, ...extra })
const build = (panel, extra) => buildManifest(base(panel, extra))
const one = (def) => ({ layouts: { a: { label, source: src, ...def } } })

test('builds the panel demo with file sources inlined', () => {
  const m = buildManifest(demo, { root: demoRoot })
  assert.equal(m.id, 'panel_demo')
  assert.deepEqual(m.operations, {})
  assert.deepEqual(m.panel.access, { read: ['*'], write: [] })
  assert.deepEqual(m.panel.interfaces.stars.types, ['integer'])
  assert.equal(m.panel.interfaces.stars.source, readFileSync(join(demoRoot, 'src/stars.js'), 'utf8'))
  assert.equal(m.panel.layouts.timeline.source, readFileSync(join(demoRoot, 'src/timeline.js'), 'utf8'))
  assert.equal(m.panel.modules.stats.icon, 'chart-bar')
  assert.match(m.panel.modules.stats.source, /^var STATS_CONFIG = \{"read":\["\*"\],"fallback":\["articles","pages"\]\};\n/)
  for (const e of [m.panel.interfaces.stars, m.panel.layouts.timeline, m.panel.modules.stats]) {
    assert.equal('file' in e, false)
  }
  // The manifest is plain JSON.
  assert.deepEqual(JSON.parse(JSON.stringify(m)), m)
})

test('the CLI build reads file sources relative to the plugin file', () => {
  const out = join(mkdtempSync(join(tmpdir(), 'majan-panel-')), 'plugin.json')
  // Run from another directory: the root is the plugin file's directory, not the cwd.
  execFileSync(process.execPath, [cli, 'build', join(demoRoot, 'plugin.js'), '--out', out], { cwd: tmpdir(), stdio: 'pipe' })
  const m = JSON.parse(readFileSync(out, 'utf8'))
  assert.equal(m.panel.interfaces.stars.source, readFileSync(join(demoRoot, 'src/stars.js'), 'utf8'))
})

test('file sources', () => {
  const dir = mkdtempSync(join(tmpdir(), 'majan-panel-'))
  writeFileSync(join(dir, 'x.js'), 'majan.notify("hi")\n')
  const m = buildManifest(base(one({ source: undefined, file: './x.js' })), { root: dir })
  assert.equal(m.panel.layouts.a.source, 'majan.notify("hi")\n')
  assert.throws(() => build(one({ source: undefined, file: './x.js' })), /needs a root/)
  assert.throws(() => buildManifest(base(one({ source: undefined, file: './missing.js' })), { root: dir }), /cannot read \.\/missing\.js/)
  assert.throws(() => buildManifest(base(one({ file: './x.js' })), { root: dir }), /exactly one of `source` or `file`/)
  assert.throws(() => build(one({ source: undefined })), /exactly one/)
})

test('a source containing </script> still builds (the server escapes it)', () => {
  const source = 'document.body.innerHTML = "<script>1</script>"; var s = "</script><!--";'
  const m = build(one({ source }))
  assert.equal(m.panel.layouts.a.source, source)
})

test('sources are classic scripts', () => {
  assert.throws(() => build(one({ source: 'import x from "y"' })), /classic scripts/)
  assert.throws(() => build(one({ source: 'export const a = 1' })), /classic scripts/)
  assert.throws(() => build(one({ source: 'function (' })), PluginError)
  assert.throws(() => build(one({ source: '   ' })), /empty/)
  // Not run at build time.
  assert.doesNotThrow(() => build(one({ source: 'throw new Error("boom")' })))
})

test('entry names', () => {
  assert.doesNotThrow(() => build({ layouts: { ['a' + 'b'.repeat(39)]: { label, source: src } } }))
  for (const bad of ['A', '1a', '_a', 'a-b', 'a'.repeat(41), '']) {
    assert.throws(() => build({ layouts: { [bad]: { label, source: src } } }), /lower_snake_case/, bad)
  }
})

test('entry counts', () => {
  const many = (n) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`e${i}`, { label, source: src }]))
  assert.doesNotThrow(() => build({ layouts: many(20) }))
  assert.throws(() => build({ layouts: many(21) }), /at most 20/)
  assert.throws(() => build({}), /at least one interface, layout or module/)
  assert.throws(() => build({ access: { read: ['*'] }, layouts: {} }), /at least one/)
  assert.throws(() => build({ widgets: {} }), /unknown key `widgets`/)
})

test('labels', () => {
  assert.doesNotThrow(() => build(one({ label: { ar: 'ن'.repeat(80) } })))
  assert.throws(() => build(one({ label: { ar: 'ن'.repeat(81) } })), /longer than 80/)
  assert.throws(() => build(one({ label: {} })), /at least one locale/)
  assert.throws(() => build(one({ label: undefined })), /label must be an object/)
  assert.throws(() => build(one({ label: { en: 5 } })), /must be text/)
  assert.doesNotThrow(() => build(one({ label: { 'en-GB': 'x', zh: 'y' } })))
  assert.throws(() => build(one({ label: { '': 'x' } })), /not a locale code/)
  assert.throws(() => build(one({ label: { 'en_GB': 'x' } })), /not a locale code/)
  assert.throws(() => build(one({ label: { abcdefghijk: 'x' } })), /not a locale code/)
  const locales = (n) => Object.fromEntries(Array.from({ length: n }, (_, i) => [`l${i}`, 'x']))
  assert.doesNotThrow(() => build(one({ label: locales(20) })))
  assert.throws(() => build(one({ label: locales(21) })), /at most 20 locales/)
})

test('interface types', () => {
  const iface = (types) => ({ interfaces: { a: { label, types, source: src } } })
  assert.doesNotThrow(() => build(iface([...PANEL_FIELD_TYPES])))
  assert.throws(() => build(iface([])), /at least one field type/)
  assert.throws(() => build(iface(undefined)), /at least one field type/)
  assert.throws(() => build(iface(['alias'])), /not a scalar field type/)
  assert.throws(() => build(iface(['encrypted'])), /not a scalar field type/)
  assert.throws(() => build(iface(['m2o'])), /not a scalar field type/)
  assert.throws(() => build(iface(['integer', 'integer'])), /twice/)
  // `types` belongs to interfaces only.
  assert.throws(() => build(one({ types: ['integer'] })), /unknown key `types`/)
})

test('module icons', () => {
  const mod = (icon) => ({ modules: { a: { label, icon, source: src } } })
  assert.doesNotThrow(() => build(mod('chart-bar')))
  assert.doesNotThrow(() => build(mod('a'.repeat(40))))
  for (const bad of ['Chart', 'chart_bar', 'a'.repeat(41), '', undefined]) {
    assert.throws(() => build(mod(bad)), /lucide icon/, String(bad))
  }
})

test('access lists', () => {
  const acc = (access) => build({ access, layouts: { a: { label, source: src } } })
  assert.deepEqual(acc(undefined).panel.access, { read: [], write: [] })
  assert.deepEqual(acc({ read: ['articles', '*', 'articles'], write: ['articles'] }).panel.access, {
    read: ['articles', '*'],
    write: ['articles'],
  })
  const fifty = Array.from({ length: 50 }, (_, i) => `c${i}`)
  assert.doesNotThrow(() => acc({ read: fifty, write: fifty }))
  assert.throws(() => acc({ read: [...fifty, 'x'] }), /at most 50/)
  assert.throws(() => acc({ write: [...fifty, 'x'] }), /at most 50/)
  assert.throws(() => acc({ read: ['Articles'] }), /not a collection name/)
  assert.throws(() => acc({ read: ['majan_admins'] }), /system collection/)
  assert.throws(() => acc({ write: ['majan_settings'] }), /system collection/)
  assert.doesNotThrow(() => acc({ read: ['majanx', 'my_majan_notes'] }))
  assert.throws(() => acc({ read: 'articles' }), /must be a list/)
  assert.throws(() => acc({ delete: ['a'] }), /unknown key `delete`/)
})

test('total source size', () => {
  const half = '//' + 'x'.repeat(MAX_PANEL_SOURCE_BYTES / 2 - 2)
  assert.doesNotThrow(() => build({ layouts: { a: { label, source: half }, b: { label, source: half } } }))
  assert.throws(
    () => build({ layouts: { a: { label, source: half }, b: { label, source: half + 'x' } } }),
    /more than 1048576 \(1 MiB\)/,
  )
})

test('operations and panel together; neither is refused', () => {
  const m = build(one({}), { operations: { double: { run: (input) => input.n * 2 } } })
  assert.deepEqual(Object.keys(m.operations), ['double'])
  assert.ok(m.panel.layouts.a)
  assert.throws(() => buildManifest({ id: 'ext', version: '1.0.0' }), /at least one operation or panel extension/)
  // Without `panel` the manifest has no panel key (unchanged for existing plugins).
  assert.equal('panel' in buildManifest({ id: 'ext', version: '1.0.0', operations: { a: { run: () => 1 } } }), false)
})

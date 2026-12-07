// Checks the panel against the interface catalog the Rust core enforces:
// the same ids, and labels in both locales for every interface and option.
// Editors and table displays are checked by tsc (Record<InterfaceId, ...>).
import { readFileSync } from 'node:fs'

import { INTERFACE_IDS } from '../src/lib/interface-ids.ts'

const read = (p: string) => JSON.parse(readFileSync(new URL(p, import.meta.url), 'utf8'))
const catalog = read('../../crates/majan-core/src/interfaces.json')
const locales = { ar: read('../src/i18n/locales/ar.json'), en: read('../src/i18n/locales/en.json') }

let failed = 0
const fail = (m: string) => {
  failed++
  console.error(m)
}

const ids: string[] = catalog.interfaces.map((i: { id: string }) => i.id)
for (const id of ids) if (!(INTERFACE_IDS as readonly string[]).includes(id)) fail(`panel has no interface \`${id}\``)
for (const id of INTERFACE_IDS) if (!ids.includes(id)) fail(`catalog has no interface \`${id}\``)

for (const [locale, t] of Object.entries(locales)) {
  for (const i of catalog.interfaces as { id: string; options: Record<string, { kind: string }> }[]) {
    if (!t.iface?.[i.id]?.name || !t.iface?.[i.id]?.hint) fail(`${locale}: no name or hint for \`${i.id}\``)
    for (const [opt, spec] of Object.entries(i.options)) {
      if (spec.kind !== 'choice_labels' && !t.iface?.opt?.[opt]) fail(`${locale}: no label for option \`${opt}\``)
    }
  }
}

if (failed) {
  console.error(`${failed} interface check(s) failed`)
  process.exit(1)
}
console.log(`interfaces ok: ${ids.length} interfaces in ar and en`)

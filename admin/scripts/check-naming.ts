// Checks src/lib/naming.ts against the cases the Rust core uses.
import { readFileSync } from 'node:fs'
import { pivotTable, plural, singular } from '../src/lib/naming.ts'

const cases = JSON.parse(readFileSync(new URL('../../crates/majan-core/src/naming_cases.json', import.meta.url), 'utf8'))
let failed = 0
const check = (what: string, got: string, want: string) => {
  if (got !== want) {
    failed++
    console.error(`${what}: got ${got}, want ${want}`)
  }
}
for (const [from, to] of Object.entries<string>(cases.singular)) check(`singular(${from})`, singular(from), to)
for (const [from, to] of Object.entries<string>(cases.plural)) check(`plural(${from})`, plural(from), to)
for (const [a, b, want] of cases.pivot as string[][]) check(`pivot(${a}, ${b})`, pivotTable(a, b), want)
if (failed) process.exit(1)
console.log('naming: all cases pass')

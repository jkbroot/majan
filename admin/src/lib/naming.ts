/**
 * Laravel (Eloquent) naming for relations. Mirrors `majan_core::naming`;
 * both are checked against `crates/majan-core/src/naming_cases.json`
 * (`npm run check:naming`).
 *
 *  - m2o (belongsTo):     `category_id`, reverse hasMany `products`
 *  - o2m (hasMany):       `products`, foreign key `category_id` on the target
 *  - m2m (belongsToMany): `tags`, pivot `post_tag (post_id, tag_id)`, reverse `posts`
 */

const IRREGULAR: [string, string][] = [
  ['person', 'people'], ['child', 'children'], ['man', 'men'], ['woman', 'women'], ['tooth', 'teeth'],
  ['foot', 'feet'], ['mouse', 'mice'], ['goose', 'geese'], ['ox', 'oxen'], ['leaf', 'leaves'],
  ['life', 'lives'], ['wife', 'wives'], ['knife', 'knives'], ['half', 'halves'], ['criterion', 'criteria'],
  ['analysis', 'analyses'], ['crisis', 'crises'], ['thesis', 'theses'],
]

const UNCOUNTABLE = new Set([
  'data', 'media', 'news', 'staff', 'series', 'species', 'equipment', 'information', 'money', 'rice', 'sheep',
  'fish', 'deer', 'feedback', 'metadata', 'settings', 'software', 'hardware', 'audio', 'content', 'traffic',
  'inventory', 'evidence', 'furniture', 'luggage', 'knowledge',
])

const isVowel = (c: string | undefined) => !!c && 'aeiou'.includes(c)

/** Applies `f` to the last `_`-separated word only (`order_items` → `order_item`). */
function lastWord(name: string, f: (w: string) => string): string {
  const i = name.lastIndexOf('_')
  return i >= 0 && i < name.length - 1 ? `${name.slice(0, i)}_${f(name.slice(i + 1))}` : f(name)
}

function singularWord(w: string): string {
  if (UNCOUNTABLE.has(w)) return w
  const irr = IRREGULAR.find(([s, p]) => p === w || s === w)
  if (irr) return irr[0]
  const n = w.length
  const before = (suffix: string) => w[n - suffix.length - 1]
  if (w.endsWith('ies') && n > 3 && !isVowel(before('ies'))) return `${w.slice(0, -3)}y`
  if (['sses', 'xes', 'zzes', 'ches', 'shes'].some((s) => w.endsWith(s))) return w.slice(0, -2)
  if (w.endsWith('uses') && before('uses') !== undefined && !isVowel(before('uses'))) return w.slice(0, -2)
  if (w.endsWith('s') && !w.endsWith('ss') && !w.endsWith('us') && !w.endsWith('is') && n > 1) return w.slice(0, -1)
  return w
}

function pluralWord(word: string): string {
  // Already plural names stay as they are (`products` → `products`).
  const w = singularWord(word)
  if (UNCOUNTABLE.has(w)) return w
  const irr = IRREGULAR.find(([s, p]) => s === w || p === w)
  if (irr) return irr[1]
  if (w.endsWith('y') && w.length > 1 && !isVowel(w[w.length - 2])) return `${w.slice(0, -1)}ies`
  if (['s', 'x', 'z', 'ch', 'sh'].some((s) => w.endsWith(s))) return `${w}es`
  return `${w}s`
}

export const singular = (name: string) => lastWord(name, singularWord)
export const plural = (name: string) => lastWord(name, pluralWord)

/** `categories` → `category_id`. */
export const foreignKey = (target: string) => `${singular(target)}_id`

/** `posts` + `tags` → `post_tag` (singulars, alphabetical). */
export function pivotTable(a: string, b: string): string {
  const [x, y] = [singular(a), singular(b)].sort()
  return `${x}_${y}`
}

/** Pivot columns `[here, there]`; a self relation gets `related_<name>_id`. */
export function pivotKeys(owner: string, target: string): [string, string] {
  const here = foreignKey(owner)
  const there = foreignKey(target)
  return [here, there === here ? `related_${there}` : there]
}

/** `order_items` → `OrderItem`: the Eloquent model name, for previews. */
export const modelName = (table: string) =>
  singular(table).split('_').filter(Boolean).map((w) => w[0].toUpperCase() + w.slice(1)).join('')

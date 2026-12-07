import { foreignKey, pivotKeys, pivotTable, plural } from '@/lib/naming'
import type { Collection, Relation } from '@/lib/types'

/** Names a new relation field gets until the user edits them. */
export interface RelationNames {
  name: string
  /** m2o, m2m: alias on the related collection ('' when that name is taken). */
  reverse?: string
  /** o2m: the m2o field on the target that points here. */
  field?: string
  /** o2m: foreign key to create on the target when none points here yet. */
  fk?: string
  junction?: string
  here?: string
  there?: string
}

const hasField = (c: Collection | undefined, name: string) => !!c?.fields.some((f) => f.name === name)

/** True when a collection or an existing m2m junction already uses `name`. */
export function tableTaken(all: Collection[], name: string): boolean {
  return all.some((c) => c.name === name || c.fields.some((f) => f.relation?.kind === 'm2m' && f.relation.junction === name))
}

/** m2o fields on `target` that point back at `owner`. */
export const backRefs = (owner: string, target: Collection | undefined) =>
  target?.fields.filter((f) => f.relation?.kind === 'm2o' && f.relation.collection === owner) ?? []

/**
 * Laravel names for a relation from `owner` to `rel.collection`.
 * `fieldName` is the field's current name (a second m2m between the same
 * pair adds it to the pivot name, as the server does).
 */
export function suggestNames(owner: Collection, rel: Relation, fieldName: string, all: Collection[]): RelationNames | null {
  if (!rel.collection) return null
  const target = all.find((c) => c.name === rel.collection)
  const self = rel.collection === owner.name
  const free = (name: string) => (hasField(target, name) ? '' : name)
  switch (rel.kind) {
    case 'm2o':
      // A tree: parent_id / children.
      return self
        ? { name: 'parent_id', reverse: free('children') }
        : { name: foreignKey(rel.collection), reverse: free(plural(owner.name)) }
    case 'o2m': {
      const fk = self ? 'parent_id' : foreignKey(owner.name)
      const refs = backRefs(owner.name, target)
      const ref = refs.find((f) => f.name === fk) ?? (refs.length === 1 ? refs[0] : undefined)
      return { name: self ? 'children' : plural(rel.collection), field: ref?.name ?? '', fk }
    }
    case 'm2m': {
      const pivot = pivotTable(owner.name, rel.collection)
      const [here, there] = pivotKeys(owner.name, rel.collection)
      return {
        name: self ? `related_${plural(rel.collection)}` : plural(rel.collection),
        reverse: self ? '' : free(plural(owner.name)),
        junction: tableTaken(all, pivot) ? `${pivot}_${fieldName}` : pivot,
        here,
        there,
      }
    }
  }
}

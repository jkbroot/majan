// The icon shown for each interface in the field picker and settings.
import {
  AlignLeft, Blocks, Braces, Calendar, CircleDot, Code2, FileUp, GitFork, Image, LayoutGrid, Link2, ListChecks, ListTree, type LucideIcon,
  MapPin, Palette, Rows3, Shapes, SlidersHorizontal, SquareMenu, Star, Tags, TextCursorInput, ToggleLeft, Type, WholeWord,
} from 'lucide-react'

import type { InterfaceId } from '@/lib/interfaces'

export const INTERFACE_ICONS: Record<InterfaceId, LucideIcon> = {
  input: TextCursorInput, textarea: AlignLeft, markdown: Type, rich_text: WholeWord, code: Code2, slug: Link2, color: Palette, icon: Shapes,
  select: SquareMenu, radio: CircleDot, buttons: LayoutGrid, checkboxes: ListChecks, tags: Tags, toggle: ToggleLeft,
  slider: SlidersHorizontal, rating: Star, datetime: Calendar, json: Braces, list: Rows3, blocks: Blocks, geo_point: MapPin,
  image: Image, file: FileUp, m2o: GitFork, o2m: ListTree, m2m: GitFork,
}

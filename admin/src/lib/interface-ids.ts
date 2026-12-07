// Interface ids, kept free of imports so `scripts/check-interfaces.ts` can
// load them with plain Node.
export const INTERFACE_IDS = [
  'input', 'textarea', 'markdown', 'rich_text', 'code', 'slug', 'color', 'icon',
  'select', 'radio', 'buttons', 'checkboxes', 'tags', 'toggle',
  'slider', 'rating', 'datetime', 'json', 'list', 'blocks', 'geo_point',
  'image', 'file', 'm2o', 'o2m', 'm2m',
] as const

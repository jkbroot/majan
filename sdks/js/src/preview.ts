/**
 * Live preview helpers for the site shown in the panel's preview frame.
 *
 *   <h1 {...editable('posts', post.id, 'title')}>{post.title}</h1>
 *   enableVisualEditing({ panelOrigin: 'https://admin.example.com' })
 *
 * In the frame, marked elements get an outline on hover; a click tells the
 * panel which field to open. Outside a frame nothing happens.
 */

const ATTR = 'data-majan'
const NAME = /^[a-z_][a-z0-9_]*$/

/** The attribute that marks an element as one field of one item. */
export function editable(collection: string, id: string | number, field: string): Record<string, string> {
  if (!NAME.test(collection) || !NAME.test(field)) throw new Error('invalid collection or field name')
  return { [ATTR]: `${collection}:${id}:${field}` }
}

export interface VisualEditingOptions {
  /** The panel's origin, e.g. `https://admin.example.com`. Messages go there only. */
  panelOrigin: string
  /** Document to watch (default: the global one). */
  document?: Document
}

function parse(mark: string): { collection: string; id: string; field: string } | null {
  const [collection, id, field, ...rest] = mark.split(':')
  if (rest.length || !collection || !id || !field || !NAME.test(collection) || !NAME.test(field)) return null
  return { collection, id, field }
}

/**
 * Turns on click-to-edit inside the panel's preview frame. Returns a function
 * that turns it off again.
 */
export function enableVisualEditing(options: VisualEditingOptions): () => void {
  const doc = options.document ?? (typeof document === 'undefined' ? undefined : document)
  const win = doc?.defaultView
  if (!doc || !win || win.parent === win) return () => {}
  let origin: string
  try {
    origin = new URL(options.panelOrigin).origin
  } catch {
    throw new Error('panelOrigin must be a URL such as https://admin.example.com')
  }
  const style = doc.createElement('style')
  style.textContent = `[${ATTR}]{cursor:pointer}[${ATTR}]:hover{outline:2px dashed #059669;outline-offset:2px}`
  doc.head.appendChild(style)
  const onClick = (e: MouseEvent) => {
    const el = (e.target as Element | null)?.closest?.(`[${ATTR}]`)
    const mark = el?.getAttribute(ATTR)
    const parsed = mark ? parse(mark) : null
    if (!parsed) return
    e.preventDefault()
    e.stopPropagation()
    win.parent.postMessage({ type: 'majan:edit', ...parsed }, origin)
  }
  doc.addEventListener('click', onClick, true)
  return () => {
    doc.removeEventListener('click', onClick, true)
    style.remove()
  }
}

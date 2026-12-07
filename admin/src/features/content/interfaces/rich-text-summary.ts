// Plain text of a rich text document, without loading the editor.

interface Node { type?: string; text?: string; content?: Node[] }

/** The document's text, for table cells and excerpts. */
export function richTextSummary(doc: unknown, max = 120): string {
  const out: string[] = []
  const walk = (n: Node) => {
    if (n.type === 'text' && n.text) out.push(n.text)
    for (const c of n.content ?? []) walk(c)
    if (n.type === 'paragraph' || n.type === 'heading') out.push(' ')
  }
  if (doc && typeof doc === 'object') walk(doc as Node)
  const text = out.join('').replace(/\s+/g, ' ').trim()
  return text.length > max ? `${text.slice(0, max)}…` : text
}

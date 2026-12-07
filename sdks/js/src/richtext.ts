// Rendering of rich text fields (the `rich_text` interface) to HTML.
// The server already refuses unknown nodes and unsafe links; the renderer
// still escapes every text and attribute and drops anything it does not
// know, so its output is safe to put in a page as is.

/** A rich text node as the API returns it. */
export interface RichTextNode {
  type: string
  attrs?: Record<string, unknown>
  content?: RichTextNode[]
  text?: string
  marks?: { type: string; attrs?: Record<string, unknown> }[]
}

export interface RenderOptions {
  /** Rewrites image addresses, for a CDN or resized copies. */
  imageUrl?: (src: string) => string
  /** Extra `rel` for links; default `noopener noreferrer nofollow`. */
  linkRel?: string
}

const SAFE_LINK = /^(https?:\/\/[^/\s\\]|mailto:\S|\/(?!\/)|#\S)/i
const SAFE_SRC = /^(https?:\/\/[^/\s\\]|\/(?!\/))/i

const escapeHtml = (s: string) =>
  s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&#39;')

const str = (v: unknown) => (typeof v === 'string' ? v : '')

function blockAttrs(n: RichTextNode): string {
  const a = n.attrs ?? {}
  const align = str(a.textAlign)
  const dir = str(a.dir)
  let out = ` dir="${['ltr', 'rtl', 'auto'].includes(dir) ? dir : 'auto'}"`
  if (['left', 'right', 'center', 'justify', 'start', 'end'].includes(align)) out += ` style="text-align:${align}"`
  return out
}

function marks(text: string, n: RichTextNode, o: RenderOptions): string {
  let html = escapeHtml(text)
  for (const m of n.marks ?? []) {
    switch (m.type) {
      case 'bold': html = `<strong>${html}</strong>`; break
      case 'italic': html = `<em>${html}</em>`; break
      case 'underline': html = `<u>${html}</u>`; break
      case 'strike': html = `<s>${html}</s>`; break
      case 'code': html = `<code>${html}</code>`; break
      case 'subscript': html = `<sub>${html}</sub>`; break
      case 'superscript': html = `<sup>${html}</sup>`; break
      case 'link': {
        const href = str(m.attrs?.href)
        if (SAFE_LINK.test(href)) {
          const blank = m.attrs?.target === '_blank' ? ' target="_blank"' : ''
          html = `<a href="${escapeHtml(href)}"${blank} rel="${escapeHtml(o.linkRel ?? 'noopener noreferrer nofollow')}">${html}</a>`
        }
        break
      }
    }
  }
  return html
}

function node(n: RichTextNode, o: RenderOptions): string {
  const inner = () => (n.content ?? []).map((c) => node(c, o)).join('')
  switch (n.type) {
    case 'doc': return inner()
    case 'text': return marks(str(n.text), n, o)
    case 'paragraph': return `<p${blockAttrs(n)}>${inner()}</p>`
    case 'heading': {
      const level = Math.min(6, Math.max(1, Number(n.attrs?.level) || 2))
      return `<h${level}${blockAttrs(n)}>${inner()}</h${level}>`
    }
    case 'bulletList': return `<ul>${inner()}</ul>`
    case 'orderedList': {
      const start = Number(n.attrs?.start)
      return `<ol${Number.isInteger(start) && start !== 1 ? ` start="${start}"` : ''}>${inner()}</ol>`
    }
    case 'listItem': return `<li>${inner()}</li>`
    case 'blockquote': return `<blockquote dir="auto">${inner()}</blockquote>`
    case 'codeBlock': {
      const lang = str(n.attrs?.language).replace(/[^\w+#-]/g, '')
      return `<pre dir="ltr"><code${lang ? ` class="language-${lang}"` : ''}>${(n.content ?? []).map((c) => escapeHtml(str(c.text))).join('')}</code></pre>`
    }
    case 'horizontalRule': return '<hr>'
    case 'hardBreak': return '<br>'
    case 'image': {
      const src = str(n.attrs?.src)
      if (!SAFE_SRC.test(src)) return ''
      const url = o.imageUrl ? o.imageUrl(src) : src
      const alt = escapeHtml(str(n.attrs?.alt))
      const title = str(n.attrs?.title) ? ` title="${escapeHtml(str(n.attrs?.title))}"` : ''
      return `<img src="${escapeHtml(url)}" alt="${alt}"${title} loading="lazy">`
    }
    default: return ''
  }
}

/** HTML for a rich text value; empty for `null` or anything not a document. */
export function renderRichText(doc: unknown, options: RenderOptions = {}): string {
  if (!doc || typeof doc !== 'object' || (doc as RichTextNode).type !== 'doc') return ''
  return node(doc as RichTextNode, options)
}

/** The text of a rich text value, blocks on their own lines. */
export function richTextToPlain(doc: unknown): string {
  const out: string[] = []
  const walk = (n: RichTextNode) => {
    if (n.type === 'text') out.push(str(n.text))
    else if (n.type === 'hardBreak') out.push('\n')
    for (const c of n.content ?? []) walk(c)
    if (['paragraph', 'heading', 'codeBlock'].includes(n.type)) out.push('\n')
  }
  if (doc && typeof doc === 'object') walk(doc as RichTextNode)
  return out.join('').trim()
}

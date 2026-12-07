// A small Markdown renderer for previews. It builds React elements (never
// HTML strings), so nothing in the text can inject markup or scripts; links
// are kept only for http(s) and mailto addresses.
import type { ReactNode } from 'react'

const SAFE_URL = /^(https?:\/\/|mailto:)/i

function inline(text: string, key: string): ReactNode[] {
  const out: ReactNode[] = []
  const re = /(\*\*([^*]+)\*\*|\*([^*]+)\*|`([^`]+)`|\[([^\]]+)\]\(([^)\s]+)\))/g
  let last = 0
  let m: RegExpExecArray | null
  let i = 0
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index))
    const k = `${key}-${i++}`
    if (m[2]) out.push(<strong key={k}>{m[2]}</strong>)
    else if (m[3]) out.push(<em key={k}>{m[3]}</em>)
    else if (m[4]) out.push(<code key={k} className="rounded bg-muted px-1 font-mono text-[0.9em]">{m[4]}</code>)
    else if (m[5]) {
      out.push(
        SAFE_URL.test(m[6])
          ? <a key={k} href={m[6]} target="_blank" rel="noopener noreferrer nofollow" className="text-primary underline">{m[5]}</a>
          : m[5],
      )
    }
    last = re.lastIndex
  }
  if (last < text.length) out.push(text.slice(last))
  return out
}

export function Markdown({ source }: { source: string }) {
  const lines = source.replace(/\r\n?/g, '\n').split('\n')
  const blocks: ReactNode[] = []
  let i = 0
  while (i < lines.length) {
    const line = lines[i]
    const k = `b${i}`
    if (line.startsWith('```')) {
      const body: string[] = []
      i++
      while (i < lines.length && !lines[i].startsWith('```')) body.push(lines[i++])
      i++
      blocks.push(<pre key={k} dir="ltr" className="overflow-x-auto rounded-md bg-muted p-3 font-mono text-[13px]">{body.join('\n')}</pre>)
      continue
    }
    const h = /^(#{1,3})\s+(.*)$/.exec(line)
    if (h) {
      const cls = ['text-xl font-semibold', 'text-lg font-semibold', 'text-base font-semibold'][h[1].length - 1]
      const Tag = (['h2', 'h3', 'h4'] as const)[h[1].length - 1]
      blocks.push(<Tag key={k} className={cls}>{inline(h[2], k)}</Tag>)
      i++
      continue
    }
    if (/^\s*([-*]|\d+\.)\s+/.test(line)) {
      const ordered = /^\s*\d+\./.test(line)
      const items: ReactNode[] = []
      while (i < lines.length && /^\s*([-*]|\d+\.)\s+/.test(lines[i])) {
        items.push(<li key={i}>{inline(lines[i].replace(/^\s*([-*]|\d+\.)\s+/, ''), `l${i}`)}</li>)
        i++
      }
      blocks.push(ordered
        ? <ol key={k} className="list-decimal space-y-1 ps-6">{items}</ol>
        : <ul key={k} className="list-disc space-y-1 ps-6">{items}</ul>)
      continue
    }
    if (line.startsWith('>')) {
      const body: string[] = []
      while (i < lines.length && lines[i].startsWith('>')) body.push(lines[i++].replace(/^>\s?/, ''))
      blocks.push(<blockquote key={k} className="border-s-2 border-primary/40 ps-3 text-muted-foreground">{inline(body.join(' '), k)}</blockquote>)
      continue
    }
    if (!line.trim()) {
      i++
      continue
    }
    const para: string[] = []
    while (i < lines.length && lines[i].trim() && !/^(#{1,3}\s|```|>|\s*([-*]|\d+\.)\s)/.test(lines[i])) para.push(lines[i++])
    blocks.push(<p key={k}>{inline(para.join(' '), k)}</p>)
  }
  return <div dir="auto" className="space-y-3 text-sm leading-relaxed">{blocks}</div>
}

/** Plain first line of Markdown, for table cells. */
export function markdownSummary(source: string): string {
  const line = source.split('\n').find((l) => l.trim() && !l.startsWith('```')) ?? ''
  return line.replace(/^#{1,3}\s+|^>\s?|^\s*([-*]|\d+\.)\s+/, '').replace(/\*\*|\*|`/g, '').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
}

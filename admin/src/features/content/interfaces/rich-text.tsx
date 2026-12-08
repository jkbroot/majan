// Rich text editor (Tiptap). The value is the editor's JSON document, never
// HTML; the server checks it against a fixed schema (`majan_core::richtext`).
// Every paragraph takes its own direction from its text, so Arabic and
// English lines sit side by side.
import Image from '@tiptap/extension-image'
import TextAlign from '@tiptap/extension-text-align'
import { EditorContent, type JSONContent, useEditor, useEditorState } from '@tiptap/react'
import StarterKit from '@tiptap/starter-kit'
import {
  AlignCenter, AlignLeft, AlignRight, Bold, Code2, Heading2, Heading3, ImagePlus, Italic, Link2, List, ListOrdered,
  Minus, Quote, Redo2, SquareCode, Strikethrough, Underline, Undo2,
} from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'

import { askText, tell } from '@/components/ui/confirm'
import { Dialog } from '@/components/ui/dialog'
import { cn } from '@/lib/cn'

import { FileBrowser } from '../../files/library-page'

/** Links the server accepts: http(s), mailto, site paths and anchors. */
export const SAFE_LINK = /^(https?:\/\/[^/\s\\]|mailto:\S|\/(?!\/)|#\S)/i

const same = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null)

export function RichTextEditor({ value, onChange, readonly, images = false, nullable = true, compact = false }: {
  value: unknown
  onChange: (v: unknown) => void
  readonly: boolean
  images?: boolean
  nullable?: boolean
  compact?: boolean
}) {
  const { t } = useTranslation()
  const [browsing, setBrowsing] = useState(false)
  // The editor keeps the callbacks it was created with; read the latest ones.
  const latest = useRef({ onChange, nullable })
  useEffect(() => { latest.current = { onChange, nullable } })
  const editor = useEditor({
    extensions: [
      StarterKit.configure({
        heading: { levels: [2, 3, 4] },
        link: { openOnClick: false, autolink: true, defaultProtocol: 'https', isAllowedUri: (url) => SAFE_LINK.test(url) },
      }),
      TextAlign.configure({ types: ['heading', 'paragraph'] }),
      ...(images ? [Image.configure({ inline: false, allowBase64: false })] : []),
    ],
    content: (value as JSONContent) ?? '',
    editable: !readonly,
    editorProps: { attributes: { class: cn('rt-content px-3 py-2.5 outline-none', compact ? 'min-h-20' : 'min-h-40'), dir: 'auto' } },
    onUpdate: ({ editor }) => {
      const { onChange, nullable } = latest.current
      onChange(editor.isEmpty ? (nullable ? null : { type: 'doc', content: [] }) : editor.getJSON())
    },
  })

  // Values set from outside (another version, a reset) replace the content.
  useEffect(() => {
    if (!editor || editor.isDestroyed) return
    const current = editor.isEmpty ? null : editor.getJSON()
    if (!same(current, value) && !(value && typeof value === 'object' && editor.isEmpty && !(value as JSONContent).content?.length)) {
      editor.commands.setContent((value as JSONContent) ?? '', { emitUpdate: false })
    }
  }, [editor, value])
  useEffect(() => { editor?.setEditable(!readonly) }, [editor, readonly])

  const state = useEditorState({
    editor,
    selector: ({ editor: e }) => (e ? {
      bold: e.isActive('bold'), italic: e.isActive('italic'), underline: e.isActive('underline'), strike: e.isActive('strike'),
      code: e.isActive('code'), h2: e.isActive('heading', { level: 2 }), h3: e.isActive('heading', { level: 3 }),
      bullet: e.isActive('bulletList'), ordered: e.isActive('orderedList'), quote: e.isActive('blockquote'),
      codeBlock: e.isActive('codeBlock'), link: e.isActive('link'),
      left: e.isActive({ textAlign: 'left' }), center: e.isActive({ textAlign: 'center' }), right: e.isActive({ textAlign: 'right' }),
      undo: e.can().undo(), redo: e.can().redo(),
    } : null),
  })

  if (!editor) return null
  const chain = () => editor.chain().focus()
  const setLink = async () => {
    const prev = (editor.getAttributes('link').href as string | undefined) ?? 'https://'
    const href = await askText(t('iface.ui.rt_link_prompt'), { initial: prev, allowEmpty: true, ltr: true })
    if (href === null) return
    if (!href.trim()) return chain().extendMarkRange('link').unsetLink().run()
    if (!SAFE_LINK.test(href.trim())) return void tell(t('iface.ui.rt_bad_link'))
    chain().extendMarkRange('link').setLink({ href: href.trim() }).run()
  }

  const tools: ([ReactNode, string, () => void, boolean?, boolean?] | null)[] = [
    [<Bold key="b" />, 'bold', () => chain().toggleBold().run(), state?.bold],
    [<Italic key="i" />, 'italic', () => chain().toggleItalic().run(), state?.italic],
    [<Underline key="u" />, 'underline', () => chain().toggleUnderline().run(), state?.underline],
    [<Strikethrough key="s" />, 'strike', () => chain().toggleStrike().run(), state?.strike],
    [<Code2 key="c" />, 'code', () => chain().toggleCode().run(), state?.code],
    [<Link2 key="a" />, 'link', setLink, state?.link],
    null,
    [<Heading2 key="h2" />, 'h2', () => chain().toggleHeading({ level: 2 }).run(), state?.h2],
    [<Heading3 key="h3" />, 'h3', () => chain().toggleHeading({ level: 3 }).run(), state?.h3],
    [<List key="ul" />, 'bullet', () => chain().toggleBulletList().run(), state?.bullet],
    [<ListOrdered key="ol" />, 'ordered', () => chain().toggleOrderedList().run(), state?.ordered],
    [<Quote key="q" />, 'quote', () => chain().toggleBlockquote().run(), state?.quote],
    [<SquareCode key="cb" />, 'code_block', () => chain().toggleCodeBlock().run(), state?.codeBlock],
    [<Minus key="hr" />, 'rule', () => chain().setHorizontalRule().run()],
    ...(images ? [[<ImagePlus key="img" />, 'image', () => setBrowsing(true)] as [ReactNode, string, () => void]] : []),
    null,
    // Physical alignment on purpose: these are the visual choices the reader sees.
    [<AlignRight key="ar" />, 'align_right', () => (state?.right ? chain().unsetTextAlign() : chain().setTextAlign('right')).run(), state?.right],
    [<AlignCenter key="ac" />, 'align_center', () => (state?.center ? chain().unsetTextAlign() : chain().setTextAlign('center')).run(), state?.center],
    [<AlignLeft key="al" />, 'align_left', () => (state?.left ? chain().unsetTextAlign() : chain().setTextAlign('left')).run(), state?.left],
    null,
    [<Undo2 key="un" className="rtl:-scale-x-100" />, 'undo', () => chain().undo().run(), false, !state?.undo],
    [<Redo2 key="re" className="rtl:-scale-x-100" />, 'redo', () => chain().redo().run(), false, !state?.redo],
  ]

  return (
    <div className={cn('overflow-hidden rounded-md border border-input bg-card shadow-xs focus-within:border-primary', readonly && 'opacity-80')}>
      {!readonly && (
        <div role="toolbar" aria-label={t('iface.rich_text.name')} className="flex flex-wrap items-center gap-0.5 border-b bg-muted/30 px-1.5 py-1">
          {tools.map((tool, i) => tool === null ? (
            <span key={`sep-${i}`} className="mx-1 h-5 w-px bg-border" aria-hidden />
          ) : (
            <button key={tool[1]} type="button" onClick={tool[2]} title={t(`iface.ui.rt_${tool[1]}`)} aria-label={t(`iface.ui.rt_${tool[1]}`)}
              aria-pressed={tool[3] ?? undefined} disabled={tool[4]}
              className={cn('grid size-7 cursor-pointer place-items-center rounded text-muted-foreground hover:bg-accent hover:text-foreground disabled:cursor-default disabled:opacity-40 [&_svg]:size-4',
                tool[3] && 'bg-primary/15 text-primary hover:bg-primary/20 hover:text-primary')}>
              {tool[0]}
            </button>
          ))}
        </div>
      )}
      <EditorContent editor={editor} />
      {images && (
        <Dialog wide open={browsing} onClose={() => setBrowsing(false)} title={t('files.choose')}>
          {browsing && (
            <FileBrowser
              kind="image"
              onPick={(f) => {
                setBrowsing(false)
                if (f.visibility !== 'public') return void tell(t('iface.ui.rt_private_image'))
                chain().setImage({ src: f.url, alt: f.original_name.replace(/\.[^.]+$/, '') }).run()
              }}
            />
          )}
        </Dialog>
      )}
    </div>
  )
}

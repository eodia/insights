'use client'

import { FileImage, FileSpreadsheet, FileText, Paperclip, Presentation, X } from 'lucide-react'
import { type ClipboardEvent, type DragEvent, useRef, useState } from 'react'
import { toast } from 'sonner'
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog'
import { Hint } from '@/components/ui/tooltip'
import { $t, intlLocale } from '@/lib/i18n'
import { cn } from '@/lib/utils'

/**
 * Les pièces jointes d'un message au copilote ou à l'assistant : PDF, Excel, Word, PowerPoint,
 * texte, CSV, images. Lues dans le navigateur et envoyées avec le message ; l'API les lit.
 */

/** A file attached to the message being written. */
export interface Attached {
  readonly id: string
  readonly name: string
  readonly size: number
  readonly type: string
  /** The file, in base64. */
  readonly data: string
  /** An image, as a `data:` address: its thumbnail. */
  readonly src?: string
}

/** An attachment as a conversation shows it, sent or read back. */
export interface AttachmentShown {
  readonly name: string
  readonly format?: string
  /** An image, as a `data:` address. */
  readonly src?: string
}

const MAX_FILES = 5
const MAX_BYTES = 10 * 1024 * 1024
const MAX_TOTAL_BYTES = 20 * 1024 * 1024
const MAX_IMAGE_BYTES = 5 * 1024 * 1024
const IMAGES = ['png', 'jpg', 'jpeg', 'gif', 'webp']
const EXTENSIONS = [
  'pdf',
  'xlsx',
  'xlsm',
  'docx',
  'pptx',
  'csv',
  'tsv',
  'txt',
  'md',
  'markdown',
  'json',
  'xml',
  'sql',
  'log',
  'yaml',
  'yml',
  'html',
  'htm',
  ...IMAGES,
]
export const ACCEPT = EXTENSIONS.map((e) => `.${e}`).join(',')

const extensionOf = (name: string) => /\.([a-z0-9]+)$/i.exec(name)?.[1]?.toLowerCase() ?? ''

function readDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result))
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(file)
  })
}

/** The files of the message being written: added by the button, a drop or a paste. */
export function useAttachments() {
  const [files, setFiles] = useState<Attached[]>([])
  const [dragging, setDragging] = useState(false)
  const count = useRef(0)
  count.current = files.length
  const bytes = useRef(0)
  bytes.current = files.reduce((n, f) => n + f.size, 0)
  const add = async (list: Iterable<File>) => {
    const picked: Attached[] = []
    let total = bytes.current
    for (const file of list) {
      const ext = extensionOf(file.name)
      if (!EXTENSIONS.includes(ext)) {
        toast.error(
          $t(
            '{name} : format non pris en charge. Joignez un PDF, un classeur Excel (.xlsx), un document Word ou PowerPoint, un fichier texte ou CSV, ou une image.',
            { name: file.name },
          ),
        )
        continue
      }
      if (file.size > (IMAGES.includes(ext) ? MAX_IMAGE_BYTES : MAX_BYTES)) {
        toast.error(
          IMAGES.includes(ext)
            ? $t('{name} : une image ne dépasse pas 5 Mo.', { name: file.name })
            : $t('{name} : un fichier ne dépasse pas 10 Mo.', { name: file.name }),
        )
        continue
      }
      if (count.current + picked.length >= MAX_FILES) {
        toast.error($t('5 pièces jointes au plus par message.'))
        break
      }
      if (total + file.size > MAX_TOTAL_BYTES) {
        toast.error(
          $t('{name} : les pièces jointes d’un message ne dépassent pas 20 Mo en tout.', {
            name: file.name,
          }),
        )
        continue
      }
      try {
        const url = await readDataUrl(file)
        const data = url.replace(/^data:[^,]*,/, '')
        const image = IMAGES.includes(ext)
        picked.push({
          id: `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`,
          name: file.name,
          size: file.size,
          type: file.type,
          data,
          ...(image
            ? { src: `data:${file.type || `image/${ext === 'jpg' ? 'jpeg' : ext}`};base64,${data}` }
            : {}),
        })
        total += file.size
      } catch {
        toast.error($t('Lecture de {name} impossible.', { name: file.name }))
      }
    }
    if (picked.length) setFiles((f) => [...f, ...picked].slice(0, MAX_FILES))
  }
  return {
    files,
    dragging,
    add,
    remove: (id: string) => setFiles((f) => f.filter((x) => x.id !== id)),
    clear: () => setFiles([]),
    /** What the API takes, with the message. */
    payload: () => files.map((f) => ({ name: f.name, type: f.type || null, data: f.data })),
    /** Drop files on the field to attach them. */
    dropZone: {
      onDragOver: (e: DragEvent) => {
        if (!e.dataTransfer.types.includes('Files')) return
        e.preventDefault()
        setDragging(true)
      },
      onDragLeave: (e: DragEvent) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDragging(false)
      },
      onDrop: (e: DragEvent) => {
        if (!e.dataTransfer.files.length) return
        e.preventDefault()
        setDragging(false)
        void add(e.dataTransfer.files)
      },
    },
    /** A file pasted in the field — a screenshot, say — is attached. */
    onPaste: (e: ClipboardEvent) => {
      if (!e.clipboardData.files.length) return
      e.preventDefault()
      void add(e.clipboardData.files)
    },
  }
}

export type Attachments = ReturnType<typeof useAttachments>

/** The paper clip that opens the file picker. */
export function AttachButton({
  attachments,
  disabled,
  className,
}: {
  attachments: Attachments
  disabled?: boolean
  className?: string
}) {
  const input = useRef<HTMLInputElement>(null)
  return (
    <>
      <input
        ref={input}
        type="file"
        multiple
        accept={ACCEPT}
        hidden
        onChange={(e) => {
          if (e.target.files) void attachments.add(e.target.files)
          e.target.value = ''
        }}
      />
      <Hint label={$t('Joindre des fichiers (PDF, Excel, Word, images…)')}>
        <button
          type="button"
          disabled={disabled}
          onClick={() => input.current?.click()}
          aria-label={$t('Joindre des fichiers')}
          className={cn(
            'flex size-8 items-center justify-center rounded-full text-muted-foreground transition-colors hover:bg-muted hover:text-foreground disabled:opacity-50',
            className,
          )}
        >
          <Paperclip className="size-4" />
        </button>
      </Hint>
    </>
  )
}

function iconOf(name: string, format?: string) {
  const ext = extensionOf(name)
  if (format === 'image' || IMAGES.includes(ext)) return FileImage
  if (format === 'Excel' || ['xlsx', 'xlsm', 'csv', 'tsv'].includes(ext)) return FileSpreadsheet
  if (format === 'PowerPoint' || ext === 'pptx') return Presentation
  return FileText
}

const sizeOf = (bytes: number) => {
  const mega = bytes >= 1024 * 1024
  return new Intl.NumberFormat(intlLocale(), {
    style: 'unit',
    unit: mega ? 'megabyte' : 'kilobyte',
    maximumFractionDigits: mega ? 1 : 0,
  }).format(mega ? bytes / 1024 / 1024 : Math.max(1, bytes / 1024))
}

/** The attached files: images as thumbnails, opened in full on a click; the others as chips. */
export function AttachmentChips({
  files,
  onRemove,
  tone = 'muted',
  className,
}: {
  files: readonly (AttachmentShown & { id?: string; size?: number })[]
  onRemove?: (id: string) => void
  /** On a coloured bubble, the chips stand out in white. */
  tone?: 'muted' | 'onPrimary'
  className?: string
}) {
  const [open, setOpen] = useState<AttachmentShown | null>(null)
  if (!files.length) return null
  const remove = (f: { id?: string; name: string }) =>
    onRemove && f.id ? (
      <button
        type="button"
        onClick={() => onRemove(f.id as string)}
        aria-label={$t('Retirer {name}', { name: f.name })}
        className="shrink-0 rounded opacity-60 hover:opacity-100"
      >
        <X className="size-3" />
      </button>
    ) : null
  return (
    <div className={cn('flex flex-wrap items-end gap-1.5', className)}>
      {files.map((f, i) => {
        if (f.src) {
          return (
            <span key={f.id ?? i} className="group/thumb relative">
              <button
                type="button"
                onClick={() => setOpen(f)}
                aria-label={$t('Ouvrir {name}', { name: f.name })}
                title={f.name}
                className={cn(
                  'block size-16 overflow-hidden rounded-lg border bg-muted transition-opacity hover:opacity-90',
                  tone === 'onPrimary' && 'border-primary-foreground/30',
                )}
              >
                {/* biome-ignore lint/performance/noImgElement: a data: address the browser holds, nothing to optimize */}
                <img src={f.src} alt={f.name} className="size-full object-cover" />
              </button>
              {onRemove && f.id ? (
                <button
                  type="button"
                  onClick={() => onRemove(f.id as string)}
                  aria-label={$t('Retirer {name}', { name: f.name })}
                  className="absolute -top-1.5 -right-1.5 flex size-5 items-center justify-center rounded-full border bg-background text-muted-foreground shadow-sm hover:text-foreground"
                >
                  <X className="size-3" />
                </button>
              ) : null}
            </span>
          )
        }
        const Icon = iconOf(f.name, f.format)
        return (
          <span
            key={f.id ?? i}
            className={cn(
              'inline-flex max-w-[240px] items-center gap-1.5 rounded-lg px-2 py-1 text-[12px]',
              tone === 'onPrimary'
                ? 'bg-primary-foreground/15 text-primary-foreground'
                : 'border bg-background/80 text-foreground',
            )}
          >
            <Icon className={cn('size-3.5 shrink-0', tone === 'muted' && 'text-primary')} />
            <span className="truncate">{f.name}</span>
            {f.size !== undefined ? (
              <span className="shrink-0 opacity-60">{sizeOf(f.size)}</span>
            ) : null}
            {remove(f)}
          </span>
        )
      })}
      <Dialog open={!!open} onOpenChange={(v) => !v && setOpen(null)}>
        <DialogContent className="w-auto max-w-[min(92vw,1200px)] gap-3 p-3">
          <DialogTitle className="truncate pr-8 text-sm font-medium">{open?.name}</DialogTitle>
          {open?.src ? (
            // biome-ignore lint/performance/noImgElement: a data: address the browser holds, nothing to optimize
            <img
              src={open.src}
              alt={open.name}
              className="max-h-[80vh] max-w-full rounded-md object-contain"
            />
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  )
}

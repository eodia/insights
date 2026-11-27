'use client'

import type { Folder, ItemSummary } from '@eodia/contracts'
import { useQuery } from '@tanstack/react-query'
import { Check, FolderClosed, LayoutDashboard, Loader2, Search } from 'lucide-react'
import { Fragment, type ReactNode, useEffect, useId, useMemo, useRef, useState } from 'react'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { api } from '@/lib/api'
import { folderLabel } from '@/lib/folders'
import { $t, intlLocale } from '@/lib/i18n'
import { useFolders, useMe } from '@/lib/queries'
import { cn } from '@/lib/utils'

/** Every dashboard one can see — the pickers below sort and filter them here. */
export const useAllDashboards = (enabled = true) =>
  useQuery({
    queryKey: ['all-dashboards'],
    queryFn: () =>
      api.get<{ items: ItemSummary[] }>('/v1/search?q=&kind=dashboard').then((r) => r.items),
    enabled,
  })

/** Lowercased and stripped of accents, so `ete` finds `Été` — as the combobox does. */
const fold = (text: string) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

export interface DashboardGroup {
  /** The folder's id; `''` for the dashboards whose folder is not visible here. */
  readonly key: string
  /** Its path, « Ventes / Régions ». */
  readonly label: string
  readonly items: readonly ItemSummary[]
}

/**
 * The dashboards by folder: one's own folder first, then the others by path, each sorted by
 * name. A text keeps the dashboards where every word of it is found — in the name, the
 * description or the folder's path, so `ventes` lists the folder « Ventes » — names starting
 * with it first.
 */
export function groupDashboards(
  dashboards: readonly ItemSummary[],
  folders: readonly Folder[],
  me: string | null | undefined,
  query = '',
): DashboardGroup[] {
  const byId = new Map(folders.map((f) => [f.id, f]))
  const paths = new Map<string, string>()
  const pathOf = (f: Folder, seen = new Set<string>()): string => {
    const known = paths.get(f.id)
    if (known !== undefined) return known
    seen.add(f.id)
    const parent = f.parent && !seen.has(f.parent) ? byId.get(f.parent) : undefined
    const name = folderLabel(f, me)
    const path = parent ? `${pathOf(parent, seen)} / ${name}` : name
    paths.set(f.id, path)
    return path
  }
  const collator = new Intl.Collator(intlLocale(), { numeric: true, sensitivity: 'base' })
  const needle = fold(query.trim())
  const words = needle.split(/\s+/).filter(Boolean)

  const groups = new Map<string, { label: string; mine: boolean; items: ItemSummary[] }>()
  for (const d of dashboards) {
    const folder = d.folder ? byId.get(d.folder) : undefined
    const key = folder?.id ?? ''
    const label = folder ? pathOf(folder) : $t('Autres dossiers')
    if (words.length > 0) {
      const haystack = fold(`${d.name} ${d.description ?? ''} ${label}`)
      if (!words.every((w) => haystack.includes(w))) continue
    }
    let group = groups.get(key)
    if (!group) {
      group = { label, mine: !!folder?.personal && folder.personal === me, items: [] }
      groups.set(key, group)
    }
    group.items.push(d)
  }

  const rank = (d: ItemSummary) => {
    if (!needle) return 0
    const name = fold(d.name)
    if (name.startsWith(needle)) return 0
    return name.includes(needle) ? 1 : 2
  }
  return [...groups.entries()]
    .sort(([ka, a], [kb, b]) => {
      if (a.mine !== b.mine) return a.mine ? -1 : 1
      // The dashboards whose folder is not visible come last.
      if (!ka !== !kb) return ka ? -1 : 1
      return collator.compare(a.label, b.label)
    })
    .map(([key, g]) => ({
      key,
      label: g.label,
      items: g.items.sort((a, b) => rank(a) - rank(b) || collator.compare(a.name, b.name)),
    }))
}

/** The text with the first place the typed text is found in it, ignoring accents, marked. */
function marked(text: string, query: string): ReactNode {
  const needle = fold(query.trim())
  if (!needle) return text
  // Folded one character at a time, to know which character each folded one comes from.
  let folded = ''
  const from: number[] = []
  for (let i = 0; i < text.length; ) {
    const char = String.fromCodePoint(text.codePointAt(i) as number)
    const f = fold(char)
    for (let k = 0; k < f.length; k++) from.push(i)
    folded += f
    i += char.length
  }
  const at = folded.indexOf(needle)
  if (at < 0) return text
  const start = from[at] as number
  const end = from[at + needle.length] ?? text.length
  return (
    <>
      {text.slice(0, start)}
      <mark className="rounded-sm bg-primary/15 text-inherit">{text.slice(start, end)}</mark>
      {text.slice(end)}
    </>
  )
}

/**
 * Choosing a dashboard among many: a search box that narrows the list as one types, and the
 * dashboards sorted by folder under it. Focus stays in the box; the arrow keys move through
 * the list and Enter chooses, as in the combobox.
 */
export function DashboardPicker({
  value = null,
  onChange,
  current = null,
  currentLabel,
  autoFocus = false,
  className,
  listClassName,
}: {
  /** The dashboard chosen, checked in the list. */
  value?: string | null
  onChange: (dashboard: ItemSummary) => void
  /** The dashboard on screen, or the current place: listed first, with `currentLabel`. */
  current?: string | null
  currentLabel?: string
  autoFocus?: boolean
  className?: string
  /** Sizes the list: `max-h-60` by default. */
  listClassName?: string
}) {
  const [query, setQuery] = useState('')
  const [highlighted, setHighlighted] = useState(0)
  const listId = useId()
  const input = useRef<HTMLInputElement>(null)
  const dashboards = useAllDashboards()
  const { data: folders = [] } = useFolders()
  const { data: me } = useMe()

  const groups = useMemo(
    () => groupDashboards(dashboards.data ?? [], folders, me?.id, query),
    [dashboards.data, folders, me?.id, query],
  )
  const pinned = current ? groups.flatMap((g) => g.items).find((d) => d.id === current) : undefined
  const sections = [
    ...(pinned ? [{ key: 'current', label: null, items: [pinned] }] : []),
    ...groups
      .map((g) => ({ ...g, items: g.items.filter((d) => d.id !== current) }))
      .filter((g) => g.items.length > 0),
  ]
  const flat = sections.flatMap((s) => s.items)
  const active = Math.min(highlighted, Math.max(flat.length - 1, 0))

  useEffect(() => {
    if (autoFocus) input.current?.focus()
  }, [autoFocus])
  useEffect(() => {
    document.getElementById(`${listId}-${active}`)?.scrollIntoView({ block: 'nearest' })
  }, [listId, active])

  let index = -1
  return (
    <div className={cn('space-y-2', className)}>
      <div className="flex items-center gap-2 rounded-md border px-3 focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/25">
        <Search className="size-4 shrink-0 text-muted-foreground" />
        <input
          ref={input}
          role="combobox"
          aria-expanded
          aria-autocomplete="list"
          aria-controls={listId}
          aria-activedescendant={flat.length === 0 ? undefined : `${listId}-${active}`}
          aria-label={$t('Rechercher un tableau de bord…')}
          value={query}
          placeholder={$t('Rechercher un tableau de bord ou un dossier…')}
          onChange={(e) => {
            setQuery(e.target.value)
            setHighlighted(0)
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault()
              const d = flat[active]
              if (d) onChange(d)
              return
            }
            if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && flat.length > 0) {
              e.preventDefault()
              const step = e.key === 'ArrowDown' ? 1 : -1
              setHighlighted((active + step + flat.length) % flat.length)
            }
          }}
          className="h-9 min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-muted-foreground"
        />
        {dashboards.isFetching ? (
          <Loader2 className="size-4 shrink-0 animate-spin text-muted-foreground" />
        ) : null}
      </div>
      <div
        id={listId}
        role="listbox"
        aria-label={$t('Tableaux de bord')}
        className={cn(
          'scroll-discret overflow-y-auto rounded-md border',
          listClassName ?? 'max-h-60',
        )}
      >
        {sections.map((s) => (
          <Fragment key={s.key}>
            {s.label !== null ? (
              <div className="sticky top-0 z-10 flex items-center gap-1.5 border-b bg-muted/95 px-2 py-1 text-xs font-medium text-muted-foreground backdrop-blur">
                <FolderClosed className="size-3.5 shrink-0" />
                <span className="min-w-0 flex-1 truncate" title={s.label}>
                  {marked(s.label, query)}
                </span>
                <span className="shrink-0 tabular-nums">{s.items.length}</span>
              </div>
            ) : null}
            <div className="p-1">
              {s.items.map((d) => {
                index += 1
                const i = index
                return (
                  // biome-ignore lint/a11y/useFocusableInteractive: the options never take focus — see the list
                  <div
                    key={d.id}
                    id={`${listId}-${i}`}
                    role="option"
                    aria-selected={d.id === value}
                    // Keeps the caret in the search box.
                    onMouseDown={(e) => e.preventDefault()}
                    onMouseMove={() => i !== active && setHighlighted(i)}
                    onClick={() => onChange(d)}
                    className={cn(
                      'flex cursor-default scroll-mt-8 items-center gap-2 rounded-md px-2 py-1.5 text-sm select-none',
                      i === active && 'bg-accent text-accent-foreground',
                      d.id === value && 'font-medium text-primary',
                    )}
                  >
                    <LayoutDashboard className="size-4 shrink-0 text-muted-foreground" />
                    <span className="min-w-0 flex-1 truncate" title={d.name}>
                      {marked(d.name, query)}
                    </span>
                    {d.id === current && currentLabel ? (
                      <span className="shrink-0 text-[11px] text-primary">{currentLabel}</span>
                    ) : null}
                    {d.id === value ? <Check className="size-4 shrink-0 text-primary" /> : null}
                  </div>
                )
              })}
            </div>
          </Fragment>
        ))}
        {dashboards.isLoading ? (
          <Loader2 className="mx-auto my-4 size-4 animate-spin text-muted-foreground" />
        ) : flat.length === 0 ? (
          <p className="px-3 py-6 text-center text-sm text-muted-foreground">
            {query.trim() ? $t('Aucun résultat') : $t('Aucun tableau de bord')}
          </p>
        ) : null}
      </div>
    </div>
  )
}

/** « Ajouter à un tableau de bord » from a menu: the picker in a dialog, closed on choosing. */
export function DashboardPickerDialog({
  open,
  onOpenChange,
  title,
  description,
  current,
  currentLabel,
  onPick,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  description?: string
  current?: string | null
  currentLabel?: string
  onPick: (dashboard: ItemSummary) => void
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          {description ? <DialogDescription>{description}</DialogDescription> : null}
        </DialogHeader>
        <DashboardPicker
          autoFocus
          current={current}
          currentLabel={currentLabel}
          listClassName="max-h-[min(24rem,55vh)]"
          onChange={(d) => {
            onOpenChange(false)
            onPick(d)
          }}
        />
      </DialogContent>
    </Dialog>
  )
}

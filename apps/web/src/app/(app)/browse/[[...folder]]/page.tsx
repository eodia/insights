'use client'

import type { Folder, ItemKind, ItemSummary, LookColor } from '@eodia/contracts'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import {
  ArrowUpRight,
  BarChart3,
  Box,
  CornerLeftUp,
  FolderOpen,
  FolderPlus,
  LayoutDashboard,
  LayoutGrid,
  Loader2,
  MoreHorizontal,
  PanelRight,
  Search,
  Share2,
  Sigma,
} from 'lucide-react'
import Link from 'next/link'
import { use, useEffect, useMemo, useState } from 'react'
import { toast } from 'sonner'
import { StatusBadge } from '@/components/app/dashboard/status'
import { DashboardView, type Runner } from '@/components/app/dashboard/view'
import { SaveDialog } from '@/components/app/dialogs'
import { EmptyScene } from '@/components/app/empty-scene'
import { FavoriteBadge, FavoriteIcon } from '@/components/app/favorite-icon'
import { FolderMenu } from '@/components/app/folder-menu'
import {
  ItemMenu,
  outsideFields,
  SelectionBar,
  TickBox,
  useDeleteItems,
  useTicks,
} from '@/components/app/item-selection'
import { Avatar, Chip, ItemTile, KIND_LABELS, LookIcon } from '@/components/app/look'
import { itemHref } from '@/components/app/palette'
import { ShareDialog } from '@/components/app/share-dialog'
import { IconPicker } from '@/components/app/structure/pickers'
import { ResultFooter, Visualization } from '@/components/app/visualization'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Pane } from '@/components/ui/pane'
import { TabRow } from '@/components/ui/tab-row'
import { Hint } from '@/components/ui/tooltip'
import { api, type RunResult } from '@/lib/api'
import { withBase } from '@/lib/base-path'
import { draggable, useDropFolder } from '@/lib/dnd'
import { folderLabel } from '@/lib/folders'
import { $t, $tp, intlLocale } from '@/lib/i18n'
import { keys, useDashboard, useFolderItems, useFolders, useMe, useQuestion } from '@/lib/queries'
import { useRouter } from '@/lib/router'
import { idOf, useSlug } from '@/lib/slug'
import { useCrumbs } from '@/lib/store'
import { ThemeScope } from '@/lib/theme'
import { cn } from '@/lib/utils'
import { VIZ_LABELS } from '@/lib/viz'

type Tab = 'all' | ItemKind

const DETAILS_KEY = 'eodia:browse:details'

/** Whether the details pane shows, remembered in the browser when it can be. */
function useDetailsShown(): [boolean, () => void] {
  const [shown, setShown] = useState(true)
  useEffect(() => {
    try {
      if (localStorage.getItem(DETAILS_KEY) === '0') setShown(false)
    } catch {}
  }, [])
  const toggle = () =>
    setShown((v) => {
      try {
        localStorage.setItem(DETAILS_KEY, v ? '0' : '1')
      } catch {}
      return !v
    })
  return [shown, toggle]
}

function groupOf(iso: string): string {
  const d = new Date(iso)
  const today = new Date()
  const start = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime()
  const days = Math.round((start(today) - start(d)) / 86_400_000)
  if (days <= 0) return $t("Aujourd'hui")
  if (days === 1) return $t('Hier')
  if (days < 7) return $t('Cette semaine')
  if (days < 31) return $t('Ce mois-ci')
  return $t('Plus ancien')
}

function when(iso: string): string {
  const d = new Date(iso)
  const days = Math.round((Date.now() - d.getTime()) / 86_400_000)
  if (days < 1) return d.toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' })
  if (days < 2) return $t('Hier')
  if (days < 7) return $tp(days, '{count} j', '{count} j')
  return d.toLocaleDateString(intlLocale(), { day: 'numeric', month: 'short' })
}

function Row({
  item,
  active,
  ticked,
  ticking,
  onSelect,
  onTick,
  onDelete,
}: {
  item: ItemSummary
  active: boolean
  ticked: boolean
  /** Some row is ticked: every box shows. */
  ticking: boolean
  onSelect: () => void
  onTick: (range: boolean) => void
  onDelete: () => void
}) {
  return (
    // A div, not a button: Firefox does not drag a button.
    <div
      {...draggable({ kind: item.kind, id: item.id, name: item.name, folder: item.folder })}
      // biome-ignore lint/a11y/useSemanticElements: a button cannot be dragged everywhere
      role="button"
      tabIndex={0}
      aria-selected={ticked}
      onKeyDown={(e) => {
        if (e.key === 'Enter') window.location.href = withBase(itemHref(item))
        else if (e.key === ' ') {
          e.preventDefault()
          onSelect()
        } else if (e.key === 'Delete' && !ticking) {
          e.preventDefault()
          onDelete()
        }
      }}
      onClick={(e) => {
        // Shift: a range; Ctrl or ⌘: one more — the preview stays where it is.
        if (e.shiftKey) onTick(true)
        else if (e.ctrlKey || e.metaKey) onTick(false)
        else onSelect()
      }}
      // Shift ticks a range: no text selected on the way.
      onMouseDown={(e) => e.shiftKey && e.preventDefault()}
      onDoubleClick={() => (window.location.href = withBase(itemHref(item)))}
      className={cn(
        'relative flex w-full items-start gap-3 rounded-xl px-3 py-3 text-left transition-colors',
        active ? 'bg-muted' : ticked ? 'bg-primary/5' : 'hover:bg-muted/60',
      )}
    >
      {active ? (
        <span className="absolute inset-y-2 left-0 w-[3px] rounded-full bg-primary" />
      ) : null}
      <ItemTile
        kind={item.kind}
        className={cn(
          'transition-opacity',
          ticked || ticking ? 'opacity-0' : 'group-hover/row:opacity-0',
        )}
      />
      <div className="min-w-0 flex-1 space-y-1">
        <div className="flex items-center gap-2">
          <span className="flex-1 truncate font-semibold">{item.name}</span>
          <span className="shrink-0 text-xs text-muted-foreground">{when(item.updated_at)}</span>
        </div>
        <div className="truncate text-sm text-muted-foreground">
          {item.description ||
            (item.updated_by ? $t('Modifié par {name}', { name: item.updated_by.name }) : '')}
        </div>
        <div className="flex items-center gap-1.5">
          <Chip
            color={
              item.kind === 'dashboard'
                ? 'green'
                : item.kind === 'model'
                  ? 'violet'
                  : item.kind === 'metric'
                    ? 'amber'
                    : 'sky'
            }
          >
            {$t(KIND_LABELS[item.kind])}
          </Chip>
          {item.viz && item.kind === 'question' ? (
            <Chip>{$t(VIZ_LABELS[item.viz as keyof typeof VIZ_LABELS] ?? item.viz)}</Chip>
          ) : null}
          {item.bookmarked ? <FavoriteBadge /> : null}
          <StatusBadge status={item.status} compact />
          <span className="flex-1" />
          {item.updated_by ? (
            <Avatar name={item.updated_by.name} color={item.updated_by.color} size="sm" />
          ) : null}
        </div>
      </div>
    </div>
  )
}

/**
 * A sub-folder: opened by a click, filed elsewhere by a drag, and a place to drop items on. With
 * `menu`, a right click opens the folder's menu.
 */
function FolderTile({
  folder,
  label,
  draggableAs,
  icon,
  menu,
}: {
  folder: string | null
  label: string
  draggableAs?: Folder
  icon?: React.ReactNode
  menu?: Folder
}) {
  const drop = useDropFolder(folder, label)
  const href = folder ? `/browse/${folder}` : '/browse'
  const tile = (
    <Link
      href={href}
      {...(draggableAs
        ? draggable({ kind: 'folder', id: draggableAs.id, name: label, folder: draggableAs.parent })
        : {})}
      {...drop.props}
      className={cn(
        'flex items-center gap-2 rounded-lg border px-3 py-2.5 text-sm hover:bg-muted/60',
        drop.over && 'border-primary bg-primary/5 ring-2 ring-primary/30',
      )}
    >
      {icon}
      <span className="truncate">{label}</span>
    </Link>
  )
  return menu ? (
    <FolderMenu folder={menu} as="context">
      {tile}
    </FolderMenu>
  ) : (
    tile
  )
}

/**
 * The folder's name and pictogram. For those who may, the pictogram opens its icon and colour,
 * chosen in one place; « ⋯ » and a right click open its menu — its theme, its deletion.
 */
function FolderLook({ folder, label }: { folder: Folder; label: string }) {
  const qc = useQueryClient()
  const editable = folder.access === 'edit' || folder.access === 'manage'
  const patch = async (p: { icon?: string | null; color?: LookColor | null }) => {
    try {
      await api.patch(`/v1/folders/${folder.id}`, p)
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.folders }),
        qc.invalidateQueries({ queryKey: ['folder-items'] }),
      ])
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }
  const glyph = folder.icon ? (
    <LookIcon name={folder.icon} color={folder.color} className="size-5" />
  ) : (
    <FolderOpen className="size-4 text-muted-foreground" />
  )
  return (
    <div className="flex items-center gap-2 border-b px-3 py-2.5">
      {editable ? (
        <IconPicker
          value={folder.icon}
          color={folder.color}
          onChange={(icon) => void patch({ icon })}
          onColorChange={(color) => void patch({ color })}
          trigger={
            <button
              type="button"
              aria-label={$t('Changer le picto et la couleur')}
              className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted transition-shadow hover:ring-2 hover:ring-primary/40 focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
            >
              {glyph}
            </button>
          }
        />
      ) : (
        <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted">
          {glyph}
        </span>
      )}
      <span className="min-w-0 flex-1 truncate font-semibold">{label}</span>
      <FolderMenu folder={folder} as="dropdown">
        <Button variant="ghost" size="icon-sm" aria-label={$t('Actions du dossier')}>
          <MoreHorizontal className="size-4" />
        </Button>
      </FolderMenu>
    </div>
  )
}

/** A new sub-folder, named where it will appear. */
function NewFolderTile({ parent }: { parent: string | null }) {
  const qc = useQueryClient()
  const [editing, setEditing] = useState(false)
  const [name, setName] = useState('')
  const create = async () => {
    const n = name.trim()
    setEditing(false)
    setName('')
    if (!n) return
    try {
      await api.post<Folder>('/v1/folders', { name: n, parent })
      await Promise.all([
        qc.invalidateQueries({ queryKey: keys.folders }),
        qc.invalidateQueries({ queryKey: ['folder-items'] }),
      ])
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }
  if (editing) {
    return (
      <div className="flex items-center gap-2 rounded-lg border border-primary px-3 py-1.5 text-sm">
        <FolderPlus className="size-4 shrink-0 text-primary" />
        <input
          // biome-ignore lint/a11y/noAutofocus: the field appears on the click that asks for it
          autoFocus
          value={name}
          onChange={(e) => setName(e.target.value)}
          onBlur={create}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.currentTarget.blur()
            else if (e.key === 'Escape') {
              setName('')
              setEditing(false)
            }
          }}
          placeholder={$t('Nom du dossier')}
          aria-label={$t('Nom du dossier')}
          className="h-7 min-w-0 flex-1 bg-transparent outline-none"
        />
      </div>
    )
  }
  return (
    <button
      type="button"
      onClick={() => setEditing(true)}
      className="flex items-center gap-2 rounded-lg border border-dashed px-3 py-2.5 text-left text-sm text-muted-foreground hover:border-primary hover:text-primary"
    >
      <FolderPlus className="size-4 shrink-0" />
      <span className="truncate">{$t('Nouveau dossier')}</span>
    </button>
  )
}

function QuestionPreview({
  id,
  details,
  onToggleDetails,
}: {
  id: string
  details: boolean
  onToggleDetails: () => void
}) {
  const { data: q } = useQuestion(id)
  const run = useQuery({
    queryKey: ['preview-run', id],
    queryFn: ({ signal }) => api.post<RunResult>(`/v1/questions/${id}/run`, {}, { signal }),
    retry: false,
  })
  if (!q) return <Loader2 className="m-auto size-5 animate-spin text-muted-foreground" />
  return (
    <div className="flex h-full flex-col">
      <div className="flex items-start gap-3 border-b px-6 py-4">
        <ItemTile kind={q.type === 'question' ? 'question' : q.type} />
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-lg font-semibold">{q.name}</h2>
          {q.description ? <p className="text-sm text-muted-foreground">{q.description}</p> : null}
        </div>
        <Button asChild size="sm">
          <Link href={`/question/${id}`}>
            {$t('Ouvrir')} <ArrowUpRight />
          </Link>
        </Button>
        <Hint label={$t('Afficher ou masquer le détail')}>
          <Button
            size="icon-sm"
            variant={details ? 'secondary' : 'ghost'}
            onClick={onToggleDetails}
            aria-label={$t('Afficher ou masquer le détail')}
            aria-pressed={details}
            className="hidden xl:inline-flex"
          >
            <PanelRight />
          </Button>
        </Hint>
      </div>
      <div className="min-h-0 flex-1 p-4">
        {run.isLoading ? (
          <div className="flex h-full items-center justify-center">
            <Loader2 className="size-5 animate-spin text-muted-foreground" />
          </div>
        ) : run.error ? (
          <p className="rounded-lg bg-destructive/10 p-3 text-sm text-destructive">
            {(run.error as Error).message}
          </p>
        ) : run.data ? (
          <div className="h-full rounded-xl border p-3">
            <Visualization result={run.data} viz={q.visualization} />
          </div>
        ) : null}
      </div>
      {run.data ? (
        <div className="border-t px-6 py-2">
          <ResultFooter result={run.data} />
        </div>
      ) : null}
    </div>
  )
}

/** A dashboard, shown as it is — its cards run under the person's rights, as on its own page. */
function DashboardPreview({ id }: { id: string }) {
  const { data: d, error } = useDashboard(id)
  if (error) return <p className="p-8 text-sm text-destructive">{(error as Error).message}</p>
  if (!d) return <Loader2 className="m-auto size-5 animate-spin text-muted-foreground" />
  const runner: Runner = (card, values, { fresh, signal, stale, constraints }) =>
    api.post<RunResult>(
      `/v1/dashboards/${d.id}/cards/${card.id}/run`,
      {
        values,
        fresh,
        ...(stale ? { stale } : {}),
        ...(constraints?.length ? { constraints } : {}),
      },
      signal ? { signal } : undefined,
    )
  // Dressed in its theme, as on its own page: its colours, fonts and cards.
  return (
    <ThemeScope theme={d.resolved_theme} className="theme-surface flex h-full flex-col bg-surface">
      <div className="flex items-start gap-3 px-6 pt-4 pb-1">
        <div className="min-w-0 flex-1">
          <h2 className="theme-title truncate text-lg font-semibold">{d.name}</h2>
          {d.description ? <p className="text-sm text-muted-foreground">{d.description}</p> : null}
        </div>
        <Button asChild size="sm">
          <Link href={`/dashboard/${id}`}>
            {$t('Ouvrir')} <ArrowUpRight />
          </Link>
        </Button>
      </div>
      <div className="min-h-0 flex-1">
        <DashboardView
          key={d.updated_at}
          dashboard={d}
          runner={runner}
          editable={false}
          autoRefresh={d.auto_refresh}
        />
      </div>
    </ThemeScope>
  )
}

function Details({
  item,
  folder,
  onShare,
  onBookmark,
}: {
  item: ItemSummary
  folder?: Folder
  onShare: () => void
  onBookmark: () => void
}) {
  const { data: me } = useMe()
  const { data: q } = useQuestion(item.kind !== 'dashboard' ? item.id : null)
  return (
    <Pane
      as="aside"
      id="browse.details"
      side="right"
      defaultSize={340}
      min={260}
      max={560}
      className="hidden overflow-y-auto border-l xl:block"
    >
      <div className="flex h-12 items-center gap-6 border-b px-5 text-[15px]">
        <span className="relative py-3 font-semibold after:absolute after:inset-x-0 after:-bottom-px after:h-0.5 after:bg-primary">
          {$t('Détails')}
        </span>
      </div>
      <div className="space-y-6 p-5">
        <div className="flex items-center gap-3">
          <ItemTile kind={item.kind} className="size-12" />
          <div className="min-w-0">
            <div className="truncate font-semibold">{item.name}</div>
            <div className="mt-1 flex flex-wrap items-center gap-1.5">
              <Chip>{$t(KIND_LABELS[item.kind])}</Chip>
              <StatusBadge status={item.status} compact />
            </div>
          </div>
        </div>
        <dl className="space-y-3 text-sm">
          {[
            [$t('Dossier'), folder ? folderLabel(folder, me?.id) : '—'],
            [
              $t('Modifié'),
              new Date(item.updated_at).toLocaleString(intlLocale(), {
                dateStyle: 'medium',
                timeStyle: 'short',
              }),
            ],
            [$t('Par'), item.updated_by?.name ?? '—'],
            ...(q
              ? [
                  [
                    $t('Requête'),
                    q.query.kind === 'builder'
                      ? $t('Éditeur visuel')
                      : q.query.kind === 'sql'
                        ? $t('SQL Trino')
                        : $t('SQL natif'),
                  ],
                ]
              : []),
            ...(q
              ? [
                  [
                    $t('Accès'),
                    { view: $t('Lecture'), edit: $t('Modification'), manage: $t('Gestion') }[
                      q.access
                    ],
                  ],
                ]
              : []),
          ].map(([k, v]) => (
            <div key={k} className="flex gap-3">
              <dt className="w-24 shrink-0 text-muted-foreground">{k}</dt>
              <dd className="min-w-0 flex-1 truncate">{v}</dd>
            </div>
          ))}
        </dl>
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" size="sm" onClick={onBookmark}>
            <FavoriteIcon active={item.bookmarked} />{' '}
            {item.bookmarked ? $t('Retirer des favoris') : $t('Favori')}
          </Button>
          <Button variant="outline" size="sm" onClick={onShare}>
            <Share2 /> {$t('Partager')}
          </Button>
        </div>
      </div>
    </Pane>
  )
}

export default function BrowsePage({ params }: { params: Promise<{ folder?: string[] }> }) {
  const { folder: segments } = use(params)
  const folderId = segments?.[0] ? idOf(segments[0]) : 'root'
  const router = useRouter()
  const [newDashboard, setNewDashboard] = useState(false)
  const { data: folders = [] } = useFolders()
  const { data: me } = useMe()
  const { data, isLoading } = useFolderItems(folderId)
  const [tab, setTab] = useState<Tab>('all')
  const [search, setSearch] = useState('')
  const [selected, setSelected] = useState<string | null>(null)
  const [share, setShare] = useState<ItemSummary | null>(null)
  const qc = useQueryClient()
  const [details, toggleDetails] = useDetailsShown()
  const folder = folders.find((f) => f.id === folderId)
  const byId = new Map(folders.map((f) => [f.id, f]))
  const path: Folder[] = []
  for (let cursor = folder; cursor; cursor = cursor.parent ? byId.get(cursor.parent) : undefined)
    path.unshift(cursor)
  useCrumbs([
    { label: $t('Dossiers'), href: '/browse' },
    ...path.map((f) => ({ label: folderLabel(f, me?.id), href: `/browse/${f.id}` })),
  ])
  useSlug('/browse', folderId, folder ? folderLabel(folder, me?.id) : undefined)

  const items = data?.items ?? []
  const counts = useMemo(() => {
    const c: Record<string, number> = { all: items.length }
    for (const i of items) c[i.kind] = (c[i.kind] ?? 0) + 1
    return c
  }, [items])
  const fold = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
  const visible = items
    .filter((i) => tab === 'all' || i.kind === tab)
    .filter((i) => !search || fold(`${i.name} ${i.description ?? ''}`).includes(fold(search)))
    .sort((a, b) => b.updated_at.localeCompare(a.updated_at))
  const groups = new Map<string, ItemSummary[]>()
  for (const i of visible) {
    const g = groupOf(i.updated_at)
    groups.set(g, [...(groups.get(g) ?? []), i])
  }
  const current = visible.find((i) => i.id === selected) ?? visible[0]
  // The items ticked, to act on at once — among those listed, in their order.
  const ticks = useTicks(visible, `${folderId}|${tab}`)
  const ticking = ticks.rows.length > 0
  const removal = useDeleteItems((ids) => {
    ticks.drop(ids)
    if (selected && ids.includes(selected)) setSelected(null)
  })
  const bookmark = async (item: ItemSummary) => {
    await api.post('/v1/bookmarks', { kind: item.kind, id: item.id, on: !item.bookmarked })
    // The folder's list, and the favourites shown elsewhere (side bar, home page).
    await Promise.all([
      qc.invalidateQueries({ queryKey: ['folder-items'] }),
      qc.invalidateQueries({ queryKey: ['home'] }),
    ])
  }
  // Outside a field, a dialog or a menu: Escape unticks them all, Delete deletes them.
  useEffect(() => {
    if (!ticking) return
    const onKey = (e: KeyboardEvent) => {
      if (!outsideFields(e.target)) return
      if (e.key === 'Escape') ticks.clear()
      else if (e.key === 'Delete') {
        e.preventDefault()
        removal.ask(ticks.rows)
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })
  // Where the folder sits: its parent, or the root for a shared folder at the top (personal ones stay put).
  const parent: Folder | null | undefined = !folder
    ? undefined
    : folder.parent
      ? byId.get(folder.parent)
      : folder.personal
        ? undefined
        : null
  const canCreate =
    folderId === 'root' ? !!me?.is_admin : folder?.access === 'edit' || folder?.access === 'manage'
  // Created from here: saved here, and wearing its theme from the start.
  const newQuestion =
    folder && canCreate ? `/question/new?folder=${encodeURIComponent(folder.id)}` : '/question/new'
  const subfolders =
    folderId === 'root'
      ? folders.filter((f) => f.parent === null && (!f.personal || f.personal === me?.id))
      : (data?.folders ?? [])

  return (
    <div className="flex h-full">
      {/* List */}
      <Pane
        as="section"
        id="browse.list"
        side="left"
        defaultSize={380}
        min={280}
        max={640}
        className="flex flex-col border-r"
      >
        {folder && !folder.personal ? (
          <FolderLook folder={folder} label={folderLabel(folder, me?.id)} />
        ) : null}
        <div className="flex items-center gap-2 p-3">
          <div className="relative flex-1">
            <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={$t('Rechercher dans le dossier…')}
              className="h-10 rounded-lg pl-9"
            />
          </div>
        </div>
        {ticking ? (
          <SelectionBar
            count={ticks.rows.length}
            all={ticks.rows.length === visible.length ? true : 'some'}
            onAll={ticks.all}
            onClear={ticks.clear}
            onDelete={() => removal.ask(ticks.rows)}
          />
        ) : (
          <TabRow className="mx-3 my-2 gap-0.5 rounded-full bg-muted/70 p-1 text-[13px]">
            {(
              [
                ['all', $t('Tout'), LayoutGrid],
                ['dashboard', $t('Tableaux'), LayoutDashboard],
                ['question', $t('Questions'), BarChart3],
                ['model', $t('Modèles'), Box],
                ['metric', $t('Métriques'), Sigma],
              ] as const
            )
              // A kind the folder holds none of stays out of the way — unless it is the one open.
              .filter(([t]) => t === 'all' || t === tab || (counts[t] ?? 0) > 0)
              .map(([t, label, Icon]) => (
                <button
                  key={t}
                  type="button"
                  onClick={() => setTab(t)}
                  aria-pressed={tab === t}
                  className={cn(
                    'inline-flex h-7 shrink-0 items-center gap-1.5 rounded-full px-2.5 whitespace-nowrap transition-colors',
                    tab === t
                      ? 'bg-background font-semibold text-foreground shadow-[0_1px_2px_rgba(0,0,0,0.06),0_0_0_1px_rgba(0,0,0,0.06)] dark:bg-accent'
                      : 'text-muted-foreground hover:text-foreground',
                  )}
                >
                  <Icon className="size-3.5" />
                  {label}
                  <span
                    className={cn(
                      'min-w-5 rounded-full px-1.5 text-center text-[11px] tabular-nums',
                      'bg-muted text-muted-foreground',
                    )}
                  >
                    {counts[t] ?? 0}
                  </span>
                </button>
              ))}
          </TabRow>
        )}
        <div
          className="flex-1 overflow-y-auto px-2 pb-4"
          // Ctrl or ⌘ + A, on the list: every item listed ticked.
          onKeyDown={(e) => {
            if (
              e.key.toLowerCase() === 'a' &&
              (e.ctrlKey || e.metaKey) &&
              outsideFields(e.target) &&
              visible.length
            ) {
              e.preventDefault()
              ticks.all()
            }
          }}
        >
          {(subfolders.length > 0 || canCreate || parent !== undefined) &&
          tab === 'all' &&
          !search ? (
            <div className="px-2 pt-4">
              <div className="mb-2 px-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                {$t('Dossiers')}
              </div>
              <div className="grid grid-cols-2 gap-2">
                {parent !== undefined ? (
                  <FolderTile
                    folder={parent?.id ?? null}
                    label={parent ? folderLabel(parent, me?.id) : $t('Dossiers')}
                    icon={<CornerLeftUp className="size-4 text-muted-foreground" />}
                  />
                ) : null}
                {subfolders.map((f) => (
                  <FolderTile
                    key={f.id}
                    folder={f.id}
                    label={folderLabel(f, me?.id)}
                    {...(f.personal ? {} : { draggableAs: f })}
                    menu={f}
                    icon={
                      f.icon ? (
                        <LookIcon name={f.icon} color={f.color} />
                      ) : (
                        <FolderOpen className="size-4 text-muted-foreground" />
                      )
                    }
                  />
                ))}
                {canCreate ? (
                  <NewFolderTile parent={folderId === 'root' ? null : folderId} />
                ) : null}
              </div>
              {subfolders.length > 0 || parent !== undefined ? (
                <p className="mt-2 px-1 text-[11px] text-muted-foreground">
                  {$t('Glissez un élément ou un dossier sur un dossier pour l’y ranger.')}
                </p>
              ) : null}
            </div>
          ) : null}
          {isLoading ? (
            <Loader2 className="mx-auto mt-10 size-5 animate-spin text-muted-foreground" />
          ) : null}
          {[...groups.entries()].map(([g, list]) => (
            <div key={g} className="pt-4">
              <div className="mb-1 px-3 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                {g} <span className="ml-1 font-normal">{list.length}</span>
              </div>
              {list.map((i) => {
                const on = ticks.ticked.has(i.id)
                return (
                  <ItemMenu
                    key={i.id}
                    item={i}
                    selection={ticks.rows}
                    ticked={on}
                    onTick={() => ticks.tick(i.id, false)}
                    onShare={() => setShare(i)}
                    onBookmark={() => void bookmark(i)}
                    onDelete={removal.ask}
                    onClear={ticks.clear}
                  >
                    <div className="group/row relative">
                      <Row
                        item={i}
                        active={current?.id === i.id}
                        ticked={on}
                        ticking={ticking}
                        onSelect={() => setSelected(i.id)}
                        onTick={(range) => ticks.tick(i.id, range)}
                        onDelete={() => removal.ask([i])}
                      />
                      <TickBox
                        state={on}
                        label={$t('Sélectionner « {name} »', { name: i.name })}
                        onToggle={(e) => ticks.tick(i.id, e.shiftKey)}
                        className={cn(
                          'absolute top-[22px] left-[22px] focus-visible:opacity-100',
                          on || ticking ? 'opacity-100' : 'opacity-0 group-hover/row:opacity-100',
                        )}
                      />
                    </div>
                  </ItemMenu>
                )
              })}
            </div>
          ))}
          {!isLoading && visible.length === 0 ? (
            <div className="px-6 py-10 text-center text-sm text-muted-foreground">
              <EmptyScene variant="folder" className="mx-auto mb-5 w-44" />
              <p>
                {folderId === 'root' ? $t('Choisissez un dossier.') : $t('Ce dossier est vide.')}
              </p>
              <div className="mt-4 flex flex-wrap justify-center gap-2">
                <Button size="sm" variant="outline" onClick={() => router.push(newQuestion)}>
                  <BarChart3 /> {$t('Nouvelle question')}
                </Button>
                {canCreate ? (
                  <Button size="sm" variant="outline" onClick={() => setNewDashboard(true)}>
                    <LayoutDashboard /> {$t('Nouveau tableau de bord')}
                  </Button>
                ) : null}
              </div>
            </div>
          ) : null}
        </div>
      </Pane>

      {/* Preview */}
      <section className="flex min-w-0 flex-1 flex-col">
        {current ? (
          current.kind === 'dashboard' ? (
            <DashboardPreview key={current.id} id={current.id} />
          ) : (
            <QuestionPreview
              key={current.id}
              id={current.id}
              details={details}
              onToggleDetails={toggleDetails}
            />
          )
        ) : (
          <div className="m-auto w-full max-w-sm px-6 py-10 text-center">
            <EmptyScene variant="preview" className="mx-auto mb-6 w-64" />
            <p className="text-sm leading-relaxed text-muted-foreground">
              {folder
                ? folder.description || $t('Sélectionnez un élément pour le prévisualiser.')
                : $t(
                    'Parcourez vos dossiers : chaque dossier porte ses droits, et chaque élément peut aussi être partagé avec une personne ou un groupe.',
                  )}
            </p>
            {folder && canCreate ? (
              <div className="mt-5 flex flex-wrap justify-center gap-2">
                <Button size="sm" variant="outline" onClick={() => router.push(newQuestion)}>
                  <BarChart3 /> {$t('Nouvelle question')}
                </Button>
                <Button size="sm" variant="outline" onClick={() => setNewDashboard(true)}>
                  <LayoutDashboard /> {$t('Nouveau tableau de bord')}
                </Button>
              </div>
            ) : null}
          </div>
        )}
      </section>

      {current && current.kind !== 'dashboard' && details ? (
        <Details
          item={current}
          {...(folder ? { folder } : {})}
          onShare={() => setShare(current)}
          onBookmark={() => bookmark(current)}
        />
      ) : null}
      <SaveDialog
        open={newDashboard}
        onOpenChange={setNewDashboard}
        title={$t('Nouveau tableau de bord')}
        initial={{ folder: folderId === 'root' ? null : folderId }}
        submitLabel={$t('Créer')}
        onSubmit={async (v) => {
          const d = await api.post<{ id: string }>('/v1/dashboards', {
            name: v.name,
            description: v.description || null,
            folder: v.folder,
          })
          await qc.invalidateQueries({ queryKey: ['folder-items'] })
          router.push(`/dashboard/${d.id}?edit=1`)
        }}
      />
      {share ? (
        <ShareDialog
          open
          onOpenChange={(open) => !open && setShare(null)}
          kind={share.kind}
          id={share.id}
          name={share.name}
        />
      ) : null}
      {removal.dialog}
    </div>
  )
}

'use client'

import type { DashboardCard, DashboardTab } from '@eodia/contracts'
import {
  DASHBOARD_COLUMNS,
  DASHBOARD_ROW_HEIGHT,
  GROUP_LIMITS,
  paneOwners,
  rowLaid,
  withNested,
} from '@eodia/contracts'
import { Plus, Settings2 } from 'lucide-react'
import { useLayoutEffect, useRef, useState } from 'react'
import ReactGridLayout, {
  type Compactor,
  type EventCallback,
  type Layout,
  useContainerWidth,
} from 'react-grid-layout'
import { TabRow } from '@/components/ui/tab-row'
import { Hint } from '@/components/ui/tooltip'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'
import { TabLabel, TabThumb } from './tabs'

/** A new id for a card (`c`), a tab or a pane (`t`). */
export const newId = (p: string) =>
  `${p}${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`

/** How a grid of cards — the page's, a pane's — moves its cards while edited. */
export interface GridMoves {
  readonly compactor: Compactor
  readonly onDragStart: EventCallback
  readonly onDrag: EventCallback
  readonly onDragStop: EventCallback
  readonly onLayoutChange: (layout: Layout) => void
}

/**
 * The cells of a fixed grid, under its cards while it is edited: where a card may go. A few empty
 * rows beneath the last card show there is room below.
 */
export function GridCells({
  width,
  margin,
  layout,
  below = 4,
}: {
  width: number
  margin: number
  layout: Layout
  /** Empty rows drawn beneath the last card. */
  below?: number
}) {
  const col = (width - margin * (DASHBOARD_COLUMNS - 1)) / DASHBOARD_COLUMNS
  const row = DASHBOARD_ROW_HEIGHT
  const rows = Math.max(0, ...layout.map((l) => l.y + l.h)) + below
  const mask = `linear-gradient(to right, #000 ${col}px, transparent ${col}px), linear-gradient(to bottom, #000 ${row}px, transparent ${row}px)`
  const size = `${col + margin}px ${row + margin}px`
  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute top-0 left-0 bg-foreground/[0.05]"
      style={{
        width,
        height: rows * (row + margin) - margin,
        maskImage: mask,
        WebkitMaskImage: mask,
        maskSize: size,
        WebkitMaskSize: size,
        maskComposite: 'intersect',
        WebkitMaskComposite: 'source-in',
      }}
    />
  )
}

/** A narrower screen than the one a dashboard is laid out on: tablet (`md`, `sm`) or phone (`xs`). */
export type Fit = 'md' | 'sm' | 'xs'

/** The fit for a grid this wide, or none: the layout as it was made. */
export function fitOf(width: number): Fit | null {
  return width >= 820 ? null : width >= 640 ? 'md' : width >= 440 ? 'sm' : 'xs'
}

/**
 * How wide a card gets on a narrower screen, Bootstrap-style: up to each width (of the grid's
 * columns), the one it takes; any wider takes the whole row.
 */
const FIT_WIDTHS: Record<Fit, readonly (readonly [number, number])[]> = {
  md: [
    [6, 8],
    [12, 12],
  ],
  sm: [[8, 12]],
  xs: [[4, 12]],
}

/** A stack's numbers, two by two on a phone: how many rows they take there. */
export const wrapsIn = (fit: Fit | null, card: DashboardCard, n: number) =>
  fit === 'xs' && card.group?.style === 'row' && !card.group.vertical && n > 2

/**
 * A grid's cards as a narrower screen shows them: widened as `FIT_WIDTHS` says, then laid in
 * reading order, row after row. A group grows to hold its panes laid the same way.
 */
export function fittedLayout(
  all: readonly DashboardCard[],
  list: readonly DashboardCard[],
  fit: Fit,
): Layout {
  const heightOf = (c: DashboardCard, depth: number): number => {
    const g = c.group
    if (!g || depth >= GROUP_LIMITS.depth) return c.h
    if (g.style === 'row') {
      const n = all.filter((k) => k.tab === g.panes[0]?.id).length
      return wrapsIn(fit, c, n) ? c.h * Math.ceil(n / 2) : c.h
    }
    const need = Math.max(
      0,
      ...g.panes.map((p) =>
        Math.max(
          2,
          ...lay(
            all.filter((k) => k.tab === p.id),
            depth + 1,
          ).map((l) => l.y + l.h),
        ),
      ),
    )
    return Math.max(c.h, need + TABS_CHROME)
  }
  const lay = (cards: readonly DashboardCard[], depth: number): Layout => {
    const out: Layout[number][] = []
    let x = 0
    let top = 0
    let bottom = 0
    for (const c of [...cards].sort((a, b) => a.y - b.y || a.x - b.x)) {
      const w = FIT_WIDTHS[fit].find(([upTo]) => c.w <= upTo)?.[1] ?? DASHBOARD_COLUMNS
      if (x + w > DASHBOARD_COLUMNS) {
        x = 0
        top = bottom
      }
      const h = heightOf(c, depth)
      out.push({ i: c.id, x, y: top, w, h })
      x += w
      bottom = Math.max(bottom, top + h)
    }
    return out
  }
  return lay(list, 0)
}

/**
 * Overlaps undone without packing: a card that lies on another goes down beneath it, none goes up.
 * `first` keeps its place before all others.
 */
export function settled(layout: Layout, first?: string): Layout {
  const order = [...layout].sort(
    (a, b) => Number(b.i === first) - Number(a.i === first) || a.y - b.y || a.x - b.x,
  )
  const placed: Layout[number][] = []
  for (const l of order) {
    let y = l.y
    for (;;) {
      const hit = placed.find(
        (p) => p.x < l.x + l.w && l.x < p.x + p.w && p.y < y + l.h && y < p.y + p.h,
      )
      if (!hit) break
      y = hit.y + hit.h
    }
    placed.push({ ...l, y })
  }
  return placed
}

/** The cards of a pane, on a grid of their own as wide as the pane. */
export function PaneGrid({
  layout,
  editing,
  cells,
  moves,
  children,
}: {
  layout: Layout
  editing: boolean
  /** A fixed grid: its cells are drawn while it is edited. */
  cells?: boolean
  moves: GridMoves
  children: React.ReactNode
}) {
  const { width, containerRef, mounted } = useContainerWidth()
  return (
    <div ref={containerRef} className="relative min-w-0">
      {mounted && width > 0 && editing && cells ? (
        <GridCells width={width} margin={12} layout={layout} below={0} />
      ) : null}
      {mounted && width > 0 ? (
        <ReactGridLayout
          layout={layout}
          width={width}
          gridConfig={{
            cols: DASHBOARD_COLUMNS,
            rowHeight: DASHBOARD_ROW_HEIGHT,
            margin: [12, 12],
            containerPadding: [0, 0],
          }}
          dragConfig={{
            enabled: editing,
            handle: '.card-handle',
            cancel: '.card-still',
            threshold: 3,
          }}
          resizeConfig={{ enabled: editing, handles: ['se'] }}
          compactor={moves.compactor}
          onDragStart={moves.onDragStart}
          onDrag={moves.onDrag}
          onDragStop={moves.onDragStop}
          onLayoutChange={moves.onLayoutChange}
        >
          {children}
        </ReactGridLayout>
      ) : null}
    </div>
  )
}

/**
 * A group's panes, as tabs of their own: a row of names, the open pane under it. Each group
 * remembers its open pane while one stays on the page.
 */
export function GroupTabs({
  panes,
  editing,
  aimed,
  renderPane,
  mark,
  onSettings,
  onAddPane,
}: {
  /** Those shown: a pane whose condition fails is gone, but while edited. */
  panes: readonly DashboardTab[]
  editing: boolean
  /** The pane a card is dragged over. */
  aimed: string | null
  renderPane: (pane: DashboardTab) => React.ReactNode
  /** What follows a pane's name: whether its condition holds. */
  mark?: (pane: DashboardTab) => React.ReactNode
  onSettings: (pane: string) => void
  onAddPane: () => void
}) {
  const [open, setOpen] = useState<string | null>(null)
  const current = panes.find((p) => p.id === open) ?? panes[0]
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="card-still flex shrink-0 items-stretch gap-2 border-b border-border/70">
        <TabRow className="relative h-9 min-w-0 flex-1 items-stretch gap-4">
          <TabThumb
            active={current?.id ?? null}
            color={current?.color}
            layout={`${editing}|${panes.map((p) => `${p.id}:${p.label}:${p.icon ?? ''}`).join(',')}`}
          />
          {panes.map((p) => (
            <div
              key={p.id}
              data-active={current?.id === p.id}
              className="group/pane flex items-center gap-0.5"
            >
              <button
                type="button"
                role="tab"
                aria-selected={current?.id === p.id}
                onClick={() => setOpen(p.id)}
                onDoubleClick={() => (editing ? onSettings(p.id) : undefined)}
                className={cn(
                  'inline-flex h-full max-w-56 items-center text-[13px] font-medium transition-colors',
                  current?.id === p.id
                    ? 'text-foreground'
                    : 'text-muted-foreground hover:text-foreground',
                  aimed === p.id && 'text-primary',
                )}
              >
                <TabLabel tab={p} />
              </button>
              {mark?.(p)}
              {editing && current?.id === p.id ? (
                <Hint label={$t('Réglages de l’onglet')}>
                  <button
                    type="button"
                    onClick={() => onSettings(p.id)}
                    aria-label={$t('Réglages de l’onglet')}
                    className="rounded p-0.5 text-muted-foreground opacity-0 group-hover/pane:opacity-100 hover:bg-accent hover:text-foreground focus-visible:opacity-100"
                  >
                    <Settings2 className="size-3.5" />
                  </button>
                </Hint>
              ) : null}
            </div>
          ))}
        </TabRow>
        {editing ? (
          <button
            type="button"
            onClick={onAddPane}
            className="inline-flex shrink-0 items-center gap-1 px-1 text-xs text-muted-foreground hover:text-foreground"
          >
            <Plus className="size-3.5" /> {$t('Onglet')}
          </button>
        ) : null}
      </div>
      {current ? (
        <div
          data-drop-pane={current.id}
          className={cn(
            'card-still min-h-0 flex-1 overflow-y-auto rounded-lg pt-3 transition-colors',
            aimed === current.id && 'bg-primary/5 ring-2 ring-primary/40 ring-inset',
          )}
        >
          {renderPane(current)}
        </div>
      ) : null}
    </div>
  )
}

/**
 * A `row` group: its numbers side by side — or one above the other —, each its share, a
 * hairline between. While edited, a number's handle moves it within the stack, or out of it
 * when let go outside.
 */
export function GroupRow({
  pane,
  cards,
  aimed,
  vertical = false,
  wrap = false,
  editing = false,
  renderCard,
  onOrder,
  onOut,
}: {
  pane: DashboardTab
  cards: readonly DashboardCard[]
  aimed: boolean
  vertical?: boolean
  /** Two by two, row after row: a phone's room. */
  wrap?: boolean
  editing?: boolean
  renderCard: (card: DashboardCard) => React.ReactNode
  /** The stack's cards in their new order. */
  onOrder?: (ids: string[]) => void
  /** A card let go outside the stack. */
  onOut?: (id: string) => void
}) {
  const ref = useRef<HTMLDivElement>(null)
  const [drag, setDrag] = useState<{ id: string; at: number; out: boolean } | null>(null)
  // Numbers a theme draws as cards of their own (a background, unlike the stack's): set apart.
  const [apart, setApart] = useState(false)
  useLayoutEffect(() => {
    const row = ref.current
    if (!row) return
    const fill = (el: Element | null) => {
      if (!el) return ''
      const s = getComputedStyle(el)
      return s.backgroundImage === 'none' ? s.backgroundColor : s.backgroundImage
    }
    const clear = (c: string) => !c || c === 'transparent' || /[,/]\s*0\)$/.test(c)
    const own = fill(row.parentElement?.closest('.theme-card') ?? null)
    const inner = fill(row.querySelector(':scope > [data-row-item] .theme-card'))
    const next = !clear(inner) && inner !== own
    if (next !== apart) setApart(next)
  })
  const sorted = [...cards].sort((a, b) => a.x - b.x)
  const grab = (e: React.PointerEvent) => {
    if (!editing || e.button !== 0) return
    const target = e.target as HTMLElement
    const item = target.closest<HTMLElement>('[data-row-item]')
    if (!target.closest('.card-handle') || !item || item.parentElement !== ref.current) return
    e.preventDefault()
    e.stopPropagation()
    const id = item.dataset.rowItem as string
    const where = (ev: PointerEvent) => {
      const row = ref.current
      if (!row) return { id, at: 0, out: false }
      const box = row.getBoundingClientRect()
      const slack = 32
      const out =
        ev.clientX < box.left - slack ||
        ev.clientX > box.right + slack ||
        ev.clientY < box.top - slack ||
        ev.clientY > box.bottom + slack
      const items = [...row.children] as HTMLElement[]
      let at = items.findIndex((el) => {
        const r = el.getBoundingClientRect()
        return vertical ? ev.clientY < r.top + r.height / 2 : ev.clientX < r.left + r.width / 2
      })
      if (at < 0) at = items.length
      return { id, at, out }
    }
    const move = (ev: PointerEvent) => setDrag(where(ev))
    const up = (ev: PointerEvent) => {
      window.removeEventListener('pointermove', move)
      document.body.style.cursor = ''
      const d = where(ev)
      setDrag(null)
      if (d.out) return onOut?.(id)
      const ids = sorted.map((c) => c.id)
      const from = ids.indexOf(id)
      ids.splice(from, 1)
      ids.splice(d.at > from ? d.at - 1 : d.at, 0, id)
      if (ids.some((x, i) => x !== sorted[i]?.id)) onOrder?.(ids)
    }
    document.body.style.cursor = 'grabbing'
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up, { once: true })
    setDrag({ id, at: sorted.findIndex((c) => c.id === id), out: false })
  }
  const bar = vertical ? 'inset-x-3 h-1 -translate-y-1/2' : 'inset-y-3 w-1 -translate-x-1/2'
  return (
    <div
      ref={ref}
      data-drop-pane={pane.id}
      data-row-flat={apart ? undefined : ''}
      onPointerDown={grab}
      className={cn(
        'card-still flex h-full min-h-0 rounded-lg transition-colors',
        wrap
          ? 'grid auto-rows-fr grid-cols-2'
          : vertical
            ? cn('flex-col', !apart && 'divide-y divide-[color:var(--tile-line)]')
            : !apart && 'divide-x divide-[color:var(--tile-line)]',
        apart && 'gap-2 p-0.5',
        aimed && 'bg-primary/5 ring-2 ring-primary/40 ring-inset',
        drag?.out && 'ring-2 ring-dashed ring-primary/50 ring-inset',
      )}
    >
      {sorted.map((c, i) => (
        <div
          key={c.id}
          data-card-id={c.id}
          data-row-item={c.id}
          className={cn(
            'relative min-h-0 min-w-0 flex-1 transition-opacity',
            wrap && 'border-[color:var(--tile-line)]',
            wrap && !apart && i % 2 === 1 && 'border-l',
            wrap && !apart && i >= 2 && 'border-t',
            wrap && i === sorted.length - 1 && i % 2 === 0 && 'col-span-2',
            drag?.id === c.id && 'opacity-40',
          )}
          style={{ flexGrow: vertical ? 1 : Math.max(1, c.w) }}
        >
          {renderCard(c)}
          {drag &&
          !drag.out &&
          (drag.at === i || (drag.at === sorted.length && i === sorted.length - 1)) ? (
            <span
              className={cn(
                'pointer-events-none absolute z-10 rounded-full bg-primary',
                bar,
                drag.at === i
                  ? vertical
                    ? 'top-0'
                    : 'left-0'
                  : vertical
                    ? 'top-full'
                    : 'left-full',
              )}
            />
          ) : null}
          {drag?.out && drag.id === c.id ? (
            <span className="pointer-events-none absolute top-1/2 left-1/2 z-10 -translate-1/2 rounded-full bg-primary px-2.5 py-0.5 text-xs font-medium whitespace-nowrap text-primary-foreground shadow">
              {$t('Sortir de la pile')}
            </span>
          ) : null}
        </div>
      ))}
    </div>
  )
}
/** A new group of tabs: two panes to fill. */
export function newTabsGroup(id: string): Omit<DashboardCard, 'x' | 'y' | 'tab'> {
  return {
    id,
    kind: 'group',
    w: DASHBOARD_COLUMNS,
    h: 10,
    group: {
      style: 'tabs',
      panes: [
        { id: newId('t'), label: $t('Onglet {n}', { n: 1 }) },
        { id: newId('t'), label: $t('Onglet {n}', { n: 2 }) },
      ],
    },
  }
}

/** Rows a tab group spends around its panes: its header, its tabs, and room to add. */
const TABS_CHROME = 3

/**
 * A pane that got fuller: the groups around it grow until what it holds shows whole (they
 * never shrink — a group made smaller on purpose scrolls).
 */
export function fitted(cards: readonly DashboardCard[], pane: string | null): DashboardCard[] {
  let out = [...cards]
  let at = pane
  for (let i = 0; at && i < GROUP_LIMITS.depth; i++) {
    const inside = out.filter((c) => c.tab === at)
    const owner = out.find((c) => c.group?.panes.some((p) => p.id === at))
    if (!owner) break
    if (owner.group?.style === 'tabs') {
      const need = Math.max(0, ...inside.map((c) => c.y + c.h)) + TABS_CHROME
      if (need > owner.h) out = out.map((c) => (c.id === owner.id ? { ...c, h: need } : c))
    }
    at = owner.tab
  }
  return out
}

/**
 * Stacks of numbers kept tidy: an empty one goes, one holding a single card gives it back to
 * where the stack stood, the others share their width anew.
 */
export function tidyRows(cards: readonly DashboardCard[]): DashboardCard[] {
  let out = [...cards]
  for (const g of cards) {
    if (g.kind !== 'group' || g.group?.style !== 'row') continue
    const pane = g.group.panes[0]?.id
    const inside = out.filter((c) => pane && c.tab === pane)
    if (inside.length > 1) out = rowLaid(out, pane as string)
    else if (inside.length === 1) {
      const [only] = inside as [DashboardCard]
      out = out
        .filter((c) => c.id !== g.id)
        .map((c) => (c.id === only.id ? { ...c, tab: g.tab, x: g.x, y: g.y, w: g.w, h: g.h } : c))
    } else out = out.filter((c) => c.id !== g.id)
  }
  return out
}

/**
 * Copies of cards, into `tab`, with all they hold: a group's panes get ids of their own, and
 * what the copies cite of one another (a summary's cards, a text's variables) follows them.
 */
export function copiedCards(
  all: readonly DashboardCard[],
  picked: readonly DashboardCard[],
  tab: string | null,
  own: (card: DashboardCard) => DashboardCard,
): DashboardCard[] {
  const ids = withNested(
    all,
    picked.map((c) => c.id),
  )
  const list = all.filter((c) => ids.has(c.id))
  const cardIds = new Map(list.map((c) => [c.id, newId('c')]))
  const paneIds = new Map(
    list.flatMap((c) => (c.group?.panes ?? []).map((p) => [p.id, newId('t')] as const)),
  )
  const remap = (x: string) => cardIds.get(x) ?? x
  const top = new Set(picked.map((c) => c.id))
  return list.map((c) => ({
    ...own(c),
    id: remap(c.id),
    tab: top.has(c.id) ? tab : c.tab === null ? null : (paneIds.get(c.tab) ?? c.tab),
    ...(c.group
      ? {
          group: {
            ...c.group,
            panes: c.group.panes.map((p) => ({ ...p, id: paneIds.get(p.id) ?? p.id })),
          },
        }
      : {}),
    ...(c.summary ? { summary: { ...c.summary, cards: c.summary.cards.map(remap) } } : {}),
    ...(c.variables
      ? { variables: c.variables.map((v) => ('card' in v ? { ...v, card: remap(v.card) } : v)) }
      : {}),
  }))
}
/**
 * The cards as paper shows them, groups unfolded where they stood: a stack kept whole, a
 * group's panes one after the other under their names, what follows pushed down.
 */
export function unfolded(all: readonly DashboardCard[]): DashboardCard[] {
  const owners = paneOwners(all)
  const lay = (
    inside: readonly DashboardCard[],
    tab: string | null,
    depth: number,
  ): { cards: DashboardCard[]; height: number } => {
    const grows: { y: number; by: number }[] = []
    const shiftAt = (y: number) => grows.filter((g) => g.y < y).reduce((s, g) => s + g.by, 0)
    const out: DashboardCard[] = []
    let height = 0
    for (const c of [...inside].sort((a, b) => a.y - b.y || a.x - b.x)) {
      const y = c.y + shiftAt(c.y)
      const g = c.kind === 'group' && depth < GROUP_LIMITS.depth ? c.group : undefined
      if (!g || g.style === 'row') {
        // A stack stays one card, as on screen: the page draws its numbers inside.
        out.push({ ...c, tab, y })
        height = Math.max(height, y + c.h)
        continue
      }
      const within = (k: DashboardCard) => ({
        x: c.x + Math.floor((k.x * c.w) / DASHBOARD_COLUMNS),
        w: Math.max(1, Math.round((k.w * c.w) / DASHBOARD_COLUMNS)),
      })
      let cursor = y
      for (const p of g.panes) {
        const kids = lay(
          all.filter((k) => k.tab === p.id),
          tab,
          depth + 1,
        )
        if (p.label) {
          out.push({
            id: `${p.id}:title`,
            kind: 'heading',
            text: p.label,
            tab,
            x: c.x,
            w: c.w,
            y: cursor,
            h: 1,
          })
          cursor += 1
        }
        out.push(...kids.cards.map((k) => ({ ...k, ...within(k), y: cursor + k.y })))
        cursor += kids.height
      }
      grows.push({ y: c.y, by: cursor - y - c.h })
      height = Math.max(height, cursor)
    }
    return { cards: out, height }
  }
  const top = all.filter((c) => !(c.tab !== null && owners.has(c.tab)))
  const tabs = [...new Set(top.map((c) => c.tab))]
  return tabs.flatMap(
    (tab) =>
      lay(
        top.filter((c) => c.tab === tab),
        tab,
        0,
      ).cards,
  )
}

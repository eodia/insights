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
import { useState } from 'react'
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

/** The cards of a pane, on a grid of their own as wide as the pane. */
export function PaneGrid({
  layout,
  editing,
  moves,
  children,
}: {
  layout: Layout
  editing: boolean
  moves: GridMoves
  children: React.ReactNode
}) {
  const { width, containerRef, mounted } = useContainerWidth()
  return (
    <div ref={containerRef} className="min-w-0">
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

/** A `row` group: its numbers side by side, each its share of the width, a hairline between. */
export function GroupRow({
  pane,
  cards,
  aimed,
  renderCard,
}: {
  pane: DashboardTab
  cards: readonly DashboardCard[]
  aimed: boolean
  renderCard: (card: DashboardCard) => React.ReactNode
}) {
  return (
    <div
      data-drop-pane={pane.id}
      className={cn(
        'card-still flex h-full min-h-0 divide-x divide-border/60 rounded-lg transition-colors',
        aimed && 'bg-primary/5 ring-2 ring-primary/40 ring-inset',
      )}
    >
      {[...cards]
        .sort((a, b) => a.x - b.x)
        .map((c) => (
          <div
            key={c.id}
            data-card-id={c.id}
            className="min-w-0 flex-1"
            style={{ flexGrow: Math.max(1, c.w) }}
          >
            {renderCard(c)}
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
 * The cards as paper shows them, groups unfolded where they stood: a stack's numbers side by
 * side, a group's panes one after the other under their names, what follows pushed down.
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
      if (!g) {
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
        if (g.style === 'row') {
          out.push(...kids.cards.map((k) => ({ ...k, ...within(k), y, h: c.h })))
          cursor = y + c.h
          continue
        }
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

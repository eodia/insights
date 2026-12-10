'use client'

import { withBase } from '@/lib/base-path'
import 'react-grid-layout/css/styles.css'
import type {
  Annotation,
  BuilderQuery,
  CardComment,
  CardMapping,
  ColumnRef,
  Constraint,
  Dashboard,
  DashboardCard,
  DashboardParameter,
  DashboardTab,
  HomeBlockKind,
  ItemSummary,
  ParameterType,
  ParameterValue,
  Question,
  ResultColumn,
  TableSearch,
  VisualizationSettings,
  VisualizationType,
  Visualization as Viz,
} from '@eodia/contracts'
import {
  applyConstraints,
  canNest,
  cardConstraints,
  cardSize,
  DASHBOARD_COLUMNS,
  DASHBOARD_ROW_HEIGHT,
  GROUP_LIMITS,
  groupsAround,
  kindOfTrinoType,
  pageTabOf,
  paneOwners,
  parameterHasValue,
  periodExpression,
  placedAfter,
  rowLaid,
  withNested,
} from '@eodia/contracts'
import { useIsFetching, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  ArrowLeft,
  ArrowRight,
  ArrowRightLeft,
  BarChart3,
  BellRing,
  Braces,
  Check,
  ChevronRight,
  Columns3,
  Copy,
  Download,
  Ellipsis,
  ExternalLink,
  Eye,
  EyeOff,
  FileSpreadsheet,
  FileText,
  Filter as FilterIcon,
  FilterX,
  Flag,
  FolderClosed,
  GripVertical,
  Heading,
  ImageDown,
  Image as ImageIcon,
  LayoutDashboard,
  LayoutGrid,
  Link2,
  ListFilter,
  Loader2,
  Maximize2,
  Minus,
  MousePointerClick,
  Palette,
  PanelsTopLeft,
  Pencil,
  Pin,
  Plus,
  Printer,
  Redo2,
  RefreshCw,
  Rows3,
  Search,
  Settings2,
  SlidersHorizontal,
  Sparkles,
  Table2,
  Trash2,
  Type,
  Undo2,
  Unlink,
  X,
  ZoomIn,
  ZoomOut,
} from 'lucide-react'
import Link from 'next/link'
import { Fragment, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import ReactGridLayout, {
  getCompactor,
  type Layout,
  noCompactor,
  useContainerWidth,
  verticalCompactor,
} from 'react-grid-layout'
import Markdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import { toast } from 'sonner'
import { ChartSkeleton } from '@/components/app/chart-skeleton'
import { AlertsDialog } from '@/components/app/delivery/alerts'
import { EmptyScene } from '@/components/app/empty-scene'
import { ErrorState } from '@/components/app/error-state'
import { ItemTile, LookIcon } from '@/components/app/look'
import { MoveDialog } from '@/components/app/move-dialog'
import { openRecords, PointMenu, recordPicks, valueText } from '@/components/app/point-menu'
import { VizPicker } from '@/components/app/question/viz-settings'
import { IconPicker } from '@/components/app/structure/pickers'
import {
  cardTint,
  DarkSurface,
  type PointClick,
  ResultFooter,
  RuleVariables,
  StillMotion,
  TableRemote,
  type TableRemoteApi,
  Visualization,
} from '@/components/app/visualization'
import { Button } from '@/components/ui/button'
import { Choice } from '@/components/ui/choice'
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from '@/components/ui/context-menu'
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { FullText } from '@/components/ui/full-text'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Switch } from '@/components/ui/switch'
import { TabRow } from '@/components/ui/tab-row'
import { Textarea } from '@/components/ui/textarea'
import { Hint, Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import type { RunResult } from '@/lib/api'
import { api, download } from '@/lib/api'
import { type ColumnOption, columnOptions, type ModelColumns } from '@/lib/builder'
import { folderLabel } from '@/lib/folders'
import { HOME_DASHBOARD, pinToHome } from '@/lib/home'
import { $t, $tp, intlLocale, msg } from '@/lib/i18n'
import {
  keys,
  useFolders,
  useMe,
  useModelColumns,
  useModels,
  useModelsColumns,
  useQuestion,
  useTable,
  useTables,
} from '@/lib/queries'
import { leaveDashboard, takeReturnPoint } from '@/lib/return-point'
import { useRouter } from '@/lib/router'
import { sqlVariableColumn } from '@/lib/sql-variable-column'
import { useUi } from '@/lib/store'
import { cn } from '@/lib/utils'
import { CardStyleDialog, cardSurface } from './card-style'
import {
  ButtonsView,
  CardSettingsDialog,
  ClickDialog,
  carriedFilters,
  HeadingStyleButton,
  HeadingView,
  ImageView,
  LinkView,
  SeparatorStyleButton,
  SeparatorView,
  type Summarizer,
  SummaryView,
  VariableView,
} from './cards'
import { AnnotateDialog, CommentsButton } from './comments'
import {
  CardCondition,
  ConditionDialog,
  conditionSummary,
  type Runner,
  TabCondition,
  useCardRun,
} from './conditions'
import {
  canDrillBy,
  canDrillTime,
  type DrillStep,
  drillBy,
  drillTime,
  periodsIn,
  timeOf,
} from './drill'
import { ExplainDialog, type ExplainRequest } from './explain'
import {
  copiedCards,
  fitOf,
  fitted,
  fittedLayout,
  GridCells,
  type GridMoves,
  GroupRow,
  GroupTabs,
  newId,
  newTabsGroup,
  PaneGrid,
  settled,
  tidyRows,
  wrapsIn,
} from './groups'
import {
  FILTER_ICONS,
  FILTER_TYPES,
  filterName,
  filterType,
  ParameterBar,
  ParameterEditor,
  type Values,
  valueLabel as valueLabelFor,
} from './parameters'
import { RefreshTimer } from './refresh-timer'
import { SavedViews } from './saved-views'
import { pictureTab, TabLabel, TabPreview, TabSettingsDialog, TabThumb } from './tabs'
import { ValueList } from './value-list'

export type { Runner }

/** The day a point of a chart over time stands for — where an annotation goes. */
function dayOf(p: PointClick): string | null {
  const dated = [{ column: p.column, value: p.value }, ...(p.also ?? [])].find(
    (x) => x.column.type === 'date' || x.column.type === 'datetime',
  )
  const day = dated ? String(dated.value ?? '').slice(0, 10) : ''
  return /^\d{4}-\d{2}-\d{2}$/.test(day) ? day : null
}

/** A button of the floating bar: a pictogram and a word, round as the bar. */
function AddPill({
  icon: Icon,
  label,
  onClick,
  disabled,
  hint,
  primary,
}: {
  icon: React.ComponentType<{ className?: string }>
  label: string
  onClick: () => void
  disabled?: boolean
  hint?: string | undefined
  primary?: boolean
}) {
  const button = (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className={cn(
        'inline-flex h-8 items-center gap-1.5 rounded-full px-3 text-sm font-medium transition-colors disabled:pointer-events-none disabled:opacity-40',
        primary
          ? 'bg-background text-primary shadow-sm hover:bg-background/90'
          : 'hover:bg-primary-foreground/15',
      )}
    >
      <Icon className="size-4" /> {label}
    </button>
  )
  return hint ? (
    <Hint label={hint}>
      <span>{button}</span>
    </Hint>
  ) : (
    button
  )
}

/** A card showing the result kept from before while its query runs anew: from when. */
function StaleMark({ at }: { at: string }) {
  const date = new Date(at)
  const today = date.toDateString() === new Date().toDateString()
  const when = new Intl.DateTimeFormat(
    intlLocale(),
    today ? { timeStyle: 'short' } : { dateStyle: 'short', timeStyle: 'short' },
  ).format(date)
  return (
    <Hint label={$t('Données du {when}, en cours d’actualisation', { when })}>
      <span className="card-still inline-flex shrink-0 items-center gap-1 text-[11px] text-muted-foreground tabular-nums">
        <Loader2 className="size-3 animate-spin" /> {when}
      </span>
    </Hint>
  )
}

/** A card or a tab with this condition — or without any. */
function withCondition<T extends { condition?: DashboardCard['condition'] }>(
  x: T,
  condition: DashboardCard['condition'] | undefined,
): T {
  if (condition) return { ...x, condition }
  const { condition: _gone, ...rest } = x
  return rest as T
}

/** A menu's group title, as the dashboard's own menu has them. */
const MENU_LABEL = 'text-[11px] font-medium tracking-wide text-muted-foreground uppercase'

/** Where one was in a dashboard's grid when it was remounted (a save): to find it again. */
/** An A4 page in landscape, at 96 dpi: a dashboard set to it reads as it prints. */
const A4_WIDTH = 1123

const KEPT_SCROLL = new Map<string, { top: number; at: number }>()

/** Cards whose entrance was played, for the session: shown at once since, drawn without growing. */
const PLAYED = new Set<string>()

const refKey = (r: { field: string; join?: string }) => `${r.join ?? ''}.${r.field}`

export function substitute(
  text: string,
  parameters: readonly DashboardParameter[],
  values: Values,
): string {
  const fold = (x: string) => x.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().trim()
  return text.replace(/\{\{\s*([^{}]+?)\s*\}\}/g, (whole, name: string) => {
    const p = parameters.find((x) => x.id === name || fold(filterName(x)) === fold(name))
    if (!p) return whole
    return valueLabelFor(p, values[p.id]) || $t('(tout)')
  })
}

interface CardProps {
  card: DashboardCard
  /** Draws a `block` card: the page's own (the home page's lists). */
  renderBlock?: ((card: DashboardCard) => React.ReactNode) | undefined
  /** Draws a `group` card's panes and what they hold. */
  renderGroup?: (card: DashboardCard) => React.ReactNode
  /** In a stack of numbers: no frame of its own, the stack's is. */
  flat?: boolean
  /** What a card dragged over it would do: stacked with it. */
  aimed?: boolean
  /** What a card dragged over it would do: put before it, or after it. */
  beside?: 'before' | 'after'
  dashboardId: string
  parameters: readonly DashboardParameter[]
  values: Values
  tick: number
  fresh: boolean
  editing: boolean
  draft: boolean
  runner: Runner
  selectedParameter: DashboardParameter | null
  onResult: (cardId: string, r: RunResult, viz: Viz) => void
  /** The catalog column each filter tied to the card restricts, read off its question. */
  onColumns?: (cardId: string, columns: Readonly<Record<string, string>>) => void
  onPoint: (card: DashboardCard, p: PointClick) => void
  /** A right click on a point: with the values the card was run with, to read its rows by. */
  onPointMenu: (card: DashboardCard, p: PointClick, values: Values, title: string) => void
  onChange: (patch: Partial<DashboardCard>) => void
  onRemove: () => void
  onDuplicate: () => void
  onFullscreen: (title: string) => void
  publicMode: boolean
  /** Filters chosen by clicks on this card: it is not narrowed by them, it shows them. */
  selection?: { readonly params: readonly string[]; readonly values: readonly string[] }
  /** Filters set in passing by a click on another card: they narrow this one too. */
  extra?: readonly Constraint[]
  /** The other tabs it can go to, and where else it can go — when it can move. */
  moveTabs?: readonly DashboardTab[]
  onMoveToTab?: (tab: string) => void
  onMoveElsewhere?: () => void
  /** A card keeping its query to itself (the copilot's): it becomes a question to edit. */
  onEditQuestion?: () => void
  /** Being edited: its display condition, set here — and whether it holds now. */
  onCondition?: () => void
  conditionShown?: boolean | undefined
  /** A filter pane: its filter, its value, where its values are read, and how it changes. */
  pane?: FilterPane
  /** Leaving for the card's question: notes where one was, to come back to it. */
  onLeave?: () => void
  /** Reached on screen: the card rises into place, its chart draws itself. */
  revealed?: boolean
  /** Its turn in the wave of cards appearing together. */
  revealDelay?: number
  /** Not yet near the screen: its query waits until one scrolls to it (a result cached shows still). */
  near?: boolean
  /** The dashboard's cards — what a summary reads. */
  allCards?: readonly DashboardCard[]
  summarizer?: Summarizer
  /** A stack, edited: turns it from side by side to one above the other, and back. */
  onFlip?: () => void
  /** What people say of the card: its comments, its chart's annotations. */
  /** « Pourquoi ça bouge ? » on its last period, when it moves along a date. */
  onExplain?: () => void
  /** The card drilled into: the way back, step by step (« Tout › 2026 › mars »). */
  trail?: { readonly steps: readonly string[]; readonly onGo: (depth: number) => void }
  talk?: {
    readonly comments: readonly CardComment[]
    readonly annotations: readonly Annotation[]
    readonly onAdd: (body: string) => Promise<void>
    readonly onDelete: (id: string) => Promise<void>
    readonly onDeleteAnnotation: (id: string) => Promise<void>
  }
}

interface FilterPane {
  readonly parameter: DashboardParameter | undefined
  readonly value: ParameterValue | null | undefined
  readonly columnId: string | undefined
  readonly linked: { column: string; values: string[] }[]
  readonly onChange: (v: ParameterValue | null) => void
}

/** Whether a result column can be what a filter restricts. */
function fitsParameter(parameter: DashboardParameter, c: ResultColumn): boolean {
  switch (parameter.type) {
    case 'date':
      return c.type === 'date' || c.type === 'datetime'
    case 'temporal_unit':
      return c.type === 'date' || c.type === 'datetime' || !!c.unit
    case 'number':
      return c.type === 'number' && !c.unit
    default:
      return (c.type === 'text' || c.type === 'number' || c.type === 'boolean') && !c.unit
  }
}

/**
 * A filter set in passing — a click on a chart no filter of the dashboard is tied to —: a column
 * of a table, kept on screen only. It narrows every card reading that table, but the one clicked.
 */
interface PassingFilter {
  readonly id: string
  /** The table its column belongs to; none for a SQL result's column, known by its name. */
  readonly table?: string
  readonly field: string
  readonly label: string
  readonly type: 'category' | 'date'
  readonly value: ParameterValue
  /** The values clicked, as the chart holds them, and as it shows them. */
  readonly raw: readonly string[]
  readonly shown: readonly string[]
  /** The card clicked: it keeps all its marks, the chosen ones highlighted. */
  readonly origin: string
}

/** Whether a click on this point can filter the dashboard in passing (`sql`: on a SQL card). */
function passable(p: PointClick, sql: boolean): boolean {
  if (p.column.bin || p.value === null || p.value === undefined) return false
  if (p.column.source) return !!p.column.source.table
  return sql && !p.column.name.includes('.') && !p.column.name.includes('#')
}

/** A column several cards share: what « Relier toutes les cartes » offers. */
interface Candidate {
  readonly key: string
  readonly label: string
  readonly cards: ReadonlyMap<string, ColumnRef>
}

/** The columns of the loaded cards a filter could restrict, the most shared first. */
function candidates(
  parameter: DashboardParameter,
  cards: readonly DashboardCard[],
  results: ReadonlyMap<string, RunResult>,
): Candidate[] {
  const out = new Map<string, { label: string; cards: Map<string, ColumnRef> }>()
  for (const card of cards) {
    if (card.kind !== 'question') continue
    for (const c of results.get(card.id)?.columns ?? []) {
      if (!c.source || !fitsParameter(parameter, c)) continue
      const key = c.source.column ?? `${c.source.table}.${c.source.field}`
      const entry = out.get(key) ?? {
        label: c.label.replace(/ : .*$/, '').replace(/^.* → /, ''),
        cards: new Map<string, ColumnRef>(),
      }
      if (!entry.cards.has(card.id))
        entry.cards.set(card.id, {
          field: c.source.field,
          ...(c.source.join ? { join: c.source.join } : {}),
        })
      out.set(key, entry)
    }
  }
  return [...out.entries()]
    .map(([key, v]) => ({ key, ...v }))
    .sort((a, b) => b.cards.size - a.cards.size || a.label.localeCompare(b.label))
}

function MappingSelect({
  card,
  result,
  parameter,
  onChange,
  variables,
  sourceColumns,
  sqlCard,
}: {
  card: DashboardCard
  result?: RunResult
  parameter: DashboardParameter
  onChange: (m: CardMapping[]) => void
  variables: readonly string[]
  sourceColumns: readonly ColumnOption[]
  sqlCard: boolean
}) {
  const current = (card.mappings ?? []).find((m) => m.parameter === parameter.id)
  const value = current
    ? 'column' in current.target
      ? `c:${refKey(current.target.column)}`
      : `v:${current.target.variable}`
    : 'none'
  // A SQL result's columns have no source, but its statement is filtered by their name.
  const cols = (result?.columns ?? []).filter(
    (c) =>
      (c.source || (sqlCard && !c.name.includes('.') && !c.name.includes('#'))) &&
      fitsParameter(parameter, c),
  )
  const fitsKind = (k: string) =>
    parameter.type === 'date' || parameter.type === 'temporal_unit'
      ? k === 'date' || k === 'datetime'
      : parameter.type === 'number'
        ? k === 'number'
        : ['text', 'number', 'boolean'].includes(k)
  const options = [
    // Unlinked first, apart: choosing it switches the filter off for this card.
    {
      value: 'none',
      label: $t('Non relié'),
      divider: true,
      render: (
        <span className="flex items-center gap-2 text-muted-foreground">
          <Unlink className="size-3.5" /> {$t('Non relié')}
        </span>
      ),
    },
    ...sourceColumns
      .filter((o) => fitsKind(o.kind))
      .map((o) => ({
        value: `c:${refKey(o.ref)}`,
        label: o.join ? `${o.group} → ${o.label}` : o.label,
      })),
    ...cols.map((c) => ({
      value: `c:${refKey({ field: c.source?.field ?? c.name, ...(c.source?.join ? { join: c.source.join } : {}) })}`,
      label: c.label.replace(/ : .*$/, ''),
    })),
    ...variables.map((v) => ({ value: `v:${v}`, label: `{{${v}}}` })),
  ]
  const unique = options.filter((o, i) => options.findIndex((x) => x.value === o.value) === i)
  return (
    <div className="absolute inset-0 z-20 flex items-center justify-center rounded-xl bg-background/85 p-4 backdrop-blur-[1px]">
      <div className="w-full max-w-60 space-y-2 text-center">
        <div className="text-xs text-muted-foreground">
          {$t('Relier « {label} » à', { label: filterName(parameter) })}
        </div>
        <Choice
          value={value}
          onValueChange={(v) => {
            const others = (card.mappings ?? []).filter((m) => m.parameter !== parameter.id)
            if (v === 'none') return onChange(others)
            if (v.startsWith('v:'))
              return onChange([
                ...others,
                { parameter: parameter.id, target: { variable: v.slice(2) } },
              ])
            // Only the first dot: a model's column can be named `jointure.champ`.
            const key = v.slice(2)
            const dot = key.indexOf('.')
            const join = key.slice(0, dot)
            const field = key.slice(dot + 1)
            const column: ColumnRef = join ? { join, field } : { field }
            onChange([...others, { parameter: parameter.id, target: { column } }])
          }}
          options={unique}
          aria-label={$t('Colonne')}
          className="w-full"
          size="default"
        />
        {!result ? (
          <div className="text-[11px] text-muted-foreground">
            {$t('Le résultat de la carte se charge…')}
          </div>
        ) : null}
      </div>
    </div>
  )
}

function CardFrame(props: CardProps) {
  const {
    card,
    parameters,
    tick,
    fresh,
    editing,
    draft,
    runner,
    selectedParameter,
    onResult,
    onColumns,
    onPoint,
    onPointMenu,
    onChange,
    onRemove,
    onDuplicate,
    onFullscreen,
    publicMode,
    moveTabs = [],
    onMoveToTab,
    onMoveElsewhere,
    onEditQuestion,
    onCondition,
    conditionShown,
    pane,
    allCards,
    summarizer,
    talk,
    selection,
  } = props
  // Its passing filters, the same list kept while they are: its table's remote calls stay put.
  const extraKey = JSON.stringify(props.extra ?? [])
  const extra = useMemo(
    () => (extraKey === '[]' ? undefined : (JSON.parse(extraKey) as Constraint[])),
    [extraKey],
  )
  const isQuestion = card.kind === 'question'
  // The card a selection was clicked on keeps all its categories: one can add to it.
  const own = useMemo(
    () =>
      selection?.params.length
        ? Object.fromEntries(
            Object.entries(props.values).filter(([k]) => !selection.params.includes(k)),
          )
        : props.values,
    [props.values, selection],
  )
  const values = own
  const { data: question } = useQuestion(
    isQuestion && card.question && !publicMode ? card.question : null,
  )
  const [alerting, setAlerting] = useState(false)
  const [styling, setStyling] = useState(false)
  const surface = cardSurface(card)
  // A chart read as the table of its numbers, for a moment — the card itself unchanged.
  const [asTable, setAsTable] = useState(false)
  const frameRef = useRef<HTMLDivElement>(null)
  // Reached: its chart is drawn once the card has nearly risen into place, so its bars are seen growing.
  const [drawn, setDrawn] = useState(props.revealed !== false)
  useEffect(() => {
    if (props.revealed !== true || drawn) return
    const t = setTimeout(() => setDrawn(true), (props.revealDelay ?? 0) + 260)
    return () => clearTimeout(t)
  }, [props.revealed, props.revealDelay, drawn])
  // Its entrance — rising, growing from zero, counting up — is played once: not again on another
  // tab or coming back to the dashboard. A filter still moves its marks to their new values.
  const playKey = `${props.dashboardId}:${card.id}`
  const [played, setPlayed] = useState(() => PLAYED.has(playKey))
  /** The card as an image in the clipboard: to paste in a message, a slide. */
  const copyImage = async () => {
    const el = frameRef.current
    if (!el) return
    try {
      const { domToBlob } = await import('modern-screenshot')
      const style = getComputedStyle(el)
      const blob = await domToBlob(el, {
        scale: 2,
        backgroundColor: style.backgroundColor || '#ffffff',
        // The card's own buttons stay out of the picture.
        filter: (node) =>
          !(
            node instanceof HTMLElement &&
            (node.matches('button[aria-label], [role="toolbar"]') ||
              node.dataset.noshot !== undefined)
          ),
      })
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })])
      toast.success($t('Carte copiée en image : collez-la où vous voulez.'))
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }
  const router = useRouter()
  const openQuestion = () => {
    props.onLeave?.()
    if (card.question) router.push(`/question/${card.question}`)
  }
  const exportCard = async (format: 'csv' | 'xlsx' | 'json') => {
    try {
      await download(`/v1/dashboards/${props.dashboardId}/cards/${card.id}/export`, {
        values,
        format,
        name: title,
        ...(extra?.length ? { constraints: extra } : {}),
      })
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }
  const run = useCardRun({
    card,
    dashboardId: props.dashboardId,
    values,
    tick,
    fresh,
    draft,
    runner,
    enabled: isQuestion && props.near !== false,
    ...(extra?.length ? { extra } : {}),
  })
  const showing = !!run.data && drawn
  useEffect(() => {
    if (played || !showing) return
    const t = setTimeout(() => {
      PLAYED.add(playKey)
      setPlayed(true)
    }, 1400)
    return () => clearTimeout(t)
  }, [played, showing, playKey])
  const viz = card.visualization ??
    question?.visualization ?? { type: 'table' as VisualizationType }
  useEffect(() => {
    if (run.data) onResult(card.id, run.data, viz)
  }, [run.data, card.id, onResult, viz])
  // The variables a rule may compare to: the filters tied to the question's.
  const ruleVariables: Record<string, unknown> = Object.fromEntries(
    (card.mappings ?? []).flatMap((m) =>
      'variable' in m.target ? [[m.target.variable, values[m.parameter]]] : [],
    ),
  )
  const tint =
    run.data && !asTable && isQuestion
      ? cardTint(viz.type, run.data, (viz.settings ?? {}) as VisualizationSettings, ruleVariables)
      : null
  const title =
    card.title ||
    question?.name ||
    (card.kind === 'filter' && pane?.parameter ? filterName(pane.parameter) : '')
  // Its table, holding the first rows only: searched over every row, exported whole, by the server.
  const tableRemote = useMemo<TableRemoteApi | null>(
    () =>
      isQuestion && !publicMode
        ? {
            search: (search) =>
              runner(card, values, {
                fresh: false,
                draft,
                search,
                ...(extra?.length ? { constraints: extra } : {}),
              }),
            ...(draft
              ? {}
              : {
                  export: (format: 'csv' | 'xlsx', search?: TableSearch) =>
                    download(`/v1/dashboards/${props.dashboardId}/cards/${card.id}/export`, {
                      values,
                      format,
                      name: title,
                      ...(search ? { search } : {}),
                      ...(extra?.length ? { constraints: extra } : {}),
                    }),
                }),
          }
        : null,
    [isQuestion, publicMode, runner, card, values, draft, props.dashboardId, title, extra],
  )
  const [editingTitle, setEditingTitle] = useState(false)
  const [toolbarSlot, setToolbarSlot] = useState<HTMLDivElement | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [clickOpen, setClickOpen] = useState(false)
  const builderQuery =
    question?.query.kind === 'builder'
      ? question.query
      : card.query?.kind === 'builder'
        ? card.query
        : null
  const { data: tables = [] } = useTables(undefined, true)
  // A model — the source, or joined —: its columns read off one of its rows (not on a public page).
  const { data: models = [] } = useModels(!publicMode)
  const sourceModel = useModelColumns(
    !publicMode && builderQuery?.source.kind === 'question' ? builderQuery.source.id : null,
  )
  const joinedIds = useMemo(
    () =>
      publicMode
        ? []
        : [
            ...new Set(
              (builderQuery?.joins ?? []).flatMap((j) =>
                j.source.kind === 'question' ? [j.source.id] : [],
              ),
            ),
          ],
    [builderQuery?.joins, publicMode],
  )
  const joinedColumns = useModelsColumns(joinedIds)
  const joinedKey = joinedColumns.map((q) => q.dataUpdatedAt).join(',')
  // biome-ignore lint/correctness/useExhaustiveDependencies: the joined models' columns follow `joinedKey`
  const sourceColumns = useMemo(() => {
    if (!builderQuery) return []
    const map = new Map(tables.map((t) => [t.id, t]))
    const joined = new Map<string, ModelColumns>()
    joinedIds.forEach((id, i) => {
      const columns = joinedColumns[i]?.data
      if (columns)
        joined.set(id, { name: models.find((m) => m.id === id)?.name ?? $t('Modèle'), columns })
    })
    const source =
      builderQuery.source.kind === 'table' ? (map.get(builderQuery.source.id) ?? null) : null
    // A joined column is offered only when the question already has that join: a filter cannot add one.
    return columnOptions(source, map, builderQuery, sourceModel.data, joined).filter(
      (o) => !o.join || (builderQuery.joins ?? []).some((j) => j.alias === o.join?.alias),
    )
  }, [builderQuery, tables, sourceModel.data, joinedIds, joinedKey, models])
  // The column a filter restricts, from the question itself: a count shows none of its columns,
  // and a filter tied to it still lists its values. A SQL card's variable: the column it is
  // compared with, in a table the statement reads.
  const sqlQuery =
    question?.query.kind === 'sql' ? question.query : card.query?.kind === 'sql' ? card.query : null
  useEffect(() => {
    if (!onColumns || (!sourceColumns.length && !(sqlQuery && tables.length))) return
    const ids: Record<string, string> = {}
    for (const m of card.mappings ?? []) {
      if ('variable' in m.target) {
        const name = m.target.variable
        const v = sqlQuery?.variables?.find((x) => x.name === name)
        const id = sqlQuery && v ? sqlVariableColumn(sqlQuery.sql, v, tables) : undefined
        if (id) ids[m.parameter] = id
        continue
      }
      const key = refKey(m.target.column)
      const id = sourceColumns.find((o) => refKey(o.ref) === key)?.columnId
      if (id) ids[m.parameter] = id
    }
    onColumns(card.id, ids)
  }, [onColumns, sourceColumns, sqlQuery, tables, card.id, card.mappings])
  // A SQL card's result columns can take a filter too: the server wraps its statement.
  const sqlCard = (question?.query.kind ?? card.query?.kind ?? 'builder') !== 'builder'
  const variables =
    question && question.query.kind !== 'builder'
      ? (question.query.variables ?? []).map((v) => v.name)
      : card.query && card.query.kind !== 'builder'
        ? (card.query.variables ?? []).map((v) => v.name)
        : []

  if (card.kind === 'heading') {
    return (
      <div
        className={cn(
          'group flex h-full items-center',
          editing && 'rounded-xl border border-dashed px-3',
        )}
      >
        {editing ? (
          <GripVertical className="card-handle mr-2 size-4 shrink-0 cursor-move text-muted-foreground" />
        ) : null}
        <div className="min-w-0 flex-1 self-stretch">
          <HeadingView
            text={substitute(card.text ?? '', parameters, values)}
            icon={card.icon}
            style={card.heading}
          >
            {editing ? (
              <input
                value={card.text ?? ''}
                onChange={(e) => onChange({ text: e.target.value })}
                className={cn(
                  'card-still w-full min-w-0 bg-transparent tracking-tight outline-none',
                  {
                    sm: 'text-base',
                    md: 'text-xl',
                    lg: 'text-2xl',
                    xl: 'text-3xl',
                    '2xl': 'text-4xl',
                  }[card.heading?.size ?? 'md'],
                  card.heading?.weight === 'bold'
                    ? 'font-bold'
                    : card.heading?.weight === 'medium'
                      ? 'font-medium'
                      : 'font-semibold',
                  card.heading?.uppercase && 'uppercase',
                  card.heading?.align === 'center'
                    ? 'text-center'
                    : card.heading?.align === 'right'
                      ? 'text-right'
                      : '',
                )}
                style={{
                  ...(card.heading?.color ? { color: card.heading.color } : {}),
                  ...(card.heading?.font
                    ? { fontFamily: `'${card.heading.font}', var(--font-sans)` }
                    : {}),
                }}
                placeholder={$t('Titre de section')}
              />
            ) : undefined}
          </HeadingView>
        </div>
        {editing ? (
          <HeadingStyleButton style={card.heading} onChange={(heading) => onChange({ heading })} />
        ) : null}
        {editing ? (
          <Hint label={$t('Dupliquer')}>
            <button
              type="button"
              onClick={onDuplicate}
              className="card-still mb-2 ml-1 rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-accent hover:text-foreground"
              aria-label={$t('Dupliquer')}
            >
              <Copy className="size-4" />
            </button>
          </Hint>
        ) : null}
        {editing ? (
          <button
            type="button"
            onClick={onRemove}
            className="card-still mb-2 ml-1 rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-destructive/10 hover:text-destructive"
            aria-label={$t('Retirer')}
          >
            <Trash2 className="size-4" />
          </button>
        ) : null}
      </div>
    )
  }

  if (card.kind === 'separator') {
    return (
      <div
        className={cn(
          'group relative flex h-full items-center gap-2',
          editing && 'rounded-lg border border-dashed px-2',
        )}
      >
        {editing ? (
          <GripVertical className="card-handle size-4 shrink-0 cursor-move text-muted-foreground" />
        ) : null}
        <div className="min-w-0 flex-1 self-stretch">
          <SeparatorView card={card} />
        </div>
        {editing ? <SeparatorStyleButton card={card} onChange={onChange} /> : null}
        {editing ? (
          <Hint label={$t('Dupliquer')}>
            <button
              type="button"
              onClick={onDuplicate}
              className="card-still rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-accent hover:text-foreground"
              aria-label={$t('Dupliquer')}
            >
              <Copy className="size-4" />
            </button>
          </Hint>
        ) : null}
        {editing ? (
          <button
            type="button"
            onClick={onRemove}
            className="card-still rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-destructive/10 hover:text-destructive"
            aria-label={$t('Retirer')}
          >
            <Trash2 className="size-4" />
          </button>
        ) : null}
      </div>
    )
  }

  return (
    <div
      ref={frameRef}
      // What the copilot looks for when it is asked to look at this card.
      data-card-ref={card.id}
      data-card-title={title}
      // The wave's delay for rising only: the shadow under the pointer stays immediate.
      style={{
        ...surface.style,
        // A value's colour, softly behind it: over the card's own colour, if it has one.
        ...(tint
          ? {
              background: `linear-gradient(160deg, color-mix(in srgb, ${tint} 22%, var(--card)), color-mix(in srgb, ${tint} 10%, var(--card)))`,
              borderColor: `color-mix(in srgb, ${tint} 30%, transparent)`,
            }
          : {}),
        ...(props.revealDelay
          ? { transitionDelay: `${props.revealDelay}ms, ${props.revealDelay}ms, 0ms` }
          : {}),
      }}
      className={cn(
        'theme-card group relative flex h-full flex-col overflow-hidden rounded-[22px] border border-transparent bg-card shadow-[0_1px_2px_rgba(16,24,40,0.03),0_10px_30px_-20px_rgba(16,24,40,0.18)] transition-shadow duration-200 hover:shadow-[0_1px_2px_rgba(16,24,40,0.04),0_18px_40px_-20px_rgba(16,24,40,0.26)] dark:border-border/60',
        // Set off: the brand's colour, softly. Dark: a black card, its contents drawn for it.
        // Not reached yet: low and transparent; reached, it rises into place.
        props.revealed === false && 'translate-y-4 scale-[0.985] opacity-0',
        props.revealed !== undefined &&
          'transition-[opacity,transform,box-shadow] duration-700 ease-[cubic-bezier(0.2,0.8,0.2,1)]',
        surface.className,
        played && 'motion-played',
        editing && 'ring-primary/30 hover:ring-2',
        props.flat &&
          'rounded-xl border-0 bg-transparent shadow-none hover:shadow-none dark:border-transparent',
        props.aimed && 'ring-2 ring-primary ring-offset-2 ring-offset-background',
        card.kind === 'group' && editing && 'overflow-visible',
      )}
    >
      {props.aimed ? (
        <span className="pointer-events-none absolute top-2 left-1/2 z-10 -translate-x-1/2 rounded-full bg-primary px-2.5 py-0.5 text-xs font-medium text-primary-foreground shadow">
          {$t('Empiler ici')}
        </span>
      ) : null}
      {props.beside ? (
        <span
          className={cn(
            'pointer-events-none absolute inset-y-3 z-10 w-1 rounded-full bg-primary shadow-[0_0_0_3px_color-mix(in_srgb,var(--primary)_25%,transparent)]',
            props.beside === 'before' ? 'left-1' : 'right-1',
          )}
        />
      ) : null}
      {(editing ||
        isQuestion ||
        (title && !['buttons', 'link', 'variable', 'image'].includes(card.kind))) &&
      card.kind !== 'text' ? (
        <div className="flex h-11 shrink-0 items-center gap-2 px-4">
          {editing ? (
            <GripVertical className="card-handle size-4 shrink-0 cursor-move text-muted-foreground" />
          ) : null}
          {editing ? (
            <span className="card-still shrink-0">
              <IconPicker
                value={card.icon ?? null}
                onChange={(icon) => onChange({ icon: icon ?? undefined })}
                size="xs"
              />
            </span>
          ) : card.icon ? (
            <span className="theme-card-icon flex size-7 shrink-0 items-center justify-center rounded-lg border bg-muted/40 text-muted-foreground">
              <LookIcon name={card.icon} className="size-4" />
            </span>
          ) : null}
          {editing && editingTitle ? (
            <input
              autoFocus
              value={card.title ?? title}
              onChange={(e) => onChange({ title: e.target.value })}
              onBlur={() => setEditingTitle(false)}
              className="card-still flex-1 bg-transparent text-[15px] font-semibold outline-none"
            />
          ) : (
            <h3
              className="theme-title min-w-0 flex-1 truncate text-[14.5px] font-semibold tracking-[-0.01em]"
              onDoubleClick={() => editing && setEditingTitle(true)}
            >
              {card.question && !publicMode && !editing ? (
                <Link
                  href={`/question/${card.question}`}
                  prefetch={false}
                  onClick={() => props.onLeave?.()}
                  className="block max-w-full hover:text-primary hover:underline"
                >
                  <FullText text={title} side="top" className="block truncate" />
                </Link>
              ) : onEditQuestion ? (
                <button
                  type="button"
                  onClick={onEditQuestion}
                  className="card-still max-w-full truncate text-left hover:text-primary hover:underline"
                >
                  <FullText text={title} side="top" className="block truncate" />
                </button>
              ) : editing && !title && card.kind === 'group' ? (
                <button
                  type="button"
                  onClick={() => setEditingTitle(true)}
                  className="card-still max-w-full truncate text-left text-[13px] font-normal text-muted-foreground hover:text-foreground"
                >
                  {$t('Ajouter un titre')}
                </button>
              ) : (
                <FullText text={title} side="top" className="block truncate" />
              )}
            </h3>
          )}
          {props.onFlip ? (
            <Hint
              label={card.group?.vertical ? $t('Disposer côte à côte') : $t('Disposer en colonne')}
            >
              <button
                type="button"
                onClick={props.onFlip}
                className="card-still rounded-md p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
                aria-label={
                  card.group?.vertical ? $t('Disposer côte à côte') : $t('Disposer en colonne')
                }
              >
                {card.group?.vertical ? (
                  <Columns3 className="size-4" />
                ) : (
                  <Rows3 className="size-4" />
                )}
              </button>
            </Hint>
          ) : null}
          {/* A table's search, here rather than on a line of its own. */}
          {isQuestion ? (
            <div
              ref={setToolbarSlot}
              className="card-still flex min-w-0 items-center gap-1.5 empty:hidden"
            />
          ) : null}
          {editing && card.condition?.rules.length ? (
            <Hint label={`${$t('Affichée si')} ${conditionSummary(card.condition, parameters)}`}>
              <button
                type="button"
                onClick={onCondition}
                className={cn(
                  'card-still inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium',
                  conditionShown === false
                    ? 'bg-amber-50 text-amber-800 dark:bg-amber-950 dark:text-amber-200'
                    : 'bg-violet-50 text-violet-700 dark:bg-violet-950 dark:text-violet-300',
                )}
              >
                {conditionShown === false ? (
                  <EyeOff className="size-3" />
                ) : (
                  <Eye className="size-3" />
                )}
                {conditionShown === false ? $t('Masquée') : $t('Conditionnelle')}
              </button>
            </Hint>
          ) : null}
          {editing && card.print === false ? (
            <Hint label={$t('Absente du PDF et des envois')}>
              <button
                type="button"
                onClick={() => onChange({ print: undefined })}
                className="card-still inline-flex shrink-0 items-center gap-1 rounded-full bg-muted px-2 py-0.5 text-[11px] font-medium text-muted-foreground"
              >
                <Printer className="size-3" />
                {$t('Non imprimée')}
              </button>
            </Hint>
          ) : null}
          {run.isFetching && run.data?.stale && run.data.cached_at ? (
            <StaleMark at={run.data.cached_at} />
          ) : run.isFetching && run.data ? (
            <Loader2 className="size-3.5 animate-spin text-muted-foreground" />
          ) : null}
          {talk && !editing ? (
            <CommentsButton
              comments={talk.comments}
              annotations={talk.annotations}
              onAdd={talk.onAdd}
              onDelete={talk.onDelete}
              onDeleteAnnotation={talk.onDeleteAnnotation}
            />
          ) : null}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                className="card-still rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-accent data-[state=open]:opacity-100"
                aria-label={$t('Actions de la carte')}
              >
                <Ellipsis className="size-4" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
              align="end"
              className="w-auto min-w-64 [&_[role=menuitem]]:whitespace-nowrap"
            >
              {/* The card: what one does with it, as one reads it. */}
              <DropdownMenuLabel className={MENU_LABEL}>{$t('Carte')}</DropdownMenuLabel>
              <DropdownMenuGroup>
                {isQuestion ? (
                  <DropdownMenuItem onSelect={() => void run.refetch()}>
                    <RefreshCw /> {$t('Rafraîchir')}
                  </DropdownMenuItem>
                ) : null}
                <DropdownMenuItem onSelect={() => onFullscreen(title)}>
                  <Maximize2 /> {$t('Agrandir')}
                </DropdownMenuItem>
                {isQuestion && viz.type !== 'table' && viz.type !== 'pivot' ? (
                  <DropdownMenuItem onSelect={() => setAsTable((v) => !v)}>
                    {asTable ? <BarChart3 /> : <Table2 />}{' '}
                    {asTable ? $t('Voir le graphique') : $t('Voir en table')}
                  </DropdownMenuItem>
                ) : null}
                {isQuestion ? (
                  <DropdownMenuItem onSelect={() => void copyImage()}>
                    <ImageDown /> {$t('Copier en image')}
                  </DropdownMenuItem>
                ) : null}
                {props.onExplain && !editing ? (
                  <DropdownMenuItem onSelect={props.onExplain}>
                    <Sparkles className="text-violet-500" /> {$t('Pourquoi ça bouge ?')}
                  </DropdownMenuItem>
                ) : null}
                {isQuestion &&
                card.question &&
                !publicMode &&
                props.dashboardId !== HOME_DASHBOARD ? (
                  <DropdownMenuItem
                    onSelect={() => {
                      const figure = ['scalar', 'trend', 'progress'].includes(viz.type)
                      void pinToHome(card.question as string, viz.type)
                        .then(() =>
                          toast.success(
                            figure
                              ? $t('Indicateur épinglé à l’accueil.')
                              : $t('Question ajoutée à l’accueil.'),
                          ),
                        )
                        .catch((err: unknown) =>
                          toast.error(err instanceof Error ? err.message : String(err)),
                        )
                    }}
                  >
                    <Pin /> {$t('Épingler à l’accueil')}
                  </DropdownMenuItem>
                ) : null}
                {isQuestion && !publicMode ? (
                  <DropdownMenuSub>
                    <DropdownMenuSubTrigger>
                      <Download className="size-4" /> {$t('Exporter les données')}
                    </DropdownMenuSubTrigger>
                    <DropdownMenuSubContent className="w-44">
                      <DropdownMenuItem onSelect={() => void exportCard('csv')}>
                        <FileText /> CSV
                      </DropdownMenuItem>
                      <DropdownMenuItem onSelect={() => void exportCard('xlsx')}>
                        <FileSpreadsheet /> Excel (XLSX)
                      </DropdownMenuItem>
                      <DropdownMenuItem onSelect={() => void exportCard('json')}>
                        <Braces /> JSON
                      </DropdownMenuItem>
                    </DropdownMenuSubContent>
                  </DropdownMenuSub>
                ) : null}
              </DropdownMenuGroup>
              {/* The question behind it. */}
              {card.question && !publicMode ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuLabel className={MENU_LABEL}>{$t('Question')}</DropdownMenuLabel>
                  <DropdownMenuGroup>
                    <DropdownMenuItem onSelect={() => openQuestion()}>
                      <ExternalLink /> {$t('Ouvrir la question')}
                    </DropdownMenuItem>
                    {onEditQuestion ? (
                      <DropdownMenuItem onSelect={onEditQuestion}>
                        <Pencil /> {$t('Modifier la question')}
                      </DropdownMenuItem>
                    ) : null}
                    {!editing ? (
                      <DropdownMenuItem onSelect={() => setAlerting(true)}>
                        <BellRing /> {$t('Alertes…')}
                      </DropdownMenuItem>
                    ) : null}
                  </DropdownMenuGroup>
                </>
              ) : onEditQuestion ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={onEditQuestion}>
                    <Pencil /> {$t('Modifier la question')}
                  </DropdownMenuItem>
                </>
              ) : null}
              {/* While editing: how it behaves. */}
              {editing ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuLabel className={MENU_LABEL}>{$t('Réglages')}</DropdownMenuLabel>
                  <DropdownMenuGroup>
                    {['buttons', 'link', 'variable', 'image', 'summary'].includes(card.kind) ? (
                      <DropdownMenuItem onSelect={() => setSettingsOpen(true)}>
                        <Settings2 /> {$t('Réglages…')}
                      </DropdownMenuItem>
                    ) : null}
                    {isQuestion ? (
                      <DropdownMenuItem onSelect={() => setClickOpen(true)}>
                        <MousePointerClick /> {$t('Au clic sur un point…')}
                      </DropdownMenuItem>
                    ) : null}
                    {onCondition ? (
                      <DropdownMenuItem onSelect={onCondition}>
                        <Eye /> {$t('Condition d’affichage…')}
                      </DropdownMenuItem>
                    ) : null}
                    <DropdownMenuItem onSelect={() => setStyling(true)}>
                      <Palette /> {$t('Style de la carte…')}
                    </DropdownMenuItem>
                  </DropdownMenuGroup>
                </>
              ) : null}
              {/* Where it sits. */}
              {(onMoveToTab && moveTabs.length > 0) || onMoveElsewhere ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuLabel className={MENU_LABEL}>{$t('Déplacer')}</DropdownMenuLabel>
                  <DropdownMenuGroup>
                    {onMoveToTab && moveTabs.length > 0 ? (
                      <DropdownMenuSub>
                        <DropdownMenuSubTrigger>
                          <ArrowRightLeft className="size-4" /> {$t('Vers l’onglet')}
                        </DropdownMenuSubTrigger>
                        <DropdownMenuSubContent className="w-52">
                          {moveTabs.map((t) => (
                            <DropdownMenuItem key={t.id} onSelect={() => onMoveToTab(t.id)}>
                              {t.label}
                            </DropdownMenuItem>
                          ))}
                        </DropdownMenuSubContent>
                      </DropdownMenuSub>
                    ) : null}
                    {onMoveElsewhere ? (
                      <DropdownMenuItem onSelect={onMoveElsewhere}>
                        <LayoutDashboard /> {$t('Vers un autre tableau de bord…')}
                      </DropdownMenuItem>
                    ) : null}
                  </DropdownMenuGroup>
                </>
              ) : null}
              {editing ? (
                <>
                  <DropdownMenuSeparator />
                  <DropdownMenuGroup>
                    <DropdownMenuItem onSelect={() => setEditingTitle(true)}>
                      <Type /> {$t('Renommer')}
                    </DropdownMenuItem>
                    <DropdownMenuItem onSelect={onDuplicate}>
                      <Copy /> {$t('Dupliquer')}
                    </DropdownMenuItem>
                  </DropdownMenuGroup>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem className="text-destructive" onSelect={onRemove}>
                    <Trash2 /> {$t('Retirer')}
                  </DropdownMenuItem>
                </>
              ) : null}
            </DropdownMenuContent>
          </DropdownMenu>
          {editing && isQuestion ? (
            <Popover>
              <PopoverTrigger asChild>
                <button
                  type="button"
                  className="card-still rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-accent"
                  aria-label={$t('Visualisation')}
                >
                  <BarChart3 className="size-4" />
                </button>
              </PopoverTrigger>
              <PopoverContent align="end" className="w-80">
                <VizPicker
                  value={viz.type}
                  result={run.data ?? null}
                  onChange={(type) => onChange({ visualization: { ...viz, type } })}
                />
              </PopoverContent>
            </Popover>
          ) : null}
        </div>
      ) : null}
      {props.trail ? (
        <nav
          aria-label={$t('Exploration')}
          className="card-still -mt-1 flex min-w-0 shrink-0 items-center gap-1 overflow-hidden px-4 pb-1.5 text-xs"
        >
          <button
            type="button"
            onClick={() => props.trail?.onGo(0)}
            className="inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 font-medium text-primary hover:bg-primary/10"
          >
            <ZoomOut className="size-3.5" /> {$t('Tout')}
          </button>
          {props.trail.steps.map((label, i) => (
            <Fragment key={i}>
              <ChevronRight className="size-3 shrink-0 text-muted-foreground" />
              {i === (props.trail?.steps.length ?? 0) - 1 ? (
                <span className="truncate rounded-md bg-primary/10 px-1.5 py-0.5 font-medium text-primary">
                  {label}
                </span>
              ) : (
                <button
                  type="button"
                  onClick={() => props.trail?.onGo(i + 1)}
                  className="truncate rounded-md px-1.5 py-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                >
                  {label}
                </button>
              )}
            </Fragment>
          ))}
        </nav>
      ) : null}
      <div
        className={cn(
          'card-still relative min-h-0 flex-1',
          isQuestion || card.kind === 'block'
            ? 'px-3 pb-3'
            : card.kind === 'group'
              ? card.group?.style === 'row'
                ? 'px-1 pb-1'
                : 'flex flex-col px-4 pb-3'
              : card.kind === 'filter' || card.kind === 'summary'
                ? 'flex flex-col gap-2 px-3 pb-3'
                : ['buttons', 'link', 'variable'].includes(card.kind)
                  ? 'flex flex-col px-3 py-2'
                  : card.kind === 'image'
                    ? 'p-2'
                    : 'p-4',
          // A row's first card under no title: the stack starts at its top.
          card.kind === 'group' && card.group?.style === 'row' && !title && !editing && 'pt-1',
        )}
      >
        {card.kind === 'group' ? (
          (props.renderGroup?.(card) ?? null)
        ) : card.kind === 'block' ? (
          (props.renderBlock?.(card) ?? null)
        ) : card.kind === 'buttons' ? (
          <ButtonsView
            card={card}
            parameter={pane?.parameter}
            value={pane?.value}
            columnId={pane?.columnId}
            linked={pane?.linked ?? []}
            onChange={(v) => pane?.onChange(v)}
          />
        ) : card.kind === 'variable' ? (
          <VariableView
            card={card}
            parameter={pane?.parameter}
            value={pane?.value}
            onChange={(v) => pane?.onChange(v)}
          />
        ) : card.kind === 'link' ? (
          <LinkView card={card} parameters={parameters} values={values} publicMode={publicMode} />
        ) : card.kind === 'image' ? (
          <ImageView card={card} />
        ) : card.kind === 'summary' ? (
          <SummaryView
            card={card}
            cards={allCards ?? []}
            values={values}
            summarizer={summarizer}
            dashboardId={props.dashboardId}
            tick={tick}
            draft={draft}
            idle={props.near === false}
          />
        ) : card.kind === 'filter' ? (
          <>
            {editing ? (
              <Choice
                value={card.parameter ?? ''}
                onValueChange={(v) => onChange({ parameter: v })}
                options={parameters.map((x) => ({ value: x.id, label: filterName(x) }))}
                placeholder={$t('Choisir un filtre')}
                aria-label={$t('Filtre')}
                className="w-full"
              />
            ) : null}
            {!pane?.parameter ? (
              <p className="m-auto max-w-56 text-center text-xs text-muted-foreground">
                {parameters.length
                  ? $t('Choisissez le filtre que ce volet montre.')
                  : $t('Ajoutez d’abord un filtre au tableau de bord.')}
              </p>
            ) : pane.parameter.type === 'category' && pane.columnId ? (
              <ValueList
                key={`${pane.parameter.id}:${pane.columnId}`}
                fill
                columnId={pane.columnId}
                linked={pane.linked}
                multiple={pane.parameter.multiple !== false}
                selected={(Array.isArray(pane.value)
                  ? pane.value
                  : pane.value
                    ? [pane.value]
                    : []
                ).map(String)}
                onChange={(v) => pane.onChange(v.length ? v : null)}
              />
            ) : pane.parameter.type === 'category' ? (
              <p className="m-auto max-w-56 text-center text-xs text-muted-foreground">
                {$t(
                  'Reliez ce filtre à une carte : ses valeurs viennent de la colonne qu’il restreint.',
                )}
              </p>
            ) : (
              <div className="min-h-0 flex-1 overflow-auto">
                <ParameterEditor
                  p={pane.parameter}
                  value={pane.value}
                  linked={pane.linked}
                  onChange={pane.onChange}
                  onPick={pane.onChange}
                  onShare={() => undefined}
                  onDone={() => undefined}
                />
              </div>
            )}
          </>
        ) : card.kind === 'text' ? (
          editing ? (
            // A text has no header: its bar to take hold of it — the whole bar —, to copy or remove it.
            <div className="flex h-full min-h-0 flex-col gap-1">
              <div className="-mx-1 flex h-7 shrink-0 items-center gap-1">
                <span
                  className="card-handle flex h-full min-w-0 flex-1 cursor-move items-center text-muted-foreground"
                  title={$t('Déplacer')}
                >
                  <GripVertical className="size-4 shrink-0" />
                </span>
                <Hint label={$t('Dupliquer')}>
                  <button
                    type="button"
                    onClick={onDuplicate}
                    className="card-still rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-accent hover:text-foreground"
                    aria-label={$t('Dupliquer')}
                  >
                    <Copy className="size-4" />
                  </button>
                </Hint>
                <button
                  type="button"
                  onClick={onRemove}
                  className="card-still rounded-md p-1 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-destructive/10 hover:text-destructive"
                  aria-label={$t('Retirer')}
                >
                  <Trash2 className="size-4" />
                </button>
              </div>
              <Textarea
                value={card.text ?? ''}
                onChange={(e) => onChange({ text: e.target.value })}
                className="card-still min-h-0 flex-1 resize-none text-sm"
                placeholder={$t(
                  'Texte en Markdown ; citez un filtre par son nom, entre doubles accolades : {{Région}}',
                )}
              />
            </div>
          ) : (
            <div className="prose-sm h-full overflow-auto text-sm leading-relaxed text-muted-foreground [&_a]:text-primary [&_h1]:text-lg [&_h1]:font-semibold [&_h2]:font-semibold [&_li]:ml-4 [&_ul]:list-disc [&_strong]:text-foreground">
              <Markdown remarkPlugins={[remarkGfm]}>
                {substitute(card.text ?? '', parameters, values)}
              </Markdown>
            </div>
          )
        ) : card.kind === 'embed' ? (
          editing ? (
            <Input
              value={card.url ?? ''}
              onChange={(e) => onChange({ url: e.target.value })}
              placeholder="https://…"
            />
          ) : card.url ? (
            <iframe
              src={card.url}
              title={title}
              className="size-full rounded-md border-0"
              sandbox="allow-scripts allow-same-origin allow-popups"
            />
          ) : null
        ) : run.error ? (
          <ErrorState
            error={run.error}
            context={{ dashboard: props.dashboardId, card: `${title} (${card.id})` }}
            onRetry={() => void run.refetch()}
          />
        ) : run.data && (props.revealed === undefined || drawn) ? (
          <StillMotion.Provider value={played}>
            <DarkSurface.Provider value={surface.dark}>
              <TableRemote.Provider value={tableRemote}>
                <RuleVariables.Provider value={ruleVariables}>
                  <Visualization
                    result={run.data}
                    viz={asTable ? { ...viz, type: 'table' } : viz}
                    compact
                    onPointClick={(p) => onPoint(card, p)}
                    {...(editing
                      ? {}
                      : { onPointMenu: (p: PointClick) => onPointMenu(card, p, values, title) })}
                    {...(selection?.values.length ? { selected: selection.values } : {})}
                    persistKey={`card:${props.dashboardId}:${card.id}`}
                    exportName={title}
                    toolbarSlot={toolbarSlot}
                    {...(talk?.annotations.length ? { annotations: talk.annotations } : {})}
                  />
                </RuleVariables.Provider>
              </TableRemote.Provider>
            </DarkSurface.Provider>
          </StillMotion.Provider>
        ) : (
          <ChartSkeleton
            type={asTable ? 'table' : (card.visualization ?? question?.visualization)?.type}
          />
        )}
        {editing && selectedParameter && isQuestion ? (
          <MappingSelect
            card={card}
            result={run.data}
            parameter={selectedParameter}
            variables={variables}
            sourceColumns={sourceColumns}
            sqlCard={sqlCard}
            onChange={(mappings) => onChange({ mappings })}
          />
        ) : null}
      </div>
      {clickOpen ? (
        <ClickDialog card={card} open onOpenChange={setClickOpen} onApply={onChange} />
      ) : null}
      {settingsOpen ? (
        <CardSettingsDialog
          card={card}
          open
          onOpenChange={setSettingsOpen}
          parameters={parameters}
          cards={(allCards ?? []).filter((c) => c.kind === 'question')}
          titleOf={(c) => c.title || $t('Carte sans titre')}
          onApply={onChange}
        />
      ) : null}
      {styling ? (
        <CardStyleDialog
          card={card}
          onSave={(style) => onChange(style as Partial<DashboardCard>)}
          onClose={() => setStyling(false)}
        />
      ) : null}
      {alerting && card.question ? (
        <AlertsDialog
          question={{ id: card.question, name: question?.name ?? title }}
          onClose={() => setAlerting(false)}
        />
      ) : null}
    </div>
  )
}

export function QuestionPicker({
  open,
  onOpenChange,
  onPick,
  onNew,
  title,
}: {
  open: boolean
  onOpenChange: (o: boolean) => void
  onPick: (q: ItemSummary) => void
  onNew?: () => void
  title?: string
}) {
  const [q, setQ] = useState('')
  const { data } = useQuery({
    queryKey: ['search', q, 'picker'],
    queryFn: () => api.get<{ items: ItemSummary[] }>(`/v1/search?q=${encodeURIComponent(q)}`),
    enabled: open,
  })
  const items = (data?.items ?? []).filter((i) => i.kind !== 'dashboard')
  const { data: folders = [] } = useFolders()
  const { data: me } = useMe()
  const byId = new Map(folders.map((f) => [f.id, f]))
  // Where it is filed: the folder, under its parents.
  const where = (id: string | null) => {
    const f = id ? byId.get(id) : undefined
    if (!f) return null
    return [...f.path.map((p) => byId.get(p.id) ?? { ...p, personal: null }), f]
      .map((x) => folderLabel(x, me?.id))
      .join(' › ')
  }
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{title ?? $t('Ajouter une question')}</DialogTitle>
        </DialogHeader>
        <div className="relative">
          <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            autoFocus
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder={$t('Rechercher une question, un modèle, une métrique…')}
            className="pl-9"
          />
        </div>
        <div className="max-h-[380px] space-y-1 overflow-y-auto">
          {onNew ? (
            <button
              type="button"
              onClick={onNew}
              className="flex w-full items-center gap-3 rounded-lg border border-dashed px-2 py-2 text-left hover:bg-accent"
            >
              <span className="flex size-8 shrink-0 items-center justify-center rounded-md bg-primary/10 text-primary">
                <Plus className="size-4" />
              </span>
              <div className="min-w-0 flex-1">
                <div className="truncate text-sm font-medium">{$t('Nouvelle question')}</div>
                <div className="truncate text-xs text-muted-foreground">
                  {$t('Créée dans ce tableau de bord, sans passer par un dossier')}
                </div>
              </div>
            </button>
          ) : null}
          {items.map((i) => (
            <button
              key={i.id}
              type="button"
              onClick={() => onPick(i)}
              className="flex w-full items-center gap-3 rounded-lg px-2 py-2 text-left hover:bg-accent"
            >
              <ItemTile kind={i.kind} className="size-8" />
              <div className="min-w-0 flex-1">
                <div className="truncate text-sm font-medium">{i.name}</div>
                {i.description ? (
                  <div className="truncate text-xs text-muted-foreground">{i.description}</div>
                ) : null}
              </div>
              {where(i.folder) ? (
                <span className="flex max-w-[45%] shrink-0 items-center gap-1 text-xs text-muted-foreground">
                  <FolderClosed className="size-3.5 shrink-0" />
                  <span className="truncate">{where(i.folder)}</span>
                </span>
              ) : null}
            </button>
          ))}
        </div>
      </DialogContent>
    </Dialog>
  )
}

/**
 * A filter's settings while the dashboard is edited: its name and behaviour, its default, and
 * the cards it restricts — tied one by one on each card, or all at once to a shared column.
 */
function FilterSettings({
  parameter,
  current,
  cards,
  results,
  cardColumn,
  onPatch,
  onMap,
  onRemove,
  onClose,
}: {
  parameter: DashboardParameter
  current: ParameterValue | null
  cards: readonly DashboardCard[]
  results: ReadonlyMap<string, RunResult>
  /** The catalog column a card ties the filter to, which lists its values by default. */
  cardColumn: string | undefined
  onPatch: (patch: Partial<DashboardParameter>) => void
  /** Ties (a column) or unties (`null`) the filter on each card given. */
  onMap: (byCard: Map<string, ColumnRef | null>) => void
  onRemove: () => void
  onClose: () => void
}) {
  const [open, setOpen] = useState(false)
  const questions = cards.filter((c) => c.kind === 'question')
  const tied = questions.filter((c) => (c.mappings ?? []).some((m) => m.parameter === parameter.id))
  const unloaded = questions.filter((c) => !results.has(c.id)).length
  const list = candidates(parameter, questions, results)
  const fold = (x: string) => x.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
  const suggested = list.find((c) => fold(c.label) === fold(parameter.label))?.key ?? list[0]?.key
  const kind = filterType(parameter.type)
  const Icon = FILTER_ICONS[parameter.type]
  const name = filterName(parameter)
  const share = questions.length ? tied.length / questions.length : 0
  const defaultLabel = valueLabelFor(parameter, parameter.default ?? null)
  return (
    <div className="border-b bg-muted/40 px-6 py-4 text-sm">
      <div className="mb-3 flex items-center gap-3">
        <span
          className={cn('flex size-8 shrink-0 items-center justify-center rounded-lg', kind.tone)}
        >
          <Icon className="size-4" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate font-semibold">{$t('Filtre « {name} »', { name })}</div>
          <div className="truncate text-xs text-muted-foreground">{$t(kind.description)}</div>
        </div>
        <Button size="sm" variant="ghost" className="text-destructive" onClick={onRemove}>
          <Trash2 /> {$t('Supprimer')}
        </Button>
        <Button size="sm" onClick={onClose}>
          {$t('Terminé')}
        </Button>
      </div>
      <div className="grid gap-3 md:grid-cols-3">
        <section className="space-y-2 rounded-xl border bg-background p-3">
          <StepTitle n={1} title={$t('Son nom')} />
          <Input
            value={parameter.label}
            onChange={(e) => onPatch({ label: e.target.value })}
            placeholder={$t('Ex. {example}', { example: $t(kind.example) })}
            aria-label={$t('Nom du filtre')}
            autoFocus={!parameter.label}
            className="h-8"
          />
          <p className="text-xs text-muted-foreground">
            {$t('Ce que lit la personne dans la barre des filtres.')}
          </p>
          {parameter.type === 'category' ? (
            <label htmlFor={`multiple-${parameter.id}`} className="flex items-center gap-2 text-xs">
              <Switch
                id={`multiple-${parameter.id}`}
                checked={parameter.multiple !== false}
                onCheckedChange={(v) => onPatch({ multiple: v })}
              />
              {$t('Plusieurs valeurs à la fois')}
            </label>
          ) : null}
          {parameter.type === 'category' || parameter.type === 'text' ? (
            <ValuesColumn
              value={parameter.values_column ?? ''}
              fromCards={!!cardColumn}
              onChange={(v) => onPatch({ values_column: v || undefined })}
            />
          ) : null}
        </section>

        <section className="space-y-2 rounded-xl border bg-background p-3">
          <StepTitle n={2} title={$t('Les cartes qu’il filtre')} />
          <div className="flex items-center gap-2">
            <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
              <div
                className="h-full rounded-full bg-primary transition-[width]"
                style={{ width: `${share * 100}%` }}
              />
            </div>
            <span className="shrink-0 text-xs tabular-nums">
              {$t('{count} sur {total}', { count: tied.length, total: questions.length })}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <Popover open={open} onOpenChange={setOpen}>
              <PopoverTrigger asChild>
                <Button size="sm" variant="outline" className="h-7" disabled={list.length === 0}>
                  <Link2 /> {$t('Relier toutes les cartes')}
                </Button>
              </PopoverTrigger>
              <PopoverContent align="start" className="w-80 p-1">
                <div className="px-2 pt-1.5 pb-2 text-xs text-muted-foreground">
                  {$t('À quelle colonne relier « {label} » sur chaque carte qui l’a ?', {
                    label: name,
                  })}
                </div>
                {list.map((c) => (
                  <button
                    key={c.key}
                    type="button"
                    onClick={() => {
                      onMap(new Map(c.cards))
                      setOpen(false)
                      toast.success(
                        $tp(
                          c.cards.size,
                          '« {label} » relié à {count} carte.',
                          '« {label} » relié à {count} cartes.',
                          { label: name },
                        ),
                      )
                    }}
                    className={cn(
                      'flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent',
                      c.key === suggested && 'bg-primary/5',
                    )}
                  >
                    <span className="flex-1 truncate">{c.label}</span>
                    {c.key === suggested ? (
                      <span className="text-[10px] font-semibold tracking-wide text-primary uppercase">
                        {$t('suggérée')}
                      </span>
                    ) : null}
                    <span className="text-xs text-muted-foreground tabular-nums">
                      {$tp(c.cards.size, '{count} carte', '{count} cartes')}
                    </span>
                  </button>
                ))}
              </PopoverContent>
            </Popover>
            {tied.length ? (
              <Button
                size="sm"
                variant="ghost"
                className="h-7"
                onClick={() => onMap(new Map(tied.map((c) => [c.id, null])))}
              >
                {$t('Délier toutes')}
              </Button>
            ) : null}
          </div>
          <p className="text-xs text-muted-foreground">
            {list.length === 0 && questions.length
              ? $t('Aucune colonne commune : choisissez-la sur chaque carte, ci-dessous.')
              : $t('Ou choisissez la colonne sur chaque carte, ci-dessous.')}
            {unloaded
              ? ` ${$tp(unloaded, '{count} carte d’un autre onglet : ouvrez-le pour la relier.', '{count} cartes d’autres onglets : ouvrez-les pour les relier.')}`
              : ''}
          </p>
        </section>

        <section className="space-y-2 rounded-xl border bg-background p-3">
          <StepTitle n={3} title={$t('Sa valeur à l’ouverture')} optional />
          <div className="flex h-8 items-center gap-2 rounded-md border bg-muted/40 px-2.5">
            <span
              className={cn(
                'flex-1 truncate',
                defaultLabel ? 'font-medium' : 'text-muted-foreground',
              )}
            >
              {defaultLabel || $t('Aucune : tout est affiché')}
            </span>
            {defaultLabel ? (
              <button
                type="button"
                className="text-muted-foreground hover:text-foreground"
                onClick={() => onPatch({ default: null })}
                aria-label={$t('Retirer la valeur par défaut')}
              >
                <X className="size-3.5" />
              </button>
            ) : null}
          </div>
          <Button
            size="sm"
            variant="outline"
            className="h-7"
            disabled={!parameterHasValue(current)}
            onClick={() => onPatch({ default: current })}
          >
            {$t('Prendre la valeur choisie')}
          </Button>
          <p className="text-xs text-muted-foreground">
            {$t('Choisissez une valeur dans le filtre, en haut, puis gardez-la ici.')}
          </p>
        </section>
      </div>
    </div>
  )
}

/** A numbered step of the filter's settings. */
function StepTitle({ n, title, optional }: { n: number; title: string; optional?: boolean }) {
  return (
    <div className="flex items-center gap-2 text-xs font-semibold">
      <span className="flex size-5 items-center justify-center rounded-full bg-primary/10 text-[11px] text-primary tabular-nums">
        {n}
      </span>
      {title}
      {optional ? (
        <span className="font-normal text-muted-foreground">{$t('facultatif')}</span>
      ) : null}
    </div>
  )
}

/**
 * Where a list filter reads its values: a column of the catalog, chosen once. A SQL card's
 * variable names no column, and the filter would otherwise ask for its values typed.
 */
function ValuesColumn({
  value,
  fromCards,
  onChange,
}: {
  value: string
  /** A card already gives a column: the default lists its values. */
  fromCards: boolean
  onChange: (columnId: string) => void
}) {
  const { data: tables = [] } = useTables(undefined, true)
  const options = useMemo(
    () => [
      {
        value: '',
        label: fromCards ? $t('Celles de la colonne des cartes') : $t('Aucune : valeurs saisies'),
        divider: true,
      },
      ...tables.flatMap((t) =>
        (t.columns ?? []).map((c) => ({
          value: c.id,
          label: `${t.label} › ${c.label} (${t.name}.${c.name})`,
          render: (
            <span className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-muted-foreground">{t.label}</span>
              <ArrowRight className="size-3 shrink-0 text-muted-foreground" />
              <span className="truncate font-medium">{c.label}</span>
            </span>
          ),
        })),
      ),
    ],
    [tables, fromCards],
  )
  return (
    <div className="space-y-1 pt-1">
      <div className="text-xs font-medium">{$t('Valeurs proposées')}</div>
      <Choice
        value={value}
        onValueChange={onChange}
        options={options}
        aria-label={$t('Valeurs proposées')}
        searchable
        searchPlaceholder={$t('Rechercher une colonne…')}
        className="w-full"
      />
      <p className="text-xs text-muted-foreground">
        {value || fromCards
          ? $t('La liste du filtre montre les valeurs de cette colonne.')
          : $t(
              'Aucune carte ne relie ce filtre à une colonne (une carte SQL le relie par variable) : choisissez celle où lire ses valeurs.',
            )}
      </p>
    </div>
  )
}

export interface DashboardViewProps {
  dashboard: Dashboard
  runner: Runner
  editable: boolean
  publicMode?: boolean
  startEditing?: boolean
  onSave?: (d: Pick<Dashboard, 'tabs' | 'cards' | 'parameters'>) => Promise<void>
  toolbar?: React.ReactNode
  /** The page's menu, last of the actions. */
  more?: React.ReactNode
  /** Where the page wants the actions — by its title; without it, they end the filters' bar. */
  actionsSlot?: HTMLElement | null
  autoRefresh?: number | null
  /** Offers the choice of the automatic refresh, as a stopwatch, when given. */
  onAutoRefreshChange?: (seconds: number | null) => void
  /** Opens the editor for a new question of this dashboard, whose card goes to `tab`. */
  onNewQuestion?: (tab: string | null) => void
  /** The tab shown, when the page keeps it (in its address); otherwise kept here. */
  tab?: string | null
  onTabChange?: (tab: string) => void
  /** Being edited, or not: the page around can show it. */
  onEditingChange?: (editing: boolean) => void
  /** How a summary card is written: the assistant, through the API — absent where it cannot be. */
  summarizer?: Summarizer
  /** Filters' values brought by a link from another dashboard, by filter name. */
  initialFilters?: Readonly<Record<string, ParameterValue>>
  /** Back from one of its questions (`?back=1`): the filters and the scroll one left are given back. */
  restoring?: boolean
  /** Filters by identifier, from a link that kept them (`?v=`). */
  startValues?: Readonly<Record<string, ParameterValue | null>>
  /** Told when the grid is scrolled down, and back to its top: the page's head folds. */
  onScrolled?: (scrolled: boolean) => void
  /** Offers the saved views — Qlik's bookmarks — of the dashboard. */
  savedViews?: boolean
  /** Comments on the cards, annotations on the charts — not on a public page. */
  collaborative?: boolean
  /** Moves a card to a tab or another dashboard, on the server. */
  onMoveCard?: (cardId: string, dashboard: string, tab: string | null) => Promise<void>
  /** Told the filters' values as they change — what a print of the dashboard shows. */
  onValuesChange?: (values: Readonly<Record<string, ParameterValue | null>>) => void
  /** A point's rows open as a new question: for whoever is signed in, not on a shared page. */
  records?: boolean
  /** The page's own blocks (the home page's lists): how each is drawn, and those one may add. */
  blocks?: DashboardBlocks
  /** The edit button's word — « Personnaliser » on the home page, where it is a quiet button. */
  editLabel?: string
  /** False: the grid lets the page's own background show through. */
  surface?: boolean
  /** The widest the grid goes, centred (px) — unless the dashboard is an A4 page. */
  maxWidth?: number
}

/** Blocks a page draws itself among the cards, offered in the editor's toolbar. */
export interface DashboardBlocks {
  readonly render: (card: DashboardCard) => React.ReactNode
  readonly menu: ReadonlyArray<{
    readonly kind: HomeBlockKind
    readonly label: string
    readonly hint: string
    readonly icon: React.ComponentType<{ className?: string }>
  }>
}

export function DashboardView({
  dashboard,
  runner,
  editable,
  publicMode = false,
  startEditing = false,
  onSave,
  toolbar,
  more,
  actionsSlot,
  autoRefresh,
  onAutoRefreshChange,
  onNewQuestion,
  tab: tabProp,
  onTabChange,
  onMoveCard,
  onValuesChange,
  onEditingChange,
  summarizer,
  initialFilters,
  restoring = false,
  startValues,
  onScrolled,
  savedViews = false,
  collaborative = false,
  records: readsRecords = false,
  blocks,
  editLabel,
  surface = true,
  maxWidth,
}: DashboardViewProps) {
  const [editing, setEditing] = useState(startEditing && editable)
  useEffect(() => onEditingChange?.(editing), [editing, onEditingChange])
  const [draft, setDraftRaw] = useState({
    tabs: dashboard.tabs,
    cards: dashboard.cards,
    parameters: dashboard.parameters,
  })
  // Undo and redo while editing: each change keeps the draft before it; a burst of changes — a
  // word typed, a card dragged — is one step.
  type Draft = typeof draft
  const past = useRef<Draft[]>([])
  const future = useRef<Draft[]>([])
  const lastStep = useRef(0)
  const [, setSteps] = useState(0)
  const setDraft = useCallback((next: Draft | ((d: Draft) => Draft)) => {
    setDraftRaw((prev) => {
      const value = typeof next === 'function' ? next(prev) : next
      if (value === prev || JSON.stringify(value) === JSON.stringify(prev)) return prev
      const now = Date.now()
      if (now - lastStep.current > 600 || past.current.length === 0) {
        past.current = [...past.current.slice(-99), prev]
        setSteps((n) => n + 1)
      }
      lastStep.current = now
      future.current = []
      return value
    })
  }, [])
  const resetHistory = () => {
    past.current = []
    future.current = []
    setSteps((n) => n + 1)
  }
  const undo = useCallback(() => {
    const prev = past.current.at(-1)
    if (!prev) return
    past.current = past.current.slice(0, -1)
    setDraftRaw((cur) => {
      future.current = [cur, ...future.current]
      return prev
    })
    lastStep.current = 0
    setSteps((n) => n + 1)
  }, [])
  const redo = useCallback(() => {
    const next = future.current[0]
    if (!next) return
    future.current = future.current.slice(1)
    setDraftRaw((cur) => {
      past.current = [...past.current, cur]
      return next
    })
    lastStep.current = 0
    setSteps((n) => n + 1)
  }, [])
  const initialValues = useMemo(
    () => Object.fromEntries(dashboard.parameters.map((p) => [p.id, p.default ?? null])) as Values,
    [dashboard.parameters],
  )
  // Back from one of its questions: the filters, the tab and the scroll one left.
  const [restored] = useState(() => (restoring ? takeReturnPoint(dashboard.id) : null))
  // Arrived by a link from another dashboard: its filters, by name, go to the filters of the same name.
  const [values, setValues] = useState<Values>(() => {
    if (restored) return { ...initialValues, ...(restored.values as Values) }
    if (startValues)
      return {
        ...initialValues,
        ...(Object.fromEntries(
          Object.entries(startValues).filter(([k]) => k in initialValues),
        ) as Values),
      }
    if (!initialFilters) return initialValues
    const fold = (x: string) => x.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().trim()
    const carried = new Map(Object.entries(initialFilters).map(([k, v]) => [fold(k), v]))
    const out: Values = { ...initialValues }
    for (const p of dashboard.parameters) {
      const v = carried.get(fold(filterName(p))) ?? carried.get(fold(p.id))
      if (v !== undefined) out[p.id] = v
    }
    return out
  })
  useEffect(() => onValuesChange?.(values), [values, onValuesChange])
  const selPast = useRef<Values[]>([])
  const selFuture = useRef<Values[]>([])
  const selLast = useRef(values)
  const selMoving = useRef(false)
  const [, setSelSteps] = useState(0)
  useEffect(() => {
    if (selLast.current === values) return
    if (selMoving.current) selMoving.current = false
    else {
      selPast.current = [...selPast.current.slice(-49), selLast.current]
      selFuture.current = []
    }
    selLast.current = values
    setSelSteps((n) => n + 1)
  }, [values])
  const selectionStep = (back: boolean) => {
    const from = back ? selPast.current : selFuture.current
    const to = back ? selFuture.current : selPast.current
    const next = from.pop()
    if (!next) return
    to.push(values)
    selMoving.current = true
    setValues(next)
    setOrigins({})
  }
  const [tabState, setTabState] = useState<string | null>(dashboard.tabs[0]?.id ?? null)
  const tab = tabProp !== undefined ? tabProp : tabState
  const setTab = (id: string) => {
    if (id === tab) return
    if (onTabChange) onTabChange(id)
    else setTabState(id)
  }
  const router = useRouter()
  const qc = useQueryClient()
  const talking = collaborative && !publicMode
  const commentsKey = ['card-comments', dashboard.id]
  const annotationsKey = ['annotations', 'dashboard', dashboard.id]
  const { data: comments = [] } = useQuery({
    queryKey: commentsKey,
    queryFn: () => api.get<CardComment[]>(`/v1/dashboards/${dashboard.id}/comments`),
    enabled: talking,
  })
  const { data: annotations = [] } = useQuery({
    queryKey: annotationsKey,
    queryFn: () => api.get<Annotation[]>(`/v1/dashboards/${dashboard.id}/annotations`),
    enabled: talking,
  })
  const [annotating, setAnnotating] = useState<{ card: DashboardCard; at: string } | null>(null)
  const [tabSettings, setTabSettings] = useState<string | null>(null)
  const [draggedTab, setDraggedTab] = useState<string | null>(null)
  const [dropTab, setDropTab] = useState<{ id: string; after: boolean } | null>(null)
  /** A tab of the page, or a pane of a group: the same settings, the same conditions. */
  const tabById = (id: string): DashboardTab | undefined =>
    draft.tabs.find((x) => x.id === id) ?? owners.get(id)?.group?.panes.find((p) => p.id === id)
  const patchTab = (d: Draft, id: string, patch: (t: DashboardTab) => DashboardTab): Draft =>
    d.tabs.some((t) => t.id === id)
      ? { ...d, tabs: d.tabs.map((t) => (t.id === id ? patch(t) : t)) }
      : {
          ...d,
          cards: d.cards.map((c) =>
            c.group?.panes.some((p) => p.id === id)
              ? {
                  ...c,
                  group: {
                    ...c.group,
                    panes: c.group.panes.map((p) => (p.id === id ? patch(p) : p)),
                  },
                }
              : c,
          ),
        }
  /**
   * A tab copied just after itself, its cards with it: what they cite of one another (a summary's
   * cards, a text's variables) points at the copies. A pane of a group, the same, in its group.
   */
  const duplicateTab = (id: string) => {
    const copyId = newId('t')
    const page = draft.tabs.some((x) => x.id === id)
    setDraft((d) => {
      const source = page
        ? d.tabs.find((x) => x.id === id)
        : paneOwners(d.cards)
            .get(id)
            ?.group?.panes.find((p) => p.id === id)
      if (!source) return d
      // Each copy keeps its question's query to itself (when known), so as not to share it.
      const cards = copiedCards(
        d.cards,
        d.cards.filter((c) => c.tab === id),
        copyId,
        (c) => ownCopy(c) ?? c,
      )
      const copy = { ...source, id: copyId, label: $t('{name} (copie)', { name: source.label }) }
      const after = <T extends { id: string }>(list: readonly T[], item: T) => {
        const at = list.findIndex((x) => x.id === id) + 1
        return [...list.slice(0, at), item, ...list.slice(at)]
      }
      if (page) return { ...d, tabs: after(d.tabs, copy), cards: [...d.cards, ...cards] }
      return {
        ...d,
        cards: [
          ...d.cards.map((c) =>
            c.group?.panes.some((p) => p.id === id)
              ? { ...c, group: { ...c.group, panes: after(c.group.panes, copy) } }
              : c,
          ),
          ...cards,
        ],
      }
    })
    if (page) setTab(copyId)
  }
  /** A tab, or a pane, and all it holds, at any depth. */
  const removeTab = (id: string) =>
    setDraft((d) => {
      const gone = withNested(
        d.cards,
        d.cards.filter((c) => c.tab === id).map((c) => c.id),
      )
      return {
        ...d,
        tabs: d.tabs.filter((x) => x.id !== id),
        cards: tidyRows(
          d.cards
            .filter((c) => !gone.has(c.id))
            .map((c) =>
              c.group?.panes.some((p) => p.id === id)
                ? { ...c, group: { ...c.group, panes: c.group.panes.filter((p) => p.id !== id) } }
                : c,
            ),
        ),
      }
    })
  /** A card and all it holds. */
  const removeCard = (id: string) =>
    setDraft((d) => {
      const gone = withNested(d.cards, [id])
      return { ...d, cards: tidyRows(d.cards.filter((c) => !gone.has(c.id))) }
    })
  const addPane = (groupId: string) =>
    setDraft((d) => ({
      ...d,
      cards: d.cards.map((c) =>
        c.id === groupId && c.group
          ? {
              ...c,
              group: {
                ...c.group,
                panes: [
                  ...c.group.panes,
                  {
                    id: newId('t'),
                    label: $t('Onglet {n}', { n: c.group.panes.length + 1 }),
                  },
                ],
              },
            }
          : c,
      ),
    }))
  /** A tab's menu acts on the draft: outside edit mode, it starts it — saving stays a choice. */
  const tabAction = (act: () => void) => {
    if (!editing) setEditing(true)
    act()
  }
  /** Leaving for a card's question: where one is, to come back to it exactly. */
  const leaveFor = (question: string) =>
    leaveDashboard({
      dashboard: dashboard.id,
      name: dashboard.name,
      tab: currentTab,
      values,
      scroll: containerRef.current?.scrollTop ?? 0,
      question,
    })
  useEffect(() => {
    if (!restored?.scroll) return
    // Once the cards have their height.
    const t = setTimeout(() => containerRef.current?.scrollTo({ top: restored.scroll }), 700)
    return () => clearTimeout(t)
  }, [restored])
  /** Puts a tab before — or after — another. */
  const moveTab = (id: string, target: string, after: boolean) =>
    setDraft((d) => {
      const moving = d.tabs.find((x) => x.id === id)
      if (!moving || id === target) return d
      const rest = d.tabs.filter((x) => x.id !== id)
      const at = rest.findIndex((x) => x.id === target) + (after ? 1 : 0)
      return { ...d, tabs: [...rest.slice(0, at), moving, ...rest.slice(at)] }
    })
  const talkOf = (card: DashboardCard) =>
    talking && card.kind === 'question'
      ? {
          comments: comments.filter((c) => c.card === card.id),
          annotations: annotations.filter((a) =>
            card.question
              ? a.question === card.question
              : a.dashboard === dashboard.id && a.card === card.id,
          ),
          onAdd: async (body: string) => {
            await api.post(`/v1/dashboards/${dashboard.id}/comments`, { card: card.id, body })
            await qc.invalidateQueries({ queryKey: commentsKey })
          },
          onDelete: async (id: string) => {
            await api.delete(`/v1/dashboards/${dashboard.id}/comments/${id}`)
            await qc.invalidateQueries({ queryKey: commentsKey })
          },
          onDeleteAnnotation: async (id: string) => {
            await api.delete(`/v1/annotations/${id}`)
            await qc.invalidateQueries({ queryKey: annotationsKey })
          },
        }
      : undefined
  const [moving, setMoving] = useState<DashboardCard | null>(null)
  // A saved view: its filters over the defaults, its tab.
  const tabRef = useRef(setTab)
  tabRef.current = setTab
  const applyView = useCallback(
    (v: Values, t: string | null) => {
      setValues({ ...initialValues, ...v })
      setOrigins({})
      setPassing([])
      if (t) tabRef.current(t)
    },
    [initialValues],
  )
  const [tick, setTick] = useState(0)
  const [fresh, setFresh] = useState(false)
  const [selectedParam, setSelectedParam] = useState<string | null>(null)
  const [addingFilter, setAddingFilter] = useState(false)
  // Which card each click-made selection came from, by filter.
  const [origins, setOrigins] = useState<Record<string, string>>({})
  // Filters set by a click on a chart no filter of the dashboard is tied to: on screen only.
  const [passing, setPassing] = useState<readonly PassingFilter[]>([])
  const [picker, setPicker] = useState(false)
  const [fullscreenCard, setFullscreenCard] = useState<
    (DashboardCard & { shownTitle: string }) | null
  >(null)
  const [saving, setSaving] = useState(false)
  const results = useRef(new Map<string, RunResult>())
  const columnIds = useRef(new Map<string, Readonly<Record<string, string>>>())
  const vizs = useRef(new Map<string, Viz>())
  const [, force] = useState(0)
  const { width, containerRef, mounted } = useContainerWidth()
  // An A4 page (landscape), centred: the grid, its filters and its tabs at its width. The width
  // measured is the grid's room already: inside the page's edges.
  const page = dashboard.width === 'a4' ? A4_WIDTH : (maxWidth ?? null)
  const gridWidth = page ? Math.min(width, page) : width
  // On a tablet or a phone, the cards widen and go to the line, as the screen allows; the
  // layout one edits — and saves — stays the wide screen's.
  const fit = editing || !mounted ? null : fitOf(gridWidth)
  // Cards reached on screen, in waves: each wave rises left to right, a few dozen ms apart.
  // In edit mode, asked for less motion, or once seen, a card simply is there.
  const [revealed, setRevealed] = useState<ReadonlyMap<string, number>>(() => new Map())
  const still = useMemo(
    () =>
      typeof window !== 'undefined' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches,
    [],
  )
  useEffect(() => {
    const grid = containerRef.current
    if (!grid || still) return
    const io = new IntersectionObserver(
      (entries) => {
        const reached = entries
          .filter((e) => e.isIntersecting)
          .map((e) => e.target as HTMLElement)
          .sort(
            (a, b) =>
              a.getBoundingClientRect().top - b.getBoundingClientRect().top ||
              a.getBoundingClientRect().left - b.getBoundingClientRect().left,
          )
        if (!reached.length) return
        for (const el of reached) {
          io.unobserve(el)
          if (el.dataset.cardId) seen.add(el.dataset.cardId)
        }
        setRevealed((cur) => {
          const fresh = reached
            .map((el) => el.dataset.cardId)
            .filter((id): id is string => !!id && !cur.has(id))
          // Nothing new: the same map, so nothing renders again.
          if (!fresh.length) return cur
          const next = new Map(cur)
          fresh.forEach((id, i) => next.set(id, Math.min(i * 70, 560)))
          return next
        })
      },
      { root: grid, rootMargin: '0px 0px -8% 0px', threshold: 0.05 },
    )
    // Cards already reached are not watched again: a chart redrawing in one would otherwise
    // set the whole dashboard rendering anew, its charts redrawn, and so on.
    const seen = new Set<string>()
    let queued = 0
    const watch = () => {
      queued = 0
      grid.querySelectorAll<HTMLElement>('[data-card-id]').forEach((el) => {
        if (!seen.has(el.dataset.cardId ?? '')) io.observe(el)
      })
    }
    watch()
    // Cards placed later (a tab opened, the grid measured) are watched too — once a frame at most.
    const mo = new MutationObserver(() => {
      if (!queued) queued = requestAnimationFrame(watch)
    })
    mo.observe(grid, { childList: true, subtree: true })
    return () => {
      io.disconnect()
      mo.disconnect()
      cancelAnimationFrame(queued)
    }
  }, [containerRef, still])
  // Cards near the screen — within a screen of it, above or below —: only they run their query.
  // One far down waits until one scrolls to it; once reached, it stays. Without a grid to watch,
  // or no observer in the browser, every card runs.
  const [near, setNear] = useState<ReadonlySet<string> | null>(() => new Set())
  useEffect(() => {
    const grid = containerRef.current
    if (!grid || typeof IntersectionObserver === 'undefined') {
      setNear(null)
      return
    }
    const reached = new Set<string>()
    const io = new IntersectionObserver(
      (entries) => {
        const ids = entries
          .filter((e) => e.isIntersecting)
          .flatMap((e) => (e.target as HTMLElement).dataset.cardId ?? [])
        const fresh = ids.filter((id) => !reached.has(id))
        if (!fresh.length) return
        for (const e of entries) if (e.isIntersecting) io.unobserve(e.target)
        for (const id of fresh) reached.add(id)
        setNear((cur) => (cur ? new Set([...cur, ...fresh]) : cur))
      },
      { root: grid, rootMargin: '100% 0px 100% 0px' },
    )
    let queued = 0
    const watch = () => {
      queued = 0
      grid.querySelectorAll<HTMLElement>('[data-card-id]').forEach((el) => {
        if (!reached.has(el.dataset.cardId ?? '')) io.observe(el)
      })
    }
    watch()
    const mo = new MutationObserver(() => {
      if (!queued) queued = requestAnimationFrame(watch)
    })
    mo.observe(grid, { childList: true, subtree: true })
    return () => {
      io.disconnect()
      mo.disconnect()
      cancelAnimationFrame(queued)
    }
  }, [containerRef])
  // A save remounts the dashboard: where one was in the grid is kept for the next one.
  useEffect(() => {
    const grid = containerRef.current
    if (!grid) return
    const kept = KEPT_SCROLL.get(dashboard.id)
    if (kept && Date.now() - kept.at < 5000) {
      KEPT_SCROLL.delete(dashboard.id)
      // The cards take their height as they are placed: try until the grid is tall enough (2 s).
      const until = Date.now() + 2000
      let t = 0
      const tryScroll = () => {
        if (grid.scrollHeight - grid.clientHeight >= kept.top || Date.now() > until)
          grid.scrollTo({ top: kept.top })
        else t = window.setTimeout(tryScroll, 80)
      }
      t = window.setTimeout(tryScroll, 60)
      const note = () => KEPT_SCROLL.set(dashboard.id, { top: grid.scrollTop, at: Date.now() })
      grid.addEventListener('scroll', note, { passive: true })
      return () => {
        clearTimeout(t)
        grid.removeEventListener('scroll', note)
      }
    }
    // Noted as one scrolls: once the grid is taken off the page, it no longer knows.
    const note = () => KEPT_SCROLL.set(dashboard.id, { top: grid.scrollTop, at: Date.now() })
    grid.addEventListener('scroll', note, { passive: true })
    return () => grid.removeEventListener('scroll', note)
  }, [containerRef, dashboard.id])

  // The grid scrolled down: the page's head folds, to leave the cards the room.
  useEffect(() => {
    const grid = containerRef.current
    if (!grid || !onScrolled) return
    let last = false
    const on = () => {
      const now = grid.scrollTop > 24
      if (now !== last) {
        last = now
        onScrolled(now)
      }
    }
    grid.addEventListener('scroll', on, { passive: true })
    return () => grid.removeEventListener('scroll', on)
  }, [onScrolled, containerRef])

  useEffect(() => {
    if (!editing) {
      setDraftRaw({
        tabs: dashboard.tabs,
        cards: dashboard.cards,
        parameters: dashboard.parameters,
      })
      past.current = []
      future.current = []
    }
  }, [dashboard, editing])

  // Automatic refresh: every card re-runs, bypassing the cache. `cycle` is when the wait began.
  const [cycle, setCycle] = useState(() => Date.now())
  useEffect(() => {
    if (!autoRefresh || editing) return
    setCycle(Date.now())
    const t = setInterval(() => {
      setFresh(true)
      setTick((x) => x + 1)
      setCycle(Date.now())
    }, autoRefresh * 1000)
    return () => clearInterval(t)
  }, [autoRefresh, editing])

  // Whether each conditional card and tab shows, as their probes say; unknown is hidden.
  const [shown, setShown] = useState<Record<string, boolean | undefined>>({})
  const onAnswer = useCallback(
    (id: string, v: boolean | undefined) => setShown((m) => (m[id] === v ? m : { ...m, [id]: v })),
    [],
  )
  const [conditionOf, setConditionOf] = useState<{ kind: 'card' | 'tab'; id: string } | null>(null)
  type Shown = {
    id: string
    condition?: { rules: readonly unknown[] }
    group?: { style: string; panes: readonly Shown[] }
  }
  // A group of tabs whose every tab is hidden goes with them.
  const visible = (x: Shown): boolean =>
    editing ||
    ((!x.condition?.rules.length || shown[x.id] === true) &&
      (x.group?.style !== 'tabs' || x.group.panes.some(visible)))
  const tabs = draft.tabs.filter(visible)
  const currentTab = tabs.length
    ? tabs.some((t) => t.id === tab)
      ? tab
      : (tabs[0]?.id ?? null)
    : null
  const owners = useMemo(() => paneOwners(draft.cards), [draft.cards])
  // The page's grid holds the cards of no group: those of a pane are drawn in it.
  const cards = draft.cards
    .filter((c) => !(c.tab !== null && owners.has(c.tab)))
    .filter((c) => (draft.tabs.length ? c.tab === currentTab : true))
    .filter(visible)
  const layoutOf = (list: readonly DashboardCard[]): Layout =>
    list.map((c) => ({
      i: c.id,
      x: c.x,
      y: c.y,
      w: c.w,
      h: c.h,
      minW: 2,
      minH: c.kind === 'heading' ? 1 : 2,
    }))
  const layout = fit ? fittedLayout(draft.cards, cards, fit) : layoutOf(cards)
  const selectedParameter = draft.parameters.find((p) => p.id === selectedParam) ?? null

  const onResult = useCallback((id: string, r: RunResult, viz: Viz) => {
    const had = results.current.has(id)
    results.current.set(id, r)
    vizs.current.set(id, viz)
    if (!had) force((x) => x + 1)
  }, [])

  const onColumns = useCallback((id: string, cols: Readonly<Record<string, string>>) => {
    const before = JSON.stringify(columnIds.current.get(id) ?? {})
    columnIds.current.set(id, cols)
    if (before !== JSON.stringify(cols)) force((x) => x + 1)
  }, [])

  // The copilot sees the filters — their values, and where a list's values come from — and may
  // set them: « seulement la Bretagne le trimestre dernier ». Not on a shared page, nor at home.
  const copilotFilters = JSON.stringify(
    draft.parameters.map((p) => ({
      id: p.id,
      label: filterName(p),
      type: p.type,
      ...(p.multiple === false ? { multiple: false } : {}),
      ...(p.operator ? { operator: p.operator } : {}),
      ...(p.units?.length ? { units: p.units } : {}),
      value: values[p.id] ?? null,
      column: p.type === 'category' || p.type === 'text' ? (columnFor(p.id) ?? null) : null,
    })),
  )
  const copilotHere = !publicMode && dashboard.id !== HOME_DASHBOARD
  useEffect(() => {
    if (copilotHere)
      useUi.getState().setCopilotContext({
        kind: 'dashboard',
        id: dashboard.id,
        filters: JSON.parse(copilotFilters),
      })
  }, [copilotHere, dashboard.id, copilotFilters])
  useEffect(() => {
    if (!copilotHere) return
    useUi.getState().setDashboardFilters({
      id: dashboard.id,
      apply: (next) => {
        setValues((cur) => ({ ...cur, ...(next as Values) }))
        setOrigins((o) => Object.fromEntries(Object.entries(o).filter(([k]) => !(k in next))))
      },
    })
    return () => useUi.getState().setDashboardFilters(null)
  }, [copilotHere, dashboard.id])
  function columnFor(paramId: string) {
    const chosen = draft.parameters.find((p) => p.id === paramId)?.values_column
    return chosen || columnFromCards(paramId)
  }
  /** The column a card ties the filter to: a SQL card's variable, the one its statement compares. */
  function columnFromCards(paramId: string) {
    for (const c of draft.cards) {
      const known = columnIds.current.get(c.id)?.[paramId]
      if (known && (c.mappings ?? []).some((m) => m.parameter === paramId)) return known
      const m = (c.mappings ?? []).find((x) => x.parameter === paramId && 'column' in x.target)
      if (!m || !('column' in m.target)) continue
      const target = m.target.column
      const col = results.current
        .get(c.id)
        ?.columns.find(
          (rc) =>
            rc.source &&
            rc.source.field === target.field &&
            (rc.source.join ?? '') === (target.join ?? ''),
        )
      if (col?.source?.column) return col.source.column
    }
    return undefined
  }

  const setCard = (id: string, patch: Partial<DashboardCard>) =>
    setDraft((d) => ({ ...d, cards: d.cards.map((c) => (c.id === id ? { ...c, ...patch } : c)) }))
  // A card just added is brought into view and glows a moment: placed below the others,
  // it would otherwise land out of sight.
  const [landing, setLanding] = useState<string | null>(null)
  /**
   * A copy of a card that shows a saved question keeps that question's query and look to itself:
   * sharing the question, a change to one would change the other. Edited, it becomes a question
   * of its own. `null` while the question is not known yet.
   */
  const ownCopy = (card: DashboardCard, question?: Question): DashboardCard | null => {
    if (card.kind !== 'question' || !card.question) return card
    const q = question ?? qc.getQueryData<Question>(keys.question(card.question))
    if (!q) return null
    const { question: _shared, ...rest } = card
    return {
      ...rest,
      title: card.title || q.name,
      query: q.query,
      visualization: card.visualization ?? q.visualization,
    }
  }
  const duplicateCard = async (card: DashboardCard) => {
    try {
      if (card.kind === 'group') {
        const copies = copiedCards(draft.cards, [card], card.tab, (c) => ownCopy(c) ?? c)
        const [top, ...inside] = copies
        if (top) addCards([top], card.tab, inside)
        return
      }
      const copy =
        ownCopy(card) ?? ownCopy(card, await api.get<Question>(`/v1/questions/${card.question}`))
      if (copy) addCards([{ ...copy, id: newId('c') }], card.tab)
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }
  // Where cards added go: a pane chosen (« Ajouter ici »), or the open tab.
  const [addInto, setAddInto] = useState<string | null>(null)
  useEffect(() => {
    if (!editing || (addInto && !owners.has(addInto))) setAddInto(null)
  }, [editing, addInto, owners])
  /** Cards added under the others of `to`; `along`, what they hold, as they are. */
  const addCards = (
    items: Omit<DashboardCard, 'x' | 'y' | 'tab'>[],
    to: string | null = addInto ?? currentTab,
    along: readonly DashboardCard[] = [],
  ) => {
    setDraft((d) => {
      const placed = placedAfter(
        d.cards,
        to,
        items.map((i) => ({ ...i, tab: to })),
      ) as DashboardCard[]
      let next = [...d.cards, ...placed, ...along]
      // In a stack: after its numbers.
      if (to && paneOwners(next).get(to)?.group?.style === 'row') {
        next = rowLaid(
          next.map((c) => (placed.some((p) => p.id === c.id) ? { ...c, x: DASHBOARD_COLUMNS } : c)),
          to,
        )
      }
      return { ...d, cards: fitted(next, to) }
    })
    if (items[0]) setLanding(items[0].id)
  }
  useEffect(() => {
    if (!landing) return
    // The grid slides the card to its place (0.2 s) and grows after it: look once it has.
    const look = setTimeout(() => {
      const el = document.querySelector<HTMLElement>(`[data-card-id="${CSS.escape(landing)}"]`)
      if (!el) return
      const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches
      el.scrollIntoView({ behavior: still ? 'auto' : 'smooth', block: 'center' })
    }, 250)
    const done = setTimeout(() => setLanding(null), 1900)
    return () => {
      clearTimeout(look)
      clearTimeout(done)
    }
  }, [landing])

  useEffect(() => {
    if (!editing) return
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return
      const t = e.target as HTMLElement | null
      if (t && (t.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(t.tagName))) return
      const key = e.key.toLowerCase()
      if (key === 'z' && !e.shiftKey) {
        e.preventDefault()
        undo()
      } else if ((key === 'z' && e.shiftKey) || key === 'y') {
        e.preventDefault()
        redo()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [editing, undo, redo])

  // While it is edited, what the copilot adds goes to the draft: saving the dashboard behind
  // the draft's back would reload it, and the changes not yet saved would be lost.
  const addRef = useRef(addCards)
  addRef.current = addCards
  useEffect(() => {
    if (!editing) return
    const sink = {
      id: dashboard.id,
      add: (cards: readonly Omit<DashboardCard, 'x' | 'y' | 'tab'>[]) => addRef.current([...cards]),
    }
    useUi.getState().setDashboardDraft(sink)
    return () => {
      if (useUi.getState().dashboardDraft === sink) useUi.getState().setDashboardDraft(null)
    }
  }, [editing, dashboard.id])

  // The filter of the dashboard a point's column is tied to, on that card.
  const parameterFor = (card: DashboardCard, p: PointClick) => {
    const src = p.column.source
    if (!src) return undefined
    const mapping = (card.mappings ?? []).find(
      (m) =>
        'column' in m.target &&
        m.target.column.field === src.field &&
        (m.target.column.join ?? '') === (src.join ?? ''),
    )
    return mapping
      ? draft.parameters.find((x) => x.id === mapping.parameter && x.type !== 'temporal_unit')
      : undefined
  }

  // A click on a point filters the dashboard by it, through the filter tied to that column.
  // A click set to open another dashboard: the value clicked goes to the filter of the same name
  // there — the one tied to the column here, or the column's own name —, with the others chosen.
  const drillTo = (card: DashboardCard, p: PointClick) => {
    const click = card.click
    if (!click?.dashboard) return
    const carried: Record<string, ParameterValue> =
      click.carry !== false ? carriedFilters(draft.parameters, values) : {}
    for (const point of [{ column: p.column, value: p.value }, ...(p.also ?? [])]) {
      const src = point.column.source
      const mapping = src
        ? (card.mappings ?? []).find(
            (m) =>
              'column' in m.target &&
              m.target.column.field === src.field &&
              (m.target.column.join ?? '') === (src.join ?? ''),
          )
        : undefined
      const param = mapping ? draft.parameters.find((x) => x.id === mapping.parameter) : undefined
      const name = param ? filterName(param) : point.column.label.replace(/ : .*$/, '')
      const value =
        point.column.unit && (point.column.type === 'date' || point.column.type === 'datetime')
          ? periodExpression(String(point.value), point.column.unit)
          : [String(point.value)]
      if (value !== null) carried[name] = value
    }
    const q = new URLSearchParams()
    if (click.tab) q.set('tab', click.tab)
    if (Object.keys(carried).length) q.set('filters', JSON.stringify(carried))
    router.push(`/dashboard/${click.dashboard}${q.size ? `?${q}` : ''}`)
  }

  const onPoint = (card: DashboardCard, p: PointClick) => {
    if (editing) return
    if (card.click?.action === 'dashboard' && card.click.dashboard && !publicMode)
      return drillTo(card, p)
    filterBy(card, p)
  }

  // The column of a card a passing filter restricts: the table it reads, or one it joins — or,
  // on a SQL card, its result column of the same name.
  const passingRef = (card: DashboardCard, f: PassingFilter): ColumnRef | null => {
    if (isSql(card))
      return results.current.get(card.id)?.columns.some((c) => !c.source && c.name === f.field)
        ? { field: f.field }
        : null
    if (!f.table) return null
    const q = builderOf(card)
    if (q?.source.kind === 'table' && q.source.id === f.table) return { field: f.field }
    const join = q?.joins?.find((j) => j.source.kind === 'table' && j.source.id === f.table)
    if (join) return { join: join.alias, field: f.field }
    const col = results.current
      .get(card.id)
      ?.columns.find((c) => c.source?.table === f.table && c.source?.field === f.field)
    return col?.source
      ? { field: col.source.field, ...(col.source.join ? { join: col.source.join } : {}) }
      : null
  }
  const passingOf = (card: DashboardCard): Constraint[] =>
    passing.flatMap((f) => {
      if (f.origin === card.id || card.kind !== 'question') return []
      const ref = passingRef(card, f)
      return ref ? [{ target: { column: ref }, type: f.type, value: f.value }] : []
    })

  // A click on a chart no filter is tied to: the dashboard filtered in passing, by its column.
  const passBy = (card: DashboardCard, p: PointClick) => {
    if (!passable(p, isSql(card))) return
    const s = p.column.source
    const field = s ? s.field : p.column.name
    const id = s ? `${s.table}.${s.field}` : `sql:${field}`
    const label = p.column.label.replace(/ : .*$/, '')
    const v = String(p.value)
    const text = valueText(p.value, p.column)
    setPassing((cur) => {
      const had = cur.find((f) => f.id === id)
      const rest = cur.filter((f) => f.id !== id)
      const base = { id, ...(s ? { table: s.table } : {}), field, label, origin: card.id }
      if (p.column.unit && (p.column.type === 'date' || p.column.type === 'datetime')) {
        const period = periodExpression(v, p.column.unit)
        if (period === null) return cur
        if (had?.value === period) return rest
        return [...rest, { ...base, type: 'date', value: period, raw: [v], shown: [text] }]
      }
      const prev = had?.type === 'category' ? had : null
      const chosen = prev?.raw ?? []
      const raw = p.additive
        ? chosen.includes(v)
          ? chosen.filter((x) => x !== v)
          : [...chosen, v]
        : chosen.length === 1 && chosen[0] === v
          ? []
          : [v]
      if (!raw.length) return rest
      const shown = raw.map((r) => (r === v ? text : (prev?.shown[chosen.indexOf(r)] ?? r)))
      return [...rest, { ...base, type: 'category', value: raw, raw, shown }]
    })
  }

  const filterBy = (card: DashboardCard, p: PointClick) => {
    const param = p.column.source ? parameterFor(card, p) : undefined
    if (!param) {
      if (!publicMode && passable(p, isSql(card))) return passBy(card, p)
      if (p.column.source)
        toast.message(
          $t('Aucun filtre du tableau n’est relié à « {col} ».', { col: p.column.label }),
        )
      return
    }
    const current = values[param.id]
    let value: ParameterValue | null = null
    if (param.type === 'date' && p.column.unit) {
      value = periodExpression(String(p.value), p.column.unit)
      // Shift + click on a second period: the span from the first to the last.
      if (
        value !== null &&
        p.additive &&
        typeof current === 'string' &&
        current.includes('~') &&
        value.includes('~')
      ) {
        const [a = '', b = ''] = current.split('~')
        const [c = '', d = ''] = value.split('~')
        value = `${a < c ? a : c}~${b > d ? b : d}`
      }
    } else if (param.type === 'category') {
      const v = String(p.value)
      const chosen = (Array.isArray(current) ? current : current ? [current] : []).map(String)
      // Shift (or Ctrl, ⌘) + click adds the category, or takes it away; a click alone keeps
      // only it — or, on the one already chosen, lets the filter go.
      if (p.additive && param.multiple !== false)
        value = chosen.includes(v) ? chosen.filter((x) => x !== v) : [...chosen, v]
      else value = chosen.length === 1 && chosen[0] === v ? [] : [v]
      if (value.length === 0) value = null
    } else if (param.type === 'number') value = [Number(p.value), Number(p.value)]
    else value = String(p.value)
    if (value === null && param.type !== 'category') return
    setValues((v) => ({ ...v, [param.id]: value }))
    setOrigins((o) => {
      const { [param.id]: _, ...rest } = o
      return param.type === 'category' && value !== null ? { ...rest, [param.id]: card.id } : rest
    })
    if (value === null)
      toast.message($t('Filtre « {label} » retiré.', { label: filterName(param) }))
    else
      toast.success(
        $t('Filtré : {label} = {value}', {
          label: filterName(param),
          value: valueLabelFor(param, value),
        }),
        {
          ...(param.type === 'category' && param.multiple !== false && !p.additive
            ? { description: $t('Maj + clic pour ajouter d’autres catégories.') }
            : {}),
        },
      )
  }

  // A right click on a point: its menu, then perhaps its rows.
  const [menu, setMenu] = useState<{
    card: DashboardCard
    point: PointClick
    values: Values
    title: string
  } | null>(null)
  // Exploring a card: the steps taken into it, its query at each. Gone in edit mode.
  const [drills, setDrills] = useState<Record<string, readonly DrillStep[]>>({})
  /** The query a card shows, when it is built (not SQL): its own, or its saved question's. */
  const builderOf = (card: DashboardCard): BuilderQuery | null => {
    const q =
      card.query ??
      (card.question ? qc.getQueryData<Question>(keys.question(card.question))?.query : undefined)
    return q?.kind === 'builder' ? q : null
  }
  /** Whether a card's query is SQL: its result's columns are known by their name only. */
  const isSql = (card: DashboardCard): boolean =>
    (
      card.query ??
      (card.question ? qc.getQueryData<Question>(keys.question(card.question))?.query : undefined)
    )?.kind === 'sql'
  /** The card as it shows while explored: its question turned into the step's query, its look kept. */
  const drilled = (card: DashboardCard): DashboardCard => {
    const steps = drills[card.id]
    const step = steps?.[steps.length - 1]
    if (editing || !step) return card
    const q = card.question ? qc.getQueryData<Question>(keys.question(card.question)) : undefined
    const { question: _q, ...rest } = card
    return {
      ...rest,
      title: card.title || q?.name || '',
      query: step.query,
      ...((card.visualization ?? q?.visualization)
        ? { visualization: card.visualization ?? q?.visualization }
        : {}),
    }
  }
  const [explaining, setExplaining] = useState<ExplainRequest | null>(null)
  /** What « Pourquoi ça bouge ? » compares on a card: the period chosen (or its last) and the one before. */
  const explainFor = (card: DashboardCard, chosen?: unknown): ExplainRequest | null => {
    const query = builderOf(card)
    const time = timeOf(query)
    const result = results.current.get(card.id)
    if (!query || !time || !result || !query.aggregations?.length) return null
    const periods = periodsIn(result, time, chosen)
    if (!periods) return null
    const q = card.question ? qc.getQueryData<Question>(keys.question(card.question)) : undefined
    return {
      title: card.title || q?.name || '',
      query,
      constraints: [
        ...cardConstraints(card.mappings, draft.parameters, values),
        ...passingOf(card),
      ],
      time,
      ...periods,
    }
  }
  const drillInto = (cardId: string, step: DrillStep | null) => {
    if (step) setDrills((d) => ({ ...d, [cardId]: [...(d[cardId] ?? []), step] }))
  }
  // The card's question as it was drawn: the filters it is tied to applied, as the kernel does.
  const readRecords = (card: DashboardCard, point: PointClick, values: Values, title: string) =>
    openRecords(point, title || undefined, async () => {
      const query =
        card.query ??
        (card.question ? (await api.get<Question>(`/v1/questions/${card.question}`)).query : null)
      if (!query) throw new Error($t('Carte sans question.'))
      return query.kind === 'builder'
        ? applyConstraints(query, [
            ...cardConstraints(card.mappings, draft.parameters, values),
            ...passingOf(card),
          ])
        : query
    })

  // The filters a card's clicks chose, and the categories they hold.
  // A filter pane: the filter it shows, read as the bar reads it — its values, the others' scope.
  const paneOf = (card: DashboardCard): FilterPane => {
    const p = draft.parameters.find((x) => x.id === card.parameter)
    return {
      parameter: p,
      value: p ? values[p.id] : undefined,
      columnId: p ? columnFor(p.id) : undefined,
      linked: draft.parameters
        .filter(
          (o) =>
            o.id !== p?.id &&
            o.type === 'category' &&
            Array.isArray(values[o.id]) &&
            (values[o.id] as unknown[]).length > 0 &&
            columnFor(o.id),
        )
        .map((o) => ({
          column: columnFor(o.id) as string,
          values: (values[o.id] as string[]).map(String),
        })),
      onChange: (v) => {
        if (!p) return
        setValues((x) => ({ ...x, [p.id]: v }))
        setOrigins(({ [p.id]: _, ...rest }) => rest)
      },
    }
  }
  // The values a card runs with: those a click on it chose are not its own filters.
  const selectionValues = (cardId: string): Values => {
    const own = Object.entries(origins)
      .filter(([, c]) => c === cardId)
      .map(([p]) => p)
    return own.length
      ? Object.fromEntries(Object.entries(values).filter(([k]) => !own.includes(k)))
      : values
  }
  const selectionOf = (cardId: string) => {
    const params = Object.entries(origins)
      .filter(([, c]) => c === cardId)
      .map(([p]) => p)
    const chosen = [
      ...params.flatMap((p) => {
        const v = values[p]
        return Array.isArray(v) ? v.map(String) : v ? [String(v)] : []
      }),
      ...passing.filter((f) => f.origin === cardId).flatMap((f) => f.raw),
    ]
    if (!chosen.length && !params.length) return {}
    return { selection: { params, values: chosen } }
  }

  // A filter left without a name keeps that of its kind.
  const named = (d: typeof draft): typeof draft => ({
    ...d,
    parameters: d.parameters.map((p) => (p.label.trim() ? p : { ...p, label: filterName(p) })),
  })

  /** A card of the copilot's becomes a question of the dashboard, in place, then opens in the editor. */
  const editQuestion = async (card: DashboardCard) => {
    try {
      const q = await api.post<{ id: string }>('/v1/questions', {
        name: card.title?.trim() || $t('Question sans titre'),
        query: card.query,
        visualization: card.visualization ?? { type: 'table' },
        dashboard: dashboard.id,
        card: card.id,
      })
      window.location.assign(withBase(`/question/${q.id}`))
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }

  const save = async () => {
    if (!onSave) return
    setSaving(true)
    try {
      await onSave(named(draft))
      setEditing(false)
      setSelectedParam(null)
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  // A new question leaves the page: the changes in progress are saved first.
  const newQuestion = async () => {
    if (!onNewQuestion) return
    const changed =
      JSON.stringify(draft) !==
      JSON.stringify({
        tabs: dashboard.tabs,
        cards: dashboard.cards,
        parameters: dashboard.parameters,
      })
    if (changed && onSave) {
      setSaving(true)
      try {
        await onSave(named(draft))
      } catch (err) {
        toast.error(err instanceof Error ? err.message : String(err))
        return
      } finally {
        setSaving(false)
      }
    }
    setPicker(false)
    onNewQuestion(currentTab)
  }

  const draftChanged = () =>
    JSON.stringify(draft) !==
    JSON.stringify({
      tabs: dashboard.tabs,
      cards: dashboard.cards,
      parameters: dashboard.parameters,
    })
  // A card changes tab within the edit in progress; outside it, at once on the server.
  const moveToTab = async (card: DashboardCard, to: string | null) => {
    if (editing) {
      setDraft((d) => ({ ...d, cards: movedInto(d.cards, card.id, to) }))
      return
    }
    try {
      await onMoveCard?.(card.id, dashboard.id, to)
      toast.success($t('Carte déplacée.'))
    } catch (err) {
      toast.error(err instanceof Error ? err.message : String(err))
    }
  }
  /** A card moved into a tab or a pane (`null`: the page without tabs), under what is there. */
  const movedInto = (all: readonly DashboardCard[], id: string, to: string | null) => {
    const card = all.find((c) => c.id === id)
    if (!card) return [...all]
    const others = all.filter((c) => c.id !== id)
    const [placed] = placedAfter(others, to, [{ ...card, tab: to }])
    let next = [...others, placed as DashboardCard]
    if (to && paneOwners(next).get(to)?.group?.style === 'row')
      next = rowLaid(
        next.map((c) => (c.id === id ? { ...c, x: DASHBOARD_COLUMNS } : c)),
        to,
      )
    return fitted(tidyRows(next), to)
  }
  /** A stack turned: side by side, or one above the other — its shape following. */
  const flipRow = (groupId: string) =>
    setDraft((d) => {
      const g = d.cards.find((c) => c.id === groupId)
      if (!g?.group) return d
      const pane = g.group.panes[0]?.id
      const n = Math.max(1, d.cards.filter((c) => pane && c.tab === pane).length)
      const vertical = !g.group.vertical
      const { vertical: _, ...rest } = g.group
      const turned: DashboardCard = {
        ...g,
        group: vertical ? { ...rest, vertical } : rest,
        ...(vertical
          ? { w: Math.max(4, Math.round(g.w / n)), h: Math.max(3, g.h - 1) * n }
          : {
              w: Math.min(DASHBOARD_COLUMNS, g.w * n),
              h: Math.max(3, Math.round(g.h / n) + 1),
            }),
      }
      const cards = d.cards.map((c) => (c.id === groupId ? turned : c))
      const list = cards.filter((c) => c.tab === g.tab)
      return { ...d, cards: packed(cards, list, groupId) }
    })
  /**
   * A number taken out of its stack: just beneath it, as large as its share of it — a column
   * giving back the height it held.
   */
  const outOfRow = (all: readonly DashboardCard[], groupId: string, id: string) => {
    const group = all.find((c) => c.id === groupId)
    const card = all.find((c) => c.id === id)
    if (!group || !card) return [...all]
    const n = all.filter((c) => c.tab === card.tab).length
    const vertical = !!group.group?.vertical
    const sized = vertical
      ? { w: group.w, h: Math.max(2, Math.floor(group.h / n)) }
      : { w: Math.max(3, Math.round((card.w * group.w) / DASHBOARD_COLUMNS)), h: group.h }
    const left = vertical ? Math.max(2, group.h - sized.h) : group.h
    const next = tidyRows(
      all.map((c) =>
        c.id === id
          ? { ...c, ...sized, tab: group.tab, x: group.x, y: group.y + left }
          : c.id === groupId
            ? { ...c, h: left }
            : c,
      ),
    )
    return packed(
      next,
      next.filter((c) => c.tab === group.tab),
      id,
    )
  }
  /** Two numbers stacked: a `row` group where the one aimed at stood, holding both. */
  const stacked = (all: readonly DashboardCard[], id: string, onto: string) => {
    const card = all.find((c) => c.id === id)
    const target = all.find((c) => c.id === onto)
    if (!card || !target) return [...all]
    const pane = newId('t')
    const group: DashboardCard = {
      id: newId('c'),
      kind: 'group',
      tab: target.tab,
      x: target.x,
      y: target.y,
      w: Math.min(DASHBOARD_COLUMNS, Math.max(target.w, card.w) * 2),
      h: Math.max(target.h, card.h),
      group: { style: 'row', panes: [{ id: pane, label: '' }] },
    }
    const next = all.map((c) =>
      c.id === target.id ? { ...c, tab: pane, x: 0 } : c.id === id ? { ...c, tab: pane, x: 1 } : c,
    )
    return tidyRows(rowLaid([...next, group], pane))
  }
  /** Where a card can go from its menu: the page's tabs, and the panes of groups. */
  const placesFor = (card: DashboardCard): DashboardTab[] => {
    const nested = card.tab !== null && owners.has(card.tab)
    if (!editing) return nested ? [] : tabs.filter((t) => t.id !== currentTab)
    const page = pageTabOf(draft.cards, card)
    const panes = draft.cards
      .filter(
        (g) =>
          g.kind === 'group' && g.group?.style === 'tabs' && pageTabOf(draft.cards, g) === page,
      )
      .flatMap((g) =>
        (g.group?.panes ?? []).map((p) => ({
          ...p,
          label: `${g.title || $t('Onglets')} › ${p.label}`,
        })),
      )
      .filter((p) => p.id !== card.tab && canNest(draft.cards, card.id, p.id))
    const out = tabs.filter((t) => t.id !== card.tab)
    // Out of its group, onto the page.
    if (nested && !tabs.length) out.unshift({ id: '', label: $t('Hors du groupe') })
    return [...out, ...panes]
  }

  // Dragging a card onto the middle of a number stacks them; into a pane, it goes in; onto the
  // edge of a card beside it, it goes before or after it in its row. While a card that may land
  // so is dragged, the others stay put: they would flee from under it.
  // Onto the top or bottom band of a card beside it, room is made above or below it: the others
  // move apart while the card is held there.
  type Aim = {
    readonly pane: string | null
    readonly onto?: string
    readonly beside?: string
    readonly after?: boolean
    readonly near?: string
    readonly under?: boolean
  }
  type Held = {
    readonly id: string
    readonly start: Layout
    room: { readonly near: string; readonly under: boolean } | null
    // Where the pointer lingers, and since when: room is made only once it has lingered there —
    // not as it goes by, on its way to the middle of a card.
    wait: { readonly near: string; readonly under: boolean; readonly since: number } | null
    nudge?: ReturnType<typeof setTimeout>
  }
  const LINGER = 280
  const held = useRef<Held | null>(null)
  const [dragging, setDragging] = useState<string | null>(null)
  const [aim, setAim] = useState<Aim | null>(null)
  const letGo = useRef(false)
  const isNumber = (c: DashboardCard | undefined) =>
    c?.kind === 'question' &&
    ['scalar', 'trend', 'progress'].includes(
      (c.visualization ?? vizs.current.get(c.id))?.type ?? '',
    )
  const landable = (c: DashboardCard | undefined) =>
    !!c && (owners.size > 0 || (isNumber(c) && draft.cards.filter(isNumber).length > 1))
  const pointOf = (e: Event) =>
    'changedTouches' in e
      ? ((e as TouchEvent).changedTouches[0] ?? null)
      : 'clientX' in e
        ? (e as MouseEvent)
        : null
  /**
   * The card beside which the pointer is, among the dragged one's neighbours: which side — or, on
   * its top or bottom band, room above or below it.
   */
  const besideAt = (
    el: Element,
    dragged: DashboardCard,
    p: { clientX: number; clientY: number },
  ): Aim | null => {
    let cardEl = el.closest<HTMLElement>('[data-card-id]')
    while (cardEl) {
      const c = draft.cards.find((x) => x.id === cardEl?.dataset.cardId)
      if (c && c.id !== dragged.id && c.tab === dragged.tab) {
        const r = cardEl.getBoundingClientRect()
        const band = Math.min(r.height * 0.3, 72)
        if (p.clientY < r.top + band) return { pane: dragged.tab, near: c.id, under: false }
        if (p.clientY > r.bottom - band) return { pane: dragged.tab, near: c.id, under: true }
        return { pane: dragged.tab, beside: c.id, after: p.clientX > r.left + r.width / 2 }
      }
      cardEl = cardEl.parentElement?.closest<HTMLElement>('[data-card-id]') ?? null
    }
    return null
  }
  const aimAt = (e: Event, id: string): Aim | null => {
    const dragged = draft.cards.find((c) => c.id === id)
    const p = pointOf(e)
    if (!dragged || !p) return null
    for (const el of document.elementsFromPoint(p.clientX, p.clientY)) {
      if (el.closest(`[data-card-id="${CSS.escape(id)}"], .react-grid-placeholder`)) continue
      const banded = besideAt(el, dragged, p)
      if (banded?.near) return banded
      const cardEl = el.closest<HTMLElement>('[data-card-id]')
      const paneEl = el.closest<HTMLElement>('[data-drop-pane]')
      const r = cardEl?.getBoundingClientRect()
      // Stacked only from its middle: its edges are for putting the card beside it.
      const middle = !!r && Math.abs(p.clientX - (r.left + r.width / 2)) < r.width * 0.2
      if (cardEl && middle && (!paneEl || paneEl.contains(cardEl)) && isNumber(dragged)) {
        const target = draft.cards.find((c) => c.id === cardEl.dataset.cardId)
        const rowPane =
          target?.kind === 'group' && target.group?.style === 'row'
            ? target.group.panes[0]?.id
            : target?.tab && owners.get(target.tab)?.group?.style === 'row'
              ? target.tab
              : undefined
        if (rowPane) {
          if (rowPane !== dragged.tab && canNest(draft.cards, id, rowPane)) return { pane: rowPane }
        } else if (
          target &&
          isNumber(target) &&
          groupsAround(draft.cards, target).length < GROUP_LIMITS.depth
        )
          return { pane: target.tab, onto: target.id }
      }
      if (!paneEl) return besideAt(el, dragged, p)
      const pane = paneEl.dataset.dropPane || null
      const to = pane ?? currentTab
      const into =
        dragged.tab !== to &&
        (!pane || canNest(draft.cards, id, pane)) &&
        // A stack holds numbers only.
        !(pane && owners.get(pane)?.group?.style === 'row' && !isNumber(dragged))
      return into ? { pane: to } : besideAt(el, dragged, p)
    }
    return null
  }
  // The grid starts a drag 3 px after the press, and moves the card in that same step: the
  // overlapping compactor has to be the grid's from the press on, or the others flee already.
  const armDrag = (e: React.PointerEvent) => {
    if (!editing || e.button !== 0) return
    const el = e.target as HTMLElement
    if (!el.closest('.card-handle') || el.closest('.card-still')) return
    const id = el.closest<HTMLElement>('[data-card-id]')?.dataset.cardId
    if (!id) return
    setDragging(id)
    window.addEventListener('pointerup', () => setTimeout(() => setDragging(null)), {
      once: true,
    })
  }
  // Overlapping, and not packed while the card moves: nothing flees from under it.
  const overlapping = useMemo(() => getCompactor('vertical', true), [])
  // A fixed grid: each card stays where it was put; nothing rises to fill a gap.
  const fixed = dashboard.grid === 'fixed'
  const fixedOverlapping = useMemo(() => getCompactor(null, true), [])
  // While held in a card's band, the others make room around where it would go — as they stood
  // when the drag began; elsewhere they stay put, where they were.
  const roomy = useMemo(
    () => (base: typeof overlapping, settle: (l: Layout, first: string) => Layout) => ({
      ...base,
      compact: (layout: Layout, cols: number): Layout => {
        const h = held.current
        const moving = h && layout.find((l) => l.i === h.id)
        if (!h || !moving) return base.compact(layout, cols)
        const others = h.start.filter((l) => l.i !== h.id && layout.some((x) => x.i === l.i))
        const near = h.room && others.find((l) => l.i === h.room?.near)
        if (!h.room || !near) return [...others.map((l) => ({ ...l })), moving]
        const put = {
          ...moving,
          x: Math.max(0, Math.min(near.x, cols - moving.w)),
          y: h.room.under ? near.y + near.h : near.y,
        }
        return settle([...others.map((l) => ({ ...l })), put], put.i)
      },
    }),
    [],
  )
  const roomyPacked = useMemo(
    () =>
      roomy(overlapping, (l, first) =>
        verticalCompactor.compact(settled(l, first), DASHBOARD_COLUMNS),
      ),
    [roomy, overlapping],
  )
  const roomyFixed = useMemo(() => roomy(fixedOverlapping, settled), [roomy, fixedOverlapping])
  const movesOf = (list: readonly DashboardCard[]): GridMoves => {
    const overlapped = dragging !== null && landable(list.find((c) => c.id === dragging))
    // Beside a card: only while the others stay put; otherwise the grid makes room itself.
    const aimed = (e: Event, id: string) => {
      const a = aimAt(e, id)
      return a?.beside && !overlapped ? null : a
    }
    return {
      compactor: fixed
        ? overlapped
          ? roomyFixed
          : noCompactor
        : overlapped
          ? roomyPacked
          : verticalCompactor,
      onDragStart: (l, item) => {
        setDragging(item?.i ?? null)
        held.current = item
          ? { id: item.i, start: l.map((x) => ({ ...x })), room: null, wait: null }
          : null
      },
      onDrag: (_l, _o, item, _p, e) => {
        const next = item ? aimed(e, item.i) : null
        const h = held.current
        if (h) {
          const p = pointOf(e)
          clearTimeout(h.nudge)
          // Held where room was made, over nothing but that room: it stays made.
          const kept =
            !next &&
            !!p &&
            [...document.querySelectorAll('.react-grid-placeholder')].some((el) => {
              const r = el.getBoundingClientRect()
              return (
                p.clientX >= r.left &&
                p.clientX <= r.right &&
                p.clientY >= r.top &&
                p.clientY <= r.bottom
              )
            })
          if (overlapped && next?.near) {
            const spot = { near: next.near, under: !!next.under }
            const same = (s: typeof spot | null) => s?.near === spot.near && s.under === spot.under
            if (!same(h.wait)) h.wait = { ...spot, since: performance.now() }
            if (same(h.room) || performance.now() - (h.wait?.since ?? 0) >= LINGER) h.room = spot
            else {
              h.room = null
              // Held still, no move tells the grid it has lingered long enough: one is sent.
              if (p && e instanceof MouseEvent)
                h.nudge = setTimeout(() => {
                  if (held.current !== h) return
                  document.dispatchEvent(
                    new MouseEvent('mousemove', {
                      clientX: p.clientX,
                      clientY: p.clientY,
                      buttons: 1,
                      bubbles: true,
                    }),
                  )
                }, LINGER)
            }
          } else {
            h.wait = null
            if (!kept) h.room = null
          }
        }
        const shown = next?.near ? null : next
        setAim((cur) =>
          cur?.pane === shown?.pane &&
          cur?.onto === shown?.onto &&
          cur?.beside === shown?.beside &&
          cur?.after === shown?.after
            ? cur
            : shown,
        )
      },
      onDragStop: (_l, _o, item, _p, e) => {
        const roomed = !!held.current?.room
        clearTimeout(held.current?.nudge)
        held.current = null
        const aimedAt = item && !roomed ? aimed(e, item.i) : null
        const landed = aimedAt?.near ? null : aimedAt
        setDragging(null)
        setAim(null)
        if (!item) return
        // Until it lands, the grid's own say on where things went is not taken: it would push
        // the card aimed at away from under the one let go.
        if (landed) letGo.current = true
        // After the grid has said where the card was let go.
        setTimeout(() => {
          letGo.current = false
          setDraft((d) => {
            if (landed?.onto) return { ...d, cards: stacked(d.cards, item.i, landed.onto) }
            if (landed?.beside)
              return {
                ...d,
                cards: placedBeside(d.cards, list, item.i, landed.beside, !!landed.after),
              }
            if (landed) return { ...d, cards: movedInto(d.cards, item.i, landed.pane) }
            if (!overlapped) return d
            return { ...d, cards: packed(d.cards, list, item.i) }
          })
        })
      },
      onLayoutChange: (next) => {
        if (!editing || letGo.current) return
        setDraft((d) => {
          const moved = d.cards.map((c) => {
            const l = next.find((x) => x.i === c.id)
            return l ? { ...c, x: l.x, y: l.y, w: l.w, h: l.h } : c
          })
          const pane = list[0]?.tab ?? null
          return { ...d, cards: pane && owners.has(pane) ? fitted(moved, pane) : moved }
        })
      },
    }
  }
  /**
   * The cards of a grid let go among each other: they make room, as they would while moving. On a
   * fixed grid, only those under another go down — `first` keeping its place.
   */
  const packed = (
    all: readonly DashboardCard[],
    list: readonly DashboardCard[],
    first?: string,
  ) => {
    const ids = new Set(list.map((c) => c.id))
    const mine = layoutOf(all.filter((c) => ids.has(c.id)))
    const laid = fixed ? settled(mine, first) : verticalCompactor.compact(mine, DASHBOARD_COLUMNS)
    const next = all.map((c) => {
      const l = laid.find((x) => x.i === c.id)
      return l ? { ...c, x: l.x, y: l.y } : c
    })
    const pane = list[0]?.tab ?? null
    return pane && owners.has(pane) ? fitted(next, pane) : next
  }
  /**
   * A card put before or after another, in its row: the row's cards side by side again, in their
   * new order — where they fit; otherwise it takes the place and the others make room beneath.
   */
  const placedBeside = (
    all: readonly DashboardCard[],
    list: readonly DashboardCard[],
    id: string,
    near: string,
    after: boolean,
  ) => {
    const card = all.find((c) => c.id === id)
    const target = all.find((c) => c.id === near)
    if (!card || !target) return [...all]
    const row = all
      .filter((c) => c.id !== id && c.tab === target.tab && c.y === target.y)
      .sort((a, b) => a.x - b.x)
    row.splice(row.indexOf(target) + (after ? 1 : 0), 0, card)
    const width = row.reduce((s, c) => s + c.w, 0)
    const start = Math.min(...row.filter((c) => c.id !== id).map((c) => c.x))
    const from = start + width <= DASHBOARD_COLUMNS ? start : width <= DASHBOARD_COLUMNS ? 0 : null
    const xs = new Map<string, number>()
    if (from !== null) {
      let x = from
      for (const c of row) {
        xs.set(c.id, x)
        x += c.w
      }
    } else xs.set(id, Math.min(after ? target.x + target.w : target.x, DASHBOARD_COLUMNS - card.w))
    const next = all.map((c) =>
      c.id === id
        ? { ...c, x: xs.get(c.id) ?? c.x, y: target.y }
        : xs.has(c.id)
          ? { ...c, x: xs.get(c.id) ?? c.x }
          : c,
    )
    // First among equals: where it overlaps another, that one makes room beneath.
    const moved = next.find((c) => c.id === id) as DashboardCard
    const laid = new Map(
      packed([moved, ...next.filter((c) => c.id !== id)], list, id).map((c) => [c.id, c]),
    )
    return next.map((c) => laid.get(c.id) ?? c)
  }
  // To another dashboard: the edit in progress is saved first.
  const moveElsewhere = async (card: DashboardCard, to: string, toTab: string | null) => {
    if (editing && onSave && draftChanged()) await onSave(named(draft))
    await onMoveCard?.(card.id, to, toTab)
  }

  const activeFilters =
    Object.values(values).filter((v) => parameterHasValue(v)).length + passing.length

  // What a card added is: a question, a heading, a text, a page, a filter pane.
  const addFilterPane = () =>
    addCards([
      {
        id: newId('c'),
        kind: 'filter',
        parameter:
          (draft.parameters.find((x) => x.type === 'category') ?? draft.parameters[0])?.id ?? '',
        ...cardSize('filter'),
      },
    ])

  /** A card as drawn anywhere: on the page's grid, in a pane, in a stack (`flat`). */
  const renderCard = (card: DashboardCard, flat = false) => {
    const nested = card.tab !== null && owners.has(card.tab)
    const places = placesFor(card)
    return (
      <CardFrame
        card={drilled(card)}
        {...(!editing && explainFor(drilled(card))
          ? { onExplain: () => setExplaining(explainFor(drilled(card))) }
          : {})}
        {...(!editing && drills[card.id]?.length
          ? {
              trail: {
                steps: (drills[card.id] ?? []).map((x) => x.label),
                onGo: (depth: number) =>
                  setDrills((d) => ({
                    ...d,
                    [card.id]: (d[card.id] ?? []).slice(0, depth),
                  })),
              },
            }
          : {})}
        renderBlock={blocks?.render}
        renderGroup={renderGroup}
        flat={flat}
        aimed={aim?.onto === card.id}
        beside={aim?.beside === card.id ? (aim.after ? 'after' : 'before') : undefined}
        dashboardId={dashboard.id}
        parameters={draft.parameters}
        values={values}
        tick={tick}
        fresh={fresh}
        editing={editing}
        draft={editing}
        runner={runner}
        selectedParameter={selectedParameter}
        onResult={onResult}
        onColumns={onColumns}
        onPoint={onPoint}
        onPointMenu={(c, point, v, title) => setMenu({ card: c, point, values: v, title })}
        {...(editing || still || publicMode || PLAYED.has(`${dashboard.id}:${card.id}`)
          ? {}
          : {
              revealed: revealed.has(card.id),
              revealDelay: revealed.get(card.id) ?? 0,
            })}
        {...(editing || !near ? {} : { near: near.has(card.id) })}
        {...(card.question ? { onLeave: () => leaveFor(card.question as string) } : {})}
        onChange={(patch) => setCard(card.id, patch)}
        onRemove={() => removeCard(card.id)}
        onDuplicate={() => void duplicateCard(card)}
        {...((onMoveCard || editing) && editable && !publicMode && card.kind !== 'heading'
          ? {
              moveTabs: places,
              onMoveToTab: (to: string) => void moveToTab(card, to || null),
              // A card saved already, on the page: the server moves what it knows.
              ...(onMoveCard &&
              !nested &&
              card.kind !== 'group' &&
              dashboard.cards.some((c) => c.id === card.id)
                ? { onMoveElsewhere: () => setMoving(card) }
                : {}),
            }
          : {})}
        onFullscreen={(shownTitle) => setFullscreenCard({ ...card, shownTitle })}
        onCondition={() => setConditionOf({ kind: 'card', id: card.id })}
        {...(card.kind === 'filter' || card.kind === 'buttons' || card.kind === 'variable'
          ? { pane: paneOf(card) }
          : {})}
        {...(card.kind === 'summary'
          ? { allCards: draft.cards, ...(summarizer ? { summarizer } : {}) }
          : {})}
        {...(editing && card.kind === 'group' && card.group?.style === 'row'
          ? { onFlip: () => flipRow(card.id) }
          : {})}
        {...(talkOf(card) ? { talk: talkOf(card) } : {})}
        conditionShown={card.condition?.rules.length ? shown[card.id] : undefined}
        publicMode={publicMode}
        {...(editable &&
        !publicMode &&
        !editing &&
        card.kind === 'question' &&
        card.query &&
        !card.question &&
        dashboard.cards.some((c) => c.id === card.id)
          ? { onEditQuestion: () => void editQuestion(card) }
          : {})}
        {...selectionOf(card.id)}
        extra={passingOf(card)}
      />
    )
  }
  /** A card on a grid: its place, and the glow of one just added. */
  const gridItem = (card: DashboardCard) => (
    <div
      key={card.id}
      data-card-id={card.id}
      className={cn('rounded-xl', landing === card.id && 'card-landed')}
    >
      {renderCard(card)}
    </div>
  )
  /** What a pane of a group holds: its own grid, or a word to fill it. */
  const renderPane = (pane: DashboardTab) => {
    const list = draft.cards.filter((c) => c.tab === pane.id).filter(visible)
    return (
      <>
        {list.length ? (
          <PaneGrid
            layout={fit ? fittedLayout(draft.cards, list, fit) : layoutOf(list)}
            editing={editing}
            cells={fixed}
            moves={movesOf(list)}
          >
            {list.map(gridItem)}
          </PaneGrid>
        ) : (
          <div className="flex min-h-24 items-center justify-center rounded-lg border border-dashed px-4 text-center text-xs text-muted-foreground">
            {editing
              ? $t('Glissez des cartes ici, ou ajoutez-en.')
              : $t('Aucune carte dans cet onglet.')}
          </div>
        )}
        {editing ? (
          <button
            type="button"
            onClick={() => setAddInto(addInto === pane.id ? null : pane.id)}
            className={cn(
              'mt-2 inline-flex items-center gap-1 rounded-md px-2 py-1 text-xs hover:bg-accent',
              addInto === pane.id ? 'font-medium text-primary' : 'text-muted-foreground',
            )}
          >
            <Plus className="size-3.5" />
            {addInto === pane.id ? $t('Les ajouts vont ici') : $t('Ajouter ici')}
          </button>
        ) : null}
      </>
    )
  }
  // On a tab while edited: whether it shows, and on what.
  const conditionMark = (t: DashboardTab) =>
    editing && t.condition?.rules.length ? (
      <Hint label={`${$t('Affiché si')} ${conditionSummary(t.condition, draft.parameters)}`}>
        <span className="mr-0.5">
          {shown[t.id] === false ? (
            <EyeOff className="size-3 text-amber-600" />
          ) : (
            <Eye className="size-3 text-violet-600" />
          )}
        </span>
      </Hint>
    ) : null
  function renderGroup(card: DashboardCard): React.ReactNode {
    const g = card.group
    if (!g) return null
    if (g.style === 'row') {
      const pane = g.panes[0]
      if (!pane) return null
      const inStack = draft.cards.filter((c) => c.tab === pane.id).filter(visible)
      return (
        <GroupRow
          pane={pane}
          cards={inStack}
          aimed={aim?.pane === pane.id}
          vertical={!!g.vertical}
          wrap={wrapsIn(fit, card, inStack.length)}
          editing={editing}
          renderCard={(c) => renderCard(c, true)}
          onOrder={(ids) =>
            setDraft((d) => ({
              ...d,
              cards: rowLaid(
                d.cards.map((c) => (c.tab === pane.id ? { ...c, x: ids.indexOf(c.id) } : c)),
                pane.id,
              ),
            }))
          }
          onOut={(id) => setDraft((d) => ({ ...d, cards: outOfRow(d.cards, card.id, id) }))}
        />
      )
    }
    return (
      <GroupTabs
        panes={g.panes.filter(visible)}
        editing={editing}
        aimed={aim && !aim.onto ? aim.pane : null}
        renderPane={renderPane}
        mark={conditionMark}
        onSettings={setTabSettings}
        onAddPane={() => addPane(card.id)}
      />
    )
  }
  const settingsTab = tabSettings ? tabById(tabSettings) : undefined
  // The open tab is pictured once nothing loads any more — what its preview shows elsewhere.
  const loading = useIsFetching() > 0
  useEffect(() => {
    if (!currentTab || editing || loading) return
    const grid = containerRef.current
    if (!grid) return
    const key = `${dashboard.id}:${currentTab}`
    const timer = setTimeout(() => {
      const shoot = () => void pictureTab(key, grid).catch(() => undefined)
      if ('requestIdleCallback' in window) window.requestIdleCallback(shoot, { timeout: 2000 })
      else shoot()
    }, 1200)
    return () => clearTimeout(timer)
  }, [currentTab, editing, loading, tick, dashboard.id, containerRef])
  // The filters' band: there are filters, views to apply, or filters to add.
  const band =
    draft.parameters.length > 0 || passing.length > 0 || editing || (savedViews && !publicMode)
  // The dashboard's actions: refresh, the page's own, edit — or, while edited, cancel and save.
  const actions = (
    <div className="flex shrink-0 items-center gap-1.5">
      {editing ? (
        <>
          <span className="mr-1 inline-flex items-center gap-1.5 rounded-full bg-primary/10 px-2.5 py-1 text-xs font-medium text-primary">
            <Pencil className="size-3" /> {$t('Mode modification')}
          </span>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              setDraftRaw({
                tabs: dashboard.tabs,
                cards: dashboard.cards,
                parameters: dashboard.parameters,
              })
              resetHistory()
              setEditing(false)
              setSelectedParam(null)
            }}
          >
            {$t('Annuler')}
          </Button>
          <Button size="sm" onClick={save} disabled={saving}>
            {saving ? <Loader2 className="animate-spin" /> : null}
            {$t('Enregistrer')}
          </Button>
        </>
      ) : (
        <>
          <RefreshTimer
            seconds={autoRefresh ?? null}
            since={cycle}
            onRefresh={() => {
              setFresh(true)
              setTick((x) => x + 1)
            }}
            onChange={onAutoRefreshChange}
          />
          {toolbar}
          {editable ? (
            <Button
              size="sm"
              variant={editLabel ? 'outline' : 'default'}
              className={cn(editLabel && 'bg-card')}
              onClick={() => setEditing(true)}
            >
              {editLabel ? <Settings2 /> : <Pencil />} {editLabel ?? $t('Modifier')}
            </Button>
          ) : null}
          {more}
        </>
      )}
    </div>
  )

  return (
    <div
      className="relative flex h-full flex-col"
      style={
        page
          ? ({
              '--dash-page': `${page}px`,
              '--dash-page-padded': `${page + 48}px`,
            } as React.CSSProperties)
          : undefined
      }
    >
      {/* Bar: the filters in a band, then — unless the page holds them by its title — the actions; tinted while edited. */}
      {band || !actionsSlot ? (
        <div
          className={cn(
            'dash-page-padded flex flex-wrap items-center gap-2 px-3 py-2.5 transition-colors sm:px-6',
            editing && surface && 'bg-primary/[0.06]',
          )}
        >
          {band ? (
            <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 rounded-2xl bg-card p-1.5 shadow-[0_1px_2px_rgba(16,24,40,0.03),0_8px_24px_-20px_rgba(16,24,40,0.2)] dark:ring-1 dark:ring-border/60">
              <ParameterBar
                parameters={draft.parameters}
                values={values}
                onChange={(id, v) => {
                  setValues((cur) => ({ ...cur, [id]: v }))
                  setOrigins(({ [id]: _, ...rest }) => rest)
                }}
                columnFor={columnFor}
                editing={editing}
                selected={selectedParam}
                onSelect={(id) => setSelectedParam((s) => (s === id ? null : id))}
                onReorder={(order) =>
                  setDraft((d) => ({
                    ...d,
                    parameters: order
                      .map((id) => d.parameters.find((p) => p.id === id))
                      .filter((p) => p !== undefined),
                  }))
                }
              />
              {passing.map((f) => (
                <Hint
                  key={f.id}
                  label={$t(
                    'Filtre posé depuis un graphique, non enregistré avec le tableau de bord',
                  )}
                >
                  <span className="inline-flex h-8 max-w-full items-center gap-1.5 rounded-lg border border-dashed border-primary/50 bg-background px-2.5 text-sm shadow-xs">
                    <span className="mx-0.5 size-1.5 shrink-0 rounded-full bg-primary" />
                    <span className="shrink-0 text-muted-foreground">{f.label}</span>
                    <span className="max-w-60 truncate font-medium">{f.shown.join(', ')}</span>
                    <button
                      type="button"
                      onClick={() => setPassing((cur) => cur.filter((x) => x.id !== f.id))}
                      aria-label={$t('Retirer le filtre « {label} »', { label: f.label })}
                      className="-mr-1 inline-flex size-5 items-center justify-center rounded text-muted-foreground hover:bg-accent hover:text-accent-foreground"
                    >
                      <X className="size-3.5" />
                    </button>
                  </span>
                </Hint>
              ))}
              {editing ? (
                <Popover open={addingFilter} onOpenChange={setAddingFilter}>
                  <PopoverTrigger asChild>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="h-8 border border-dashed border-border bg-background/60 hover:bg-background"
                    >
                      <ListFilter /> {$t('Filtre')}
                    </Button>
                  </PopoverTrigger>
                  <PopoverContent align="start" className="w-[23rem] p-1.5">
                    <div className="px-2 pt-1 pb-2">
                      <div className="text-sm font-semibold">{$t('Ajouter un filtre')}</div>
                      <div className="text-xs text-muted-foreground">
                        {$t(
                          'Il s’affiche en haut du tableau de bord et restreint, d’un coup, toutes les cartes que vous lui reliez.',
                        )}
                      </div>
                    </div>
                    {FILTER_TYPES.map((t) => {
                      const Icon = FILTER_ICONS[t.type]
                      return (
                        <button
                          key={t.type}
                          type="button"
                          onClick={() => {
                            const id = newId('f')
                            setDraft((d) => ({
                              ...d,
                              parameters: [
                                ...d.parameters,
                                {
                                  id,
                                  label: '',
                                  type: t.type,
                                  ...(t.type === 'category' ? { multiple: true } : {}),
                                  ...(t.type === 'number' ? { operator: 'between' as const } : {}),
                                },
                              ],
                            }))
                            setSelectedParam(id)
                            setAddingFilter(false)
                          }}
                          className="flex w-full items-start gap-3 rounded-lg px-2 py-2 text-left hover:bg-accent"
                        >
                          <span
                            className={cn(
                              'flex size-9 shrink-0 items-center justify-center rounded-lg',
                              t.tone,
                            )}
                          >
                            <Icon className="size-4" />
                          </span>
                          <span className="min-w-0 flex-1">
                            <span className="block text-sm font-medium">{$t(t.label)}</span>
                            <span className="block text-xs leading-snug text-muted-foreground">
                              {$t(t.description)}
                            </span>
                          </span>
                        </button>
                      )
                    })}
                  </PopoverContent>
                </Popover>
              ) : null}
              <span className="flex-1" />
              {!editing && draft.parameters.length ? (
                <span className="inline-flex items-center">
                  <Hint label={$t('Sélection précédente')}>
                    <span>
                      <button
                        type="button"
                        onClick={() => selectionStep(true)}
                        disabled={!selPast.current.length}
                        className="inline-flex size-8 items-center justify-center rounded-lg text-muted-foreground transition-colors hover:bg-background hover:text-foreground disabled:pointer-events-none disabled:opacity-35"
                        aria-label={$t('Sélection précédente')}
                      >
                        <ArrowLeft className="size-4" />
                      </button>
                    </span>
                  </Hint>
                  <Hint label={$t('Sélection suivante')}>
                    <span>
                      <button
                        type="button"
                        onClick={() => selectionStep(false)}
                        disabled={!selFuture.current.length}
                        className="inline-flex size-8 items-center justify-center rounded-lg text-muted-foreground transition-colors hover:bg-background hover:text-foreground disabled:pointer-events-none disabled:opacity-35"
                        aria-label={$t('Sélection suivante')}
                      >
                        <ArrowRight className="size-4" />
                      </button>
                    </span>
                  </Hint>
                </span>
              ) : null}
              {savedViews && !editing && !publicMode ? (
                <SavedViews
                  dashboardId={dashboard.id}
                  values={values}
                  tab={currentTab}
                  onApply={applyView}
                  applyDefault={!initialFilters}
                />
              ) : null}
              {!editing && activeFilters > 0 ? (
                <Hint label={$t('Réinitialiser les filtres')}>
                  <button
                    type="button"
                    onClick={() => {
                      setValues(initialValues)
                      setOrigins({})
                      setPassing([])
                    }}
                    aria-label={$t('Réinitialiser les filtres')}
                    className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-xs font-medium text-muted-foreground transition-colors hover:bg-background hover:text-foreground"
                  >
                    <FilterX className="size-4" />
                    <span className="tabular-nums">{activeFilters}</span>
                  </button>
                </Hint>
              ) : null}
            </div>
          ) : (
            <span className="flex-1" />
          )}
          {actionsSlot ? null : actions}
        </div>
      ) : null}
      {actionsSlot ? createPortal(actions, actionsSlot) : null}

      {/* The selected filter's settings, while editing */}
      {editing && selectedParameter ? (
        <FilterSettings
          parameter={selectedParameter}
          current={values[selectedParameter.id] ?? null}
          cards={draft.cards}
          results={results.current}
          cardColumn={columnFromCards(selectedParameter.id)}
          onPatch={(patch) =>
            setDraft((d) => ({
              ...d,
              parameters: d.parameters.map((p) =>
                p.id === selectedParameter.id ? { ...p, ...patch } : p,
              ),
            }))
          }
          onMap={(byCard) =>
            setDraft((d) => ({
              ...d,
              cards: d.cards.map((c) => {
                if (!byCard.has(c.id)) return c
                const others = (c.mappings ?? []).filter(
                  (m) => m.parameter !== selectedParameter.id,
                )
                const column = byCard.get(c.id)
                return {
                  ...c,
                  mappings: column
                    ? [...others, { parameter: selectedParameter.id, target: { column } }]
                    : others,
                }
              }),
            }))
          }
          onRemove={() => {
            setDraft((d) => ({
              ...d,
              parameters: d.parameters.filter((p) => p.id !== selectedParameter.id),
              cards: d.cards.map((c) => ({
                ...c,
                mappings: (c.mappings ?? []).filter((m) => m.parameter !== selectedParameter.id),
              })),
            }))
            setSelectedParam(null)
          }}
          onClose={() => setSelectedParam(null)}
        />
      ) : null}

      {/* What says whether each conditional card and tab shows: no output of its own. */}
      {draft.cards
        .filter(
          (c) =>
            c.condition?.rules.length &&
            (!draft.tabs.length || pageTabOf(draft.cards, c) === currentTab),
        )
        .map((c) => (
          <CardCondition
            key={c.id}
            card={c}
            dashboardId={dashboard.id}
            values={selectionValues(c.id)}
            tick={tick}
            fresh={fresh}
            draft={editing}
            runner={runner}
            onAnswer={onAnswer}
          />
        ))}
      {[
        ...draft.tabs,
        ...draft.cards
          .filter((g) => !draft.tabs.length || pageTabOf(draft.cards, g) === currentTab)
          .flatMap((g) => g.group?.panes ?? []),
      ]
        .filter((t) => t.condition?.rules.length)
        .map((t) => (
          <TabCondition
            key={t.id}
            id={t.id}
            condition={t.condition as NonNullable<DashboardTab['condition']>}
            dashboardId={dashboard.id}
            values={values}
            tick={tick}
            draft={editing}
            runner={runner}
            onAnswer={onAnswer}
          />
        ))}

      {/* Tabs */}
      {tabs.length > 0 || editing ? (
        <div className="dash-page-padded px-3 pt-1 sm:px-6">
          {/* Names on a hairline; the open tab's underline slides along it. */}
          <div className="flex min-w-0 items-stretch gap-5 border-b border-border/70">
            {tabs.length ? (
              <TabRow className="relative h-10 items-stretch gap-5">
                <TabThumb
                  active={currentTab}
                  color={tabs.find((t) => t.id === currentTab)?.color}
                  layout={`${editing}|${tabs.map((t) => `${t.id}:${t.label}:${t.icon ?? ''}`).join(',')}`}
                />
                {tabs.map((t: DashboardTab) => (
                  <div
                    key={t.id}
                    data-active={currentTab === t.id}
                    className={cn(
                      'group/tab relative flex items-center',
                      draggedTab === t.id && 'opacity-40',
                    )}
                    {...(editing && tabs.length > 1
                      ? {
                          onDragOver: (e: React.DragEvent) => {
                            if (!draggedTab) return
                            e.preventDefault()
                            e.dataTransfer.dropEffect = 'move'
                            const box = e.currentTarget.getBoundingClientRect()
                            const after = e.clientX > box.left + box.width / 2
                            if (dropTab?.id !== t.id || dropTab.after !== after)
                              setDropTab({ id: t.id, after })
                          },
                          onDrop: (e: React.DragEvent) => {
                            e.preventDefault()
                            if (draggedTab && dropTab && draggedTab !== dropTab.id)
                              moveTab(draggedTab, dropTab.id, dropTab.after)
                            setDraggedTab(null)
                            setDropTab(null)
                          },
                          onDragEnd: () => {
                            setDraggedTab(null)
                            setDropTab(null)
                          },
                        }
                      : {})}
                  >
                    {dropTab?.id === t.id && draggedTab !== t.id ? (
                      <span
                        className={cn(
                          'pointer-events-none absolute inset-y-2 w-0.5 rounded-full bg-primary',
                          dropTab.after ? '-right-px' : '-left-px',
                        )}
                      />
                    ) : null}
                    {/* The handle: what moves the tab — the tab itself stays a tab to click. */}
                    {editing && tabs.length > 1 ? (
                      <Hint label={$t('Glissez pour déplacer (ou Alt + flèches)')}>
                        <span
                          draggable
                          onDragStart={(e) => {
                            e.dataTransfer.setData('text/plain', t.id)
                            e.dataTransfer.effectAllowed = 'move'
                            const tabBox = e.currentTarget.parentElement
                            if (tabBox)
                              e.dataTransfer.setDragImage(tabBox, 12, tabBox.clientHeight / 2)
                            setDraggedTab(t.id)
                          }}
                          onDragEnd={() => {
                            setDraggedTab(null)
                            setDropTab(null)
                          }}
                          aria-hidden="true"
                          className="-ml-1 mr-1 inline-flex cursor-grab items-center rounded p-0.5 text-muted-foreground/60 hover:bg-accent hover:text-foreground active:cursor-grabbing"
                        >
                          <GripVertical className="size-3.5" />
                        </span>
                      </Hint>
                    ) : null}
                    {/* Hovered, a tab shows what it holds; open, it needs no preview. Right-clicked, its menu. */}
                    <ContextMenu>
                      <Tooltip delayDuration={350}>
                        <ContextMenuTrigger asChild disabled={!editing}>
                          <TooltipTrigger asChild>
                            <button
                              type="button"
                              onClick={() => setTab(t.id)}
                              onDoubleClick={() => (editing ? setTabSettings(t.id) : undefined)}
                              onKeyDown={(e) => {
                                if (
                                  !editing ||
                                  !e.altKey ||
                                  (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight')
                                )
                                  return
                                e.preventDefault()
                                const i = tabs.findIndex((x) => x.id === t.id)
                                const target = tabs[e.key === 'ArrowLeft' ? i - 1 : i + 1]
                                if (target) moveTab(t.id, target.id, e.key === 'ArrowRight')
                              }}
                              className={cn(
                                'h-full text-sm font-medium transition-colors duration-150',
                                currentTab === t.id
                                  ? 'text-foreground'
                                  : 'text-muted-foreground hover:text-foreground',
                                editing && 'pr-1',
                              )}
                            >
                              <TabLabel tab={t} className="max-w-64" />
                            </button>
                          </TooltipTrigger>
                        </ContextMenuTrigger>
                        {currentTab !== t.id || t.description ? (
                          <TooltipContent
                            side="bottom"
                            align="start"
                            className="max-w-none border bg-popover p-2 text-popover-foreground shadow-lg"
                          >
                            <TabPreview
                              tab={t}
                              cards={draft.cards.filter((c) => c.tab === t.id)}
                              columns={DASHBOARD_COLUMNS}
                              names={!publicMode}
                              shotKey={`${dashboard.id}:${t.id}`}
                            />
                          </TooltipContent>
                        ) : null}
                      </Tooltip>
                      <ContextMenuContent className="w-52">
                        <ContextMenuItem onSelect={() => tabAction(() => setTabSettings(t.id))}>
                          <Settings2 /> {$t('Réglages de l’onglet')}
                        </ContextMenuItem>
                        <ContextMenuItem onSelect={() => tabAction(() => duplicateTab(t.id))}>
                          <Copy /> {$t('Dupliquer l’onglet')}
                        </ContextMenuItem>
                        {tabs.length > 1 ? (
                          <>
                            <ContextMenuSeparator />
                            <ContextMenuItem
                              className="text-destructive"
                              onSelect={() => tabAction(() => removeTab(t.id))}
                            >
                              <Trash2 /> {$t('Supprimer l’onglet')}
                            </ContextMenuItem>
                          </>
                        ) : null}
                      </ContextMenuContent>
                    </ContextMenu>
                    {conditionMark(t)}

                    {editing ? (
                      <Hint label={$t('Réglages de l’onglet')}>
                        <button
                          type="button"
                          aria-label={$t('Réglages de l’onglet')}
                          onClick={() => setTabSettings(t.id)}
                          className="mr-1.5 rounded p-0.5 text-muted-foreground opacity-60 hover:bg-accent hover:text-foreground hover:opacity-100 group-hover/tab:opacity-100"
                        >
                          <Settings2 className="size-3.5" />
                        </button>
                      </Hint>
                    ) : null}
                  </div>
                ))}
              </TabRow>
            ) : null}
            {editing ? (
              <button
                type="button"
                className="inline-flex shrink-0 items-center gap-1 text-sm text-muted-foreground hover:text-foreground"
                onClick={() => {
                  const id = newId('t')
                  setDraft((d) => {
                    // The first tab takes the cards that had none.
                    if (d.tabs.length === 0) {
                      const first = newId('t')
                      return {
                        ...d,
                        tabs: [
                          { id: first, label: $t('Vue d’ensemble') },
                          { id, label: $t('Nouvel onglet') },
                        ],
                        // A group's cards stay in its panes.
                        cards: d.cards.map((c) =>
                          c.tab !== null && owners.has(c.tab) ? c : { ...c, tab: first },
                        ),
                      }
                    }
                    return { ...d, tabs: [...d.tabs, { id, label: $t('Nouvel onglet') }] }
                  })
                  setTab(id)
                }}
              >
                <Plus className="size-3.5" /> {$t('Onglet')}
              </button>
            ) : null}
          </div>
        </div>
      ) : null}

      {/* Grid */}
      <div
        ref={containerRef}
        className={cn(
          'min-h-0 flex-1 overflow-y-auto px-3 py-5 sm:px-6',
          surface && 'theme-surface bg-surface',
          editing && 'pb-24',
        )}
      >
        <div className="dash-page relative" data-drop-pane="" onPointerDownCapture={armDrag}>
          {cards.length === 0 ? (
            <div className="flex min-h-72 flex-col items-center justify-center gap-3 rounded-xl border border-dashed px-6 py-8 text-center text-sm text-muted-foreground">
              <EmptyScene variant="dashboard" className="mb-1 w-56" />
              <p className="font-medium text-foreground">{$t('Ce tableau de bord est vide.')}</p>
              {editable ? (
                <p className="-mt-1.5 max-w-sm">
                  {$t(
                    'Ajoutez-y des questions : chacune devient une carte, que vous placez et redimensionnez sur la grille.',
                  )}
                </p>
              ) : null}
              {editable && !editing ? (
                <Button size="sm" onClick={() => setEditing(true)}>
                  {$t('Ajouter des cartes')}
                </Button>
              ) : editing ? (
                <Button size="sm" onClick={() => setPicker(true)}>
                  <Plus /> {$t('Ajouter une question')}
                </Button>
              ) : null}
            </div>
          ) : null}
          {mounted && cards.length > 0 && editing && fixed ? (
            <GridCells width={gridWidth} margin={14} layout={layout} />
          ) : null}
          {mounted && cards.length > 0 ? (
            <ReactGridLayout
              layout={layout}
              width={gridWidth}
              gridConfig={{
                cols: DASHBOARD_COLUMNS,
                rowHeight: DASHBOARD_ROW_HEIGHT,
                margin: [14, 14],
                containerPadding: [0, 0],
              }}
              dragConfig={{
                enabled: editing,
                handle: '.card-handle',
                cancel: '.card-still',
                threshold: 3,
              }}
              resizeConfig={{ enabled: editing, handles: ['se'] }}
              {...movesOf(cards)}
            >
              {cards.map((card) => gridItem(card))}
            </ReactGridLayout>
          ) : null}
        </div>
      </div>

      {settingsTab ? (
        <TabSettingsDialog
          tab={settingsTab}
          conditionLabel={
            settingsTab.condition?.rules.length
              ? conditionSummary(settingsTab.condition, draft.parameters)
              : undefined
          }
          canRemove={
            owners.has(settingsTab.id)
              ? (owners.get(settingsTab.id)?.group?.panes.length ?? 0) > 1
              : tabs.length > 1
          }
          onSave={(patch) =>
            setDraft((d) =>
              patchTab(d, settingsTab.id, (x) => {
                const { icon: _i, color: _c, description: _d, ...rest } = x
                return {
                  ...rest,
                  label: patch.label,
                  ...(patch.icon ? { icon: patch.icon } : {}),
                  ...(patch.color ? { color: patch.color } : {}),
                  ...(patch.description ? { description: patch.description } : {}),
                }
              }),
            )
          }
          onCondition={() => setConditionOf({ kind: 'tab', id: settingsTab.id })}
          onRemove={() => removeTab(settingsTab.id)}
          onDuplicate={() => duplicateTab(settingsTab.id)}
          onClose={() => setTabSettings(null)}
        />
      ) : null}
      {annotating ? (
        <AnnotateDialog
          at={annotating.at}
          onClose={() => setAnnotating(null)}
          onSave={async (a) => {
            const target = annotating.card.question
              ? { question: annotating.card.question }
              : { dashboard: dashboard.id, card: annotating.card.id }
            await api.post('/v1/annotations', { ...target, ...a })
            await qc.invalidateQueries({ queryKey: annotationsKey })
            toast.success($t('Annotation ajoutée.'))
          }}
        />
      ) : null}
      {conditionOf ? (
        <ConditionDialog
          open
          onOpenChange={(o) => !o && setConditionOf(null)}
          title={
            conditionOf.kind === 'tab'
              ? $t('Afficher l’onglet « {name} » si…', {
                  name: tabById(conditionOf.id)?.label ?? '',
                })
              : $t('Afficher la carte si…')
          }
          condition={
            conditionOf.kind === 'tab'
              ? tabById(conditionOf.id)?.condition
              : draft.cards.find((c) => c.id === conditionOf.id)?.condition
          }
          parameters={draft.parameters}
          rows={
            conditionOf.kind === 'card' &&
            draft.cards.find((c) => c.id === conditionOf.id)?.kind === 'question'
          }
          onApply={(condition) => {
            const { id, kind } = conditionOf
            setDraft((d) =>
              kind === 'tab'
                ? patchTab(d, id, (t) => withCondition(t, condition))
                : {
                    ...d,
                    cards: d.cards.map((c) => (c.id === id ? withCondition(c, condition) : c)),
                  },
            )
          }}
        />
      ) : null}

      {/* While editing: what can be added, in a pill floating over the grid, as an editor's toolbar. */}
      {editing ? (
        <div className="pointer-events-none absolute inset-x-0 bottom-5 z-30 flex justify-center px-4">
          <div
            role="toolbar"
            aria-label={$t('Ajouter au tableau de bord')}
            className="pointer-events-auto flex items-center gap-0.5 rounded-full bg-primary p-1.5 text-primary-foreground shadow-lg shadow-primary/25 ring-1 ring-black/10"
          >
            <span className="px-2.5 text-xs font-medium text-primary-foreground/75">
              {$t('Ajouter')}
            </span>
            {addInto ? (
              <span className="mr-1 inline-flex max-w-48 items-center gap-1 rounded-full bg-primary-foreground/15 py-1 pr-1 pl-2.5 text-xs">
                <span className="truncate">
                  {$t('dans « {name} »', { name: tabById(addInto)?.label ?? '' })}
                </span>
                <button
                  type="button"
                  onClick={() => setAddInto(null)}
                  aria-label={$t('Ajouter à l’onglet ouvert')}
                  className="rounded-full p-0.5 hover:bg-primary-foreground/20"
                >
                  <X className="size-3" />
                </button>
              </span>
            ) : null}
            <AddPill
              icon={BarChart3}
              label={$t('Question')}
              onClick={() => setPicker(true)}
              primary
            />
            <span className="mx-1 h-5 w-px bg-primary-foreground/25" />
            <AddPill
              icon={Heading}
              label={$t('Titre')}
              onClick={() =>
                addCards([
                  {
                    id: newId('c'),
                    kind: 'heading',
                    text: $t('Nouvelle section'),
                    ...cardSize('heading'),
                  },
                ])
              }
            />
            <AddPill
              icon={Type}
              label={$t('Texte')}
              onClick={() =>
                addCards([{ id: newId('c'), kind: 'text', text: '', ...cardSize('text') }])
              }
            />
            <AddPill
              icon={ListFilter}
              label={$t('Volet de filtre')}
              onClick={addFilterPane}
              disabled={!draft.parameters.length}
              hint={
                draft.parameters.length
                  ? undefined
                  : $t('Ajoutez d’abord un filtre au tableau de bord.')
              }
            />
            <AddPill
              icon={MousePointerClick}
              label={$t('Boutons')}
              onClick={() =>
                addCards([
                  {
                    id: newId('c'),
                    kind: 'buttons',
                    parameter: draft.parameters.find((x) => x.type === 'category')?.id ?? '',
                    ...cardSize('buttons'),
                  },
                ])
              }
              disabled={!draft.parameters.some((x) => x.type === 'category')}
              hint={
                draft.parameters.some((x) => x.type === 'category')
                  ? undefined
                  : $t('Ajoutez d’abord un filtre de catégorie.')
              }
            />
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button
                  type="button"
                  className="inline-flex h-8 items-center gap-1 rounded-full px-3 text-sm font-medium hover:bg-primary-foreground/15 data-[state=open]:bg-primary-foreground/15"
                >
                  <Plus className="size-4" /> {$t('Plus')}
                </button>
              </DropdownMenuTrigger>
              <DropdownMenuContent side="top" align="end" className="w-60">
                <DropdownMenuItem
                  onSelect={() =>
                    addCards([
                      {
                        id: newId('c'),
                        kind: 'summary',
                        title: $t('En bref'),
                        summary: { prompt: '', cards: [] },
                        ...cardSize('summary'),
                      },
                    ])
                  }
                >
                  <Sparkles className="text-violet-500" /> {$t('Résumé par l’IA')}
                </DropdownMenuItem>
                <DropdownMenuItem
                  onSelect={() =>
                    addCards([
                      {
                        id: newId('c'),
                        kind: 'variable',
                        parameter: draft.parameters.find((x) => x.type === 'number')?.id ?? '',
                        variable: { min: 0, max: 100, step: 1 },
                        ...cardSize('variable'),
                      },
                    ])
                  }
                >
                  <SlidersHorizontal /> {$t('Variable')}
                </DropdownMenuItem>
                <DropdownMenuItem
                  onSelect={() =>
                    addCards([
                      {
                        id: newId('c'),
                        kind: 'link',
                        title: $t('Voir le détail'),
                        ...cardSize('link'),
                      },
                    ])
                  }
                >
                  <ArrowRightLeft /> {$t('Lien vers un tableau de bord')}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem
                  onSelect={() =>
                    addCards([
                      { id: newId('c'), kind: 'image', image: { url: '' }, ...cardSize('image') },
                    ])
                  }
                >
                  <ImageIcon /> {$t('Image')}
                </DropdownMenuItem>
                <DropdownMenuItem
                  onSelect={() =>
                    addCards([
                      {
                        id: newId('c'),
                        kind: 'separator',
                        separator: { style: 'line' },
                        ...cardSize('separator'),
                      },
                    ])
                  }
                >
                  <Minus /> {$t('Séparateur')}
                </DropdownMenuItem>
                <DropdownMenuItem
                  onSelect={() =>
                    addCards([
                      {
                        id: newId('c'),
                        kind: 'embed',
                        title: $t('Page intégrée'),
                        url: '',
                        ...cardSize('embed'),
                      },
                    ])
                  }
                >
                  <Link2 /> {$t('Intégration')}
                </DropdownMenuItem>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={() => addCards([newTabsGroup(newId('c'))])}>
                  <PanelsTopLeft /> {$t('Onglets')}
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
            {blocks ? (
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <button
                    type="button"
                    className="inline-flex h-8 items-center gap-1 rounded-full px-3 text-sm font-medium hover:bg-primary-foreground/15 data-[state=open]:bg-primary-foreground/15"
                  >
                    <LayoutGrid className="size-4" /> {$t('Blocs')}
                  </button>
                </DropdownMenuTrigger>
                <DropdownMenuContent side="top" align="end" className="w-80">
                  {blocks.menu.map((b) => {
                    const here = draft.cards.some((c) => c.kind === 'block' && c.block === b.kind)
                    const Icon = b.icon
                    return (
                      <DropdownMenuItem
                        key={b.kind}
                        disabled={here}
                        className="items-start"
                        onSelect={() =>
                          addCards([
                            {
                              id: newId('c'),
                              kind: 'block',
                              block: b.kind,
                              title: b.label,
                              ...cardSize('block'),
                            },
                          ])
                        }
                      >
                        <Icon className="mt-0.5 text-primary" />
                        <span className="min-w-0 flex-1">
                          <span className="block font-medium">{b.label}</span>
                          <span className="block text-xs text-muted-foreground">
                            {here ? $t('Déjà sur la page') : b.hint}
                          </span>
                        </span>
                      </DropdownMenuItem>
                    )
                  })}
                </DropdownMenuContent>
              </DropdownMenu>
            ) : null}
            <span className="mx-1 h-5 w-px bg-primary-foreground/25" />
            <Hint label={`${$t('Annuler')} (Ctrl+Z)`}>
              <button
                type="button"
                onClick={undo}
                disabled={!past.current.length}
                className="inline-flex size-8 items-center justify-center rounded-full hover:bg-primary-foreground/15 disabled:pointer-events-none disabled:opacity-40"
                aria-label={$t('Annuler la dernière modification')}
              >
                <Undo2 className="size-4" />
              </button>
            </Hint>
            <Hint label={`${$t('Rétablir')} (Ctrl+Maj+Z)`}>
              <button
                type="button"
                onClick={redo}
                disabled={!future.current.length}
                className="inline-flex size-8 items-center justify-center rounded-full hover:bg-primary-foreground/15 disabled:pointer-events-none disabled:opacity-40"
                aria-label={$t('Rétablir la modification annulée')}
              >
                <Redo2 className="size-4" />
              </button>
            </Hint>
          </div>
        </div>
      ) : null}

      <QuestionPicker
        open={picker}
        onOpenChange={setPicker}
        {...(onNewQuestion && editable ? { onNew: newQuestion } : {})}
        onPick={(q) => {
          addCards([
            {
              id: newId('c'),
              kind: 'question',
              question: q.id,
              ...cardSize('question', (q.viz ?? 'bar') as VisualizationType),
            },
          ])
          setPicker(false)
        }}
      />
      {moving ? (
        <MoveDialog
          open
          onOpenChange={(o) => !o && setMoving(null)}
          name={moving.title || $t('Carte')}
          targets={['dashboard']}
          current={{ dashboard: dashboard.id, tab: moving.tab }}
          onMove={async (target) => {
            if (target.kind !== 'dashboard') return
            if (target.dashboard === dashboard.id) await moveToTab(moving, target.tab ?? '')
            else await moveElsewhere(moving, target.dashboard, target.tab)
            setMoving(null)
          }}
        />
      ) : null}
      {explaining ? (
        <ExplainDialog request={explaining} onClose={() => setExplaining(null)} />
      ) : null}
      {menu ? (
        <PointMenu point={menu.point} onClose={() => setMenu(null)}>
          {readsRecords && recordPicks(menu.point) ? (
            <DropdownMenuItem
              onSelect={() => readRecords(menu.card, menu.point, menu.values, menu.title)}
            >
              <Rows3 /> {$t('Voir les enregistrements')}
            </DropdownMenuItem>
          ) : null}
          {parameterFor(menu.card, menu.point) ||
          (!publicMode && passable(menu.point, isSql(menu.card))) ? (
            <DropdownMenuItem
              onSelect={() => filterBy(menu.card, { ...menu.point, additive: false })}
            >
              <FilterIcon /> {$t('Filtrer le tableau de bord sur cette valeur')}
            </DropdownMenuItem>
          ) : null}
          {talking && dayOf(menu.point) ? (
            <DropdownMenuItem
              onSelect={() => setAnnotating({ card: menu.card, at: dayOf(menu.point) as string })}
            >
              <Flag /> {$t('Annoter ce point…')}
            </DropdownMenuItem>
          ) : null}
          {!editing && menu.point.column.unit && explainFor(menu.card, menu.point.value) ? (
            <DropdownMenuItem
              onSelect={() => setExplaining(explainFor(menu.card, menu.point.value))}
            >
              <Sparkles className="text-violet-500" /> {$t('Pourquoi ça bouge ?')}
            </DropdownMenuItem>
          ) : null}
          {!editing && canDrillTime(builderOf(menu.card), menu.point.column) ? (
            <DropdownMenuItem
              onSelect={() =>
                drillInto(
                  menu.card.id,
                  drillTime(
                    builderOf(menu.card) as BuilderQuery,
                    menu.point.column,
                    menu.point.value,
                  ),
                )
              }
            >
              <ZoomIn /> {$t('Explorer cette période')}
            </DropdownMenuItem>
          ) : null}
          {!editing &&
          canDrillBy(builderOf(menu.card), menu.point.column) &&
          menu.point.column.source?.table ? (
            <DrillByMenu
              table={menu.point.column.source.table}
              exclude={menu.point.column.source.field}
              onPick={(by) =>
                drillInto(
                  menu.card.id,
                  drillBy(
                    builderOf(menu.card) as BuilderQuery,
                    menu.point.column,
                    menu.point.value,
                    by,
                  ),
                )
              }
            />
          ) : null}
        </PointMenu>
      ) : null}
      <Dialog open={!!fullscreenCard} onOpenChange={(o) => !o && setFullscreenCard(null)}>
        <DialogContent className="flex h-[85vh] max-w-[90vw] flex-col sm:max-w-[90vw]">
          <DialogHeader>
            <DialogTitle>{fullscreenCard?.shownTitle || $t('Carte')}</DialogTitle>
          </DialogHeader>
          {fullscreenCard && results.current.get(fullscreenCard.id) ? (
            <div className="flex min-h-0 flex-1 flex-col gap-2">
              <div className="min-h-0 flex-1">
                <Visualization
                  result={results.current.get(fullscreenCard.id) as RunResult}
                  viz={vizs.current.get(fullscreenCard.id) ?? { type: 'table' }}
                />
              </div>
              <ResultFooter result={results.current.get(fullscreenCard.id) as RunResult} />
            </div>
          ) : null}
        </DialogContent>
      </Dialog>
    </div>
  )
}

/** « Détailler par… » : the columns of the value's table that hold categories, to break it down by. */
function DrillByMenu({
  table,
  exclude,
  onPick,
}: {
  table: string
  exclude: string
  onPick: (by: { field: string; label: string }) => void
}) {
  const { data } = useTable(table)
  // Categories first: a column with its list of values, or said to hold categories, places,
  // statuses — not a name, an e-mail or an address, as many as there are rows.
  const text = (data?.columns ?? []).filter(
    (c) =>
      c.name !== exclude &&
      c.visibility === 'normal' &&
      !c.pk &&
      !c.fk &&
      kindOfTrinoType(c.type) === 'text',
  )
  const categories = text.filter(
    (c) =>
      c.has_values ||
      ['category', 'status', 'country', 'region', 'city'].includes(c.semantic ?? ''),
  )
  const plain = text.filter(
    (c) =>
      ![
        'entity_name',
        'title',
        'description',
        'comment',
        'email',
        'url',
        'image_url',
        'avatar_url',
        'phone',
        'json',
        'address',
        'zip',
      ].includes(c.semantic ?? ''),
  )
  const columns = (categories.length ? categories : plain).slice(0, 14)
  if (!columns.length) return null
  return (
    <DropdownMenuSub>
      <DropdownMenuSubTrigger>
        <ZoomIn className="size-4" /> {$t('Détailler par…')}
      </DropdownMenuSubTrigger>
      <DropdownMenuSubContent className="max-h-80 w-56 overflow-y-auto">
        {columns.map((c) => (
          <DropdownMenuItem
            key={c.id}
            onSelect={() => onPick({ field: c.name, label: c.label || c.name })}
          >
            {c.label || c.name}
          </DropdownMenuItem>
        ))}
      </DropdownMenuSubContent>
    </DropdownMenuSub>
  )
}

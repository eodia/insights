'use client'

import type {
  LookColor,
  ResultColumn,
  TableSearch,
  VisualizationSettings,
  Visualization as Viz,
} from '@eodia/contracts'
import {
  RULE_ICON_NAMES,
  type RuleOperand,
  ruleColor,
  ruleFor,
  type ScalePalette,
  scaleColor,
} from '@eodia/contracts'
import { useVirtualizer } from '@tanstack/react-virtual'
import type { ECElementEvent } from 'echarts'
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronsDownUp,
  ChevronsUpDown,
  Copy,
  Download,
  FilterX,
  Loader2,
  Minus,
  RotateCcw,
  Search,
} from 'lucide-react'
import {
  createContext,
  Fragment,
  type MouseEvent,
  type ReactNode,
  useContext,
  useDeferredValue,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import { toast } from 'sonner'
import { copy } from '@/components/app/admin/common'
import { EChart } from '@/components/app/echart'
import { EmptyScene } from '@/components/app/empty-scene'
import { LookIcon } from '@/components/app/look'
import { PivotAxisHeader } from '@/components/app/pivot-axis'
import { PointMenu } from '@/components/app/point-menu'
import {
  type ColumnFilter,
  exportTable,
  fold,
  HeaderCell,
  keepsRow,
  Pager,
  useTableLayout,
  valueKey,
} from '@/components/app/table-parts'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { Hint } from '@/components/ui/tooltip'
import type { RunResult } from '@/lib/api'
import { appPath } from '@/lib/base-path'
import { figureFormat, formatCount, formatValue, LOOK_CLASSES, LOOK_HEX } from '@/lib/format'
import { $t, $tp, intlLocale } from '@/lib/i18n'
import { schemeColors } from '@/lib/palettes'
import {
  type PivotAxes,
  type PivotAxis,
  pivotHeads,
  pivotLines,
  pivotModel,
  pivotSlots,
} from '@/lib/pivot'
import { useColumnDescriptions } from '@/lib/queries'
import { fontReady, useChartTheme } from '@/lib/theme'
import { cn } from '@/lib/utils'
import {
  type ChartAnnotation,
  type ChartModel,
  chartOption,
  colorZones,
  OTHER_CATEGORY,
  type Result,
  roles,
  tooltipLayer,
  VIZ_LABELS,
  withAnnotations,
  withTemporalUnits,
  zoneColor,
} from '@/lib/viz'

export interface PointClick {
  readonly column: ResultColumn
  readonly value: unknown
  /** The point's other values: the series of a chart split in two, the other groupings of a row. */
  readonly also?: readonly { readonly column: ResultColumn; readonly value: unknown }[]
  readonly at: { x: number; y: number }
  /** Shift, Ctrl or ⌘ held: the value adds to (or leaves) the selection rather than replace it. */
  readonly additive: boolean
  /** A right click in a table: what the table itself does with the row, after the screen's entries. */
  readonly table?: TableActions
}

/** What a table offers on a right click: its row, its own filters, a copy, an export. */
export interface TableActions {
  /** The cell clicked — a point of a grouped row is read by its groupings, whatever the cell. */
  readonly cell: { readonly column: ResultColumn; readonly value: unknown }
  /** A row of a grouped result: the records behind it can be read. */
  readonly grouped: boolean
  readonly showRow: () => void
  readonly copyRow: () => void
  /** Only this value in the table, or every other: absent when the table filters nothing. */
  readonly filter?: (only: boolean) => void
  /** Clears the table's search and filters, when there are some. */
  readonly clear?: () => void
  /** The rows an export writes: those the search and the filters keep. */
  readonly rows: number
  readonly export: (format: 'csv' | 'xlsx') => void
}

const FADED = 0.28

/** The chart with the categories not chosen faded: bars and slices, not lines. */
function withSelection(model: ChartModel, chosen: ReadonlySet<string>): ChartModel {
  const on = (v: unknown) => chosen.has(v === null || v === undefined ? '∅' : String(v))
  const series = (
    Array.isArray(model.option.series)
      ? model.option.series
      : model.option.series
        ? [model.option.series]
        : []
  ) as Record<string, unknown>[]
  const faded = series.map((s) => {
    const data = s.data as unknown[] | undefined
    if (!Array.isArray(data)) return s
    if (s.type === 'pie' || s.type === 'funnel') {
      return {
        ...s,
        data: data.map((d) => {
          const item = d as { raw?: unknown; itemStyle?: object }
          return on(item.raw) ? item : { ...item, itemStyle: { ...item.itemStyle, opacity: FADED } }
        }),
      }
    }
    if (s.type !== 'bar' || !model.categories) return s
    return {
      ...s,
      data: data.map((d, j) => {
        if (on(model.categories?.[j])) return d
        const item =
          d !== null && typeof d === 'object' && 'value' in (d as object)
            ? (d as { value: unknown; itemStyle?: object })
            : { value: d }
        return { ...item, itemStyle: { ...item.itemStyle, opacity: FADED } }
      }),
    }
  })
  return { ...model, option: { ...model.option, series: faded as never } }
}

/** A surface that is dark whatever the page — a dark card: the charts in it are drawn for it. */
export const DarkSurface = createContext<boolean | null>(null)

/**
 * A chart whose entrance was already played: drawn at once rather than growing from zero — but
 * still moving, its bars and its numbers, to the values a filter brings.
 */
export const StillMotion = createContext(false)

/**
 * The values of the question's variables where it is shown — those typed in the editor, the
 * filters tied to them on a dashboard —, which conditional formats can compare to.
 */
export const RuleVariables = createContext<Readonly<Record<string, unknown>>>({})

/**
 * What a table can ask of the screen showing it when it holds only the first rows of its result
 * (« tronqué »): the server reads every row again — under the person's rights, as always.
 */
export interface TableRemoteApi {
  /** The rows where the text shows, among all of the result's. */
  readonly search: (search: TableSearch) => Promise<Result>
  /** The whole result as a file, written by the server — searched as the table is. */
  readonly export?: (format: 'csv' | 'xlsx', search?: TableSearch) => Promise<void>
}
export const TableRemote = createContext<TableRemoteApi | null>(null)

/** What a rule compares to in a row: another of its cells, or a variable's value. */
function operandIn(
  columns: readonly ResultColumn[],
  row: readonly unknown[] | undefined,
  variables: Readonly<Record<string, unknown>>,
): RuleOperand {
  return (ref) =>
    'variable' in ref
      ? variables[ref.variable]
      : row?.[columns.findIndex((c) => c.name === ref.column)]
}

function useDark(): boolean {
  const forced = useContext(DarkSurface)
  const [dark, setDark] = useState(false)
  useEffect(() => {
    const el = document.documentElement
    const update = () => setDark(el.classList.contains('dark'))
    update()
    const obs = new MutationObserver(update)
    obs.observe(el, { attributes: true, attributeFilter: ['class'] })
    return () => obs.disconnect()
  }, [])
  return forced ?? dark
}

const NO_SETTINGS: VisualizationSettings = {}

/** The formats chosen in the visualization's settings, over the result columns' own. */
function withColumnFormats<R extends RunResult | Result>(
  result: R,
  formats: VisualizationSettings['column_formats'],
): R {
  if (!formats || !Object.keys(formats).length || !result.columns.some((c) => formats[c.name]))
    return result
  return {
    ...result,
    columns: result.columns.map((c) =>
      formats[c.name] ? { ...c, format: { ...(c.format ?? {}), ...formats[c.name] } } : c,
    ),
  }
}

export function Visualization({
  result: given,
  viz,
  onPointClick,
  onPointMenu,
  compact = false,
  selected,
  persistKey,
  onSettingsChange,
  exportName,
  toolbarSlot,
  annotations,
}: {
  result: RunResult | Result
  viz: Viz
  /** Dates marked on a chart over time. */
  annotations?: readonly ChartAnnotation[]
  /** A table: where its search goes — a card's header —, rather than a line of its own. */
  toolbarSlot?: HTMLElement | null
  /** A table: where this browser keeps its widths and order. */
  persistKey?: string
  /** A table whose question can be changed here: its moved columns change its order. */
  onSettingsChange?: (patch: Partial<VisualizationSettings>) => void
  /** A table: the name of its exported files. */
  exportName?: string
  onPointClick?: (p: PointClick) => void
  /** A right click on a point, or on a row of a grouped table. */
  onPointMenu?: (p: PointClick) => void
  compact?: boolean
  /** Categories chosen by clicks on this chart: the others fade, still there to be added. */
  selected?: readonly string[]
}) {
  const dark = useDark()
  const chartTheme = useChartTheme()
  // Dates a SQL query left without their grain read at it — months as months, not « 00:00 ».
  const columnFormats = (viz.settings as VisualizationSettings | undefined)?.column_formats
  const result = useMemo(
    () => withColumnFormats(withTemporalUnits(given), columnFormats),
    [given, columnFormats],
  )
  // A card that chose no palette takes its theme's.
  // The same empty settings from one render to the next: a new `{}` would rebuild — and replay — the chart.
  const own = (viz.settings ?? NO_SETTINGS) as VisualizationSettings
  const settings = useMemo(
    () =>
      !own.scheme && chartTheme.scheme
        ? {
            ...own,
            scheme: chartTheme.scheme,
            ...(chartTheme.colors ? { colors: chartTheme.colors } : {}),
          }
        : own,
    [own, chartTheme.scheme, chartTheme.colors],
  )
  // A font of the chart's own is fetched first: the canvas measures its labels once.
  const textFont = settings.text_font
  const [fontsLoaded, setFontsLoaded] = useState(0)
  useEffect(() => {
    if (!textFont) return
    let live = true
    void fontReady(textFont).then(() => live && setFontsLoaded((n) => n + 1))
    return () => {
      live = false
    }
  }, [textFont])
  // The selection by its values: a new array with the same ones draws nothing anew.
  const selectedKey = JSON.stringify(selected ?? [])
  const stillMotion = useContext(StillMotion)
  const model = useMemo(() => {
    void fontsLoaded
    if (['table', 'scalar', 'trend', 'progress', 'pivot', 'map'].includes(viz.type)) return null
    const m = chartOption(viz.type, result, settings, {
      dark,
      ...(chartTheme.font ? { font: chartTheme.font } : {}),
      ...(chartTheme.still ? { animation: false } : {}),
      ...(stillMotion ? { entrance: false } : {}),
      ...(chartTheme.barFill ? { barFill: chartTheme.barFill } : {}),
      ...(chartTheme.barRadius !== undefined ? { barRadius: chartTheme.barRadius } : {}),
    })
    const chosen = m && selected?.length && m.clickColumn ? withSelection(m, new Set(selected)) : m
    return chosen && annotations?.length ? withAnnotations(chosen, annotations, dark) : chosen
  }, [
    viz.type,
    result,
    settings,
    dark,
    selectedKey,
    chartTheme.font,
    chartTheme.still,
    chartTheme.barFill,
    chartTheme.barRadius,
    fontsLoaded,
    annotations,
    stillMotion,
  ])

  if (result.rows.length === 0) {
    return (
      <div className="flex h-full min-h-0 flex-col items-center justify-center gap-1.5 p-3 text-center">
        <EmptyScene variant="no-rows" className="h-auto max-h-[62%] min-h-0 w-40" />
        <p className="text-sm font-medium text-foreground">{$t('Aucun résultat')}</p>
        {compact ? null : (
          <p className="max-w-xs text-xs text-muted-foreground">
            {$t('La requête n’a trouvé aucune ligne : un filtre est peut-être trop étroit.')}
          </p>
        )}
      </div>
    )
  }
  switch (viz.type) {
    case 'table':
      return (
        <DataTable
          result={result}
          settings={settings}
          looks={'looks' in result ? (result as RunResult).looks : undefined}
          onRowMenu={onPointMenu}
          {...(persistKey ? { persistKey } : {})}
          {...(onSettingsChange ? { onSettingsChange } : {})}
          {...(exportName ? { exportName } : {})}
          {...(toolbarSlot ? { toolbarSlot } : {})}
        />
      )
    case 'scalar':
      return <Scalar result={result} settings={settings} compact={compact} />
    case 'trend':
      return <Trend result={result} settings={settings} />
    case 'progress':
      return <Progress result={result} settings={settings} />
    case 'pivot':
      return <Pivot result={result} settings={settings} dark={dark} />
    case 'map':
      return <MapPoints result={result} dark={dark} />
  }
  if (!model) {
    return (
      <div className="flex h-full items-center justify-center p-4 text-center text-sm text-muted-foreground">
        {$t(
          'Ce résultat ne se prête pas à cette visualisation : il faut au moins une dimension et une mesure.',
        )}
      </div>
    )
  }
  if (viz.type === 'line_race')
    return <Replay option={model.option} label={$t(VIZ_LABELS.line_race)} />
  // The values a mark stands for; none for « Autres » or a forecast period, which have no rows.
  const pointOf = (e: ECElementEvent): PointClick | null => {
    const col = model.clickColumn
    if (!col) return null
    const index = e.dataIndex
    const raw = model.categories ? model.categories[index] : (e.data as { raw?: unknown })?.raw
    if (raw === OTHER_CATEGORY || (e.data as { key?: string })?.key === '__other__') return null
    if (model.forecastFrom !== undefined && index >= model.forecastFrom) return null
    const series =
      model.split && e.seriesIndex !== undefined ? model.split.values[e.seriesIndex] : undefined
    const native = e.event?.event as unknown as MouseEvent | undefined
    return {
      column: col,
      value: raw,
      ...(model.split && series !== undefined && series !== OTHER_CATEGORY
        ? { also: [{ column: model.split.column, value: series }] }
        : {}),
      at: { x: native?.clientX ?? 0, y: native?.clientY ?? 0 },
      additive: !!(native?.shiftKey || native?.ctrlKey || native?.metaKey),
    }
  }
  const handle = (to: ((p: PointClick) => void) | undefined) =>
    to && model.clickColumn
      ? (e: ECElementEvent) => {
          const p = pointOf(e)
          if (p) to(p)
        }
      : undefined
  const onClick = handle(onPointClick)
  const onContextMenu = handle(onPointMenu)
  // Beside the marks of an axis, the period under the pointer: its every series at once.
  const onAxisContextMenu =
    onPointMenu && model.clickColumn && model.categories
      ? (index: number, at: { x: number; y: number }) => {
          const value = model.categories?.[index]
          if (
            value === undefined ||
            value === OTHER_CATEGORY ||
            (model.forecastFrom !== undefined && index >= model.forecastFrom)
          )
            return
          onPointMenu({ column: model.clickColumn as ResultColumn, value, at, additive: false })
        }
      : undefined
  return (
    <EChart
      option={model.option}
      label={VIZ_LABELS[viz.type] ? $t(VIZ_LABELS[viz.type]) : viz.type}
      {...(onClick ? { onClick } : {})}
      {...(onContextMenu ? { onContextMenu } : {})}
      {...(onAxisContextMenu ? { onAxisContextMenu } : {})}
    />
  )
}

/** A race of lines plays once; the button draws it again. */
function Replay({ option, label }: { option: ChartModel['option']; label: string }) {
  const [round, setRound] = useState(0)
  return (
    <div className="relative size-full">
      <EChart key={round} option={option} label={label} />
      <button
        type="button"
        onClick={() => setRound((r) => r + 1)}
        className="absolute top-1 right-1 flex items-center gap-1 rounded-md border bg-background/80 px-2 py-1 text-[11px] text-muted-foreground backdrop-blur hover:text-foreground"
      >
        <RotateCcw className="size-3" /> {$t('Rejouer')}
      </button>
    </div>
  )
}

// ── Nombre, tendance, progression ───────────────────────────────────────────

function firstMetric(result: Result, settings: VisualizationSettings) {
  const { metrics } = roles(result, settings)
  const m = metrics[0] ?? result.columns.find((c) => c.type === 'number') ?? result.columns[0]
  return m ? { col: m, index: result.columns.indexOf(m) } : null
}

/**
 * How far a figure is from its goal: a thin bar filling up, the share reached — green once it is
 * reached (above it, or below it when lower is better), amber until then.
 */
function GoalMeter({
  value,
  settings,
  col,
  className,
}: {
  value: number
  settings: VisualizationSettings
  col: ResultColumn
  className?: string
}) {
  const goal = settings.goal
  if (goal === undefined || goal === null || goal === 0 || !Number.isFinite(value)) return null
  const lowerBetter = !!settings.invert
  const reached = lowerBetter ? value <= goal : value >= goal
  const fill = Math.max(
    0,
    Math.min(1, lowerBetter ? (value <= 0 ? 1 : goal / value) : value / goal),
  )
  const share = new Intl.NumberFormat(intlLocale(), {
    style: 'percent',
    maximumFractionDigits: 0,
  }).format(value / goal)
  return (
    <div className={cn('flex min-w-0 flex-col gap-1', className)}>
      <div className="h-1.5 overflow-hidden rounded-full bg-muted">
        <div
          className={cn(
            'viz-grow-x h-full rounded-full transition-[width] duration-500',
            reached ? 'bg-green-500' : 'bg-amber-500',
          )}
          style={{ width: `${fill * 100}%` }}
        />
      </div>
      <div className="flex min-w-0 items-baseline justify-between gap-2 text-[11px] text-muted-foreground">
        <span
          className={cn(
            'shrink-0 font-medium tabular-nums',
            reached ? 'text-green-700 dark:text-green-400' : 'text-amber-700 dark:text-amber-400',
          )}
        >
          {reached
            ? $t('Objectif atteint · {share}', { share })
            : $t('{share} de l’objectif', { share })}
        </span>
        <span className="truncate">
          {settings.goal_label || $t('Objectif')}{' '}
          {formatValue(goal, col, { compact: Math.abs(goal) >= 1e4 })}
        </span>
      </div>
    </div>
  )
}

/**
 * A number with its pictogram beside it, large: on a soft tile of its colour, in a circle, or
 * bare. Sized by the card, its height as much as its width.
 */
function Pictured({
  settings,
  color,
  center,
  children,
}: {
  settings: VisualizationSettings
  color?: string | null
  /** The pair centred, as a number alone on a page; otherwise the number takes the rest. */
  center?: boolean
  children: ReactNode
}) {
  if (!settings.icon) return children
  const hex = settings.icon_color ? LOOK_HEX[settings.icon_color] : color || 'var(--primary)'
  const style = settings.icon_style ?? 'tile'
  const plain = style === 'plain'
  return (
    <div
      className={cn(
        'flex h-full min-w-0 items-center gap-[min(16px,5cqw)]',
        settings.icon_side === 'right' && 'flex-row-reverse',
        center && 'justify-center',
      )}
      style={{ containerType: 'size' }}
    >
      <span
        className={cn(
          'flex aspect-square shrink-0 items-center justify-center',
          plain ? 'size-[min(64px,22cqw,80cqh)]' : 'size-[min(72px,24cqw,80cqh)]',
          style === 'tile' && 'rounded-[24%]',
          style === 'circle' && 'rounded-full',
        )}
        style={{
          color: hex,
          background: plain ? undefined : `color-mix(in srgb, ${hex} 14%, transparent)`,
          fontSize: plain ? 'min(52px,18cqw,64cqh)' : 'min(36px,12cqw,40cqh)',
        }}
      >
        <LookIcon
          name={settings.icon}
          className={cn(
            plain ? 'size-full' : 'size-[54%]',
            settings.icon.startsWith('img:') && !plain && 'rounded-[18%]',
          )}
        />
      </span>
      <div className={cn('h-full min-w-0', center ? 'flex-initial' : 'flex-1')}>{children}</div>
    </div>
  )
}

function Scalar({
  result,
  settings,
  compact,
}: {
  result: Result
  settings: VisualizationSettings
  compact: boolean
}) {
  const m = firstMetric(result, settings)
  const value = m ? result.rows[0]?.[m.index] : undefined
  const counted = useCountUp(value, compact)
  const variables = useContext(RuleVariables)
  if (!m) return null
  const color =
    ruleColor(
      settings.rules,
      undefined,
      value,
      operandIn(result.columns, result.rows[0], variables),
    ) ??
    zoneColor(settings, value) ??
    settings.color
  const figure = figureFormat(m.col, settings, typeof value === 'number' && Math.abs(value) >= 1e7)
  const shown = formatValue(counted, figure.col, figure.opts)
  if (compact) {
    // On a dashboard: the figure on the left, heavy; beneath it, how it compares, as a pill.
    const pastIndex = result.columns.findIndex((c) => c.compared?.of === m.col.name)
    const past = pastIndex >= 0 ? Number(result.rows[0]?.[pastIndex]) : Number.NaN
    const now = Number(value)
    const change =
      Number.isFinite(past) && past !== 0 && Number.isFinite(now)
        ? (now - past) / Math.abs(past)
        : null
    const good = change === null ? null : settings.invert ? change < 0 : change > 0
    return (
      <Pictured settings={settings} color={color}>
        <div className="@container flex h-full flex-col justify-center gap-1.5 px-1">
          <div
            className="truncate text-[min(34px,13cqw)] leading-none font-bold tracking-[-0.035em] tabular-nums"
            style={color ? { color } : undefined}
            title={formatValue(value, figure.col)}
          >
            {shown}
          </div>
          {change !== null ? (
            <div className="flex min-w-0 items-center gap-1.5 text-xs">
              <span
                className={cn(
                  'inline-flex shrink-0 items-center gap-0.5 rounded-full px-1.5 py-0.5 font-semibold',
                  change === 0
                    ? 'bg-muted text-muted-foreground'
                    : good
                      ? 'bg-green-500/12 text-green-700 dark:text-green-400'
                      : 'bg-red-500/12 text-red-700 dark:text-red-400',
                )}
              >
                {change > 0 ? (
                  <ArrowUp className="size-3" />
                ) : change < 0 ? (
                  <ArrowDown className="size-3" />
                ) : (
                  <Minus className="size-3" />
                )}
                {new Intl.NumberFormat(intlLocale(), {
                  style: 'percent',
                  maximumFractionDigits: 1,
                }).format(Math.abs(change))}
              </span>
              <span className="truncate text-muted-foreground">
                {result.columns[pastIndex]?.label ?? ''}
              </span>
            </div>
          ) : settings.caption ? (
            <div className="truncate text-xs text-muted-foreground">{settings.caption}</div>
          ) : null}
          <GoalMeter value={now} settings={settings} col={figure.col} className="mt-1" />
        </div>
      </Pictured>
    )
  }
  return (
    <Pictured settings={settings} color={color} center>
      <div className="flex h-full flex-col items-center justify-center gap-1 px-3 text-center">
        <div
          className={cn(
            'font-semibold tracking-tight tabular-nums',
            compact ? 'text-3xl' : 'text-5xl',
          )}
          style={color ? { color } : undefined}
          title={formatValue(value, figure.col)}
        >
          {formatValue(value, figure.col, figure.opts)}
        </div>
        {settings.caption ? (
          <div className="text-sm text-muted-foreground">{settings.caption}</div>
        ) : null}
        <GoalMeter
          value={Number(value)}
          settings={settings}
          col={figure.col}
          className="mt-2 w-full max-w-72"
        />
      </div>
    </Pictured>
  )
}

/**
 * A figure counting up to its value when it appears (on a dashboard): 0.9 s, slowing down at the
 * end. Still when asked for less motion, on a printed page, or for anything but a number.
 */
function useCountUp(target: unknown, enabled: boolean): unknown {
  const played = useContext(StillMotion)
  const [shown, setShown] = useState<unknown>(() =>
    enabled && !played && typeof target === 'number' && Number.isFinite(target) ? 0 : target,
  )
  const from = useRef<number | null>(null)
  useEffect(() => {
    const before = from.current
    from.current = typeof target === 'number' && Number.isFinite(target) ? target : null
    if (!enabled || typeof target !== 'number' || !Number.isFinite(target)) {
      setShown(target)
      return
    }
    // Entrance played: no count from zero again; a new value is reached from the previous one.
    const origin = played ? before : 0
    if (origin === null || origin === target) {
      setShown(target)
      return
    }
    const still =
      window.matchMedia('(prefers-reduced-motion: reduce)').matches ||
      appPath(window.location.pathname).startsWith('/print/')
    if (still) {
      setShown(target)
      return
    }
    const start = performance.now()
    const decimals = Number.isInteger(target) ? 0 : 2
    let frame = 0
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / (played ? 600 : 900))
      const eased = 1 - (1 - t) ** 3
      setShown(t === 1 ? target : Number((origin + (target - origin) * eased).toFixed(decimals)))
      if (t < 1) frame = requestAnimationFrame(step)
    }
    frame = requestAnimationFrame(step)
    return () => cancelAnimationFrame(frame)
  }, [target, enabled, played])
  return shown
}

/** A small curve of the whole series, its last point marked: where the number comes from. */
function Spark({
  values,
  kind,
  className,
}: {
  values: readonly number[]
  kind: 'area' | 'line' | 'bars'
  className?: string
}) {
  const id = useId()
  const w = 120
  const h = 40
  const pad = 3
  const finite = values.filter(Number.isFinite)
  if (finite.length < 2) return null
  const lo = Math.min(...finite)
  const hi = Math.max(...finite)
  const span = hi - lo || 1
  const x = (i: number) => pad + (i * (w - 2 * pad)) / Math.max(values.length - 1, 1)
  const y = (v: number) => h - pad - ((v - lo) / span) * (h - 2 * pad)
  if (kind === 'bars') {
    const bw = Math.max(1.5, ((w - 2 * pad) / values.length) * 0.6)
    return (
      <svg
        viewBox={`0 0 ${w} ${h}`}
        className={className}
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        {values.map((v, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: one bar per period, in order
          <rect
            key={i}
            className="viz-grow-y"
            style={{ animationDelay: `${i * 22}ms` }}
            x={x(i) - bw / 2}
            y={y(v)}
            width={bw}
            height={Math.max(1, h - pad - y(v))}
            rx={1}
            fill="currentColor"
            opacity={i === values.length - 1 ? 1 : 0.45}
          />
        ))}
      </svg>
    )
  }
  // A smooth path through the points (Catmull-Rom as Bézier curves).
  const pts = values.map((v, i) => [x(i), y(v)] as const)
  let d = `M${pts[0]?.[0]},${pts[0]?.[1]}`
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[i - 1] ?? pts[i]
    const p1 = pts[i]
    const p2 = pts[i + 1]
    const p3 = pts[i + 2] ?? p2
    if (!p0 || !p1 || !p2 || !p3) continue
    d += ` C${p1[0] + (p2[0] - p0[0]) / 6},${p1[1] + (p2[1] - p0[1]) / 6} ${p2[0] - (p3[0] - p1[0]) / 6},${p2[1] - (p3[1] - p1[1]) / 6} ${p2[0]},${p2[1]}`
  }
  const last = pts[pts.length - 1] as readonly [number, number]
  return (
    <svg viewBox={`0 0 ${w} ${h}`} className={cn('viz-wipe', className)} aria-hidden="true">
      {kind === 'area' ? (
        <>
          <defs>
            <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0" stopColor="currentColor" stopOpacity="0.28" />
              <stop offset="1" stopColor="currentColor" stopOpacity="0" />
            </linearGradient>
          </defs>
          <path
            className="viz-fade"
            d={`${d} L${last[0]},${h} L${pts[0]?.[0]},${h} Z`}
            fill={`url(#${id})`}
          />
        </>
      ) : null}
      <path
        d={d}
        fill="none"
        stroke="currentColor"
        strokeWidth={1.75}
        strokeLinecap="round"
        strokeLinejoin="round"
        vectorEffect="non-scaling-stroke"
      />
      <circle className="viz-fade" cx={last[0]} cy={last[1]} r={2.5} fill="currentColor" />
    </svg>
  )
}

function Trend({ result, settings }: { result: Result; settings: VisualizationSettings }) {
  const { dims } = roles(result, settings)
  const m = firstMetric(result, settings)
  const rows = result.rows
  const last = m ? Number(rows[rows.length - 1]?.[m.index]) : Number.NaN
  const lastShown = Number(useCountUp(last, true))
  if (!m || result.rows.length === 0) return null
  const prev = rows.length > 1 ? Number(rows[rows.length - 2]?.[m.index]) : null
  const change = prev !== null && prev !== 0 ? (last - prev) / Math.abs(prev) : null
  const good = change === null ? null : settings.invert ? change < 0 : change > 0
  const d = dims[0]
  const period = d ? formatValue(rows[rows.length - 1]?.[result.columns.indexOf(d)], d) : ''
  const prevPeriod =
    d && rows.length > 1 ? formatValue(rows[rows.length - 2]?.[result.columns.indexOf(d)], d) : ''
  const kind = settings.spark ?? 'area'
  const series = rows.slice(-36).map((r) => Number(r[m.index]))
  const tone =
    change === null || change === 0
      ? 'text-primary'
      : good
        ? 'text-green-600 dark:text-green-500'
        : 'text-red-600 dark:text-red-500'
  const spark = kind !== 'none' && series.length >= 2
  const delta =
    change !== null ? (
      <div className="flex flex-wrap items-center gap-x-1 text-sm">
        <span
          className={cn(
            'flex items-center gap-0.5 font-medium',
            change === 0 ? 'text-muted-foreground' : tone,
          )}
        >
          {change > 0 ? (
            <ArrowUp className="size-3.5" />
          ) : change < 0 ? (
            <ArrowDown className="size-3.5" />
          ) : (
            <Minus className="size-3.5" />
          )}
          {new Intl.NumberFormat(intlLocale(), {
            style: 'percent',
            maximumFractionDigits: 1,
          }).format(Math.abs(change))}
        </span>
        <span className="text-muted-foreground">
          {$t('vs {period} · {value}', {
            period: prevPeriod,
            value: formatValue(prev, m.col, { compact: true }),
          })}
        </span>
      </div>
    ) : null
  if (!spark) {
    return (
      <Pictured settings={settings}>
        <div className="@container flex h-full flex-col justify-center gap-1.5 px-1">
          <div className="truncate text-[min(34px,13cqw)] leading-none font-bold tracking-[-0.035em] tabular-nums">
            {formatValue(lastShown, m.col, { compact: Math.abs(last) >= 1e6 })}
          </div>
          {delta}
          {period ? <div className="text-xs text-muted-foreground">{period}</div> : null}
          <GoalMeter value={last} settings={settings} col={m.col} className="mt-1" />
        </div>
      </Pictured>
    )
  }
  // The number on the left, its curve on the right, the change beneath — a key-figure card.
  return (
    <Pictured settings={settings}>
      <div className="@container flex h-full flex-col justify-center gap-1 px-1">
        <div className="flex items-center justify-between gap-3">
          <div className="min-w-0 truncate text-2xl font-bold tracking-[-0.03em] tabular-nums @[16rem]:text-[32px]">
            {formatValue(lastShown, m.col, { compact: Math.abs(last) >= 1e4 })}
          </div>
          <Spark values={series} kind={kind} className={cn('h-10 w-2/5 max-w-40 shrink-0', tone)} />
        </div>
        {change !== null ? (
          <div className="flex min-w-0 items-center gap-1 text-xs">
            <span
              className={cn(
                'inline-flex shrink-0 items-center gap-0.5 rounded-full px-1.5 py-0.5 font-semibold',
                change === 0
                  ? 'bg-muted text-muted-foreground'
                  : good
                    ? 'bg-green-500/12 text-green-700 dark:text-green-400'
                    : 'bg-red-500/12 text-red-700 dark:text-red-400',
              )}
            >
              {change > 0 ? (
                <ArrowUp className="size-3" />
              ) : change < 0 ? (
                <ArrowDown className="size-3" />
              ) : (
                <Minus className="size-3" />
              )}
              {new Intl.NumberFormat(intlLocale(), {
                style: 'percent',
                maximumFractionDigits: 1,
              }).format(Math.abs(change))}
            </span>
            <span className="truncate text-muted-foreground">
              {$t('vs {period}', { period: prevPeriod })}
            </span>
          </div>
        ) : period ? (
          <div className="text-xs text-muted-foreground">{period}</div>
        ) : null}
        <GoalMeter value={last} settings={settings} col={m.col} className="mt-1" />
      </div>
    </Pictured>
  )
}

/**
 * The colour a figure's value takes — its rule's, else its zone's — that tints its card on a
 * dashboard when asked (`card_tint`): a number, a progress bar, a gauge.
 */
export function cardTint(
  type: string,
  result: Result,
  settings: VisualizationSettings,
  variables: Readonly<Record<string, unknown>> = {},
): string | null {
  if (!settings.card_tint || !['scalar', 'progress', 'gauge'].includes(type)) return null
  const m = firstMetric(result, settings)
  const value = m ? result.rows[0]?.[m.index] : undefined
  if (value === undefined) return null
  return (
    (type === 'scalar'
      ? ruleColor(
          settings.rules,
          undefined,
          value,
          operandIn(result.columns, result.rows[0], variables),
        )
      : null) ??
    zoneColor(settings, value) ??
    null
  )
}

/** A progress bar's range: from its minimum (0) to its maximum — else its goal, else 100. */
function progressRange(settings: VisualizationSettings): [number, number] {
  const min = settings.min ?? 0
  const max = settings.max ?? settings.goal ?? 100
  return max > min ? [min, max] : [min, min + 1]
}

function Progress({ result, settings }: { result: Result; settings: VisualizationSettings }) {
  const m = firstMetric(result, settings)
  if (!m) return null
  const value = Number(result.rows[0]?.[m.index]) || 0
  const [min, max] = progressRange(settings)
  const at = (v: number) => Math.max(0, Math.min(1, (v - min) / (max - min)))
  const goal = settings.goal ?? null
  const lowerBetter = !!settings.invert
  const reached = goal === null ? at(value) >= 1 : lowerBetter ? value <= goal : value >= goal
  const figure = figureFormat(m.col, settings, true)
  const fmt = (v: number) => formatValue(v, figure.col, figure.opts)
  const zone = zoneColor(settings, value)
  const color = zone ?? settings.color ?? (reached ? '#0ca30c' : 'var(--primary)')
  const percent = new Intl.NumberFormat(intlLocale(), {
    style: 'percent',
    maximumFractionDigits: 0,
  })
  // A goal off the scale has no place on it: its share alone says it.
  const goalAt = goal === null || goal < min || goal > max ? null : at(goal)
  // The goal's name kept inside the card: from its left edge, centred on it, or to its right edge.
  const goalAlign =
    goalAt === null ? null : goalAt < 0.15 ? 'start' : goalAt > 0.85 ? 'end' : 'center'
  const zones = colorZones(settings)
  return (
    <div className="@container flex h-full flex-col justify-center gap-2 px-5">
      <div className="flex items-baseline justify-between gap-3">
        <span
          className="min-w-0 truncate text-[min(30px,12cqw)] leading-tight font-semibold tracking-[-0.03em] tabular-nums"
          style={zone ? { color: zone } : undefined}
        >
          {fmt(value)}
        </span>
        <span className="hidden shrink-0 text-xs text-muted-foreground tabular-nums @[15rem]:inline">
          {goal !== null && goal !== 0
            ? reached
              ? $t('Objectif atteint · {share}', { share: percent.format(value / goal) })
              : $t('{share} de l’objectif', { share: percent.format(value / goal) })
            : percent.format(at(value))}
        </span>
      </div>
      <div className={cn('relative', goalAt !== null && 'mt-5')}>
        <div className="relative h-3 overflow-hidden rounded-full bg-muted">
          {zones.length > 1
            ? // The zones, faintly, behind the bar: where the value would change colour.
              zones.map((z, i) => {
                const from = i === 0 ? 0 : at(zones[i - 1]?.to ?? min)
                const to = z.to === null ? 1 : at(z.to)
                return to > from ? (
                  <span
                    key={i}
                    className="absolute inset-y-0"
                    style={{
                      left: `${from * 100}%`,
                      width: `${(to - from) * 100}%`,
                      background: `color-mix(in srgb, ${z.color} 18%, transparent)`,
                    }}
                  />
                ) : null
              })
            : null}
          <div
            className="viz-grow-x relative h-full rounded-full transition-all"
            style={{ width: `${at(value) * 100}%`, background: color }}
          />
        </div>
        {goalAt !== null && goal !== null ? (
          <div
            className="pointer-events-none absolute -top-5 bottom-[-4px] flex flex-col"
            style={{ left: `${goalAt * 100}%` }}
          >
            <span
              className={cn(
                'absolute -top-0.5 text-[11px] font-medium whitespace-nowrap text-foreground/80 tabular-nums',
                goalAlign === 'start' && 'left-0',
                goalAlign === 'center' && '-translate-x-1/2',
                goalAlign === 'end' && 'right-0',
              )}
            >
              {settings.goal_label || $t('Objectif')} {fmt(goal)}
            </span>
            <span className="absolute top-4 bottom-0 w-0.5 -translate-x-1/2 rounded-full bg-foreground/70 ring-2 ring-card" />
          </div>
        ) : null}
      </div>
      <div className="flex justify-between text-[11px] text-muted-foreground tabular-nums">
        <span>{fmt(min)}</span>
        <span>{fmt(max)}</span>
      </div>
    </div>
  )
}

function MapPoints({ result, dark }: { result: Result; dark: boolean }) {
  const lat = result.columns.findIndex((c) => c.semantic === 'latitude')
  const lon = result.columns.findIndex((c) => c.semantic === 'longitude')
  const option = useMemo(
    () => ({
      grid: { left: 8, right: 8, top: 8, bottom: 8, containLabel: true },
      tooltip: { trigger: 'item' as const, appendTo: tooltipLayer },
      xAxis: {
        type: 'value' as const,
        scale: true,
        axisLabel: { show: false },
        splitLine: { lineStyle: { color: dark ? '#27272a' : '#f1f1f3' } },
      },
      yAxis: {
        type: 'value' as const,
        scale: true,
        axisLabel: { show: false },
        splitLine: { lineStyle: { color: dark ? '#27272a' : '#f1f1f3' } },
      },
      series: [
        {
          type: 'scatter' as const,
          symbolSize: 6,
          itemStyle: { color: dark ? '#3987e5' : '#2a78d6', opacity: 0.6 },
          data: result.rows.map((r) => [Number(r[lon]), Number(r[lat])]),
        },
      ],
    }),
    [result, lat, lon, dark],
  )
  return <EChart option={option} label={$t('Carte')} />
}

// ── Tableau ─────────────────────────────────────────────────────────────────

type Looks = RunResult['looks']

export function ValueCell({
  value,
  col,
  looks,
}: {
  value: unknown
  col: ResultColumn
  looks?: Looks
}) {
  if (value === null || value === undefined)
    return <span className="text-muted-foreground/50">—</span>
  const look = col.source?.column
    ? looks?.[col.source.column]?.find((l) => l.value === String(value))
    : undefined
  if (look && (look.color || look.icon || look.label)) {
    return (
      <span
        className={cn(
          'inline-flex h-6 items-center gap-1 rounded-md px-2 text-xs font-medium',
          LOOK_CLASSES[(look.color as LookColor) ?? 'gray'],
        )}
      >
        {look.icon ? <LookIcon name={look.icon} className="size-3" /> : null}
        {look.label || String(value)}
      </span>
    )
  }
  if (col.semantic === 'image_url' || col.semantic === 'avatar_url') {
    // biome-ignore lint/performance/noImgElement: arbitrary remote images from the data
    return (
      <img
        src={String(value)}
        alt=""
        className={cn(
          'size-7 object-cover',
          col.semantic === 'avatar_url' ? 'rounded-full' : 'rounded',
        )}
        loading="lazy"
      />
    )
  }
  if (col.semantic === 'url') {
    return (
      <a
        href={String(value)}
        target="_blank"
        rel="noreferrer"
        className="text-primary hover:underline"
      >
        {String(value)}
      </a>
    )
  }
  if (col.semantic === 'email') {
    return <span className="text-foreground">{String(value)}</span>
  }
  return <>{formatValue(value, col)}</>
}

const ALIGN_CLASS = { left: 'text-left', center: 'text-center', right: 'text-right' } as const

/** A rule's pictogram, before the value of a cell, in the rule's colour. */
function RuleGlyph({ icon, color }: { icon: string; color: string }) {
  return (
    <span className="mr-1 inline-flex align-[-0.15em]" style={{ color }} aria-hidden="true">
      <LookIcon name={RULE_ICON_NAMES[icon] ?? icon} className="size-3.5" />
    </span>
  )
}

export function DataTable({
  result,
  settings = {},
  looks,
  className,
  onCellClick,
  onRowMenu,
  persistKey,
  onSettingsChange,
  exportName,
  toolbarSlot,
}: {
  result: Result
  settings?: VisualizationSettings
  looks?: Looks
  className?: string
  onCellClick?: (col: ResultColumn, value: unknown, at: { x: number; y: number }) => void
  /**
   * A right click on a cell, for the screen to add its own entries: a row of a grouped result is
   * read by its groupings, the one clicked first. Without it, the table opens its menu itself.
   */
  onRowMenu?: (p: PointClick) => void
  /** Where this browser keeps the table's widths and order (a question, a card); none: forgotten. */
  persistKey?: string
  /** The question's settings, when they can be changed here: a column moved changes its order. */
  onSettingsChange?: (patch: Partial<VisualizationSettings>) => void
  /** The name its exported files take. */
  exportName?: string
  /** Where its search goes, a card's header, rather than a line above the table. */
  toolbarSlot?: HTMLElement | null
}) {
  const variables = useContext(RuleVariables)
  const remote = useContext(TableRemote)
  const parent = useRef<HTMLDivElement>(null)
  const [sort, setSort] = useState<{ index: number; desc: boolean } | null>(null)
  const [search, setSearch] = useState('')
  const deferredSearch = useDeferredValue(search)
  const [filters, setFilters] = useState<Record<string, ColumnFilter>>({})
  const [page, setPage] = useState(0)
  // The search kept to one column: quicker, and more precise.
  const [pinned, setPinned] = useState<string | null>(null)
  const { layout, setWidth, setOrder, reset, custom } = useTableLayout(persistKey)
  const toolbar = settings.table_toolbar !== false
  const label = (c: ResultColumn) => settings.column_labels?.[c.name] || c.label
  const alignOf = (c: ResultColumn) =>
    settings.column_align?.[c.name] ?? (c.type === 'number' && !c.unit ? 'right' : 'left')

  const columns = useMemo(() => {
    const visible = result.columns.map((c, i) => ({ c, i })).filter(({ c }) => !c.hidden)
    const chosen = settings.columns?.length
      ? settings.columns
          .map((n) => visible.find((v) => v.c.name === n))
          .filter((v): v is { c: ResultColumn; i: number } => !!v)
      : visible
    // The order this browser gave, where the question's own cannot be changed from here.
    if (onSettingsChange || !layout.order) return chosen
    const at = new Map(layout.order.map((n, k) => [n, k]))
    return [...chosen].sort(
      (a, b) =>
        (at.get(a.c.name) ?? Number.MAX_SAFE_INTEGER) -
        (at.get(b.c.name) ?? Number.MAX_SAFE_INTEGER),
    )
  }, [result.columns, settings.columns, layout.order, onSettingsChange])

  // Searched by the server when the table holds only the first rows: every row, not those loaded.
  const truncated = (result as Partial<RunResult>).truncated === true
  const needle = deferredSearch.trim()
  const searchable = columns.filter(
    ({ c }) => c.type !== 'json' && !c.compared && (!pinned || c.name === pinned),
  )
  const wide: TableSearch | null =
    remote && truncated && needle && searchable.length
      ? { text: needle, columns: searchable.map(({ c }) => c.name) }
      : null
  const wideKey = wide ? JSON.stringify(wide) : ''
  const [found, setFound] = useState<{ key: string; result: Result } | null>(null)
  const [seeking, setSeeking] = useState(false)
  // biome-ignore lint/correctness/useExhaustiveDependencies: the search follows its key
  useEffect(() => {
    if (!wide || !remote) {
      setFound(null)
      setSeeking(false)
      return
    }
    let live = true
    setSeeking(true)
    // A pause in the typing first: not one query per letter.
    const timer = setTimeout(() => {
      remote
        .search(wide)
        .then((r) => live && setFound({ key: wideKey, result: r }))
        .catch(
          (err) =>
            live && (toast.error(err instanceof Error ? err.message : String(err)), setFound(null)),
        )
        .finally(() => live && setSeeking(false))
    }, 350)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [wideKey])
  // A column gone from the result (the question changed): the search goes back to all of them.
  useEffect(() => {
    if (pinned && !columns.some(({ c }) => c.name === pinned)) setPinned(null)
  }, [columns, pinned])
  const searchedAll =
    found !== null && found.key === wideKey && found.result.columns.length === result.columns.length
      ? found.result
      : null

  const moveColumn = (dragged: string, before: string) => {
    const names = columns.map(({ c }) => c.name).filter((n) => n !== dragged)
    names.splice(names.indexOf(before), 0, dragged)
    if (onSettingsChange) onSettingsChange({ columns: names })
    else setOrder(names)
  }

  const rows = useMemo(() => {
    let list: readonly (readonly unknown[])[] = searchedAll?.rows ?? result.rows
    const active = Object.entries(filters)
    if (active.length) {
      const at = active
        .map(([name, f]) => ({ f, i: result.columns.findIndex((c) => c.name === name) }))
        .filter((x) => x.i >= 0)
      list = list.filter((r) =>
        at.every(({ f, i }) => keepsRow(f, r[i], result.columns[i] as ResultColumn)),
      )
    }
    // The server's rows hold the text already; the loaded ones are searched here, as they show.
    const q = searchedAll ? '' : fold(deferredSearch.trim())
    const within = pinned ? columns.filter(({ c }) => c.name === pinned) : columns
    if (q)
      list = list.filter((r) => within.some(({ c, i }) => fold(formatValue(r[i], c)).includes(q)))
    if (sort) {
      list = [...list].sort((a, b) => {
        const x = a[sort.index]
        const y = b[sort.index]
        if (x === y) return 0
        if (x === null || x === undefined) return 1
        if (y === null || y === undefined) return -1
        const cmp =
          typeof x === 'number' && typeof y === 'number'
            ? x - y
            : String(x).localeCompare(String(y), intlLocale(), { numeric: true })
        return sort.desc ? -cmp : cmp
      })
    }
    return list
  }, [result.rows, result.columns, filters, deferredSearch, columns, sort, searchedAll, pinned])
  // A new filter, search or order starts back at the first page.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the page follows the rows
  useEffect(() => setPage(0), [rows])

  const paged = settings.pagination !== 'scroll'
  const pageSize = Math.max(10, Math.min(settings.page_size ?? 100, 5000))
  const pages = paged ? Math.max(1, Math.ceil(rows.length / pageSize)) : 1
  const current = Math.min(page, pages - 1)
  const shown = paged ? rows.slice(current * pageSize, (current + 1) * pageSize) : rows
  const offset = paged ? current * pageSize : 0

  const descriptions = useColumnDescriptions(result.columns)
  // A colour scale: each column's smallest and largest value.
  const scales = useMemo(() => {
    const out = new Map<number, { palette: ScalePalette; min: number; max: number }>()
    for (const sc of settings.cell_scales ?? []) {
      const i = result.columns.findIndex((c) => c.name === sc.column)
      if (i < 0) continue
      const nums = result.rows.map((r) => Number(r[i])).filter((n) => Number.isFinite(n))
      if (nums.length)
        out.set(i, { palette: sc.palette, min: Math.min(...nums), max: Math.max(...nums) })
    }
    return out
  }, [settings.cell_scales, result])
  const maxes = useMemo(() => {
    const out = new Map<number, number>()
    for (const name of settings.cell_bars ?? []) {
      const i = result.columns.findIndex((c) => c.name === name)
      if (i >= 0) out.set(i, Math.max(...result.rows.map((r) => Math.abs(Number(r[i]) || 0)), 1))
    }
    return out
  }, [result, settings.cell_bars])
  const totals = useMemo(() => {
    if (!settings.totals_row) return null
    return columns.map(({ c, i }) =>
      c.type === 'number' && !c.unit ? rows.reduce((s, r) => s + (Number(r[i]) || 0), 0) : null,
    )
  }, [settings.totals_row, columns, rows])
  const groupings = useMemo(
    () => result.columns.map((c, i) => ({ c, i })).filter(({ c }) => c.role === 'dimension'),
    [result.columns],
  )
  const density = settings.density ?? 'normal'
  const rowHeight = density === 'compact' ? 30 : density === 'comfortable' ? 44 : 36
  const wrap = settings.wrap_text === true
  const virtualizer = useVirtualizer({
    count: shown.length,
    getScrollElement: () => parent.current,
    estimateSize: () => rowHeight,
    overscan: 12,
  })
  const filtered = Object.keys(filters).length > 0 || deferredSearch.trim() !== ''
  const exported = columns.map(({ c, i }) => ({ col: c, label: label(c), index: i }))
  const freeze = settings.freeze_first === true
  const [menu, setMenu] = useState<PointClick | null>(null)
  const [detail, setDetail] = useState<readonly unknown[] | null>(null)
  // Every row of the result when the table holds only the first ones: the server writes it.
  const exportRows = (format: 'csv' | 'xlsx') =>
    void (
      remote?.export && truncated
        ? remote.export(format, wide ?? undefined)
        : exportTable(format, exportName ?? '', exported, rows)
    ).catch(exportFailed)
  const rowText = (row: readonly unknown[]) =>
    `${columns.map(({ c }) => label(c)).join('\t')}\n${columns.map(({ c, i }) => formatValue(row[i], c)).join('\t')}`

  const openMenu = (e: MouseEvent, row: readonly unknown[], c: ResultColumn, i: number) => {
    e.preventDefault()
    const first = groupings.find((g) => g.c === c) ?? groupings[0]
    const key = valueKey(row[i])
    const point: PointClick = {
      ...(first
        ? {
            column: first.c,
            value: row[first.i],
            also: groupings
              .filter((g) => g !== first)
              .map((g) => ({ column: g.c, value: row[g.i] })),
          }
        : { column: c, value: row[i] }),
      at: { x: e.clientX, y: e.clientY },
      additive: false,
      table: {
        cell: { column: c, value: row[i] },
        grouped: !!first,
        showRow: () => setDetail(row),
        copyRow: () => void copy(rowText(row)),
        ...(toolbar
          ? {
              filter: (only: boolean) =>
                setFilters((x) => {
                  const prev = x[c.name]?.values
                  const all = [...new Set(result.rows.map((r) => valueKey(r[i])))]
                  const values = only
                    ? [key]
                    : all.filter((k) => k !== key && (!prev || prev.includes(k)))
                  return { ...x, [c.name]: { values } }
                }),
            }
          : {}),
        ...(filtered
          ? {
              clear: () => {
                setFilters({})
                setSearch('')
              },
            }
          : {}),
        rows: rows.length,
        export: exportRows,
      },
    }
    if (onRowMenu) onRowMenu(point)
    else setMenu(point)
  }

  const pinnedLabel = pinned
    ? columns.find(({ c }) => c.name === pinned)
      ? label((columns.find(({ c }) => c.name === pinned) as { c: ResultColumn }).c)
      : null
    : null
  const tools = toolbar ? (
    <>
      <div
        className={cn(
          'table-search relative flex items-center',
          toolbarSlot ? 'w-52 min-w-28 shrink' : 'w-72 min-w-48 max-w-full',
        )}
      >
        {seeking ? (
          <Loader2 className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 animate-spin text-primary" />
        ) : (
          <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" />
        )}
        <Input
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder={
            pinnedLabel
              ? $t('Rechercher dans « {column} »', { column: pinnedLabel })
              : $t('Rechercher…')
          }
          className="h-7 pr-24 pl-7 text-xs"
          aria-label={$t('Rechercher dans la table')}
        />
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              className={cn(
                'absolute top-1/2 right-1 inline-flex h-5 max-w-[5.5rem] -translate-y-1/2 items-center gap-0.5 rounded px-1.5 text-[11px] hover:bg-accent',
                pinned ? 'bg-primary/10 font-medium text-primary' : 'text-muted-foreground',
              )}
              aria-label={$t('Colonne où chercher')}
            >
              <span className="truncate">{pinnedLabel ?? $t('Partout')}</span>
              <ChevronDown className="size-3 shrink-0" />
            </button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="max-h-80 w-56">
            <DropdownMenuLabel>{$t('Chercher dans')}</DropdownMenuLabel>
            <DropdownMenuItem onSelect={() => setPinned(null)}>
              <span className="flex-1">{$t('Toutes les colonnes')}</span>
              {pinned ? null : <Check className="size-3.5 text-primary" />}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            {columns
              .filter(({ c }) => c.type !== 'json' && !c.compared)
              .map(({ c }) => (
                <DropdownMenuItem key={c.name} onSelect={() => setPinned(c.name)}>
                  <span className="min-w-0 flex-1 truncate">{label(c)}</span>
                  {pinned === c.name ? <Check className="size-3.5 text-primary" /> : null}
                </DropdownMenuItem>
              ))}
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
      {filtered ? (
        <>
          <span className="shrink-0 text-xs whitespace-nowrap text-muted-foreground tabular-nums">
            {searchedAll
              ? (searchedAll as Partial<RunResult>).truncated
                ? $t('{count} premières trouvées dans tout le résultat', {
                    count: formatCount(rows.length),
                  })
                : $t('{count} trouvées dans tout le résultat', { count: formatCount(rows.length) })
              : $t('{kept} sur {all}', {
                  kept: formatCount(rows.length),
                  all: formatCount(result.rows.length),
                })}
          </span>
          {toolbarSlot ? (
            <Hint label={$t('Effacer les filtres')}>
              <button
                type="button"
                onClick={() => {
                  setFilters({})
                  setSearch('')
                }}
                className="rounded p-1 text-primary hover:bg-accent"
                aria-label={$t('Effacer les filtres')}
              >
                <FilterX className="size-3.5" />
              </button>
            </Hint>
          ) : (
            <button
              type="button"
              onClick={() => {
                setFilters({})
                setSearch('')
              }}
              className="text-xs whitespace-nowrap text-primary hover:underline"
            >
              {$t('Effacer les filtres')}
            </button>
          )}
        </>
      ) : null}
      {toolbarSlot ? null : <span className="flex-1" />}
      {/* The rows as a file: all of them, read again by the server, when the table holds only the first. */}
      <DropdownMenu>
        <Hint
          label={
            truncated && remote?.export
              ? $t('Exporter tout le résultat')
              : $t('Exporter le tableau')
          }
        >
          <DropdownMenuTrigger asChild>
            <button
              type="button"
              className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
              aria-label={$t('Exporter')}
            >
              <Download className="size-3.5" />
            </button>
          </DropdownMenuTrigger>
        </Hint>
        <DropdownMenuContent align="end" className="w-60">
          <DropdownMenuLabel className="font-normal">
            {truncated && remote?.export
              ? wide
                ? $t('Toutes les lignes trouvées, lues à nouveau (100 000 au plus)')
                : $t('Tout le résultat, lu à nouveau (100 000 lignes au plus)')
              : $t('Les lignes du tableau, filtres et tri compris')}
          </DropdownMenuLabel>
          <DropdownMenuItem onSelect={() => exportRows('csv')}>{$t('CSV')}</DropdownMenuItem>
          <DropdownMenuItem onSelect={() => exportRows('xlsx')}>
            {$t('Excel (XLSX)')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {custom && !onSettingsChange ? (
        <Hint label={$t('Largeurs et ordre des colonnes d’origine')}>
          <button
            type="button"
            onClick={reset}
            className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
            aria-label={$t('Réinitialiser la mise en page')}
          >
            <RotateCcw className="size-3.5" />
          </button>
        </Hint>
      ) : null}
    </>
  ) : null

  return (
    <div className={cn('flex h-full min-h-0 flex-col text-sm', className)}>
      {/* Narrow, it goes on two lines rather than running under what is beside it. */}
      {tools && toolbarSlot ? (
        createPortal(tools, toolbarSlot)
      ) : tools ? (
        <div className="flex shrink-0 flex-wrap items-center gap-x-2 gap-y-1 px-1 pb-1.5">
          {tools}
        </div>
      ) : null}
      <div ref={parent} className="relative min-h-0 flex-1 overflow-auto">
        <table className="w-max min-w-full border-separate border-spacing-0">
          <thead className="sticky top-0 z-10 bg-[var(--theme-card,var(--background))]">
            <tr>
              {settings.row_numbers ? (
                <th className="w-10 border-b px-3 py-2 text-right text-xs font-medium text-muted-foreground">
                  #
                </th>
              ) : null}
              {columns.map(({ c, i }, k) => (
                <HeaderCell
                  key={c.name}
                  col={c}
                  label={label(c)}
                  numeric={c.type === 'number' && !c.unit}
                  align={alignOf(c)}
                  sort={sort?.index === i ? (sort.desc ? 'desc' : 'asc') : null}
                  onSort={() =>
                    setSort((s) =>
                      s?.index === i
                        ? s.desc
                          ? null
                          : { index: i, desc: true }
                        : { index: i, desc: false },
                    )
                  }
                  width={layout.widths[c.name]}
                  onWidth={(w) => setWidth(c.name, w)}
                  onDrop={(dragged) => moveColumn(dragged, c.name)}
                  values={result.rows.map((r) => r[i])}
                  filter={filters[c.name]}
                  onFilter={(f) =>
                    setFilters((x) => {
                      const next = { ...x }
                      if (f) next[c.name] = f
                      else delete next[c.name]
                      return next
                    })
                  }
                  sticky={freeze && k === 0}
                  filters={toolbar}
                  description={descriptions.get(c.name)}
                />
              ))}
            </tr>
          </thead>
          <tbody>
            {virtualizer.getVirtualItems().length > 0 ? (
              <tr style={{ height: virtualizer.getVirtualItems()[0]?.start ?? 0 }} />
            ) : null}
            {virtualizer.getVirtualItems().map((v) => {
              const row = shown[v.index] as readonly unknown[]
              const operand = operandIn(result.columns, row, variables)
              const rowColor = (settings.rules ?? [])
                .filter((r) => r.row)
                .map((r) =>
                  ruleColor(
                    [r],
                    r.column,
                    row[result.columns.findIndex((c) => c.name === r.column)],
                    operand,
                  ),
                )
                .find(Boolean)
              const stripe = settings.zebra && (offset + v.index) % 2 === 1
              return (
                <tr
                  key={v.key}
                  data-index={v.index}
                  ref={wrap ? virtualizer.measureElement : undefined}
                  style={{
                    ...(wrap ? { minHeight: rowHeight } : { height: rowHeight }),
                    ...(rowColor ? { background: `${rowColor}1f` } : {}),
                  }}
                  className={cn('hover:bg-muted/50', stripe && 'bg-muted/30')}
                >
                  {settings.row_numbers ? (
                    <td className="border-b px-3 text-right text-xs text-muted-foreground tabular-nums">
                      {offset + v.index + 1}
                    </td>
                  ) : null}
                  {columns.map(({ c, i }, k) => {
                    const value = row[i]
                    const numeric = c.type === 'number' && !c.unit
                    const align = alignOf(c)
                    const rule = ruleFor(settings.rules, c.name, value, operand)
                    const scale = scales.get(i)
                    const scaled =
                      scale && typeof value === 'number'
                        ? scaleColor(
                            scale.palette,
                            scale.max === scale.min
                              ? 0.5
                              : (value - scale.min) / (scale.max - scale.min),
                          )
                        : null
                    const fill = rule?.style === 'fill' ? rule.color : scaled
                    const color = rule && rule.style !== 'fill' ? rule.color : null
                    const max = maxes.get(i)
                    const width = layout.widths[c.name]
                    return (
                      <td
                        key={c.name}
                        onClick={
                          onCellClick
                            ? (e) => onCellClick(c, value, { x: e.clientX, y: e.clientY })
                            : undefined
                        }
                        onContextMenu={(e) => openMenu(e, row, c, i)}
                        className={cn(
                          'border-b px-3',
                          wrap
                            ? 'py-1.5 break-words whitespace-normal'
                            : 'truncate whitespace-nowrap',
                          !width && 'max-w-[420px]',
                          numeric && 'tabular-nums',
                          ALIGN_CLASS[align],
                          onCellClick && 'cursor-pointer',
                          freeze &&
                            k === 0 &&
                            'sticky left-0 z-[1] bg-[var(--theme-card,var(--background))]',
                        )}
                        style={{
                          ...(width ? { width, minWidth: width, maxWidth: width } : {}),
                          ...(color ? { color, fontWeight: 600 } : {}),
                          ...(fill ? { background: `${fill}33`, fontWeight: 500 } : {}),
                        }}
                      >
                        {rule?.icon ? <RuleGlyph icon={rule.icon} color={rule.color} /> : null}
                        {max !== undefined && typeof value === 'number' ? (
                          <span
                            className={cn(
                              'relative inline-flex w-full min-w-[120px] items-center',
                              align === 'left'
                                ? 'justify-start'
                                : align === 'center'
                                  ? 'justify-center'
                                  : 'justify-end',
                            )}
                          >
                            <span
                              className="viz-grow-x absolute inset-y-1 left-0 rounded-sm bg-primary/15"
                              style={{ width: `${(Math.abs(value) / max) * 100}%` }}
                            />
                            <span className="relative">{formatValue(value, c)}</span>
                          </span>
                        ) : (
                          <ValueCell value={value} col={c} looks={looks} />
                        )}
                      </td>
                    )
                  })}
                </tr>
              )
            })}
            {virtualizer.getVirtualItems().length > 0 ? (
              <tr
                style={{
                  height:
                    virtualizer.getTotalSize() - (virtualizer.getVirtualItems().at(-1)?.end ?? 0),
                }}
              />
            ) : null}
            {shown.length === 0 && result.rows.length > 0 ? (
              <tr>
                <td
                  colSpan={columns.length + (settings.row_numbers ? 1 : 0)}
                  className="px-3 py-6 text-center text-xs text-muted-foreground"
                >
                  {$t('Aucune ligne ne correspond à la recherche ou aux filtres.')}
                </td>
              </tr>
            ) : null}
          </tbody>
          {totals ? (
            <tfoot className="sticky bottom-0 z-10 bg-[var(--theme-card,var(--background))]">
              <tr>
                {settings.row_numbers ? <td className="border-t" /> : null}
                {columns.map(({ c }, k) => (
                  <td
                    key={c.name}
                    className={cn(
                      'border-t px-3 py-1.5 font-semibold whitespace-nowrap',
                      totals[k] !== null && 'tabular-nums',
                      ALIGN_CLASS[
                        totals[k] !== null || settings.column_align?.[c.name] ? alignOf(c) : 'left'
                      ],
                      freeze && k === 0 && 'sticky left-0 bg-[var(--theme-card,var(--background))]',
                    )}
                  >
                    {totals[k] !== null ? formatValue(totals[k], c) : k === 0 ? $t('Total') : ''}
                  </td>
                ))}
              </tr>
            </tfoot>
          ) : null}
        </table>
      </div>
      {paged && rows.length > pageSize ? (
        <Pager
          page={current}
          pages={pages}
          from={offset + 1}
          to={offset + shown.length}
          total={rows.length}
          onPage={setPage}
        />
      ) : null}
      <PointMenu point={menu} onClose={() => setMenu(null)} />
      <Dialog open={detail !== null} onOpenChange={(o) => !o && setDetail(null)}>
        <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-xl">
          <DialogHeader>
            <DialogTitle>{exportName || $t('La ligne')}</DialogTitle>
            <DialogDescription>
              {$tp(columns.length, '{count} colonne', '{count} colonnes')}
            </DialogDescription>
          </DialogHeader>
          {detail ? (
            <dl className="divide-y rounded-lg border text-sm">
              {columns.map(({ c, i }) => (
                <div
                  key={c.name}
                  className="grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] gap-3 px-3 py-2"
                >
                  <dt className="truncate text-muted-foreground">{label(c)}</dt>
                  <dd className="break-words select-text">
                    <ValueCell value={detail[i]} col={c} looks={looks} />
                  </dd>
                </div>
              ))}
            </dl>
          ) : null}
          <DialogFooter>
            <Button variant="outline" onClick={() => detail && void copy(rowText(detail))}>
              <Copy /> {$t('Copier la ligne')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}

function exportFailed(err: unknown) {
  toast.error(err instanceof Error ? err.message : String(err))
}

/** « 2 000 lignes · 120 ms », under a result. */
export function ResultFooter({ result }: { result: RunResult }) {
  const rows = result.truncated
    ? $tp(result.rows.length, '{count} ligne (tronqué)', '{count} lignes (tronqué)')
    : $tp(result.rows.length, '{count} ligne', '{count} lignes')
  const parts = [rows, $t('{duration} ms', { duration: formatCount(result.duration_ms) })]
  if (result.cached_at) {
    const when = new Intl.DateTimeFormat(intlLocale(), {
      dateStyle: 'short',
      timeStyle: 'short',
    }).format(new Date(result.cached_at))
    parts.push($t('résultat du {when}', { when }))
  }
  const text = (
    <span className="text-xs text-muted-foreground tabular-nums">{parts.join(' · ')}</span>
  )
  // Cut: where the limit is set, and that the table's search and export read every row anyway.
  return result.truncated ? (
    <Hint
      label={$t(
        'Le résultat compte plus de lignes. « Limite de lignes », dans les réglages du tableau, en lit jusqu’à 100 000 ; la recherche et l’export du tableau portent déjà sur toutes.',
      )}
    >
      <span className="cursor-help underline decoration-dotted underline-offset-2">{text}</span>
    </Hint>
  ) : (
    text
  )
}

// ── Tableau croisé ──────────────────────────────────────────────────────────

function Pivot({
  result,
  settings,
  dark,
}: {
  result: Result
  settings: VisualizationSettings
  dark: boolean
}) {
  // The order and the values come from the settings; anyone reading can change them, unsaved.
  const [axes, setAxes] = useState<PivotAxes>({})
  const [folded, setFolded] = useState<{ rows: Set<string>; columns: Set<string> }>(() => ({
    rows: new Set(),
    columns: new Set(),
  }))
  useEffect(() => {
    void settings
    setAxes({})
  }, [settings])
  const model = useMemo(() => pivotModel(result, settings, axes), [result, settings, axes])
  if (!model)
    return (
      <div className="p-4 text-sm text-muted-foreground">
        {$t('Il faut une dimension et une mesure.')}
      </div>
    )
  const { rowDims, colDims, metrics } = model
  const totals = settings.totals !== false
  const subtotals = settings.pivot_subtotals !== false
  const lines = pivotLines(model, folded.rows)
  const { slots, hidden } = pivotSlots(model, folded.columns, { subtotals, totals })
  // The values filtered out, on one side or the other: nothing left to cross.
  const empty = lines.length === 0 || (colDims.length > 0 && model.colRoot.children.length === 0)
  /** Every value of every dimension back, in the order chosen. */
  const unfilter = () =>
    setAxes(
      Object.fromEntries(
        [...rowDims, ...colDims].map((d) => [d.name, { ...model.axis(d.name), values: null }]),
      ),
    )
  const heads = pivotHeads(model, slots)
  // Several measures, or none across: each slot names its measures on a last header row.
  const many = metrics.length > 1 || colDims.length === 0
  const ms = metrics.map((_, m) => m)
  const levels = heads.length + (many ? 1 : 0)
  const deep = rowDims.length > 1 || colDims.length > 1
  const anyFolded = folded.rows.size + folded.columns.size > 0
  const fold = (side: 'rows' | 'columns', id: string) =>
    setFolded((f) => {
      const next = new Set(f[side])
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return { ...f, [side]: next }
    })
  /** Every group folded to its first level, or all open again. */
  const foldAll = () =>
    setFolded(
      anyFolded
        ? { rows: new Set(), columns: new Set() }
        : {
            rows: new Set(rowDims.length > 1 ? model.rowRoot.children.map((n) => n.id) : []),
            columns: new Set(colDims.length > 1 ? model.colRoot.children.map((n) => n.id) : []),
          },
    )
  const setAxis = (name: string, a: PivotAxis) => setAxes((x) => ({ ...x, [name]: a }))
  const axisHeader = (d: ResultColumn) => (
    <PivotAxisHeader
      key={d.name}
      column={d}
      values={model.values(d.name)}
      axis={model.axis(d.name)}
      onChange={(a) => setAxis(d.name, a)}
    />
  )
  const rowChain = (
    <span className="inline-flex items-center gap-1">
      {deep ? (
        <button
          type="button"
          onClick={foldAll}
          className="-ml-1 rounded p-0.5 hover:bg-accent hover:text-foreground"
          title={anyFolded ? $t('Tout déplier') : $t('Tout replier')}
          aria-label={anyFolded ? $t('Tout déplier') : $t('Tout replier')}
        >
          {anyFolded ? (
            <ChevronsUpDown className="size-3.5" />
          ) : (
            <ChevronsDownUp className="size-3.5" />
          )}
        </button>
      ) : null}
      {rowDims.map((d, i) => (
        <Fragment key={d.name}>
          {i ? <ChevronRight className="size-3 opacity-50" /> : null}
          {axisHeader(d)}
        </Fragment>
      ))}
    </span>
  )
  // The colour chosen, or the palette's first — the theme's when the card wears one.
  const tint = settings.color ?? schemeColors(settings.scheme, settings.colors, dark, 1)[0]
  const heat = (v: number | undefined, m: number) =>
    settings.heatmap !== false && v !== undefined
      ? {
          background: `color-mix(in oklch, ${tint} ${Math.round((v / model.max(m)) * 38)}%, transparent)`,
        }
      : undefined
  // The first measure of each slot opens it with a line, so the slots read apart.
  const edge = (m: number) => (metrics.length > 1 && m === 0 ? 'border-l' : '')
  const num = (v: number | undefined, m: number) =>
    v === undefined ? '' : formatValue(v, metrics[m] as ResultColumn, { compact: true })
  const label = (v: unknown, d: ResultColumn | undefined) =>
    (d ? formatValue(v, d) : String(v)) || '∅'
  const head = 'border-b px-3 py-2 text-right text-xs font-medium whitespace-nowrap'
  const corner =
    'sticky left-0 z-10 border-b bg-[var(--theme-card,var(--background))] px-3 py-2 text-left text-xs font-medium whitespace-nowrap text-muted-foreground'
  const toggle = (side: 'rows' | 'columns', id: string, open: boolean) => (
    <button
      type="button"
      onClick={() => fold(side, id)}
      className="-ml-1 rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground"
      aria-label={open ? $t('Replier') : $t('Déplier')}
      aria-expanded={open}
    >
      <ChevronRight className={cn('size-3.5 transition-transform', open && 'rotate-90')} />
    </button>
  )
  return (
    <div className="h-full overflow-auto text-sm">
      <table className="w-max min-w-full border-separate border-spacing-0">
        <thead className="sticky top-0 z-10 bg-[var(--theme-card,var(--background))]">
          {heads.map((row, i) => (
            <tr key={colDims[i]?.name}>
              <th className={corner}>
                {i === levels - 1 ? (
                  <>
                    {rowChain}
                    <span className="mx-1.5 opacity-60">\</span>
                  </>
                ) : null}
                {axisHeader(colDims[i] as ResultColumn)}
              </th>
              {row.map((h) => {
                const d = colDims[h.node.depth]
                const span = h.span * metrics.length
                const name =
                  h.kind === 'total'
                    ? $t('Total')
                    : h.kind === 'sub'
                      ? $t('Total {value}', { value: label(h.node.value, d) })
                      : label(h.node.value, d)
                return (
                  <th
                    key={`${h.kind}:${h.node.id}`}
                    colSpan={span}
                    rowSpan={h.rows}
                    className={cn(
                      head,
                      'align-bottom',
                      h.kind === 'leaf' ? 'text-muted-foreground' : 'font-semibold',
                      (h.kind === 'group' || span > 1) && 'border-l text-center',
                      (h.kind === 'sub' || h.kind === 'folded') && 'border-l',
                    )}
                  >
                    {h.kind === 'group' || h.kind === 'folded' ? (
                      <span className="inline-flex items-center gap-1">
                        {toggle('columns', h.node.id, h.kind === 'group')}
                        {name}
                      </span>
                    ) : (
                      name
                    )}
                  </th>
                )
              })}
            </tr>
          ))}
          {many ? (
            <tr>
              <th className={corner}>{rowChain}</th>
              {slots.flatMap((s, i) =>
                metrics.map((metric, m) => (
                  <th
                    key={`${i}:${metric.name}`}
                    className={cn(
                      head,
                      'font-normal text-muted-foreground',
                      edge(m),
                      s.kind !== 'leaf' && colDims.length > 0 && 'font-semibold text-foreground',
                    )}
                  >
                    {metric.label}
                  </th>
                )),
              )}
            </tr>
          ) : null}
        </thead>
        <tbody>
          {lines.map(({ node, group, open }) => {
            // A group open with its subtotals hidden reads as a heading, its numbers below it.
            const blank = group && open && !subtotals
            return (
              <tr key={node.id} className={cn(group && 'bg-muted/60')}>
                <td
                  className={cn(
                    'sticky left-0 border-b px-3 py-1.5 whitespace-nowrap',
                    group
                      ? 'bg-[color-mix(in_oklch,var(--muted)_60%,var(--theme-card,var(--background)))] font-semibold'
                      : 'bg-[var(--theme-card,var(--background))] font-medium',
                  )}
                  style={{ paddingLeft: 12 + node.depth * 18 }}
                >
                  <span className="inline-flex items-center gap-1">
                    {group ? toggle('rows', node.id, open) : null}
                    {label(node.value, rowDims[node.depth])}
                  </span>
                </td>
                {slots.flatMap((s) =>
                  ms.map((m) => {
                    const v = blank ? undefined : model.cell(node.id, s.node.id, m)
                    const inner = !group && (s.kind === 'leaf' || colDims.length === 0)
                    return (
                      <td
                        key={`${s.kind}:${s.node.id}:${m}`}
                        className={cn(
                          'border-b px-3 py-1.5 text-right tabular-nums',
                          edge(m),
                          !inner && 'font-semibold',
                        )}
                        style={inner ? heat(v, m) : undefined}
                      >
                        {num(v, m)}
                      </td>
                    )
                  }),
                )}
              </tr>
            )
          })}
        </tbody>
        {totals && !empty ? (
          <tfoot className="sticky bottom-0 bg-[var(--theme-card,var(--background))]">
            <tr>
              <td className="sticky left-0 border-t bg-[var(--theme-card,var(--background))] px-3 py-1.5 font-semibold">
                {$t('Total')}
              </td>
              {slots.flatMap((s) =>
                ms.map((m) => (
                  <td
                    key={`${s.kind}:${s.node.id}:${m}`}
                    className={cn(
                      'border-t px-3 py-1.5 text-right font-semibold tabular-nums',
                      edge(m),
                    )}
                  >
                    {num(model.cell('', s.node.id, m), m)}
                  </td>
                )),
              )}
            </tr>
          </tfoot>
        ) : null}
      </table>
      {empty ? (
        // Below the headers, whose filters are where it is undone; as wide as the card.
        <div className="sticky left-0 flex flex-col items-center gap-1.5 px-4 py-6 text-center">
          <EmptyScene variant="no-rows" className="h-auto w-36" />
          <p className="text-sm font-medium text-foreground">{$t('Aucune valeur retenue')}</p>
          <p className="max-w-xs text-xs text-muted-foreground">
            {$t('Les filtres des en-têtes écartent toutes les valeurs.')}
          </p>
          <Button size="sm" variant="outline" className="mt-1.5" onClick={unfilter}>
            <FilterX /> {$t('Tout afficher')}
          </Button>
        </div>
      ) : null}
      {hidden > 0 ? (
        <p className="px-3 py-2 text-xs text-muted-foreground">
          {$tp(
            hidden,
            '{count} colonne de plus n’est pas affichée : filtrez-les pour les voir.',
            '{count} colonnes de plus ne sont pas affichées : filtrez-les pour les voir.',
          )}
        </p>
      ) : null}
    </div>
  )
}

'use client'

import type {
  Basemap,
  ColorScheme,
  ColumnFormat,
  GaugeZone,
  MapMode,
  MapRegion,
  PeriodStyle,
  ResultColumn,
  SeriesSettings,
  TextSize,
  VisualizationSettings,
  VisualizationType,
} from '@eodia/contracts'
import { TEXT_SIZES, THEME_FONTS, VISUALIZATIONS } from '@eodia/contracts'
import {
  AlertTriangle,
  AlignCenter,
  AlignLeft,
  AlignRight,
  AlignVerticalJustifyCenter,
  AlignVerticalJustifyEnd,
  AlignVerticalJustifyStart,
  AreaChart,
  ArrowDownAZ,
  ArrowDownToLine,
  ArrowDownWideNarrow,
  ArrowRightToLine,
  ArrowUpToLine,
  ArrowUpWideNarrow,
  Ban,
  BarChart3,
  BarChartHorizontal,
  Bubbles,
  CalendarDays,
  CaseSensitive,
  ChartBarDecreasing,
  ChartCandlestick,
  ChartColumnBig,
  ChartColumnDecreasing,
  ChartColumnStacked,
  ChartNoAxesColumn,
  ChartScatter,
  ChartSpline,
  Check,
  ChevronRight,
  Circle,
  CircleDashed,
  CircleDot,
  CircleOff,
  Clock,
  Disc3,
  Filter,
  Flower2,
  Gauge,
  Grid2x2,
  Grid3x3,
  GripVertical,
  Hash,
  Layers,
  LayoutPanelLeft,
  LineChart,
  ListOrdered,
  Loader,
  type LucideIcon,
  MapPin,
  Minus,
  MousePointerClick,
  MoveDiagonal,
  MoveHorizontal,
  MoveVertical,
  Orbit,
  Palette,
  PanelBottom,
  PanelLeft,
  PanelRight,
  PanelTop,
  Percent,
  PieChart,
  Play,
  Plus,
  Rabbit,
  Radar,
  Sigma,
  Snail,
  Sparkles,
  Square,
  Table2,
  Trash2,
  TrendingUp,
  TrendingUpDown,
  Wand2,
  Waves,
  Waypoints,
  X,
} from 'lucide-react'
import Link from 'next/link'
import { useEffect, useId, useMemo, useRef, useState } from 'react'
import { BasemapPicker } from '@/components/app/basemap-picker'
import { PivotLayout } from '@/components/app/pivot-axis'
import { NumberFormatPicker } from '@/components/app/structure/format-editor'
import { IconPicker } from '@/components/app/structure/pickers'
import { Choice } from '@/components/ui/choice'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Segmented } from '@/components/ui/segmented'
import { Switch } from '@/components/ui/switch'
import { Hint } from '@/components/ui/tooltip'
import { figureFormat, formatValue, LOOK_HEX } from '@/lib/format'
import { mapPlan } from '@/lib/geo'
import { $t, $tp, msg } from '@/lib/i18n'
import { checkPalette, PALETTES, schemeColors } from '@/lib/palettes'
import { axesSettings, OPEN_AXIS, type PivotAxes, pivotModel } from '@/lib/pivot'
import { useKnownMe, useMapLayers } from '@/lib/queries'
import { loadFont } from '@/lib/theme'
import { cn } from '@/lib/utils'
import {
  autoVisualization,
  chartOption,
  gaugeMax,
  type Result,
  roles,
  VIZ_LABELS,
  vizFits,
  withTemporalUnits,
} from '@/lib/viz'
import { ConditionalFormats } from './conditional-formats'
import { DataRoles } from './data-roles'

export const VIZ_ICONS: Record<VisualizationType, LucideIcon> = {
  table: Table2,
  scalar: Hash,
  trend: TrendingUp,
  progress: Loader,
  gauge: Gauge,
  bar: BarChart3,
  row: BarChartHorizontal,
  line: LineChart,
  area: AreaChart,
  combo: ChartColumnBig,
  pie: PieChart,
  scatter: ChartScatter,
  bubble: Bubbles,
  funnel: Filter,
  radar: Radar,
  polar: Disc3,
  bar_race: ChartBarDecreasing,
  line_race: ChartSpline,
  treemap: LayoutPanelLeft,
  sankey: Waypoints,
  candlestick: ChartCandlestick,
  calendar: CalendarDays,
  pivot: Grid3x3,
  map: MapPin,
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="space-y-1.5">
      <Label className="text-xs text-muted-foreground">{label}</Label>
      {children}
    </div>
  )
}

function Toggle({
  label,
  checked,
  onChange,
}: {
  label: string
  checked: boolean
  onChange: (v: boolean) => void
}) {
  return (
    <label className="flex items-center justify-between gap-3 text-sm">
      {label}
      <Switch checked={checked} onCheckedChange={onChange} />
    </label>
  )
}

const ALIGNS = [
  { value: 'left', icon: AlignLeft, label: msg('Aligné à gauche') },
  { value: 'center', icon: AlignCenter, label: msg('Centré') },
  { value: 'right', icon: AlignRight, label: msg('Aligné à droite') },
] as const

/** A table column's alignment, one click to the next: left, centre, right. */
function ColumnAlign({
  column,
  settings,
  set,
}: {
  column: ResultColumn
  settings: VisualizationSettings
  set: (patch: Partial<VisualizationSettings>) => void
}) {
  const fallback = column.type === 'number' && !column.unit ? 'right' : 'left'
  const chosen = settings.column_align?.[column.name]
  const at = ALIGNS.findIndex((a) => a.value === (chosen ?? fallback))
  const current = ALIGNS[at] ?? ALIGNS[0]
  const next = ALIGNS[(at + 1) % ALIGNS.length] ?? ALIGNS[0]
  const Icon = current.icon
  return (
    <Hint label={$t('{align} — cliquer pour changer', { align: $t(current.label) })}>
      <button
        type="button"
        onClick={() => {
          const { [column.name]: _gone, ...others } = settings.column_align ?? {}
          const all = next.value === fallback ? others : { ...others, [column.name]: next.value }
          set({ column_align: Object.keys(all).length ? all : undefined })
        }}
        className={cn(
          'rounded p-1 hover:bg-accent',
          chosen ? 'text-primary' : 'text-muted-foreground',
        )}
        aria-label={$t('Alignement de « {column} » : {align}', {
          column: column.label,
          align: $t(current.label),
        })}
      >
        <Icon className="size-3.5" />
      </button>
    </Hint>
  )
}

/**
 * A table's columns: which show, in what order, under which title. Without a choice, all show
 * in the result's order under their own name.
 */
function TableColumns({
  columns,
  settings,
  set,
}: {
  columns: readonly ResultColumn[]
  settings: VisualizationSettings
  set: (patch: Partial<VisualizationSettings>) => void
}) {
  const chosen = settings.columns?.length
    ? settings.columns.filter((n) => columns.some((c) => c.name === n))
    : columns.map((c) => c.name)
  const shown = new Set(chosen)
  const ordered = [
    ...chosen.map((n) => columns.find((c) => c.name === n) as ResultColumn),
    ...columns.filter((c) => !shown.has(c.name)),
  ]
  const labels = settings.column_labels ?? {}
  const move = (name: string, by: -1 | 1) => {
    const list = [...chosen]
    const at = list.indexOf(name)
    const to = at + by
    if (at < 0 || to < 0 || to >= list.length) return
    list.splice(at, 1)
    list.splice(to, 0, name)
    set({ columns: list })
  }
  return (
    <Field label={$t('Colonnes')}>
      <div className="max-h-72 space-y-0.5 overflow-y-auto rounded-lg border p-1">
        {ordered.map((c) => {
          const on = shown.has(c.name)
          const at = chosen.indexOf(c.name)
          return (
            <div
              key={c.name}
              className={cn(
                'flex items-center gap-1.5 rounded-md px-1 py-0.5',
                !on && 'opacity-60',
              )}
            >
              <Switch
                checked={on}
                onCheckedChange={(v) =>
                  set({ columns: v ? [...chosen, c.name] : chosen.filter((n) => n !== c.name) })
                }
                aria-label={$t('Afficher « {column} »', { column: c.label })}
                className="scale-75"
              />
              <Input
                value={labels[c.name] ?? ''}
                onChange={(e) => {
                  const { [c.name]: _gone, ...others } = labels
                  set({
                    column_labels: e.target.value
                      ? { ...others, [c.name]: e.target.value }
                      : others,
                  })
                }}
                placeholder={c.label}
                className="h-7 min-w-0 flex-1 text-xs"
                aria-label={$t('Titre de « {column} »', { column: c.label })}
              />
              <ColumnAlign column={c} settings={settings} set={set} />
              <button
                type="button"
                disabled={!on || at <= 0}
                onClick={() => move(c.name, -1)}
                className="rounded p-1 text-muted-foreground hover:bg-accent disabled:opacity-30"
                aria-label={$t('Monter')}
              >
                ↑
              </button>
              <button
                type="button"
                disabled={!on || at < 0 || at >= chosen.length - 1}
                onClick={() => move(c.name, 1)}
                className="rounded p-1 text-muted-foreground hover:bg-accent disabled:opacity-30"
                aria-label={$t('Descendre')}
              >
                ↓
              </button>
            </div>
          )
        })}
      </div>
      <p className="text-xs text-muted-foreground">
        {$t(
          'Un titre vide garde le nom de la colonne. L’icône d’alignement passe de gauche à centré puis à droite. Les colonnes se déplacent aussi en glissant leur en-tête dans la table.',
        )}
      </p>
    </Field>
  )
}

function ColumnsPick({
  columns,
  value,
  onChange,
  label,
}: {
  columns: readonly ResultColumn[]
  value: readonly string[]
  onChange: (v: string[]) => void
  label: string
}) {
  return (
    <Field label={label}>
      <div className="flex flex-wrap gap-1">
        {columns.map((c) => {
          const on = value.includes(c.name)
          return (
            <button
              key={c.name}
              type="button"
              onClick={() => onChange(on ? value.filter((v) => v !== c.name) : [...value, c.name])}
              className={cn(
                'rounded-md border px-2 py-1 text-xs',
                on
                  ? 'border-primary bg-primary/10 font-medium text-foreground'
                  : 'text-muted-foreground hover:bg-accent',
              )}
            >
              {c.label}
            </button>
          )
        })}
      </div>
    </Field>
  )
}

// ── Pictogrammes des choix ───────────────────────────────────────────────────

function Glyph({ className, children }: { className?: string; children: React.ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden="true"
    >
      {children}
    </svg>
  )
}
/** The gauges, as drawn: an open arc, a dial with its needle, half a circle, a whole ring. */
const IconGaugeArc = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M5.6 18.4a9 9 0 1 1 12.8 0" strokeOpacity={0.35} strokeWidth={3} />
    <path d="M5.6 18.4A9 9 0 0 1 15 3.5" strokeWidth={3} />
  </Glyph>
)
const IconGaugeNeedle = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M5.6 18.4a9 9 0 1 1 12.8 0" />
    <path d="M12 14l4-6" />
    <circle cx={12} cy={14} r={1.6} fill="currentColor" />
  </Glyph>
)
const IconGaugeHalf = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M3 17a9 9 0 0 1 18 0" strokeOpacity={0.35} strokeWidth={3} />
    <path d="M3 17a9 9 0 0 1 12.5-8.3" strokeWidth={3} />
  </Glyph>
)
const IconGaugeRing = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <circle cx={12} cy={12} r={8.5} strokeOpacity={0.35} strokeWidth={3} />
    <path d="M12 3.5a8.5 8.5 0 1 1-8.5 8.5" strokeWidth={3} />
  </Glyph>
)
const IconRingThin = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <circle cx={12} cy={12} r={8} strokeWidth={1.2} />
  </Glyph>
)
const IconRingNormal = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <circle cx={12} cy={12} r={7.5} strokeWidth={2.6} />
  </Glyph>
)
const IconRingThick = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <circle cx={12} cy={12} r={7} strokeWidth={4.5} />
  </Glyph>
)

/** Three bars, as the chart draws them: the same shapes for each fill, only their inside changes. */
const BARS = [
  { x: 2.5, y: 10, h: 11 },
  { x: 9.5, y: 3, h: 18 },
  { x: 16.5, y: 7, h: 14 },
] as const
const IconBarsSolid = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    {BARS.map((b) => (
      <rect key={b.x} x={b.x} y={b.y} width={5} height={b.h} rx={1.2} fill="currentColor" />
    ))}
  </Glyph>
)
const IconBarsHatched = ({ className }: { className?: string }) => {
  const id = useId()
  return (
    <Glyph className={className}>
      <defs>
        <pattern
          id={`${id}-h`}
          width={3.2}
          height={3.2}
          patternUnits="userSpaceOnUse"
          patternTransform="rotate(45)"
        >
          <line x1={0} y1={0} x2={0} y2={3.2} stroke="currentColor" strokeWidth={1.6} />
        </pattern>
      </defs>
      {BARS.map((b) => (
        <rect
          key={b.x}
          x={b.x}
          y={b.y}
          width={5}
          height={b.h}
          rx={1.2}
          fill={`url(#${id}-h)`}
          strokeWidth={1.3}
        />
      ))}
    </Glyph>
  )
}
const IconBarsGradient = ({ className }: { className?: string }) => {
  const id = useId()
  return (
    <Glyph className={className}>
      <defs>
        <linearGradient id={`${id}-g`} x1={0} y1={0} x2={0} y2={1}>
          <stop offset="0%" stopColor="currentColor" stopOpacity={1} />
          <stop offset="100%" stopColor="currentColor" stopOpacity={0.12} />
        </linearGradient>
      </defs>
      {BARS.map((b) => (
        <rect
          key={b.x}
          x={b.x}
          y={b.y}
          width={5}
          height={b.h}
          rx={1.2}
          fill={`url(#${id}-g)`}
          stroke="none"
        />
      ))}
    </Glyph>
  )
}
const IconStraight = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M3 18 9 11l5 4 7-9" />
  </Glyph>
)
const IconSmooth = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M3 18c3 0 4-7 7-7s3.5 4 6 4 3.5-9 5-9" />
  </Glyph>
)
const IconSteps = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M3 18h5v-6h5v4h4V7h4" />
  </Glyph>
)
/** Values on the marks, as drawn: a bare line, its extremes and last named, every point named. */
const valuesLine = 'M3 19l5-6 4 3 4-7 5 3'
const valueTag = (x: number, y: number) => <path key={x} d={`M${x - 1.4} ${y}h2.8`} />
const IconValuesNone = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d={valuesLine} />
  </Glyph>
)
const IconValuesAuto = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d={valuesLine} />
    <g strokeWidth={1.8}>{[valueTag(3, 15), valueTag(16, 5), valueTag(21, 8)]}</g>
  </Glyph>
)
const IconValuesAll = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d={valuesLine} />
    <g strokeWidth={1.8}>
      {[valueTag(3, 15), valueTag(8, 9), valueTag(12, 12), valueTag(16, 5), valueTag(21, 8)]}
    </g>
  </Glyph>
)
const IconLog = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M3 20c2-9 5-14 18-15" />
    <path d="M3 4v16h18" strokeWidth={1.4} opacity={0.5} />
  </Glyph>
)
const bars =
  (w: number) =>
  ({ className }: { className?: string }) => (
    <Glyph className={className}>
      {[5, 12, 19].map((x, i) => (
        <rect
          key={x}
          x={x - w / 2}
          y={[11, 6, 14][i]}
          width={w}
          height={[9, 14, 6][i]}
          rx={0.8}
          fill="currentColor"
          stroke="none"
        />
      ))}
    </Glyph>
  )
const IconBarsThin = bars(2)
const IconBarsNormal = bars(4)
const IconBarsWide = bars(6)
const IconGrouped = ({ className }: { className?: string }) => (
  <Glyph className={className}>
    <path d="M4 20V10M8 20V6M14 20v-8M18 20V8" strokeWidth={3} />
  </Glyph>
)
const rows =
  (n: number) =>
  ({ className }: { className?: string }) => (
    <Glyph className={className}>
      {Array.from({ length: n }, (_, i) => {
        const y = 4 + ((i + 0.5) * 16) / n
        return <path key={y} d={`M4 ${y}h16`} />
      })}
    </Glyph>
  )
const IconRows3 = rows(5)
const IconRows2 = rows(4)
const IconRows1 = rows(3)

/** The forms by what they are for, each family with its tint. */
const FAMILIES: { label: string; tone: string; types: VisualizationType[] }[] = [
  {
    label: msg('Chiffres clés'),
    tone: 'bg-violet-50 text-violet-600 dark:bg-violet-950/60 dark:text-violet-300',
    types: ['scalar', 'trend', 'progress', 'gauge'],
  },
  {
    label: msg('Comparer'),
    tone: 'bg-sky-50 text-sky-600 dark:bg-sky-950/60 dark:text-sky-300',
    types: ['bar', 'row', 'radar', 'polar'],
  },
  {
    label: msg('Évolution'),
    tone: 'bg-emerald-50 text-emerald-600 dark:bg-emerald-950/60 dark:text-emerald-300',
    types: ['line', 'area', 'combo', 'candlestick', 'bar_race', 'line_race', 'calendar'],
  },
  {
    label: msg('Répartition'),
    tone: 'bg-amber-50 text-amber-600 dark:bg-amber-950/60 dark:text-amber-300',
    types: ['pie', 'treemap', 'funnel', 'sankey'],
  },
  {
    label: msg('Relation'),
    tone: 'bg-rose-50 text-rose-600 dark:bg-rose-950/60 dark:text-rose-300',
    types: ['scatter', 'bubble'],
  },
  {
    label: msg('Détail'),
    tone: 'bg-zinc-100 text-zinc-600 dark:bg-zinc-800 dark:text-zinc-300',
    types: ['table', 'pivot', 'map'],
  },
]

/** Why a form does not suit the result, said briefly. */
const UNFIT: Partial<Record<VisualizationType, string>> = {
  trend: msg('Il faut une date et une mesure.'),
  pivot: msg('Il faut deux dimensions et une mesure.'),
  map: msg(
    'Il faut un lieu (pays, région, département, ville, code postal) ou une latitude et une longitude.',
  ),
  radar: msg('Il faut de 3 à 30 catégories et une mesure.'),
  scatter: msg('Il faut deux mesures, ou une dimension et une mesure.'),
  bubble: msg('Il faut deux mesures, ou une dimension et une mesure.'),
  bar_race: msg('Il faut une date, une mesure, et une seconde dimension ou plusieurs mesures.'),
  line_race: msg('Il faut une date et une mesure.'),
  calendar: msg('Il faut une date et une mesure.'),
  sankey: msg('Il faut au moins deux dimensions (les étapes) et une mesure.'),
  candlestick: msg('Il faut une date et quatre mesures : ouverture, haut, bas, clôture.'),
}

export function VizPicker({
  value,
  result,
  onChange,
}: {
  value: VisualizationType
  result: Result | null
  onChange: (v: VisualizationType) => void
}) {
  const suggested = result ? autoVisualization(result) : null
  return (
    <div className="space-y-2.5">
      {FAMILIES.map((f) => (
        <div key={f.label} className="space-y-1">
          <div className="text-[10px] font-semibold tracking-wider text-muted-foreground uppercase">
            {$t(f.label)}
          </div>
          <div className="grid grid-cols-4 gap-1">
            {f.types.map((v) => {
              const Icon = VIZ_ICONS[v]
              const fits = !result || vizFits(v, result)
              const on = value === v
              const tile = (
                <button
                  key={v}
                  type="button"
                  onClick={() => onChange(v)}
                  aria-pressed={on}
                  className={cn(
                    'group relative flex w-full flex-col items-center gap-1 rounded-lg border px-0.5 pt-1.5 pb-1 text-center text-[10.5px] leading-tight transition-all',
                    on
                      ? 'border-primary bg-primary/5 font-semibold text-foreground shadow-sm ring-1 ring-primary/30'
                      : 'border-transparent bg-muted/40 text-muted-foreground hover:-translate-y-px hover:border-border hover:bg-background hover:text-foreground hover:shadow-sm',
                    !fits && !on && 'opacity-45',
                  )}
                >
                  <span
                    className={cn(
                      'flex size-6 items-center justify-center rounded-md transition-transform group-hover:scale-105',
                      on ? 'bg-primary text-primary-foreground' : f.tone,
                    )}
                  >
                    <Icon className="size-3.5" />
                  </span>
                  <span className="line-clamp-2 w-full hyphens-auto [overflow-wrap:anywhere]">
                    {$t(VIZ_LABELS[v])}
                  </span>
                  {on ? (
                    <span className="absolute top-1 right-1 flex size-3.5 items-center justify-center rounded-full bg-primary text-primary-foreground">
                      <Check className="size-2.5" />
                    </span>
                  ) : suggested === v ? (
                    <span
                      className="absolute top-1 right-1 text-primary"
                      aria-label={$t('Conseillé')}
                    >
                      <Sparkles className="size-3" />
                    </span>
                  ) : null}
                </button>
              )
              const unfit = UNFIT[v]
              const hint = !fits
                ? unfit
                  ? $t(unfit)
                  : $t('Il faut au moins une dimension et une mesure.')
                : suggested === v && !on
                  ? $t('Conseillé pour ce résultat')
                  : undefined
              return hint ? (
                <Hint key={v} label={hint}>
                  {tile}
                </Hint>
              ) : (
                tile
              )
            })}
          </div>
        </div>
      ))}
    </div>
  )
}

/** The sections opened or closed by hand, by title: kept from one question, or one type, to the next. */
const opened = new Map<string, boolean>()

/**
 * A titled group of settings, folding: open at first when it holds what is set every day (`open`),
 * closed when it holds the finer points — a dot then says something in it was changed. A pill of
 * the panel's header opens it (`section:open`).
 */
function Section({
  title,
  open: openAtFirst = true,
  changed = false,
  children,
}: {
  title: string
  open?: boolean
  changed?: boolean
  children: React.ReactNode
}) {
  const [open, setOpen] = useState(() => opened.get(title) ?? openAtFirst)
  const toggle = (next: boolean) => {
    opened.set(title, next)
    setOpen(next)
  }
  const id = useId()
  const self = useRef<HTMLElement>(null)
  useEffect(() => {
    const el = self.current
    if (!el) return
    const show = () => toggle(true)
    el.addEventListener('section:open', show)
    return () => el.removeEventListener('section:open', show)
  })
  return (
    <section ref={self} data-anchor={title} className="border-t pt-3 first:border-t-0 first:pt-0">
      <button
        type="button"
        onClick={() => toggle(!open)}
        aria-expanded={open}
        aria-controls={id}
        className="group flex w-full items-center gap-1.5 py-1 text-left"
      >
        <ChevronRight
          className={cn(
            'size-3.5 shrink-0 text-muted-foreground transition-transform',
            open && 'rotate-90',
          )}
        />
        <h4 className="flex-1 text-[11px] font-semibold tracking-wide text-muted-foreground uppercase group-hover:text-foreground">
          {title}
        </h4>
        {changed && !open ? (
          <span className="size-1.5 rounded-full bg-primary" title={$t('Réglages modifiés')} />
        ) : null}
      </button>
      {open ? (
        <div id={id} className="space-y-3 pt-2 pb-1">
          {children}
        </div>
      ) : null}
    </section>
  )
}

/**
 * How a figure reads — a number, a progress bar, a gauge: its column's format or a number or a
 * percentage of its own, its decimals, prefix and suffix; previewed on the value it shows.
 */
function FigureFormat({
  settings,
  set,
  sample,
  compactByDefault,
}: {
  settings: VisualizationSettings
  set: (patch: Partial<VisualizationSettings>) => void
  sample: { value: unknown; column: ResultColumn } | null
  compactByDefault: boolean
}) {
  const num = (v: string) => (v === '' ? null : Number(v))
  const style =
    settings.number_style === 'percent' || settings.number_style === 'decimal'
      ? settings.number_style
      : 'auto'
  const figure = sample ? figureFormat(sample.column, settings, compactByDefault) : null
  return (
    <Section title={$t('Format')}>
      <Field label={$t('Style')}>
        <Segmented
          value={style}
          onValueChange={(v) =>
            set({
              number_style: v === 'auto' ? undefined : (v as 'decimal' | 'percent'),
              percent_ratio: undefined,
            })
          }
          options={[
            { value: 'auto', label: $t('Auto'), icon: Wand2, hint: $t('Le format de la colonne') },
            { value: 'decimal', label: $t('Nombre'), icon: Hash },
            { value: 'percent', label: $t('Pourcentage'), icon: Percent },
          ]}
          aria-label={$t('Style de nombre')}
          className="w-full"
        />
      </Field>
      {style === 'percent' ? (
        <>
          <Toggle
            label={$t('Stocké en ratio')}
            checked={settings.percent_ratio !== false}
            onChange={(v) => set({ percent_ratio: v ? undefined : false })}
          />
          <p className="-mt-2 text-xs text-muted-foreground">
            {$t('0,42 signifie 42 % ; désactivé : 42 signifie 42 %.')}
          </p>
        </>
      ) : null}
      <div className="grid grid-cols-2 gap-2">
        <Field label={$t('Préfixe')}>
          <Input
            value={settings.prefix ?? ''}
            onChange={(e) => set({ prefix: e.target.value })}
            className="h-8"
          />
        </Field>
        <Field label={$t('Suffixe')}>
          <Input
            value={settings.suffix ?? ''}
            onChange={(e) => set({ suffix: e.target.value })}
            className="h-8"
          />
        </Field>
      </div>
      <Field label={$t('Décimales')}>
        <Input
          type="number"
          min={0}
          max={6}
          value={settings.decimals ?? ''}
          onChange={(e) => set({ decimals: num(e.target.value) })}
          className="h-8"
        />
      </Field>
      {style !== 'percent' ? (
        <Toggle
          label={$t('Format compact (1,2 k)')}
          checked={figure ? !!figure.opts.compact : !!settings.compact}
          onChange={(v) => set({ compact: v })}
        />
      ) : null}
      {sample && figure && typeof sample.value === 'number' ? (
        <p className="text-xs text-muted-foreground">
          {$t('Aperçu : {value}', { value: formatValue(sample.value, figure.col, figure.opts) })}
        </p>
      ) : null}
    </Section>
  )
}

function Swatches({ colors, className }: { colors: readonly string[]; className?: string }) {
  return (
    <span className={cn('flex h-3 overflow-hidden rounded-sm', className)}>
      {colors.map((c, i) => (
        <span key={`${c}${i}`} className="flex-1" style={{ background: c }} />
      ))}
    </span>
  )
}

/** The palette a card without one of its own takes: its theme's, else eodia's. */
export interface InheritedPalette {
  readonly name?: string
  readonly scheme?: ColorScheme
  readonly colors?: readonly string[]
  /** …and the basemap and accent its maps take. */
  readonly basemap?: Basemap
  readonly accent?: string
}

/**
 * The palettes, each shown by its colours; the custom one opens its editor. The first, « Thème »,
 * chooses none: the card follows its theme's, as it changes.
 */
function PalettePicker({
  settings,
  inherited,
  set,
}: {
  settings: VisualizationSettings
  inherited: InheritedPalette | undefined
  set: (p: Partial<VisualizationSettings>) => void
}) {
  const current = settings.scheme
  const themed = schemeColors(inherited?.scheme, inherited?.colors, false, 8)
  return (
    <div className="grid grid-cols-2 gap-1.5">
      <button
        type="button"
        onClick={() => set({ scheme: undefined, colors: undefined })}
        title={
          inherited?.name
            ? $t('La palette du thème « {name} », qui suit ses changements', {
                name: inherited.name,
              })
            : $t('La palette du thème, qui suit ses changements — eodia sans thème')
        }
        className={cn(
          'space-y-1.5 rounded-lg border p-2 text-left text-xs transition-colors',
          !current ? 'border-primary bg-primary/5 font-medium' : 'hover:bg-accent',
        )}
      >
        <span className="flex items-center justify-between gap-1">
          <span className="truncate">
            {$t('Thème')}
            {inherited?.name ? (
              <span className="font-normal text-muted-foreground"> · {inherited.name}</span>
            ) : null}
          </span>
          {!current ? <Check className="size-3 shrink-0 text-primary" /> : null}
        </span>
        <Swatches colors={themed.slice(0, 8)} />
      </button>
      {(
        Object.entries(PALETTES) as [
          Exclude<ColorScheme, 'custom'>,
          (typeof PALETTES)[keyof typeof PALETTES],
        ][]
      ).map(([id, p]) => (
        <button
          key={id}
          type="button"
          onClick={() => set({ scheme: id })}
          className={cn(
            'space-y-1.5 rounded-lg border p-2 text-left text-xs transition-colors',
            current === id ? 'border-primary bg-primary/5 font-medium' : 'hover:bg-accent',
          )}
        >
          <span className="flex items-center justify-between">
            {$t(p.label)}
            {current === id ? <Check className="size-3 text-primary" /> : null}
          </span>
          <Swatches colors={p.ordinal ? schemeColors(id, undefined, false, p.ordinal) : p.light} />
        </button>
      ))}
      <button
        type="button"
        onClick={() =>
          set({
            scheme: 'custom',
            colors: settings.colors?.length
              ? settings.colors
              : [
                  ...(current && current !== 'custom'
                    ? schemeColors(current, undefined, false, 8)
                    : themed),
                ].slice(0, 6),
          })
        }
        className={cn(
          'space-y-1.5 rounded-lg border p-2 text-left text-xs transition-colors',
          current === 'custom'
            ? 'border-primary bg-primary/5 font-medium'
            : 'border-dashed hover:bg-accent',
        )}
      >
        <span className="flex items-center justify-between">
          {$t('Personnalisée')}
          {current === 'custom' ? (
            <Check className="size-3 text-primary" />
          ) : (
            <Palette className="size-3 text-muted-foreground" />
          )}
        </span>
        {settings.colors?.length ? (
          <Swatches colors={settings.colors} />
        ) : (
          <span className="block h-3 rounded-sm bg-gradient-to-r from-rose-400 via-amber-300 to-sky-400 opacity-60" />
        )}
      </button>
    </div>
  )
}

/** One's own palette: up to eight colours in order, checked as they change. */
function CustomPalette({
  colors,
  onChange,
}: {
  colors: readonly string[]
  onChange: (c: string[]) => void
}) {
  const check = checkPalette(colors)
  const n = (i: number) => i + 1
  const issues = [
    ...check.cvd.map(([a, b]) =>
      $t('Les couleurs {a} et {b} se confondent pour un daltonien.', { a: n(a), b: n(b) }),
    ),
    ...check.close
      .filter(([a, b]) => !check.cvd.some(([x, y]) => x === a && y === b))
      .map(([a, b]) => $t('Les couleurs {a} et {b} sont trop proches.', { a: n(a), b: n(b) })),
    ...check.offBand.map((i) =>
      $t('La couleur {i} est trop pâle, trop sombre ou trop grise pour un graphique.', { i: n(i) }),
    ),
  ]
  return (
    <div className="space-y-2 rounded-lg border p-2.5">
      <div className="flex flex-wrap items-center gap-1.5">
        {colors.map((c, i) => (
          // By place: a key by colour would close the picker at each change.
          <span key={i} className="group relative">
            <label
              className="relative block size-8 cursor-pointer overflow-hidden rounded-md border shadow-xs"
              style={{ background: c }}
            >
              <span className="absolute right-0.5 bottom-0 text-[9px] font-semibold text-white/90 mix-blend-difference">
                {i + 1}
              </span>
              <input
                type="color"
                value={c}
                onChange={(e) => onChange(colors.map((x, j) => (j === i ? e.target.value : x)))}
                className="absolute inset-0 cursor-pointer opacity-0"
                aria-label={$t('Couleur {i}', { i: i + 1 })}
              />
            </label>
            {colors.length > 2 ? (
              <button
                type="button"
                onClick={() => onChange(colors.filter((_, j) => j !== i))}
                className="absolute -top-1.5 -right-1.5 hidden rounded-full border bg-background p-0.5 group-hover:block"
                aria-label={$t('Retirer')}
              >
                <X className="size-2.5" />
              </button>
            ) : null}
          </span>
        ))}
        {colors.length < 8 ? (
          <label className="relative flex size-8 cursor-pointer items-center justify-center rounded-md border border-dashed text-muted-foreground hover:text-foreground">
            <Plus className="size-4" />
            <input
              type="color"
              onChange={(e) => onChange([...colors, e.target.value])}
              className="absolute inset-0 cursor-pointer opacity-0"
              aria-label={$t('Ajouter une couleur')}
            />
          </label>
        ) : null}
      </div>
      {issues.length ? (
        <ul className="space-y-0.5 text-[11px] text-amber-700 dark:text-amber-400">
          {issues.slice(0, 4).map((t) => (
            <li key={t} className="flex gap-1">
              <AlertTriangle className="mt-px size-3 shrink-0" /> {t}
            </li>
          ))}
        </ul>
      ) : (
        <p className="flex items-center gap-1 text-[11px] text-emerald-700 dark:text-emerald-400">
          <Check className="size-3" /> {$t('Lisible, y compris pour les daltoniens.')}
        </p>
      )}
      <p className="text-[11px] text-muted-foreground">
        {$t(
          'L’ordre compte : deux couleurs voisines doivent bien se distinguer. En thème sombre, chaque couleur est ajustée pour rester lisible.',
        )}
      </p>
    </div>
  )
}

/** A colour picked from the palette, the app's named colours, or anywhere. */
function ColorPick({
  value,
  overridden,
  palette,
  onChange,
}: {
  value: string
  overridden: boolean
  palette: readonly string[]
  onChange: (c: string | undefined) => void
}) {
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          className={cn(
            'size-5 shrink-0 rounded-full border-2 shadow-xs',
            overridden ? 'border-foreground/60' : 'border-background',
          )}
          style={{ background: value }}
          aria-label={$t('Changer la couleur')}
        />
      </PopoverTrigger>
      <PopoverContent align="start" className="w-56 space-y-2 p-2">
        <div className="grid grid-cols-8 gap-1">
          {[...new Set([...palette, ...Object.values(LOOK_HEX)])].map((c) => (
            <button
              key={c}
              type="button"
              onClick={() => onChange(c)}
              className={cn(
                'size-5 rounded-full border',
                c === value && 'ring-2 ring-primary ring-offset-1',
              )}
              style={{ background: c }}
              aria-label={c}
            />
          ))}
        </div>
        <div className="flex items-center gap-1.5">
          <label
            className="relative size-7 shrink-0 cursor-pointer overflow-hidden rounded-md border"
            style={{ background: value }}
          >
            <input
              type="color"
              value={value}
              onChange={(e) => onChange(e.target.value)}
              className="absolute inset-0 cursor-pointer opacity-0"
              aria-label={$t('Autre couleur')}
            />
          </label>
          <Input
            defaultValue={value}
            key={value}
            onBlur={(e) => /^#[0-9a-f]{6}$/i.test(e.target.value) && onChange(e.target.value)}
            onKeyDown={(e) =>
              e.key === 'Enter' &&
              /^#[0-9a-f]{6}$/i.test(e.currentTarget.value) &&
              onChange(e.currentTarget.value)
            }
            className="h-7 font-mono text-xs"
          />
        </div>
        {overridden ? (
          <button
            type="button"
            onClick={() => onChange(undefined)}
            className="w-full rounded-md py-1 text-xs text-muted-foreground hover:bg-accent"
          >
            {$t('Revenir à la couleur de la palette')}
          </button>
        ) : null}
      </PopoverContent>
    </Popover>
  )
}

/** Each series, slice or bar with its colour, to change one by one. */
function SeriesColors({
  type,
  settings,
  result,
  set,
}: {
  type: VisualizationType
  settings: VisualizationSettings
  result: Result
  set: (p: Partial<VisualizationSettings>) => void
}) {
  const { targets, orderable } = useMemo(() => {
    const m = chartOption(type, result, settings, { dark: false })
    return { targets: m?.targets ?? [], orderable: !!m?.orderable }
  }, [type, result, settings])
  const [all, setAll] = useState(false)
  const [over, setOver] = useState<number | null>(null)
  if (targets.length < 2) return null
  const palette = schemeColors(settings.scheme, settings.colors, false, targets.length)
  const shown = all ? targets : targets.slice(0, 10)
  const overridden = Object.entries(settings.series ?? {}).filter(([, v]) => v.color).length
  const setColor = (key: string, color: string | undefined) => {
    const series = { ...(settings.series ?? {}) }
    const { color: _old, ...rest } = series[key] ?? {}
    series[key] = color ? { ...rest, color } : rest
    set({ series })
  }
  const sort = settings.series_sort ?? 'none'
  const ordered = sort === 'none' && !!settings.series_order?.length
  // Dropped before the series at `at`: the order shown becomes the manual one.
  const move = (key: string, at: number) => {
    const keys = targets.map((t) => t.key)
    const from = keys.indexOf(key)
    if (from < 0) return
    keys.splice(from, 1)
    keys.splice(from < at ? at - 1 : at, 0, key)
    set({ series_order: keys, series_sort: undefined })
  }
  const drop = (at: number) => ({
    onDragOver: (e: React.DragEvent) => {
      if (!e.dataTransfer.types.includes('text/x-eodia-series')) return
      e.preventDefault()
      e.stopPropagation()
      if (over !== at) setOver(at)
    },
    onDragLeave: () => setOver(null),
    onDrop: (e: React.DragEvent) => {
      e.preventDefault()
      e.stopPropagation()
      setOver(null)
      const key = e.dataTransfer.getData('text/x-eodia-series')
      if (key) move(key, at)
    },
  })
  return (
    <Field label={orderable ? $t('Ordre et couleur des séries') : $t('Couleur de chaque élément')}>
      {orderable ? (
        <div className="mb-1.5">
          <Segmented
            value={sort}
            onValueChange={(v) => set({ series_sort: v === 'none' ? undefined : v })}
            options={[
              {
                value: 'none',
                label: ordered ? $t('Manuel') : $t('Résultat'),
                icon: ordered ? GripVertical : ListOrdered,
                hint: ordered
                  ? $t('L’ordre choisi en glissant les séries')
                  : $t('L’ordre du résultat — glissez une série pour la déplacer'),
              },
              {
                value: 'desc',
                label: $t('Décroissant'),
                icon: ArrowDownWideNarrow,
                hint: $t('Le plus grand total d’abord'),
              },
              {
                value: 'asc',
                label: $t('Croissant'),
                icon: ArrowUpWideNarrow,
                hint: $t('Le plus petit total d’abord'),
              },
              {
                value: 'label',
                label: $t('Libellé'),
                icon: ArrowDownAZ,
                hint: $t('Par leur nom, les nombres dans l’ordre'),
              },
            ]}
            aria-label={$t('Ordre des séries')}
          />
        </div>
      ) : null}
      <div className="space-y-0.5" {...(orderable ? drop(shown.length) : {})}>
        {shown.map((t, i) => (
          <div
            key={t.key}
            {...(orderable
              ? {
                  ...drop(i),
                  draggable: true,
                  onDragStart: (e: React.DragEvent) => {
                    e.dataTransfer.setData('text/x-eodia-series', t.key)
                    e.dataTransfer.effectAllowed = 'move'
                  },
                  onDragEnd: () => setOver(null),
                }
              : {})}
            className={cn(
              'relative flex items-center gap-2 rounded-md px-1 py-0.5 text-sm hover:bg-accent/60',
              orderable && 'group cursor-grab active:cursor-grabbing',
              over === i &&
                'before:absolute before:inset-x-1 before:-top-[2px] before:h-0.5 before:rounded before:bg-primary',
              over === shown.length &&
                i === shown.length - 1 &&
                'after:absolute after:inset-x-1 after:-bottom-[2px] after:h-0.5 after:rounded after:bg-primary',
            )}
          >
            {orderable ? (
              <GripVertical className="-mr-1 size-3.5 shrink-0 text-muted-foreground/60 group-hover:text-muted-foreground" />
            ) : null}
            <ColorPick
              value={t.color}
              overridden={!!settings.series?.[t.key]?.color}
              palette={palette}
              onChange={(c) => setColor(t.key, c)}
            />
            <span className="truncate">{t.name}</span>
          </div>
        ))}
        {targets.length > shown.length ? (
          <button
            type="button"
            onClick={() => setAll(true)}
            className="px-1 text-xs text-primary hover:underline"
          >
            {$tp(targets.length - shown.length, 'Voir l’autre', 'Voir les {count} autres')}
          </button>
        ) : null}
        {overridden ? (
          <button
            type="button"
            onClick={() =>
              set({
                series: Object.fromEntries(
                  Object.entries(settings.series ?? {}).map(([k, v]) => [
                    k,
                    { ...v, color: undefined },
                  ]),
                ),
              })
            }
            className="px-1 text-xs text-muted-foreground hover:text-foreground"
          >
            {$t('Rendre toutes les couleurs à la palette')}
          </button>
        ) : null}
        {ordered ? (
          <button
            type="button"
            onClick={() => set({ series_order: undefined })}
            className="block px-1 text-xs text-muted-foreground hover:text-foreground"
          >
            {$t('Revenir à l’ordre du résultat')}
          </button>
        ) : null}
      </div>
    </Field>
  )
}

/** Periods of a line or an area set apart: from, to, a colour and a name. */
/**
 * A combo chart's shape for each measure — bars, line, area —, and for each the axis it is read on:
 * two scales side by side, as euros and a count of projects.
 */
function SeriesAxes({
  type,
  settings,
  result,
  set,
}: {
  type: VisualizationType
  settings: VisualizationSettings
  result: Result
  set: (p: Partial<VisualizationSettings>) => void
}) {
  const layout = useMemo(
    () => chartOption(type, result, settings, { dark: false })?.layout ?? [],
    [type, result, settings],
  )
  if (layout.length < 2) return null
  const change = (key: string, patch: Partial<SeriesSettings>) => {
    const series = { ...(settings.series ?? {}) }
    series[key] = { ...(series[key] ?? {}), ...patch }
    set({ series })
  }
  return (
    <Section
      title={type === 'combo' ? $t('Séries et axes') : $t('Axe de chaque série')}
      changed={layout.some(
        (l) => settings.series?.[l.key]?.axis || settings.series?.[l.key]?.display,
      )}
    >
      {layout.map((l) => (
        <Field key={l.key} label={l.name}>
          <div className="space-y-1.5">
            {type === 'combo' ? (
              <Segmented
                aria-label={$t('Forme de {series}', { series: l.name })}
                value={l.display}
                onValueChange={(display) => change(l.key, { display })}
                options={[
                  { value: 'bar', label: $t('Barres'), icon: BarChart3 },
                  { value: 'line', label: $t('Courbe'), icon: LineChart },
                  { value: 'area', label: $t('Aire'), icon: AreaChart },
                ]}
              />
            ) : null}
            <Segmented
              aria-label={$t('Axe de {series}', { series: l.name })}
              value={l.axis}
              onValueChange={(axis) => change(l.key, { axis })}
              options={[
                { value: 'left', label: $t('Axe gauche'), icon: PanelLeft },
                { value: 'right', label: $t('Axe droit'), icon: PanelRight },
              ]}
            />
          </div>
        </Field>
      ))}
      {type === 'combo' || settings.stack === 'percent' ? (
        <p className="text-[11px] text-muted-foreground">
          {settings.stack === 'percent'
            ? $t('Empilé à 100 % : une seule échelle, à gauche.')
            : $t(
                'Une mesure d’une autre forme, dix fois plus petite ou plus grande que la première, passe d’elle-même sur l’axe droit.',
              )}
        </p>
      ) : null}
    </Section>
  )
}

function Pieces({
  settings,
  set,
  result,
  column,
}: {
  settings: VisualizationSettings
  set: (patch: Partial<VisualizationSettings>) => void
  result: Result
  column: ResultColumn
}) {
  const i = result.columns.findIndex((c) => c.name === column.name)
  const seen = new Set<string>()
  const options: { value: string; label: string }[] = []
  for (const row of result.rows) {
    const v = row[i]
    const key = v === null || v === undefined ? '∅' : String(v)
    if (seen.has(key)) continue
    seen.add(key)
    options.push({ value: key, label: formatValue(v, column) || '∅' })
  }
  const pieces = settings.pieces ?? []
  const swatches = schemeColors(settings.scheme, settings.colors, false, 8)
  const update = (
    k: number,
    patch: Partial<NonNullable<VisualizationSettings['pieces']>[number]>,
  ) => set({ pieces: pieces.map((p, j) => (j === k ? { ...p, ...patch } : p)) })
  return (
    <div className="space-y-2">
      {pieces.length === 0 ? (
        <p className="text-[11px] text-muted-foreground">
          {$t(
            'Une période colorée et nommée sur la courbe : une promotion, une grève, un confinement…',
          )}
        </p>
      ) : null}
      {pieces.map((p, k) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: the pieces have no identity but their place
        <div key={k} className="space-y-1.5 rounded-lg border p-2">
          <div className="grid grid-cols-[1fr_1fr_auto] items-center gap-1.5">
            <Choice
              size="xs"
              value={p.from}
              onValueChange={(v) => update(k, { from: v })}
              options={options}
              aria-label={$t('Du')}
            />
            <Choice
              size="xs"
              value={p.to}
              onValueChange={(v) => update(k, { to: v })}
              options={options}
              aria-label={$t('Au')}
            />
            <button
              type="button"
              onClick={() => set({ pieces: pieces.filter((_, j) => j !== k) })}
              className="rounded p-1 text-muted-foreground hover:bg-accent hover:text-foreground"
              aria-label={$t('Retirer la période')}
            >
              <Trash2 className="size-3.5" />
            </button>
          </div>
          <div className="flex items-center gap-1.5">
            <Input
              value={p.label ?? ''}
              onChange={(e) => update(k, { label: e.target.value })}
              placeholder={$t('Nom (facultatif)')}
              className="h-7 flex-1 text-xs"
            />
            {swatches.slice(0, 6).map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => update(k, { color: c })}
                className={cn(
                  'size-5 shrink-0 rounded-full border-2',
                  p.color === c ? 'border-foreground' : 'border-transparent',
                )}
                style={{ background: c }}
                aria-label={c}
              />
            ))}
          </div>
        </div>
      ))}
      <button
        type="button"
        disabled={options.length < 2}
        onClick={() => {
          const n = options.length
          const from = options[Math.floor(n / 3)]?.value ?? options[0]?.value ?? ''
          const to = options[Math.floor((2 * n) / 3)]?.value ?? options[n - 1]?.value ?? ''
          set({
            pieces: [
              ...pieces,
              { from, to, color: swatches[(pieces.length + 1) % swatches.length] },
            ],
          })
        }}
        className="flex w-full items-center justify-center gap-1 rounded-md border border-dashed py-1.5 text-xs text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-50"
      >
        <Plus className="size-3.5" /> {$t('Ajouter une période')}
      </button>
    </div>
  )
}

export function VizSettings({
  type,
  settings,
  result,
  variables = [],
  theme,
  onChange,
}: {
  type: VisualizationType
  settings: VisualizationSettings
  result: Result | null
  /** The question's variables: what a conditional format can compare to. */
  variables?: readonly string[]
  /** The palette of the card's theme, which it follows while it chooses none. */
  theme?: InheritedPalette
  onChange: (s: VisualizationSettings) => void
}) {
  const set = (patch: Partial<VisualizationSettings>) => onChange({ ...settings, ...patch })
  // The colours as drawn: without a palette of its own, the card wears its theme's.
  const look: VisualizationSettings =
    settings.scheme || !theme?.scheme
      ? settings
      : { ...settings, scheme: theme.scheme, ...(theme.colors ? { colors: theme.colors } : {}) }
  const columns = result?.columns.filter((c) => !c.hidden) ?? []
  const pivot = type === 'pivot' && result ? pivotModel(result, settings) : null
  /** The pivot's dimensions moved or one of their axes changed, every axis kept by name. */
  const setPivot = (patch: Partial<VisualizationSettings>, axes: PivotAxes = {}) => {
    const kept = pivot
      ? Object.fromEntries(
          [...pivot.rowDims, ...pivot.colDims].map((d) => [d.name, pivot.axis(d.name)]),
        )
      : {}
    set({ ...axesSettings({ ...kept, ...axes }), ...patch })
  }
  const detected = result ? roles(result, settings) : { dims: [], metrics: [] }
  const numeric = columns.filter((c) => c.type === 'number' && !c.unit)
  const cartesian = ['bar', 'row', 'line', 'area', 'combo'].includes(type)
  const lines = type === 'line' || type === 'area' || type === 'combo'
  const num = (v: string) => (v === '' ? null : Number(v))
  const dims = settings.dimensions
    ? columns.filter((c) => settings.dimensions?.includes(c.name))
    : detected.dims
  const xCol = dims[0]
  const categorical =
    !!xCol &&
    xCol.type !== 'date' &&
    xCol.type !== 'datetime' &&
    !(xCol.type === 'number' && !xCol.unit)
  const splitSeries =
    dims.length > 1 || (settings.metrics ?? detected.metrics.map((m) => m.name)).length > 1
  const refs = new Set(settings.ref_lines ?? [])
  const toggleRef = (k: 'average' | 'median', on: boolean) => {
    const next = new Set(refs)
    if (on) next.add(k)
    else next.delete(k)
    set({ ref_lines: [...next] })
  }
  const race = type === 'bar_race' || type === 'line_race'
  const packedBubbles =
    type === 'bubble' &&
    (settings.bubble_style === 'packed' ||
      (settings.bubble_style !== 'axes' && (settings.metrics ?? detected.metrics).length < 2))
  // The charts that name their series, or their parts, in a legend.
  const legended = cartesian || ['pie', 'polar', 'radar', 'bubble'].includes(type)
  // Drawn by ECharts, whose texts these settings restyle.
  const charted = !['table', 'scalar', 'trend', 'progress', 'pivot', 'map'].includes(type)
  const colored =
    cartesian ||
    race ||
    type === 'polar' ||
    type === 'bubble' ||
    type === 'treemap' ||
    type === 'calendar' ||
    type === 'pie' ||
    type === 'funnel' ||
    type === 'scatter' ||
    type === 'radar'
  // The value a number, a progress bar or a gauge shows: what its format is previewed on.
  const figureColumn = ['scalar', 'progress', 'gauge'].includes(type)
    ? ((settings.metrics?.[0]
        ? columns.find((c) => c.name === settings.metrics?.[0])
        : undefined) ??
      detected.metrics[0] ??
      numeric[0])
    : undefined
  const figureValue =
    figureColumn && result ? result.rows[0]?.[result.columns.indexOf(figureColumn)] : undefined
  const figureSample = figureColumn ? { value: figureValue, column: figureColumn } : null
  const figureCompact =
    type !== 'scalar' || (typeof figureValue === 'number' && Math.abs(figureValue) >= 1e7)

  return (
    <div className="space-y-4">
      {cartesian ||
      race ||
      [
        'polar',
        'bubble',
        'treemap',
        'sankey',
        'candlestick',
        'calendar',
        'pie',
        'funnel',
        'trend',
        'scatter',
      ].includes(type) ? (
        <Section title={$t('Données')}>
          <DataRoles
            type={type}
            columns={columns}
            dims={settings.dimensions ?? detected.dims.map((d) => d.name)}
            metrics={settings.metrics ?? detected.metrics.map((d) => d.name)}
            onChange={({ dimensions, metrics }) => set({ dimensions, metrics })}
          />
        </Section>
      ) : null}

      {colored ? (
        <Section title={$t('Couleurs')}>
          <PalettePicker settings={settings} inherited={theme} set={set} />
          {settings.scheme === 'custom' ? (
            <CustomPalette colors={settings.colors ?? []} onChange={(colors) => set({ colors })} />
          ) : null}
          {settings.scheme === 'degrade' ? (
            <p className="text-[11px] text-muted-foreground">
              {$t(
                'Pour des catégories ordonnées (tranches, niveaux) : du plus clair au plus foncé, 5 au plus.',
              )}
            </p>
          ) : null}
          {result ? <SeriesColors type={type} settings={look} result={result} set={set} /> : null}
          {(!splitSeries && (cartesian || type === 'scatter')) || type === 'calendar' ? (
            <Field label={$t('Couleur unique')}>
              <div className="flex flex-wrap gap-1.5">
                {schemeColors(look.scheme, look.colors, false, 8).map((c) => (
                  <button
                    key={c}
                    type="button"
                    onClick={() => set({ color: settings.color === c ? undefined : c })}
                    className={cn(
                      'size-6 rounded-full border-2',
                      settings.color === c ? 'border-foreground' : 'border-transparent',
                    )}
                    style={{ background: c }}
                    aria-label={c}
                  />
                ))}
              </div>
            </Field>
          ) : null}
        </Section>
      ) : null}

      {race ? (
        <Section title={$t('Course')}>
          <Field label={$t('Vitesse')}>
            <Segmented
              value={String(settings.race_speed ?? 1000) as '2000' | '1000' | '500'}
              onValueChange={(v) => set({ race_speed: Number(v) })}
              options={[
                {
                  value: '2000',
                  label: $t('Lente'),
                  icon: Snail,
                  hint: $t('Deux secondes par période'),
                },
                {
                  value: '1000',
                  label: $t('Normale'),
                  icon: Gauge,
                  hint: $t('Une seconde par période'),
                },
                {
                  value: '500',
                  label: $t('Rapide'),
                  icon: Rabbit,
                  hint: $t('Une demi-seconde par période'),
                },
              ]}
              aria-label={$t('Vitesse')}
            />
          </Field>
          {type === 'bar_race' ? (
            <Field label={$t('Barres affichées')}>
              <Segmented
                value={String(settings.top_n ?? 10) as '5' | '10' | '15' | '20'}
                onValueChange={(v) => set({ top_n: Number(v) })}
                options={['5', '10', '15', '20'].map((n) => ({
                  value: n as '5' | '10' | '15' | '20',
                  label: n,
                  icon: ListOrdered,
                }))}
                aria-label={$t('Barres affichées')}
              />
            </Field>
          ) : null}
          {type === 'line_race' ? (
            <>
              <Field label={$t('Tracé')}>
                <Segmented
                  value={settings.line_style ?? 'straight'}
                  onValueChange={(v) => set({ line_style: v })}
                  options={[
                    { value: 'straight', label: $t('Droit'), icon: IconStraight },
                    { value: 'smooth', label: $t('Lissé'), icon: IconSmooth },
                    { value: 'step', label: $t('Marches'), icon: IconSteps },
                  ]}
                  aria-label={$t('Tracé')}
                />
              </Field>
              <Field label={$t('Points')}>
                <Segmented
                  value={settings.markers ?? 'auto'}
                  onValueChange={(v) => set({ markers: v })}
                  options={[
                    {
                      value: 'auto',
                      label: $t('Auto'),
                      icon: Sparkles,
                      hint: $t('Selon le nombre de points : affichés jusqu’à 24'),
                    },
                    { value: 'always', label: $t('Toujours'), icon: CircleDot },
                    { value: 'never', label: $t('Jamais'), icon: CircleOff },
                  ]}
                  aria-label={$t('Points')}
                />
              </Field>
              <Field label={$t('Valeurs sur les marques')}>
                <Segmented
                  value={settings.values ? (settings.values_all ? 'all' : 'auto') : 'none'}
                  onValueChange={(v) =>
                    set({ values: v !== 'none', values_all: v === 'all' || undefined })
                  }
                  options={[
                    { value: 'none', label: $t('Aucune'), icon: IconValuesNone },
                    {
                      value: 'auto',
                      label: $t('Auto'),
                      icon: IconValuesAuto,
                      hint: $t(
                        'Toutes jusqu’à 16 points ; au-delà, le plus haut, le plus bas et le dernier',
                      ),
                    },
                    { value: 'all', label: $t('Toutes'), icon: IconValuesAll },
                  ]}
                  aria-label={$t('Valeurs sur les marques')}
                />
              </Field>
            </>
          ) : null}
          <div className="space-y-2">
            <Toggle
              label={$t('Cumuler les périodes')}
              checked={!!settings.race_cumulative}
              onChange={(v) => set({ race_cumulative: v })}
            />
            {type === 'bar_race' ? (
              <Toggle
                label={$t('Lancer la course à l’ouverture')}
                checked={settings.race_autoplay !== false}
                onChange={(v) => set({ race_autoplay: v })}
              />
            ) : null}
          </div>
          <p className="flex items-start gap-1.5 text-[11px] text-muted-foreground">
            {settings.race_cumulative ? (
              <Sigma className="mt-px size-3 shrink-0" />
            ) : (
              <Play className="mt-px size-3 shrink-0" />
            )}
            {settings.race_cumulative
              ? $t('Chaque période s’ajoute aux précédentes : un total qui grandit.')
              : $t(
                  'La date fait avancer la course ; la seconde dimension, ou chaque mesure, est un concurrent.',
                )}
          </p>
        </Section>
      ) : null}

      {cartesian ? (
        <Section
          title={$t('Mise en avant')}
          open={false}
          changed={!!settings.highlight || refs.size > 0 || settings.goal != null}
        >
          {!splitSeries ? (
            <Field label={$t('Faire ressortir')}>
              <Segmented
                value={settings.highlight ?? 'none'}
                onValueChange={(v) => set({ highlight: v })}
                options={[
                  { value: 'none', label: $t('Rien'), icon: Ban },
                  {
                    value: 'max',
                    label: $t('Plus haute'),
                    icon: ArrowUpToLine,
                    hint: $t('La plus haute valeur ressort, les autres s’estompent'),
                  },
                  {
                    value: 'min',
                    label: $t('Plus basse'),
                    icon: ArrowDownToLine,
                    hint: $t('La plus basse valeur ressort, les autres s’estompent'),
                  },
                  {
                    value: 'last',
                    label: $t('Dernière'),
                    icon: ArrowRightToLine,
                    hint: $t('La dernière valeur ressort, les autres s’estompent'),
                  },
                ]}
                aria-label={$t('Faire ressortir')}
              />
            </Field>
          ) : null}
          <div className="space-y-2">
            <Toggle
              label={$t('Ligne de la moyenne')}
              checked={refs.has('average')}
              onChange={(v) => toggleRef('average', v)}
            />
            <Toggle
              label={$t('Ligne de la médiane')}
              checked={refs.has('median')}
              onChange={(v) => toggleRef('median', v)}
            />
          </div>
          <div className="grid grid-cols-2 gap-2">
            <Field label={$t('Objectif')}>
              <Input
                type="number"
                value={settings.goal ?? ''}
                onChange={(e) => set({ goal: num(e.target.value) })}
                className="h-8"
              />
            </Field>
            <Field label={$t('Libellé')}>
              <Input
                value={settings.goal_label ?? ''}
                onChange={(e) => set({ goal_label: e.target.value })}
                placeholder={$t('Objectif')}
                className="h-8"
              />
            </Field>
          </div>
        </Section>
      ) : null}

      {(type === 'line' || type === 'area') && result && xCol ? (
        <Section
          title={$t('Périodes mises en avant')}
          open={false}
          changed={!!settings.pieces?.length}
        >
          <Pieces settings={look} set={set} result={result} column={xCol} />
        </Section>
      ) : null}

      {cartesian && type !== 'row' && xCol && (xCol.type === 'date' || xCol.type === 'datetime') ? (
        <Section title={$t('Prévision')} open={false} changed={!!settings.forecast}>
          <Field label={$t('Prolonger la tendance de')}>
            <div className="flex items-center gap-2">
              <Input
                type="number"
                min={0}
                max={36}
                value={settings.forecast ?? ''}
                placeholder="0"
                onChange={(e) => set({ forecast: num(e.target.value) })}
                className="h-8 w-20"
              />
              <span className="text-xs text-muted-foreground">{$t('périodes')}</span>
              <span className="flex-1" />
              {[3, 6, 12].map((n) => (
                <button
                  key={n}
                  type="button"
                  onClick={() => set({ forecast: settings.forecast === n ? null : n })}
                  className={cn(
                    'h-7 rounded-md border px-2 text-xs',
                    settings.forecast === n
                      ? 'border-primary bg-primary/10 font-medium'
                      : 'hover:bg-accent',
                  )}
                >
                  +{n}
                </button>
              ))}
            </div>
          </Field>
          {settings.forecast ? (
            <>
              <Field label={$t('Méthode')}>
                <Segmented
                  value={settings.forecast_method ?? 'auto'}
                  onValueChange={(v) => set({ forecast_method: v })}
                  options={[
                    {
                      value: 'auto',
                      label: $t('Auto'),
                      icon: Wand2,
                      hint: $t(
                        'Choisie selon la série : la saison si elle en couvre deux, sinon une tendance lissée',
                      ),
                    },
                    {
                      value: 'linear',
                      label: $t('Droite'),
                      icon: IconStraight,
                      hint: $t('Droite de tendance (moindres carrés)'),
                    },
                    {
                      value: 'smooth',
                      label: $t('Lissée'),
                      icon: IconSmooth,
                      hint: $t('Tendance lissée (Holt)'),
                    },
                    {
                      value: 'seasonal',
                      label: $t('Saison'),
                      icon: Waves,
                      hint: $t('Tendance et saison (Holt-Winters)'),
                    },
                  ]}
                  aria-label={$t('Méthode')}
                />
              </Field>
              {!splitSeries ? (
                <Toggle
                  label={$t('Intervalle de confiance (80 %)')}
                  checked={settings.forecast_band !== false}
                  onChange={(v) => set({ forecast_band: v })}
                />
              ) : null}
              <p className="flex gap-1.5 text-[11px] text-muted-foreground">
                <TrendingUpDown className="mt-px size-3.5 shrink-0 text-primary" />
                {$t(
                  'La partie prévue est dessinée en pointillés verts. Automatique choisit la saison quand la série en couvre deux (12 mois, 4 trimestres, 7 jours), sinon une tendance lissée.',
                )}
              </p>
            </>
          ) : null}
        </Section>
      ) : null}

      {cartesian && categorical ? (
        <Section
          title={$t('Tri et regroupement')}
          open={false}
          changed={!!settings.sort_values || settings.top_n != null}
        >
          <Field label={$t('Ordre des catégories')}>
            <Segmented
              value={settings.sort_values ?? 'none'}
              onValueChange={(v) => set({ sort_values: v })}
              options={[
                {
                  value: 'none',
                  label: $t('Résultat'),
                  icon: ListOrdered,
                  hint: $t('L’ordre du résultat'),
                },
                {
                  value: 'desc',
                  label: $t('Décroissant'),
                  icon: ArrowDownWideNarrow,
                  hint: $t('La plus grande valeur d’abord'),
                },
                {
                  value: 'asc',
                  label: $t('Croissant'),
                  icon: ArrowUpWideNarrow,
                  hint: $t('La plus petite valeur d’abord'),
                },
                {
                  value: 'label',
                  label: $t('Libellé'),
                  icon: ArrowDownAZ,
                  hint: $t(
                    'Par leur nom, les nombres dans l’ordre : des tranches d’âge, des tailles…',
                  ),
                },
              ]}
              aria-label={$t('Ordre des catégories')}
            />
          </Field>
          <Field label={$t('Seulement les premières (le reste devient « Autres »)')}>
            <Input
              type="number"
              min={1}
              max={50}
              value={settings.top_n ?? ''}
              placeholder={$t('Toutes')}
              onChange={(e) => set({ top_n: num(e.target.value) })}
              className="h-8"
            />
          </Field>
        </Section>
      ) : null}

      {cartesian ? (
        <Section title={$t('Forme')}>
          <Field label={$t('Empilement')}>
            <Segmented
              value={settings.stack ?? 'none'}
              onValueChange={(v) => set({ stack: v })}
              options={[
                { value: 'none', label: $t('Côte à côte'), icon: IconGrouped },
                { value: 'stacked', label: $t('Empilé'), icon: ChartColumnStacked },
                {
                  value: 'percent',
                  label: $t('100 %'),
                  icon: Percent,
                  hint: $t('Empilé à 100 % : la part de chaque série'),
                },
              ]}
              aria-label={$t('Empilement')}
            />
          </Field>
          {lines ? (
            <>
              <Field label={$t('Tracé')}>
                <Segmented
                  value={settings.line_style ?? 'straight'}
                  onValueChange={(v) => set({ line_style: v })}
                  options={[
                    { value: 'straight', label: $t('Droit'), icon: IconStraight },
                    { value: 'smooth', label: $t('Lissé'), icon: IconSmooth },
                    { value: 'step', label: $t('Marches'), icon: IconSteps },
                  ]}
                  aria-label={$t('Tracé')}
                />
              </Field>
              <Field label={$t('Points')}>
                <Segmented
                  value={settings.markers ?? 'auto'}
                  onValueChange={(v) => set({ markers: v })}
                  options={[
                    {
                      value: 'auto',
                      label: $t('Auto'),
                      icon: Sparkles,
                      hint: $t('Selon le nombre de points : affichés jusqu’à 24'),
                    },
                    { value: 'always', label: $t('Toujours'), icon: CircleDot },
                    { value: 'never', label: $t('Jamais'), icon: CircleOff },
                  ]}
                  aria-label={$t('Points')}
                />
              </Field>
            </>
          ) : null}
          {type !== 'line' ? (
            <Field label={$t('Largeur des barres')}>
              <Segmented
                value={settings.bar_width ?? 'normal'}
                onValueChange={(v) => set({ bar_width: v })}
                options={[
                  { value: 'thin', label: $t('Fine'), icon: IconBarsThin },
                  { value: 'normal', label: $t('Normale'), icon: IconBarsNormal },
                  { value: 'wide', label: $t('Large'), icon: IconBarsWide },
                ]}
                aria-label={$t('Largeur')}
              />
            </Field>
          ) : null}
          {type === 'area' ? (
            <Toggle
              label={$t('Aire en dégradé')}
              checked={settings.gradient !== false}
              onChange={(v) => set({ gradient: v })}
            />
          ) : null}
        </Section>
      ) : null}

      {cartesian && type !== 'row' && result ? (
        <SeriesAxes type={type} settings={settings} result={result} set={set} />
      ) : null}

      {cartesian ? (
        <Section title={$t('Étiquettes')}>
          <Field label={$t('Valeurs sur les marques')}>
            <Segmented
              value={settings.values ? (settings.values_all ? 'all' : 'auto') : 'none'}
              onValueChange={(v) =>
                set({ values: v !== 'none', values_all: v === 'all' || undefined })
              }
              options={[
                { value: 'none', label: $t('Aucune'), icon: IconValuesNone },
                {
                  value: 'auto',
                  label: $t('Auto'),
                  icon: IconValuesAuto,
                  hint: $t(
                    'Toutes jusqu’à 16 points ; au-delà, le plus haut, le plus bas et le dernier',
                  ),
                },
                { value: 'all', label: $t('Toutes'), icon: IconValuesAll },
              ]}
              aria-label={$t('Valeurs sur les marques')}
            />
          </Field>
          {settings.stack === 'stacked' ? (
            <Toggle
              label={$t('Total au-dessus des piles')}
              checked={!!settings.stack_totals}
              onChange={(v) => set({ stack_totals: v })}
            />
          ) : null}
          {lines && splitSeries ? (
            <Toggle
              label={$t('Nom des courbes au bout du tracé')}
              checked={settings.end_labels !== false}
              onChange={(v) => set({ end_labels: v })}
            />
          ) : null}
        </Section>
      ) : null}

      {cartesian && xCol && (xCol.type === 'date' || xCol.type === 'datetime') ? (
        <Section title={$t('Comparer')} open={false} changed={!!settings.compare}>
          <Choice
            value={settings.compare ?? ''}
            onValueChange={(v) =>
              set({ compare: (v || undefined) as VisualizationSettings['compare'] })
            }
            options={[
              { value: '', label: $t('Aucune comparaison') },
              { value: 'previous_year', label: $t('Même période l’an dernier') },
              { value: 'previous_period', label: $t('Période précédente') },
            ]}
            aria-label={$t('Comparer')}
            className="w-full"
            searchable={false}
          />
          {settings.compare ? (
            <p className="text-[11px] text-muted-foreground">
              {settings.compare === 'previous_period'
                ? $t(
                    'Chaque mesure gagne sa valeur sur la période précédente, de même durée — il faut un filtre de dates, de la question ou du tableau de bord. Questions construites avec l’éditeur visuel.',
                  )
                : $t(
                    'Chaque mesure gagne sa valeur un an plus tôt, en pointillés. Questions construites avec l’éditeur visuel.',
                  )}
            </p>
          ) : null}
        </Section>
      ) : null}

      {cartesian ? (
        <Section
          title={$t('Axes')}
          open={false}
          changed={
            !!settings.x_time ||
            settings.y_scale === 'log' ||
            settings.y_min != null ||
            settings.y_max != null ||
            settings.y2_min != null ||
            settings.y2_max != null ||
            !!settings.x_rotate ||
            settings.x_axis === false ||
            settings.y_axis === false ||
            settings.grid_lines === false
          }
        >
          {(type === 'line' || type === 'area') &&
          xCol &&
          (xCol.type === 'date' || xCol.type === 'datetime') ? (
            <div className="space-y-1">
              <Toggle
                label={$t('Axe du temps continu')}
                checked={!!settings.x_time}
                onChange={(v) => set({ x_time: v })}
              />
              <p className="flex items-start gap-1.5 text-[11px] text-muted-foreground">
                <Clock className="mt-px size-3 shrink-0" />
                {$t(
                  'Les dates s’espacent selon le temps réel qui les sépare : un trou dans les données se voit.',
                )}
              </p>
            </div>
          ) : null}
          <Field label={$t('Échelle')}>
            <Segmented
              value={settings.y_scale ?? 'linear'}
              onValueChange={(v) => set({ y_scale: v })}
              options={[
                { value: 'linear', label: $t('Linéaire'), icon: IconStraight },
                {
                  value: 'log',
                  label: $t('Logarithmique'),
                  icon: IconLog,
                  hint: $t('Pour des valeurs d’ordres de grandeur très différents'),
                },
              ]}
              aria-label={$t('Échelle')}
            />
          </Field>
          <div className="grid grid-cols-2 gap-2">
            <Field label={$t('Minimum')}>
              <Input
                type="number"
                value={settings.y_min ?? ''}
                placeholder={$t('auto')}
                onChange={(e) => set({ y_min: num(e.target.value) })}
                className="h-8"
              />
            </Field>
            <Field label={$t('Maximum')}>
              <Input
                type="number"
                value={settings.y_max ?? ''}
                placeholder={$t('auto')}
                onChange={(e) => set({ y_max: num(e.target.value) })}
                className="h-8"
              />
            </Field>
          </div>
          {type === 'combo' ||
          Object.values(settings.series ?? {}).some((s) => s.axis === 'right') ? (
            <div className="grid grid-cols-2 gap-2">
              <Field label={$t('Minimum à droite')}>
                <Input
                  type="number"
                  value={settings.y2_min ?? ''}
                  placeholder={$t('auto')}
                  onChange={(e) => set({ y2_min: num(e.target.value) })}
                  className="h-8"
                />
              </Field>
              <Field label={$t('Maximum à droite')}>
                <Input
                  type="number"
                  value={settings.y2_max ?? ''}
                  placeholder={$t('auto')}
                  onChange={(e) => set({ y2_max: num(e.target.value) })}
                  className="h-8"
                />
              </Field>
            </div>
          ) : null}
          <Field label={$t('Libellés de l’axe horizontal')}>
            <Segmented
              value={String(settings.x_rotate ?? 0) as '0' | '30' | '90'}
              onValueChange={(v) => set({ x_rotate: Number(v) })}
              options={[
                { value: '0', label: $t('Droits'), icon: MoveHorizontal },
                { value: '30', label: $t('Inclinés'), icon: MoveDiagonal },
                { value: '90', label: $t('Verticaux'), icon: MoveVertical },
              ]}
              aria-label={$t('Libellés')}
            />
          </Field>
          <Toggle
            label={$t('Axe horizontal')}
            checked={settings.x_axis !== false}
            onChange={(v) => set({ x_axis: v })}
          />
          <Toggle
            label={$t('Axe vertical')}
            checked={settings.y_axis !== false}
            onChange={(v) => set({ y_axis: v })}
          />
          <Toggle
            label={$t('Grille')}
            checked={settings.grid_lines !== false}
            onChange={(v) => set({ grid_lines: v })}
          />
        </Section>
      ) : null}

      {type === 'pie' || type === 'treemap' ? (
        <p className="flex items-start gap-1.5 rounded-md bg-muted/50 px-2 py-1.5 text-[11px] text-muted-foreground">
          <Layers className="mt-px size-3 shrink-0" />
          {type === 'pie'
            ? $t(
                'Plusieurs dimensions (type, motif, sous-motif…) : un anneau par niveau, du centre vers l’extérieur. Cliquez une part pour zoomer dessus.',
              )
            : $t(
                'Plusieurs dimensions : des rectangles imbriqués, un niveau par dimension. Cliquez un rectangle pour zoomer dessus.',
              )}
        </p>
      ) : null}

      {type === 'polar' ? (
        <Section title={$t('Barres polaires')}>
          <Field label={$t('Disposition')}>
            <Segmented
              value={settings.polar_style ?? 'radial'}
              onValueChange={(v) => set({ polar_style: v })}
              options={[
                {
                  value: 'radial',
                  label: $t('En anneaux'),
                  icon: Orbit,
                  hint: $t('Une barre par catégorie, qui tourne autour du centre'),
                },
                {
                  value: 'column',
                  label: $t('En pétales'),
                  icon: Flower2,
                  hint: $t('Une barre par catégorie, qui part du centre'),
                },
              ]}
              aria-label={$t('Disposition')}
            />
          </Field>
          <Field label={$t('Empilement')}>
            <Segmented
              value={settings.stack === 'stacked' ? 'stacked' : 'none'}
              onValueChange={(v) => set({ stack: v })}
              options={[
                { value: 'none', label: $t('Côte à côte'), icon: BarChart3 },
                { value: 'stacked', label: $t('Empilées'), icon: ChartColumnStacked },
              ]}
              aria-label={$t('Empilement')}
            />
          </Field>
          <Toggle
            label={$t('Valeurs sur les marques')}
            checked={!!settings.values}
            onChange={(v) => set({ values: v })}
          />
        </Section>
      ) : null}

      {type === 'calendar' ? (
        <Section title={$t('Calendrier')}>
          <Field label={$t('Chaque jour, dessiner')}>
            <Segmented
              value={settings.calendar_style ?? 'scatter'}
              onValueChange={(v) => set({ calendar_style: v })}
              options={[
                {
                  value: 'scatter',
                  label: $t('Points'),
                  icon: CircleDashed,
                  hint: $t('Un point par jour, d’autant plus grand que la valeur'),
                },
                {
                  value: 'heatmap',
                  label: $t('Cases colorées'),
                  icon: Grid2x2,
                  hint: $t('Chaque case teintée selon la valeur, avec sa légende'),
                },
              ]}
              aria-label={$t('Chaque jour, dessiner')}
            />
          </Field>
          <p className="text-[11px] text-muted-foreground">
            {$t('Les trois années les plus récentes du résultat, une ligne par année.')}
          </p>
        </Section>
      ) : null}

      {type === 'pie' ? (
        <Section title={$t('Camembert')}>
          <Toggle
            label={$t('Anneau')}
            checked={settings.donut !== false}
            onChange={(v) => set({ donut: v })}
          />
          {settings.donut !== false ? (
            <Field label={$t('Épaisseur de l’anneau')}>
              <input
                type="range"
                min={10}
                max={70}
                value={settings.ring_width ?? 38}
                onChange={(e) => set({ ring_width: Number(e.target.value) })}
                className="w-full accent-primary"
              />
            </Field>
          ) : null}
          <Toggle
            label={$t('Total au centre')}
            checked={settings.total !== false}
            onChange={(v) => set({ total: v })}
          />
          <Toggle
            label={$t('Demi-cercle')}
            checked={!!settings.half}
            onChange={(v) => set({ half: v })}
          />
          <Toggle
            label={$t('Parts proportionnelles en rayon (rose)')}
            checked={!!settings.rose}
            onChange={(v) => set({ rose: v })}
          />
          <Field label={$t('Sur chaque part')}>
            <Choice
              value={settings.slice_labels ?? (settings.donut !== false ? 'none' : 'percent')}
              onValueChange={(v) =>
                set({ slice_labels: v as VisualizationSettings['slice_labels'] })
              }
              options={[
                { value: 'none', label: $t('Rien') },
                { value: 'percent', label: $t('Pourcentage') },
                { value: 'value', label: $t('Valeur') },
                { value: 'name', label: $t('Nom') },
                { value: 'name_percent', label: $t('Nom et pourcentage') },
                { value: 'name_value', label: $t('Nom et valeur') },
              ]}
              aria-label={$t('Sur chaque part')}
              className="w-full"
            />
          </Field>
          <Toggle
            label={$t('Étiquettes à l’extérieur')}
            checked={!!settings.labels_outside}
            onChange={(v) => set({ labels_outside: v })}
          />
          <Field label={$t('Parts au plus (le reste devient « Autres »)')}>
            <Input
              type="number"
              min={2}
              max={8}
              value={settings.slices_max ?? 7}
              onChange={(e) => set({ slices_max: Number(e.target.value) })}
              className="h-8"
            />
          </Field>
        </Section>
      ) : null}
      {type === 'scalar' ? (
        <>
          <Field label={$t('Légende sous le nombre')}>
            <Input
              value={settings.caption ?? ''}
              onChange={(e) => set({ caption: e.target.value })}
              className="h-8"
            />
          </Field>
          <FigureFormat
            settings={settings}
            set={set}
            sample={figureSample}
            compactByDefault={figureCompact}
          />
          <Section title={$t('Objectif')}>
            <div className="grid grid-cols-2 gap-2">
              <Field label={$t('Valeur à atteindre')}>
                <Input
                  type="number"
                  value={settings.goal ?? ''}
                  onChange={(e) => set({ goal: num(e.target.value) })}
                  className="h-8"
                />
              </Field>
              <Field label={$t('Libellé')}>
                <Input
                  value={settings.goal_label ?? ''}
                  onChange={(e) => set({ goal_label: e.target.value })}
                  placeholder={$t('Objectif')}
                  className="h-8"
                />
              </Field>
            </div>
            <Toggle
              label={$t('Plus bas est mieux')}
              checked={!!settings.invert}
              onChange={(v) => set({ invert: v })}
            />
            <p className="text-xs text-muted-foreground">
              {$t(
                'Une jauge sous le chiffre montre où il en est ; une alerte peut prévenir quand il s’en écarte (menu de la carte › Alertes).',
              )}
            </p>
          </Section>
          <ColorZones
            settings={settings}
            set={set}
            min={settings.min ?? 0}
            max={gaugeMax(settings, Number(figureValue) || 0)}
            empty={$t('Colorez le nombre selon sa valeur : rouge sous un seuil, vert au-delà…')}
          />
          <NumberIcon settings={settings} set={set} />
        </>
      ) : null}

      {type === 'trend' ? (
        <Section title={$t('Tendance')}>
          <Field label={$t('Courbe miniature')}>
            <Segmented
              value={settings.spark ?? 'area'}
              onValueChange={(v) => set({ spark: v })}
              options={[
                { value: 'area', label: $t('Aire'), icon: AreaChart },
                { value: 'line', label: $t('Ligne'), icon: LineChart },
                { value: 'bars', label: $t('Barres'), icon: ChartNoAxesColumn },
                { value: 'none', label: $t('Aucune'), icon: Ban },
              ]}
              aria-label={$t('Courbe miniature')}
            />
          </Field>
          <Toggle
            label={$t('Une baisse est une bonne nouvelle')}
            checked={!!settings.invert}
            onChange={(v) => set({ invert: v })}
          />
        </Section>
      ) : null}
      {type === 'trend' ? (
        <Section title={$t('Objectif')}>
          <div className="grid grid-cols-2 gap-2">
            <Field label={$t('Valeur à atteindre')}>
              <Input
                type="number"
                value={settings.goal ?? ''}
                onChange={(e) => set({ goal: num(e.target.value) })}
                className="h-8"
              />
            </Field>
            <Field label={$t('Libellé')}>
              <Input
                value={settings.goal_label ?? ''}
                onChange={(e) => set({ goal_label: e.target.value })}
                placeholder={$t('Objectif')}
                className="h-8"
              />
            </Field>
          </div>

          <p className="text-xs text-muted-foreground">
            {$t(
              'Une jauge sous le chiffre montre où il en est ; une alerte peut prévenir quand il s’en écarte (menu de la carte › Alertes).',
            )}
          </p>
        </Section>
      ) : null}
      {type === 'trend' ? <NumberIcon settings={settings} set={set} /> : null}

      {type === 'funnel' ? (
        <Section title={$t('Entonnoir')}>
          <Field label={$t('Forme')}>
            <Segmented
              value={settings.funnel_style ?? 'funnel'}
              onValueChange={(v) => set({ funnel_style: v })}
              options={[
                { value: 'funnel', label: $t('Entonnoir'), icon: Filter },
                {
                  value: 'bars',
                  label: $t('Colonnes'),
                  icon: ChartColumnDecreasing,
                  hint: $t(
                    'Des colonnes reliées par des bandes qui disent la conversion de chaque étape',
                  ),
                },
              ]}
              aria-label={$t('Forme')}
            />
          </Field>
        </Section>
      ) : null}

      {type === 'bar' ||
      type === 'row' ||
      type === 'combo' ||
      (type === 'funnel' && settings.funnel_style === 'bars') ? (
        <Section title={$t('Remplissage des barres')} open={false} changed={!!settings.bar_fill}>
          <Segmented
            value={settings.bar_fill ?? 'auto'}
            onValueChange={(v) => set({ bar_fill: v === 'auto' ? undefined : v })}
            options={[
              { value: 'auto', label: $t('Du thème'), icon: Palette },
              { value: 'solid', label: $t('Plein'), icon: IconBarsSolid },
              { value: 'hatched', label: $t('Hachuré'), icon: IconBarsHatched },
              { value: 'gradient', label: $t('Dégradé'), icon: IconBarsGradient },
            ]}
            aria-label={$t('Remplissage des barres')}
          />
        </Section>
      ) : null}

      {type === 'bubble' ? (
        <Section title={$t('Bulles')}>
          <Field label={$t('Disposition')}>
            <Segmented
              value={settings.bubble_style ?? 'auto'}
              onValueChange={(v) => set({ bubble_style: v })}
              options={[
                {
                  value: 'auto',
                  label: $t('Auto'),
                  icon: Wand2,
                  hint: $t('Sur deux axes s’il y a deux mesures, en grappe sinon'),
                },
                {
                  value: 'axes',
                  label: $t('Sur deux axes'),
                  icon: ChartScatter,
                  hint: $t('x et y les deux premières mesures, la taille la troisième'),
                },
                {
                  value: 'packed',
                  label: $t('En grappe'),
                  icon: Bubbles,
                  hint: $t('Une bulle par catégorie, aussi grosse que sa valeur'),
                },
              ]}
              aria-label={$t('Disposition')}
            />
          </Field>
          {settings.bubble_style !== 'axes' ? (
            <Field label={$t('Dans chaque bulle')}>
              <Segmented
                value={settings.bubble_labels ?? 'percent'}
                onValueChange={(v) => set({ bubble_labels: v })}
                options={[
                  { value: 'percent', label: $t('Part'), icon: Percent },
                  { value: 'value', label: $t('Valeur'), icon: Hash },
                  { value: 'name', label: $t('Nom'), icon: CaseSensitive },
                ]}
                aria-label={$t('Dans chaque bulle')}
              />
            </Field>
          ) : null}
        </Section>
      ) : null}

      {legended ? (
        <LegendSettings
          settings={settings}
          set={set}
          own={type === 'pie' ? 'right' : packedBubbles ? 'bottom' : 'top'}
          clickable={!packedBubbles}
        />
      ) : null}

      {type === 'progress' ? (
        <>
          <Section title={$t('Barre de progression')}>
            <div className="grid grid-cols-2 gap-2">
              <Field label={$t('Minimum')}>
                <Input
                  type="number"
                  value={settings.min ?? ''}
                  placeholder="0"
                  onChange={(e) => set({ min: num(e.target.value) })}
                  className="h-8"
                />
              </Field>
              <Field label={$t('Maximum')}>
                <Input
                  type="number"
                  value={settings.max ?? ''}
                  placeholder={String(settings.goal ?? 100)}
                  onChange={(e) => set({ max: num(e.target.value) })}
                  className="h-8"
                />
              </Field>
            </div>
          </Section>
          <Section title={$t('Objectif')}>
            <div className="grid grid-cols-2 gap-2">
              <Field label={$t('Valeur à atteindre')}>
                <Input
                  type="number"
                  value={settings.goal ?? ''}
                  onChange={(e) => set({ goal: num(e.target.value) })}
                  className="h-8"
                />
              </Field>
              <Field label={$t('Libellé')}>
                <Input
                  value={settings.goal_label ?? ''}
                  onChange={(e) => set({ goal_label: e.target.value })}
                  placeholder={$t('Objectif')}
                  className="h-8"
                />
              </Field>
            </div>
            <Toggle
              label={$t('Plus bas est mieux')}
              checked={!!settings.invert}
              onChange={(v) => set({ invert: v })}
            />
            <p className="text-xs text-muted-foreground">
              {$t('Un repère sur la barre montre l’objectif.')}
            </p>
          </Section>
          <ColorZones
            settings={settings}
            set={set}
            min={settings.min ?? 0}
            max={settings.max ?? settings.goal ?? 100}
            empty={$t('Colorez la barre selon la valeur : rouge sous un seuil, vert au-delà…')}
          />
        </>
      ) : null}
      {type === 'gauge' ? (
        <GaugeSettings settings={settings} set={set} value={Number(figureValue) || 0} />
      ) : null}
      {type === 'progress' || type === 'gauge' ? (
        <FigureFormat
          settings={settings}
          set={set}
          sample={figureSample}
          compactByDefault={figureCompact}
        />
      ) : null}

      {type === 'table' ? (
        <>
          <TableColumns columns={columns} settings={settings} set={set} />
          <Field label={$t('Affichage des lignes')}>
            <Segmented
              value={settings.pagination ?? 'pages'}
              onValueChange={(v) => set({ pagination: v })}
              options={[
                { value: 'pages', label: $t('Par pages'), icon: IconRows2 },
                { value: 'scroll', label: $t('Défilement continu'), icon: IconRows3 },
              ]}
              aria-label={$t('Affichage des lignes')}
            />
          </Field>
          <div className="grid grid-cols-2 gap-3">
            {settings.pagination !== 'scroll' ? (
              <Field label={$t('Lignes par page')}>
                <Input
                  type="number"
                  min={10}
                  max={5000}
                  value={settings.page_size ?? ''}
                  placeholder="100"
                  onChange={(e) => set({ page_size: num(e.target.value) ?? undefined })}
                  className="h-8"
                />
              </Field>
            ) : null}
            <Field label={$t('Limite de lignes')}>
              <Input
                type="number"
                min={1}
                max={100000}
                value={settings.max_rows ?? ''}
                placeholder="2 000"
                onChange={(e) => set({ max_rows: num(e.target.value) ?? undefined })}
                className="h-8"
              />
            </Field>
          </div>
          <p className="-mt-1 text-xs text-muted-foreground">
            {$t(
              'La limite fixe les lignes lues par la requête, 100 000 au plus ; elle s’applique à la prochaine exécution.',
            )}
          </p>
          <Toggle
            label={$t('Barre de recherche, filtres et export')}
            checked={settings.table_toolbar !== false}
            onChange={(v) => set({ table_toolbar: v })}
          />
          <Toggle
            label={$t('Ligne de totaux')}
            checked={!!settings.totals_row}
            onChange={(v) => set({ totals_row: v })}
          />
          <Toggle
            label={$t('Lignes zébrées')}
            checked={!!settings.zebra}
            onChange={(v) => set({ zebra: v })}
          />
          <Toggle
            label={$t('Texte sur plusieurs lignes')}
            checked={!!settings.wrap_text}
            onChange={(v) => set({ wrap_text: v })}
          />
          <Toggle
            label={$t('Figer la première colonne')}
            checked={!!settings.freeze_first}
            onChange={(v) => set({ freeze_first: v })}
          />
          <Toggle
            label={$t('Numéros de ligne')}
            checked={!!settings.row_numbers}
            onChange={(v) => set({ row_numbers: v })}
          />
          <Field label={$t('Densité')}>
            <Segmented
              value={settings.density ?? 'normal'}
              onValueChange={(v) => set({ density: v })}
              options={[
                { value: 'compact', label: $t('Compacte'), icon: IconRows3 },
                { value: 'normal', label: $t('Normale'), icon: IconRows2 },
                { value: 'comfortable', label: $t('Aérée'), icon: IconRows1 },
              ]}
              aria-label={$t('Densité')}
            />
          </Field>
          <ColumnsPick
            label={$t('Barres dans les cellules')}
            columns={numeric}
            value={settings.cell_bars ?? []}
            onChange={(v) => set({ cell_bars: v })}
          />
          <Field label={$t('Mise en forme conditionnelle')}>
            <ConditionalFormats
              columns={columns}
              variables={variables}
              rules={settings.rules ?? []}
              scales={settings.cell_scales ?? []}
              onRules={(rules) => set({ rules: rules.length ? rules : undefined })}
              onScales={(cell_scales) =>
                set({ cell_scales: cell_scales.length ? cell_scales : undefined })
              }
            />
          </Field>
        </>
      ) : null}

      {type === 'pivot' ? (
        <>
          <Section title={$t('Données')}>
            <PivotLayout
              columns={columns}
              rows={pivot?.rowDims.map((d) => d.name) ?? settings.pivot_rows ?? []}
              across={pivot?.colDims.map((d) => d.name) ?? settings.pivot_columns ?? []}
              values={pivot?.metrics.map((d) => d.name) ?? settings.pivot_values ?? []}
              menuValues={(name) => pivot?.values(name) ?? []}
              axis={(name) => pivot?.axis(name) ?? OPEN_AXIS}
              onChange={(next) =>
                setPivot({
                  pivot_rows: next.rows,
                  pivot_columns: next.columns,
                  pivot_values: next.values,
                })
              }
              onAxis={(name, a) => setPivot({}, { [name]: a })}
            />
          </Section>
          <Toggle
            label={$t('Totaux')}
            checked={settings.totals !== false}
            onChange={(v) => set({ totals: v })}
          />
          {pivot && (pivot.rowDims.length > 1 || pivot.colDims.length > 1) ? (
            <Toggle
              label={$t('Sous-totaux')}
              checked={settings.pivot_subtotals !== false}
              onChange={(v) => set({ pivot_subtotals: v })}
            />
          ) : null}
          <Toggle
            label={$t('Carte de chaleur')}
            checked={settings.heatmap !== false}
            onChange={(v) => set({ heatmap: v })}
          />
          {settings.heatmap !== false ? (
            <div className="flex flex-wrap gap-1.5">
              {/* The first is the palette's — the theme's: kept unset, it follows it. */}
              {schemeColors(look.scheme, look.colors, false, 8).map((c, i) => (
                <button
                  key={c}
                  type="button"
                  onClick={() => set({ color: i === 0 || settings.color === c ? undefined : c })}
                  className={cn(
                    'size-6 rounded-full border-2',
                    (settings.color ? settings.color === c : i === 0)
                      ? 'border-foreground'
                      : 'border-transparent',
                  )}
                  style={{ background: c }}
                  aria-label={c}
                  title={i === 0 ? $t('Celle de la palette, qui suit le thème') : c}
                />
              ))}
            </div>
          ) : null}
        </>
      ) : null}

      {type === 'map' ? (
        <MapSettings settings={settings} look={look} result={result} theme={theme} set={set} />
      ) : null}

      {['scalar', 'progress', 'gauge'].includes(type) && !settings.gauge_zones?.length ? (
        <Section title={$t('Couleur')}>
          <div className="flex flex-wrap gap-1.5">
            {schemeColors(look.scheme, look.colors, false, 8).map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => set({ color: settings.color === c ? undefined : c })}
                className={cn(
                  'size-6 rounded-full border-2',
                  settings.color === c ? 'border-foreground' : 'border-transparent',
                )}
                style={{ background: c }}
                aria-label={c}
              />
            ))}
          </div>
        </Section>
      ) : null}

      {numeric.length && !['scalar', 'progress', 'gauge'].includes(type) ? (
        <ColumnNumberFormats columns={numeric} result={result} settings={settings} set={set} />
      ) : null}

      {!['scalar', 'progress', 'gauge', 'map'].includes(type) ? (
        <ColumnPeriodFormats result={result} settings={settings} set={set} />
      ) : null}

      {charted ? <TextSettings settings={settings} set={set} /> : null}
    </div>
  )
}

/**
 * A map's settings: areas or points, the column naming the places — or the coordinates —, the
 * cutting of the areas, the measure, the tiles beneath and the colour.
 */
function MapSettings({
  settings,
  look,
  result,
  theme,
  set,
}: {
  settings: VisualizationSettings
  look: VisualizationSettings
  result: Result | null
  theme: InheritedPalette | undefined
  set: (patch: Partial<VisualizationSettings>) => void
}) {
  const { data: me } = useKnownMe()
  const plan = result ? mapPlan(result, settings) : null
  const columns = result?.columns.filter((c) => !c.hidden) ?? []
  const mode = plan?.mode ?? settings.map_mode ?? 'areas'
  const numeric = columns.filter((c) => c.type === 'number' && !c.unit)
  const column = (c: { name: string; label: string }) => ({ value: c.name, label: c.label })
  const NONE = '∅'
  const instance = me?.map_tiles ?? null
  const { data: layers } = useMapLayers(!!me)
  const LAYER = 'layer:'
  return (
    <>
      <Section title={$t('Carte')}>
        <Field label={$t('Représentation')}>
          <Segmented
            value={mode}
            onValueChange={(v) => set({ map_mode: v as MapMode })}
            options={[
              { value: 'areas', label: $t('Zones colorées') },
              { value: 'points', label: $t('Points') },
            ]}
            aria-label={$t('Représentation')}
            className="w-full"
          />
        </Field>
        <Field label={$t('Lieu')}>
          <Choice
            value={plan?.place?.name ?? settings.map_place ?? NONE}
            onValueChange={(v) => set({ map_place: v === NONE ? undefined : v })}
            options={[
              ...(mode === 'points'
                ? [{ value: NONE, label: $t('Aucun : latitude et longitude') }]
                : []),
              ...columns.filter((c) => c.type !== 'number' || c.semantic === 'zip').map(column),
            ]}
            aria-label={$t('Lieu')}
            className="w-full"
          />
        </Field>
        {mode === 'areas' ? (
          <Field label={$t('Découpage')}>
            <Choice
              value={settings.map_layer ? LAYER + settings.map_layer : (settings.region ?? 'auto')}
              onValueChange={(v) =>
                v.startsWith(LAYER)
                  ? set({ map_layer: v.slice(LAYER.length), region: undefined })
                  : set({
                      region: v === 'auto' ? undefined : (v as MapRegion),
                      map_layer: undefined,
                    })
              }
              options={[
                { value: 'auto', label: $t('Automatique') },
                { value: 'world', label: $t('Pays du monde') },
                { value: 'fr-regions', label: $t('Régions de France') },
                { value: 'fr-departements', label: $t('Départements de France') },
                ...(layers ?? []).map((l) => ({ value: LAYER + l.id, label: l.name })),
                // A layer since deleted, or of another space: still named, not lost.
                ...(settings.map_layer && !layers?.some((l) => l.id === settings.map_layer)
                  ? [{ value: LAYER + settings.map_layer, label: $t('Découpage personnalisé') }]
                  : []),
              ]}
              aria-label={$t('Découpage')}
              className="w-full"
            />
            {me?.is_admin ? (
              <Link
                href="/admin/maps"
                className="mt-1 inline-block text-xs text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
              >
                {$t('Gérer les découpages…')}
              </Link>
            ) : null}
          </Field>
        ) : (
          <div className="grid grid-cols-2 gap-2">
            <Field label={$t('Latitude')}>
              <Choice
                value={plan?.lat?.name ?? settings.latitude ?? null}
                onValueChange={(v) => set({ latitude: v })}
                options={numeric.map(column)}
                aria-label={$t('Latitude')}
                className="w-full"
              />
            </Field>
            <Field label={$t('Longitude')}>
              <Choice
                value={plan?.lon?.name ?? settings.longitude ?? null}
                onValueChange={(v) => set({ longitude: v })}
                options={numeric.map(column)}
                aria-label={$t('Longitude')}
                className="w-full"
              />
            </Field>
          </div>
        )}
        <Field label={mode === 'areas' ? $t('Mesure (couleur)') : $t('Mesure (taille)')}>
          <Choice
            value={plan?.metric?.name ?? settings.metrics?.[0] ?? NONE}
            onValueChange={(v) => set({ metrics: v === NONE ? undefined : [v] })}
            options={[
              ...(mode === 'points' ? [{ value: NONE, label: $t('Aucune') }] : []),
              ...numeric.map(column),
            ]}
            aria-label={$t('Mesure')}
            className="w-full"
          />
        </Field>
        <Toggle
          label={$t('Légende')}
          checked={settings.legend !== false}
          onChange={(v) => set({ legend: v ? undefined : false })}
        />
      </Section>

      {instance === 'off' ? null : (
        <Section title={$t('Fond de carte')}>
          {instance ? (
            <Toggle
              label={$t('Fond de carte de l’instance')}
              checked={settings.basemap !== 'none'}
              onChange={(v) => set({ basemap: v ? undefined : 'none' })}
            />
          ) : (
            <>
              <BasemapPicker
                value={settings.basemap}
                onChange={(b) => set({ basemap: b })}
                inherit={{ basemap: theme?.basemap ?? 'plain', name: theme?.name }}
                carto={me?.map_carto_key ?? null}
                accent={theme?.accent}
              />
              {me?.map_carto_key && (settings.basemap ?? theme?.basemap ?? 'plain') === 'plain' ? (
                <Toggle
                  label={$t('Noms des villes et des pays')}
                  checked={settings.basemap_labels !== false}
                  onChange={(v) => set({ basemap_labels: v ? undefined : false })}
                />
              ) : null}
            </>
          )}
        </Section>
      )}

      {plan?.color ? null : (
        <Section title={$t('Couleur')}>
          <div className="flex flex-wrap gap-1.5">
            {/* The first is the palette's — the theme's: kept unset, it follows it. */}
            {schemeColors(look.scheme, look.colors, false, 8).map((c, i) => (
              <button
                key={c}
                type="button"
                onClick={() => set({ color: i === 0 || settings.color === c ? undefined : c })}
                className={cn(
                  'size-6 rounded-full border-2',
                  (settings.color ? settings.color === c : i === 0)
                    ? 'border-foreground'
                    : 'border-transparent',
                )}
                style={{ background: c }}
                aria-label={c}
                title={i === 0 ? $t('Celle de la palette, qui suit le thème') : c}
              />
            ))}
          </div>
        </Section>
      )}
    </>
  )
}

/**
 * The format of each number column, chosen for this visualization over the column's own: its
 * decimals, a percentage… Previewed on its first values.
 */
function ColumnNumberFormats({
  columns,
  result,
  settings,
  set,
}: {
  columns: readonly ResultColumn[]
  result: Result | null
  settings: VisualizationSettings
  set: (patch: Partial<VisualizationSettings>) => void
}) {
  const formats = settings.column_formats ?? {}
  const labels = settings.column_labels ?? {}
  const change = (name: string, format: ColumnFormat) => {
    const { [name]: _gone, ...others } = formats
    const next = Object.keys(format).length ? { ...others, [name]: format } : others
    set({ column_formats: Object.keys(next).length ? next : undefined })
  }
  const valuesOf = (c: ResultColumn) => {
    const at = result ? result.columns.indexOf(c) : -1
    return at < 0 || !result ? [] : result.rows.slice(0, 20).map((r) => r[at])
  }
  return (
    <Section
      title={$t('Format des nombres')}
      open={false}
      changed={Object.keys(formats).length > 0}
    >
      <div className="space-y-1">
        {columns.map((c) => {
          const own = formats[c.name]
          const first = valuesOf(c).find((v) => v !== null && v !== undefined)
          return (
            <Popover key={c.name}>
              <PopoverTrigger asChild>
                <button
                  type="button"
                  className="flex w-full items-center gap-2 rounded-md border px-2 py-1.5 text-left text-sm hover:bg-accent"
                >
                  <Hash className="size-3.5 shrink-0 text-muted-foreground" />
                  <span className="min-w-0 flex-1 truncate">{labels[c.name] || c.label}</span>
                  {first !== undefined ? (
                    <span className="shrink-0 text-xs text-muted-foreground tabular-nums">
                      {formatValue(first, {
                        ...c,
                        format: { ...(c.format ?? {}), ...(own ?? {}) },
                      })}
                    </span>
                  ) : null}
                  {own ? (
                    <span
                      className="size-1.5 shrink-0 rounded-full bg-primary"
                      aria-label={$t('Format modifié')}
                    />
                  ) : null}
                </button>
              </PopoverTrigger>
              <PopoverContent align="start" className="w-80 space-y-3 p-3">
                <div className="truncate text-sm font-semibold">{labels[c.name] || c.label}</div>
                <NumberFormatPicker
                  base={c}
                  value={own ?? {}}
                  onChange={(f) => change(c.name, f)}
                  samples={valuesOf(c)}
                />
                {own ? (
                  <button
                    type="button"
                    onClick={() => change(c.name, {})}
                    className="text-xs text-muted-foreground hover:text-foreground hover:underline"
                  >
                    {$t('Le format de la colonne')}
                  </button>
                ) : null}
              </PopoverContent>
            </Popover>
          )
        })}
      </div>
      <p className="text-xs text-muted-foreground">
        {$t('Choisi ici pour cette visualisation, il passe avant celui de la colonne.')}
      </p>
    </Section>
  )
}

/**
 * The periods of the dated columns — a week, a month — in full, by their number or short: on an
 * axis, `S40` says more in less room than `sem. du 28 sept. 2026`.
 */
function ColumnPeriodFormats({
  result,
  settings,
  set,
}: {
  result: Result | null
  settings: VisualizationSettings
  set: (patch: Partial<VisualizationSettings>) => void
}) {
  const read = useMemo(() => (result ? withTemporalUnits(result) : null), [result])
  const columns =
    read?.columns.filter(
      (c) => !c.hidden && (c.type === 'date' || (c.type === 'datetime' && !!c.unit)),
    ) ?? []
  if (!read || !columns.length) return null
  const formats = settings.column_formats ?? {}
  const labels = settings.column_labels ?? {}
  const change = (name: string, style: PeriodStyle) => {
    const { period_style: _old, ...rest } = formats[name] ?? {}
    const own: ColumnFormat = style === 'default' ? rest : { ...rest, period_style: style }
    const { [name]: _gone, ...others } = formats
    const next = Object.keys(own).length ? { ...others, [name]: own } : others
    set({ column_formats: Object.keys(next).length ? next : undefined })
  }
  return (
    <Section
      title={$t('Format des périodes')}
      open={false}
      changed={columns.some((c) => formats[c.name]?.period_style)}
    >
      {columns.map((c) => {
        const at = read.columns.indexOf(c)
        const first = read.rows.map((r) => r[at]).find((v) => v !== null && v !== undefined)
        const sample = (period_style: PeriodStyle) =>
          first === undefined
            ? undefined
            : formatValue(first, {
                ...c,
                format: { ...(c.format ?? {}), ...(formats[c.name] ?? {}), period_style },
              })
        return (
          <Field key={c.name} label={labels[c.name] || c.label}>
            <Segmented
              aria-label={labels[c.name] || c.label}
              value={formats[c.name]?.period_style ?? 'default'}
              onValueChange={(v) => change(c.name, v)}
              options={[
                { value: 'default', label: $t('Complet'), hint: sample('default') },
                { value: 'number', label: $t('Numéro'), hint: sample('number') },
                { value: 'short', label: $t('Court'), hint: sample('short') },
              ]}
            />
          </Field>
        )
      })}
      <p className="text-xs text-muted-foreground">
        {$t('Numéro : S40 2026, 09/2026. Court : S40, sept., sans l’année.')}
      </p>
    </Section>
  )
}

/** Where a legend stands and how it reads; `own` the side the chart gives it unasked. */
function LegendSettings({
  settings,
  set,
  own,
  clickable,
}: {
  settings: VisualizationSettings
  set: (p: Partial<VisualizationSettings>) => void
  own: 'top' | 'bottom' | 'right'
  clickable: boolean
}) {
  const shown = settings.legend !== false
  const side =
    settings.legend_position && settings.legend_position !== 'auto' ? settings.legend_position : own
  const vertical = side === 'left' || side === 'right'
  const align =
    settings.legend_align ??
    (side === own ? (own === 'top' ? 'start' : 'center') : side === 'top' ? 'start' : 'center')
  return (
    <Section title={$t('Légende')}>
      <Toggle
        label={$t('Afficher la légende')}
        checked={shown}
        onChange={(v) => set({ legend: v })}
      />
      {shown ? (
        <>
          <Field label={$t('Position')}>
            <Segmented
              value={side}
              // Moved, it starts where that side reads best: the alignment chosen for another does not follow.
              onValueChange={(v) =>
                set({ legend_position: v === own ? undefined : v, legend_align: undefined })
              }
              options={[
                { value: 'top', label: $t('En haut'), icon: PanelTop },
                { value: 'bottom', label: $t('En bas'), icon: PanelBottom },
                { value: 'left', label: $t('À gauche'), icon: PanelLeft },
                { value: 'right', label: $t('À droite'), icon: PanelRight },
              ]}
              aria-label={$t('Position de la légende')}
            />
          </Field>
          <Field label={$t('Alignement')}>
            <Segmented
              value={align}
              onValueChange={(v) => set({ legend_align: v })}
              options={
                vertical
                  ? [
                      { value: 'start', label: $t('En haut'), icon: AlignVerticalJustifyStart },
                      { value: 'center', label: $t('Au milieu'), icon: AlignVerticalJustifyCenter },
                      { value: 'end', label: $t('En bas'), icon: AlignVerticalJustifyEnd },
                    ]
                  : [
                      { value: 'start', label: $t('À gauche'), icon: AlignLeft },
                      { value: 'center', label: $t('Au centre'), icon: AlignCenter },
                      { value: 'end', label: $t('À droite'), icon: AlignRight },
                    ]
              }
              aria-label={$t('Alignement de la légende')}
            />
          </Field>
          <Field label={$t('Symbole')}>
            <Segmented
              value={settings.legend_icon ?? 'auto'}
              onValueChange={(v) => set({ legend_icon: v === 'auto' ? undefined : v })}
              options={[
                { value: 'auto', label: $t('Auto'), icon: Wand2, hint: $t('Celui du graphique') },
                { value: 'circle', label: $t('Rond'), icon: Circle },
                { value: 'roundRect', label: $t('Carré'), icon: Square },
                { value: 'line', label: $t('Trait'), icon: Minus },
              ]}
              aria-label={$t('Symbole de la légende')}
            />
          </Field>
          {clickable ? (
            <div className="space-y-1">
              <Toggle
                label={$t('Masquer une série d’un clic')}
                checked={settings.legend_toggle !== false}
                onChange={(v) => set({ legend_toggle: v ? undefined : false })}
              />
              <p className="flex items-start gap-1.5 text-[11px] text-muted-foreground">
                <MousePointerClick className="mt-px size-3 shrink-0" />
                {$t('Un clic sur un nom de la légende masque ou réaffiche sa série.')}
              </p>
            </div>
          ) : null}
        </>
      ) : null}
    </Section>
  )
}

/** The colours offered for a gauge's zones. */
const ZONE_COLORS = [
  LOOK_HEX.red,
  '#f59e0b',
  LOOK_HEX.green,
  LOOK_HEX.blue,
  LOOK_HEX.purple,
  '#a1a1aa',
] as const

/**
 * A gauge's shape, its range, and its zones: up to each bound, a colour — the band shows them, the
 * value takes that of the zone it falls in.
 */
function GaugeSettings({
  settings,
  set,
  value,
}: {
  settings: VisualizationSettings
  set: (p: Partial<VisualizationSettings>) => void
  value: number
}) {
  const num = (v: string) => (v === '' ? null : Number(v))
  const style = settings.gauge_style ?? 'arc'
  const min = settings.min ?? 0
  const max = gaugeMax(settings, value)
  return (
    <>
      <Section title={$t('Jauge')}>
        <Field label={$t('Forme')}>
          <Segmented
            value={style}
            onValueChange={(v) => set({ gauge_style: v === 'arc' ? undefined : v })}
            options={[
              { value: 'arc', label: $t('Arc'), icon: IconGaugeArc },
              {
                value: 'needle',
                label: $t('Compteur'),
                icon: IconGaugeNeedle,
                hint: $t('Un cadran gradué et son aiguille'),
              },
              { value: 'half', label: $t('Demi-cercle'), icon: IconGaugeHalf },
              { value: 'ring', label: $t('Anneau'), icon: IconGaugeRing },
            ]}
            aria-label={$t('Forme de la jauge')}
          />
        </Field>
        <Field label={$t('Épaisseur')}>
          <Segmented
            value={settings.gauge_width ?? 'normal'}
            onValueChange={(v) => set({ gauge_width: v === 'normal' ? undefined : v })}
            options={[
              { value: 'thin', label: $t('Fine'), icon: IconRingThin },
              { value: 'normal', label: $t('Normale'), icon: IconRingNormal },
              { value: 'thick', label: $t('Épaisse'), icon: IconRingThick },
            ]}
            aria-label={$t('Épaisseur de la jauge')}
          />
        </Field>
        <div className="grid grid-cols-2 gap-2">
          <Field label={$t('Minimum')}>
            <Input
              type="number"
              value={settings.min ?? ''}
              placeholder="0"
              onChange={(e) => set({ min: num(e.target.value) })}
              className="h-8"
            />
          </Field>
          <Field label={$t('Maximum')}>
            <Input
              type="number"
              value={settings.max ?? ''}
              placeholder={$t('auto')}
              onChange={(e) => set({ max: num(e.target.value) })}
              className="h-8"
            />
          </Field>
        </div>
        {style !== 'ring' ? (
          <Toggle
            label={$t('Graduations')}
            checked={settings.gauge_scale ?? style === 'needle'}
            onChange={(v) => set({ gauge_scale: v === (style === 'needle') ? undefined : v })}
          />
        ) : null}
        <Toggle
          label={$t('Nom de la mesure sous la valeur')}
          checked={!!settings.gauge_label}
          onChange={(v) => set({ gauge_label: v || undefined })}
        />
      </Section>
      <ColorZones
        settings={settings}
        set={set}
        min={min}
        max={max}
        empty={$t('Colorez la jauge selon la valeur : rouge sous un seuil, vert au-delà…')}
      />
    </>
  )
}

/** The colour zones of a gauge or a number: the value takes the colour of the zone it falls in. */
/** A number's large pictogram: which, its colour, its shape, its side. */
function NumberIcon({
  settings,
  set,
}: {
  settings: VisualizationSettings
  set: (p: Partial<VisualizationSettings>) => void
}) {
  return (
    <Section title={$t('Picto')} open={!!settings.icon} changed={!!settings.icon}>
      <div className="flex items-center gap-2">
        <IconPicker
          value={settings.icon}
          onChange={(icon) => set({ icon: icon ?? undefined })}
          color={settings.icon_color ?? null}
          onColorChange={(c) => set({ icon_color: c ?? undefined })}
        />
        <span className="text-xs text-muted-foreground">
          {$t('Affiché en grand à côté du nombre.')}
        </span>
      </div>
      {settings.icon ? (
        <>
          <Field label={$t('Forme')}>
            <Segmented
              value={settings.icon_style ?? 'tile'}
              onValueChange={(v) => set({ icon_style: v })}
              options={[
                { value: 'tile', label: $t('Tuile') },
                { value: 'circle', label: $t('Rond') },
                { value: 'plain', label: $t('Seul') },
              ]}
              aria-label={$t('Forme')}
            />
          </Field>
          <Field label={$t('Côté')}>
            <Segmented
              value={settings.icon_side ?? 'left'}
              onValueChange={(v) => set({ icon_side: v })}
              options={[
                { value: 'left', label: $t('À gauche') },
                { value: 'right', label: $t('À droite') },
              ]}
              aria-label={$t('Côté')}
            />
          </Field>
        </>
      ) : null}
    </Section>
  )
}

function ColorZones({
  settings,
  set,
  min,
  max,
  empty,
}: {
  settings: VisualizationSettings
  set: (p: Partial<VisualizationSettings>) => void
  min: number
  max: number
  empty: string
}) {
  const num = (v: string) => (v === '' ? null : Number(v))
  const zones = settings.gauge_zones ?? []
  const setZones = (next: GaugeZone[]) =>
    set(next.length ? { gauge_zones: next } : { gauge_zones: undefined, card_tint: undefined })
  // Thirds of the range, rounded: red, orange, green — or the other way round.
  const third = (k: number) => Math.round((min + ((max - min) * k) / 3) * 100) / 100
  const preset = (colors: readonly string[]) =>
    setZones([
      { to: third(1), color: colors[0] as string },
      { to: third(2), color: colors[1] as string },
      { to: null, color: colors[2] as string },
    ])
  const bounded = zones.filter((z) => z.to !== null)
  const last = zones.find((z) => z.to === null)
  return (
    <Section title={$t('Zones de couleur')} open={zones.length > 0}>
      {zones.length ? (
        <div className="space-y-1.5">
          {bounded.map((z, i) => (
            <div key={i} className="flex items-center gap-1.5">
              <span className="w-11 shrink-0 text-xs text-muted-foreground">{$t('jusqu’à')}</span>
              <Input
                type="number"
                value={z.to ?? ''}
                onChange={(e) =>
                  setZones(zones.map((x) => (x === z ? { ...x, to: num(e.target.value) ?? 0 } : x)))
                }
                className="h-7 w-18 shrink-0 px-2 text-xs"
                aria-label={$t('Borne de la zone')}
              />
              <ZoneColor
                value={z.color}
                onChange={(color) => setZones(zones.map((x) => (x === z ? { ...x, color } : x)))}
              />
              <button
                type="button"
                onClick={() => setZones(zones.filter((x) => x !== z))}
                className="ml-auto shrink-0 rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground"
                aria-label={$t('Retirer la zone')}
              >
                <X className="size-3.5" />
              </button>
            </div>
          ))}
          <div className="flex items-center gap-1.5">
            <span className="w-11 shrink-0 text-xs text-muted-foreground">
              {bounded.length ? $t('au-delà') : $t('partout')}
            </span>
            <span className="w-18 shrink-0" />
            <ZoneColor
              value={last?.color ?? (LOOK_HEX.green as string)}
              onChange={(color) => setZones([...bounded, { to: null, color }])}
            />
          </div>
        </div>
      ) : (
        <p className="text-xs text-muted-foreground">{empty}</p>
      )}
      <div className="flex flex-wrap gap-1.5">
        <button
          type="button"
          onClick={() => {
            const top = bounded.at(-1)?.to ?? min
            const to = Math.round((top + (max - top) / 2) * 100) / 100
            setZones([
              ...bounded,
              { to, color: ZONE_COLORS[bounded.length % ZONE_COLORS.length] as string },
              ...(last ? [last] : [{ to: null, color: LOOK_HEX.green as string }]),
            ])
          }}
          className="inline-flex h-7 items-center gap-1 rounded-md border px-2 text-xs hover:bg-accent"
        >
          <Plus className="size-3" />
          {$t('Ajouter une zone')}
        </button>
        <Hint label={$t('Rouge, orange puis vert, par tiers')}>
          <button
            type="button"
            onClick={() => preset([LOOK_HEX.red, '#f59e0b', LOOK_HEX.green])}
            className="inline-flex h-7 items-center gap-1.5 rounded-md border px-2 text-xs hover:bg-accent"
            aria-label={$t('Rouge, orange puis vert, par tiers')}
          >
            <Swatches colors={[LOOK_HEX.red, '#f59e0b', LOOK_HEX.green]} className="w-9" />
          </button>
        </Hint>
        <Hint label={$t('Vert, orange puis rouge, par tiers : plus bas est mieux')}>
          <button
            type="button"
            onClick={() => preset([LOOK_HEX.green, '#f59e0b', LOOK_HEX.red])}
            className="inline-flex h-7 items-center gap-1.5 rounded-md border px-2 text-xs hover:bg-accent"
            aria-label={$t('Vert, orange puis rouge, par tiers : plus bas est mieux')}
          >
            <Swatches colors={[LOOK_HEX.green, '#f59e0b', LOOK_HEX.red]} className="w-9" />
          </button>
        </Hint>
        {zones.length ? (
          <button
            type="button"
            onClick={() => setZones([])}
            className="inline-flex h-7 items-center rounded-md px-2 text-xs text-muted-foreground hover:text-foreground hover:underline"
          >
            {$t('Sans zones')}
          </button>
        ) : null}
      </div>
      {zones.length ? (
        <Toggle
          label={$t('Colorer aussi le fond de la carte')}
          checked={!!settings.card_tint}
          onChange={(v) => set({ card_tint: v || undefined })}
        />
      ) : null}
    </Section>
  )
}

function ZoneColor({ value, onChange }: { value: string; onChange: (c: string) => void }) {
  return (
    <div className="flex shrink-0 items-center gap-[3px]">
      {ZONE_COLORS.map((c) => (
        <button
          key={c}
          type="button"
          onClick={() => onChange(c)}
          className={cn(
            'size-3.5 rounded-full border-2',
            value === c ? 'border-foreground' : 'border-transparent',
          )}
          style={{ background: c }}
          aria-label={c}
        />
      ))}
      <span
        className={cn(
          'relative size-3.5 overflow-hidden rounded-full border-2',
          ZONE_COLORS.includes(value) ? 'border-dashed border-border' : 'border-foreground',
        )}
        style={ZONE_COLORS.includes(value) ? undefined : { background: value }}
      >
        <input
          type="color"
          value={/^#[0-9a-f]{6}$/i.test(value) ? value : '#52525b'}
          onChange={(e) => onChange(e.target.value)}
          className="absolute inset-0 cursor-pointer opacity-0"
          aria-label={$t('Autre couleur')}
        />
      </span>
    </div>
  )
}

/** The colours offered for the texts: the greys of the page, then those of the looks. */
const TEXT_COLORS = [
  '#18181b',
  '#52525b',
  '#a1a1aa',
  '#ffffff',
  LOOK_HEX.blue,
  LOOK_HEX.green,
  LOOK_HEX.red,
  LOOK_HEX.purple,
] as const

/** A chart's texts: their font, their size, their colour — the theme's when nothing is chosen. */
function TextSettings({
  settings,
  set,
}: {
  settings: VisualizationSettings
  set: (p: Partial<VisualizationSettings>) => void
}) {
  const color = settings.text_color
  return (
    <Section
      title={$t('Textes')}
      open={false}
      changed={!!settings.text_font || !!settings.text_size || !!color}
    >
      <Field label={$t('Police')}>
        <Choice
          value={settings.text_font ?? ''}
          onValueChange={(v) => {
            if (v) loadFont(v)
            set({ text_font: v || undefined })
          }}
          options={[
            { value: '', label: $t('Celle du thème') },
            ...THEME_FONTS.map((f) => ({ value: f, label: f })),
          ]}
          aria-label={$t('Police')}
          searchable
          className="w-full"
        />
      </Field>
      <Field label={$t('Taille')}>
        <Segmented
          value={settings.text_size ?? 'md'}
          onValueChange={(v) => set({ text_size: v === 'md' ? undefined : (v as TextSize) })}
          aria-label={$t('Taille des textes')}
          options={TEXT_SIZES.map((k) => ({
            value: k,
            label: { sm: 'S', md: 'M', lg: 'L', xl: 'XL' }[k],
          }))}
        />
      </Field>
      <Field label={$t('Couleur')}>
        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            onClick={() => set({ text_color: undefined })}
            className={cn(
              'h-6 rounded-full border-2 px-2 text-[11px]',
              !color ? 'border-foreground' : 'border-border text-muted-foreground',
            )}
          >
            {$t('Auto')}
          </button>
          {TEXT_COLORS.map((c) => (
            <button
              key={c}
              type="button"
              onClick={() => set({ text_color: c })}
              className={cn(
                'size-6 rounded-full border-2',
                color === c ? 'border-primary' : 'border-border',
              )}
              style={{ background: c }}
              aria-label={c}
            />
          ))}
          <span
            className="relative size-6 overflow-hidden rounded-full border-2 border-dashed border-border"
            style={
              color && !(TEXT_COLORS as readonly string[]).includes(color)
                ? { background: color, borderStyle: 'solid' }
                : undefined
            }
          >
            <input
              type="color"
              value={color ?? '#52525b'}
              onChange={(e) => set({ text_color: e.target.value })}
              className="absolute inset-0 cursor-pointer opacity-0"
              aria-label={$t('Autre couleur')}
            />
          </span>
        </div>
      </Field>
    </Section>
  )
}

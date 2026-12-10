/**
 * Des résultats aux graphiques : choisir la forme, répartir dimensions et mesures, construire
 * les options ECharts. Règles (guide dataviz) : couleurs catégorielles dans un ordre fixe,
 * jamais recyclées ; un seul axe des ordonnées ; marques fines ; légende dès deux séries ;
 * grille discrète ; info-bulle partout.
 */

import type {
  BarFill,
  ResultColumn,
  TemporalUnit,
  VisualizationSettings,
  VisualizationType,
} from '@eodia/contracts'
import { TEXT_SCALE } from '@eodia/contracts'
import type { EChartsOption, SeriesOption } from 'echarts'
import { FORECAST_UNITS, type Forecast, forecast, nextPeriods } from './forecast'
import { figureFormat, formatValue, LOOK_HEX, parseDate } from './format'
import { mapPlan } from './geo'
import { $t, intlLocale, msg } from './i18n'
import { readableMentions } from './mentions'
import { PALETTES, schemeColors } from './palettes'
import { weekStart } from './preferences'

/** Validated categorical order (light / dark), never cycled past eight — see `palettes.ts`. */
export const SERIES_LIGHT = PALETTES.eodia.light
export const SERIES_DARK = PALETTES.eodia.dark
const OTHER = { light: '#a1a1aa', dark: '#71717a' }
export const SEQUENTIAL = [
  '#cde2fb',
  '#9ec5f4',
  '#6da7ec',
  '#3987e5',
  '#256abf',
  '#184f95',
  '#0d366b',
]

export interface Theme {
  readonly dark: boolean
  /** The font of the charts — a theme's; by default, the page's. */
  readonly font?: string
  /** The colour of the texts, `#rrggbb`, rather than the greys of the mode. */
  readonly textColor?: string
  /** False for a printed page: the charts are drawn at once, in their final state. */
  readonly animation?: boolean
  /** False once a chart's entrance was played: drawn at once, but still moving to new values. */
  readonly entrance?: boolean
  /** A theme's bars: their fill and their corner radius. */
  readonly barFill?: BarFill
  readonly barRadius?: number
}

/** The fill of bars: hatched (a pattern of light stripes over the colour), or fading to their base. */
function barFill(
  fill: BarFill | undefined,
  color: string,
  horizontal = false,
): { color?: unknown; decal?: unknown } {
  if (fill === 'hatched') {
    return {
      decal: {
        symbol: 'rect',
        symbolSize: 1,
        dashArrayX: [1, 0],
        dashArrayY: [2, 5],
        rotation: -Math.PI / 4,
        color: 'rgba(255,255,255,0.38)',
      },
    }
  }
  if (fill === 'gradient' && /^#[0-9a-f]{6}$/i.test(color)) {
    return {
      color: {
        type: 'linear',
        x: 0,
        y: 0,
        x2: horizontal ? 1 : 0,
        y2: horizontal ? 0 : 1,
        colorStops: horizontal
          ? [
              { offset: 0, color: alpha(color, 0.45) },
              { offset: 1, color },
            ]
          : [
              { offset: 0, color },
              { offset: 1, color: alpha(color, 0.45) },
            ],
      },
    }
  }
  return {}
}

const ink = (t: Theme) => ({
  primary: t.textColor ?? (t.dark ? '#f4f4f5' : '#18181b'),
  secondary: t.textColor ?? (t.dark ? '#a1a1aa' : '#52525b'),
  // A colour of one's own keeps its faint texts faint: the same, two thirds opaque.
  muted: t.textColor ? `${t.textColor}aa` : t.dark ? '#71717a' : '#a1a1aa',
  grid: t.dark ? '#26262a' : '#f0f0f3',
  surface: t.dark ? '#18181b' : '#ffffff',
})

export const seriesColor = (i: number, t: Theme) =>
  (t.dark ? SERIES_DARK : SERIES_LIGHT)[i] ?? (t.dark ? OTHER.dark : OTHER.light)

/** The `i`-th colour of the chart's palette for `count` series; past its end, « Autres » grey. */
function paletteOf(settings: VisualizationSettings, t: Theme, count: number) {
  const colors = schemeColors(settings.scheme, settings.colors, t.dark, count)
  return (i: number) => colors[i] ?? (t.dark ? OTHER.dark : OTHER.light)
}

/** The category that sums the ones left out: a click on it filters nothing. */
export const OTHER_CATEGORY = Symbol('autres')

/** A hex colour with an alpha, for fades. */
const alpha = (hex: string, a: number) =>
  /^#[0-9a-f]{6}$/i.test(hex)
    ? `${hex}${Math.round(a * 255)
        .toString(16)
        .padStart(2, '0')}`
    : hex

export interface Result {
  readonly columns: readonly ResultColumn[]
  readonly rows: ReadonlyArray<readonly unknown[]>
  /** Values' looks by column id: a value with a colour of its own keeps it in every chart. */
  readonly looks?: Readonly<
    Record<string, readonly { readonly value: string; readonly color?: string | null }[]>
  >
}

/** The colour a value was given in « Structure », if any. */
function valueColor(
  result: Result,
  col: ResultColumn | undefined,
  raw: unknown,
): string | undefined {
  const id = col?.source?.column
  if (!id || raw === null || raw === undefined) return undefined
  const name = result.looks?.[id]?.find((l) => l.value === String(raw))?.color
  return name ? LOOK_HEX[name as keyof typeof LOOK_HEX] : undefined
}

const isNumeric = (c: ResultColumn) => c.type === 'number' && !c.unit
const isTemporal = (c: ResultColumn) => c.type === 'date' || c.type === 'datetime'

/**
 * Dates a SQL query gives without their grain — `date_trunc('month', …)` is a timestamp — read at
 * it: all at midnight on the 1st of January, years; on the 1st, months; at midnight, days.
 */
export function withTemporalUnits<R extends Result>(result: R): R {
  let changed = false
  const columns = result.columns.map((c, i) => {
    if (c.unit || (c.type !== 'date' && c.type !== 'datetime')) return c
    const ds = result.rows
      .map((r) => r[i])
      .filter((v) => v !== null && v !== undefined && v !== '')
      .map((v) => parseDate(String(v)))
    if (ds.length < 2 || !ds.every((d): d is Date => d !== null)) return c
    if (!ds.every((d) => d.getHours() === 0 && d.getMinutes() === 0 && d.getSeconds() === 0))
      return c
    const unit: TemporalUnit = ds.every((d) => d.getDate() === 1 && d.getMonth() === 0)
      ? 'year'
      : ds.every((d) => d.getDate() === 1)
        ? 'month'
        : 'day'
    // A date at the day already reads as one.
    if (unit === 'day' && c.type === 'date') return c
    changed = true
    return { ...c, unit }
  })
  return changed ? { ...result, columns } : result
}

/** Which columns are dimensions and which are measures, by settings or by their kind. */
export function roles(
  result: Result,
  settings: VisualizationSettings = {},
): { dims: ResultColumn[]; metrics: ResultColumn[] } {
  const by = (names: readonly string[] | undefined) =>
    (names ?? [])
      .map((n) => result.columns.find((c) => c.name === n))
      .filter((c): c is ResultColumn => !!c)
  const visible = result.columns.filter((c) => !c.hidden)
  let dims = by(settings.dimensions)
  let metrics = by(settings.metrics)
  if (dims.length === 0) {
    dims = visible.filter((c) => c.role === 'dimension')
    if (dims.length === 0)
      dims = visible
        .filter((c) => c.role !== 'metric' && (!isNumeric(c) || isTemporal(c)))
        .slice(0, 2)
    // A column with one value on every row — the year of a query by month — is neither an axis nor
    // a split: left out, as long as another one varies.
    if (dims.length > 1 && result.rows.length > 1) {
      const varies = (c: ResultColumn) => {
        const i = result.columns.indexOf(c)
        return new Set(result.rows.map((r) => String(r[i]))).size > 1
      }
      const varying = dims.filter(varies)
      if (varying.length) dims = varying
    }
  }
  if (metrics.length === 0) {
    metrics = visible.filter((c) => c.role === 'metric')
    if (metrics.length === 0)
      metrics = visible.filter(
        (c) => isNumeric(c) && !dims.includes(c) && c.semantic !== 'pk' && c.semantic !== 'fk',
      )
  }
  return { dims, metrics }
}

/** The visualization a result suggests: a number, a curve over time, bars by category, a table. */
export function autoVisualization(result: Result): VisualizationType {
  const { dims, metrics } = roles(result)
  if (result.rows.length === 1 && metrics.length >= 1 && dims.length === 0) return 'scalar'
  if (metrics.length === 0) return 'table'
  if (dims.length === 1 && dims[0] && isTemporal(dims[0]))
    return result.rows.length > 1 ? 'line' : 'scalar'
  if (dims.length === 1 && result.rows.length <= 6 && metrics.length === 1) return 'pie'
  if (dims.length >= 1 && dims.length <= 2 && result.rows.length <= 60)
    return dims[0] && isTemporal(dims[0]) ? 'line' : 'bar'
  return 'table'
}

/** Which visualizations make sense for a result. */
export function vizFits(type: VisualizationType, result: Result): boolean {
  const { dims, metrics } = roles(result)
  switch (type) {
    case 'table':
      return true
    case 'scalar':
    case 'progress':
    case 'gauge':
      return metrics.length >= 1
    case 'trend':
      return metrics.length >= 1 && dims.length >= 1 && !!dims[0] && isTemporal(dims[0])
    case 'pie':
    case 'funnel':
      return metrics.length >= 1 && dims.length >= 1
    case 'scatter':
    case 'bubble':
      return metrics.length >= 2 || (metrics.length >= 1 && dims.length >= 1)
    case 'radar': {
      // Three to thirty spokes: fewer is not a shape, more is not readable.
      const d = dims[0]
      if (!d || metrics.length < 1) return false
      const i = result.columns.indexOf(d)
      const n = new Set(result.rows.map((r) => String(r[i]))).size
      return n >= 3 && n <= 30
    }
    case 'bar_race':
    case 'line_race': {
      // A period that moves on, and things that compete: a second dimension, or several measures.
      const time = dims.find(isTemporal)
      if (!time || metrics.length < 1) return false
      const i = result.columns.indexOf(time)
      return (
        new Set(result.rows.map((r) => keyOf(r[i]))).size >= 2 &&
        (dims.length >= 2 || metrics.length >= 2 || type === 'line_race')
      )
    }
    case 'treemap':
      return metrics.length >= 1 && dims.length >= 1
    case 'sankey':
      return metrics.length >= 1 && dims.length >= 2
    case 'candlestick':
      return metrics.length >= 4 && dims.length >= 1
    case 'calendar':
      return metrics.length >= 1 && result.columns.some(isTemporal)
    case 'pivot':
      return dims.length >= 2 && metrics.length >= 1
    case 'map':
      return mapPlan(result, {}) !== null
    default:
      return metrics.length >= 1 && dims.length >= 1
  }
}

export const VIZ_LABELS: Record<VisualizationType, string> = {
  table: msg('Tableau'),
  scalar: msg('Nombre'),
  trend: msg('Tendance'),
  progress: msg('Progression'),
  gauge: msg('Jauge'),
  bar: msg('Barres'),
  row: msg('Barres horizontales'),
  line: msg('Lignes||type de graphique : des courbes'),
  area: msg('Aires'),
  combo: msg('Combiné'),
  pie: msg('Camembert'),
  scatter: msg('Nuage de points'),
  bubble: msg('Bulles'),
  funnel: msg('Entonnoir'),
  radar: msg('Radar'),
  polar: msg('Barres polaires'),
  bar_race: msg('Course de barres'),
  line_race: msg('Course de courbes'),
  treemap: msg('Mosaïque||type de graphique : des rectangles proportionnels (treemap)'),
  sankey: msg('Flux (Sankey)'),
  candlestick: msg('Chandeliers'),
  calendar: msg('Calendrier'),
  pivot: msg('Tableau croisé'),
  map: msg('Carte||type de graphique : une carte géographique'),
}

const keyOf = (v: unknown) => (v === null || v === undefined ? '∅' : String(v))

/** Series of a cartesian chart: one per measure, or one per value of the second dimension. */
function cartesian(result: Result, settings: VisualizationSettings) {
  const { dims, metrics } = roles(result, settings)
  const x = dims[0]
  const split = dims[1]
  const xi = x ? result.columns.indexOf(x) : -1
  const categories: unknown[] = []
  const seen = new Set<string>()
  for (const row of result.rows) {
    const k = keyOf(row[xi])
    if (!seen.has(k)) {
      seen.add(k)
      categories.push(row[xi])
    }
  }
  const index = new Map(categories.map((c, i) => [keyOf(c), i]))
  type S = {
    name: string
    key: string
    metric: ResultColumn
    values: (number | null)[]
    look?: string
    raw?: unknown
    /** Its palette colour, by its place in the result: it keeps it when the series move. */
    slot?: number
  }
  const series: S[] = []
  if (split && metrics[0]) {
    const si = result.columns.indexOf(split)
    const mi = result.columns.indexOf(metrics[0])
    const bySplit = new Map<string, S>()
    // Totals decide which split values keep a colour; the rest fold into « Autres ».
    const totals = new Map<string, number>()
    for (const row of result.rows)
      totals.set(keyOf(row[si]), (totals.get(keyOf(row[si])) ?? 0) + Math.abs(Number(row[mi]) || 0))
    const kept = new Set(
      [...totals.entries()]
        .sort((a, b) => b[1] - a[1])
        .slice(0, 7)
        .map(([k]) => k),
    )
    const fold = totals.size > 8
    for (const row of result.rows) {
      const raw = keyOf(row[si])
      const k = fold && !kept.has(raw) ? '__other__' : raw
      let s = bySplit.get(k)
      if (!s) {
        const look = k === '__other__' ? undefined : valueColor(result, split, row[si])
        s = {
          name: k === '__other__' ? $t('Autres') : formatValue(row[si], split) || '∅',
          key: k,
          metric: metrics[0],
          values: categories.map(() => null),
          ...(look ? { look } : {}),
          raw: k === '__other__' ? OTHER_CATEGORY : row[si],
        }
        bySplit.set(k, s)
      }
      const at = index.get(keyOf(row[xi])) as number
      s.values[at] = (s.values[at] ?? 0) + (Number(row[mi]) || 0)
    }
    series.push(
      ...[...bySplit.values()].sort((a, b) =>
        a.key === '__other__' ? 1 : b.key === '__other__' ? -1 : 0,
      ),
    )
  } else {
    for (const m of metrics.slice(0, 8)) {
      const mi = result.columns.indexOf(m)
      const values = categories.map(() => null as number | null)
      for (const row of result.rows) {
        const v = row[mi]
        values[index.get(keyOf(row[xi])) as number] =
          v === null || v === undefined ? null : Number(v)
      }
      series.push({
        name: settings.series?.[m.name]?.label ?? m.label,
        key: m.name,
        metric: m,
        values,
      })
    }
  }
  let slot = 0
  for (const s of series) if (!s.look && s.key !== '__other__') s.slot = slot++
  orderSeries(series, settings)
  // Categories (not periods) by their value, or only the largest ones with the rest in « Autres ».
  const categorical = !!x && !isTemporal(x) && !isNumeric(x)
  const sort = settings.sort_values ?? 'none'
  const top =
    categorical && settings.top_n && settings.top_n > 0 && categories.length > settings.top_n
      ? settings.top_n
      : null
  if (categorical && (sort !== 'none' || top)) {
    const total = categories.map((_, i) => series.reduce((sum, s) => sum + (s.values[i] ?? 0), 0))
    const order = categories.map((_, i) => i)
    if (sort !== 'none' || top)
      order.sort((a, b) =>
        sort === 'asc' && !top
          ? (total[a] as number) - (total[b] as number)
          : (total[b] as number) - (total[a] as number),
      )
    const kept = top ? order.slice(0, top) : order
    if (top && sort === 'asc') kept.reverse()
    // By their name, numbers read as numbers: « 5-9 ans » before « 10-14 ans » — age bands, sizes.
    if (sort === 'label')
      kept.sort((a, b) =>
        LABEL_ORDER.compare(String(categories[a] ?? ''), String(categories[b] ?? '')),
      )
    const rest = top ? order.slice(top) : []
    const next = kept.map((i) => categories[i])
    for (const s of series) {
      const values = kept.map((i) => s.values[i] ?? null)
      if (rest.length) values.push(rest.reduce((sum, i) => sum + (s.values[i] ?? 0), 0))
      s.values = values
    }
    if (rest.length) next.push(OTHER_CATEGORY)
    categories.splice(0, categories.length, ...next)
  }
  return { x, dims, metrics, categories, series, split: split && metrics[0] ? split : undefined }
}

const LABEL_ORDER = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })

/**
 * The series in the order asked, in place: by total or by name, else as dragged — those not
 * named keep the result's order after them. « Autres » stays last.
 */
function orderSeries<S extends { key: string; name: string; values: (number | null)[] }>(
  series: S[],
  settings: VisualizationSettings,
): void {
  const sort = settings.series_sort ?? 'none'
  const order = settings.series_order
  if (sort === 'none' && !order?.length) return
  const total = new Map(
    series.map((s) => [s.key, s.values.reduce<number>((a, v) => a + (v ?? 0), 0)]),
  )
  const at = new Map((order ?? []).map((k, i) => [k, i]))
  const place = new Map(series.map((s, i) => [s.key, i]))
  const rank = (s: S) => at.get(s.key) ?? (order?.length ?? 0) + (place.get(s.key) ?? 0)
  series.sort((a, b) => {
    if (a.key === '__other__' || b.key === '__other__')
      return a.key === '__other__' ? (b.key === '__other__' ? 0 : 1) : -1
    switch (sort) {
      case 'desc':
        return (total.get(b.key) ?? 0) - (total.get(a.key) ?? 0)
      case 'asc':
        return (total.get(a.key) ?? 0) - (total.get(b.key) ?? 0)
      case 'label':
        return LABEL_ORDER.compare(a.name, b.name)
      default:
        return rank(a) - rank(b)
    }
  })
}

interface RaceEntry {
  readonly key: string
  readonly name: string
  readonly look?: string
  /** One value per period. */
  values: number[]
}

/**
 * A race's data: the periods in order and, for each competitor — a value of the other
 * dimension, or a measure —, its value in each period; a running total when asked.
 */
function raceData(result: Result, settings: VisualizationSettings) {
  const { dims, metrics } = roles(result, settings)
  const time = dims.find(isTemporal)
  const metric = metrics[0]
  if (!time || !metric) return null
  const other = dims.find((d) => d !== time)
  const ti = result.columns.indexOf(time)
  const byKey = new Map<string, unknown>()
  for (const row of result.rows) if (!byKey.has(keyOf(row[ti]))) byKey.set(keyOf(row[ti]), row[ti])
  const periods = [...byKey.values()].sort((a, b) =>
    typeof a === 'number' && typeof b === 'number'
      ? a - b
      : String(a ?? '').localeCompare(String(b ?? '')),
  )
  const at = new Map(periods.map((p, j) => [keyOf(p), j]))
  const entries: RaceEntry[] = []
  if (other) {
    const oi = result.columns.indexOf(other)
    const mi = result.columns.indexOf(metric)
    const found = new Map<string, RaceEntry>()
    for (const row of result.rows) {
      const k = keyOf(row[oi])
      let e = found.get(k)
      if (!e) {
        const look = valueColor(result, other, row[oi])
        e = {
          key: k,
          name: formatValue(row[oi], other) || '∅',
          values: periods.map(() => 0),
          ...(look ? { look } : {}),
        }
        found.set(k, e)
        entries.push(e)
      }
      const j = at.get(keyOf(row[ti])) as number
      e.values[j] = (e.values[j] ?? 0) + (Number(row[mi]) || 0)
    }
  } else {
    for (const m of metrics) {
      const mi = result.columns.indexOf(m)
      const values = periods.map(() => 0)
      for (const row of result.rows) {
        const j = at.get(keyOf(row[ti])) as number
        values[j] = (values[j] ?? 0) + (Number(row[mi]) || 0)
      }
      entries.push({ key: m.name, name: settings.series?.[m.name]?.label ?? m.label, values })
    }
  }
  if (settings.race_cumulative) {
    for (const e of entries) {
      let sum = 0
      e.values = e.values.map((v) => (sum += v))
    }
  }
  return { time, metric, periods, entries }
}

/** A colour mixed with another: `t` 0 keeps `a`, 1 gives `b`. */
function mix(a: string, b: string, t: number): string {
  if (!/^#[0-9a-f]{6}$/i.test(a) || !/^#[0-9a-f]{6}$/i.test(b)) return a
  const ch = (hex: string, i: number) => Number.parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16)
  return `#${[0, 1, 2]
    .map((i) =>
      Math.round(ch(a, i) + (ch(b, i) - ch(a, i)) * t)
        .toString(16)
        .padStart(2, '0'),
    )
    .join('')}`
}

/** A date as a time axis reads it: milliseconds, or null. */
function timeOf(v: unknown): number | null {
  if (v instanceof Date) return v.getTime()
  if (typeof v === 'number') return v
  if (typeof v !== 'string') return null
  const t = Date.parse(/^\d{4}-\d{2}-\d{2}$/.test(v) ? `${v}T00:00:00Z` : v)
  return Number.isFinite(t) ? t : null
}

interface TreeNode {
  key: string
  name: string
  value: number
  raw: unknown
  depth: number
  itemStyle?: { color: string }
  label?: { color: string }
  children?: TreeNode[]
}

/**
 * Rows as a tree: one level per dimension (three at most), each node the sum of its rows,
 * the largest first. Built for nested rings and treemaps.
 */
function hierarchy(
  result: Result,
  levels: readonly ResultColumn[],
  metric: ResultColumn,
): TreeNode[] {
  const at = levels.map((l) => result.columns.indexOf(l))
  const mi = result.columns.indexOf(metric)
  const root: TreeNode[] = []
  const index = new Map<TreeNode[], Map<string, TreeNode>>()
  for (const row of result.rows) {
    const value = Number(row[mi]) || 0
    let list = root
    levels.forEach((col, d) => {
      const raw = row[at[d] as number]
      const key = keyOf(raw)
      let map = index.get(list)
      if (!map) {
        map = new Map()
        index.set(list, map)
      }
      let node = map.get(key)
      if (!node) {
        node = { key, name: formatValue(raw, col) || '∅', value: 0, raw, depth: d }
        map.set(key, node)
        list.push(node)
      }
      node.value += value
      if (d < levels.length - 1) {
        node.children ??= []
        list = node.children
      }
    })
  }
  const sort = (list: TreeNode[]) => {
    list.sort((a, b) => b.value - a.value)
    for (const n of list) if (n.children) sort(n.children)
  }
  sort(root)
  return root
}

/**
 * The colours of a tree: each first-level node its own — chosen, its value's, or the
 * palette's next —, its descendants lighter shades of it, the largest closest to it.
 */
function paintTree(
  tree: TreeNode[],
  result: Result,
  first: ResultColumn,
  settings: VisualizationSettings,
  theme: Theme,
): ColorTarget[] {
  const c = ink(theme)
  const pal = paletteOf(settings, theme, tree.length)
  let next = 0
  const shade = (nodes: TreeNode[], base: string) => {
    nodes.forEach((n, k) => {
      const color = mix(base, c.surface, 0.18 + (0.42 * k) / Math.max(nodes.length, 2))
      n.itemStyle = { color }
      n.label = { color: c.primary }
      if (n.children) shade(n.children, color)
    })
  }
  const targets = tree.map((n) => {
    const color = settings.series?.[n.key]?.color ?? valueColor(result, first, n.raw) ?? pal(next++)
    n.itemStyle = { color }
    n.label = { color: '#ffffff' }
    if (n.children) shade(n.children, color)
    return { key: n.key, name: n.name, color }
  })
  // A parent's border is its header in a treemap: painted in its colour, named in its ink.
  const frame = (nodes: TreeNode[]) => {
    for (const n of nodes) {
      if (!n.children) continue
      n.itemStyle = {
        ...(n.itemStyle as { color: string }),
        borderColor: n.itemStyle?.color,
      } as TreeNode['itemStyle']
      ;(n as TreeNode & { upperLabel?: object }).upperLabel = {
        color: n.depth === 0 ? '#ffffff' : c.primary,
      }
      frame(n.children)
    }
  }
  frame(tree)
  return targets
}

/** The way a tree node is named in a tooltip: its path, its value, its share of the whole. */
function treeTooltip(metric: ResultColumn, total: number) {
  return (params: unknown) => {
    const p = params as {
      treePathInfo?: { name: string }[]
      name: string
      value: number
      marker?: string
    }
    const path =
      (p.treePathInfo ?? [])
        .map((x) => x.name)
        .filter(Boolean)
        .join(' › ') || p.name
    const share = total ? percentText((Math.abs(p.value) / total) * 100) : ''
    return `${p.marker ?? ''} ${path}<br/><b>${formatValue(p.value, metric)}</b>${share ? ` · ${share}` : ''}`
  }
}

/**
 * Circles packed together: each, the largest first, set against those already placed, where
 * it touches one of them and lies closest to the middle. Returns them with their bounds.
 */
function pack(radii: readonly number[], gap = 3) {
  const items: { x: number; y: number; r: number }[] = []
  for (const r of radii) {
    if (items.length === 0) {
      items.push({ x: 0, y: 0, r })
      continue
    }
    // Where it can touch two of them (or one, while there is a single one), closest to the middle.
    const candidates: { x: number; y: number }[] = []
    if (items.length === 1) {
      const p = items[0] as { x: number; y: number; r: number }
      candidates.push({ x: p.x + p.r + r + gap, y: p.y })
    }
    for (let i = 0; i < items.length; i++) {
      for (let j = i + 1; j < items.length; j++) {
        const a = items[i] as { x: number; y: number; r: number }
        const b = items[j] as { x: number; y: number; r: number }
        const ra = a.r + r + gap
        const rb = b.r + r + gap
        const dx = b.x - a.x
        const dy = b.y - a.y
        const dist = Math.hypot(dx, dy)
        if (dist > ra + rb || dist < Math.abs(ra - rb) || dist === 0) continue
        const along = (ra * ra - rb * rb + dist * dist) / (2 * dist)
        const across = Math.sqrt(Math.max(ra * ra - along * along, 0))
        const mx = a.x + (along * dx) / dist
        const my = a.y + (along * dy) / dist
        candidates.push(
          { x: mx + (across * dy) / dist, y: my - (across * dx) / dist },
          { x: mx - (across * dy) / dist, y: my + (across * dx) / dist },
        )
      }
    }
    const weight = items.reduce((t, c) => t + c.r * c.r, 0)
    const gx = items.reduce((t, c) => t + c.x * c.r * c.r, 0) / weight
    const gy = items.reduce((t, c) => t + c.y * c.r * c.r, 0) / weight
    let best: { x: number; y: number; d: number } | null = null
    for (const { x, y } of candidates) {
      if (items.some((q) => Math.hypot(q.x - x, q.y - y) < q.r + r + gap - 1e-6)) continue
      const d = Math.hypot(x - gx, y - gy)
      if (!best || d < best.d) best = { x, y, d }
    }
    items.push({ x: best?.x ?? 0, y: best?.y ?? 0, r })
  }
  const minX = Math.min(...items.map((c) => c.x - c.r))
  const maxX = Math.max(...items.map((c) => c.x + c.r))
  const minY = Math.min(...items.map((c) => c.y - c.r))
  const maxY = Math.max(...items.map((c) => c.y + c.r))
  return {
    items,
    cx: (minX + maxX) / 2,
    cy: (minY + maxY) / 2,
    width: Math.max(maxX - minX, 1),
    height: Math.max(maxY - minY, 1),
  }
}

function axisLabel(col: ResultColumn | undefined, compact = true) {
  return (v: unknown) => (col ? formatValue(v, col, { compact }) : String(v))
}

export interface ChartModel {
  readonly option: EChartsOption
  /** The column a click on a point reads its value from — what it filters by. */
  readonly clickColumn?: ResultColumn
  readonly categories?: unknown[]
  /** What can take a colour of its own — series, slices or bars —, with the one it has. */
  readonly targets?: readonly ColorTarget[]
  /** The targets are series, which `series_sort` and `series_order` put in order. */
  readonly orderable?: boolean
  /** The first forecast category: from it on, nothing is clicked to filter. */
  readonly forecastFrom?: number
  /** A chart split by a second dimension: its column, and the value each series stands for. */
  readonly split?: { readonly column: ResultColumn; readonly values: readonly unknown[] }
  /** Bars, lines, areas: how each series is drawn and the axis it is read on. */
  readonly layout?: readonly SeriesLayout[]
}

export interface SeriesLayout {
  /** Its key in `settings.series`. */
  readonly key: string
  readonly name: string
  readonly display: 'bar' | 'line' | 'area'
  readonly axis: 'left' | 'right'
}

/**
 * How each series is drawn and which axis it is read on. A combo's first series is a bar, the
 * others lines; a series of another shape than the first, ten times smaller or larger than it,
 * moves to the right axis — unless the settings say where. Never on a horizontal or 100 % chart.
 */
function seriesLayout(
  type: VisualizationType,
  series: readonly { key: string; name: string; values: readonly (number | null)[] }[],
  settings: VisualizationSettings,
): SeriesLayout[] {
  const displays = series.map((s, i) =>
    type === 'combo'
      ? (settings.series?.[s.key]?.display ?? (i === 0 ? 'bar' : 'line'))
      : type === 'area'
        ? 'area'
        : type === 'line'
          ? 'line'
          : 'bar',
  )
  const twoAxes = type !== 'row' && settings.stack !== 'percent'
  const top = (values: readonly (number | null)[]) =>
    values.reduce<number>((m, v) => (v === null ? m : Math.max(m, Math.abs(v))), 0)
  const reference = top(series[0]?.values ?? [])
  return series.map((s, i) => {
    const own = settings.series?.[s.key]?.axis
    const ratio = reference > 0 ? top(s.values) / reference : 1
    const apart =
      type === 'combo' && i > 0 && displays[i] !== displays[0] && (ratio > 10 || ratio < 0.1)
    return {
      key: s.key,
      name: s.name,
      display: displays[i] as SeriesLayout['display'],
      axis: twoAxes && (own ?? (apart ? 'right' : 'left')) === 'right' ? 'right' : 'left',
    }
  })
}

/** The green of insights, for what is forecast rather than measured. */
export const FORECAST_GREEN = { light: '#2da31d', dark: '#42cd2a' } as const

/** Names of the series a tooltip leaves out (the forecast interval's two halves). */
const HIDDEN = '\u200b'

/** A share in percent (`12.5` → `12,5 %`), as the language writes it. */
const percentText = (value: number, decimals = 1) =>
  new Intl.NumberFormat(intlLocale(), { style: 'percent', maximumFractionDigits: decimals }).format(
    value / 100,
  )

export interface ColorTarget {
  /** Its key in `settings.series`. */
  readonly key: string
  readonly name: string
  readonly color: string
}

/**
 * A chart's option — with its texts as its settings want them: another font, another colour, every
 * size in proportion.
 */
export function chartOption(
  type: VisualizationType,
  given: Result,
  given_settings: VisualizationSettings,
  theme: Theme,
): ChartModel | null {
  const { result, settings } = withCompared(given, given_settings)
  const color =
    settings.text_color && /^#[0-9a-f]{6}$/i.test(settings.text_color)
      ? settings.text_color
      : undefined
  const drawnModel = drawn(type, result, settings, {
    ...theme,
    ...(settings.text_font ? { font: settings.text_font } : {}),
    ...(color ? { textColor: color } : {}),
  })
  const model = drawnModel
    ? { ...drawnModel, option: comparedLook(drawnModel.option, result) }
    : drawnModel
  const scale = TEXT_SCALE[settings.text_size ?? 'md'] ?? 1
  return model && scale !== 1
    ? { ...model, option: scaled(sized(model.option), scale) as EChartsOption }
    : model
}

/**
 * The measures of the period compared to, named in the reader's language and drawn with their
 * own: a measure chosen brings its past along.
 */
function withCompared(
  result: Result,
  settings: VisualizationSettings,
): { result: Result; settings: VisualizationSettings } {
  if (!result.columns.some((c) => c.compared)) return { result, settings }
  const suffix = settings.compare === 'previous_period' ? $t('période précédente') : $t('N-1')
  const columns = result.columns.map((c) => {
    if (!c.compared) return c
    const base = result.columns.find((x) => x.name === c.compared?.of)
    return { ...c, label: `${base?.label ?? c.label} · ${suffix}` }
  })
  const metrics = settings.metrics?.length
    ? [
        ...settings.metrics,
        ...columns
          .filter((c) => c.compared && settings.metrics?.includes(c.compared.of))
          .map((c) => c.name),
      ]
    : settings.metrics
  return {
    result: { ...result, columns },
    settings: { ...settings, ...(metrics ? { metrics } : {}) },
  }
}

/** A past series in its measure's colour: dashed for a line, faded for bars. */
function comparedLook(option: EChartsOption, result: Result): EChartsOption {
  const compared = new Map(
    result.columns
      .filter((c) => c.compared)
      .map((c) => [c.label, result.columns.find((x) => x.name === c.compared?.of)?.label ?? '']),
  )
  if (!compared.size || !Array.isArray(option.series)) return option
  const series = option.series as Array<Record<string, unknown>>
  const palette = (Array.isArray(option.color) ? option.color : []) as string[]
  const next = series.map((s) => {
    const baseName = compared.get(String(s.name ?? ''))
    if (baseName === undefined) return s
    const i = series.findIndex((x) => x.name === baseName)
    const base = series[i] as
      | { itemStyle?: { color?: unknown }; lineStyle?: { color?: unknown } }
      | undefined
    const color =
      base?.itemStyle?.color ?? base?.lineStyle?.color ?? palette[i % Math.max(palette.length, 1)]
    if (s.type === 'line')
      return {
        ...s,
        itemStyle: { ...(s.itemStyle as object), ...(color ? { color } : {}), opacity: 0.6 },
        lineStyle: {
          ...(s.lineStyle as object),
          ...(color ? { color } : {}),
          type: 'dashed',
          opacity: 0.75,
        },
        areaStyle: undefined,
        z: 1,
      }
    return {
      ...s,
      itemStyle: { ...(s.itemStyle as object), ...(color ? { color } : {}), opacity: 0.4 },
      z: 1,
    }
  })
  return { ...option, series: next as EChartsOption['series'] }
}

/** ECharts' default size, written where an option leaves it to ECharts — so that it scales too. */
const DEFAULT_FONT = 12

function sized(option: EChartsOption): EChartsOption {
  const all = (v: unknown): Record<string, unknown>[] =>
    (Array.isArray(v) ? v : v && typeof v === 'object' ? [v] : []) as Record<string, unknown>[]
  const fill = (o: Record<string, unknown>, key: string): Record<string, unknown> => {
    const inner = (o[key] ?? {}) as Record<string, unknown>
    return { ...o, [key]: { fontSize: DEFAULT_FONT, ...inner } }
  }
  const out: Record<string, unknown> = { ...option }
  for (const axis of ['xAxis', 'yAxis', 'radiusAxis', 'angleAxis', 'singleAxis']) {
    if (out[axis] === undefined) continue
    const list = all(out[axis]).map((a) => fill(fill(a, 'axisLabel'), 'nameTextStyle'))
    out[axis] = Array.isArray(out[axis]) ? list : list[0]
  }
  if (out.legend !== undefined) {
    const list = all(out.legend).map((l) => fill(l, 'textStyle'))
    out.legend = Array.isArray(out.legend) ? list : list[0]
  }
  if (out.radar !== undefined) {
    const list = all(out.radar).map((r) => fill(r, 'axisName'))
    out.radar = Array.isArray(out.radar) ? list : list[0]
  }
  out.series = all(out.series).map((s) =>
    s.label && typeof s.label === 'object' ? fill(s, 'label') : s,
  )
  return out as EChartsOption
}

/** Every `fontSize` of an option, and every size a canvas font names (`600 10px Inter`), times `k`. */
function scaled(node: unknown, k: number): unknown {
  if (Array.isArray(node)) return node.map((n) => scaled(n, k))
  if (!node || typeof node !== 'object' || Object.getPrototypeOf(node) !== Object.prototype)
    return node
  const out: Record<string, unknown> = {}
  for (const [key, v] of Object.entries(node)) {
    if ((key === 'fontSize' || key === 'lineHeight') && typeof v === 'number')
      out[key] = Math.round(v * k * 10) / 10
    else if (key === 'font' && typeof v === 'string')
      out[key] = v.replace(/(\d+(?:\.\d+)?)px/, (_, n: string) => `${Math.round(Number(n) * k)}px`)
    else out[key] = scaled(v, k)
  }
  return out
}

/** Where a chart's tooltip lives: out of the card, whose overflow would cut it — into the presentation when it holds the full screen. */
export const tooltipLayer = (dom: HTMLElement): HTMLElement =>
  dom.closest<HTMLElement>('[data-chart-tooltips]') ?? document.body

type Side = 'top' | 'bottom' | 'left' | 'right'

/** A round chart's centre, moved off the side its legend takes (`null`: no legend), `by` percent. */
function circleCenter(side: Side | null, y: number, by: number): [string, string] {
  if (side === 'left') return ['58%', `${y}%`]
  if (side === 'right') return ['42%', `${y}%`]
  return ['50%', `${y + (side === 'top' ? by : side === 'bottom' ? -by : 0)}%`]
}
type Room = Record<Side, number>
const NO_ROOM: Room = { top: 0, bottom: 0, left: 0, right: 0 }

/** A gauge's top: the one set, else the goal, else the power of ten above the value. */
export function gaugeMax(settings: VisualizationSettings, value: number): number {
  return (
    settings.max ?? settings.goal ?? (value > 0 ? 10 ** Math.ceil(Math.log10(value * 1.1)) : 100)
  )
}

/** The colour zones in order, from the minimum up; the last (`to` null) runs to the maximum. */
export function colorZones(settings: VisualizationSettings) {
  return (settings.gauge_zones ?? [])
    .filter((z) => z.to === null || Number.isFinite(z.to))
    .sort((a, b) => (a.to ?? Number.POSITIVE_INFINITY) - (b.to ?? Number.POSITIVE_INFINITY))
}

/** The colour of the zone a value falls in, if any. */
export function zoneColor(settings: VisualizationSettings, value: unknown): string | undefined {
  const v = typeof value === 'number' ? value : Number(value)
  if (value === null || value === undefined || value === '' || !Number.isFinite(v)) return undefined
  return colorZones(settings).find((z) => z.to === null || v <= z.to)?.color
}

/**
 * A legend where the settings put it — or where the chart would (`own`): its placement and its
 * marks over the chart's own look, and the room, in pixels, it takes on its side. Beside the
 * chart, the names are cut to what the longest needs, 140 pixels at most.
 */
export function placedLegend(
  settings: VisualizationSettings,
  own: { side: Side; align: 'start' | 'center' | 'end' },
  names: readonly string[],
  look: Record<string, unknown>,
): { legend: Record<string, unknown>; room: Room; side: Side } {
  const side =
    settings.legend_position && settings.legend_position !== 'auto'
      ? settings.legend_position
      : own.side
  const align =
    settings.legend_align ?? (side === own.side ? own.align : side === 'top' ? 'start' : 'center')
  const vertical = side === 'left' || side === 'right'
  const place: Record<string, unknown> = { orient: vertical ? 'vertical' : 'horizontal', [side]: 0 }
  // Along the side: from its start, in its middle, or against its end.
  const [from, to] = vertical ? ['top', 'bottom'] : ['left', 'right']
  if (align === 'end') place[to] = 0
  else place[from] = align === 'start' ? 0 : vertical ? 'middle' : 'center'
  const text = Math.round(Math.min(140, Math.max(40, ...names.map((n) => n.length * 6.5))))
  const textStyle = {
    ...((look.textStyle as object | undefined) ?? {}),
    ...(vertical ? { width: text, overflow: 'truncate' } : {}),
  }
  const legend = {
    ...look,
    ...place,
    type: 'scroll',
    // A line drawn as a thin bar: the legend's own `line` reads a line style that bars and pies lack.
    ...(settings.legend_icon
      ? { icon: settings.legend_icon === 'line' ? 'path://M0 0h20v3H0z' : settings.legend_icon }
      : {}),
    ...(settings.legend_icon === 'line' ? { itemWidth: 16, itemHeight: 3 } : {}),
    ...(settings.legend_toggle === false ? { selectedMode: false } : {}),
    textStyle,
  }
  return { legend, room: { ...NO_ROOM, [side]: vertical ? text + 30 : 24 }, side }
}

function drawn(
  type: VisualizationType,
  result: Result,
  settings: VisualizationSettings,
  theme: Theme,
): ChartModel | null {
  const c = ink(theme)
  const fontFamily = theme.font
    ? `'${theme.font}', sans-serif`
    : typeof document === 'undefined'
      ? 'sans-serif'
      : getComputedStyle(document.body).fontFamily
  const base: EChartsOption = {
    animation: theme.animation !== false,
    animationDuration: theme.entrance === false ? 0 : 900,
    animationEasing: 'cubicOut',
    animationDurationUpdate: 500,
    // The family the page really uses: ECharts measures labels on a canvas, which reads no CSS variable.
    textStyle: { fontFamily, color: c.secondary, fontSize: 12 },
    tooltip: {
      // Out of the card, whose overflow would cut it.
      appendTo: tooltipLayer,
      backgroundColor: theme.dark ? '#27272a' : '#ffffff',
      borderColor: theme.dark ? '#3f3f46' : '#e4e4e7',
      textStyle: { color: c.primary, fontSize: 12, fontFamily },
      extraCssText: 'box-shadow: 0 8px 24px rgba(0,0,0,.12); border-radius: 8px;',
    },
  }

  if (type === 'pie' || type === 'treemap') {
    const { dims, metrics } = roles(result, settings)
    const m = metrics[0]
    const levels = dims.slice(0, 3)
    const first = levels[0]
    if (first && m && (type === 'treemap' || levels.length >= 2)) {
      const tree = hierarchy(result, levels, m)
      const targets = paintTree(tree, result, first, settings, theme)
      const total = tree.reduce((sum, n) => sum + Math.abs(n.value), 0)
      if (type === 'pie') {
        // Several dimensions: one ring per level, from the centre out — type, then motive…
        const donut = settings.donut !== false
        const inner = donut ? 20 : 0
        const ring = (90 - inner) / levels.length
        return {
          targets,
          option: {
            ...base,
            tooltip: { ...base.tooltip, trigger: 'item', formatter: treeTooltip(m, total) },
            title:
              donut && settings.total !== false
                ? {
                    text: formatValue(total, m, { compact: true }),
                    subtext: $t('Total'),
                    left: 'center',
                    top: 'center',
                    textAlign: 'center',
                    textStyle: { fontSize: 16, fontWeight: 600, color: c.primary },
                    subtextStyle: { color: c.muted, fontSize: 11 },
                  }
                : undefined,
            series: [
              {
                type: 'sunburst',
                center: ['50%', '50%'],
                radius: [`${inner}%`, '90%'],
                sort: undefined,
                nodeClick: 'rootToNode',
                emphasis: { focus: 'ancestor' },
                itemStyle: { borderColor: c.surface, borderWidth: 2, borderRadius: 3 },
                label: { fontSize: 11, minAngle: 14, overflow: 'truncate' },
                levels: [
                  {},
                  ...levels.map((_, d) => ({
                    r0: `${inner + d * ring}%`,
                    r: `${inner + (d + 1) * ring}%`,
                    label: {
                      rotate: d === 0 ? ('tangential' as const) : ('radial' as const),
                      ...(d === levels.length - 1 && levels.length > 1
                        ? { align: 'right' as const, padding: 3 }
                        : {}),
                    },
                  })),
                ],
                data: tree as never,
              },
            ] as SeriesOption[],
          },
        }
      }
      // A treemap: rectangles as large as their value, nested by dimension — rounded tiles, lit
      // from their top left, named at their top left with their value and their share.
      const single = levels.length === 1
      const lit = (nodes: TreeNode[]) => {
        for (const n of nodes) {
          const color = (n.itemStyle as { color?: string } | undefined)?.color
          if (color && !n.children) {
            n.itemStyle = {
              ...(n.itemStyle as object),
              color: {
                type: 'linear',
                x: 0,
                y: 0,
                x2: 1,
                y2: 1,
                colorStops: [
                  { offset: 0, color: mix(color, '#ffffff', 0.1) },
                  { offset: 1, color: mix(color, '#000000', 0.06) },
                ],
              },
            } as unknown as TreeNode['itemStyle']
          }
          if (n.children) lit(n.children)
        }
      }
      lit(tree)
      const share = (v: unknown) => (total ? percentText((Math.abs(Number(v)) / total) * 100) : '')
      const clean = (t: string) => t.replace(/[{}|]/g, '')
      return {
        targets,
        ...(single ? { clickColumn: first } : {}),
        option: {
          ...base,
          tooltip: { ...base.tooltip, trigger: 'item', formatter: treeTooltip(m, total) },
          series: [
            {
              type: 'treemap',
              name: m.label,
              top: single ? 0 : 30,
              left: 0,
              right: 0,
              bottom: 0,
              roam: false,
              nodeClick: single ? false : 'zoomToNode',
              squareRatio: 1.1,
              breadcrumb: {
                show: !single,
                top: 0,
                left: 0,
                height: 22,
                emptyItemWidth: 20,
                itemStyle: {
                  color: theme.dark ? '#27272a' : '#f4f4f5',
                  borderColor: 'transparent',
                  borderWidth: 0,
                  shadowBlur: 0,
                  textStyle: { color: c.secondary, fontSize: 11 },
                },
                emphasis: { itemStyle: { color: theme.dark ? '#3f3f46' : '#e4e4e7' } },
              },
              itemStyle: { borderColor: c.surface, borderWidth: 0, gapWidth: 3, borderRadius: 8 },
              upperLabel: {
                show: !single,
                height: 28,
                // In the middle of its band (ECharts sets it against the frame's top), and in line
                // with the names of the tiles beneath.
                position: 'insideLeft',
                verticalAlign: 'middle',
                padding: [5, 4, 0, 4],
                fontSize: 12,
                lineHeight: 16,
                fontWeight: 600,
                formatter: (p: { name: string; value: unknown }) =>
                  `${clean(p.name)}  {total|${formatValue(p.value, m, { compact: true })}}`,
                rich: { total: { fontSize: 11, fontWeight: 400, lineHeight: 16, opacity: 0.8 } },
              },
              label: {
                show: true,
                position: 'insideTopLeft',
                padding: [8, 10],
                overflow: 'truncate',
                formatter: (p: { name: string; value: unknown }) =>
                  `{name|${clean(p.name)}}\n{value|${formatValue(p.value, m, { compact: true })}}  {share|${share(p.value)}}`,
                rich: {
                  name: { fontSize: 12, fontWeight: 500, lineHeight: 17, opacity: 0.92 },
                  value: { fontSize: 16, fontWeight: 700, lineHeight: 22 },
                  share: { fontSize: 11, opacity: 0.72, lineHeight: 22 },
                },
              },
              levels: [
                {
                  itemStyle: { borderWidth: 0, gapWidth: single ? 4 : 6 },
                  upperLabel: { show: false },
                },
                // A group: framed in its colour, its name and total in the frame.
                {
                  itemStyle: single
                    ? { borderWidth: 0, borderRadius: 8 }
                    : { borderWidth: 3, gapWidth: 3, borderRadius: 10 },
                },
                { itemStyle: { borderWidth: 0, gapWidth: 2, borderRadius: 6 } },
                { itemStyle: { borderWidth: 0, borderRadius: 4 } },
              ],
              data: tree as never,
            },
          ] as SeriesOption[],
        },
      }
    }
    if (type === 'treemap') return null
  }

  if (type === 'sankey') {
    // Flows from one step to the next — channel, then product, then status —, as wide as their value.
    const { dims, metrics } = roles(result, settings)
    const m = metrics[0]
    const steps = dims.slice(0, 5)
    if (steps.length < 2 || !m) return null
    const mi = result.columns.indexOf(m)
    const at = steps.map((d) => result.columns.indexOf(d))
    // A value found at two steps is two nodes: each known by its step, shown by its name.
    const nodes = new Map<string, { label: string; depth: number; raw: unknown }>()
    const links = new Map<string, { source: string; target: string; value: number }>()
    const node = (step: number, raw: unknown) => {
      const id = `${step}\u0001${keyOf(raw)}`
      if (!nodes.has(id))
        nodes.set(id, { label: formatValue(raw, steps[step]) || '∅', depth: step, raw })
      return id
    }
    for (const row of result.rows) {
      const value = Number(row[mi]) || 0
      if (value <= 0) continue
      for (let s = 0; s < steps.length - 1; s++) {
        const source = node(s, row[at[s] as number])
        const target = node(s + 1, row[at[s + 1] as number])
        const key = `${source}\u0002${target}`
        const link = links.get(key) ?? { source, target, value: 0 }
        link.value += value
        links.set(key, link)
      }
    }
    const label = (id: string) => nodes.get(id)?.label ?? id
    const pal = paletteOf(settings, theme, nodes.size)
    let next = 0
    const data = [...nodes.entries()].map(([id, n]) => ({
      name: id,
      depth: n.depth,
      itemStyle: {
        color:
          settings.series?.[keyOf(n.raw)]?.color ??
          valueColor(result, steps[n.depth], n.raw) ??
          pal(next++),
      },
      label: { formatter: n.label.replace(/[{}|]/g, '') },
    }))
    return {
      option: {
        ...base,
        tooltip: {
          ...base.tooltip,
          trigger: 'item',
          formatter: (p: unknown) => {
            const q = p as {
              dataType?: string
              name: string
              value: number
              data: { source?: string; target?: string }
            }
            const what =
              q.dataType === 'edge'
                ? `${label(q.data.source ?? '')} → ${label(q.data.target ?? '')}`
                : label(q.name)
            return `${what}<br/><b>${formatValue(q.value, m)}</b>`
          },
        },
        series: [
          {
            type: 'sankey',
            left: 8,
            right: 8,
            top: 8,
            bottom: 8,
            nodeWidth: 12,
            nodeGap: 10,
            draggable: false,
            layoutIterations: 32,
            emphasis: { focus: 'adjacency' },
            itemStyle: { borderWidth: 0, borderRadius: 2 },
            lineStyle: { color: 'gradient', curveness: 0.5, opacity: 0.35 },
            label: { color: c.primary, fontSize: 11 },
            levels: steps.map((_, depth) => ({
              depth,
              label: depth === steps.length - 1 ? { position: 'left' as const } : {},
            })),
            data,
            links: [...links.values()],
          },
        ] as SeriesOption[],
      },
    }
  }

  if (type === 'candlestick') {
    // Open, high, low, close for each period: found by their names (open, haut, bas, clôture…),
    // else taken in that order among the measures.
    const { dims, metrics } = roles(result, settings)
    const x = dims[0]
    if (!x || metrics.length < 4) return null
    const named = (re: RegExp) =>
      metrics.find((col) => re.test(`${col.name} ${col.label}`.toLowerCase()))
    const guess = [
      named(/open|ouvert/),
      named(/high|haut|max/),
      named(/low|bas\b|min/),
      named(/close|cl[oô]t|ferm/),
    ]
    const [open, high, low, close] = (
      guess.every(Boolean) && new Set(guess).size === 4 ? guess : metrics.slice(0, 4)
    ) as ResultColumn[]
    const xi = result.columns.indexOf(x)
    const read = (row: readonly unknown[], col: ResultColumn) => {
      const v = row[result.columns.indexOf(col)]
      return v === null || v === undefined || v === '' ? null : Number(v)
    }
    const rows = result.rows
    const data = rows.map((r) => [read(r, open), read(r, close), read(r, low), read(r, high)])
    const up = theme.dark ? '#22c55e' : '#16a34a'
    const down = theme.dark ? '#f87171' : '#dc2626'
    const many = rows.length > 60 && theme.animation !== false
    return {
      clickColumn: x,
      categories: rows.map((r) => r[xi]),
      option: {
        ...base,
        grid: { left: 8, right: 12, top: 12, bottom: many ? 30 : 6, containLabel: true },
        tooltip: {
          ...base.tooltip,
          trigger: 'axis',
          axisPointer: { type: 'line', lineStyle: { color: c.muted } },
          formatter: (params: unknown) => {
            const p = (Array.isArray(params) ? params[0] : params) as
              | { dataIndex: number }
              | undefined
            const row = p ? rows[p.dataIndex] : undefined
            if (!row) return ''
            const line = (col: ResultColumn) =>
              `${col.label} <b style="float:right;margin-left:16px">${formatValue(read(row, col), col)}</b>`
            return [formatValue(row[xi], x), line(open), line(high), line(low), line(close)].join(
              '<br/>',
            )
          },
        },
        dataZoom: many
          ? [
              { type: 'inside' },
              {
                type: 'slider',
                height: 16,
                bottom: 4,
                borderColor: 'transparent',
                fillerColor: theme.dark ? 'rgba(255,255,255,.08)' : 'rgba(0,0,0,.06)',
                showDetail: false,
              },
            ]
          : undefined,
        xAxis: {
          type: 'category',
          data: rows.map((r) => formatValue(r[xi], x)),
          axisTick: { show: false },
          axisLine: { lineStyle: { color: c.grid } },
          axisLabel: { color: c.muted },
        },
        yAxis: {
          type: 'value',
          scale: true,
          axisLabel: {
            color: c.muted,
            formatter: (v: number) => formatValue(v, open, { compact: true }),
          },
          splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
        },
        series: [
          {
            type: 'candlestick',
            name: close.label,
            data,
            itemStyle: { color: up, color0: down, borderColor: up, borderColor0: down },
          },
        ] as SeriesOption[],
      },
    }
  }

  if (type === 'calendar') {
    // Days on a calendar, one per year (the three most recent): a dot sized by the value, or a coloured square.
    const { dims, metrics } = roles(result, settings)
    const d = dims.find(isTemporal) ?? result.columns.find(isTemporal)
    const m = metrics[0]
    if (!d || !m) return null
    const di = result.columns.indexOf(d)
    const mi = result.columns.indexOf(m)
    const days = new Map<string, { value: number; raw: unknown }>()
    for (const row of result.rows) {
      const t = timeOf(row[di])
      if (t === null) continue
      const day = new Date(t).toISOString().slice(0, 10)
      const found = days.get(day)
      if (found) found.value += Number(row[mi]) || 0
      else days.set(day, { value: Number(row[mi]) || 0, raw: row[di] })
    }
    const years = [...new Set([...days.keys()].map((k) => k.slice(0, 4)))].sort().slice(-3)
    if (years.length === 0) return null
    const max = Math.max(1e-9, ...[...days.values()].map((x) => Math.abs(x.value)))
    const min = Math.min(...[...days.values()].map((x) => x.value))
    const color = settings.color ?? paletteOf(settings, theme, 1)(0)
    const heat = settings.calendar_style === 'heatmap'
    const lang = intlLocale()
    const weekday = new Intl.DateTimeFormat(lang, { weekday: 'short', timeZone: 'UTC' })
    const month = new Intl.DateTimeFormat(lang, { month: 'short', timeZone: 'UTC' })
    // 4 January 2015 was a Sunday: ECharts names the days from Sunday.
    const dayNames = Array.from({ length: 7 }, (_, i) => weekday.format(Date.UTC(2015, 0, 4 + i)))
    const monthNames = Array.from({ length: 12 }, (_, i) => month.format(Date.UTC(2021, i, 15)))
    const n = years.length
    const bottom = heat ? 12 : 4
    const block = (100 - bottom - 2) / n
    return {
      clickColumn: d,
      option: {
        ...base,
        tooltip: {
          ...base.tooltip,
          trigger: 'item',
          formatter: (params: unknown) => {
            const p = params as { data: { value: [string, number]; raw: unknown } }
            return `${formatValue(p.data.raw, { ...d, unit: 'day' })}<br/><b>${formatValue(p.data.value[1], m)}</b>`
          },
        },
        ...(heat
          ? {
              visualMap: {
                min: Math.min(0, min),
                max,
                orient: 'horizontal',
                left: 'center',
                bottom: 0,
                itemWidth: 10,
                itemHeight: 140,
                calculable: false,
                text: [
                  formatValue(max, m, { compact: true }),
                  formatValue(Math.min(0, min), m, { compact: true }),
                ],
                inRange: {
                  color: [mix(color, c.surface, 0.88), mix(color, c.surface, 0.45), color],
                },
                textStyle: { color: c.muted, fontSize: 10 },
                formatter: (v: unknown) => formatValue(Number(v), m, { compact: true }),
              },
            }
          : {}),
        calendar: years.map((y, i) => ({
          range: y,
          top: `${2 + i * block + 5}%`,
          height: `${block - 9}%`,
          left: 52,
          right: 12,
          cellSize: ['auto', 'auto'],
          splitLine: { lineStyle: { color: c.grid, width: 1 } },
          itemStyle: {
            color: theme.dark ? '#1c1c1f' : '#fafafa',
            borderColor: c.surface,
            borderWidth: 2,
          },
          dayLabel: { firstDay: weekStart(), nameMap: dayNames, color: c.muted, fontSize: 9 },
          monthLabel: { nameMap: monthNames, color: c.muted, fontSize: 10 },
          yearLabel: { show: true, color: c.secondary, fontSize: 12, fontWeight: 600, margin: 28 },
        })),
        series: years.map((y, i) => {
          const data = [...days.entries()]
            .filter(([k]) => k.startsWith(y))
            .map(([k, x]) => ({ value: [k, x.value], raw: x.raw }))
          return heat
            ? { type: 'heatmap', coordinateSystem: 'calendar', calendarIndex: i, data }
            : {
                type: 'scatter',
                coordinateSystem: 'calendar',
                calendarIndex: i,
                data,
                symbolSize: (v: [string, number]) => 2 + 7 * Math.sqrt(Math.abs(v[1]) / max),
                itemStyle: { color, opacity: 0.85 },
                emphasis: { itemStyle: { opacity: 1, borderColor: c.surface, borderWidth: 1 } },
              }
        }) as SeriesOption[],
      } as EChartsOption,
    }
  }

  if (type === 'pie' || type === 'funnel') {
    const { dims, metrics } = roles(result, settings)
    const d = dims[0]
    const m = metrics[0]
    if (!d || !m) return null
    const di = result.columns.indexOf(d)
    const mi = result.columns.indexOf(m)
    let data: { key: string; name: string; value: number; raw: unknown }[] = result.rows.map(
      (r) => ({
        key: keyOf(r[di]),
        name: formatValue(r[di], d) || '∅',
        value: Number(r[mi]) || 0,
        raw: r[di],
      }),
    )
    if (settings.sort_slices !== false) data.sort((a, b) => b.value - a.value)
    const max = Math.min(Math.max(settings.slices_max ?? 7, 2), 8)
    if (type === 'pie' && data.length > max) {
      const rest = data.slice(max - 1)
      data = [
        ...data.slice(0, max - 1),
        {
          key: '__other__',
          name: $t('Autres'),
          value: rest.reduce((s, x) => s + x.value, 0),
          raw: null,
        },
      ]
    }
    const total = data.reduce((s, x) => s + x.value, 0)
    // The colour chosen for a slice, else the value's own, else the palette's next in its order.
    const pal = paletteOf(settings, theme, data.length)
    let next = 0
    const colored = data.map((x) => ({
      ...x,
      itemStyle: {
        color:
          x.key === '__other__'
            ? theme.dark
              ? OTHER.dark
              : OTHER.light
            : (settings.series?.[x.key]?.color ?? valueColor(result, d, x.raw) ?? pal(next++)),
      },
    }))
    if (type === 'funnel' && settings.funnel_style === 'bars') {
      // Columns, each step joined to the next by a band that says how many went through.
      const color = settings.color ?? paletteOf(settings, theme, 1)(0)
      const fill = settings.bar_fill ?? theme.barFill
      const r = theme.barRadius ?? 6
      const ratio = 0.62
      const steps = data
      return {
        clickColumn: d,
        option: {
          ...base,
          grid: { left: 8, right: 8, top: 28, bottom: 6, containLabel: true },
          tooltip: { ...base.tooltip, trigger: 'item', valueFormatter: (v) => formatValue(v, m) },
          xAxis: {
            type: 'category',
            data: steps.map((x) => x.name),
            axisTick: { show: false },
            axisLine: { lineStyle: { color: c.grid } },
            axisLabel: { color: c.secondary, interval: 0 },
          },
          yAxis: {
            type: 'value',
            axisLabel: { color: c.muted, formatter: axisLabel(m) },
            splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
          },
          series: [
            {
              type: 'custom',
              silent: true,
              z: 1,
              data: steps.slice(0, -1).map((x, i) => [i, x.value, steps[i + 1]?.value ?? 0]),
              renderItem: (
                _params: unknown,
                api: {
                  value: (i: number) => number
                  coord: (p: number[]) => number[]
                  size: (p: number[]) => number[]
                },
              ) => {
                const i = api.value(0)
                const from = api.coord([i, api.value(1)]) as [number, number]
                const to = api.coord([i + 1, api.value(2)]) as [number, number]
                const floor = (api.coord([i, 0]) as [number, number])[1]
                const half = ((api.size([1, 0]) as [number, number])[0] * ratio) / 2
                const share = api.value(1) ? api.value(2) / api.value(1) : 0
                const midX = (from[0] + to[0]) / 2
                return {
                  type: 'group',
                  children: [
                    {
                      type: 'polygon',
                      shape: {
                        points: [
                          [from[0] + half, from[1]],
                          [to[0] - half, to[1]],
                          [to[0] - half, floor],
                          [from[0] + half, floor],
                        ],
                      },
                      style: { fill: alpha(color, theme.dark ? 0.22 : 0.16) },
                    },
                    {
                      type: 'text',
                      x: midX,
                      y: Math.max(to[1], from[1]) + 14,
                      style: {
                        text: percentText(share * 100, 0),
                        fill: c.secondary,
                        font: `600 10px ${base.textStyle && 'fontFamily' in base.textStyle ? base.textStyle.fontFamily : 'sans-serif'}`,
                        align: 'center',
                      },
                    },
                  ],
                }
              },
            },
            {
              type: 'bar',
              z: 2,
              barWidth: `${ratio * 100}%`,
              data: steps.map((x) => ({ value: x.value, raw: x.raw, key: x.key })),
              itemStyle: { color, ...barFill(fill, color), borderRadius: [r, r, 0, 0] },
              label: {
                show: true,
                position: 'top',
                color: c.primary,
                fontSize: 11,
                fontWeight: 600,
                formatter: (p: { value: unknown }) => formatValue(p.value, m, { compact: true }),
              },
              emphasis: { itemStyle: { color: alpha(color, 0.85) } },
            },
          ] as SeriesOption[],
        },
      }
    }
    if (type === 'funnel') {
      return {
        clickColumn: d,
        targets: colored
          .filter((x) => x.key !== '__other__')
          .map((x) => ({ key: x.key, name: x.name, color: x.itemStyle.color })),
        option: {
          ...base,
          tooltip: { ...base.tooltip, trigger: 'item', valueFormatter: (v) => formatValue(v, m) },
          series: [
            {
              type: 'funnel',
              left: '10%',
              width: '80%',
              top: 12,
              bottom: 12,
              gap: 2,
              sort: 'descending',
              label: {
                color: c.primary,
                formatter: (p) => `${p.name} · ${formatValue(p.value, m, { compact: true })}`,
              },
              itemStyle: { borderColor: c.surface, borderWidth: 2 },
              data: colored,
            },
          ],
        },
      }
    }
    const donut = settings.donut !== false
    const ring = Math.min(Math.max(settings.ring_width ?? 38, 10), 70)
    const placed = placedLegend(
      settings,
      { side: 'right', align: 'center' },
      colored.map((x) => x.name),
      { icon: 'circle', itemWidth: 8, itemHeight: 8, textStyle: { color: c.secondary } },
    )
    // The pie keeps to the room the legend leaves it.
    const room = settings.legend === false ? NO_ROOM : placed.room
    const center = ['50%', settings.half ? '70%' : '50%']
    // The total, in the ring's hole: drawn by a pie of its own, it stays at the centre wherever the legend is.
    const totalRing: SeriesOption[] =
      donut && settings.total !== false
        ? [
            {
              type: 'pie',
              ...room,
              center,
              radius: ['0%', `${70 - ring}%`],
              silent: true,
              tooltip: { show: false },
              legendHoverLink: false,
              itemStyle: { color: 'transparent' },
              label: {
                show: true,
                position: 'center',
                formatter: `{v|${formatValue(total, m, { compact: true })}}\n{t|${$t('Total')}}`,
                rich: {
                  v: { fontSize: 18, fontWeight: 600, color: c.primary, lineHeight: 26 },
                  t: { fontSize: 11, color: c.muted, lineHeight: 16 },
                },
                ...(settings.half ? { padding: [0, 0, 40, 0] } : {}),
              },
              labelLine: { show: false },
              emphasis: { disabled: true },
              data: [{ value: 1, name: HIDDEN }],
            } as SeriesOption,
          ]
        : []
    return {
      clickColumn: d,
      targets: colored
        .filter((x) => x.key !== '__other__')
        .map((x) => ({ key: x.key, name: x.name, color: x.itemStyle.color })),
      option: {
        ...base,
        tooltip: {
          ...base.tooltip,
          trigger: 'item',
          formatter: (p: unknown) => {
            const q = p as { name: string; value: number; percent: number; marker: string }
            return `${q.marker} ${q.name}<br/><b>${formatValue(q.value, m)}</b> · ${percentText(q.percent)}`
          },
        },
        legend:
          settings.legend === false
            ? { show: false }
            : { ...placed.legend, data: colored.map((x) => x.name) },
        series: [
          {
            type: 'pie',
            ...room,
            center,
            radius: donut ? [`${70 - ring}%`, '70%'] : ['0%', '70%'],
            ...(settings.half ? { startAngle: 180, endAngle: 360 } : {}),
            ...(settings.rose ? { roseType: 'radius' as const } : {}),
            avoidLabelOverlap: true,
            padAngle: 1,
            itemStyle: { borderColor: c.surface, borderWidth: 2, borderRadius: 3 },
            label: {
              show: (settings.slice_labels ?? (donut ? 'none' : 'percent')) !== 'none',
              position: settings.labels_outside ? 'outside' : 'inside',
              ...(settings.labels_outside
                ? { alignTo: 'edge' as const, edgeDistance: 8, overflow: 'break' as const }
                : {}),
              color: settings.labels_outside ? c.secondary : '#ffffff',
              fontSize: 11,
              formatter: (params: unknown) => {
                const p = params as { name: string; value: number; percent: number }
                const pc = percentText(p.percent, 0)
                const v = formatValue(p.value, m, { compact: true })
                switch (settings.slice_labels ?? 'percent') {
                  case 'value':
                    return v
                  case 'name':
                    return p.name
                  case 'name_percent':
                    return `${p.name} · ${pc}`
                  case 'name_value':
                    return `${p.name} · ${v}`
                  default:
                    return pc
                }
              },
            },
            labelLine: { show: !!settings.labels_outside },
            data: colored,
          },
          ...totalRing,
        ],
      },
    }
  }

  if (type === 'bar_race' || type === 'line_race') {
    const race = raceData(result, settings)
    if (!race) return null
    const { time, metric, periods, entries } = race
    const speed = Math.min(Math.max(settings.race_speed ?? 1000, 300), 5000)
    const muted = theme.dark ? OTHER.dark : OTHER.light
    // The largest get the palette's colours, in its order; a colour chosen or owned comes first.
    const pal = paletteOf(settings, theme, entries.length)
    const rank = entries
      .map((_, i) => i)
      .sort(
        (a, b) =>
          Math.max(...(entries[b]?.values ?? [0])) - Math.max(...(entries[a]?.values ?? [0])),
      )
    const colors: string[] = entries.map(() => muted)
    let next = 0
    for (const i of rank) {
      const e = entries[i] as RaceEntry
      colors[i] = settings.series?.[e.key]?.color ?? e.look ?? pal(next++)
    }
    const targets = entries.map((e, i) => ({
      key: e.key,
      name: e.name,
      color: colors[i] as string,
    }))
    const periodText = periods.map((p) => formatValue(p, time) || '∅')
    const show = (v: unknown) => formatValue(v, metric, { compact: true })

    if (type === 'line_race') {
      // The lines draw themselves period after period, each named at its tip with its value.
      // The eight largest: past them, the lines tangle and the names overlap.
      const kept = rank.slice(0, 8).sort((a, b) => a - b)
      const lines = kept.map((i) => entries[i] as RaceEntry)
      const lineColors = kept.map((i) => colors[i] as string)
      // Points and values as on a line: points up to 24 periods, values all when few, else the
      // extremes; the last one is the tip's, already named.
      const pointsSeen =
        settings.markers === 'always' || (settings.markers !== 'never' && periods.length <= 24)
      const fewEnough = periods.length <= 16 || !!settings.values_all
      const valueLabel = (e: RaceEntry) => {
        if (!settings.values) return undefined
        const hi = Math.max(...e.values)
        const lo = Math.min(...e.values)
        const last = e.values.length - 1
        return {
          show: true,
          position: 'top',
          color: c.secondary,
          fontSize: 10,
          formatter: (p: { value: unknown; dataIndex: number }) =>
            p.dataIndex !== last && (fewEnough || p.value === hi || p.value === lo)
              ? show(p.value)
              : '',
        }
      }
      return {
        targets: kept.map((i) => targets[i] as ColorTarget),
        option: {
          ...base,
          animationDuration: speed * periods.length,
          animationEasing: 'linear',
          color: lineColors,
          grid: { left: 8, right: 132, top: 14, bottom: 6, containLabel: true },
          tooltip: {
            ...base.tooltip,
            trigger: 'axis',
            order: 'valueDesc',
            valueFormatter: (v) => formatValue(v, metric),
          },
          xAxis: {
            type: 'category',
            data: periodText,
            boundaryGap: false,
            axisTick: { show: false },
            axisLine: { lineStyle: { color: c.grid } },
            axisLabel: { color: c.muted, hideOverlap: true },
          },
          yAxis: {
            type: 'value',
            axisLabel: { color: c.muted, formatter: axisLabel(metric) },
            splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
          },
          series: lines.map((e, i) => ({
            type: 'line',
            name: e.name,
            data: e.values,
            showSymbol: pointsSeen || !!settings.values,
            showAllSymbol: settings.values ? true : 'auto',
            symbolSize: pointsSeen ? 6 : 0,
            smooth: settings.line_style === 'smooth',
            step: settings.line_style === 'step' ? 'middle' : undefined,
            lineStyle: { width: 2.5, color: lineColors[i] },
            itemStyle: { color: lineColors[i], borderColor: c.surface, borderWidth: 1.5 },
            label: valueLabel(e),
            emphasis: { focus: 'series' },
            endLabel: {
              show: true,
              color: lineColors[i],
              fontSize: 11,
              fontWeight: 600,
              distance: 6,
              valueAnimation: true,
              formatter: (p: { seriesName?: string; value?: unknown }) =>
                `${p.seriesName ?? ''} · ${show(p.value)}`,
            },
            labelLayout: { moveOverlap: 'shiftY' },
          })) as SeriesOption[],
        },
      }
    }

    // Bars that overtake each other: one frame per period, played by the timeline.
    const top = Math.min(Math.max(settings.top_n ?? 10, 3), 30)
    const autoplay = settings.race_autoplay !== false
    const accent = colors[rank[0] ?? 0] ?? pal(0)
    const big = Math.max(...entries.flatMap((e) => e.values))
    return {
      targets,
      option: {
        baseOption: {
          ...base,
          animationDuration: 0,
          animationDurationUpdate: speed,
          animationEasing: 'linear',
          animationEasingUpdate: 'linear',
          timeline: {
            axisType: 'category',
            data: periodText,
            autoPlay: autoplay,
            playInterval: speed,
            loop: false,
            currentIndex: autoplay ? 0 : periods.length - 1,
            left: 8,
            right: 8,
            bottom: 0,
            height: 44,
            symbol: 'circle',
            symbolSize: 5,
            lineStyle: { color: c.grid, width: 2 },
            itemStyle: { color: c.grid },
            label: { color: c.muted, fontSize: 10 },
            checkpointStyle: {
              color: accent,
              borderColor: c.surface,
              borderWidth: 2,
              symbolSize: 12,
              animationDuration: Math.min(speed, 600),
            },
            progress: {
              lineStyle: { color: accent },
              itemStyle: { color: accent },
              label: { color: c.secondary },
            },
            controlStyle: { color: c.secondary, borderColor: c.secondary, itemSize: 18 },
            emphasis: {
              label: { color: c.primary },
              itemStyle: { color: accent },
              controlStyle: { color: accent, borderColor: accent },
            },
          },
          grid: { left: 8, right: 72, top: 8, bottom: 64, containLabel: true },
          tooltip: {
            ...base.tooltip,
            trigger: 'item',
            valueFormatter: (v) => formatValue(v, metric),
          },
          xAxis: {
            type: 'value',
            max: (v: { max: number }) => Math.max(v.max, big > 0 ? 0 : 1),
            axisLabel: { color: c.muted, formatter: axisLabel(metric) },
            splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
          },
          yAxis: {
            type: 'category',
            data: entries.map((e) => e.name),
            inverse: true,
            max: Math.min(top, entries.length) - 1,
            animationDuration: 300,
            animationDurationUpdate: 300,
            axisTick: { show: false },
            axisLine: { lineStyle: { color: c.grid } },
            axisLabel: { color: c.secondary, width: 150, overflow: 'truncate' },
          },
          series: [
            {
              type: 'bar',
              realtimeSort: true,
              barMaxWidth: 28,
              itemStyle: { borderRadius: [0, 4, 4, 0] },
              label: {
                show: true,
                position: 'right',
                valueAnimation: true,
                color: c.secondary,
                fontSize: 11,
                formatter: (p: { value: unknown }) => show(p.value),
              },
            },
          ],
        },
        // Each period: its bars, and its name written large in the corner.
        options: periods.map((_, j) => ({
          series: [
            {
              data: entries.map((e, i) => ({
                value: e.values[j] ?? 0,
                itemStyle: { color: colors[i] },
              })),
            },
          ],
          graphic: {
            elements: [
              {
                type: 'text',
                right: 84,
                bottom: 76,
                z: 100,
                silent: true,
                style: {
                  text: periodText[j],
                  fill: c.muted,
                  opacity: 0.55,
                  font: `600 ${periodText[j] && periodText[j].length > 9 ? 22 : 34}px ${base.textStyle && 'fontFamily' in base.textStyle ? base.textStyle.fontFamily : 'sans-serif'}`,
                  textAlign: 'right',
                },
              },
            ],
          },
        })),
      } as EChartsOption,
    }
  }

  if (type === 'polar') {
    // Bars on a circle: around it, one ring per category (radial), or rising from the centre.
    const { x, series, categories } = cartesian(result, settings)
    if (!x || series.length === 0) return null
    const pal = paletteOf(settings, theme, series.length)
    let next = 0
    const muted = theme.dark ? OTHER.dark : OTHER.light
    const colors = series.map(
      (s) =>
        settings.series?.[s.key]?.color ??
        (series.length === 1 && settings.color
          ? settings.color
          : s.key === '__other__'
            ? muted
            : (s.look ?? pal(s.slot ?? next++))),
    )
    const radial = settings.polar_style !== 'column'
    const stack = settings.stack && settings.stack !== 'none' ? 'total' : undefined
    const metric = series[0]?.metric
    const names = categories.map((v) =>
      v === OTHER_CATEGORY ? $t('Autres') : formatValue(v, x) || '∅',
    )
    // One series over categories: each bar its category's own colour, when it has one.
    const own =
      series.length === 1 && !settings.color
        ? categories.map((v) =>
            v === OTHER_CATEGORY
              ? muted
              : (settings.series?.[keyOf(v)]?.color ?? valueColor(result, x, v)),
          )
        : []
    const catAxis = {
      type: 'category' as const,
      data: names,
      axisTick: { show: false },
      axisLine: { show: !radial, lineStyle: { color: c.grid } },
      axisLabel: { color: c.secondary, fontSize: 11, ...(radial ? { interval: 0 } : {}) },
      splitLine: { show: !radial, lineStyle: { color: c.grid, type: 'dashed' as const } },
      z: 10,
    }
    const top = Math.max(
      0,
      ...categories.map((_, j) =>
        stack
          ? series.reduce((sum, s) => sum + Math.abs(s.values[j] ?? 0), 0)
          : Math.max(0, ...series.map((s) => Math.abs(s.values[j] ?? 0))),
      ),
    )
    const valAxis = {
      type: 'value' as const,
      // Radial: the longest bar goes four fifths of the way round, not the whole circle.
      ...(radial ? { max: top > 0 ? top * 1.25 : 1, startAngle: 90 } : {}),
      axisLabel: { show: !radial, color: c.muted, formatter: axisLabel(metric) },
      axisLine: { show: false },
      axisTick: { show: false },
      splitLine: { lineStyle: { color: c.grid, type: 'dashed' as const } },
    }
    const legend = series.length > 1 && settings.legend !== false
    const placed = placedLegend(
      settings,
      { side: 'top', align: 'start' },
      series.map((s) => s.name),
      {
        icon: 'roundRect',
        itemWidth: 10,
        itemHeight: 10,
        itemGap: 18,
        textStyle: { color: c.secondary },
      },
    )
    return {
      clickColumn: x,
      categories,
      orderable: true,
      targets: series
        .filter((s) => s.key !== '__other__')
        .map((s) => ({ key: s.key, name: s.name, color: colors[series.indexOf(s)] as string })),
      option: {
        ...base,
        color: colors,
        legend: legend ? placed.legend : undefined,
        tooltip: {
          ...base.tooltip,
          trigger: 'item',
          valueFormatter: (v) => formatValue(v, metric ?? x),
        },
        polar: {
          radius: radial ? ['14%', '78%'] : ['6%', '76%'],
          center: circleCenter(legend ? placed.side : null, 52, 3),
        },
        angleAxis: radial ? valAxis : { ...catAxis, startAngle: 90 },
        radiusAxis: radial ? catAxis : valAxis,
        series: series.map((s, i) => ({
          type: 'bar',
          coordinateSystem: 'polar',
          name: s.name,
          stack,
          data: s.values.map((v, j) => (own[j] ? { value: v, itemStyle: { color: own[j] } } : v)),
          roundCap: radial && !stack,
          barCategoryGap: radial ? '28%' : '12%',
          itemStyle: {
            color: colors[i],
            ...(radial ? {} : { borderColor: c.surface, borderWidth: 1 }),
          },
          emphasis: { focus: 'series' },
          label: settings.values
            ? {
                show: true,
                position: radial ? 'end' : 'middle',
                color: radial ? c.secondary : '#ffffff',
                fontSize: 10,
                formatter: (p: { value: unknown }) =>
                  formatValue(p.value, s.metric, { compact: true }),
              }
            : undefined,
        })) as SeriesOption[],
      },
    }
  }

  if (type === 'bubble') {
    const { dims, metrics } = roles(result, settings)
    const d = dims[0]
    const packed =
      settings.bubble_style === 'packed' || (settings.bubble_style !== 'axes' && metrics.length < 2)
    if (packed) {
      // One bubble per category, as large as its value, packed together without axes.
      const m = metrics[0]
      if (!d || !m) return null
      const di = result.columns.indexOf(d)
      const mi = result.columns.indexOf(m)
      const sums = new Map<string, { raw: unknown; value: number }>()
      for (const row of result.rows) {
        const k = keyOf(row[di])
        const e = sums.get(k) ?? { raw: row[di], value: 0 }
        e.value += Number(row[mi]) || 0
        sums.set(k, e)
      }
      const items = [...sums.entries()].sort((a, b) => b[1].value - a[1].value).slice(0, 30)
      const total = items.reduce((t, [, e]) => t + Math.abs(e.value), 0)
      const top = Math.max(1e-9, ...items.map(([, e]) => Math.abs(e.value)))
      const pal = paletteOf(settings, theme, items.length)
      let next = 0
      const nodes = items.map(([key, e]) => {
        const color = settings.series?.[key]?.color ?? valueColor(result, d, e.raw) ?? pal(next++)
        const size = 28 + 92 * Math.sqrt(Math.abs(e.value) / top)
        const name = formatValue(e.raw, d) || '∅'
        const text =
          settings.bubble_labels === 'value'
            ? formatValue(e.value, m, { compact: true })
            : settings.bubble_labels === 'name'
              ? name
              : percentText(total ? (Math.abs(e.value) / total) * 100 : 0, 0)
        return {
          key,
          raw: e.raw,
          name,
          value: e.value,
          symbolSize: size,
          itemStyle: {
            color: alpha(color, theme.dark ? 0.3 : 0.2),
            borderColor: alpha(color, 0.5),
            borderWidth: 1,
          },
          label: {
            show: size > 34,
            formatter: text,
            color,
            fontSize: Math.round(10 + size / 12),
            fontWeight: 600,
          },
          emphasis: { itemStyle: { color: alpha(color, theme.dark ? 0.45 : 0.32) } },
          colorOf: color,
        }
      })
      // Packed once, in abstract units; drawn fitted to whatever room the chart has.
      const circles = pack(nodes.map((n) => n.symbolSize / 2))
      const placed = placedLegend(
        settings,
        { side: 'bottom', align: 'center' },
        nodes.map((n) => n.name),
        {
          icon: 'circle',
          itemWidth: 8,
          itemHeight: 8,
          textStyle: { color: c.secondary },
          data: nodes.map((n) => n.name),
        },
      )
      const room = settings.legend === false ? NO_ROOM : placed.room
      const font =
        base.textStyle && 'fontFamily' in base.textStyle ? base.textStyle.fontFamily : 'sans-serif'
      return {
        clickColumn: d,
        targets: nodes.map((n) => ({ key: n.key, name: n.name, color: n.colorOf })),
        option: {
          ...base,
          tooltip: {
            ...base.tooltip,
            trigger: 'item',
            formatter: (p: unknown) => {
              const n = nodes[(p as { dataIndex: number }).dataIndex]
              if (!n) return ''
              return `<span style="display:inline-block;width:8px;height:8px;border-radius:50%;background:${n.colorOf};margin-right:6px"></span>${n.name}<br/><b>${formatValue(n.value, m)}</b> · ${percentText(total ? (Math.abs(n.value) / total) * 100 : 0)}`
            },
          },
          // A click on a name could not hide a bubble: the legend only names them.
          legend: settings.legend === false ? undefined : { ...placed.legend, selectedMode: false },
          series: [
            // Only for the legend, which reads its names and colours from a pie's slices.
            {
              type: 'pie',
              radius: 0,
              silent: true,
              label: { show: false },
              tooltip: { show: false },
              data: nodes.map((n) => ({ name: n.name, value: 0, itemStyle: { color: n.colorOf } })),
            },
            {
              type: 'custom',
              coordinateSystem: 'none',
              data: nodes.map((n, i) => ({ value: [i], name: n.name, raw: n.raw, key: n.key })),
              renderItem: (
                params: { dataIndex: number },
                api: { getWidth: () => number; getHeight: () => number },
              ) => {
                const n = nodes[params.dataIndex]
                const at = circles.items[params.dataIndex]
                if (!n || !at) return null
                const w = api.getWidth() - room.left - room.right
                const h = api.getHeight() - room.top - room.bottom
                const scale = Math.min((w - 8) / circles.width, (h - 8) / circles.height)
                const cx = room.left + w / 2 + (at.x - circles.cx) * scale
                const cy = room.top + h / 2 + (at.y - circles.cy) * scale
                const r = at.r * scale
                return {
                  type: 'group',
                  children: [
                    {
                      type: 'circle',
                      shape: { cx, cy, r },
                      style: {
                        fill: n.itemStyle.color,
                        stroke: n.itemStyle.borderColor,
                        lineWidth: 1,
                      },
                      emphasis: { style: { fill: n.emphasis.itemStyle.color } },
                    },
                    ...(r >= 16
                      ? [
                          {
                            type: 'text',
                            x: cx,
                            y: cy,
                            silent: true,
                            style: {
                              text: n.label.formatter,
                              fill: n.colorOf,
                              font: `600 ${Math.max(10, Math.min(26, Math.round(r / 2.6)))}px ${font}`,
                              align: 'center',
                              verticalAlign: 'middle',
                            },
                          },
                        ]
                      : []),
                  ],
                }
              },
            },
          ] as SeriesOption[],
        },
      }
    }
    // On two axes: x and y the first two measures, the size the third (or the second), a colour per category.
    const [mx, my, ms] = metrics
    if (!mx || !my) return null
    const sizeCol = ms ?? my
    const xi = result.columns.indexOf(mx)
    const yi = result.columns.indexOf(my)
    const si = result.columns.indexOf(sizeCol)
    const di = d ? result.columns.indexOf(d) : -1
    const top = Math.max(1e-9, ...result.rows.map((r) => Math.abs(Number(r[si]) || 0)))
    const groups = new Map<string, { raw: unknown; rows: (readonly unknown[])[] }>()
    for (const row of result.rows) {
      const k = di >= 0 ? keyOf(row[di]) : '__all__'
      const g = groups.get(k) ?? { raw: di >= 0 ? row[di] : null, rows: [] }
      g.rows.push(row)
      groups.set(k, g)
    }
    const list = [...groups.entries()].slice(0, 8)
    const pal = paletteOf(settings, theme, list.length)
    let next = 0
    const colors = list.map(
      ([k, g]) =>
        settings.series?.[k]?.color ??
        (d ? valueColor(result, d, g.raw) : undefined) ??
        pal(next++),
    )
    const show = (col: ResultColumn, v: unknown) => formatValue(v, col)
    const legend = list.length > 1 && settings.legend !== false
    const placed = placedLegend(
      settings,
      { side: 'top', align: 'start' },
      list.map(([, g]) => (d ? formatValue(g.raw, d) || '∅' : my.label)),
      { icon: 'circle', itemWidth: 8, itemHeight: 8, textStyle: { color: c.secondary } },
    )
    const room = legend ? placed.room : NO_ROOM
    return {
      ...(d ? { clickColumn: d } : {}),
      targets: d
        ? list.map(([k, g], i) => ({
            key: k,
            name: formatValue(g.raw, d) || '∅',
            color: colors[i] as string,
          }))
        : [],
      option: {
        ...base,
        color: colors,
        grid: {
          left: 8 + room.left,
          right: 24 + room.right,
          top: 14 + room.top,
          bottom: 26 + room.bottom,
          containLabel: true,
        },
        legend: legend ? placed.legend : undefined,
        tooltip: {
          ...base.tooltip,
          trigger: 'item',
          formatter: (p: unknown) => {
            const q = p as { seriesName: string; value: unknown[]; marker: string }
            const head = d ? `${q.marker} ${q.seriesName}<br/>` : ''
            return `${head}${$t('{column} : {value}', { column: mx.label, value: `<b>${show(mx, q.value[0])}</b>` })}<br/>${$t('{column} : {value}', { column: my.label, value: `<b>${show(my, q.value[1])}</b>` })}${ms ? `<br/>${$t('{column} : {value}', { column: ms.label, value: `<b>${show(ms, q.value[2])}</b>` })}` : ''}`
          },
        },
        xAxis: {
          type: 'value',
          scale: true,
          axisLabel: { formatter: axisLabel(mx), color: c.muted },
          splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
          axisLine: { lineStyle: { color: c.grid } },
          name: settings.x_label ?? mx.label,
          nameLocation: 'middle',
          nameGap: 26,
          nameTextStyle: { color: c.muted },
        },
        yAxis: {
          type: 'value',
          scale: true,
          axisLabel: { formatter: axisLabel(my), color: c.muted },
          splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
        },
        series: list.map(([, g], i) => ({
          type: 'scatter',
          name: d ? formatValue(g.raw, d) || '∅' : my.label,
          data: g.rows.map((r) => [r[xi], r[yi], r[si]]),
          symbolSize: (v: unknown[]) => 8 + 44 * Math.sqrt(Math.abs(Number(v[2]) || 0) / top),
          itemStyle: {
            color: alpha(colors[i] as string, 0.55),
            borderColor: colors[i],
            borderWidth: 1,
          },
          emphasis: { focus: 'series', itemStyle: { color: alpha(colors[i] as string, 0.8) } },
        })) as SeriesOption[],
      },
    }
  }

  if (type === 'scatter') {
    const { dims, metrics } = roles(result, settings)
    const [mx, my] = metrics.length >= 2 ? metrics : [dims[0], metrics[0]]
    if (!mx || !my) return null
    const xi = result.columns.indexOf(mx)
    const yi = result.columns.indexOf(my)
    return {
      option: {
        ...base,
        grid: { left: 8, right: 16, top: 16, bottom: 8, containLabel: true },
        tooltip: {
          ...base.tooltip,
          trigger: 'item',
          formatter: (p: unknown) => {
            const v = (p as { value: unknown[] }).value
            return `${$t('{column} : {value}', { column: mx.label, value: `<b>${formatValue(v[0], mx)}</b>` })}<br/>${$t('{column} : {value}', { column: my.label, value: `<b>${formatValue(v[1], my)}</b>` })}`
          },
        },
        xAxis: {
          type: isNumeric(mx) ? 'value' : 'category',
          axisLabel: { formatter: axisLabel(mx), color: c.muted },
          splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
          axisLine: { lineStyle: { color: c.grid } },
        },
        yAxis: {
          type: 'value',
          axisLabel: { formatter: axisLabel(my), color: c.muted },
          splitLine: { lineStyle: { color: c.grid, type: 'dashed' } },
        },
        series: [
          {
            type: 'scatter',
            symbolSize: 9,
            itemStyle: {
              color: settings.color ?? paletteOf(settings, theme, 1)(0),
              opacity: 0.75,
              borderColor: c.surface,
              borderWidth: 1,
            },
            data: result.rows.map((r) => [r[xi], r[yi]]) as never,
          },
        ],
      },
    }
  }

  if (type === 'gauge') {
    const { metrics } = roles(result, settings)
    const m = metrics[0]
    if (!m) return null
    const value = Number(result.rows[0]?.[result.columns.indexOf(m)]) || 0
    const min = settings.min ?? 0
    const max = gaugeMax(settings, value)
    const figure = figureFormat(m, settings, true)
    const style = settings.gauge_style ?? 'arc'
    const width = { thin: 8, normal: 14, thick: 24 }[settings.gauge_width ?? 'normal']
    const span = max - min || 1
    const share = (v: number) => Math.min(1, Math.max(0, (v - min) / span))
    const zones = colorZones(settings)
    const bands: [number, string][] = zones.map((z) => [z.to === null ? 1 : share(z.to), z.color])
    if (bands.length && (bands[bands.length - 1] as [number, string])[0] < 1)
      bands.push([1, c.grid])
    const color = zoneColor(settings, value) ?? settings.color ?? paletteOf(settings, theme, 1)(0)
    const needle = style === 'needle'
    const scale = settings.gauge_scale ?? needle
    const geometry = {
      arc: {
        startAngle: 210,
        endAngle: -30,
        radius: '92%',
        center: ['50%', '58%'],
        detail: [0, '0%'],
        title: [0, '32%'],
      },
      needle: {
        startAngle: 210,
        endAngle: -30,
        radius: '92%',
        center: ['50%', '58%'],
        detail: [0, '58%'],
        title: [0, '-32%'],
      },
      half: {
        startAngle: 180,
        endAngle: 0,
        radius: '90%',
        center: ['50%', '72%'],
        detail: [0, '-18%'],
        title: [0, '14%'],
      },
      ring: {
        startAngle: 90,
        endAngle: -270,
        radius: '86%',
        center: ['50%', '50%'],
        detail: [0, '0%'],
        title: [0, '30%'],
      },
    }[style]
    const label = (v: number) => formatValue(v, figure.col, { ...figure.opts, compact: true })
    return {
      option: {
        ...base,
        series: [
          {
            type: 'gauge',
            min,
            max,
            startAngle: geometry.startAngle,
            endAngle: geometry.endAngle,
            radius: geometry.radius,
            center: geometry.center,
            // A dial with zones shows them along its band, its needle saying where the value is.
            progress: {
              show: !(needle && bands.length),
              width,
              roundCap: !needle && style !== 'half',
              itemStyle: { color },
            },
            axisLine: {
              lineStyle: {
                width,
                color:
                  needle && bands.length
                    ? bands
                    : bands.length
                      ? bands.map(([to, col]) => [to, `${col}33`])
                      : [[1, c.grid]],
              },
              roundCap: !needle && style !== 'half',
            },
            pointer: needle
              ? {
                  show: true,
                  length: '62%',
                  width: 5,
                  offsetCenter: [0, 0],
                  itemStyle: { color: c.primary },
                }
              : { show: false },
            anchor: needle
              ? {
                  show: true,
                  size: 12,
                  showAbove: true,
                  itemStyle: { color: c.surface, borderColor: c.primary, borderWidth: 3 },
                }
              : { show: false },
            axisTick: {
              show: scale && style !== 'ring',
              distance: -width,
              length: Math.max(4, width / 3),
              splitNumber: 2,
              lineStyle: { color: c.surface, width: 1 },
            },
            splitLine: {
              show: scale && style !== 'ring',
              distance: -width,
              length: width,
              lineStyle: { color: c.surface, width: 2 },
            },
            axisLabel: {
              show: scale && style !== 'ring',
              distance: width + 6,
              color: c.muted,
              fontSize: 10,
              formatter: label,
            },
            splitNumber: 5,
            title: {
              show: !!settings.gauge_label,
              offsetCenter: geometry.title,
              color: c.secondary,
              fontSize: 12,
            },
            detail: {
              valueAnimation: true,
              offsetCenter: geometry.detail,
              fontSize: style === 'ring' ? 26 : 24,
              fontWeight: 600,
              color: c.primary,
              formatter: (v: number) => formatValue(v, figure.col, figure.opts),
            },
            data: [{ value, name: m.label }],
          },
        ],
      },
    }
  }

  if (type === 'radar') {
    const { x, series, categories } = cartesian(result, settings)
    if (!x || series.length === 0 || categories.length < 3) return null
    const pal = paletteOf(settings, theme, series.length)
    let next = 0
    const colors = series.map(
      (s) =>
        settings.series?.[s.key]?.color ??
        (s.key === '__other__'
          ? theme.dark
            ? OTHER.dark
            : OTHER.light
          : (s.look ?? pal(s.slot ?? next++))),
    )
    // One scale for every spoke: the shapes compare.
    const top = Math.max(0, ...series.flatMap((s) => s.values.map((v) => v ?? 0)))
    const max =
      top > 0
        ? 10 ** Math.floor(Math.log10(top)) * Math.ceil(top / 10 ** Math.floor(Math.log10(top)))
        : 1
    const legend = series.length > 1 && settings.legend !== false
    const placed = placedLegend(
      settings,
      { side: 'top', align: 'start' },
      series.map((s) => s.name),
      {
        icon: 'roundRect',
        itemWidth: 10,
        itemHeight: 10,
        itemGap: 18,
        textStyle: { color: c.secondary },
      },
    )
    return {
      orderable: true,
      targets: series.map((s, i) => ({ key: s.key, name: s.name, color: colors[i] as string })),
      option: {
        ...base,
        color: colors,
        legend: legend ? placed.legend : undefined,
        tooltip: { ...base.tooltip, trigger: 'item' },
        radar: {
          indicator: categories.map((v) => ({
            name: v === OTHER_CATEGORY ? $t('Autres') : formatValue(v, x) || '∅',
            max,
          })),
          center: circleCenter(legend ? placed.side : null, 52, 4),
          radius: '66%',
          splitNumber: 4,
          axisName: { color: c.secondary, fontSize: 11 },
          splitLine: { lineStyle: { color: c.grid } },
          splitArea: { show: false },
          axisLine: { lineStyle: { color: c.grid } },
        },
        series: [
          {
            type: 'radar',
            symbol: 'circle',
            symbolSize: 5,
            data: series.map((s, i) => ({
              name: s.name,
              value: s.values.map((v) => v ?? 0),
              lineStyle: { color: colors[i], width: 2 },
              itemStyle: { color: colors[i], borderColor: c.surface, borderWidth: 1 },
              areaStyle: { color: alpha(colors[i] as string, series.length > 1 ? 0.1 : 0.18) },
              label: settings.values
                ? {
                    show: true,
                    color: c.secondary,
                    fontSize: 10,
                    formatter: (p: { value: unknown }) =>
                      formatValue(p.value, s.metric, { compact: true }),
                  }
                : undefined,
            })),
          },
        ] as SeriesOption[],
      },
    }
  }

  // Cartesian: bar, row, line, area, combo.
  const { x, series, categories, split } = cartesian(result, settings)
  if (!x || series.length === 0) return null
  // A forecast prolongs a series in time: its periods join the axis, drawn in dashes.
  const unit = x.unit as TemporalUnit | undefined
  const horizon = Math.min(Math.max(Math.round(settings.forecast ?? 0), 0), 36)
  let forecasts: (Forecast | null)[] = []
  let forecastFrom: number | undefined
  // The forecast series, by name: the legend and the tooltip tell them apart.
  const forecastNames = new Set<string>()
  const forecastName = (series: string) => {
    const name = $t('{series} · prévision', { series })
    forecastNames.add(name)
    return name
  }
  if (
    horizon > 0 &&
    isTemporal(x) &&
    unit &&
    FORECAST_UNITS.includes(unit) &&
    type !== 'row' &&
    settings.stack !== 'percent'
  ) {
    const future = nextPeriods(categories[categories.length - 1], unit, horizon)
    forecasts = future
      ? series.map((s) =>
          s.key === '__other__'
            ? null
            : forecast(s.values, horizon, settings.forecast_method ?? 'auto', unit),
        )
      : []
    if (future && forecasts.some(Boolean)) {
      forecastFrom = categories.length
      categories.push(...future)
    } else forecasts = []
  }
  const brand = theme.dark ? FORECAST_GREEN.dark : FORECAST_GREEN.light
  const horizontal = type === 'row'
  const stack = settings.stack && settings.stack !== 'none' ? 'total' : undefined
  const percent = settings.stack === 'percent'
  const metric = series[0]?.metric
  const totals = categories.map((_, i) =>
    series.reduce((s, x) => s + Math.abs(x.values[i] ?? 0), 0),
  )
  // A slider to scroll many categories — not on paper, which shows them all.
  const many = categories.length > 40 && theme.animation !== false
  const catAxis = {
    type: 'category' as const,
    data: categories.map((v) => (v === OTHER_CATEGORY ? $t('Autres') : formatValue(v, x) || '∅')),
    axisTick: { show: false },
    axisLine: { lineStyle: { color: c.grid } },
    axisLabel: {
      color: c.muted,
      hideOverlap: true,
      ...(horizontal ? { width: 180, overflow: 'truncate' as const } : {}),
      ...(settings.x_rotate ? { rotate: settings.x_rotate } : {}),
    },
    ...(settings.x_axis === false ? { show: false } : {}),
    inverse: horizontal,
  }
  // Lines and areas over dates may sit on a continuous time axis: periods spaced as they are.
  const timeAxis = !!settings.x_time && isTemporal(x) && (type === 'line' || type === 'area')
  const at = (j: number) => timeOf(categories[j])
  const onAxis = (values: readonly unknown[]) =>
    timeAxis ? values.map((v, j) => [at(j), v]) : values
  const isoOf = (t: number) => new Date(t).toISOString()
  const timeAx = {
    type: 'time' as const,
    axisTick: { show: false },
    axisLine: { lineStyle: { color: c.grid } },
    axisLabel: {
      color: c.muted,
      hideOverlap: true,
      formatter: (t: number) =>
        formatValue(x.type === 'date' ? isoOf(t).slice(0, 10) : isoOf(t), x),
    },
    splitLine: { show: false },
    ...(settings.x_axis === false ? { show: false } : {}),
  }
  const valAxis = {
    type: settings.y_scale === 'log' ? ('log' as const) : ('value' as const),
    ...(settings.y_min !== undefined && settings.y_min !== null ? { min: settings.y_min } : {}),
    ...(settings.y_max !== undefined && settings.y_max !== null
      ? { max: percent ? 100 : settings.y_max }
      : percent
        ? { max: 100 }
        : {}),
    axisLabel: {
      color: c.muted,
      formatter: percent ? (v: number) => percentText(v) : axisLabel(metric),
    },
    splitLine: {
      show: settings.grid_lines !== false,
      lineStyle: { color: c.grid, type: 'dashed' as const },
    },
    ...(settings.y_axis === false ? { show: false } : {}),
    ...(settings.y_label ? { name: settings.y_label, nameTextStyle: { color: c.muted } } : {}),
  }
  const width =
    settings.bar_width === 'thin' ? '35%' : settings.bar_width === 'wide' ? '80%' : '58%'
  // A series per value: the value's own colour, else the palette's next — the chosen colour above all.
  const pal = paletteOf(settings, theme, series.length)
  let next = 0
  const muted = theme.dark ? OTHER.dark : OTHER.light
  const colors = series.map(
    (s) =>
      settings.series?.[s.key]?.color ??
      (series.length === 1 && settings.color
        ? settings.color
        : s.key === '__other__'
          ? muted
          : (s.look ?? pal(s.slot ?? next++))),
  )
  // One series over categories: each bar takes its category's colour — chosen, or its own look.
  const single =
    series.length === 1 && !settings.color && !settings.series?.[series[0]?.key ?? '']?.color
  const barLooks =
    single && !isTemporal(x)
      ? categories.map((v) =>
          v === OTHER_CATEGORY
            ? muted
            : (settings.series?.[keyOf(v)]?.color ?? valueColor(result, x, v)),
        )
      : []
  // One mark stands out — the highest, the lowest or the last —, the others recede.
  // « Autres » sums the rest: it is neither the highest nor part of an average.
  const first = (series[0]?.values ?? []).map((v, j) =>
    categories[j] === OTHER_CATEGORY ? null : v,
  )
  const spot =
    series.length === 1 &&
    settings.highlight &&
    settings.highlight !== 'none' &&
    first.some((v) => v !== null)
      ? settings.highlight === 'last'
        ? first.length - 1 - [...first].reverse().findIndex((v) => v !== null)
        : first.reduce<number>(
            (best, v, j) =>
              v === null
                ? best
                : best < 0 ||
                    (settings.highlight === 'max'
                      ? v > (first[best] as number)
                      : v < (first[best] as number))
                  ? j
                  : best,
            -1,
          )
      : -1
  const lines =
    series.length >= 2 && series.length <= 4 && (type === 'line' || type === 'area') && !horizontal
  // Names at the end of measured lines would sit on their forecast: not with one.
  const endLabels = lines && settings.end_labels !== false && forecastFrom === undefined
  const layout = seriesLayout(type, series, settings)
  const twoAxes = layout.some((l) => l.axis === 'right')
  // Measures of different kinds — euros and counts — each read in its own format in the tooltip.
  const mixed = !percent && series.some((s) => s.metric?.name !== metric?.name)
  const seriesTip = (m: ResultColumn | undefined) =>
    mixed && m ? { tooltip: { valueFormatter: (v: unknown) => formatValue(v, m) } } : {}
  // On the right axis: its index, and a stack of its own.
  const onSide = (i: number) =>
    twoAxes && layout[i]?.axis === 'right' ? { yAxisIndex: 1 } : twoAxes ? { yAxisIndex: 0 } : {}
  const stackOf = (i: number) =>
    stack && twoAxes && layout[i]?.axis === 'right' ? `${stack}-right` : stack
  const out: SeriesOption[] = series.map((s, i) => {
    const display = layout[i]?.display ?? 'bar'
    const color = colors[i] as string
    const values = percent
      ? s.values.map((v, j) => (v === null ? null : (Math.abs(v) / (totals[j] || 1)) * 100))
      : s.values
    const data =
      display === 'bar' && (barLooks.some(Boolean) || spot >= 0)
        ? values.map((v, j) => {
            const own =
              spot >= 0
                ? j === spot
                  ? (barLooks[j] ?? color)
                  : alpha(barLooks[j] ?? color, 0.28)
                : barLooks[j]
            return own ? { value: v, itemStyle: { color: own } } : v
          })
        : values
    // Values on the marks: all of them when they are few; else the extremes and the last only.
    const finite = values.filter((v): v is number => v !== null)
    const hi = Math.max(...finite)
    const lo = Math.min(...finite)
    const lastIndex = values.length - 1 - [...values].reverse().findIndex((v) => v !== null)
    const fewEnough = categories.length <= 16 || !!settings.values_all
    // A stacked line or area names each value inside its band — under its top edge — and is silent
    // where the band is too thin to hold it: their edges meet, their labels would pile up.
    const inBand = !!stack && display !== 'bar'
    const fullHeight = percent ? 100 : Math.max(0, ...totals)
    const label = (position: string) =>
      settings.values || spot >= 0
        ? {
            show: true,
            position,
            color: inBand ? c.primary : c.secondary,
            fontSize: 11,
            ...(inBand ? { fontWeight: 600, distance: 4 } : {}),
            formatter: (p: { value: unknown; dataIndex: number }) => {
              const v = (Array.isArray(p.value) ? p.value[1] : p.value) as number | null
              if (v === null || v === undefined) return ''
              if (inBand && Math.abs(v) < fullHeight * (settings.values_all ? 0.04 : 0.08))
                return ''
              const shown =
                spot >= 0 && !settings.values
                  ? p.dataIndex === spot
                  : fewEnough || v === hi || v === lo || p.dataIndex === lastIndex
              return shown
                ? percent
                  ? percentText(v, 0)
                  : formatValue(v, s.metric, { compact: true })
                : ''
            },
          }
        : undefined
    // In a stack, only the outer end is rounded; a hairline of the surface parts the segments.
    const lastBar = stack ? i === series.length - 1 : true
    const r = theme.barRadius ?? 6
    const radius = lastBar ? (horizontal ? [0, r, r, 0] : [r, r, 0, 0]) : 0
    const fc = forecasts[i]
    const fcColor = series.length === 1 ? brand : color
    if (display === 'bar' && fc) {
      // Forecast bars: the green of insights, in dashes, lightly filled.
      ;(data as unknown[]).push(
        ...Array.from({ length: (forecastFrom as number) - values.length }, () => null),
        ...fc.values.map((v) => ({
          value: v,
          itemStyle: {
            color: alpha(fcColor, 0.18),
            borderColor: fcColor,
            borderType: 'dashed',
            borderWidth: 1.5,
            borderRadius: radius,
          },
        })),
      )
    }
    if (display === 'bar') {
      const totalsLabel =
        stack && !percent && settings.stack_totals && i === series.length - 1
          ? {
              show: true,
              position: horizontal ? 'right' : 'top',
              color: c.primary,
              fontSize: 11,
              fontWeight: 600,
              formatter: (p: { dataIndex: number }) =>
                formatValue(totals[p.dataIndex], s.metric, { compact: true }),
            }
          : undefined
      return {
        type: 'bar',
        name: s.name,
        data,
        stack: stackOf(i),
        ...onSide(i),
        ...seriesTip(s.metric),
        barMaxWidth: 48,
        barWidth: series.length > 1 && !stack ? undefined : width,
        itemStyle: {
          color,
          ...barFill(settings.bar_fill ?? theme.barFill, color, horizontal),
          borderRadius: radius,
          ...(stack ? { borderColor: c.surface, borderWidth: 1 } : {}),
        },
        emphasis: { focus: 'series' },
        label:
          totalsLabel ??
          (stack
            ? settings.values
              ? { ...label('inside'), color: '#ffffff' }
              : undefined
            : label(horizontal ? 'right' : 'top')),
      } as SeriesOption
    }
    const smooth = settings.line_style === 'smooth'
    const pointsSeen =
      settings.markers === 'always' || (settings.markers !== 'never' && categories.length <= 24)
    const labelled = settings.values || spot >= 0
    return {
      type: 'line',
      name: s.name,
      data: onAxis(data as unknown[]),
      stack: stackOf(i),
      ...onSide(i),
      ...seriesTip(s.metric),
      smooth,
      step: settings.line_style === 'step' ? 'middle' : undefined,
      connectNulls: true,
      // A line's labels hang on its points, which ECharts thins out when dense: with values shown,
      // every point is kept — unseen where points would not be drawn.
      showSymbol: pointsSeen || !!labelled,
      showAllSymbol: labelled ? true : 'auto',
      symbolSize: pointsSeen ? 7 : 0,
      lineStyle: { width: 2, color },
      itemStyle: { color, borderColor: c.surface, borderWidth: 2 },
      areaStyle:
        display === 'area'
          ? settings.gradient === false || stack
            ? { opacity: stack ? 0.55 : 0.14, color }
            : {
                color: {
                  type: 'linear',
                  x: 0,
                  y: 0,
                  x2: 0,
                  y2: 1,
                  colorStops: [
                    { offset: 0, color: alpha(color, 0.32) },
                    { offset: 1, color: alpha(color, 0.02) },
                  ],
                },
              }
          : undefined,
      emphasis: { focus: 'series' },
      label: label(inBand ? 'bottom' : 'top'),
      ...(inBand && !endLabels && !settings.values_all
        ? { labelLayout: { hideOverlap: true } }
        : {}),
      // The highlighted point, ringed and labelled.
      ...(spot >= 0
        ? {
            markPoint: {
              symbol: 'circle',
              symbolSize: 12,
              itemStyle: { color, borderColor: c.surface, borderWidth: 3 },
              label: { show: false },
              data: [{ coord: [timeAxis ? at(spot) : spot, values[spot]] }],
            },
          }
        : {}),
      // Two to four lines are named at their end: the eye need not go back to the legend.
      ...(endLabels
        ? {
            endLabel: {
              show: true,
              formatter: '{a}',
              color,
              fontSize: 11,
              fontWeight: 600,
              distance: 6,
            },
            labelLayout: { moveOverlap: 'shiftY' },
          }
        : {}),
    } as SeriesOption
  })
  if (forecastFrom !== undefined) {
    const n = forecastFrom
    const label = (j: number) => (catAxis.data[j] as string) ?? ''
    series.forEach((s, i) => {
      const fc = forecasts[i]
      const display = layout[i]?.display ?? 'bar'
      if (!fc || display === 'bar') return
      const fcColor = series.length === 1 ? brand : (colors[i] as string)
      // From the last measured point on, so the dashes continue the line.
      const lastAt = s.values.length - 1 - [...s.values].reverse().findIndex((v) => v !== null)
      const data: (number | null)[] = Array.from({ length: n + horizon }, () => null)
      data[lastAt] = s.values[lastAt] ?? null
      fc.values.forEach((v, k) => {
        data[n + k] = v
      })
      out.push({
        type: 'line',
        name: forecastName(s.name),
        data: onAxis(data),
        ...(stack ? { stack: 'forecast' } : {}),
        ...onSide(i),
        smooth: settings.line_style === 'smooth',
        connectNulls: true,
        showSymbol: horizon <= 12,
        symbol: 'circle',
        symbolSize: 6,
        lineStyle: { width: 2, type: 'dashed', color: fcColor },
        itemStyle: { color: fcColor, borderColor: c.surface, borderWidth: 2 },
        areaStyle:
          display === 'area'
            ? {
                color: {
                  type: 'linear',
                  x: 0,
                  y: 0,
                  x2: 0,
                  y2: 1,
                  colorStops: [
                    { offset: 0, color: alpha(fcColor, 0.2) },
                    { offset: 1, color: alpha(fcColor, 0.02) },
                  ],
                },
              }
            : undefined,
        emphasis: { focus: 'series' },
      } as SeriesOption)
      // The 80 % interval of a single forecast: a band that widens with the horizon.
      if (series.length === 1 && !stack && settings.forecast_band !== false) {
        const base: (number | null)[] = Array.from({ length: n + horizon }, () => null)
        const width: (number | null)[] = Array.from({ length: n + horizon }, () => null)
        base[lastAt] = s.values[lastAt] ?? null
        width[lastAt] = 0
        fc.lower.forEach((v, k) => {
          base[n + k] = v
          width[n + k] = (fc.upper[k] as number) - v
        })
        const quiet = {
          type: 'line',
          stack: 'band',
          ...onSide(i),
          symbol: 'none',
          connectNulls: true,
          silent: true,
          lineStyle: { opacity: 0 },
          emphasis: { disabled: true },
          smooth: settings.line_style === 'smooth',
        }
        out.push({ ...quiet, name: `${HIDDEN}bas`, data: onAxis(base) } as SeriesOption)
        out.push({
          ...quiet,
          name: `${HIDDEN}haut`,
          data: onAxis(width),
          areaStyle: { color: alpha(fcColor, 0.13) },
        } as SeriesOption)
      }
    })
    // The forecast periods, shaded and named.
    const host = out[0] as { markArea?: unknown }
    host.markArea = {
      silent: true,
      itemStyle: { color: alpha(brand, theme.dark ? 0.08 : 0.06) },
      label: {
        show: true,
        position: 'insideTop',
        color: brand,
        fontSize: 10,
        fontWeight: 600,
        formatter: $t('Prévision'),
      },
      data: [
        [
          { xAxis: timeAxis ? at(n) : label(n) },
          { xAxis: timeAxis ? at(n + horizon - 1) : label(n + horizon - 1) },
        ],
      ],
    }
  }

  // Periods set apart (« area pieces »): a band and a name over each, and with a single line,
  // the line itself in the period's colour.
  const pieces =
    (type === 'line' || type === 'area') && !horizontal
      ? (settings.pieces ?? []).flatMap((piece, k) => {
          let a = categories.findIndex((v) => keyOf(v) === piece.from)
          let b = categories.findIndex((v) => keyOf(v) === piece.to)
          if (a < 0 || b < 0) return []
          if (a > b) [a, b] = [b, a]
          return [{ a, b, color: piece.color ?? pal(series.length + k), label: piece.label ?? '' }]
        })
      : []
  if (pieces.length && out[0]) {
    const host = out[0] as { markArea?: { data?: unknown[] } & Record<string, unknown> }
    const bands = pieces.map((p) => [
      {
        xAxis: timeAxis ? at(p.a) : catAxis.data[p.a],
        itemStyle: { color: alpha(p.color, theme.dark ? 0.12 : 0.09) },
        label: {
          show: !!p.label,
          formatter: p.label,
          color: p.color,
          fontSize: 10,
          fontWeight: 600,
          position: 'insideTop',
        },
      },
      { xAxis: timeAxis ? at(p.b) : catAxis.data[p.b] },
    ])
    host.markArea = host.markArea
      ? { ...host.markArea, data: [...(host.markArea.data ?? []), ...bands] }
      : { silent: true, data: bands }
    if (series.length === 1) {
      // The visual map paints the line (and its area) piece by piece; it needs them uncoloured.
      const line = out[0] as { lineStyle?: object; itemStyle?: object; areaStyle?: object }
      line.lineStyle = { width: 2 }
      line.itemStyle = { borderColor: c.surface, borderWidth: 2 }
      if (line.areaStyle) line.areaStyle = { opacity: 0.18 }
    }
  }
  const visualMap =
    pieces.length && series.length === 1
      ? {
          type: 'piecewise' as const,
          show: false,
          dimension: 0,
          seriesIndex: 0,
          pieces: pieces.map((p) => ({
            gte: timeAxis ? (at(p.a) as number) : p.a,
            lte: timeAxis ? (at(p.b) as number) : p.b,
            color: p.color,
          })),
          outOfRange: { color: colors[0] as string },
        }
      : undefined

  // Reference lines: a goal, the average, the median — on the first series.
  const marks: unknown[] = []
  if (settings.goal !== undefined && settings.goal !== null) {
    marks.push({
      ...(horizontal ? { xAxis: settings.goal } : { yAxis: settings.goal }),
      label: { formatter: settings.goal_label || $t('Objectif') },
    })
  }
  const counted = first.filter((v): v is number => v !== null).sort((a, b) => a - b)
  for (const kind of counted.length ? (settings.ref_lines ?? []) : []) {
    const name = kind === 'average' ? $t('Moyenne') : $t('Médiane')
    const mid = Math.floor(counted.length / 2)
    const value =
      kind === 'average'
        ? counted.reduce((a, b) => a + b, 0) / counted.length
        : counted.length % 2
          ? (counted[mid] as number)
          : ((counted[mid - 1] as number) + (counted[mid] as number)) / 2
    marks.push({
      ...(horizontal ? { xAxis: value } : { yAxis: value }),
      label: { formatter: `${name} · ${formatValue(value, metric ?? x, { compact: true })}` },
    })
  }
  if (marks.length && out[0] && !percent) {
    ;(out[0] as { markLine?: unknown }).markLine = {
      symbol: 'none',
      silent: true,
      lineStyle: { color: c.secondary, type: 'dashed', width: 1 },
      label: { color: c.secondary, fontSize: 11, position: horizontal ? 'end' : 'insideEndTop' },
      data: marks,
    }
  }
  const legend = series.length > 1 && settings.legend !== false
  // Several forecasts wear their series' colour in dashes: the legend need not repeat them.
  const legendNames = out
    .map((o) => (o as { name?: string }).name)
    .filter(
      (name): name is string =>
        !!name && !name.startsWith(HIDDEN) && (series.length === 1 || !forecastNames.has(name)),
    )
  const legendShown = legend || forecastFrom !== undefined
  const placed = placedLegend(settings, { side: 'top', align: 'start' }, legendNames, {
    icon: 'roundRect',
    itemWidth: 10,
    itemHeight: 10,
    itemGap: 18,
    textStyle: { color: c.secondary },
    data: legendNames,
  })
  const room = legendShown ? placed.room : NO_ROOM
  const targets: ColorTarget[] =
    single && !isTemporal(x) && categories.length <= 40
      ? categories.flatMap((v, j) =>
          v === OTHER_CATEGORY
            ? []
            : [
                {
                  key: keyOf(v),
                  name: formatValue(v, x) || '∅',
                  color: barLooks[j] ?? (colors[0] as string),
                },
              ],
        )
      : series
          .filter((s) => s.key !== '__other__')
          .map((s) => ({ key: s.key, name: s.name, color: colors[series.indexOf(s)] as string }))
  return {
    clickColumn: x,
    categories,
    targets,
    orderable: !(single && !isTemporal(x) && categories.length <= 40),
    layout,
    ...(forecastFrom !== undefined ? { forecastFrom } : {}),
    // The first series are the measured ones, in order: a forecast's come after them.
    ...(split ? { split: { column: split, values: series.map((s) => s.raw) } } : {}),
    option: {
      ...base,
      color: colors,
      grid: {
        left: 8 + room.left,
        right: (endLabels ? 72 : 16) + room.right,
        top: 14 + room.top,
        bottom: (many ? 34 : 6) + room.bottom,
        containLabel: true,
      },
      legend: legendShown ? placed.legend : undefined,
      tooltip: {
        ...base.tooltip,
        trigger: 'axis',
        ...(forecastFrom !== undefined || timeAxis
          ? {
              formatter: (params: unknown) => {
                const list = (Array.isArray(params) ? params : [params]) as {
                  seriesName: string
                  value: unknown
                  marker: string
                  axisValueLabel: string
                  dataIndex: number
                }[]
                const valueOf = (v: unknown) =>
                  Array.isArray(v)
                    ? v[1]
                    : typeof v === 'object' && v !== null && 'value' in v
                      ? (v as { value: unknown }).value
                      : v
                const forecastAt = (j: number) => forecastFrom !== undefined && j >= forecastFrom
                const shown = list.filter(
                  (p) =>
                    !p.seriesName.startsWith(HIDDEN) &&
                    valueOf(p.value) !== null &&
                    valueOf(p.value) !== undefined &&
                    (forecastAt(p.dataIndex) || !forecastNames.has(p.seriesName)),
                )
                if (!shown.length) return ''
                const j = list[0]?.dataIndex ?? 0
                const when = timeAxis
                  ? formatValue(categories[j], x)
                  : (list[0]?.axisValueLabel ?? '')
                const head = `${when}${forecastAt(j) ? ` · <i>${$t('prévision')}</i>` : ''}`
                return [
                  head,
                  ...shown.map(
                    (p) =>
                      `${p.marker} ${p.seriesName} <b style="float:right;margin-left:16px">${formatValue(valueOf(p.value), (mixed ? series.find((s) => p.seriesName.startsWith(s.name))?.metric : undefined) ?? metric ?? x)}</b>`,
                  ),
                ].join('<br/>')
              },
            }
          : {}),
        axisPointer: {
          type: type === 'line' || type === 'area' ? 'line' : 'shadow',
          lineStyle: { color: c.muted },
          shadowStyle: { color: theme.dark ? 'rgba(255,255,255,.04)' : 'rgba(0,0,0,.035)' },
        },
        valueFormatter: (v) => (percent ? percentText(Number(v)) : formatValue(v, metric ?? x)),
      },
      dataZoom:
        many && !horizontal
          ? [
              { type: 'inside' },
              {
                type: 'slider',
                height: 16,
                bottom: 4 + room.bottom,
                borderColor: 'transparent',
                fillerColor: theme.dark ? 'rgba(255,255,255,.08)' : 'rgba(0,0,0,.06)',
                showDetail: false,
              },
            ]
          : undefined,
      ...(visualMap ? { visualMap } : {}),
      xAxis: horizontal ? valAxis : timeAxis ? timeAx : catAxis,
      yAxis: horizontal
        ? catAxis
        : twoAxes
          ? [
              {
                ...valAxis,
                axisLabel: {
                  ...valAxis.axisLabel,
                  formatter: axisLabel(series[layout.findIndex((l) => l.axis === 'left')]?.metric),
                },
              },
              {
                type: settings.y_scale === 'log' ? ('log' as const) : ('value' as const),
                position: 'right' as const,
                ...(settings.y2_min !== undefined && settings.y2_min !== null
                  ? { min: settings.y2_min }
                  : {}),
                ...(settings.y2_max !== undefined && settings.y2_max !== null
                  ? { max: settings.y2_max }
                  : {}),
                axisLabel: {
                  color: c.muted,
                  formatter: axisLabel(series[layout.findIndex((l) => l.axis === 'right')]?.metric),
                },
                // The left axis draws the grid: two would cross.
                splitLine: { show: false },
                ...(settings.y_axis === false ? { show: false } : {}),
              },
            ]
          : valAxis,
      series: out,
    },
  }
}

/** A date marked on a chart over time — a strike, a launch —, or a span. */
export interface ChartAnnotation {
  readonly at: string
  readonly end?: string | null
  readonly label: string
  readonly color?: string | null
}

/**
 * The chart with its annotations: a line at each date, a band over each span, their label above
 * — on an axis of dates, the category they fall in.
 */
export function withAnnotations(
  model: ChartModel,
  annotations: readonly ChartAnnotation[],
  dark: boolean,
): ChartModel {
  if (!annotations.length) return model
  const option = model.option
  const axis = (Array.isArray(option.xAxis) ? option.xAxis[0] : option.xAxis) as
    | { type?: string; data?: unknown[] }
    | undefined
  if (!axis) return model
  const ink = dark ? '#d4d4d8' : '#3f3f46'
  // A date's place on the axis: itself on a time axis; on categories, the one it falls in.
  const place = (day: string): string | number | null => {
    if (axis.type === 'time') return day
    const data = (axis.data ?? []).map((d) =>
      String((d as { value?: unknown })?.value ?? d).slice(0, 10),
    )
    if (!data.length || !/^\d{4}-\d{2}-\d{2}$/.test(data[0] ?? '')) return null
    let index = -1
    for (let i = 0; i < data.length; i++) if ((data[i] ?? '') <= day) index = i
    return index < 0 ? null : index
  }
  const lines: unknown[] = []
  const areas: unknown[] = []
  for (const a of annotations) {
    const from = place(a.at)
    if (from === null) continue
    const color = a.color ?? ink
    const label = {
      show: true,
      formatter: readableMentions(a.label),
      color,
      fontSize: 11,
      fontWeight: 600,
      position: 'insideEndTop' as const,
    }
    if (a.end) {
      const to = place(a.end)
      if (to !== null) {
        areas.push([
          {
            xAxis: from,
            name: a.label,
            itemStyle: { color: `${color}22` },
            label: { show: true, color, fontSize: 11, fontWeight: 600, position: 'insideTop' },
          },
          { xAxis: to },
        ])
        continue
      }
    }
    lines.push({
      xAxis: from,
      name: a.label,
      lineStyle: { color, type: 'solid', width: 1.5 },
      label,
    })
  }
  if (!lines.length && !areas.length) return model
  const series = [
    ...((Array.isArray(option.series)
      ? option.series
      : option.series
        ? [option.series]
        : []) as unknown[]),
  ]
  series.push({
    type: 'line',
    name: HIDDEN,
    data: [],
    silent: true,
    tooltip: { show: false },
    ...(lines.length ? { markLine: { symbol: 'none', silent: true, data: lines } } : {}),
    ...(areas.length ? { markArea: { silent: true, data: areas } } : {}),
  })
  // The legend names what it named: the marks' series stays out of it.
  const legend =
    option.legend && !Array.isArray(option.legend) && !(option.legend as { data?: unknown }).data
      ? {
          ...(option.legend as object),
          data: series
            .slice(0, -1)
            .map((x) => (x as { name?: string }).name)
            .filter((n): n is string => !!n && n !== HIDDEN),
        }
      : option.legend
  return {
    ...model,
    option: {
      ...option,
      series: series as EChartsOption['series'],
      ...(legend ? { legend: legend as EChartsOption['legend'] } : {}),
    },
  }
}

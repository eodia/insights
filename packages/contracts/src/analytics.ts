import type { ColumnFormat, LookColor, NumberStyle } from './metadata'

/**
 * Analyse : les questions posées aux sources, leur affichage, et les tableaux de bord qui
 * les rassemblent. Un seul vocabulaire pour le noyau, qui compile vers Trino SQL et exécute,
 * et pour l'interface, qui construit à la souris.
 *
 * Repris de BaseDB (AGPL-3.0-or-later) et adapté : une question construite à la souris cite
 * une table synchronisée (ou une question, un modèle) par identifiant et ses colonnes par leur
 * nom physique ; elle ne contient jamais de SQL. Aucune ne porte de droit : chacun lit avec
 * les siens, appliqués par Trino via l'endpoint OPA.
 */

// ── Dates ───────────────────────────────────────────────────────────────────

/** What a date is cut to when grouped: the period it falls in. */
export const TEMPORAL_UNITS = ['minute', 'hour', 'day', 'week', 'month', 'quarter', 'year'] as const

/** What is read off a date when grouped: a rank that repeats — the day of the week. */
export const TEMPORAL_EXTRACTIONS = [
  'hour_of_day',
  'day_of_week',
  'day_of_month',
  'week_of_year',
  'month_of_year',
  'quarter_of_year',
] as const

export type TemporalTruncation = (typeof TEMPORAL_UNITS)[number]
export type TemporalExtraction = (typeof TEMPORAL_EXTRACTIONS)[number]
export type TemporalUnit = TemporalTruncation | TemporalExtraction

export const isTemporalUnit = (value: unknown): value is TemporalUnit =>
  (TEMPORAL_UNITS as readonly unknown[]).includes(value) ||
  (TEMPORAL_EXTRACTIONS as readonly unknown[]).includes(value)

/** The next finer period, for a drill into a point: a month opens on its weeks. */
export function finerUnit(unit: TemporalUnit): TemporalTruncation | null {
  switch (unit) {
    case 'year':
      return 'quarter'
    case 'quarter':
      return 'month'
    case 'month':
      return 'week'
    case 'week':
      return 'day'
    case 'day':
      return 'hour'
    case 'hour':
      return 'minute'
    default:
      return null
  }
}

// ── Questions built with the mouse ──────────────────────────────────────────

/** A column of the query: a field of the source table, or of one of its joins. */
export interface ColumnRef {
  /** The alias of the join the column comes from; absent: the source table. */
  readonly join?: string
  /** Physical name of the field, or a system column (`_created_at`…). */
  readonly field: string
}

/** A column the rows are grouped by. */
export interface Breakout extends ColumnRef {
  /** For a date: the period it is cut to, or the rank read off it. */
  readonly unit?: TemporalUnit
  /** For a number: the width of each bin, or `auto` for about ten bins. */
  readonly bin?: number | 'auto'
}

export const AGGREGATION_FNS = [
  'count',
  'distinct',
  'sum',
  'avg',
  'median',
  'min',
  'max',
  'stddev',
  'cum_count',
  'cum_sum',
  'metric',
  'custom',
] as const
export type AggregationFn = (typeof AGGREGATION_FNS)[number]

/** The functions that read no column. */
export const COLUMNLESS_FNS: ReadonlySet<AggregationFn> = new Set([
  'count',
  'cum_count',
  'metric',
  'custom',
])

export interface Aggregation {
  readonly fn: AggregationFn
  /** Absent for `count`, `cum_count`, `metric` and `custom`. */
  readonly column?: ColumnRef
  /** For `metric`: the identifier of the saved metric. */
  readonly metric?: string
  /**
   * For `custom`: a Trino SQL expression aggregating the rows, `sum(prix * quantite)` (needs
   * the SQL query level). It cites the source's columns, and `alias.colonne` for a join.
   */
  readonly expression?: string
  /** What the result column is called; the kernel names it when absent. */
  readonly label?: string
  /** How its values read, over the format of the column it reads. */
  readonly format?: ColumnFormat
}

/** Where rows come from: a synchronised table, or a saved question / model. */
export type SourceRef =
  | { readonly kind: 'table'; readonly id: string }
  | { readonly kind: 'question'; readonly id: string }

/** A column computed per row with a Trino SQL expression (needs the SQL query level). */
export interface CustomColumn {
  readonly name: string
  readonly expression: string
}

export const JOIN_KINDS = ['left', 'inner', 'right', 'full'] as const
export type JoinKind = (typeof JOIN_KINDS)[number]

/**
 * Another table of the base, joined to the rows: `left` is a column of the source or of
 * an earlier join, `right` a field of the joined table — `_id` when `left` is a link.
 */
export interface Join {
  readonly alias: string
  /** The joined table, or a saved question / model. */
  readonly source: SourceRef
  readonly kind: JoinKind
  readonly left: ColumnRef
  readonly right: string
  /**
   * Added by the person, not through a key for a column they picked: it stays when no step
   * cites it, and its columns are shown with the source's.
   */
  readonly explicit?: boolean
}

/**
 * What the builder offers to filter by, per kind of column. Each is translated by the
 * kernel into the filter grammar of chapter 08 §4, whose rules — bound values, the
 * reader's mask — therefore apply unchanged.
 */
export const FILTER_OPS = [
  'is',
  'is_not',
  'contains',
  'not_contains',
  'starts_with',
  'ends_with',
  'eq',
  'ne',
  'gt',
  'gte',
  'lt',
  'lte',
  'between',
  'date',
  'before',
  'after',
  'true',
  'false',
  'has_any',
  'has_all',
  'has_none',
  'empty',
  'not_empty',
] as const
export type FilterOp = (typeof FILTER_OPS)[number]

export type FilterValue = string | number | boolean

export type Filter =
  | {
      readonly column: ColumnRef
      readonly op: FilterOp
      /**
       * `date` takes one date expression (`thismonth`, `past30days`, `2026-01-01~2026-03-31`,
       * see `resolveDateExpression`); `before` and `after` a day; `between` two bounds.
       */
      readonly values: readonly FilterValue[]
    }
  | {
      /** A Trino SQL condition written by hand (needs the SQL query level). */
      readonly sql: string
    }

export type SortTarget =
  | { readonly kind: 'aggregation'; readonly index: number }
  | { readonly kind: 'breakout'; readonly index: number }
  | { readonly kind: 'column'; readonly column: ColumnRef }

export interface OrderBy {
  readonly target: SortTarget
  readonly desc?: boolean
}

export interface BuilderQuery {
  readonly kind: 'builder'
  readonly source: SourceRef
  /** Columns computed per row, usable as any other column (`{ field: name }`). */
  readonly expressions?: readonly CustomColumn[]
  readonly joins?: readonly Join[]
  readonly filters?: readonly Filter[]
  readonly aggregations?: readonly Aggregation[]
  readonly breakouts?: readonly Breakout[]
  /** Without aggregation nor grouping: the columns shown. Absent: every one read. */
  readonly fields?: readonly ColumnRef[]
  readonly sort?: readonly OrderBy[]
  readonly limit?: number | null
}

// ── SQL questions ───────────────────────────────────────────────────────────

/**
 * `text`, `number`, `date`: `{{nom}}` becomes a literal. `filter`: `{{nom}}` becomes a whole
 * condition on the expression `column` — `TRUE` when no value is given —, so that a filter of
 * a dashboard can narrow the rows of a SQL question as it narrows the others.
 */
export const SQL_VARIABLE_TYPES = ['text', 'number', 'date', 'filter'] as const
export type SqlVariableType = (typeof SQL_VARIABLE_TYPES)[number]

/** What the column of a `filter` variable holds. */
export const SQL_FILTER_KINDS = ['date', 'datetime', 'number', 'text'] as const
export type SqlFilterKind = (typeof SQL_FILTER_KINDS)[number]

export interface SqlVariable {
  readonly name: string
  readonly label: string
  readonly type: SqlVariableType
  readonly required?: boolean
  readonly default?: ParameterValue | null
  /** For `filter`: the SQL expression the condition bears on, `c.date_commande`. */
  readonly column?: string
  /** For `filter`: what that expression holds. */
  readonly column_kind?: SqlFilterKind
}

export interface SqlQuery {
  readonly kind: 'sql'
  readonly sql: string
  readonly variables?: readonly SqlVariable[]
}

/**
 * Native SQL, in the source's own dialect, sent through `system.query`: only for people
 * without any row or column restriction on that source.
 */
export interface NativeQuery {
  readonly kind: 'native'
  readonly datasource: string
  readonly sql: string
  readonly variables?: readonly SqlVariable[]
}

export type QuestionQuery = BuilderQuery | SqlQuery | NativeQuery

const VARIABLE = /\{\{\s*([A-Za-z_][A-Za-z0-9_]*)\s*\}\}/g

/** The variables a SQL text cites, in the order of their first appearance. */
export function sqlVariableNames(sql: string): string[] {
  const names: string[] = []
  for (const match of sql.matchAll(VARIABLE)) {
    const name = match[1] as string
    if (!names.includes(name)) names.push(name)
  }
  return names
}

// ── Visualizations ──────────────────────────────────────────────────────────

export const VISUALIZATIONS = [
  'table',
  'scalar',
  'trend',
  'progress',
  'gauge',
  'bar',
  'row',
  'line',
  'area',
  'combo',
  'pie',
  'scatter',
  'bubble',
  'funnel',
  'radar',
  'polar',
  'bar_race',
  'line_race',
  'treemap',
  'sankey',
  'candlestick',
  'calendar',
  'pivot',
  'map',
] as const
export type VisualizationType = (typeof VISUALIZATIONS)[number]

export const BAR_FILLS = ['solid', 'hatched', 'gradient'] as const
export type BarFill = (typeof BAR_FILLS)[number]

/** A period of a line or an area set apart: from one value of the axis to another (keys of the result). */
export interface AreaPiece {
  readonly from: string
  readonly to: string
  readonly color?: string
  readonly label?: string
}

/**
 * How a series of a line, bar or combo chart is drawn (`display`, on a combo chart only), and the
 * vertical axis it is read on — unsaid, a combo's line far smaller or larger than its bars gets
 * the right one.
 */
export interface SeriesSettings {
  readonly display?: 'bar' | 'line' | 'area'
  readonly axis?: 'left' | 'right'
  readonly color?: string
  readonly label?: string
}

export const MAP_REGIONS = ['fr-regions', 'fr-departements', 'world'] as const
export type MapRegion = (typeof MAP_REGIONS)[number]
export const MAP_MODES = ['areas', 'points'] as const
export type MapMode = (typeof MAP_MODES)[number]
export const BASEMAPS = ['plain', 'tinted', 'osm', 'soft', 'topo', 'none'] as const
export type Basemap = (typeof BASEMAPS)[number]

/** A zone of a space's map division: a regional bank, a sector, an agency. */
export interface MapZone {
  readonly id: string
  readonly name: string
  readonly code?: string
  /** Other names the data may give it. */
  readonly aliases?: readonly string[]
  /** The départements it gathers (codes): data by département, commune or postcode rolls up. */
  readonly departements?: readonly string[]
}

/** A space's own division of the map: départements gathered, or contours imported. */
export interface MapLayer {
  readonly id: string
  readonly name: string
  readonly source: 'departements' | 'geojson'
  readonly zones: readonly MapZone[]
  readonly updated_at: string
}

/**
 * The settings of a visualization. Columns are cited by the names of the result
 * (`resultName`): a setting survives a change of period or of filter.
 */
/** The named palettes of the charts (`apps/web/src/lib/palettes.ts`), or one's own. */
export const COLOR_SCHEMES = [
  'eodia',
  'vif',
  'ocean',
  'terre',
  'doux',
  'degrade',
  'custom',
] as const
export type ColorScheme = (typeof COLOR_SCHEMES)[number]

/** How a pivot orders its rows or columns: as the query returns them, by label, or by total. */
export const PIVOT_SORTS = ['result', 'asc', 'desc', 'total_desc', 'total_asc'] as const
export type PivotSort = (typeof PIVOT_SORTS)[number]

/** One dimension of a pivot: its order (`result` when absent), the values kept (all when absent). */
export interface PivotAxisSettings {
  readonly sort?: PivotSort
  readonly values?: readonly string[]
}

export const TEXT_SIZES = ['sm', 'md', 'lg', 'xl'] as const
export type TextSize = (typeof TEXT_SIZES)[number]

/** How much bigger than usual each size draws a chart's texts. */
export const TEXT_SCALE: Readonly<Record<TextSize, number>> = { sm: 0.85, md: 1, lg: 1.2, xl: 1.45 }

export interface VisualizationSettings {
  /** Dimensions: the first on the axis, the second splitting it into series. */
  readonly dimensions?: readonly string[]
  /** Measures drawn. */
  readonly metrics?: readonly string[]
  readonly stack?: 'none' | 'stacked' | 'percent'
  readonly values?: boolean
  /** …every one of them, rather than only the extremes and the last beyond 16 points. */
  readonly values_all?: boolean
  readonly legend?: boolean
  /** Where the legend stands — the chart's own place when unset (or uto): above most, beside a pie. */
  readonly legend_position?: 'auto' | 'top' | 'bottom' | 'left' | 'right'
  /** …along that side: at its start, in its middle, at its end. */
  readonly legend_align?: 'start' | 'center' | 'end'
  /** …the mark before each name, the chart's when unset. */
  readonly legend_icon?: 'circle' | 'roundRect' | 'line' | 'diamond'
  /** …whether a click on a name hides its series (yes by default). */
  readonly legend_toggle?: boolean
  readonly series?: Readonly<Record<string, SeriesSettings>>
  readonly goal?: number | null
  readonly goal_label?: string
  readonly x_label?: string
  readonly y_label?: string
  /** Numbers: 1,2 k rather than 1 234. */
  readonly compact?: boolean
  /** A chart over time compared to another period: the same a year before, or the one before. */
  readonly compare?: CompareMode
  /** A chart's texts: their font — one of a theme's —, rather than the theme's or the page's. */
  readonly text_font?: string
  /** …their size, every text in proportion. */
  readonly text_size?: TextSize
  /** …their colour, `#rrggbb`, rather than the greys of the light or dark mode. */
  readonly text_color?: string
  readonly decimals?: number | null
  readonly prefix?: string
  readonly suffix?: string
  /** A figure's style (a number, a progress bar, a gauge), rather than its column's: in percent. */
  readonly number_style?: NumberStyle
  /** …a percentage held as 0.42 (true, by default) or as 42 (false). */
  readonly percent_ratio?: boolean
  /** Formats chosen here for result columns, by name, over their own. */
  readonly column_formats?: Readonly<Record<string, ColumnFormat>>
  /** A pie: a ring, and the total in its middle. */
  readonly donut?: boolean
  /** The trend: which earlier value the last one is compared with. */
  readonly comparison?: 'previous' | 'year' | 'both'
  readonly min?: number | null
  readonly max?: number | null
  /** A pivot table: its rows, its columns, its cells. */
  readonly pivot_rows?: readonly string[]
  readonly pivot_columns?: readonly string[]
  readonly pivot_values?: readonly string[]
  /** The order of a pivot's rows and columns (`result` when absent: as the query returns them). */
  readonly pivot_row_sort?: PivotSort
  readonly pivot_column_sort?: PivotSort
  /** The values a pivot keeps on its rows and columns, as text; all when absent. */
  readonly pivot_row_values?: readonly string[]
  readonly pivot_column_values?: readonly string[]
  /** The order and the values of each dimension of a pivot, by name — over the two above. */
  readonly pivot_axes?: Readonly<Record<string, PivotAxisSettings>>
  /** A pivot: the subtotal of each group of its outer levels (yes by default). */
  readonly pivot_subtotals?: boolean
  readonly totals?: boolean
  /** A map: which regions, the column naming them, or the two holding coordinates. */
  readonly region?: MapRegion
  /** …or the space's own division (`MapLayer`), by its id — over `region`. */
  readonly map_layer?: string
  readonly latitude?: string
  readonly longitude?: string
  /** …areas coloured by a measure, or points placed by their coordinates or their name. */
  readonly map_mode?: MapMode
  /** …the column naming the places: a country, a région, a département, a city, a postcode. */
  readonly map_place?: string
  /**
   * …what lies beneath: plain (light or dark with the page), tinted with the theme's accent,
   * OpenStreetMap in colour or softened, a relief map, or nothing. None: the theme's, else plain.
   */
  readonly basemap?: Basemap
  /** …the names of the places over a plain one, with CARTO's tiles (yes by default). */
  readonly basemap_labels?: boolean
  /** A table: the columns shown, in their order. */
  readonly columns?: readonly string[]

  // ── Pies and rings ──
  /** What each slice says on itself. */
  readonly slice_labels?: 'none' | 'percent' | 'value' | 'name' | 'name_percent' | 'name_value'
  /** The labels beside the ring, a line to their slice, rather than on it. */
  readonly labels_outside?: boolean
  /** How many slices before the rest is « Autres » (2 to 12, 8 by default). */
  readonly slices_max?: number
  /** A ring's thickness, in percent of its radius (10 to 70). */
  readonly ring_width?: number
  /** Half a ring, flat side down. */
  readonly half?: boolean
  /** Slices as long as their value, not as wide. */
  readonly rose?: boolean
  /** The total in the middle of a ring — shown by default. */
  readonly total?: boolean
  /** The largest slice first — by default; otherwise in the result's order. */
  readonly sort_slices?: boolean
  /** Each entry of the legend with its share — by default. */
  readonly legend_values?: boolean

  // ── Axes ──
  /** The labels of the horizontal and the vertical axis. */
  readonly x_axis?: boolean
  readonly y_axis?: boolean
  readonly grid_lines?: boolean
  readonly y_min?: number | null
  readonly y_max?: number | null
  /** The bounds of the right axis, which the series set on it (`series[…].axis`) are read on. */
  readonly y2_min?: number | null
  readonly y2_max?: number | null
  readonly y_scale?: 'linear' | 'log'
  /** Degrees the labels of the horizontal axis turn by. */
  readonly x_rotate?: number
  readonly line_style?: 'straight' | 'smooth' | 'step'
  readonly markers?: 'auto' | 'always' | 'never'
  readonly bar_width?: 'thin' | 'normal' | 'wide'
  /** The total above each stack. */
  readonly stack_totals?: boolean
  /** The categories by their value, or by their name (numbers in order), rather than in the result's order. */
  readonly sort_values?: 'none' | 'asc' | 'desc' | 'label'
  /** The series — values of the second dimension, or measures — by their total or their name. */
  readonly series_sort?: 'none' | 'asc' | 'desc' | 'label'
  /** …or in this order, by key, as dragged; those not named follow in the result's order. */
  readonly series_order?: readonly string[]
  /** Periods without a row drawn at zero — by default. */
  readonly fill_periods?: boolean

  // ── Colours ──
  /** The palette the series take, in its order; `custom` reads `colors`. */
  readonly scheme?: ColorScheme
  /** A palette of one's own: up to eight colours, in order. */
  readonly colors?: readonly string[]
  /** One colour: a number's, a progress bar's, a gauge's, a single series'. */
  readonly color?: string

  // ── Reading aids ──
  /** One mark stands out, the others recede: the highest, the lowest, the last. */
  readonly highlight?: 'none' | 'max' | 'min' | 'last'
  /** Lines across the chart at the series' average or median. */
  readonly ref_lines?: readonly ('average' | 'median')[]
  /** Only the largest categories, the rest summed into « Autres ». */
  readonly top_n?: number | null
  /** An area fades towards its base — by default. */
  readonly gradient?: boolean
  /** Lines named at their end rather than only in the legend — by default for 2 to 4 lines. */
  readonly end_labels?: boolean

  // ── Forecast ──
  /** Periods drawn beyond the last one, extrapolated from the series (0 or absent: none). */
  readonly forecast?: number | null
  /** How: a straight line, a smoothed trend, a trend with its season — or chosen from the data. */
  readonly forecast_method?: 'auto' | 'linear' | 'smooth' | 'seasonal'
  /** The 80 % interval around a single forecast line — shown by default. */
  readonly forecast_band?: boolean

  // ── Time ──
  /** Lines and areas on a continuous time axis: dates spaced by their real interval. */
  readonly x_time?: boolean
  /** Periods of a line or an area drawn in a colour of their own, with a band and a name. */
  readonly pieces?: readonly AreaPiece[]
  /** A calendar: a dot sized by the value, or each day's square coloured by it. */
  readonly calendar_style?: 'scatter' | 'heatmap'

  // ── Bars ──
  /** How bars are filled: plain, hatched, or fading towards their base. A theme sets it for all. */
  readonly bar_fill?: BarFill
  /** A funnel drawn as columns joined by bands (each band says the step's conversion), or as a funnel. */
  readonly funnel_style?: 'funnel' | 'bars'

  // ── Bubbles ──
  /** On two axes (x, y, size), or packed together without axes (one bubble per category). */
  readonly bubble_style?: 'auto' | 'axes' | 'packed'
  /** What a packed bubble says: its share, its value, its name. */
  readonly bubble_labels?: 'percent' | 'value' | 'name'

  // ── Trend ──
  /** The small curve beside the number: a line, an area, bars, or none. */
  readonly spark?: 'area' | 'line' | 'bars' | 'none'

  // ── Gauge ──
  /** Its shape: an open arc (by default), a dial with a needle, half a circle, a whole ring. */
  readonly gauge_style?: 'arc' | 'needle' | 'half' | 'ring'
  /** The thickness of its band. */
  readonly gauge_width?: 'thin' | 'normal' | 'thick'
  /**
   * Coloured zones, from the minimum up: each up to `to`, the last (`to` null) up to the maximum.
   * The value takes its zone's colour — on a gauge as on a number; a dial draws them along its band.
   */
  readonly gauge_zones?: readonly GaugeZone[]
  /** On a dashboard, the card's background tinted with the value's colour (its rule or its zone). */
  readonly card_tint?: boolean
  /** Ticks and figures along the band — on a dial by default. */
  readonly gauge_scale?: boolean
  /** The measure's name under the value. */
  readonly gauge_label?: boolean

  // ── Polar bars ──
  /** Bars that wind around the centre (radial), or that rise from it like petals (column). */
  readonly polar_style?: 'radial' | 'column'

  // ── Races ──
  /** How long each period stays on screen, in milliseconds (300 to 5 000; 1 000 by default). */
  readonly race_speed?: number
  /** Each period adds to the ones before: a running total rather than the period's value. */
  readonly race_cumulative?: boolean
  /** The race starts by itself — by default; otherwise on the play button. */
  readonly race_autoplay?: boolean
  /** Colours by value: a number, the cells of a table or a pivot. */
  readonly rules?: readonly ColorRule[]
  /** The trend: a fall is good news — a cost, a delay. */
  readonly invert?: boolean
  /** A line under a number. */
  readonly caption?: string
  /** A large pictogram beside a number: a lucide name, `emoji:…` or `img:…`. */
  readonly icon?: string
  /** Its colour — the number's by default. */
  readonly icon_color?: LookColor
  /** On a soft tile of its colour (by default), in a circle, or bare. */
  readonly icon_style?: 'tile' | 'circle' | 'plain'
  /** Left of the number (by default) or right of it. */
  readonly icon_side?: 'left' | 'right'

  // ── Tables ──
  /** The columns renamed, by result name. */
  readonly column_labels?: Readonly<Record<string, string>>
  /** The columns aligned otherwise than by default (numbers right, the rest left), by result name. */
  readonly column_align?: Readonly<Record<string, 'left' | 'center' | 'right'>>
  /** Numbers drawn with a bar in their cell. */
  readonly cell_bars?: readonly string[]
  /** Columns whose cells are coloured from their smallest value to their largest. */
  readonly cell_scales?: readonly CellScale[]
  readonly density?: 'compact' | 'normal' | 'comfortable'
  /** A table: by pages (`page_size` rows each, 100 by default), or all of it scrolled. */
  readonly pagination?: 'pages' | 'scroll'
  readonly page_size?: number
  /** The rows the question reads — 2 000 by default, 100 000 at most. */
  readonly max_rows?: number
  readonly row_numbers?: boolean
  /** A table's bar above it: search, filters by column, export. On by default. */
  readonly table_toolbar?: boolean
  readonly zebra?: boolean
  /** Long texts on several lines rather than cut. */
  readonly wrap_text?: boolean
  /** The first column stays in sight when scrolling sideways. */
  readonly freeze_first?: boolean
  /** A last row with the sum of each number column. */
  readonly totals_row?: boolean
  /** A pivot: each cell tinted by its value. */
  readonly heatmap?: boolean

  // ── Maps ──
  readonly palette?: 'blue' | 'green' | 'orange' | 'violet' | 'red'
  readonly region_labels?: boolean
}

/** A gauge's zone: up to `to` (up to the maximum when null), in its colour. */
export interface GaugeZone {
  readonly to: number | null
  readonly color: string
}

/**
 * A colour given by a value: `montant gt 1000` in green. Without a column, it reads the
 * number shown; `row` colours the whole line of a table.
 */
export interface ColorRule {
  readonly column?: string
  readonly op: 'gt' | 'gte' | 'lt' | 'lte' | 'eq' | 'ne' | 'between' | 'contains'
  /** A number, or a text — equal, different, contained. */
  readonly value: number | string
  readonly value2?: number
  /**
   * Compared to another column of the same row, or to a variable of the question (the filter
   * tied to it on a dashboard), rather than to `value`.
   */
  readonly against?: RuleOperandRef
  readonly color: string
  readonly row?: boolean
  /** In a table: the text coloured (`text`, by default) or the cell filled (`fill`). */
  readonly style?: 'text' | 'fill'
  /** In a table: a pictogram before the value — a lucide name, `emoji:…` or `img:…`. */
  readonly icon?: string
}

/** The pictograms of the first rules, by their old short names: what each now draws. */
export const RULE_ICON_NAMES: Readonly<Record<string, string>> = {
  up: 'arrow-up',
  down: 'arrow-down',
  dot: 'circle',
  warn: 'triangle-alert',
  check: 'check',
  flag: 'flag',
}

/** A table column's cells coloured from its smallest value to its largest. */
export interface CellScale {
  readonly column: string
  readonly palette: ScalePalette
}

export const SCALE_PALETTES = {
  green_red: ['#16a34a', '#facc15', '#dc2626'],
  red_green: ['#dc2626', '#facc15', '#16a34a'],
  blue: ['#eff6ff', '#60a5fa', '#1d4ed8'],
} as const
export type ScalePalette = keyof typeof SCALE_PALETTES

/** The colour a share `t` (0 to 1) of the way through a palette takes. */
export function scaleColor(palette: ScalePalette, t: number): string {
  const stops = SCALE_PALETTES[palette] ?? SCALE_PALETTES.green_red
  const x = Math.min(1, Math.max(0, Number.isFinite(t) ? t : 0)) * (stops.length - 1)
  const i = Math.min(stops.length - 2, Math.floor(x))
  const f = x - i
  const hex = (c: string) => [1, 3, 5].map((k) => Number.parseInt(c.slice(k, k + 2), 16))
  const a = hex(stops[i] as string)
  const b = hex(stops[i + 1] as string)
  return `#${a
    .map((v, k) =>
      Math.round(v + ((b[k] as number) - v) * f)
        .toString(16)
        .padStart(2, '0'),
    )
    .join('')}`
}

export type RuleOperandRef = { readonly column: string } | { readonly variable: string }
/** What a rule's other column or variable holds, where it is drawn: the row's cell, the filter's value. */
export type RuleOperand = (ref: RuleOperandRef) => unknown

/** The first rule of a column a value meets. */
export function ruleFor(
  rules: readonly ColorRule[] | undefined,
  column: string,
  value: unknown,
  operand?: RuleOperand,
): ColorRule | null {
  for (const rule of rules ?? []) {
    if (rule.row || (rule.column !== undefined && rule.column !== column)) continue
    if (ruleHolds(rule, value, operand)) return rule
  }
  return null
}

const blank = (v: unknown) =>
  v === null || v === undefined || (typeof v === 'string' && v.trim() === '')

/**
 * Whether a value meets a rule: compared as numbers when both are, as texts otherwise (equal,
 * different, contained — whatever the case). A column or a variable without a value meets none.
 */
export function ruleHolds(rule: ColorRule, value: unknown, operand?: RuleOperand): boolean {
  const given = rule.against ? operand?.(rule.against) : rule.value
  // A filter of several values: its first.
  const target = Array.isArray(given) ? given[0] : given
  if (blank(value) || blank(target)) return false
  if (rule.op === 'contains')
    return String(value).toLocaleLowerCase().includes(String(target).toLocaleLowerCase())
  const n = typeof value === 'number' ? value : Number(value)
  const t = typeof target === 'number' ? target : Number(target)
  if (!Number.isFinite(n) || !Number.isFinite(t) || typeof value === 'boolean') {
    const same = String(value).toLocaleLowerCase() === String(target).toLocaleLowerCase()
    return rule.op === 'eq' ? same : rule.op === 'ne' ? !same : false
  }
  switch (rule.op) {
    case 'gt':
      return n > t
    case 'gte':
      return n >= t
    case 'lt':
      return n < t
    case 'lte':
      return n <= t
    case 'eq':
      return n === t
    case 'ne':
      return n !== t
    case 'between': {
      const u = rule.value2 ?? t
      return n >= Math.min(t, u) && n <= Math.max(t, u)
    }
  }
}

/** The colour the first rule that holds gives a value, for a column or for the number. */
export function ruleColor(
  rules: readonly ColorRule[] | undefined,
  column: string | undefined,
  value: unknown,
  operand?: RuleOperand,
): string | null {
  for (const rule of rules ?? []) {
    if ((rule.column ?? null) !== (column ?? null) && rule.column !== undefined) continue
    if (ruleHolds(rule, value, operand)) return rule.color
  }
  return null
}

export interface Visualization {
  readonly type: VisualizationType
  readonly settings?: VisualizationSettings
}

// ── Results ─────────────────────────────────────────────────────────────────

export interface ResultColumn {
  /** Stable name — what the settings cite. */
  readonly name: string
  /** A measure of the period compared to (`compare`): drawn fainter, beside its own. */
  readonly compared?: { readonly of: string }
  readonly label: string
  /** `dimension`: a grouping; `metric`: an aggregate; `field`: a column read as it is. */
  readonly role: 'dimension' | 'metric' | 'field'
  /**
   * The kind of its values: a field's kind (`select`, `date`, `user`…) for a grouping or a
   * column read, `number` for an aggregate; for SQL, `number`, `text`, `date`, `datetime`,
   * `boolean` or `json`.
   */
  readonly type: string
  readonly unit?: TemporalUnit
  readonly bin?: number
  /** Where the column comes from, to format it and to drill into it. */
  readonly source?: {
    /** db_table identifier — absent for a column read off a model: `field` is then the model's. */
    readonly table?: string
    /** db_column identifier, when known. */
    readonly column?: string
    readonly field: string
    readonly join?: string
  }
  /** Semantic type and display format, from the Structure screen. */
  readonly semantic?: string
  readonly format?: ColumnFormat
  /** What a link's identifiers read as, when its table and its display column are read. */
  readonly labels?: Readonly<Record<string, string>>
  /** Read for the screen's own use — the identifier of each row —, not shown. */
  readonly hidden?: boolean
}

export interface QueryResult {
  readonly columns: readonly ResultColumn[]
  readonly rows: ReadonlyArray<readonly unknown[]>
  /** More rows exist than are returned. */
  readonly truncated: boolean
  readonly duration_ms: number
  /** Rows read as they are, of one table: the column holding each row's identifier. */
  readonly record?: { readonly table: string; readonly column: number }
  /** The Trino SQL actually sent. */
  readonly sql?: string
  /** When the result comes from the cache: when it was computed. */
  readonly cached_at?: string
  /**
   * Older than its cache keeps it fresh, served only because the caller accepted it: shown at
   * once while the query runs anew.
   */
  readonly stale?: boolean
}

/** The name of a column of the query in its result: `champ`, or `jointure.champ`. */
export const columnName = (ref: ColumnRef): string =>
  ref.join === undefined || ref.join === '' ? ref.field : `${ref.join}.${ref.field}`

const sameColumn = (a: ColumnRef, b: ColumnRef) =>
  a.field === b.field && (a.join ?? '') === (b.join ?? '')

export { sameColumn as sameColumnRef }

/**
 * The names of a grouped result, in order: its groupings then its aggregates. A second use
 * of one name is suffixed `#2`: a date grouped by year and by month is two columns.
 */
/** The columns with labels told apart: a repeated one gets its rank, `Name (2)`. */
export function distinctLabels<T extends { readonly label: string }>(columns: readonly T[]): T[] {
  const seen = new Map<string, number>()
  return columns.map((c) => {
    const n = (seen.get(c.label) ?? 0) + 1
    seen.set(c.label, n)
    return n === 1 ? c : { ...c, label: `${c.label} (${n})` }
  })
}

export function resultNames(query: Pick<BuilderQuery, 'aggregations' | 'breakouts'>): {
  readonly breakouts: string[]
  readonly aggregations: string[]
} {
  const taken = new Map<string, number>()
  const unique = (name: string) => {
    const n = (taken.get(name) ?? 0) + 1
    taken.set(name, n)
    return n === 1 ? name : `${name}#${n}`
  }
  const breakouts = (query.breakouts ?? []).map((b) => unique(columnName(b)))
  const aggregations = (query.aggregations ?? []).map((a) =>
    unique(
      a.column === undefined || COLUMNLESS_FNS.has(a.fn) ? a.fn : `${a.fn}:${columnName(a.column)}`,
    ),
  )
  return { breakouts, aggregations }
}

// ── Dashboard filters ───────────────────────────────────────────────────────

export const PARAMETER_TYPES = ['date', 'category', 'text', 'number', 'temporal_unit'] as const
export type ParameterType = (typeof PARAMETER_TYPES)[number]

export const NUMBER_OPERATORS = ['eq', 'between', 'gte', 'lte'] as const
export type NumberOperator = (typeof NUMBER_OPERATORS)[number]

/**
 * A filter's value: a date expression, a period (`month`), a text; the values of a
 * category; the bounds of a number, `null` for an open one.
 */
export type ParameterValue = string | readonly string[] | readonly (number | null)[]

export interface DashboardParameter {
  readonly id: string
  readonly label: string
  readonly type: ParameterType
  readonly default?: ParameterValue | null
  /** A category: several values at once. */
  readonly multiple?: boolean
  readonly operator?: NumberOperator
  /** A period: those offered. */
  readonly units?: readonly TemporalTruncation[]
  /**
   * A category or a text: the catalog column whose values the list offers. Without it, the
   * column a card ties the filter to — which a SQL card's variable does not give.
   */
  readonly values_column?: string
}

/** What a filter is tied to on a card: a column of its question, or a SQL variable. */
export type ParameterTarget = { readonly column: ColumnRef } | { readonly variable: string }

export interface CardMapping {
  readonly parameter: string
  readonly target: ParameterTarget
}

/**
 * A table's search, run by the server over every row rather than over those loaded: the rows
 * where one of `columns` (result columns, by name) holds `text`, whatever the case.
 */
export interface TableSearch {
  readonly text: string
  readonly columns: readonly string[]
}

/** A filter with its value, as a card asks the kernel to apply it. */
export interface Constraint {
  readonly target: ParameterTarget
  readonly type: ParameterType
  readonly operator?: NumberOperator
  readonly value: ParameterValue
}

/** Whether a filter's value says anything: an empty text or list filters nothing. */
export function parameterHasValue(
  value: ParameterValue | null | undefined,
): value is ParameterValue {
  if (value === null || value === undefined) return false
  if (typeof value === 'string') return value.trim() !== ''
  return value.some((v) => v !== null && v !== '')
}

/**
 * The filters a card applies: each filter tied to it that has a value. The application
 * sends them with the card; a shared dashboard's page sends only the values, and the
 * kernel ties them itself — a visitor never chooses what a card filters.
 */
export function cardConstraints(
  mappings: readonly CardMapping[] | undefined,
  parameters: readonly DashboardParameter[],
  values: Readonly<Record<string, ParameterValue | null | undefined>>,
): Constraint[] {
  const out: Constraint[] = []
  for (const mapping of mappings ?? []) {
    const parameter = parameters.find((p) => p.id === mapping.parameter)
    if (parameter === undefined) continue
    const value = values[parameter.id]
    if (!parameterHasValue(value)) continue
    out.push({
      target: mapping.target,
      type: parameter.type,
      value,
      ...(parameter.operator === undefined ? {} : { operator: parameter.operator }),
    })
  }
  return out
}

/**
 * The dashboard filters of a card, as filters of its builder query — and, for a period filter,
 * as the unit of its grouping.
 */
export function applyConstraints(
  query: BuilderQuery,
  constraints: readonly Constraint[],
): BuilderQuery {
  let filters = [...(query.filters ?? [])]
  let breakouts = [...(query.breakouts ?? [])]
  for (const c of constraints) {
    if (!('column' in c.target)) continue
    const column = c.target.column
    const v = c.value
    switch (c.type) {
      case 'date':
        filters.push({ column, op: 'date', values: [String(v)] })
        break
      case 'category':
        filters.push({ column, op: 'is', values: (Array.isArray(v) ? v : [v]).map(String) })
        break
      case 'text':
        filters.push({ column, op: 'contains', values: [String(Array.isArray(v) ? v[0] : v)] })
        break
      case 'number': {
        const [lo, hi] = (Array.isArray(v) ? v : [v]) as (number | null)[]
        if (c.operator === 'between')
          filters.push({ column, op: 'between', values: [lo ?? '', hi ?? ''] })
        else if (c.operator === 'gte' && lo !== null && lo !== undefined)
          filters.push({ column, op: 'gte', values: [lo] })
        else if (c.operator === 'lte' && lo !== null && lo !== undefined)
          filters.push({ column, op: 'lte', values: [lo] })
        else if (lo !== null && lo !== undefined) filters.push({ column, op: 'eq', values: [lo] })
        break
      }
      case 'temporal_unit': {
        const unit = String(Array.isArray(v) ? v[0] : v) as TemporalUnit
        breakouts = breakouts.map((b) =>
          b.field === column.field && (b.join ?? '') === (column.join ?? '') && b.unit !== undefined
            ? { ...b, unit }
            : b,
        )
        break
      }
    }
  }
  filters = filters.filter(
    (f) =>
      !('values' in f) ||
      f.values.length > 0 ||
      ['empty', 'not_empty', 'true', 'false'].includes(f.op),
  )
  return { ...query, filters, breakouts }
}

/** Kinds of field a filter of each type may be tied to. */
const PARAMETER_KINDS: Readonly<Record<ParameterType, ReadonlySet<ColumnKind>>> = {
  date: new Set(['date', 'datetime']),
  category: new Set(['text', 'boolean', 'number']),
  text: new Set(['text']),
  number: new Set(['number']),
  temporal_unit: new Set(['date', 'datetime']),
}

/** What a column holds, read off its Trino type. */
export type ColumnKind =
  | 'number'
  | 'text'
  | 'date'
  | 'datetime'
  | 'time'
  | 'boolean'
  | 'json'
  | 'other'

/** The kind of a Trino type: `decimal(10,2)` → number, `timestamp(3) with time zone` → datetime. */
export function kindOfTrinoType(type: string): ColumnKind {
  const t = type.toLowerCase()
  if (/^(tinyint|smallint|integer|int|bigint|real|double|decimal)/.test(t)) return 'number'
  if (/^(varchar|char|uuid|ipaddress|varbinary)/.test(t)) return 'text'
  if (t === 'date') return 'date'
  if (t.startsWith('timestamp')) return 'datetime'
  if (t.startsWith('time')) return 'time'
  if (t === 'boolean') return 'boolean'
  if (t === 'json' || t.startsWith('row') || t.startsWith('array') || t.startsWith('map'))
    return 'json'
  return 'other'
}

/** Whether a filter of this type can bear on a column of this kind. */
export const parameterFits = (type: ParameterType, kind: ColumnKind): boolean =>
  PARAMETER_KINDS[type].has(kind)

/** Whether a filter of this type can feed a SQL variable of this type. */
export function parameterFitsVariable(type: ParameterType, variable: SqlVariableType): boolean {
  if (variable === 'filter') return type !== 'temporal_unit'
  if (variable === 'date') return type === 'date'
  if (variable === 'number') return type === 'number'
  return type === 'text' || type === 'category' || type === 'temporal_unit'
}

// ── Dashboards ──────────────────────────────────────────────────────────────

/** Columns of a dashboard's grid. */
export const DASHBOARD_COLUMNS = 24

export const DASHBOARD_LIMITS = {
  cards: 60,
  tabs: 12,
  parameters: 16,
  label: 120,
  text: 5000,
  /** A rich text's HTML, its tags counted. */
  html: 20_000,
  /** The values one text cites. */
  variables: 20,
  height: 60,
} as const

export interface DashboardTab {
  readonly id: string
  readonly label: string
  /** A pictogram before the name: a lucide name, `emoji:…` or `img:…`. */
  readonly icon?: string
  /** The pictogram's and the underline's colour. */
  readonly color?: LookColor
  /** Said when one hovers the tab, above the preview of its cards. */
  readonly description?: string
  /** Shown only when it holds — a tab hidden from the row, its cards with it. */
  readonly condition?: DisplayCondition
}

// ── Display conditions ──────────────────────────────────────────────────────

/** What a rule on a filter checks: Qlik's `GetSelectedCount(…) = 1`, and its kin. */
export const FILTER_TESTS = ['one', 'some', 'none', 'equals', 'not_equals'] as const
export type FilterTest = (typeof FILTER_TESTS)[number]

/** What a rule on the card's own result checks. */
export const ROWS_TESTS = ['some', 'none', 'at_least', 'at_most'] as const
export type RowsTest = (typeof ROWS_TESTS)[number]

/**
 * A rule a card or a tab is shown by: a dashboard filter's value — read in the browser, no query;
 * a SQL query whose first value says yes or no — run as a card of its own, under the reader's
 * rights, its `{{…}}` tied to the filters; the card's own result — how many rows it has.
 */
export type DisplayRule =
  | {
      readonly kind: 'filter'
      readonly parameter: string
      readonly test: FilterTest
      readonly value?: string
    }
  | {
      readonly kind: 'query'
      readonly sql: string
      readonly variables?: readonly SqlVariable[]
      readonly mappings?: readonly CardMapping[]
    }
  | { readonly kind: 'rows'; readonly test: RowsTest; readonly value?: number }

export interface DisplayCondition {
  /** All the rules, or at least one. */
  readonly match: 'all' | 'any'
  readonly rules: readonly DisplayRule[]
}

export const CONDITION_LIMITS = { rules: 8, sql: 20_000 } as const

/** The values a filter holds, as strings: none for an empty one. */
function chosenValues(value: ParameterValue | null | undefined): string[] {
  if (!parameterHasValue(value)) return []
  if (typeof value === 'string') return [value]
  return value.filter((v) => v !== null && v !== '').map(String)
}

/** A rule on a filter: does it hold for these values? */
export function filterRuleHolds(
  rule: Extract<DisplayRule, { kind: 'filter' }>,
  values: Readonly<Record<string, ParameterValue | null | undefined>>,
): boolean {
  const chosen = chosenValues(values[rule.parameter])
  switch (rule.test) {
    case 'one':
      return chosen.length === 1
    case 'some':
      return chosen.length > 0
    case 'none':
      return chosen.length === 0
    case 'equals':
      return chosen.length > 0 && chosen.every((v) => v === (rule.value ?? ''))
    case 'not_equals':
      return !chosen.includes(rule.value ?? '')
  }
}

/** A rule on the card's rows: does it hold for a result of `rows` rows? */
export function rowsRuleHolds(rule: Extract<DisplayRule, { kind: 'rows' }>, rows: number): boolean {
  const n = rule.value ?? 1
  switch (rule.test) {
    case 'some':
      return rows > 0
    case 'none':
      return rows === 0
    case 'at_least':
      return rows >= n
    case 'at_most':
      return rows <= n
  }
}

/** Whether a query's first value says yes: true, a number but zero, a text but empty, `false` or `0`. */
export function truthy(value: unknown): boolean {
  if (value === null || value === undefined) return false
  if (typeof value === 'boolean') return value
  if (typeof value === 'number') return value !== 0 && !Number.isNaN(value)
  const s = String(value).trim().toLowerCase()
  return s !== '' && s !== 'false' && s !== '0'
}

/** The id a query rule runs under, as a card of its own: `<card or tab>~if<rank>`. */
export const conditionCardId = (owner: string, index: number) => `${owner}~if${index}`

/** The card or tab a query rule's id belongs to, and the rule's rank. */
export function parseConditionCardId(id: string): { owner: string; index: number } | null {
  const m = /^(.+)~if(\d+)$/.exec(id)
  return m ? { owner: m[1] as string, index: Number(m[2]) } : null
}

/** A query rule as a card: what the kernel runs, its filters tied by the rule's own mappings. */
export function conditionCard(
  owner: string,
  index: number,
  rule: Extract<DisplayRule, { kind: 'query' }>,
): DashboardCard {
  return {
    id: conditionCardId(owner, index),
    tab: null,
    x: 0,
    y: 0,
    w: 1,
    h: 1,
    kind: 'question',
    query: { kind: 'sql', sql: rule.sql, variables: rule.variables ?? [] },
    visualization: { type: 'table' },
    ...(rule.mappings?.length ? { mappings: rule.mappings } : {}),
  }
}

/**
 * Whether a query rule's card is the one the saved dashboard holds: then the server runs it from
 * there; otherwise — being edited — it runs as a query of its own.
 */
export function savedConditionCard(
  dashboard: { readonly cards: readonly DashboardCard[]; readonly tabs: readonly DashboardTab[] },
  card: DashboardCard,
): boolean {
  const ref = parseConditionCardId(card.id)
  if (!ref) return false
  const condition =
    dashboard.cards.find((c) => c.id === ref.owner)?.condition ??
    dashboard.tabs.find((t) => t.id === ref.owner)?.condition ??
    paneOf(dashboard.cards, ref.owner)?.condition
  const rule = condition?.rules[ref.index]
  return (
    rule?.kind === 'query' &&
    JSON.stringify(conditionCard(ref.owner, ref.index, rule)) === JSON.stringify(card)
  )
}

/**
 * Whether a condition holds: `true`, `false`, or `undefined` while a query rule or the card's own
 * result is not known yet. No condition, or no rule: shown.
 */
export function conditionHolds(
  condition: DisplayCondition | undefined,
  ctx: {
    readonly values: Readonly<Record<string, ParameterValue | null | undefined>>
    /** The answer of the query rule of that rank, once it ran. */
    readonly query: (index: number) => boolean | undefined
    /** The card's rows, once it ran; a tab has none — its `rows` rules are left out. */
    readonly rows?: number | undefined
    readonly isTab?: boolean
  },
): boolean | undefined {
  const rules = (condition?.rules ?? [])
    .map((rule, index) => ({ rule, index }))
    .filter(({ rule }) => !(ctx.isTab && rule.kind === 'rows'))
  if (!rules.length) return true
  const answers = rules.map(({ rule, index }) =>
    rule.kind === 'filter'
      ? filterRuleHolds(rule, ctx.values)
      : rule.kind === 'query'
        ? ctx.query(index)
        : ctx.rows === undefined
          ? undefined
          : rowsRuleHolds(rule, ctx.rows),
  )
  if (condition?.match === 'any') {
    if (answers.some((a) => a === true)) return true
    return answers.some((a) => a === undefined) ? undefined : false
  }
  if (answers.some((a) => a === false)) return false
  return answers.some((a) => a === undefined) ? undefined : true
}

/**
 * Whether the card may run before its own result is known: a condition already false — on a
 * filter, or a query that answered — spares the query. Its `rows` rules wait for the result.
 */
export function conditionAllowsRun(
  condition: DisplayCondition | undefined,
  ctx: {
    readonly values: Readonly<Record<string, ParameterValue | null | undefined>>
    readonly query: (index: number) => boolean | undefined
  },
): boolean | undefined {
  if (!condition?.rules.length) return true
  const before = { ...condition, rules: condition.rules.map((r) => (r.kind === 'rows' ? null : r)) }
  const answers = before.rules.map((rule, index) =>
    rule === null
      ? condition.match === 'any'
        ? false
        : true
      : rule.kind === 'filter'
        ? filterRuleHolds(rule, ctx.values)
        : ctx.query(index),
  )
  // With « any », a `rows` rule could hold whatever the others say: the card runs to know.
  if (condition.match === 'any') {
    if (condition.rules.some((r) => r.kind === 'rows')) return true
    if (answers.some((a) => a === true)) return true
    return answers.some((a) => a === undefined) ? undefined : false
  }
  if (answers.some((a) => a === false)) return false
  return answers.some((a) => a === undefined) ? undefined : true
}

export const CARD_KINDS = [
  'question',
  'heading',
  'text',
  'embed',
  'filter',
  'buttons',
  'link',
  'variable',
  'image',
  'separator',
  'summary',
  'block',
  'group',
] as const

/** The home page's own blocks, laid among its cards: its lists, drawn by the page itself. */
export const HOME_BLOCKS = [
  'favorites',
  'alerts',
  'recent',
  'latest',
  'shortcuts',
  'tables',
  'sources',
] as const
export type HomeBlockKind = (typeof HOME_BLOCKS)[number]

/** A heading's look: everything a section title may want, the theme's when left out. */
export interface HeadingStyle {
  readonly size?: 'sm' | 'md' | 'lg' | 'xl' | '2xl'
  readonly weight?: 'medium' | 'semibold' | 'bold'
  readonly align?: 'left' | 'center' | 'right'
  /** `#rrggbb`; the theme's titles' colour when absent. */
  readonly color?: string
  /** One of a theme's fonts. */
  readonly font?: string
  readonly uppercase?: boolean
  /** Under the title, smaller and quieter. */
  readonly subtitle?: string
  /** What sets it apart: nothing, a line under it, a bar before it, a band of colour behind it. */
  readonly decoration?: 'none' | 'underline' | 'bar' | 'band'
  /** The colour of the line, the bar or the band; the brand's when absent. */
  readonly accent?: string
}

/** A link to another dashboard — Qlik's « Aller à la feuille » —, the filters chosen carried along. */
export interface CardLink {
  readonly dashboard: string
  /** An open tab there, by id. */
  readonly tab?: string | null
  /** Carries the filters' values to the filters of the same name there. */
  readonly carry?: boolean
  /** How it shows: a button, or a tile with the title and a line of description. */
  readonly style?: 'button' | 'tile'
  readonly description?: string
}

/** A number the reader sets — an objective, a rate — that queries cite as a filter's value. */
export interface CardVariable {
  readonly min?: number
  readonly max?: number
  readonly step?: number
  readonly control?: 'slider' | 'input'
  readonly prefix?: string
  readonly suffix?: string
}

export interface CardImage {
  /** `https://…`, or a `data:` image pasted in. */
  readonly url: string
  readonly fit?: 'contain' | 'cover'
  /** Opened on a click. */
  readonly href?: string
  readonly alt?: string
}

export interface CardSeparator {
  readonly style?: 'line' | 'dashed' | 'dotted' | 'space'
  readonly color?: string
  readonly thickness?: number
}

/** A text the assistant writes from the dashboard's cards — the filters applied —, as asked. */
export interface CardSummary {
  /** What to say, and how: « Résume les ventes en trois points, chiffres à l'appui. » */
  readonly prompt: string
  /** The cards it reads, by id: their results, a few rows each. */
  readonly cards: readonly string[]
}

/** How much of each card a summary reads: enough to say something, little enough to stay cheap. */
export const SUMMARY_LIMITS = { cards: 8, rows: 40, chars: 12_000, prompt: 2000 } as const
export type CardKind = (typeof CARD_KINDS)[number]

export interface DashboardCard {
  readonly id: string
  /** The tab it sits in; `null` when the dashboard has none. */
  readonly tab: string | null
  readonly x: number
  readonly y: number
  readonly w: number
  readonly h: number
  readonly kind: CardKind
  /** Shown above the card; for a question, its label when empty. */
  readonly title?: string
  /** A pictogram before the title: a lucide name, `emoji:…` or `img:https://…`. */
  readonly icon?: string
  /** How the card stands out: tinted with the brand's colour (`accent`), or dark (`dark`). */
  readonly look?: 'accent' | 'dark'
  /** A `block` card: which of the home page's lists it shows. */
  readonly block?: HomeBlockKind
  /** A colour of one's own for the card (`#rrggbb`), or `transparent`: it wins over `look`. */
  readonly background?: string
  /** A saved question, by identifier… */
  readonly question?: string
  /** …or a question kept in the card alone. */
  readonly query?: QuestionQuery
  /** How the card shows its question — the question's own way when absent. */
  readonly visualization?: Visualization
  readonly mappings?: readonly CardMapping[]
  /** A heading, or a text: in Markdown, or in HTML when `rich`. */
  readonly text?: string
  /** A text in HTML — the rich text of chapter 04 §2.2 —, as its editor writes it. */
  readonly rich?: boolean
  /** What a text cites, `{{nom}}`, by the name it cites it with. */
  readonly variables?: readonly TextVariable[]
  /** A page from elsewhere (chapter 18 §2). */
  readonly url?: string
  /** A filter pane: the dashboard filter it shows, its values listed in the grid as in Qlik. */
  readonly parameter?: string
  /** A heading's look. */
  readonly heading?: HeadingStyle
  /** A navigation card: where it leads. */
  readonly link?: CardLink
  /** A variable card: the bounds of its number. */
  readonly variable?: CardVariable
  readonly image?: CardImage
  readonly separator?: CardSeparator
  readonly summary?: CardSummary
  /**
   * What a click on a point of its chart does: filter this dashboard (by default), or open
   * another — Qlik's drill to a sheet —, filtered on the value clicked, the filters carried.
   */
  readonly click?: {
    readonly action: 'filter' | 'dashboard'
    readonly dashboard?: string
    readonly tab?: string | null
    readonly carry?: boolean
  }
  /** Selection buttons: how they look. */
  readonly buttons?: { readonly style?: 'pills' | 'segmented'; readonly all?: boolean }
  /** Shown only when it holds: hidden otherwise, its query not even run when a filter says no. */
  readonly condition?: DisplayCondition
  /** `false`: left out of the PDF and of the pictures sent — with what it holds, for a group. */
  readonly print?: boolean
  /** A `group` card: the cards laid inside it. */
  readonly group?: CardGroup
}

/**
 * Cards laid inside a card, anywhere on the page: tabs of their own — a group in a pane of
 * another nests —, or numbers side by side, framed as one. A card inside has its pane's id for
 * `tab`; the dashboard's cards stay one flat list.
 */
export interface CardGroup {
  /** `tabs`: a row of names, one pane open at a time; `row`: its one pane's cards side by side. */
  readonly style: 'tabs' | 'row'
  /** A `row` group's cards one above the other, rather than side by side. */
  readonly vertical?: boolean
  /** Named, pictured, shown on a condition, as the page's tabs are. */
  readonly panes: readonly DashboardTab[]
}

export const GROUP_LIMITS = { panes: 12, depth: 4 } as const

/** The group card each pane belongs to, by the pane's id. */
export function paneOwners(cards: readonly DashboardCard[]): Map<string, DashboardCard> {
  const out = new Map<string, DashboardCard>()
  for (const c of cards)
    if (c.kind === 'group') for (const p of c.group?.panes ?? []) out.set(p.id, c)
  return out
}

/** A pane, by its id, among the groups of the dashboard. */
export function paneOf(cards: readonly DashboardCard[], id: string): DashboardTab | undefined {
  return paneOwners(cards)
    .get(id)
    ?.group?.panes.find((p) => p.id === id)
}

/** The groups holding a card, from the nearest out — an endless loop cut short. */
export function groupsAround(
  cards: readonly DashboardCard[],
  card: DashboardCard,
): DashboardCard[] {
  const owners = paneOwners(cards)
  const out: DashboardCard[] = []
  let at = card.tab === null ? undefined : owners.get(card.tab)
  while (at && !out.includes(at) && at.id !== card.id) {
    out.push(at)
    at = at.tab === null ? undefined : owners.get(at.tab)
  }
  return out
}

/** The page's tab a card is on, through the groups that hold it. */
export function pageTabOf(cards: readonly DashboardCard[], card: DashboardCard): string | null {
  return groupsAround(cards, card).at(-1)?.tab ?? card.tab
}

/** These cards and every card inside them, at any depth. */
export function withNested(cards: readonly DashboardCard[], ids: Iterable<string>): Set<string> {
  const out = new Set(ids)
  const owners = paneOwners(cards)
  for (let grew = true; grew; ) {
    grew = false
    for (const c of cards) {
      if (out.has(c.id) || c.tab === null) continue
      const owner = owners.get(c.tab)
      if (owner && out.has(owner.id)) {
        out.add(c.id)
        grew = true
      }
    }
  }
  return out
}

/** Whether a card may go into a pane: not into itself or what it holds, nor deeper than allowed. */
export function canNest(cards: readonly DashboardCard[], cardId: string, paneId: string): boolean {
  const owner = paneOwners(cards).get(paneId)
  if (!owner || withNested(cards, [cardId]).has(owner.id)) return false
  const depth = groupsAround(cards, owner).length + 1
  // How many groups deep the card itself goes: a group holding a group counts two.
  const own = (id: string, seen: Set<string>): number => {
    const c = cards.find((x) => x.id === id)
    if (c?.kind !== 'group' || seen.has(id)) return 0
    seen.add(id)
    const panes = new Set((c.group?.panes ?? []).map((p) => p.id))
    return (
      1 +
      Math.max(
        0,
        ...cards.filter((x) => x.tab !== null && panes.has(x.tab)).map((x) => own(x.id, seen)),
      )
    )
  }
  return depth + own(cardId, new Set()) <= GROUP_LIMITS.depth
}

/**
 * A `row` group's cards, side by side in the order they stand: the width shared, the last
 * taking what is left.
 */
export function rowLaid(cards: readonly DashboardCard[], paneId: string): DashboardCard[] {
  const inside = cards.filter((c) => c.tab === paneId).sort((a, b) => a.x - b.x)
  const n = Math.max(1, inside.length)
  const w = Math.max(1, Math.floor(DASHBOARD_COLUMNS / n))
  const placed = new Map(
    inside.map((c, i) => [
      c.id,
      { ...c, x: i * w, y: 0, h: 1, w: i === n - 1 ? DASHBOARD_COLUMNS - i * w : w },
    ]),
  )
  return cards.map((c) => placed.get(c.id) ?? c)
}

/**
 * A value a text card cites — `{{nom}}` in its text: what a query gives, the value its
 * number would show — a saved query of the whole base, by reference; a query kept in the
 * text, as a card keeps one; or a question card of the dashboard, under its own filters —,
 * or the value of one of the dashboard's filters, as its control says it.
 */
export type TextVariable =
  | {
      readonly name: string
      readonly question: string
      readonly mappings?: readonly CardMapping[]
    }
  | {
      readonly name: string
      readonly query: QuestionQuery
      /** What the query was called, for its pill. */
      readonly label?: string
      readonly visualization?: Visualization
      readonly mappings?: readonly CardMapping[]
    }
  | { readonly name: string; readonly card: string }
  | { readonly name: string; readonly parameter: string }

/** A variable that runs a query of its own, tied to the filters by the text itself. */
export type TiedVariable = Extract<
  TextVariable,
  { readonly question: string } | { readonly query: QuestionQuery }
>

export const tiesItself = (variable: TextVariable): variable is TiedVariable =>
  'question' in variable || 'query' in variable

/** The names a text cites, `{{nom}}`, each once, in the order they come. */
export function citedNames(text: string): string[] {
  const names = [...text.matchAll(/\{\{\s*([a-z0-9_]+)\s*\}\}/g)].map((m) => m[1] as string)
  return [...new Set(names)]
}

/**
 * What a text runs for a value it cites, as a card: the card it names among `cards`, or
 * the query it names or keeps — in the text's place, tied as the variable ties it. `null`
 * for a filter's value, which runs nothing, and for a card that is not there.
 */
export function variableCard(
  card: DashboardCard,
  variable: TextVariable,
  cards: readonly DashboardCard[] = [],
): DashboardCard | null {
  if ('parameter' in variable) return null
  if ('card' in variable) {
    return cards.find((c) => c.id === variable.card && c.kind === 'question') ?? null
  }
  return {
    id: card.id,
    tab: card.tab,
    x: card.x,
    y: card.y,
    w: card.w,
    h: card.h,
    kind: 'question',
    ...('question' in variable
      ? { question: variable.question }
      : {
          query: variable.query,
          ...(variable.visualization === undefined
            ? {}
            : { visualization: variable.visualization }),
        }),
    ...(variable.mappings === undefined ? {} : { mappings: variable.mappings }),
  }
}

/**
 * Every question a dashboard runs, as a card: its question cards, and the queries its
 * texts run themselves — where a filter finds its values, what a click on a point filters.
 * A text citing a card runs that card, already there.
 */
export function questionCards(cards: readonly DashboardCard[]): DashboardCard[] {
  return cards.flatMap((card) => {
    if (card.kind === 'question') return [card]
    if (card.kind !== 'text') return []
    return (card.variables ?? []).filter(tiesItself).flatMap((v) => variableCard(card, v) ?? [])
  })
}

/**
 * A text without some of the values it cites — a filter or a card gone: their variables
 * go, and their citations leave its words with them.
 */
export function withoutVariables(
  card: DashboardCard,
  gone: (variable: TextVariable) => boolean,
): DashboardCard {
  const leaving = new Set((card.variables ?? []).filter(gone).map((v) => v.name))
  if (leaving.size === 0) return card
  const variables = (card.variables ?? []).filter((v) => !leaving.has(v.name))
  const text = (card.text ?? '').replace(/\{\{\s*([a-z0-9_]+)\s*\}\}/g, (whole, name: string) =>
    leaving.has(name) ? '' : whole,
  )
  const { variables: _old, ...rest } = card
  return { ...rest, text, ...(variables.length === 0 ? {} : { variables }) }
}

// ── Relative dates ──────────────────────────────────────────────────────────

/** A span of days, bounds included; `null` for an open bound. */
export interface DaySpan {
  readonly start: string | null
  readonly end: string | null
}

const DAY = /^\d{4}-\d{2}-\d{2}$/

const toDate = (day: string) => new Date(`${day}T00:00:00Z`)
const toDay = (date: Date) => date.toISOString().slice(0, 10)

export function addDays(day: string, days: number): string {
  const d = toDate(day)
  d.setUTCDate(d.getUTCDate() + days)
  return toDay(d)
}

function addMonths(day: string, months: number): string {
  const d = toDate(day)
  const target = new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth() + months, 1))
  return toDay(target)
}

type Period = 'day' | 'week' | 'month' | 'quarter' | 'year'

/** The first day of the period `day` falls in. */
export function startOfPeriod(day: string, period: Period, weekStart: 0 | 1 = 1): string {
  const d = toDate(day)
  switch (period) {
    case 'day':
      return day
    case 'week': {
      const back = (d.getUTCDay() - weekStart + 7) % 7
      return addDays(day, -back)
    }
    case 'month':
      return toDay(new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), 1)))
    case 'quarter':
      return toDay(
        new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth() - (d.getUTCMonth() % 3), 1)),
      )
    case 'year':
      return toDay(new Date(Date.UTC(d.getUTCFullYear(), 0, 1)))
  }
}

/** The first day of the period `n` periods after the one starting on `start`. */
function shift(start: string, period: Period, n: number): string {
  switch (period) {
    case 'day':
      return addDays(start, n)
    case 'week':
      return addDays(start, 7 * n)
    case 'month':
      return addMonths(start, n)
    case 'quarter':
      return addMonths(start, 3 * n)
    case 'year':
      return addMonths(start, 12 * n)
  }
}

const RELATIVE = /^(past|last|next)(\d{0,4})(day|week|month|quarter|year)s?$/
const THIS = /^this(day|week|month|quarter|year)$/
const AGO = /^(\d{1,4})(day|week|month|quarter|year)s?ago$/
const SIDE = /^(before|after):(.+)$/

/**
 * The days a date expression covers, seen from `today` — or `null` when it reads as none.
 *
 * - `today`, `yesterday`, `tomorrow`; `thisweek`, `thismonth`, `thisquarter`, `thisyear`;
 * - `pastNunits`: the N periods ending with the current one — `past7days` is today and the
 *   six days before it; `lastNunits`: the N complete periods before the current one —
 *   `lastmonth` is the month before this one; `nextNunits`: the N periods after it;
 * - `Nunitsago`: the one period N periods before the current one — `2monthsago`;
 * - a day `2026-03-15`, a month `2026-03`, a quarter `2026-Q1`, a year `2026`;
 * - a span `2026-01-01~2026-03-31`, open on one side: `2026-01-01~`, `~2026-03-31` — each
 *   side any of the above: `lastmonth~` is since last month, `thisyear~today` the year to date;
 * - `before:X`, `after:X`: every day before X begins, after X ends — `before:lastmonth`.
 */
export function resolveDateExpression(
  expression: string,
  today: string,
  weekStart: 0 | 1 = 1,
): DaySpan | null {
  const text = expression.trim().toLowerCase()
  if (text === 'today') return { start: today, end: today }
  if (text === 'yesterday') return { start: addDays(today, -1), end: addDays(today, -1) }
  if (text === 'tomorrow') return { start: addDays(today, 1), end: addDays(today, 1) }

  const current = THIS.exec(text)
  if (current !== null) {
    const period = current[1] as Period
    const start = startOfPeriod(today, period, weekStart)
    return { start, end: addDays(shift(start, period, 1), -1) }
  }

  const relative = RELATIVE.exec(text)
  if (relative !== null) {
    const [, direction, count, unit] = relative
    const n = count === '' ? 1 : Number(count)
    if (n < 1) return null
    const period = unit as Period
    const start = startOfPeriod(today, period, weekStart)
    if (direction === 'past') {
      return { start: shift(start, period, -(n - 1)), end: addDays(shift(start, period, 1), -1) }
    }
    if (direction === 'last') {
      return { start: shift(start, period, -n), end: addDays(start, -1) }
    }
    return { start: shift(start, period, 1), end: addDays(shift(start, period, n + 1), -1) }
  }

  const ago = AGO.exec(text)
  if (ago !== null) {
    const period = ago[2] as Period
    const start = shift(startOfPeriod(today, period, weekStart), period, -Number(ago[1]))
    return { start, end: addDays(shift(start, period, 1), -1) }
  }

  const side = SIDE.exec(text)
  if (side !== null) {
    const of = resolveDateExpression(side[2] ?? '', today, weekStart)
    if (side[1] === 'before') return of?.start ? { start: null, end: addDays(of.start, -1) } : null
    return of?.end ? { start: addDays(of.end, 1), end: null } : null
  }

  if (text.includes('~')) {
    const [from = '', to = ''] = text.split('~')
    // An unreadable side is not an open one: `2026-13-45~` reads as nothing.
    const start = from === '' ? null : resolveDateExpression(from, today, weekStart)?.start
    const end = to === '' ? null : resolveDateExpression(to, today, weekStart)?.end
    if (start === undefined || end === undefined || (start === null && end === null)) return null
    return { start, end }
  }

  if (DAY.test(text)) {
    return Number.isNaN(toDate(text).getTime()) ? null : { start: text, end: text }
  }
  const month = /^(\d{4})-(\d{2})$/.exec(text)
  if (month !== null) {
    const start = `${month[1]}-${month[2]}-01`
    if (Number(month[2]) < 1 || Number(month[2]) > 12) return null
    return { start, end: addDays(addMonths(start, 1), -1) }
  }
  const quarter = /^(\d{4})-q([1-4])$/.exec(text)
  if (quarter !== null) {
    const start = `${quarter[1]}-${String((Number(quarter[2]) - 1) * 3 + 1).padStart(2, '0')}-01`
    return { start, end: addDays(addMonths(start, 3), -1) }
  }
  const year = /^(\d{4})$/.exec(text)
  if (year !== null) return { start: `${year[1]}-01-01`, end: `${year[1]}-12-31` }
  return null
}

/**
 * The date expression naming the period a grouped value stands for — what a click on a
 * point of a chart filters by. `null` for a rank (a weekday) or a period finer than a day.
 */
export function periodExpression(
  value: string,
  unit: TemporalUnit,
  weekStart: 0 | 1 = 1,
): string | null {
  const day = value.slice(0, 10)
  if (!DAY.test(day)) return null
  switch (unit) {
    case 'day':
      return day
    case 'week':
      return `${day}~${addDays(startOfPeriod(day, 'week', weekStart), 6)}`
    case 'month':
      return day.slice(0, 7)
    case 'quarter':
      return `${day.slice(0, 4)}-Q${Math.floor((Number(day.slice(5, 7)) - 1) / 3) + 1}`
    case 'year':
      return day.slice(0, 4)
    default:
      return null
  }
}

// ── Grid ─────────────────────────────────────────────────────────────────────

/** Rows of the grid, in pixels — the height of one unit of `h`. */
export const DASHBOARD_ROW_HEIGHT = 40

/**
 * Places cards one after the other, left to right then row after row — how blocks lay on
 * their old three columns, and where a card is added at the end.
 */
export function flowLayout<T extends { readonly w: number; readonly h: number }>(
  items: readonly T[],
  startY = 0,
): Array<T & { x: number; y: number }> {
  let x = 0
  let y = startY
  let rowHeight = 0
  return items.map((item) => {
    const w = Math.min(Math.max(1, item.w), DASHBOARD_COLUMNS)
    if (x + w > DASHBOARD_COLUMNS) {
      x = 0
      y += rowHeight
      rowHeight = 0
    }
    const placed = { ...item, w, x, y }
    x += w
    rowHeight = Math.max(rowHeight, item.h)
    return placed
  })
}

/** The size a card starts at, by what it shows. */
export function cardSize(
  kind: CardKind,
  viz?: VisualizationType,
): { readonly w: number; readonly h: number } {
  if (kind === 'heading') return { w: DASHBOARD_COLUMNS, h: 2 }
  if (kind === 'text') return { w: 12, h: 4 }
  if (kind === 'embed') return { w: 12, h: 8 }
  if (kind === 'filter') return { w: 5, h: 8 }
  if (kind === 'buttons') return { w: 12, h: 2 }
  if (kind === 'link') return { w: 6, h: 2 }
  if (kind === 'variable') return { w: 6, h: 3 }
  if (kind === 'image') return { w: 6, h: 5 }
  if (kind === 'separator') return { w: DASHBOARD_COLUMNS, h: 1 }
  if (kind === 'summary') return { w: 12, h: 6 }
  if (kind === 'block') return { w: 12, h: 7 }
  if (kind === 'group') return { w: DASHBOARD_COLUMNS, h: 10 }
  switch (viz) {
    case 'scalar':
    case 'trend':
    case 'progress':
      return { w: 6, h: 4 }
    case 'gauge':
      return { w: 8, h: 6 }
    case 'table':
    case 'pivot':
      return { w: 12, h: 8 }
    default:
      return { w: 12, h: 7 }
  }
}

/**
 * Where new cards go: under the cards of their tab, side by side while the row has room —
 * four numbers make one row, two charts another.
 */
export function placedAfter<T extends { readonly w: number; readonly h: number }>(
  cards: ReadonlyArray<Pick<DashboardCard, 'tab' | 'y' | 'h'>>,
  tab: string | null,
  items: readonly T[],
): Array<T & { x: number; y: number }> {
  const bottom = cards.filter((c) => c.tab === tab).reduce((max, c) => Math.max(max, c.y + c.h), 0)
  return flowLayout(items, bottom)
}

// ── Bounds ──────────────────────────────────────────────────────────────────

export const QUERY_LIMITS = {
  joins: 4,
  filters: 24,
  aggregations: 12,
  breakouts: 3,
  fields: 80,
  sort: 6,
  rows: 2000,
  sql: 100_000,
  variables: 20,
  bytes: 200_000,
} as const

// ── Comparing periods ────────────────────────────────────────────────────────

/** What a chart over time is compared to: the same period a year before, or the one just before. */
export const COMPARE_MODES = ['previous_year', 'previous_period'] as const
export type CompareMode = (typeof COMPARE_MODES)[number]

/** How far back the comparison goes: whole months when the period is made of months, else days. */
export type PeriodShift = { readonly months: number } | { readonly days: number }

/** A day moved by whole months, its day of the month kept — a month's last day stays its last. */
function shiftMonths(day: string, months: number): string {
  const first = addMonths(day, months)
  const last = addDays(addMonths(first, 1), -1)
  const wasLast = addDays(addMonths(day, 1), -1) === day
  if (wasLast) return last
  const wanted = `${first.slice(0, 8)}${day.slice(8, 10)}`
  return wanted > last ? last : wanted
}

const shiftDay = (day: string, by: PeriodShift, sign: 1 | -1) =>
  'months' in by ? shiftMonths(day, sign * by.months) : addDays(day, sign * by.days)

/** A date expression moved back by `by`, as an explicit span — `2025-01-01~2025-12-31`. */
function shiftedExpression(expression: string, by: PeriodShift, today: string): string | null {
  const span = resolveDateExpression(expression, today)
  if (!span) return null
  const from = span.start ? shiftDay(span.start, by, -1) : ''
  const to = span.end ? shiftDay(span.end, by, -1) : ''
  return `${from}~${to}`
}

/** The first span a query is limited to: by a date filter of its own, or a dashboard's. */
function firstSpan(query: BuilderQuery, constraints: readonly Constraint[], today: string) {
  for (const f of query.filters ?? []) {
    if ('values' in f && f.op === 'date' && typeof f.values[0] === 'string') {
      const span = resolveDateExpression(f.values[0], today)
      if (span) return span
    }
  }
  for (const c of constraints) {
    if (c.type === 'date' && typeof c.value === 'string') {
      const span = resolveDateExpression(c.value, today)
      if (span) return span
    }
  }
  return null
}

const lastOfMonth = (day: string) => addDays(addMonths(`${day.slice(0, 7)}-01`, 1), -1) === day

/**
 * The query of the period compared to: its date filters and the dashboard's date filters moved
 * back — a year, or the length of the period itself. `null` when there is nothing to move: the
 * previous period of an unbounded one is no period.
 */
export function comparedQuery(
  query: BuilderQuery,
  constraints: readonly Constraint[],
  mode: CompareMode,
  today: string,
): { query: BuilderQuery; constraints: Constraint[]; shift: PeriodShift } | null {
  let shift: PeriodShift
  if (mode === 'previous_year') shift = { months: 12 }
  else {
    const span = firstSpan(query, constraints, today)
    if (!span?.start || !span.end) return null
    // Whole months — this quarter, the last 12 months — move by months, the rest by days.
    if (span.start.endsWith('-01') && lastOfMonth(span.end)) {
      const months =
        (Number(span.end.slice(0, 4)) - Number(span.start.slice(0, 4))) * 12 +
        Number(span.end.slice(5, 7)) -
        Number(span.start.slice(5, 7)) +
        1
      shift = { months }
    } else {
      const days = Math.round((Date.parse(span.end) - Date.parse(span.start)) / 86_400_000) + 1
      shift = { days }
    }
  }
  const filters = (query.filters ?? []).map((f) => {
    if (!('values' in f) || f.op !== 'date' || typeof f.values[0] !== 'string') return f
    const moved = shiftedExpression(f.values[0], shift, today)
    return moved ? { ...f, values: [moved] } : f
  })
  const moved = constraints.map((c) => {
    if (c.type !== 'date' || typeof c.value !== 'string') return c
    const value = shiftedExpression(c.value, shift, today)
    return value ? { ...c, value } : c
  })
  return { query: { ...query, filters }, constraints: moved, shift }
}

/** A grouped date moved forward by `by`, its time of day kept: where a past value is drawn. */
function shiftValue(value: unknown, by: PeriodShift): unknown {
  if (typeof value !== 'string' || !DAY.test(value.slice(0, 10))) return value
  return `${shiftDay(value.slice(0, 10), by, 1)}${value.slice(10)}`
}

/**
 * The result with the period compared to beside it: each measure gains its past value, read
 * from `previous` at the same groupings — the date moved forward by `shift`.
 */
export function mergeCompared<T extends QueryResult>(
  current: T,
  previous: QueryResult,
  shift: PeriodShift,
  label: string,
): T {
  const time = current.columns.findIndex(
    (c) =>
      c.role === 'dimension' &&
      !!c.unit &&
      ['day', 'week', 'month', 'quarter', 'year'].includes(c.unit),
  )
  if (time < 0) return current
  const dims = current.columns.map((c, i) => ({ c, i })).filter(({ c }) => c.role === 'dimension')
  const metrics = current.columns.map((c, i) => ({ c, i })).filter(({ c }) => c.role === 'metric')
  if (!metrics.length) return current
  const at = (cols: readonly ResultColumn[], name: string) => cols.findIndex((c) => c.name === name)
  const keyOf = (row: readonly unknown[], cols: readonly ResultColumn[], moved: boolean) =>
    JSON.stringify(
      dims.map(({ c }) => {
        const v = row[at(cols, c.name)]
        return moved && c.name === current.columns[time]?.name ? shiftValue(v, shift) : v
      }),
    )
  const past = new Map(previous.rows.map((r) => [keyOf(r, previous.columns, true), r]))
  const columns: ResultColumn[] = [
    ...current.columns,
    ...metrics.map(({ c }) => ({
      ...c,
      name: `${c.name}__compared`,
      label: `${c.label} · ${label}`,
      compared: { of: c.name },
    })),
  ]
  const rows = current.rows.map((r) => {
    const p = past.get(keyOf(r, current.columns, false))
    return [...r, ...metrics.map(({ c }) => (p ? (p[at(previous.columns, c.name)] ?? null) : null))]
  })
  return { ...current, columns, rows }
}

/** « Pourquoi ça bouge ? » : a figure's change between two periods, and what explains it. */
export interface ExplainResult {
  /** The measure, to format its values. */
  readonly measure: ResultColumn
  readonly labels: { readonly previous: string; readonly current: string }
  readonly previous: number
  readonly current: number
  readonly change: number
  /** The change against the previous value (`-0.12` is −12 %); null from zero. */
  readonly ratio: number | null
  /** The columns that explain it, the best first: each value's change and share of the whole. */
  readonly dimensions: ReadonlyArray<{
    readonly column: { readonly name: string; readonly label: string }
    readonly score: number
    readonly contributors: ReadonlyArray<{
      readonly value: string
      readonly previous: number
      readonly current: number
      readonly change: number
      readonly share: number
    }>
    /** Values beyond those shown. */
    readonly others: number
  }>
  /** The conclusion, in a sentence or two. */
  readonly summary: string
  /** Written by the AI (or, without one, by the figures alone). */
  readonly ai: boolean
}

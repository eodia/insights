import type { PivotSort, ResultColumn, VisualizationSettings } from '@eodia/contracts'
import { intlLocale } from '@/lib/i18n'
import { type Result, roles } from '@/lib/viz'

/** At most this many columns are drawn: past it, a pivot is no longer read. */
export const PIVOT_MAX_COLUMNS = 60

/** One side of a pivot — its rows or its columns: in which order, and which values it keeps. */
export interface PivotAxis {
  readonly sort: PivotSort
  /** The values kept, as text; null: all of them. */
  readonly values: readonly string[] | null
}

export interface PivotAxes {
  readonly rows: PivotAxis
  readonly columns: PivotAxis
}

/** A value of a dimension, as the pivot keys it. */
export const pivotKey = (v: unknown): string => String(v)

/** The axes the settings ask for. */
export function axesOf(settings: VisualizationSettings): PivotAxes {
  return {
    rows: { sort: settings.pivot_row_sort ?? 'result', values: settings.pivot_row_values ?? null },
    columns: {
      sort: settings.pivot_column_sort ?? 'result',
      values: settings.pivot_column_values ?? null,
    },
  }
}

/** Two values of a dimension in reading order: numbers as numbers, text as a person sorts it. */
function compareValues(a: unknown, b: unknown): number {
  if (a === null || a === undefined) return b === null || b === undefined ? 0 : 1
  if (b === null || b === undefined) return -1
  if (typeof a === 'number' && typeof b === 'number') return a - b
  return String(a).localeCompare(String(b), intlLocale(), { numeric: true, sensitivity: 'base' })
}

/** The values of a dimension, distinct, in the order the query returned them. */
function distinct(rows: readonly (readonly unknown[])[], index: number): unknown[] {
  return [...new Map(rows.map((r) => [pivotKey(r[index]), r[index]])).values()]
}

function ordered(values: unknown[], sort: PivotSort, totalOf: (v: unknown) => number): unknown[] {
  switch (sort) {
    case 'result':
      return values
    case 'asc':
      return [...values].sort(compareValues)
    case 'desc':
      return [...values].sort((a, b) => compareValues(b, a))
    case 'total_desc':
      return [...values].sort((a, b) => totalOf(b) - totalOf(a))
    case 'total_asc':
      return [...values].sort((a, b) => totalOf(a) - totalOf(b))
  }
}

export interface PivotModel {
  readonly rowDim: ResultColumn
  readonly colDim: ResultColumn
  /** The measures summed in the cells, side by side under each column, as Excel does. */
  readonly metrics: readonly ResultColumn[]
  /** Every value of each side, before the filter: what its menu offers. */
  readonly allRows: readonly unknown[]
  readonly allColumns: readonly unknown[]
  readonly rows: readonly unknown[]
  readonly columns: readonly unknown[]
  /** Columns left out past `PIVOT_MAX_COLUMNS`. */
  readonly hiddenColumns: number
  /** `m`: the index of the measure in `metrics`. */
  cell(row: unknown, column: unknown, m?: number): number | undefined
  rowTotal(row: unknown, m?: number): number
  columnTotal(column: unknown, m?: number): number
  total(m?: number): number
  /** The largest cell shown of a measure: the top of its heat map. */
  max(m?: number): number
}

/**
 * A result as a pivot: one dimension down, one across, measures summed in the cells — each side
 * ordered and filtered as its axis says; by total, the first measure's. Null when the result
 * lacks two dimensions and a measure.
 */
export function pivotModel(
  result: Result,
  settings: VisualizationSettings,
  axes: PivotAxes = axesOf(settings),
): PivotModel | null {
  const { dims, metrics: measures } = roles(result, settings)
  const rowDim = result.columns.find((c) => c.name === settings.pivot_rows?.[0]) ?? dims[0]
  const colDim = result.columns.find((c) => c.name === settings.pivot_columns?.[0]) ?? dims[1]
  const picked = (settings.pivot_values ?? [])
    .map((n) => result.columns.find((c) => c.name === n))
    .filter((c): c is ResultColumn => !!c)
  const metrics = picked.length ? picked : measures.slice(0, 1)
  if (!rowDim || !colDim || !metrics.length) return null
  const ri = result.columns.indexOf(rowDim)
  const ci = result.columns.indexOf(colDim)
  const mis = metrics.map((m) => result.columns.indexOf(m))

  const allRows = distinct(result.rows, ri)
  const allColumns = distinct(result.rows, ci)
  const keepRow = axes.rows.values ? new Set(axes.rows.values) : null
  const keepColumn = axes.columns.values ? new Set(axes.columns.values) : null

  // The cells — and the totals that sort by them — count only what both filters keep.
  const sums = metrics.map(() => ({
    cells: new Map<string, number>(),
    rows: new Map<string, number>(),
    columns: new Map<string, number>(),
    total: 0,
  }))
  const add = (m: Map<string, number>, k: string, v: number) => m.set(k, (m.get(k) ?? 0) + v)
  for (const r of result.rows) {
    const rk = pivotKey(r[ri])
    const ck = pivotKey(r[ci])
    if ((keepRow && !keepRow.has(rk)) || (keepColumn && !keepColumn.has(ck))) continue
    const key = `${rk}\u0000${ck}`
    mis.forEach((mi, m) => {
      const v = Number(r[mi]) || 0
      const s = sums[m] as (typeof sums)[number]
      add(s.cells, key, v)
      add(s.rows, rk, v)
      add(s.columns, ck, v)
      s.total += v
    })
  }
  const first = sums[0] as (typeof sums)[number]

  const rows = ordered(
    allRows.filter((v) => !keepRow || keepRow.has(pivotKey(v))),
    axes.rows.sort,
    (v) => first.rows.get(pivotKey(v)) ?? 0,
  )
  const keptColumns = ordered(
    allColumns.filter((v) => !keepColumn || keepColumn.has(pivotKey(v))),
    axes.columns.sort,
    (v) => first.columns.get(pivotKey(v)) ?? 0,
  )
  // The limit counts the columns drawn: each value of the dimension takes one per measure.
  const columns = keptColumns.slice(0, Math.max(1, Math.floor(PIVOT_MAX_COLUMNS / metrics.length)))
  const shown = new Set(columns.map(pivotKey))
  const maxes = sums.map((s) => {
    let max = 1
    for (const [key, v] of s.cells)
      if (shown.has(key.slice(key.indexOf('\u0000') + 1)) && v > max) max = v
    return max
  })
  const of = (m = 0) => sums[m] ?? first

  return {
    rowDim,
    colDim,
    metrics,
    allRows,
    allColumns,
    rows,
    columns,
    hiddenColumns: keptColumns.length - columns.length,
    cell: (row, column, m) => of(m).cells.get(`${pivotKey(row)}\u0000${pivotKey(column)}`),
    rowTotal: (row, m) => of(m).rows.get(pivotKey(row)) ?? 0,
    columnTotal: (column, m) => of(m).columns.get(pivotKey(column)) ?? 0,
    total: (m) => of(m).total,
    max: (m = 0) => maxes[m] ?? 1,
  }
}

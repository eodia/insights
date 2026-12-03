import type { PivotSort, ResultColumn, VisualizationSettings } from '@eodia/contracts'
import { intlLocale } from '@/lib/i18n'
import { type Result, roles } from '@/lib/viz'

/** At most this many columns are drawn: past it, a pivot is no longer read. */
export const PIVOT_MAX_COLUMNS = 60

/** How one dimension of a pivot reads: in which order, and which values it keeps. */
export interface PivotAxis {
  readonly sort: PivotSort
  /** The values kept, as text; null: all of them. */
  readonly values: readonly string[] | null
}

/** The axis of each dimension, by column name; absent: as the query returns it, every value. */
export type PivotAxes = Readonly<Record<string, PivotAxis>>

export const OPEN_AXIS: PivotAxis = { sort: 'result', values: null }

/** A value of a dimension, as the pivot keys it. */
export const pivotKey = (v: unknown): string => String(v)

const PATH = '\u0001'
const CELL = '\u0000'

/** The dimensions laid down, those laid across, and the measures in the cells. */
export function pivotFields(
  result: Result,
  settings: VisualizationSettings,
): { rows: ResultColumn[]; columns: ResultColumn[]; metrics: ResultColumn[] } {
  const { dims, metrics: measures } = roles(result, settings)
  const pick = (names: readonly string[] | undefined) =>
    (names ?? [])
      .map((n) => result.columns.find((c) => c.name === n))
      .filter((c): c is ResultColumn => !!c)
  let rows = pick(settings.pivot_rows)
  let columns = pick(settings.pivot_columns).filter((c) => !rows.includes(c))
  // Nothing down: the first dimension left. Nothing chosen across: the next one — an empty list
  // chosen across is a pivot of rows only.
  if (!rows.length) rows = dims.filter((d) => !columns.includes(d)).slice(0, 1)
  if (settings.pivot_columns === undefined)
    columns = dims.filter((d) => !rows.includes(d)).slice(0, 1)
  const picked = pick(settings.pivot_values)
  return { rows, columns, metrics: picked.length ? picked : measures.slice(0, 1) }
}

/**
 * The axes the settings ask for. The first dimension of each side may still carry the older,
 * single-level settings (`pivot_row_sort`…): the axes by name win over them.
 */
export function axesOf(
  settings: VisualizationSettings,
  rows: readonly string[],
  columns: readonly string[],
): PivotAxes {
  const out: Record<string, PivotAxis> = {}
  const legacy = (
    name: string | undefined,
    sort: PivotSort | undefined,
    values: readonly string[] | undefined,
  ) => {
    if (name && (sort || values)) out[name] = { sort: sort ?? 'result', values: values ?? null }
  }
  legacy(rows[0], settings.pivot_row_sort, settings.pivot_row_values)
  legacy(columns[0], settings.pivot_column_sort, settings.pivot_column_values)
  for (const [name, a] of Object.entries(settings.pivot_axes ?? {}))
    out[name] = { sort: a.sort ?? 'result', values: a.values ?? null }
  return out
}

/**
 * The settings that save `axes`: by name, every one that departs from the query's, the older
 * single-level ones cleared — they would follow the first place, not the dimension.
 */
export function axesSettings(axes: PivotAxes): Partial<VisualizationSettings> {
  const kept = Object.entries(axes).filter(([, a]) => a.sort !== 'result' || a.values !== null)
  return {
    pivot_axes: kept.length
      ? Object.fromEntries(
          kept.map(([n, a]) => [
            n,
            {
              ...(a.sort !== 'result' ? { sort: a.sort } : {}),
              ...(a.values ? { values: a.values } : {}),
            },
          ]),
        )
      : undefined,
    pivot_row_sort: undefined,
    pivot_row_values: undefined,
    pivot_column_sort: undefined,
    pivot_column_values: undefined,
  }
}

/** Two values of a dimension in reading order: numbers as numbers, text as a person sorts it. */
function compareValues(a: unknown, b: unknown): number {
  if (a === null || a === undefined) return b === null || b === undefined ? 0 : 1
  if (b === null || b === undefined) return -1
  if (typeof a === 'number' && typeof b === 'number') return a - b
  return String(a).localeCompare(String(b), intlLocale(), { numeric: true, sensitivity: 'base' })
}

/** A value of a level of a side, under the values of the levels before it. */
export interface PivotNode {
  /** Its path — the keys from the first level down —; '' for the side as a whole. */
  readonly id: string
  readonly value: unknown
  /** Its level, from 0; -1 for the side as a whole. */
  readonly depth: number
  readonly parent: PivotNode | null
  readonly children: readonly PivotNode[]
}

interface Growing {
  id: string
  value: unknown
  depth: number
  parent: Growing | null
  children: Growing[]
  byKey: Map<string, Growing>
}

const grow = (id: string, value: unknown, depth: number, parent: Growing | null): Growing => ({
  id,
  value,
  depth,
  parent,
  children: [],
  byKey: new Map(),
})

export interface PivotModel {
  /** The levels down, then across, from the outermost. */
  readonly rowDims: readonly ResultColumn[]
  readonly colDims: readonly ResultColumn[]
  /** The measures summed in the cells, side by side under each column, as Excel does. */
  readonly metrics: readonly ResultColumn[]
  readonly rowRoot: PivotNode
  readonly colRoot: PivotNode
  /** Every value of a dimension, before the filters: what its menu offers. */
  values(name: string): readonly unknown[]
  axis(name: string): PivotAxis
  /** The sum of the `m`th measure where a row node meets a column node ('' : every one). */
  cell(row: string, column: string, m?: number): number | undefined
  /** The largest cell of a measure, between the innermost levels: the top of its heat map. */
  max(m?: number): number
}

/**
 * A result as a pivot: levels of dimensions down and across, measures summed at every crossing —
 * each value of a level under its parent, ordered and filtered as its dimension's axis says
 * (by total: the first measure's). Null when the result lacks a dimension and a measure.
 */
export function pivotModel(
  result: Result,
  settings: VisualizationSettings,
  overrides: PivotAxes = {},
): PivotModel | null {
  const { rows: rowDims, columns: colDims, metrics } = pivotFields(result, settings)
  if (!rowDims.length || !metrics.length) return null
  const axes: PivotAxes = {
    ...axesOf(
      settings,
      rowDims.map((d) => d.name),
      colDims.map((d) => d.name),
    ),
    ...overrides,
  }
  const axis = (name: string) => axes[name] ?? OPEN_AXIS
  const index = (c: ResultColumn) => result.columns.indexOf(c)
  const ris = rowDims.map(index)
  const cis = colDims.map(index)
  const mis = metrics.map(index)

  const all = new Map<string, Map<string, unknown>>()
  for (const d of [...rowDims, ...colDims]) {
    const i = index(d)
    all.set(d.name, new Map(result.rows.map((r) => [pivotKey(r[i]), r[i]])))
  }
  const keep = [...rowDims, ...colDims].map((d) => {
    const v = axis(d.name).values
    return { i: index(d), kept: v ? new Set(v) : null }
  })

  const rowTree = grow('', null, -1, null)
  const colTree = grow('', null, -1, null)
  /** The nodes of a row of the result on one side, the side itself first. */
  const walk = (tree: Growing, r: readonly unknown[], is: readonly number[]) => {
    const path = [tree]
    let node = tree
    for (const [depth, i] of is.entries()) {
      const k = pivotKey(r[i])
      let next = node.byKey.get(k)
      if (!next) {
        next = grow(node.id ? `${node.id}${PATH}${k}` : k, r[i], depth, node)
        node.byKey.set(k, next)
        node.children.push(next)
      }
      path.push(next)
      node = next
    }
    return path
  }
  const sums = metrics.map(() => new Map<string, number>())
  for (const r of result.rows) {
    if (keep.some(({ i, kept }) => kept && !kept.has(pivotKey(r[i])))) continue
    const rp = walk(rowTree, r, ris)
    const cp = walk(colTree, r, cis)
    mis.forEach((mi, m) => {
      const v = Number(r[mi]) || 0
      const s = sums[m] as Map<string, number>
      for (const a of rp)
        for (const b of cp) {
          const key = `${a.id}${CELL}${b.id}`
          s.set(key, (s.get(key) ?? 0) + v)
        }
    })
  }
  const first = sums[0] as Map<string, number>

  const order = (node: Growing, dims: readonly ResultColumn[], totalOf: (id: string) => number) => {
    const dim = dims[node.depth + 1]
    if (dim) {
      const by = (a: Growing, b: Growing) => totalOf(a.id) - totalOf(b.id)
      switch (axis(dim.name).sort) {
        case 'result':
          break
        case 'asc':
          node.children.sort((a, b) => compareValues(a.value, b.value))
          break
        case 'desc':
          node.children.sort((a, b) => compareValues(b.value, a.value))
          break
        case 'total_desc':
          node.children.sort((a, b) => by(b, a))
          break
        case 'total_asc':
          node.children.sort(by)
          break
      }
    }
    for (const c of node.children) order(c, dims, totalOf)
  }
  order(rowTree, rowDims, (id) => first.get(`${id}${CELL}`) ?? 0)
  order(colTree, colDims, (id) => first.get(`${CELL}${id}`) ?? 0)

  const leafRows = new Set<string>()
  const leafCols = new Set<string>()
  const leaves = (n: Growing, into: Set<string>, depth: number) => {
    if (n.depth === depth - 1) into.add(n.id)
    for (const c of n.children) leaves(c, into, depth)
  }
  leaves(rowTree, leafRows, rowDims.length)
  leaves(colTree, leafCols, colDims.length)
  const maxes = sums.map((s) => {
    let max = 1
    for (const [key, v] of s) {
      const at = key.indexOf(CELL)
      if (v > max && leafRows.has(key.slice(0, at)) && leafCols.has(key.slice(at + 1))) max = v
    }
    return max
  })

  return {
    rowDims,
    colDims,
    metrics,
    rowRoot: rowTree,
    colRoot: colTree,
    values: (name) => [...(all.get(name)?.values() ?? [])],
    axis,
    cell: (row, column, m = 0) => (sums[m] ?? first).get(`${row}${CELL}${column}`),
    max: (m = 0) => maxes[m] ?? 1,
  }
}

/** A line of the body: a value of an outer level — its subtotal — or of the innermost. */
export interface PivotLine {
  readonly node: PivotNode
  readonly group: boolean
  readonly open: boolean
}

/** The lines shown, each group before its children unless folded. */
export function pivotLines(model: PivotModel, folded: ReadonlySet<string>): PivotLine[] {
  const out: PivotLine[] = []
  const last = model.rowDims.length - 1
  const walk = (n: PivotNode) => {
    for (const c of n.children) {
      const group = c.depth < last
      const open = group && !folded.has(c.id)
      out.push({ node: c, group, open })
      if (open) walk(c)
    }
  }
  walk(model.rowRoot)
  return out
}

/**
 * A column of numbers: a value of the innermost level, the subtotal after a group's values,
 * a folded group, or the grand total.
 */
export interface PivotSlot {
  readonly kind: 'leaf' | 'sub' | 'folded' | 'total'
  readonly node: PivotNode
}

/** The columns shown, cut to `PIVOT_MAX_COLUMNS`; `hidden`: how many more there are. */
export function pivotSlots(
  model: PivotModel,
  folded: ReadonlySet<string>,
  { subtotals, totals }: { subtotals: boolean; totals: boolean },
): { slots: PivotSlot[]; hidden: number } {
  const last = model.colDims.length - 1
  const out: PivotSlot[] = []
  const walk = (n: PivotNode) => {
    for (const c of n.children) {
      if (c.depth === last) out.push({ kind: 'leaf', node: c })
      else if (folded.has(c.id)) out.push({ kind: 'folded', node: c })
      else {
        walk(c)
        if (subtotals) out.push({ kind: 'sub', node: c })
      }
    }
  }
  walk(model.colRoot)
  // Without columns, the measures alone; with, their total at the end when asked.
  if (last < 0 || totals) out.push({ kind: 'total', node: model.colRoot })
  // The limit counts the columns drawn: each slot takes one per measure.
  const room = Math.max(1, Math.floor(PIVOT_MAX_COLUMNS / model.metrics.length))
  return { slots: out.slice(0, room), hidden: Math.max(0, out.length - room) }
}

/** A cell of the column headers: `span` slots wide, `rows` header rows high. */
export interface PivotHead {
  readonly kind: 'group' | PivotSlot['kind']
  readonly node: PivotNode
  span: number
  readonly rows: number
}

/** The header rows over the slots, one per level across, groups spanning their values. */
export function pivotHeads(model: PivotModel, slots: readonly PivotSlot[]): PivotHead[][] {
  const levels = model.colDims.length
  const out: PivotHead[][] = Array.from({ length: levels }, () => [])
  const at = (n: PivotNode, depth: number) => {
    let a = n
    while (a.depth > depth && a.parent) a = a.parent
    return a
  }
  for (const s of slots) {
    const depth = s.kind === 'total' ? 0 : s.node.depth
    for (let i = 0; i < levels; i++) {
      const row = out[i] as PivotHead[]
      if (i < depth) {
        const g = at(s.node, i)
        const prev = row[row.length - 1]
        if (prev?.kind === 'group' && prev.node === g) prev.span += 1
        else row.push({ kind: 'group', node: g, span: 1, rows: 1 })
      } else if (i === depth) row.push({ kind: s.kind, node: s.node, span: 1, rows: levels - i })
    }
  }
  return out
}

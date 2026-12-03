'use client'

import type { PivotSort, ResultColumn } from '@eodia/contracts'
import {
  ArrowDownAZ,
  ArrowDownUp,
  ArrowDownWideNarrow,
  ArrowDownZA,
  ArrowUpNarrowWide,
  ChevronDown,
  GripVertical,
  ListFilter,
  Plus,
  Search,
  X,
} from 'lucide-react'
import { useMemo, useState } from 'react'
import { Checkbox } from '@/components/ui/checkbox'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { formatValue } from '@/lib/format'
import { $t, msg } from '@/lib/i18n'
import { type PivotAxis, pivotKey } from '@/lib/pivot'
import { cn } from '@/lib/utils'

const SORTS: readonly {
  value: PivotSort
  label: string
  icon: React.ComponentType<{ className?: string }>
}[] = [
  { value: 'result', label: msg('Ordre du résultat'), icon: ArrowDownUp },
  { value: 'asc', label: msg('De A à Z'), icon: ArrowDownAZ },
  { value: 'desc', label: msg('De Z à A'), icon: ArrowDownZA },
  { value: 'total_desc', label: msg('Total décroissant'), icon: ArrowDownWideNarrow },
  { value: 'total_asc', label: msg('Total croissant'), icon: ArrowUpNarrowWide },
]

/** Whether an axis departs from the query's: sorted otherwise, or some values left out. */
export const axisChanged = (axis: PivotAxis) => axis.sort !== 'result' || axis.values !== null

/** The order and the values of one side of a pivot, as a pivot table in a spreadsheet offers them. */
function AxisMenu({
  column,
  values,
  axis,
  onChange,
}: {
  column: ResultColumn
  values: readonly unknown[]
  axis: PivotAxis
  onChange: (axis: PivotAxis) => void
}) {
  const [q, setQ] = useState('')
  const kept = useMemo(() => (axis.values ? new Set(axis.values) : null), [axis.values])
  const shown = values.filter(
    (v) => !q || (formatValue(v, column) || '∅').toLowerCase().includes(q.trim().toLowerCase()),
  )
  const isKept = (v: unknown) => !kept || kept.has(pivotKey(v))
  const all = values.map(pivotKey)
  // Keeping every value again is keeping all of them: the filter goes, new values come in too.
  const keep = (next: Set<string>) =>
    onChange({ ...axis, values: next.size === all.length ? null : all.filter((k) => next.has(k)) })
  const toggle = (v: unknown) => {
    const next = new Set(kept ?? all)
    const k = pivotKey(v)
    if (next.has(k)) next.delete(k)
    else next.add(k)
    keep(next)
  }
  const keptCount = kept ? all.filter((k) => kept.has(k)).length : all.length

  return (
    <div className="w-64 space-y-3">
      <div className="space-y-0.5">
        <div className="px-1 text-[11px] font-semibold tracking-wide text-muted-foreground uppercase">
          {$t('Trier')}
        </div>
        {SORTS.map((s) => (
          <button
            key={s.value}
            type="button"
            onClick={() => onChange({ ...axis, sort: s.value })}
            className={cn(
              'flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-accent',
              axis.sort === s.value && 'bg-accent font-medium',
            )}
          >
            <s.icon className="size-4 text-muted-foreground" />
            {$t(s.label)}
          </button>
        ))}
      </div>
      <div className="space-y-1.5 border-t pt-3">
        <div className="flex items-center justify-between px-1">
          <span className="text-[11px] font-semibold tracking-wide text-muted-foreground uppercase">
            {$t('Filtrer')}
          </span>
          <span className="text-[11px] text-muted-foreground tabular-nums">
            {$t('{kept} sur {all}', { kept: keptCount, all: all.length })}
          </span>
        </div>
        {values.length > 8 ? (
          <div className="relative">
            <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={q}
              onChange={(e) => setQ(e.target.value)}
              placeholder={$t('Rechercher une valeur…')}
              className="h-8 pl-7 text-sm"
            />
          </div>
        ) : null}
        <div className="flex gap-3 px-1 text-xs">
          <button
            type="button"
            onClick={() => keep(new Set(all))}
            className="text-primary hover:underline"
          >
            {$t('Tout cocher')}
          </button>
          <button
            type="button"
            onClick={() => onChange({ ...axis, values: [] })}
            className="text-primary hover:underline"
          >
            {$t('Tout décocher')}
          </button>
        </div>
        <div className="max-h-56 space-y-0.5 overflow-y-auto">
          {shown.map((v) => (
            // biome-ignore lint/a11y/noLabelWithoutControl: the checkbox inside is the control
            <label
              key={pivotKey(v)}
              className="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1 text-sm hover:bg-accent"
            >
              <Checkbox checked={isKept(v)} onCheckedChange={() => toggle(v)} />
              <span className="min-w-0 flex-1 truncate">{formatValue(v, column) || '∅'}</span>
            </label>
          ))}
          {shown.length === 0 ? (
            <div className="px-2 py-1 text-xs text-muted-foreground">{$t('Aucune valeur')}</div>
          ) : null}
        </div>
      </div>
      {axisChanged(axis) ? (
        <button
          type="button"
          onClick={() => onChange({ sort: 'result', values: null })}
          className="w-full border-t pt-2 text-left text-xs text-muted-foreground hover:text-foreground"
        >
          {$t('Réinitialiser le tri et le filtre')}
        </button>
      ) : null}
    </div>
  )
}

/** A dimension's name in a pivot's corner, opening its order and its values. */
export function PivotAxisHeader({
  column,
  values,
  axis,
  onChange,
}: {
  column: ResultColumn
  values: readonly unknown[]
  axis: PivotAxis
  onChange: (axis: PivotAxis) => void
}) {
  return (
    <Popover>
      <PopoverTrigger asChild>
        <button
          type="button"
          className={cn(
            'inline-flex items-center gap-1 rounded px-1 -mx-1 hover:bg-accent hover:text-foreground',
            axisChanged(axis) && 'text-primary',
          )}
        >
          {column.label}
          <ChevronDown className="size-3" />
        </button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-auto p-3">
        <AxisMenu column={column} values={values} axis={axis} onChange={onChange} />
      </PopoverContent>
    </Popover>
  )
}

type Zone = 'rows' | 'columns' | 'values'

const measurable = (c: ResultColumn) => c.type === 'number' && !c.unit

/**
 * A pivot's layout, as a spreadsheet lays it: the levels down, the levels across — the
 * outermost first —, and the measures. Each is dragged to its place, from one zone to another;
 * a dimension's menu orders and filters its values.
 */
export function PivotLayout({
  columns,
  rows,
  across,
  values,
  menuValues,
  axis,
  onChange,
  onAxis,
}: {
  columns: readonly ResultColumn[]
  rows: readonly string[]
  across: readonly string[]
  values: readonly string[]
  /** Every value of a dimension, for its menu. */
  menuValues: (name: string) => readonly unknown[]
  axis: (name: string) => PivotAxis
  onChange: (next: { rows: string[]; columns: string[]; values: string[] }) => void
  onAxis: (name: string, axis: PivotAxis) => void
}) {
  const [over, setOver] = useState<{ zone: Zone; at: number } | null>(null)
  const byName = new Map(columns.map((c) => [c.name, c]))
  const lists: Record<Zone, readonly string[]> = { rows, columns: across, values }
  const used = new Set([...rows, ...across, ...values])

  /** `name` put at `at` in `zone`, taken from wherever it was. */
  const place = (name: string, zone: Zone, at: number) => {
    const column = byName.get(name)
    if (!column || (zone === 'values' && !measurable(column))) return
    const next: Record<Zone, string[]> = {
      rows: [...rows],
      columns: [...across],
      values: [...values],
    }
    for (const z of ['rows', 'columns', 'values'] as const) {
      const i = next[z].indexOf(name)
      if (i < 0) continue
      next[z].splice(i, 1)
      if (z === zone && i < at) at -= 1
    }
    next[zone].splice(Math.min(at, next[zone].length), 0, name)
    onChange(next)
  }
  const remove = (zone: Zone, name: string) =>
    onChange({
      rows: [...rows],
      columns: [...across],
      values: [...values],
      [zone]: lists[zone].filter((n) => n !== name),
    })

  const drag = (name: string) => ({
    draggable: true,
    onDragStart: (e: React.DragEvent) => {
      e.dataTransfer.setData('text/x-eodia-pivot', name)
      e.dataTransfer.effectAllowed = 'move'
    },
    onDragEnd: () => setOver(null),
  })
  const drop = (zone: Zone, at: number) => ({
    onDragOver: (e: React.DragEvent) => {
      if (!e.dataTransfer.types.includes('text/x-eodia-pivot')) return
      e.preventDefault()
      e.stopPropagation()
      if (over?.zone !== zone || over.at !== at) setOver({ zone, at })
    },
    onDrop: (e: React.DragEvent) => {
      e.preventDefault()
      e.stopPropagation()
      setOver(null)
      const name = e.dataTransfer.getData('text/x-eodia-pivot')
      if (name) place(name, zone, at)
    },
  })

  const zone = (z: Zone, title: string, hint: string, candidates: readonly ResultColumn[]) => {
    const list = lists[z]
    return (
      <div className="space-y-1">
        <div className="text-xs text-muted-foreground">{title}</div>
        <div className="space-y-1 rounded-lg border border-dashed p-1" {...drop(z, list.length)}>
          {list.map((name, i) => {
            const c = byName.get(name)
            const a = z === 'values' ? null : axis(name)
            return (
              <div
                key={name}
                {...drop(z, i)}
                className={cn(
                  'relative',
                  over?.zone === z &&
                    over.at === i &&
                    'before:absolute before:inset-x-1 before:-top-[3px] before:h-0.5 before:rounded before:bg-primary',
                )}
              >
                <div
                  {...drag(name)}
                  className="group flex h-8 cursor-grab items-center gap-1.5 rounded-md border bg-background pr-1 pl-1 text-[13px] shadow-xs active:cursor-grabbing"
                >
                  <GripVertical className="size-3.5 shrink-0 text-muted-foreground/60" />
                  {z !== 'values' && list.length > 1 ? (
                    <span className="w-14 shrink-0 text-[11px] text-muted-foreground">
                      {$t('Niveau {n}', { n: i + 1 })}
                    </span>
                  ) : null}
                  <span className="min-w-0 flex-1 truncate font-medium">{c?.label ?? name}</span>
                  {a && c ? (
                    <Popover>
                      <PopoverTrigger asChild>
                        <button
                          type="button"
                          className={cn(
                            'rounded p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground',
                            axisChanged(a) && 'text-primary',
                          )}
                          aria-label={$t('Trier et filtrer « {column} »', { column: c.label })}
                          title={$t('Trier et filtrer')}
                        >
                          <ListFilter className="size-3.5" />
                        </button>
                      </PopoverTrigger>
                      <PopoverContent align="end" className="w-auto p-3">
                        <AxisMenu
                          column={c}
                          values={menuValues(name)}
                          axis={a}
                          onChange={(next) => onAxis(name, next)}
                        />
                      </PopoverContent>
                    </Popover>
                  ) : null}
                  <button
                    type="button"
                    onClick={() => remove(z, name)}
                    className="rounded p-0.5 text-muted-foreground opacity-0 group-hover:opacity-100 hover:bg-accent hover:text-foreground focus-visible:opacity-100"
                    aria-label={$t('Retirer « {column} »', { column: c?.label ?? name })}
                  >
                    <X className="size-3.5" />
                  </button>
                </div>
              </div>
            )
          })}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                disabled={candidates.length === 0}
                className={cn(
                  'flex h-8 w-full items-center gap-1.5 rounded-md px-2 text-[12px] text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-50',
                  over?.zone === z && over.at === list.length && 'bg-primary/5 text-primary',
                )}
              >
                <Plus className="size-3.5" />
                {hint}
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start" className="max-h-72 w-56 overflow-y-auto">
              {candidates.map((c) => (
                <DropdownMenuItem key={c.name} onSelect={() => place(c.name, z, list.length)}>
                  {c.label}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>
    )
  }

  const free = columns.filter((c) => !used.has(c.name))
  return (
    <div className="space-y-3">
      {zone('rows', $t('Lignes'), $t('Ajouter un niveau de lignes'), free)}
      {zone('columns', $t('Colonnes'), $t('Ajouter un niveau de colonnes'), free)}
      {zone('values', $t('Valeurs'), $t('Ajouter une mesure'), free.filter(measurable))}
      <p className="text-[11px] text-muted-foreground">
        {$t('Glissez pour changer l’ordre des niveaux ou passer des lignes aux colonnes.')}
      </p>
    </div>
  )
}

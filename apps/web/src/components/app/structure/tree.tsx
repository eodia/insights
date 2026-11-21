'use client'

import type { Datasource, TableKind, TableMeta } from '@eodia/contracts'
import {
  ChevronRight,
  Eye,
  EyeOff,
  FolderTree,
  Layers,
  Loader2,
  Plus,
  Search,
  Table2,
  Wrench,
} from 'lucide-react'
import Link from 'next/link'
import { useEffect, useState } from 'react'
import { EngineBadge, SyncDot } from '@/components/app/data/source-look'
import { LookIcon } from '@/components/app/look'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Pane } from '@/components/ui/pane'
import { LOOK_CLASSES } from '@/lib/format'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'

const fold = (s: string) => s.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()

/** A table's own pictogram — or a view's (an eye), a materialized view's (layers) — as Trino has it. */
export function KindGlyph({
  kind,
  className,
}: {
  kind?: TableKind | undefined
  className?: string
}) {
  if (kind === 'view') return <Eye className={className} aria-label={$t('Vue')} />
  if (kind === 'materialized_view')
    return <Layers className={className} aria-label={$t('Vue matérialisée')} />
  return <Table2 className={className} />
}

export function TableGlyph({
  table,
  className,
}: {
  table: Pick<TableMeta, 'icon' | 'color'> & { kind?: TableKind }
  className?: string
}) {
  return (
    <span
      className={cn(
        'relative inline-flex size-7 shrink-0 items-center justify-center rounded-lg',
        LOOK_CLASSES[table.color ?? (table.kind && table.kind !== 'table' ? 'violet' : 'gray')],
        className,
      )}
    >
      {table.icon ? (
        <LookIcon name={table.icon} className="size-3.5" />
      ) : (
        <KindGlyph kind={table.kind} className="size-3.5" />
      )}
      {/* A view with a pictogram of its own still says it is one. */}
      {table.icon && table.kind && table.kind !== 'table' ? (
        <span className="absolute -right-1 -bottom-1 inline-flex size-3.5 items-center justify-center rounded-full border bg-background text-violet-600">
          <KindGlyph kind={table.kind} className="size-2.5" />
        </span>
      ) : null}
    </span>
  )
}

/** Source → schéma → table, the left pane of « Sources de données ». Sources arrive folded, but the one whose table is open. */
export function StructureTree({
  sources,
  tables,
  loading,
  datasource,
  table,
  onAdd,
}: {
  sources: readonly Datasource[]
  tables: readonly TableMeta[]
  loading: boolean
  datasource: string | null
  table: string | null
  /** Offered to who may add a source. */
  onAdd?: (() => void) | undefined
}) {
  const [search, setSearch] = useState('')
  // Sources unfolded (folded by default), schemas folded (unfolded by default).
  const [opened, setOpened] = useState<Set<string>>(
    () => new Set(table && datasource ? [datasource] : []),
  )
  const [closed, setClosed] = useState<Set<string>>(new Set())
  // The source of a table opened through the URL is unfolded, to show it.
  useEffect(() => {
    if (table && datasource) setOpened((s) => (s.has(datasource) ? s : new Set([...s, datasource])))
  }, [table, datasource])
  const flip = (set: (f: (s: Set<string>) => Set<string>) => void, key: string) =>
    set((s) => {
      const next = new Set(s)
      if (next.has(key)) next.delete(key)
      else next.add(key)
      return next
    })
  const toggle = (key: string) => flip(setClosed, key)
  const q = fold(search)
  const match = (t: TableMeta) =>
    !q || fold(`${t.label} ${t.name} ${t.schema} ${t.entity ?? ''}`).includes(q)

  return (
    <Pane
      as="section"
      id="structure.tree"
      side="left"
      defaultSize={300}
      min={220}
      max={560}
      className="flex flex-col border-r"
    >
      <div className="p-3">
        <div className="relative">
          <Search className="absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder={$t('Rechercher une table…')}
            className="h-10 rounded-lg pl-9"
          />
        </div>
      </div>
      <div className="flex-1 overflow-y-auto px-2 pb-4">
        <div className="mb-1 flex items-center pr-1 pl-3">
          <span className="flex-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
            {$t('Sources')} <span className="ml-1 font-normal">{sources.length}</span>
          </span>
          {onAdd ? (
            <Button
              size="sm"
              variant="ghost"
              className="h-7 text-primary hover:text-primary"
              onClick={onAdd}
            >
              <Plus /> {$t('Ajouter une source')}
            </Button>
          ) : null}
        </div>
        {loading ? (
          <Loader2 className="mx-auto mt-6 size-5 animate-spin text-muted-foreground" />
        ) : null}
        {sources.map((ds) => {
          const own = tables.filter((t) => t.datasource === ds.id && match(t))
          if (q && own.length === 0) return null
          const open = opened.has(ds.id) || !!q
          const schemas = new Map<string, TableMeta[]>()
          for (const t of own) schemas.set(t.schema, [...(schemas.get(t.schema) ?? []), t])
          return (
            <div key={ds.id} className="mb-1">
              <div
                className={cn(
                  'group flex items-center gap-1 rounded-lg pr-2',
                  datasource === ds.id && !table ? 'bg-muted' : 'hover:bg-muted/60',
                )}
              >
                <button
                  type="button"
                  onClick={() => flip(setOpened, ds.id)}
                  className="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground"
                  aria-label={open ? $t('Replier') : $t('Déplier')}
                >
                  <ChevronRight
                    className={cn('size-4 transition-transform', open && 'rotate-90')}
                  />
                </button>
                <Link
                  href={`/data/${ds.id}`}
                  className="flex min-w-0 flex-1 items-center gap-2 py-1.5"
                >
                  <EngineBadge engine={ds.engine} size="sm" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm font-semibold">{ds.name}</span>
                    <span className="block truncate font-mono text-[11px] text-muted-foreground">
                      {ds.catalog}
                    </span>
                  </span>
                  <SyncDot status={ds.sync.status} />
                </Link>
              </div>
              {open ? (
                <div className="mt-0.5 ml-3.5 space-y-0.5 border-l border-border/70 pl-1.5">
                  {[...schemas.entries()].map(([schema, list]) => {
                    const key = `${ds.id}/${schema}`
                    const schemaOpen = !closed.has(key) || !!q
                    return (
                      <div key={schema}>
                        <button
                          type="button"
                          onClick={() => toggle(key)}
                          className="flex w-full items-center gap-1.5 rounded-md py-1 pr-2 pl-1 text-left text-xs font-medium text-muted-foreground hover:bg-muted/60 hover:text-foreground"
                        >
                          <ChevronRight
                            className={cn(
                              'size-3.5 transition-transform',
                              schemaOpen && 'rotate-90',
                            )}
                          />
                          <FolderTree className="size-3.5" />
                          {ds.options.schema_labels?.[schema] ? (
                            <span className="flex-1 truncate" title={schema}>
                              {ds.options.schema_labels[schema]}
                            </span>
                          ) : (
                            <span className="flex-1 truncate font-mono">{schema}</span>
                          )}
                          <span className="font-normal">{list.length}</span>
                        </button>
                        {schemaOpen ? (
                          <div className="mt-0.5 ml-[11px] space-y-0.5 border-l border-border/70 pl-1.5">
                            {list.map((t) => {
                              const active = t.id === table
                              return (
                                <Link
                                  key={t.id}
                                  href={`/data/${ds.id}/${t.id}`}
                                  className={cn(
                                    'relative flex items-center gap-2.5 rounded-xl px-2.5 py-1.5 transition-colors',
                                    active ? 'bg-muted' : 'hover:bg-muted/60',
                                  )}
                                >
                                  {/* The current table: its stretch of the line turns green. */}
                                  {active ? (
                                    <span className="absolute inset-y-1.5 -left-[8px] w-[3px] rounded-full bg-primary" />
                                  ) : null}
                                  <TableGlyph table={t} />
                                  <span className="min-w-0 flex-1">
                                    <span
                                      className={cn(
                                        'block truncate text-sm',
                                        active && 'font-semibold',
                                        t.visibility !== 'normal' && 'text-muted-foreground',
                                      )}
                                    >
                                      {t.label}
                                    </span>
                                    <span className="block truncate font-mono text-[11px] text-muted-foreground">
                                      {t.name}
                                    </span>
                                  </span>
                                  {t.visibility === 'hidden' ? (
                                    <EyeOff className="size-3.5 shrink-0 text-muted-foreground" />
                                  ) : null}
                                  {t.visibility === 'technical' ? (
                                    <Wrench className="size-3.5 shrink-0 text-muted-foreground" />
                                  ) : null}
                                </Link>
                              )
                            })}
                          </div>
                        ) : null}
                      </div>
                    )
                  })}
                  {own.length === 0 && !loading ? (
                    <p className="py-2 pl-2 text-xs text-muted-foreground">
                      {$t('Aucune table synchronisée.')}
                    </p>
                  ) : null}
                </div>
              ) : null}
            </div>
          )
        })}
      </div>
    </Pane>
  )
}

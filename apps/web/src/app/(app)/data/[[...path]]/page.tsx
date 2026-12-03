'use client'

import type { ColumnPatch } from '@eodia/contracts'
import {
  ArrowUpRight,
  Database,
  Loader2,
  Lock,
  PanelRightOpen,
  TableProperties,
  X,
} from 'lucide-react'
import Link from 'next/link'
import { usePathname, useSearchParams } from 'next/navigation'
import { Suspense, use, useCallback, useEffect, useState } from 'react'
import {
  CatalogName,
  ENGINE_NAMES,
  EngineBadge,
  SyncDot,
  syncSummary,
} from '@/components/app/data/source-look'
import { SourceSettings } from '@/components/app/data/source-settings'
import { SourcesOverview } from '@/components/app/data/sources-overview'
import { TablePreview } from '@/components/app/data/table-preview'
import { SourceViews, VIEW_ENGINES } from '@/components/app/data/views'
import { Chip } from '@/components/app/look'
import { ColumnList } from '@/components/app/structure/column-list'
import { ColumnPanel } from '@/components/app/structure/column-panel'
import { RelationsDiagram } from '@/components/app/structure/relations'
import { TableEditor } from '@/components/app/structure/table-editor'
import { TableGlyph } from '@/components/app/structure/tree'
import { usePatchColumn, usePatchTable } from '@/components/app/structure/use-metadata'
import { Button } from '@/components/ui/button'
import { Pane } from '@/components/ui/pane'
import { TabRow } from '@/components/ui/tab-row'
import { formatCount } from '@/lib/format'
import { $t, $tp } from '@/lib/i18n'
import { useDatasources, useMe, useTable, useTables } from '@/lib/queries'
import { useRouter } from '@/lib/router'
import { useCrumbs } from '@/lib/store'
import { cn } from '@/lib/utils'

type Tab = 'tables' | 'relations' | 'views' | 'connection'

const DOCS_KEY = 'eodia:data:docs'

/** Whether a table's documentation pane is open, remembered in the browser (open at first). */
function useDocsOpen(): [boolean, (open: boolean) => void] {
  const [open, setOpen] = useState(true)
  useEffect(() => {
    try {
      if (localStorage.getItem(DOCS_KEY) === 'closed') setOpen(false)
    } catch {
      // Storage unavailable: the pane opens each visit.
    }
  }, [])
  const set = useCallback((next: boolean) => {
    setOpen(next)
    try {
      localStorage.setItem(DOCS_KEY, next ? 'open' : 'closed')
    } catch {
      // Not remembered.
    }
  }, [])
  return [open, set]
}

/**
 * A data source, all in one place: its tables — each one with its columns, described for the
 * builder and the assistant —, the relations between them, and its connection.
 */
function SourceWorkspace({ segments }: { segments: string[] }) {
  const router = useRouter()
  const pathname = usePathname()
  const params = useSearchParams()
  const { data: me } = useMe()
  const canDescribe = !!me?.can.manage_metadata
  const canManage = !!me?.can.manage_sources
  // The dialog is the layout's, opened by `?new=1`, as « Nouveau › Source de données » does.
  const openAdd = () => router.replace(`${pathname}?new=1`, { scroll: false })
  const { data: sources = [], isLoading: loadingSources } = useDatasources()
  const { data: allTables = [] } = useTables()
  const [dsParam, tableId = null] = segments
  // Arriving on `/data`, no source is chosen: they are all shown, as folders.
  const datasourceId = dsParam ?? null
  const source = sources.find((s) => s.id === datasourceId)
  // A source shared with this space is described in its own: here, its metadata is read.
  const readOnly = !canDescribe || !!source?.shared
  const { data: table, error: tableError } = useTable(tableId)
  const { data: sourceTables = [] } = useTables(datasourceId ?? undefined, true)
  const asked = params.get('tab')
  // One schema of the source (`?schema=`).
  const schemaShown = params.get('schema')
  // Opened by its catalog (`/data?catalog=…&schema=…`, as a host application links to its own).
  const catalogAsked = datasourceId ? null : params.get('catalog')
  const byCatalog = catalogAsked ? sources.find((s) => s.catalog === catalogAsked) : undefined
  useEffect(() => {
    if (byCatalog)
      router.replace(
        `/data/${byCatalog.id}${schemaShown ? `?schema=${encodeURIComponent(schemaShown)}` : ''}`,
      )
  }, [byCatalog, schemaShown, router])
  // A table shows its rows, its documentation beside them (`?tab=data` links from before land here).
  const tab: Tab = tableId
    ? 'tables'
    : asked === 'relations' || asked === 'connection' || asked === 'views'
      ? asked
      : 'tables'
  const [docsOpen, setDocsOpen] = useDocsOpen()
  const [column, setColumn] = useState<string | null>(null)
  const patchTable = usePatchTable(tableId ?? '')
  const patchColumnRaw = usePatchColumn(tableId ?? '')
  const patchColumn = useCallback(
    (id: string, patch: ColumnPatch) => patchColumnRaw(id, patch).catch(() => undefined),
    [patchColumnRaw],
  )

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new table closes the column panel
  useEffect(() => setColumn(null), [tableId])
  useCrumbs([
    { label: $t('Sources de données'), href: '/data' },
    ...(source ? [{ label: source.name, href: `/data/${source.id}` }] : []),
    ...(table && tableId ? [{ label: table.label }] : []),
  ])

  const setTab = (t: Tab) =>
    router.replace(t === 'tables' ? pathname : `${pathname}?tab=${t}`, { scroll: false })
  const selected = table?.columns.find((c) => c.id === column) ?? null
  const ownTables = allTables.filter(
    (t) => t.datasource === datasourceId && (!schemaShown || t.schema === schemaShown),
  )

  return (
    <div className="flex h-full min-w-0 flex-1">
      {catalogAsked ? (
        <section className="min-w-0 flex-1">
          {loadingSources || byCatalog ? (
            <Loader2 className="m-10 size-5 animate-spin text-muted-foreground" />
          ) : (
            <div className="m-auto mt-24 max-w-sm space-y-3 text-center">
              <Database className="mx-auto size-8 text-muted-foreground" />
              <p className="text-sm text-muted-foreground">
                {$t(
                  'Cette source n’est pas accessible ici : vous n’y avez pas accès, ou l’application qui la tient ne répond pas.',
                )}
              </p>
            </div>
          )}
        </section>
      ) : !datasourceId ? (
        <section className="min-w-0 flex-1 overflow-y-auto">
          <SourcesOverview
            sources={sources}
            tables={allTables}
            loading={loadingSources}
            onAdd={canManage ? openAdd : undefined}
          />
        </section>
      ) : (
        <section className="flex min-w-0 flex-1 flex-col">
          {tableId ? (
            <div className="flex h-12 shrink-0 items-center gap-3 border-b px-6">
              {table ? <TableGlyph table={table} className="size-7 rounded-lg" /> : null}
              <span className="truncate text-[15px] font-semibold">{table?.label ?? '…'}</span>
              {table?.row_count != null ? (
                <span className="shrink-0 font-mono text-xs text-muted-foreground">
                  {$tp(table.row_count, '≈ {n} ligne', '≈ {n} lignes', {
                    n: formatCount(table.row_count),
                  })}
                </span>
              ) : null}
              <span className="flex-1" />
              {readOnly ? (
                <Chip color="amber" className="gap-1">
                  <Lock className="size-3" /> {$t('Lecture seule')}
                </Chip>
              ) : null}
              {!docsOpen ? (
                <Button variant="outline" size="sm" onClick={() => setDocsOpen(true)}>
                  <PanelRightOpen /> {$t('Documentation')}
                </Button>
              ) : null}
            </div>
          ) : (
            <TabRow className="h-12 shrink-0 items-center gap-6 border-b px-6 text-[15px]">
              {(
                [
                  'tables',
                  'relations',
                  ...(source && VIEW_ENGINES.has(source.engine) && canManage && !source.shared
                    ? (['views'] as const)
                    : []),
                  'connection',
                ] as const
              ).map((t) => (
                <button
                  key={t}
                  type="button"
                  onClick={() => setTab(t)}
                  className={cn(
                    'relative py-3',
                    tab === t
                      ? 'font-semibold after:absolute after:inset-x-0 after:-bottom-px after:h-0.5 after:bg-primary'
                      : 'text-muted-foreground hover:text-foreground',
                  )}
                >
                  {t === 'tables'
                    ? $t('Tables')
                    : t === 'relations'
                      ? $t('Relations')
                      : t === 'views'
                        ? $t('Vues')
                        : $t('Connexion')}
                </button>
              ))}
              <span className="flex-1" />
              {readOnly ? (
                <Chip color="amber" className="gap-1">
                  <Lock className="size-3" /> {$t('Lecture seule')}
                </Chip>
              ) : null}
            </TabRow>
          )}

          {tab === 'views' && source ? (
            <div className="min-h-0 flex-1 overflow-y-auto">
              <SourceViews source={source} />
            </div>
          ) : tab === 'connection' ? (
            <div className="min-h-0 flex-1 overflow-y-auto">
              {datasourceId ? (
                <SourceSettings id={datasourceId} />
              ) : (
                <p className="m-10 text-center text-sm text-muted-foreground">
                  {$t('Aucune source.')}
                </p>
              )}
            </div>
          ) : tab === 'relations' ? (
            <div className="min-h-0 flex-1">
              {datasourceId ? (
                <RelationsDiagram datasource={datasourceId} current={tableId} readOnly={readOnly} />
              ) : (
                <p className="m-10 text-center text-sm text-muted-foreground">
                  {$t('Aucune source.')}
                </p>
              )}
            </div>
          ) : tableId ? (
            <div className="flex min-h-0 flex-1 flex-col px-4 pt-3 pb-2">
              {tableError ? (
                <p className="m-2 rounded-lg bg-destructive/10 p-3 text-sm text-destructive">
                  {(tableError as Error).message}
                </p>
              ) : !table ? (
                <Loader2 className="mx-auto mt-16 size-5 animate-spin text-muted-foreground" />
              ) : (
                <TablePreview table={table} fill />
              )}
            </div>
          ) : (
            <div className="min-h-0 flex-1 overflow-y-auto">
              {source ? (
                <div className="space-y-6 px-6 py-6">
                  <div className="flex items-start gap-4">
                    <EngineBadge engine={source.engine} size="lg" />
                    <div className="min-w-0 flex-1">
                      <h1 className="text-2xl font-semibold tracking-tight">{source.name}</h1>
                      <div className="mt-1 flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
                        <CatalogName catalog={source.catalog} suffix={`.${$t('schéma.table')}`} />
                        <span>·</span>
                        <span>{ENGINE_NAMES[source.engine]}</span>
                        {source.shared ? (
                          <>
                            <span>·</span>
                            <span className="inline-flex items-center gap-1 rounded-full bg-sky-50 px-2 py-0.5 text-xs text-sky-700 dark:bg-sky-950 dark:text-sky-300">
                              {$t('Partagée par « {name} »', { name: source.workspace.name })}
                            </span>
                          </>
                        ) : null}
                        <span>·</span>
                        <span className="inline-flex items-center gap-1.5">
                          <SyncDot status={source.sync.status} /> {syncSummary(source)}
                        </span>
                      </div>
                      {source.description ? (
                        <p className="mt-2 text-sm">{source.description}</p>
                      ) : null}
                    </div>
                    <Button variant="outline" size="sm" onClick={() => setTab('connection')}>
                      <Database /> {$t('Connexion')}
                    </Button>
                  </div>
                  <div className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                    {$t('Tables')} <span className="ml-1 font-normal">{ownTables.length}</span>
                    {schemaShown ? (
                      <span className="ml-2 font-mono font-normal normal-case">{schemaShown}</span>
                    ) : null}
                  </div>
                  <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
                    {ownTables.map((t) => (
                      <Link
                        key={t.id}
                        href={`/data/${source.id}/${t.id}`}
                        className="group flex items-start gap-3 rounded-xl border p-4 transition-colors hover:border-primary/40 hover:bg-muted/40"
                      >
                        <TableGlyph table={t} className="size-9 rounded-xl" />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1 font-semibold">
                            <span className="truncate">{t.label}</span>
                            <ArrowUpRight className="ml-auto size-4 shrink-0 text-muted-foreground opacity-0 group-hover:opacity-100" />
                          </div>
                          <div className="truncate font-mono text-xs text-muted-foreground">
                            {t.schema}.{t.name}
                          </div>
                          <div className="mt-1 line-clamp-2 text-sm text-muted-foreground">
                            {t.description || t.native_comment || $t('Sans description')}
                          </div>
                          {t.row_count != null ? (
                            <div className="mt-2 font-mono text-[11px] text-muted-foreground">
                              {$tp(t.row_count, '≈ {n} ligne', '≈ {n} lignes', {
                                n: formatCount(t.row_count),
                              })}
                            </div>
                          ) : null}
                        </div>
                      </Link>
                    ))}
                  </div>
                </div>
              ) : loadingSources ? (
                <Loader2 className="mx-auto mt-16 size-5 animate-spin text-muted-foreground" />
              ) : (
                <div className="m-auto mt-24 max-w-sm space-y-3 text-center">
                  <TableProperties className="mx-auto size-8 text-muted-foreground" />
                  <p className="text-sm text-muted-foreground">
                    {$t('Aucune source connectée : ajoutez-en une pour décrire ses tables.')}
                  </p>
                  {canManage ? (
                    <Button size="sm" onClick={openAdd}>
                      {$t('Ajouter une source')}
                    </Button>
                  ) : null}
                </div>
              )}
            </div>
          )}
        </section>
      )}

      {tableId && table && docsOpen ? (
        <Pane
          as="aside"
          id="data.docs"
          side="right"
          defaultSize={460}
          min={320}
          max={960}
          className="flex flex-col border-l"
        >
          {selected ? (
            <ColumnPanel
              column={selected}
              tables={sourceTables}
              readOnly={readOnly}
              onClose={() => setColumn(null)}
              onPatch={patchColumn}
            />
          ) : (
            <>
              <div className="flex h-12 shrink-0 items-center gap-2 border-b pr-3 pl-5">
                <span className="text-[15px] font-semibold">{$t('Documentation')}</span>
                <span className="flex-1" />
                <Button
                  variant="ghost"
                  size="icon-sm"
                  onClick={() => setDocsOpen(false)}
                  aria-label={$t('Fermer le volet')}
                  title={$t('Fermer le volet')}
                >
                  <X />
                </Button>
              </div>
              <div className="min-h-0 flex-1 space-y-6 overflow-y-auto p-5">
                <TableEditor
                  table={table}
                  source={source}
                  readOnly={readOnly}
                  aiEnabled={!!me?.ai_enabled}
                  onPatch={patchTable}
                />
                <div className="space-y-3">
                  <div className="px-1">
                    <span className="text-xs font-semibold tracking-wide text-muted-foreground uppercase">
                      {$t('Colonnes')}{' '}
                      <span className="ml-1 font-normal">
                        {table.columns.filter((c) => c.status === 'active').length}
                      </span>
                    </span>
                    <p className="mt-0.5 text-xs text-muted-foreground">
                      {$t('Cliquez une colonne pour sa description, son format et ses valeurs.')}
                    </p>
                  </div>
                  <ColumnList
                    columns={table.columns}
                    tables={sourceTables}
                    selected={column}
                    readOnly={readOnly}
                    onSelect={setColumn}
                    onPatch={(id, p) => void patchColumn(id, p)}
                  />
                </div>
              </div>
            </>
          )}
        </Pane>
      ) : null}
    </div>
  )
}

export default function SourcePage({ params }: { params: Promise<{ path?: string[] }> }) {
  const { path } = use(params)
  return (
    <Suspense fallback={<Loader2 className="m-10 size-5 animate-spin text-muted-foreground" />}>
      <SourceWorkspace segments={path ?? []} />
    </Suspense>
  )
}

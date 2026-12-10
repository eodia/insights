'use client'

import type { MapLayer } from '@eodia/contracts'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import {
  Braces,
  Check,
  Copy,
  Download,
  FileUp,
  Layers,
  Map as MapIcon,
  Plus,
  Trash2,
  X,
} from 'lucide-react'
import { useDeferredValue, useEffect, useMemo, useRef, useState } from 'react'
import { toast } from 'sonner'
import { fail, Notice, PageHeader, Spinner } from '@/components/app/admin/common'
import { ConfirmDialog } from '@/components/app/dialogs'
import { Button } from '@/components/ui/button'
import { Choice } from '@/components/ui/choice'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Segmented } from '@/components/ui/segmented'
import { Textarea } from '@/components/ui/textarea'
import { api } from '@/lib/api'
import { type AreaFeature, fold, forgetLayer, loadAreas, loadLayer } from '@/lib/geo'
import { $t, $tp } from '@/lib/i18n'
import { PALETTES } from '@/lib/palettes'
import { keys, useMapLayers } from '@/lib/queries'
import { cn } from '@/lib/utils'

type Source = MapLayer['source']
type Ring = [number, number][]
type Polygon = Ring[]
type MultiPolygon = Polygon[]

interface ZoneDraft {
  readonly key: number
  name: string
  code: string
  aliases: string
  /** Département codes, as typed: « 29, 35, 22 ». */
  departements: string
}

interface Draft {
  name: string
  source: Source
  zones: ZoneDraft[]
  /** The contours imported, one per zone, by the zone's key. */
  imported: Map<number, MultiPolygon>
}

interface Feature {
  readonly type: 'Feature'
  readonly properties: { readonly id: string }
  readonly geometry: { readonly type: 'MultiPolygon'; readonly coordinates: MultiPolygon }
}

let nextKey = 1
const zone = (z: Partial<ZoneDraft> = {}): ZoneDraft => ({
  key: nextKey++,
  name: '',
  code: '',
  aliases: '',
  departements: '',
  ...z,
})

const NEW: () => Draft = () => ({
  name: '',
  source: 'geojson',
  zones: [],
  imported: new Map(),
})

const list = (s: string) =>
  s
    .split(/[,;\s]+/)
    .map((x) => x.trim())
    .filter(Boolean)

/** « 1 » is the Ain, « 2a » Corse-du-Sud: the codes as the contours name them. */
const deptCode = (s: string) => {
  const up = s.toUpperCase()
  return /^\d$/.test(up) ? `0${up}` : up
}

const round = (m: MultiPolygon): MultiPolygon =>
  m.map((poly) =>
    poly.map((ring) =>
      ring.map(
        ([x, y]) => [Math.round(x * 1e5) / 1e5, Math.round(y * 1e5) / 1e5] as [number, number],
      ),
    ),
  )

const asMulti = (g: { type: string; coordinates: unknown }): MultiPolygon =>
  g.type === 'Polygon' ? [g.coordinates as Polygon] : (g.coordinates as MultiPolygon)

/** A zone's identifier: its code, or its name folded — what the contours are tied to. */
function zoneIds(zones: readonly ZoneDraft[]): Map<number, string> {
  const ids = new Map<number, string>()
  const taken = new Set<string>()
  for (const z of zones) {
    const base =
      fold(z.code || z.name)
        .replace(/[^a-z0-9]+/g, '-')
        .replace(/^-|-$/g, '') || 'zone'
    let id = base
    for (let i = 2; taken.has(id); i++) id = `${base}-${i}`
    taken.add(id)
    ids.set(z.key, id)
  }
  return ids
}

/** The contours of every zone: its départements merged into one, or its imported outline. */
async function contours(draft: Draft): Promise<Map<number, MultiPolygon>> {
  if (draft.source === 'geojson') return draft.imported
  const [{ features }, mod] = await Promise.all([
    loadAreas('fr-departements'),
    import('polygon-clipping'),
  ])
  const { union } = (mod as unknown as { default?: typeof mod }).default ?? mod
  const byCode = new Map(features.map((f) => [f.properties.id, f]))
  const out = new Map<number, MultiPolygon>()
  for (const z of draft.zones) {
    const shapes = list(z.departements)
      .map((c) => byCode.get(deptCode(c)))
      .filter((f): f is AreaFeature => !!f)
      .map((f) => asMulti(f.geometry))
    if (!shapes.length) continue
    const [first, ...rest] = shapes
    out.set(z.key, round(union(first as MultiPolygon, ...(rest as MultiPolygon[]))))
  }
  return out
}

// ── The preview ─────────────────────────────────────────────────────────────

/** A plain drawing of the zones, to see the division before any map uses it. */
function Preview({ shapes, zones }: { shapes: Map<number, MultiPolygon>; zones: ZoneDraft[] }) {
  const drawn = zones.filter((z) => shapes.has(z.key))
  const view = useMemo(() => {
    let [x0, y0, x1, y1] = [180, 90, -180, -90]
    for (const m of shapes.values())
      for (const p of m)
        for (const [x, y] of p[0] ?? []) {
          x0 = Math.min(x0, x)
          x1 = Math.max(x1, x)
          y0 = Math.min(y0, y)
          y1 = Math.max(y1, y)
        }
    return { x0, y0, x1, y1, k: Math.cos((((y0 + y1) / 2) * Math.PI) / 180) }
  }, [shapes])
  if (!drawn.length) return null
  const { x0, y0, x1, y1, k } = view
  const w = (x1 - x0) * k
  const h = y1 - y0
  const palette = PALETTES.eodia.light
  // Beyond the palette, hues spread by the golden angle: no two neighbours alike.
  const color = (i: number) => palette[i] ?? `hsl(${(i * 137.5) % 360} 55% 55%)`
  const path = (m: MultiPolygon) =>
    m
      .map((p) =>
        p
          .map(
            (r) =>
              `M${r.map(([x, y]) => `${((x - x0) * k).toFixed(3)},${(y1 - y).toFixed(3)}`).join('L')}Z`,
          )
          .join(''),
      )
      .join('')
  return (
    <div className="rounded-lg border bg-muted/30 p-3">
      <svg
        viewBox={`0 0 ${w} ${h}`}
        className="mx-auto block max-h-80 w-full"
        role="img"
        aria-label={$t('Aperçu du découpage')}
      >
        {drawn.map((z, i) => (
          <path
            key={z.key}
            d={path(shapes.get(z.key) ?? [])}
            fill={color(i)}
            fillOpacity={0.75}
            fillRule="evenodd"
            stroke="white"
            strokeWidth={Math.max(w, h) / 400}
          >
            <title>{z.name}</title>
          </path>
        ))}
      </svg>
      <ul className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
        {drawn.map((z, i) => (
          <li key={z.key} className="flex items-center gap-1.5">
            <span className="size-2.5 rounded-sm" style={{ background: color(i) }} />
            {z.name || $t('Sans nom')}
          </li>
        ))}
      </ul>
    </div>
  )
}

// ── The import ──────────────────────────────────────────────────────────────

interface Imported {
  readonly features: readonly {
    readonly properties: Record<string, unknown>
    readonly geometry: { type: string; coordinates: unknown }
  }[]
  readonly props: readonly string[]
}

function readGeoJson(text: string): Imported {
  const json = JSON.parse(text) as {
    type?: string
    features?: Imported['features']
    geometry?: unknown
  }
  const all =
    json.type === 'FeatureCollection' ? (json.features ?? []) : json.geometry ? [json as never] : []
  const features = all.filter(
    (f) => f?.geometry && (f.geometry.type === 'Polygon' || f.geometry.type === 'MultiPolygon'),
  )
  const props = new Set<string>()
  for (const f of features.slice(0, 50))
    for (const [k, v] of Object.entries(f.properties ?? {}))
      if (typeof v === 'string' || typeof v === 'number') props.add(k)
  return { features, props: [...props] }
}

/** Zones from the features: one per value of the property naming them, its pieces together. */
function zonesFrom(file: Imported, nameProp: string, codeProp: string | null) {
  const byName = new Map<string, { zone: ZoneDraft; shape: MultiPolygon }>()
  for (const f of file.features) {
    const name = String(f.properties?.[nameProp] ?? '').trim()
    if (!name) continue
    const had = byName.get(name)
    const shape = asMulti(f.geometry)
    if (had) had.shape.push(...shape)
    else {
      const code = codeProp ? String(f.properties?.[codeProp] ?? '').trim() : ''
      const joined = (v: unknown) =>
        Array.isArray(v) ? v.join(', ') : typeof v === 'string' ? v : ''
      byName.set(name, {
        zone: zone({
          name,
          code,
          aliases: joined(f.properties?.aliases),
          departements: joined(f.properties?.departements),
        }),
        shape: [...shape],
      })
    }
  }
  const zones = [...byName.values()]
  return {
    zones: zones.map((z) => z.zone),
    imported: new Map(zones.map((z) => [z.zone.key, round(z.shape)])),
  }
}

function GeoJsonImport({ onZones }: { onZones: (d: Pick<Draft, 'zones' | 'imported'>) => void }) {
  const input = useRef<HTMLInputElement>(null)
  const [text, setText] = useState('')
  const [fileName, setFileName] = useState<string | null>(null)
  const [nameProp, setNameProp] = useState<string | null>(null)
  const [codeProp, setCodeProp] = useState<string | null>(null)
  const NONE = '∅'
  const typed = useDeferredValue(text)
  const read = useMemo((): Imported | 'unreadable' | 'empty' | null => {
    if (!typed.trim()) return null
    try {
      const r = readGeoJson(typed)
      return r.features.length ? r : 'empty'
    } catch {
      return 'unreadable'
    }
  }, [typed])
  const file = typeof read === 'object' ? read : null

  // The properties guessed anew as another GeoJSON comes in.
  const props = file?.props.join('\u0000') ?? ''
  useEffect(() => {
    const list = props ? props.split('\u0000') : []
    const guess = list.find((p) => /^(nom|name|libelle|label)/i.test(p)) ?? list[0] ?? null
    setNameProp(guess)
    setCodeProp(list.find((p) => /^(code|insee)/i.test(p) && p !== guess) ?? null)
  }, [props])

  useEffect(() => {
    if (file && nameProp && file.props.includes(nameProp))
      onZones(zonesFrom(file, nameProp, codeProp))
  }, [file, nameProp, codeProp, onZones])

  return (
    <div className="space-y-3 rounded-lg border border-dashed p-4">
      <input
        ref={input}
        type="file"
        accept=".json,.geojson,application/geo+json,application/json"
        className="hidden"
        onChange={async (e) => {
          const f = e.target.files?.[0]
          e.target.value = ''
          if (!f) return
          setFileName(f.name)
          setText(await f.text())
        }}
      />
      <div className="flex flex-wrap items-center gap-2">
        <Button type="button" variant="outline" size="sm" onClick={() => input.current?.click()}>
          <FileUp />
          {$t('Choisir un fichier GeoJSON')}
        </Button>
        <span className="text-xs text-muted-foreground">{$t('ou collez-le ci-dessous')}</span>
        {text ? (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="ml-auto"
            onClick={() => {
              setText('')
              setFileName(null)
            }}
          >
            <X />
            {$t('Effacer')}
          </Button>
        ) : null}
      </div>
      <Textarea
        value={text}
        onChange={(e) => {
          setText(e.target.value)
          setFileName(null)
        }}
        spellCheck={false}
        rows={6}
        placeholder={
          '{ "type": "FeatureCollection", "features": [\n  { "type": "Feature", "properties": { "name": "Loire Bretagne", "code": "LB" },\n    "geometry": { "type": "Polygon", "coordinates": [ … ] } }\n] }'
        }
        aria-label={$t('GeoJSON')}
        className="max-h-64 font-mono text-[11px] leading-snug"
      />
      {read === 'unreadable' ? (
        <p className="text-xs text-destructive">{$t('Ce texte n’est pas un GeoJSON lisible.')}</p>
      ) : read === 'empty' ? (
        <p className="text-xs text-destructive">
          {$t('Ce GeoJSON ne contient aucun contour (Polygon ou MultiPolygon).')}
        </p>
      ) : file ? (
        <>
          <p className="text-xs text-muted-foreground">
            {fileName
              ? $tp(file.features.length, '{name} : {count} contour', '{name} : {count} contours', {
                  name: fileName,
                })
              : $tp(file.features.length, '{count} contour', '{count} contours')}
          </p>
          <div className="grid gap-3 sm:grid-cols-2">
            <div className="space-y-1.5">
              <Label className="text-xs text-muted-foreground">
                {$t('Propriété donnant le nom')}
              </Label>
              <Choice
                value={nameProp}
                onValueChange={setNameProp}
                options={file.props.map((p) => ({ value: p, label: p }))}
                aria-label={$t('Propriété donnant le nom')}
                className="w-full"
              />
            </div>
            <div className="space-y-1.5">
              <Label className="text-xs text-muted-foreground">
                {$t('Propriété donnant le code')}
              </Label>
              <Choice
                value={codeProp ?? NONE}
                onValueChange={(v) => setCodeProp(v === NONE ? null : v)}
                options={[
                  { value: NONE, label: $t('Aucune') },
                  ...file.props.map((p) => ({ value: p, label: p })),
                ]}
                aria-label={$t('Propriété donnant le code')}
                className="w-full"
              />
            </div>
          </div>
        </>
      ) : (
        <p className="text-xs text-muted-foreground">
          {$t(
            'Un FeatureCollection en longitude et latitude (WGS 84), chaque contour portant le nom de sa zone. Les contours de même nom sont réunis.',
          )}
        </p>
      )}
    </div>
  )
}

// ── The GeoJSON, as it is ───────────────────────────────────────────────────

/** The division as a plain GeoJSON — what the import and the API read back as it is. */
function asGeoJson(zones: readonly ZoneDraft[], shapes: Map<number, MultiPolygon>): string {
  const features = zones.flatMap((z) => {
    const shape = shapes.get(z.key)
    if (!shape || !z.name.trim()) return []
    const aliases = z.aliases
      .split(/[,;]/)
      .map((a) => a.trim())
      .filter(Boolean)
    const departements = list(z.departements).map(deptCode)
    const properties = {
      name: z.name.trim(),
      ...(z.code.trim() ? { code: z.code.trim() } : {}),
      ...(aliases.length ? { aliases } : {}),
      ...(departements.length ? { departements } : {}),
    }
    return [
      JSON.stringify({
        type: 'Feature',
        properties,
        geometry: { type: 'MultiPolygon', coordinates: shape },
      }),
    ]
  })
  return `{"type":"FeatureCollection","features":[\n${features.join(',\n')}\n]}\n`
}

function RawGeoJson({
  open,
  onOpenChange,
  text,
  name,
  id,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  text: string
  name: string
  id: string | null
}) {
  const kb = Math.max(1, Math.round(new Blob([text]).size / 1024))
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>{$t('GeoJSON du découpage')}</DialogTitle>
          <DialogDescription>
            {$t(
              'Une zone par contour, avec son nom, son code, ses autres noms et ses départements : collez-le dans un autre découpage ou envoyez-le à l’API.',
            )}
          </DialogDescription>
        </DialogHeader>
        <Textarea
          readOnly
          value={text}
          spellCheck={false}
          onFocus={(e) => e.currentTarget.select()}
          aria-label={$t('GeoJSON')}
          className="h-80 resize-none font-mono text-[11px] leading-snug"
        />
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            size="sm"
            onClick={() =>
              navigator.clipboard
                .writeText(text)
                .then(() => toast.success($t('GeoJSON copié')))
                .catch(fail)
            }
          >
            <Copy />
            {$t('Copier')}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => {
              const url = URL.createObjectURL(new Blob([text], { type: 'application/geo+json' }))
              const a = document.createElement('a')
              a.href = url
              a.download = `${fold(name || 'decoupage').replace(/[^a-z0-9]+/g, '-') || 'decoupage'}.geojson`
              a.click()
              URL.revokeObjectURL(url)
            }}
          >
            <Download />
            {$t('Télécharger')}
          </Button>
          <span className="text-xs text-muted-foreground">{$t('{size} Ko', { size: kb })}</span>
          {id ? (
            <code className="ml-auto truncate rounded bg-muted px-1.5 py-0.5 text-[11px] text-muted-foreground">
              GET /api/v1/map-layers/{id}/geojson
            </code>
          ) : null}
        </div>
      </DialogContent>
    </Dialog>
  )
}

// ── The zones ───────────────────────────────────────────────────────────────

function ZoneRows({
  draft,
  setZones,
  known,
}: {
  draft: Draft
  setZones: (zones: ZoneDraft[]) => void
  known: ReadonlySet<string> | null
}) {
  const byDept = draft.source === 'departements'
  const edit = (key: number, patch: Partial<ZoneDraft>) =>
    setZones(draft.zones.map((z) => (z.key === key ? { ...z, ...patch } : z)))
  return (
    <div className="space-y-2">
      <div className="grid grid-cols-[1.4fr_0.6fr_2fr_auto] gap-2 text-[11px] text-muted-foreground">
        <span>{$t('Zone')}</span>
        <span>{$t('Code')}</span>
        <span>{byDept ? $t('Départements (codes)') : $t('Autres noms dans les données')}</span>
        <span className="w-8" />
      </div>
      {draft.zones.map((z) => {
        const unknown =
          byDept && known ? list(z.departements).filter((c) => !known.has(deptCode(c))) : []
        return (
          <div key={z.key} className="grid grid-cols-[1.4fr_0.6fr_2fr_auto] items-start gap-2">
            <Input
              value={z.name}
              maxLength={120}
              placeholder={$t('Loire Bretagne')}
              onChange={(e) => edit(z.key, { name: e.target.value })}
              aria-label={$t('Nom de la zone')}
            />
            <Input
              value={z.code}
              maxLength={40}
              placeholder="LB"
              onChange={(e) => edit(z.key, { code: e.target.value })}
              aria-label={$t('Code de la zone')}
            />
            <div>
              <Textarea
                rows={2}
                value={byDept ? z.departements : z.aliases}
                placeholder={byDept ? '22, 29, 35, 44, 49, 56' : $t('Bretagne, Pays de la Loire')}
                onChange={(e) =>
                  edit(
                    z.key,
                    byDept ? { departements: e.target.value } : { aliases: e.target.value },
                  )
                }
                aria-label={byDept ? $t('Départements de la zone') : $t('Autres noms')}
                className={cn(
                  'min-h-0 resize-none font-mono text-[13px]',
                  unknown.length && 'border-destructive',
                )}
              />
              {unknown.length ? (
                <p className="mt-1 text-[11px] text-destructive">
                  {$t('Sans contour : {codes}', { codes: unknown.join(', ') })}
                </p>
              ) : null}
            </div>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={$t('Retirer la zone')}
              onClick={() => setZones(draft.zones.filter((x) => x.key !== z.key))}
            >
              <X />
            </Button>
          </div>
        )
      })}
      {byDept ? (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          onClick={() => setZones([...draft.zones, zone()])}
        >
          <Plus />
          {$t('Ajouter une zone')}
        </Button>
      ) : null}
    </div>
  )
}

/** The départements given twice, and those of France given none. */
function coverage(zones: readonly ZoneDraft[], known: ReadonlySet<string> | null) {
  const seen = new Map<string, number>()
  for (const z of zones)
    for (const c of list(z.departements)) {
      const code = deptCode(c)
      seen.set(code, (seen.get(code) ?? 0) + 1)
    }
  const twice = [...seen].filter(([, n]) => n > 1).map(([c]) => c)
  const missing = known && seen.size ? [...known].filter((c) => !seen.has(c)) : []
  return { twice, missing }
}

// ── The screen ──────────────────────────────────────────────────────────────

export function MapsScreen() {
  const qc = useQueryClient()
  const { data: layers, isLoading } = useMapLayers()
  const [selected, setSelected] = useState<string | null>(null)
  const [draft, setDraft] = useState<Draft>(NEW)
  const [shapes, setShapes] = useState<Map<number, MultiPolygon>>(new Map())
  const [known, setKnown] = useState<ReadonlySet<string> | null>(null)
  const [removing, setRemoving] = useState(false)
  const [raw, setRaw] = useState(false)
  const current = layers?.find((l) => l.id === selected)

  useEffect(() => {
    loadAreas('fr-departements')
      .then((a) => setKnown(new Set(a.features.map((f) => f.properties.id))))
      .catch(() => setKnown(null))
  }, [])

  // The layer chosen, read back: its zones, and the contours of those imported.
  useEffect(() => {
    if (!current) {
      setDraft(NEW())
      return
    }
    let gone = false
    const zones = current.zones.map((z) =>
      zone({
        name: z.name,
        code: z.code ?? '',
        aliases: (z.aliases ?? []).join(', '),
        departements: (z.departements ?? []).join(', '),
      }),
    )
    const base = { name: current.name, source: current.source, zones, imported: new Map() }
    setDraft(base)
    if (current.source === 'geojson') {
      forgetLayer(current.id)
      loadLayer(current.id)
        .then(({ areas }) => {
          if (gone) return
          const byId = new Map(areas.features.map((f) => [f.properties.id, f]))
          const imported = new Map<number, MultiPolygon>()
          current.zones.forEach((z, i) => {
            const f = byId.get(z.id)
            const key = zones[i]?.key
            if (f && key !== undefined) imported.set(key, asMulti(f.geometry))
          })
          setDraft({ ...base, imported })
        })
        .catch(fail)
    }
    return () => {
      gone = true
    }
  }, [current])

  // The contours redrawn as the zones change — merged a moment after the typing stops.
  useEffect(() => {
    let gone = false
    const t = setTimeout(() => {
      contours(draft)
        .then((s) => {
          if (!gone) setShapes(s)
        })
        .catch(() => {})
    }, 300)
    return () => {
      gone = true
      clearTimeout(t)
    }
  }, [draft])

  const onZones = useMemo(
    () => (d: Pick<Draft, 'zones' | 'imported'>) => setDraft((prev) => ({ ...prev, ...d })),
    [],
  )

  const save = useMutation({
    mutationFn: async () => {
      const shapes = await contours(draft)
      const ids = zoneIds(draft.zones)
      const zones = draft.zones
        .filter((z) => z.name.trim())
        .map((z) => ({
          id: ids.get(z.key),
          name: z.name.trim(),
          code: z.code.trim() || undefined,
          aliases: z.aliases
            .split(/[,;]/)
            .map((a) => a.trim())
            .filter(Boolean),
          departements: list(z.departements).map(deptCode),
        }))
      const features: Feature[] = draft.zones.flatMap((z) => {
        const shape = shapes.get(z.key)
        const id = ids.get(z.key)
        return shape && id && z.name.trim()
          ? [
              {
                type: 'Feature',
                properties: { id },
                geometry: { type: 'MultiPolygon', coordinates: shape },
              },
            ]
          : []
      })
      const body = {
        name: draft.name.trim(),
        source: draft.source,
        zones,
        shape: { type: 'FeatureCollection', features },
      }
      return selected
        ? api.put<MapLayer>(`/v1/map-layers/${selected}`, body)
        : api.post<MapLayer>('/v1/map-layers', body)
    },
    onSuccess: (saved) => {
      forgetLayer(saved.id)
      void qc.invalidateQueries({ queryKey: keys.mapLayers })
      setSelected(saved.id)
      toast.success($t('Découpage enregistré'))
    },
    onError: fail,
  })

  if (isLoading) return <Spinner />
  const named = draft.zones.filter((z) => z.name.trim())
  const valid = draft.name.trim() !== '' && named.length > 0
  const { twice, missing } =
    draft.source === 'departements' ? coverage(draft.zones, known) : { twice: [], missing: [] }

  return (
    <div className="mx-auto max-w-6xl p-6">
      <PageHeader
        title={$t('Découpages de cartes')}
        description={$t(
          'Vos propres zones — caisses, secteurs, agences — pour colorer les cartes de l’espace. Les données par département, commune ou code postal s’y rangent d’elles-mêmes.',
        )}
      />
      <div className="grid gap-6 lg:grid-cols-[minmax(0,280px)_minmax(0,1fr)]">
        <div className="space-y-1">
          <Button
            variant="outline"
            size="sm"
            className="mb-2 w-full"
            onClick={() => {
              setSelected(null)
              setDraft(NEW())
            }}
          >
            <Plus />
            {$t('Nouveau découpage')}
          </Button>
          {(layers ?? []).map((l) => (
            <button
              key={l.id}
              type="button"
              onClick={() => setSelected(l.id)}
              className={cn(
                'flex w-full items-start gap-2 rounded-lg px-3 py-2 text-left transition-colors hover:bg-accent',
                l.id === selected && 'bg-accent',
              )}
            >
              {l.source === 'geojson' ? (
                <FileUp className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
              ) : (
                <Layers className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
              )}
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm font-medium">{l.name}</span>
                <span className="block truncate text-xs text-muted-foreground">
                  {$tp(l.zones.length, '{count} zone', '{count} zones')}
                </span>
              </span>
            </button>
          ))}
          {layers?.length === 0 ? (
            <p className="px-3 py-2 text-xs text-muted-foreground">
              {$t('Aucun découpage pour l’instant.')}
            </p>
          ) : null}
        </div>

        <form
          className="space-y-5 rounded-xl border bg-card p-5"
          onSubmit={(e) => {
            e.preventDefault()
            if (valid) save.mutate()
          }}
        >
          <div className="space-y-1.5">
            <Label className="text-xs text-muted-foreground">{$t('Nom')}</Label>
            <Input
              value={draft.name}
              maxLength={120}
              onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              placeholder={$t('Caisses régionales')}
            />
          </div>
          <div className="space-y-1.5">
            <Label className="text-xs text-muted-foreground">{$t('Contours')}</Label>
            <Segmented
              value={draft.source}
              onValueChange={(source) =>
                setDraft({
                  ...draft,
                  source: source as Source,
                  ...(source === draft.source
                    ? {}
                    : { zones: source === 'departements' ? [zone()] : [], imported: new Map() }),
                })
              }
              aria-label={$t('Contours')}
              inline
              className="w-fit"
              options={[
                { value: 'geojson', label: $t('GeoJSON'), icon: Braces },
                { value: 'departements', label: $t('Départements regroupés'), icon: Layers },
              ]}
            />
          </div>

          {draft.source === 'geojson' ? <GeoJsonImport onZones={onZones} /> : null}

          {draft.zones.length ? (
            <ZoneRows
              draft={draft}
              setZones={(zones) => setDraft({ ...draft, zones })}
              known={known}
            />
          ) : null}

          {twice.length ? (
            <Notice tone="warn">
              {$t(
                'Départements dans plusieurs zones : {codes}. Leurs données vont à la première.',
                {
                  codes: twice.join(', '),
                },
              )}
            </Notice>
          ) : null}
          {missing.length && missing.length < (known?.size ?? 0) ? (
            <p className="text-xs text-muted-foreground">
              {$tp(
                missing.length,
                '{count} département sans zone : {codes}',
                '{count} départements sans zone : {codes}',
                { codes: missing.join(', ') },
              )}
            </p>
          ) : null}

          <Preview shapes={shapes} zones={draft.zones} />

          <div className="flex items-center gap-2 border-t pt-4">
            <Button type="submit" disabled={!valid || save.isPending}>
              <Check />
              {selected ? $t('Enregistrer') : $t('Créer')}
            </Button>
            <Button
              type="button"
              variant="outline"
              disabled={!shapes.size}
              onClick={() => setRaw(true)}
            >
              <Braces />
              {$t('Voir le GeoJSON')}
            </Button>
            {selected ? (
              <Button
                type="button"
                variant="ghost"
                className="ml-auto text-destructive"
                onClick={() => setRemoving(true)}
              >
                <Trash2 />
                {$t('Supprimer')}
              </Button>
            ) : null}
          </div>
          <p className="flex items-start gap-1.5 text-[11px] text-muted-foreground">
            <MapIcon className="mt-0.5 size-3 shrink-0" />
            {$t(
              'Choisissez ensuite ce découpage dans le champ « Découpage » d’une carte. Ses contours et ses noms sont visibles des liens de partage qui l’affichent.',
            )}
          </p>
        </form>
      </div>
      <RawGeoJson
        open={raw}
        onOpenChange={setRaw}
        text={raw ? asGeoJson(draft.zones, shapes) : ''}
        name={draft.name}
        id={selected}
      />
      <ConfirmDialog
        open={removing}
        onOpenChange={setRemoving}
        title={$t('Supprimer le découpage « {name} » ?', { name: current?.name ?? '' })}
        description={$t('Les cartes qui s’en servent n’afficheront plus de zones.')}
        onConfirm={async () => {
          try {
            await api.delete(`/v1/map-layers/${selected}`)
            if (selected) forgetLayer(selected)
            setSelected(null)
            void qc.invalidateQueries({ queryKey: keys.mapLayers })
          } catch (err) {
            fail(err)
          }
        }}
      />
    </div>
  )
}

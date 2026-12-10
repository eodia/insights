'use client'

import type { Basemap, MapRegion, ResultColumn, VisualizationSettings } from '@eodia/contracts'
import type * as Leaflet from 'leaflet'
import { type CSSProperties, useEffect, useMemo, useRef, useState } from 'react'
import { DuotoneFilter, useFilterId } from '@/components/app/basemap-picker'
import type { PointClick } from '@/components/app/visualization'
import { Hint } from '@/components/ui/tooltip'
import { CARTO_CREDIT, OSM_CREDIT, tileLook, tileSource, useDuotone } from '@/lib/basemaps'
import { formatValue } from '@/lib/format'
import {
  type Areas,
  areaCenter,
  areaName,
  geocode,
  guessRegion,
  isFrench,
  layerMatcher,
  loadAreas,
  loadLayer,
  loadPlaces,
  type MapPlan,
  mapPlan,
  matchArea,
  usualCountry,
} from '@/lib/geo'
import { $t, $tp, intlLocale } from '@/lib/i18n'
import { schemeColors } from '@/lib/palettes'
import { useKnownMe } from '@/lib/queries'
import { useChartTheme } from '@/lib/theme'
import type { Result } from '@/lib/viz'

/**
 * A map, drawn by Leaflet over tiles: areas — countries, régions, départements — coloured by a
 * measure, or points placed by their coordinates or by the name of their city, sized by a
 * measure. The geography is the browser's own (`lib/geo.ts`); only the tiles come from afar —
 * CARTO or OpenStreetMap, or the instance's (`MAP_TILES_URL`).
 */

type L = typeof Leaflet

let leaflet: Promise<L> | null = null
const loadLeaflet = (): Promise<L> => {
  leaflet ??= import('leaflet').then(
    (m) => (m as unknown as { default?: L }).default ?? (m as unknown as L),
  )
  return leaflet
}

interface AreaValue {
  readonly raw: unknown
  /** Every value rolled up into the area: the départements of a regional bank. */
  readonly raws: readonly unknown[]
  readonly value: number | null
  readonly row: readonly unknown[]
}

interface Point {
  readonly lat: number
  readonly lon: number
  readonly raw: unknown
  readonly label: string
  readonly value: number | null
  readonly category: unknown
  readonly row: readonly unknown[]
}

type Drawn =
  | {
      readonly kind: 'areas'
      readonly areas: Areas
      readonly values: ReadonlyMap<string, AreaValue>
      readonly missed: readonly string[]
    }
  | {
      readonly kind: 'points'
      readonly points: readonly Point[]
      readonly missed: readonly string[]
      /** The world's outline, beneath points drawn without tiles. */
      readonly world: Areas | null
      /** Points placed by GeoNames: its licence asks for its name. */
      readonly geonames: boolean
    }

const num = (v: unknown): number | null => {
  if (v === null || v === undefined || v === '') return null
  const n = typeof v === 'number' ? v : Number(v)
  return Number.isFinite(n) ? n : null
}

/** The result placed: its areas and their values, or its points; what could not be placed. */
async function place(
  result: Result,
  plan: MapPlan,
  settings: VisualizationSettings,
  bare: boolean,
): Promise<Drawn> {
  const col = (c: ResultColumn | null) => (c ? result.columns.indexOf(c) : -1)
  const pi = col(plan.place)
  const mi = col(plan.metric)
  const missed = new Set<string>()
  if (plan.mode === 'areas') {
    const names = result.rows.map((r) => r[pi])
    let areas: Areas
    let match: (v: unknown) => ReturnType<typeof matchArea>
    if (settings.map_layer) {
      const layer = await loadLayer(settings.map_layer)
      areas = layer.areas
      match = await layerMatcher(layer, names)
    } else {
      const region: MapRegion = settings.region ?? (await guessRegion(names, plan.kind))
      const loaded = await loadAreas(region)
      areas = loaded
      match = (v) => matchArea(loaded, v)
    }
    const values = new Map<string, AreaValue>()
    for (const row of result.rows) {
      const f = match(row[pi])
      if (!f) {
        if (row[pi] !== null && row[pi] !== '') missed.add(String(row[pi]))
        continue
      }
      const v = mi >= 0 ? num(row[mi]) : null
      const had = values.get(f.properties.id)
      // Two rows of one area — « PACA » and « Provence-Alpes-Côte d'Azur » — add up.
      values.set(
        f.properties.id,
        had
          ? {
              ...had,
              raws: had.raws.includes(row[pi]) ? had.raws : [...had.raws, row[pi]],
              value: had.value === null && v === null ? null : (had.value ?? 0) + (v ?? 0),
            }
          : { raw: row[pi], raws: [row[pi]], value: v, row },
      )
    }
    return { kind: 'areas', areas, values, missed: [...missed] }
  }
  const lat = col(plan.lat)
  const lon = col(plan.lon)
  const ci = col(plan.color)
  const byCoordinates = lat >= 0 && lon >= 0
  const kind = plan.kind
  const areaKind = kind === 'country' || kind === 'region' || kind === 'departement'
  const places = !byCoordinates && !areaKind && pi >= 0 ? await loadPlaces() : null
  const areas =
    !byCoordinates && areaKind
      ? await loadAreas(
          await guessRegion(
            result.rows.map((r) => r[pi]),
            kind,
          ),
        )
      : null
  let countries: Areas | null = null
  const ki = col(plan.country)
  if (places && ki >= 0) countries = await loadAreas('world')
  const usual = places
    ? usualCountry(
        places,
        result.rows.map((r) => r[pi]),
      )
    : null
  const points: Point[] = []
  let geonames = false
  for (const row of result.rows) {
    const raw = pi >= 0 ? row[pi] : null
    let at: [number, number] | null = null
    if (byCoordinates) {
      const y = num(row[lat])
      const x = num(row[lon])
      if (y !== null && x !== null && Math.abs(y) <= 90 && Math.abs(x) <= 180) at = [y, x]
    } else if (areas) {
      const f = matchArea(areas, raw)
      if (f) at = areaCenter(f)
    } else if (places) {
      const country = countries && ki >= 0 ? matchArea(countries, row[ki])?.properties.a2 : null
      const hit = geocode(places, raw, kind, country ?? usual)
      if (hit) {
        at = [hit.lat, hit.lon]
        if (!isFrench(hit)) geonames = true
      }
    }
    if (!at) {
      if (raw !== null && raw !== '') missed.add(String(raw))
      continue
    }
    points.push({
      lat: at[0],
      lon: at[1],
      raw,
      label:
        raw !== null && raw !== undefined && raw !== ''
          ? String(raw)
          : `${at[0].toFixed(4)}, ${at[1].toFixed(4)}`,
      value: mi >= 0 ? num(row[mi]) : null,
      category: ci >= 0 ? row[ci] : undefined,
      row,
    })
  }
  return {
    kind: 'points',
    points,
    missed: [...missed],
    world: bare ? await loadAreas('world') : null,
    geonames,
  }
}

const hex = (c: string): [number, number, number] => {
  const m = /^#([0-9a-f]{6})$/i.exec(c.trim())
  if (!m?.[1]) return [37, 99, 235]
  const n = Number.parseInt(m[1], 16)
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}
const mix = (a: string, b: string, t: number) => {
  const x = hex(a)
  const y = hex(b)
  const c = x.map((v, i) => Math.round(v + ((y[i] ?? 0) - v) * t))
  return `rgb(${c.join(',')})`
}
const escape = (s: string) =>
  s.replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c] ?? c,
  )

/** The tiles beneath, and the names of the places over the areas. */
function tileLayers(
  L: L,
  basemap: Basemap,
  labels: boolean,
  dark: boolean,
  instance: Instance,
): { base: Leaflet.TileLayer | null; over: Leaflet.TileLayer | null } {
  const common = { crossOrigin: 'anonymous' as const, maxZoom: 19 }
  if (basemap === 'none' || instance.url === 'off') return { base: null, over: null }
  if (instance.url) {
    return {
      base: L.tileLayer(instance.url, {
        ...common,
        attribution: instance.attribution ?? OSM_CREDIT,
      }),
      over: null,
    }
  }
  const source = tileSource(basemap, instance.carto, dark)
  if (!source) return { base: null, over: null }
  const base = L.tileLayer(source.url, {
    ...common,
    attribution: source.attribution,
    ...(source.subdomains ? { subdomains: source.subdomains } : {}),
    ...(source.maxNativeZoom ? { maxNativeZoom: source.maxNativeZoom } : {}),
  })
  // CARTO's names of the places, over the areas of its plain tiles.
  const over =
    basemap === 'plain' && instance.carto && labels
      ? L.tileLayer(
          `https://basemaps.cartocdn.com/rastertiles/${dark ? 'dark' : 'light'}_only_labels/{z}/{x}/{y}{r}.png?key=${encodeURIComponent(instance.carto)}`,
          { ...common, attribution: CARTO_CREDIT, pane: 'labels' },
        )
      : null
  return { base, over }
}

interface Instance {
  readonly url: string | null
  readonly attribution: string | null
  readonly carto: string | null
}

export function GeoMap({
  result,
  settings,
  dark,
  selected,
  onPointClick,
  onPointMenu,
}: {
  result: Result
  settings: VisualizationSettings
  dark: boolean
  selected?: readonly string[]
  onPointClick?: (p: PointClick) => void
  onPointMenu?: (p: PointClick) => void
}) {
  const plan = useMemo(() => mapPlan(result, settings), [result, settings])
  const { data: me } = useKnownMe()
  const instance = useMemo<Instance>(
    () => ({
      url: me?.map_tiles ?? null,
      attribution: me?.map_tiles_attribution ?? null,
      carto: me?.map_carto_key ?? null,
    }),
    [me?.map_tiles, me?.map_tiles_attribution, me?.map_carto_key],
  )
  const chartTheme = useChartTheme()
  const basemap: Basemap =
    instance.url === 'off' ? 'none' : (settings.basemap ?? chartTheme.basemap ?? 'plain')
  const frame = useRef<HTMLDivElement>(null)
  const tintId = useFilterId()
  const tone = useDuotone(frame, dark)
  // The tiles restyled to the page: an instance's own are left as they are drawn.
  const look = instance.url ? {} : tileLook(basemap, dark, !!instance.carto, tintId)
  const labels = settings.basemap_labels !== false
  const host = useRef<HTMLDivElement>(null)
  const map = useRef<Leaflet.Map | null>(null)
  const lib = useRef<L | null>(null)
  const [ready, setReady] = useState(false)
  const [drawn, setDrawn] = useState<Drawn | null>(null)
  const [failed, setFailed] = useState(false)
  const click = useRef(onPointClick)
  click.current = onPointClick
  const menu = useRef(onPointMenu)
  menu.current = onPointMenu

  // The result placed — the files of the geography fetched once, then kept.
  const region = settings.region
  const layer = settings.map_layer
  useEffect(() => {
    if (!plan) return
    let live = true
    setFailed(false)
    place(result, plan, { region, map_layer: layer }, basemap === 'none')
      .then((d) => live && setDrawn(d))
      .catch(() => live && setFailed(true))
    return () => {
      live = false
    }
  }, [result, plan, region, layer, basemap])

  useEffect(() => {
    const element = host.current
    if (!element) return
    let live = true
    let observer: ResizeObserver | null = null
    let wheel: ((e: WheelEvent) => void) | null = null
    void loadLeaflet().then((L) => {
      if (!live) return
      lib.current = L
      const m = L.map(element, {
        zoomControl: false,
        attributionControl: true,
        scrollWheelZoom: false,
        zoomSnap: 0.25,
        zoomDelta: 0.5,
        minZoom: 0,
        worldCopyJump: true,
      })
      m.attributionControl.setPrefix(false)
      L.control
        .zoom({ position: 'topright', zoomInTitle: $t('Zoomer'), zoomOutTitle: $t('Dézoomer') })
        .addTo(m)
      // The names of the places over the areas, the points over both; none of them clicked.
      const labelsPane = m.createPane('labels')
      labelsPane.style.zIndex = '450'
      labelsPane.style.pointerEvents = 'none'
      m.createPane('points').style.zIndex = '500'
      m.setView([46.6, 2.4], 5)
      // As the other charts: Ctrl + wheel (a pinch) zooms, the wheel alone scrolls the page.
      wheel = (e: WheelEvent) => {
        if (!(e.ctrlKey || e.metaKey)) return
        e.preventDefault()
        const at = m.mouseEventToContainerPoint(e as unknown as MouseEvent)
        m.setZoomAround(at, m.getZoom() + (e.deltaY < 0 ? 0.5 : -0.5))
      }
      element.addEventListener('wheel', wheel, { passive: false })
      observer = new ResizeObserver(() => m.invalidateSize())
      observer.observe(element)
      map.current = m
      setReady(true)
    })
    return () => {
      live = false
      observer?.disconnect()
      if (wheel) element.removeEventListener('wheel', wheel)
      map.current?.remove()
      map.current = null
      setReady(false)
    }
  }, [])

  // The tiles: the background chosen, light or dark with the page.
  useEffect(() => {
    const m = map.current
    const L = lib.current
    if (!ready || !m || !L) return
    const { base, over } = tileLayers(L, basemap, labels, dark, instance)
    base?.addTo(m)
    over?.addTo(m)
    return () => {
      base?.remove()
      over?.remove()
    }
  }, [ready, basemap, labels, dark, instance])

  const tint =
    settings.color ?? schemeColors(settings.scheme, settings.colors, dark, 1)[0] ?? '#2563eb'
  const ground = dark ? '#27272a' : '#e4e4e7'
  const tiled = basemap !== 'none'
  const metric = plan?.metric ?? null
  const values =
    drawn?.kind === 'areas'
      ? [...drawn.values.values()].map((v) => v.value).filter((v): v is number => v !== null)
      : drawn?.kind === 'points'
        ? drawn.points.map((p) => p.value).filter((v): v is number => v !== null)
        : []
  const min = values.length ? Math.min(...values) : 0
  const max = values.length ? Math.max(...values) : 0
  const categories = useMemo(() => {
    if (drawn?.kind !== 'points' || !plan?.color) return []
    return [...new Set(drawn.points.map((p) => String(p.category ?? '')))]
  }, [drawn, plan?.color])
  const palette = schemeColors(
    settings.scheme,
    settings.colors,
    dark,
    Math.max(1, categories.length),
  )
  const selectedKey = JSON.stringify(selected ?? [])
  const fitted = useRef<Drawn | null>(null)

  // The areas or the points, their tooltips and their clicks.
  useEffect(() => {
    const m = map.current
    const L = lib.current
    if (!ready || !m || !L || !drawn || !plan) return
    const chosen = new Set<string>(JSON.parse(selectedKey) as string[])
    const on = (raw: unknown) =>
      chosen.size === 0 || chosen.has(raw === null || raw === undefined ? '∅' : String(raw))
    const locale = intlLocale()
    const metricLine = (v: number | null) =>
      metric && v !== null
        ? `<br>${escape(metric.label)} : <span class="v">${escape(formatValue(v, metric, settings.compact ? { compact: true } : {}))}</span>`
        : ''
    const point = (raw: unknown, e: Leaflet.LeafletMouseEvent): PointClick | null => {
      if (!plan.place) return null
      const native = e.originalEvent
      return {
        column: plan.place,
        value: raw,
        at: { x: native.clientX, y: native.clientY },
        additive: native.shiftKey || native.ctrlKey || native.metaKey,
      }
    }
    const wire = (layer: Leaflet.Layer, raw: unknown) => {
      layer.on('click', (e) => {
        const p = point(raw, e as Leaflet.LeafletMouseEvent)
        if (p && click.current) click.current(p)
      })
      layer.on('contextmenu', (e) => {
        const p = point(raw, e as Leaflet.LeafletMouseEvent)
        if (!p || !menu.current) return
        ;(e as Leaflet.LeafletMouseEvent).originalEvent.preventDefault()
        menu.current(p)
      })
    }
    const group = L.featureGroup()
    const stroke = dark ? '#18181b' : '#ffffff'
    if (drawn.kind === 'areas') {
      const shade = (v: number | null) =>
        v === null
          ? tint
          : mix(ground, tint, 0.15 + 0.85 * (max > min ? (v - min) / (max - min) : 1))
      for (const f of drawn.areas.features) {
        const hit = drawn.values.get(f.properties.id)
        const style: Leaflet.PathOptions = hit
          ? {
              color: stroke,
              weight: 0.8,
              fillColor: shade(hit.value),
              fillOpacity: (tiled ? 0.78 : 1) * (hit.raws.some(on) ? 1 : 0.28),
            }
          : {
              color: tiled ? (dark ? '#52525b' : '#a1a1aa') : stroke,
              weight: tiled ? 0.4 : 0.8,
              fillColor: ground,
              fillOpacity: tiled ? 0.12 : 1,
            }
        const layer = L.geoJSON(f as unknown as GeoJSON.Feature, { style: () => style })
        const name = areaName(f, locale)
        layer.bindTooltip(
          `<b>${escape(name)}</b>${hit ? metricLine(hit.value) : `<br><span style="opacity:.7">${escape($t('Aucune donnée'))}</span>`}`,
          { sticky: true, className: 'eodia-map-tip', direction: 'top', offset: [0, -8] },
        )
        layer.on('mouseover', () =>
          layer.setStyle({ weight: 2, color: dark ? '#fafafa' : '#18181b' }),
        )
        layer.on('mouseout', () => layer.setStyle(style))
        // A zone rolled up from several values filters by none of them alone.
        if (hit && hit.raws.length === 1) wire(layer, hit.raw)
        group.addLayer(layer)
      }
    } else {
      if (drawn.world && !tiled) {
        group.addLayer(
          L.geoJSON(drawn.world.features as unknown as GeoJSON.Feature[], {
            style: () => ({ color: stroke, weight: 0.6, fillColor: ground, fillOpacity: 1 }),
            interactive: false,
          }),
        )
      }
      const top = Math.max(...drawn.points.map((p) => Math.abs(p.value ?? 0)), 0)
      const radius = (v: number | null) =>
        metric && v !== null && top > 0 ? 4 + 18 * Math.sqrt(Math.abs(v) / top) : 6
      const renderer =
        drawn.points.length > 800 ? L.canvas({ pane: 'points' }) : L.svg({ pane: 'points' })
      // The largest beneath: a small point stays in reach.
      const order = [...drawn.points].sort((a, b) => radius(b.value) - radius(a.value))
      for (const p of order) {
        const color = plan.color
          ? (palette[categories.indexOf(String(p.category ?? ''))] ?? tint)
          : tint
        const lit = on(p.raw)
        const marker = L.circleMarker([p.lat, p.lon], {
          renderer,
          pane: 'points',
          radius: radius(p.value),
          color: stroke,
          weight: 1,
          fillColor: color,
          fillOpacity: lit ? 0.72 : 0.2,
          opacity: lit ? 1 : 0.3,
        })
        marker.bindTooltip(
          `<b>${escape(p.label)}</b>${plan.color ? `<br>${escape(plan.color.label)} : ${escape(String(p.category ?? '—'))}` : ''}${metricLine(p.value)}`,
          { className: 'eodia-map-tip', direction: 'top', offset: [0, -radius(p.value)] },
        )
        wire(marker, p.raw)
        group.addLayer(marker)
      }
      if (drawn.geonames) m.attributionControl.addAttribution('GeoNames')
    }
    group.addTo(m)
    // Framed once for each result — not again when a selection fades some of it.
    if (fitted.current !== drawn) {
      fitted.current = drawn
      const bounds = group.getBounds()
      if (drawn.kind === 'points' && drawn.points.length) {
        const pts = L.latLngBounds(drawn.points.map((p) => [p.lat, p.lon] as [number, number]))
        m.fitBounds(pts.pad(0.15), { maxZoom: 11, animate: false })
      } else if (bounds.isValid()) {
        m.fitBounds(
          drawn.kind === 'areas' && drawn.areas.region === 'world'
            ? L.latLngBounds([-56, -170], [78, 180])
            : bounds,
          { animate: false, padding: [8, 8] },
        )
      }
    }
    return () => {
      group.remove()
      if (drawn.kind === 'points' && drawn.geonames)
        m.attributionControl.removeAttribution('GeoNames')
    }
  }, [
    ready,
    drawn,
    plan,
    selectedKey,
    tint,
    ground,
    tiled,
    dark,
    min,
    max,
    metric,
    categories,
    palette,
    settings.compact,
  ])

  const missed = drawn?.missed ?? []
  const showLegend = settings.legend !== false
  return (
    <div
      ref={frame}
      // Leaflet's panes stack up to z-index 1000: kept inside, under the page's dialogs and menus.
      className="relative isolate size-full min-h-0"
      style={
        {
          '--tile-filter': look.filter ?? 'none',
          '--tile-opacity': look.opacity ?? 1,
        } as CSSProperties
      }
    >
      {basemap === 'tinted' ? <DuotoneFilter id={tintId} tone={tone} /> : null}
      {/* Leaflet owns this element's classes: React must not rewrite them when the look changes. */}
      <div
        ref={host}
        role="img"
        aria-label={$t('Carte')}
        className="eodia-map absolute inset-0 overflow-hidden rounded-md"
      />
      {!plan ? (
        <div className="absolute inset-0 z-[1000] flex items-center justify-center p-4 text-center text-sm text-muted-foreground">
          {$t(
            'Il faut un lieu (pays, région, département, ville, code postal) ou une latitude et une longitude.',
          )}
        </div>
      ) : failed ? (
        <div className="absolute inset-0 z-[1000] flex items-center justify-center p-4 text-center text-sm text-muted-foreground">
          {$t('Les contours de la carte n’ont pas pu être chargés.')}
        </div>
      ) : !drawn ? (
        <div className="absolute inset-0 z-[1000] animate-pulse rounded-md bg-muted/40" />
      ) : null}
      {drawn && showLegend ? (
        <div className="pointer-events-none absolute bottom-5 left-2 z-[1000] flex max-w-[60%] flex-col gap-1 rounded-md bg-background/85 px-2 py-1.5 text-[11px] text-muted-foreground shadow-sm backdrop-blur">
          {metric && values.length && (drawn.kind === 'areas' || !plan?.color) ? (
            <>
              <span className="truncate font-medium text-foreground">{metric.label}</span>
              {drawn.kind === 'areas' ? (
                <>
                  <span
                    className="h-2 w-32 rounded-full"
                    style={{
                      background: `linear-gradient(to right, ${mix(ground, tint, 0.15)}, ${tint})`,
                    }}
                  />
                  <span className="flex justify-between gap-3 tabular-nums">
                    <span>{formatValue(min, metric, { compact: true })}</span>
                    <span>{formatValue(max, metric, { compact: true })}</span>
                  </span>
                </>
              ) : (
                <span className="flex items-center gap-1.5 tabular-nums">
                  <span className="size-1.5 rounded-full" style={{ background: tint }} />
                  {formatValue(min, metric, { compact: true })}
                  <span className="size-3 rounded-full" style={{ background: tint }} />
                  {formatValue(max, metric, { compact: true })}
                </span>
              )}
            </>
          ) : null}
          {categories.length ? (
            <>
              <span className="truncate font-medium text-foreground">{plan?.color?.label}</span>
              {categories.map((c, i) => (
                <span key={c} className="flex items-center gap-1.5">
                  <span
                    className="size-2 shrink-0 rounded-full"
                    style={{ background: palette[i] }}
                  />
                  <span className="truncate">{c || '—'}</span>
                </span>
              ))}
            </>
          ) : null}
        </div>
      ) : null}
      {missed.length ? (
        <Hint label={`${missed.slice(0, 12).join(', ')}${missed.length > 12 ? '…' : ''}`}>
          <span className="absolute top-2 left-2 z-[1000] rounded-md bg-background/85 px-2 py-0.5 text-[11px] text-muted-foreground shadow-sm backdrop-blur">
            {$tp(missed.length, '{count} lieu non reconnu', '{count} lieux non reconnus')}
          </span>
        </Hint>
      ) : null}
    </div>
  )
}

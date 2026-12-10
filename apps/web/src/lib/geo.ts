import type {
  MapLayer,
  MapMode,
  MapRegion,
  MapZone,
  ResultColumn,
  VisualizationSettings,
} from '@eodia/contracts'
import { apiUrl, withBase } from './base-path'
import type { Result } from './viz'

/**
 * The maps' geography, all of it in the browser: the outlines of the countries, the régions and
 * the départements, the communes of France and the cities of the world (`public/geo/`, built by
 * `tooling/geo/build.mjs`). A value of the result — « Bretagne », « 35 », « Rennes », « 35000 »
 * — is matched to them here; nothing leaves the browser.
 */

/** What a column names. */
export type PlaceKind = 'country' | 'region' | 'departement' | 'city' | 'zip'

/** A name as it is compared: no accents, no case, no punctuation; « St » read « Saint ». */
export function fold(v: unknown): string {
  return String(v ?? '')
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, ' ')
    .trim()
    .replace(/(^| )st( |$)/g, '$1saint$2')
    .replace(/(^| )ste( |$)/g, '$1sainte$2')
}

const SEMANTIC_KINDS: Record<string, PlaceKind> = {
  country: 'country',
  region: 'region',
  city: 'city',
  zip: 'zip',
}

/** A column's name or label read for what it holds: the first pattern that matches wins. */
const NAME_KINDS: readonly [PlaceKind, RegExp][] = [
  ['zip', /(^|_)(cp|code_?postal|codes?_?postaux|zip|zip_?code|postal_?code|post_?code)(_|$)/],
  ['departement', /(^|_)(dep|dept|dpt|departements?|department|code_?dep(artement)?)(_|$)/],
  ['region', /(^|_)(reg|regions?|code_?region)(_|$)/],
  ['country', /(^|_)(pays|country|countries|nation|iso_?a?[23]|country_?code|code_?pays)(_|$)/],
  ['city', /(^|_)(villes?|city|cities|communes?|town|localite|municipalite)(_|$)/],
]

/** What a column of the result names, by its semantic type, or else by its name. */
export function placeKind(c: ResultColumn): PlaceKind | null {
  const semantic = c.semantic ? SEMANTIC_KINDS[c.semantic] : undefined
  if (semantic) return semantic
  if (c.type === 'number' && c.role === 'metric') return null
  for (const text of [c.name, c.label]) {
    const key = fold(text).replace(/ /g, '_')
    for (const [kind, re] of NAME_KINDS) if (re.test(key)) return kind
  }
  return null
}

const coordinate = (c: ResultColumn, axis: 'latitude' | 'longitude') =>
  c.semantic === axis ||
  (c.type === 'number' &&
    (axis === 'latitude' ? /^(lat|latitude)$/ : /^(lon|lng|long|longitude)$/).test(
      fold(c.name).replace(/ /g, '_'),
    ))

/** How a result is drawn on a map: what places it, what colours or sizes it. */
export interface MapPlan {
  readonly mode: MapMode
  /** The column naming the places — clicked, it filters by them. */
  readonly place: ResultColumn | null
  readonly kind: PlaceKind | null
  readonly lat: ResultColumn | null
  readonly lon: ResultColumn | null
  /** The measure: an area's colour, a point's size. */
  readonly metric: ResultColumn | null
  /** A category colouring the points. */
  readonly color: ResultColumn | null
  /** A column naming the country, apart from the place: « Paris » in France rather than in Texas. */
  readonly country: ResultColumn | null
}

/** The plan of a map for this result, null when it has nothing to place. */
export function mapPlan(result: Result, settings: VisualizationSettings): MapPlan | null {
  const columns = result.columns.filter((c) => !c.hidden)
  const named = (n: string | undefined) => (n ? columns.find((c) => c.name === n) : undefined)
  const lat = named(settings.latitude) ?? columns.find((c) => coordinate(c, 'latitude')) ?? null
  const lon = named(settings.longitude) ?? columns.find((c) => coordinate(c, 'longitude')) ?? null
  const place =
    named(settings.map_place) ??
    columns.find((c) => c !== lat && c !== lon && placeKind(c) !== null) ??
    null
  const kind = place ? (placeKind(place) ?? (settings.region ? 'region' : 'city')) : null
  const mode: MapMode | null =
    settings.map_mode ??
    (settings.region || settings.map_layer
      ? 'areas'
      : kind === 'country' || kind === 'region' || kind === 'departement'
        ? 'areas'
        : lat && lon
          ? 'points'
          : place
            ? 'points'
            : null)
  if (!mode) return null
  if (mode === 'areas' && !place) return null
  if (mode === 'points' && !place && !(lat && lon)) return null
  const used = new Set([place, lat, lon])
  const numeric = columns.filter(
    (c) =>
      !used.has(c) &&
      c.type === 'number' &&
      !c.unit &&
      c.semantic !== 'pk' &&
      c.semantic !== 'fk' &&
      c.semantic !== 'zip',
  )
  const metric =
    named(settings.metrics?.[0]) ?? numeric.find((c) => c.role === 'metric') ?? numeric[0] ?? null
  const country =
    place && kind !== 'country'
      ? (columns.find((c) => c !== place && placeKind(c) === 'country') ?? null)
      : null
  let color: ResultColumn | null = null
  if (mode === 'points') {
    for (const c of columns) {
      if (used.has(c) || c === metric || c === country || c.type === 'number') continue
      const i = result.columns.indexOf(c)
      const n = new Set(result.rows.map((r) => String(r[i]))).size
      if (n >= 2 && n <= 10) {
        color = c
        break
      }
    }
  }
  return { mode, place, kind, lat, lon, metric, color, country }
}

// ── Files ───────────────────────────────────────────────────────────────────

const files = new Map<string, Promise<unknown>>()

function load<T>(file: string): Promise<T> {
  let p = files.get(file)
  if (!p) {
    p = fetch(withBase(`/geo/${file}`)).then((r) => {
      if (!r.ok) throw new Error(`${file}: ${r.status}`)
      return r.json()
    })
    // A failure is not kept: the next map asks again.
    p.catch(() => files.delete(file))
    files.set(file, p)
  }
  return p as Promise<T>
}

// ── Areas ───────────────────────────────────────────────────────────────────

export interface AreaProps {
  readonly id: string
  readonly a2?: string | null
  readonly fr: string
  readonly en?: string
  readonly es?: string
  /** Every name and code it answers to. */
  readonly k: readonly string[]
}

export interface AreaFeature {
  readonly type: 'Feature'
  readonly properties: AreaProps
  readonly geometry: {
    readonly type: 'Polygon' | 'MultiPolygon'
    readonly coordinates: unknown
  }
}

export interface Areas {
  /** A built-in region, or layer:<id> for a space's own division. */
  readonly region: string
  readonly features: readonly AreaFeature[]
  readonly index: ReadonlyMap<string, AreaFeature>
}

const AREA_FILES: Record<MapRegion, string> = {
  world: 'world.json',
  'fr-regions': 'fr-regions.json',
  'fr-departements': 'fr-departements.json',
}

const areas = new Map<MapRegion, Promise<Areas>>()

function indexed(region: string, features: readonly AreaFeature[]): Areas {
  const index = new Map<string, AreaFeature>()
  for (const f of features) {
    for (const k of f.properties.k) {
      const key = fold(k)
      if (!index.has(key)) index.set(key, f)
      // « 1 » for the Ain, as a number column holds it.
      if (/^0\d$/.test(key) && !index.has(key.slice(1))) index.set(key.slice(1), f)
    }
  }
  return { region, features, index }
}

export function loadAreas(region: MapRegion): Promise<Areas> {
  let p = areas.get(region)
  if (!p) {
    p = load<{ features: AreaFeature[] }>(AREA_FILES[region]).then(({ features }) =>
      indexed(region, features),
    )
    p.catch(() => areas.delete(region))
    areas.set(region, p)
  }
  return p
}

/** The area a value names: its code or its name, or one of them in « 35 - Ille-et-Vilaine ». */
export function matchArea(a: Areas, value: unknown): AreaFeature | null {
  if (value === null || value === undefined || value === '') return null
  const whole = a.index.get(fold(value))
  if (whole) return whole
  const text = String(value)
  if (a.region === 'fr-departements') {
    const code = text.match(/^\s*(\d{2,3}|2[AB])\b/i) ?? text.match(/\((\d{2,3}|2[AB])\)\s*$/i)
    if (code?.[1]) {
      const hit = a.index.get(fold(code[1]))
      if (hit) return hit
    }
  }
  for (const part of text.split(/\s[-–—|/]\s|[()]/)) {
    const hit = a.index.get(fold(part))
    if (hit) return hit
  }
  return null
}

/** The area's name in the interface's language. */
export function areaName(f: AreaFeature, locale: string): string {
  const p = f.properties
  const lang = locale.slice(0, 2)
  return (lang === 'en' ? p.en : lang === 'es' ? p.es : p.fr) ?? p.fr
}

/** The middle of an area's largest part: where its point goes. */
export function areaCenter(f: AreaFeature): [number, number] {
  const polys = (
    f.geometry.type === 'Polygon' ? [f.geometry.coordinates] : f.geometry.coordinates
  ) as number[][][][]
  let best: [number, number] = [0, 0]
  let size = -1
  for (const poly of polys) {
    const ring = poly[0] ?? []
    let x0 = 180
    let x1 = -180
    let y0 = 90
    let y1 = -90
    for (const [x = 0, y = 0] of ring) {
      x0 = Math.min(x0, x)
      x1 = Math.max(x1, x)
      y0 = Math.min(y0, y)
      y1 = Math.max(y1, y)
    }
    const s = (x1 - x0) * (y1 - y0)
    if (s > size) {
      size = s
      best = [(y0 + y1) / 2, (x0 + x1) / 2]
    }
  }
  return best
}

/**
 * The regions a column's values name, when the column does not say: France's régions, its
 * départements, or the world's countries — whichever recognises the most of them.
 */
export async function guessRegion(values: readonly unknown[], kind: PlaceKind | null) {
  if (kind === 'country') return 'world' as const
  if (kind === 'departement') return 'fr-departements' as const
  const sample = [...new Set(values.filter((v) => v !== null && v !== ''))].slice(0, 200)
  const order: MapRegion[] = ['fr-regions', 'fr-departements', 'world']
  let best: MapRegion = order[0] as MapRegion
  let score = -1
  for (const region of order) {
    const a = await loadAreas(region)
    const hits = sample.filter((v) => matchArea(a, v)).length
    if (hits > score) {
      best = region
      score = hits
    }
    if (sample.length && hits / sample.length >= 0.8) return region
  }
  return best
}

// ── Places ──────────────────────────────────────────────────────────────────

interface Place {
  readonly lat: number
  readonly lon: number
  readonly name: string
  /** ISO 3166-1 alpha-2. */
  readonly country: string
  readonly pop: number
  /** A French commune's département: « 35 », « 2A », « 974 ». */
  readonly dept?: string
}

export interface Places {
  readonly byZip: ReadonlyMap<string, Place>
  readonly byInsee: ReadonlyMap<string, Place>
  /** Each name's places, the most populous first. */
  readonly byName: ReadonlyMap<string, readonly Place[]>
}

type Row = [string, string, string, number, number, number]
let places: Promise<Places> | null = null

/** The overseas départements' communes, by their own ISO code: Saint-Denis (93) is not in RE. */
const OVERSEAS: Record<string, string> = {
  '971': 'GP',
  '972': 'MQ',
  '973': 'GF',
  '974': 'RE',
  '976': 'YT',
}

/** Whether a place comes from the French communes, credited to the State, not GeoNames. */
export const isFrench = (p: { country: string }) =>
  p.country === 'FR' || Object.values(OVERSEAS).includes(p.country)

export function loadPlaces(): Promise<Places> {
  if (!places) {
    places = Promise.all([
      load<{ rows: Row[] }>('fr-communes.json'),
      load<{ rows: Row[] }>('world-cities.json'),
    ]).then(([communes, cities]) => {
      const byZip = new Map<string, Place>()
      const byInsee = new Map<string, Place>()
      const byName = new Map<string, Place[]>()
      const named = (n: string, p: Place) => {
        const key = fold(n)
        if (!key) return
        const list = byName.get(key)
        if (list) list.push(p)
        else byName.set(key, [p])
      }
      for (const [name, insee, zips, lat, lon, pop] of communes.rows) {
        const dept = insee.startsWith('97') ? insee.slice(0, 3) : insee.slice(0, 2)
        const p: Place = { lat, lon, name, country: OVERSEAS[insee.slice(0, 3)] ?? 'FR', pop, dept }
        byInsee.set(insee, p)
        for (const z of zips.split(' ')) {
          const had = byZip.get(z)
          if (z && (!had || had.pop < pop)) byZip.set(z, p)
        }
        named(name, p)
      }
      for (const [name, others, country, lat, lon, pop] of cities.rows) {
        const p: Place = { lat, lon, name, country, pop }
        named(name, p)
        for (const o of others ? others.split('|') : []) named(o, p)
      }
      for (const list of byName.values()) list.sort((a, b) => b.pop - a.pop)
      return { byZip, byInsee, byName }
    })
    places.catch(() => {
      places = null
    })
  }
  return places
}

/**
 * Where a city or a postcode lies: « Rennes », « 35000 », « Paris 15e Arrondissement »,
 * « 75015 Paris », « Lyon Cedex 03 ». A name several places bear goes to the most populous,
 * in the country given when there is one.
 */
/**
 * The country most of a column's places can be in: « Brest » or « Saint-Denis » among French
 * towns are the French ones, not the larger ones abroad.
 */
export function usualCountry(p: Places, values: readonly unknown[]): string | null {
  const counts = new Map<string, number>()
  let named = 0
  for (const v of new Set(values.slice(0, 2000))) {
    if (v === null || v === undefined || v === '') continue
    const text = String(v).trim()
    const list = /^\d{4,5}$/.test(text)
      ? [p.byZip.get(text.padStart(5, '0'))].filter((x): x is Place => !!x)
      : (p.byName.get(fold(text)) ?? [])
    if (!list.length) continue
    named++
    for (const c of new Set(list.map((l) => l.country))) counts.set(c, (counts.get(c) ?? 0) + 1)
  }
  let best: string | null = null
  let most = 0
  for (const [c, n] of counts) {
    if (n > most) {
      best = c
      most = n
    }
  }
  return best && most >= named / 2 ? best : null
}

export function geocode(
  p: Places,
  value: unknown,
  kind: PlaceKind | null,
  country?: string | null,
): Place | null {
  if (value === null || value === undefined) return null
  const text = String(value).trim()
  if (!text) return null
  const digits = text.match(/^(\d{4,5})$/)?.[1]
  if (digits) {
    const z = digits.padStart(5, '0')
    return (
      (kind === 'city' ? p.byInsee.get(z) : undefined) ?? p.byZip.get(z) ?? p.byInsee.get(z) ?? null
    )
  }
  if (/^(\d[\dAB]\d{3})$/i.test(text)) {
    const hit = p.byInsee.get(text.toUpperCase())
    if (hit) return hit
  }
  const pick = (list: readonly Place[] | undefined) =>
    list?.length ? ((country && list.find((l) => l.country === country)) ?? list[0] ?? null) : null
  const whole = pick(p.byName.get(fold(text)))
  if (whole) return whole
  // « 75015 Paris », « Paris 15e Arrondissement », « Lyon Cedex 03 », « Rennes (35) ».
  const zip = text.match(/\b(\d{5})\b/)?.[1]
  const bare = text
    .replace(/\b\d{5}\b/g, ' ')
    .replace(/\bcedex\b.*$/i, ' ')
    .replace(/\s\d{1,2}\s*(er|e|eme|ème)(\s+arrondissement)?(\s.*)?$/i, ' ')
    .replace(/\b\d+\s*(er|e|eme|ème)?\s+arrondissement\b.*$/i, ' ')
    .replace(/\([^)]*\)/g, ' ')
  const named = pick(p.byName.get(fold(bare)))
  if (named) return named
  return zip ? (p.byZip.get(zip) ?? null) : null
}

// ── The space's own divisions ───────────────────────────────────────────────

export interface Layer {
  readonly layer: MapLayer
  readonly areas: Areas
  /** Each département's zone, by its code. */
  readonly byDepartement: ReadonlyMap<string, MapZone>
}

const layers = new Map<string, Promise<Layer>>()

/** A division of the space, its contours fetched once — until `forgetLayer` after a change. */
export function loadLayer(id: string): Promise<Layer> {
  let p = layers.get(id)
  if (!p) {
    p = fetch(apiUrl(`/public/map-layers/${encodeURIComponent(id)}`))
      .then((r) => {
        if (!r.ok) throw new Error(`map layer ${id}: ${r.status}`)
        return r.json() as Promise<MapLayer & { shape: { features: AreaFeature[] } }>
      })
      .then(({ shape, ...layer }) => {
        const byDepartement = new Map<string, MapZone>()
        for (const z of layer.zones) for (const d of z.departements ?? []) byDepartement.set(d, z)
        return { layer, areas: indexed(`layer:${id}`, shape.features), byDepartement }
      })
    p.catch(() => layers.delete(id))
    layers.set(id, p)
  }
  return p
}

export function forgetLayer(id: string) {
  layers.delete(id)
}

/**
 * The zone of a division a value falls in: named outright (« Loire Bretagne », its code), or —
 * when the zones gather départements — by its département, its commune or its postcode.
 */
export async function layerMatcher(
  l: Layer,
  values: readonly unknown[],
): Promise<(value: unknown) => AreaFeature | null> {
  const byId = new Map(l.areas.features.map((f) => [f.properties.id, f]))
  if (!l.byDepartement.size) return (v) => matchArea(l.areas, v)
  const unmatched = values.filter((v) => v !== null && v !== '' && !matchArea(l.areas, v))
  if (!unmatched.length) return (v) => matchArea(l.areas, v)
  const departements = await loadAreas('fr-departements')
  const needPlaces = unmatched.some((v) => !matchArea(departements, v))
  const p = needPlaces ? await loadPlaces() : null
  return (v) => {
    const direct = matchArea(l.areas, v)
    if (direct) return direct
    let dept = matchArea(departements, v)?.properties.id
    if (!dept && p) {
      const hit = geocode(p, v, null, 'FR')
      dept = hit && isFrench(hit) ? hit.dept : undefined
    }
    const zone = dept ? l.byDepartement.get(dept) : undefined
    return zone ? (byId.get(zone.id) ?? null) : null
  }
}

#!/usr/bin/env node
/**
 * Builds the maps' reference files in `apps/web/public/geo/`, from open data:
 * - countries: Natural Earth 1:50m (public domain);
 * - French régions and départements: france-geojson, from IGN ADMIN EXPRESS (Licence Ouverte);
 * - French communes and their postcodes: geo.api.gouv.fr (Licence Ouverte 2.0);
 * - cities of the world: GeoNames cities15000 (CC BY 4.0).
 *
 * `node tooling/geo/build.mjs` — the sources are downloaded once into `tooling/geo/.cache/`.
 */
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const cache = join(here, '.cache')
const out = join(here, '..', '..', 'apps', 'web', 'public', 'geo')
mkdirSync(cache, { recursive: true })
mkdirSync(out, { recursive: true })

const SOURCES = {
  'world.geojson':
    'https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_50m_admin_0_countries.geojson',
  'regions.geojson':
    'https://raw.githubusercontent.com/gregoiredavid/france-geojson/master/regions-version-simplifiee.geojson',
  'departements.geojson':
    'https://raw.githubusercontent.com/gregoiredavid/france-geojson/master/departements-version-simplifiee.geojson',
  'communes.json':
    'https://geo.api.gouv.fr/communes?fields=nom,code,codesPostaux,centre,population&format=json',
  'cities15000.zip': 'https://download.geonames.org/export/dump/cities15000.zip',
}

for (const [file, url] of Object.entries(SOURCES)) {
  const path = join(cache, file)
  if (existsSync(path)) continue
  console.log(`↓ ${url}`)
  const res = await fetch(url)
  if (!res.ok) throw new Error(`${url}: ${res.status}`)
  writeFileSync(path, Buffer.from(await res.arrayBuffer()))
}
if (!existsSync(join(cache, 'cities15000.txt'))) {
  // tar reads zip archives on Windows 10+, macOS and most Linux distributions.
  execFileSync('tar', ['-xf', 'cities15000.zip'], { cwd: cache })
}

const read = (f) => JSON.parse(readFileSync(join(cache, f), 'utf8'))
const write = (f, data) => {
  const text = JSON.stringify(data)
  writeFileSync(join(out, f), text)
  console.log(`✓ ${f} ${(text.length / 1024).toFixed(0)} Kio`)
}

// ── Shapes ──────────────────────────────────────────────────────────────────

/** Douglas–Peucker on a ring, then rounded: what a map in a card needs, and no more. */
function simplify(ring, tolerance, digits) {
  const keep = new Uint8Array(ring.length)
  keep[0] = keep[ring.length - 1] = 1
  const stack = [[0, ring.length - 1]]
  while (stack.length) {
    const [a, b] = stack.pop()
    const [ax, ay] = ring[a]
    const [bx, by] = ring[b]
    const dx = bx - ax
    const dy = by - ay
    const len = Math.hypot(dx, dy)
    let far = -1
    let index = -1
    for (let i = a + 1; i < b; i++) {
      const [px, py] = ring[i]
      const d =
        len === 0
          ? Math.hypot(px - ax, py - ay)
          : Math.abs(dy * px - dx * py + bx * ay - by * ax) / len
      if (d > far) {
        far = d
        index = i
      }
    }
    if (far > tolerance) {
      keep[index] = 1
      stack.push([a, index], [index, b])
    }
  }
  const f = 10 ** digits
  const pts = []
  for (let i = 0; i < ring.length; i++) {
    if (!keep[i]) continue
    const p = [Math.round(ring[i][0] * f) / f, Math.round(ring[i][1] * f) / f]
    const last = pts[pts.length - 1]
    if (!last || last[0] !== p[0] || last[1] !== p[1]) pts.push(p)
  }
  return pts
}

function area(ring) {
  let s = 0
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++)
    s += (ring[j][0] - ring[i][0]) * (ring[j][1] + ring[i][1])
  return Math.abs(s / 2)
}

/** A geometry simplified; its islands smaller than `minArea` (square degrees) dropped. */
function geometry(g, tolerance, digits, minArea) {
  const polys = g.type === 'Polygon' ? [g.coordinates] : g.coordinates
  const biggest = Math.max(...polys.map((p) => area(p[0])))
  const kept = polys
    .filter((p) => area(p[0]) >= minArea || area(p[0]) === biggest)
    .map((p) => p.map((ring) => simplify(ring, tolerance, digits)).filter((r) => r.length >= 4))
    .filter((p) => p.length > 0)
  return kept.length === 1
    ? { type: 'Polygon', coordinates: kept[0] }
    : { type: 'MultiPolygon', coordinates: kept }
}

const collection = (features) => ({ type: 'FeatureCollection', features })

// ── Countries ───────────────────────────────────────────────────────────────

const world = read('world.geojson')
write(
  'world.json',
  collection(
    world.features
      .filter((f) => f.properties.ADM0_A3 !== 'ATA')
      .map((f) => {
        const p = f.properties
        const iso3 = p.ISO_A3_EH !== '-99' ? p.ISO_A3_EH : p.ADM0_A3
        const iso2 = p.ISO_A2_EH !== '-99' ? p.ISO_A2_EH : null
        const names = [
          p.NAME,
          p.NAME_LONG,
          p.NAME_EN,
          p.NAME_FR,
          p.NAME_ES,
          p.FORMAL_EN,
          p.FORMAL_FR,
          p.NAME_ALT,
          p.BRK_NAME,
        ]
        return {
          type: 'Feature',
          properties: {
            id: iso3,
            a2: iso2,
            fr: p.NAME_FR,
            en: p.NAME_EN,
            es: p.NAME_ES,
            k: [...new Set([iso3, iso2, ...names].filter((v) => v && v !== '-99'))],
          },
          geometry: geometry(f.geometry, 0.04, 2, 0.02),
        }
      }),
  ),
)

// ── Régions and départements ────────────────────────────────────────────────

/** Old régions (before 2016) and usual shorthands, to the région they are part of. */
const REGION_ALIASES = {
  11: ['IDF', 'Ile de France', 'Paris Region'],
  24: ['Centre', 'CVL'],
  27: ['BFC', 'Bourgogne', 'Franche-Comté'],
  28: ['Basse-Normandie', 'Haute-Normandie'],
  32: ['HDF', 'Nord-Pas-de-Calais', 'Picardie', 'Nord-Pas-de-Calais-Picardie'],
  44: ['Alsace', 'Lorraine', 'Champagne-Ardenne', 'ACAL', 'Alsace-Champagne-Ardenne-Lorraine'],
  52: ['PDL'],
  75: ['Aquitaine', 'Limousin', 'Poitou-Charentes', 'ALPC'],
  76: ['Languedoc-Roussillon', 'Midi-Pyrénées', 'LRMP'],
  84: ['ARA', 'AURA', 'Auvergne', 'Rhône-Alpes'],
  93: ['PACA', 'Région Sud', 'Sud'],
  94: ['Corse'],
}

write(
  'fr-regions.json',
  collection(
    read('regions.geojson').features.map((f) => ({
      type: 'Feature',
      properties: {
        id: f.properties.code,
        fr: f.properties.nom,
        k: [f.properties.code, f.properties.nom, ...(REGION_ALIASES[f.properties.code] ?? [])],
      },
      geometry: geometry(f.geometry, 0.004, 3, 0.002),
    })),
  ),
)

write(
  'fr-departements.json',
  collection(
    read('departements.geojson').features.map((f) => ({
      type: 'Feature',
      properties: {
        id: f.properties.code,
        fr: f.properties.nom,
        k: [f.properties.code, f.properties.nom],
      },
      geometry: geometry(f.geometry, 0.003, 3, 0.001),
    })),
  ),
)

// ── Communes and cities ─────────────────────────────────────────────────────

const round = (v, d) => Math.round(v * 10 ** d) / 10 ** d
write('fr-communes.json', {
  attribution: 'geo.api.gouv.fr — Licence Ouverte 2.0',
  // name, INSEE code, postcodes, latitude, longitude, population
  rows: read('communes.json')
    .filter((c) => c.centre)
    .map((c) => [
      c.nom,
      c.code,
      (c.codesPostaux ?? []).join(' '),
      round(c.centre.coordinates[1], 4),
      round(c.centre.coordinates[0], 4),
      c.population ?? 0,
    ]),
})

const latin = /^[\p{Script=Latin}\p{N}\s'’.\-()]+$/u
const cities = []
for (const line of readFileSync(join(cache, 'cities15000.txt'), 'utf8').split('\n')) {
  const f = line.split('\t')
  if (f.length < 15) continue
  const pop = Number(f[14])
  // France is the communes' file; elsewhere, the cities a business dataset names.
  if (f[8] === 'FR' || pop < 50000) continue
  // Exonyms (Londres, Pékin, Munich) for the largest only: the file stays small.
  const alt =
    pop >= 500000
      ? f[3]
          .split(',')
          .filter((a) => a && a !== f[1] && a !== f[2] && latin.test(a))
          .slice(0, 40)
      : []
  const others = [...new Set([f[2], ...alt].filter((a) => a && a !== f[1]))].join('|')
  cities.push([f[1], others, f[8], round(+f[4], 3), round(+f[5], 3), pop])
}
cities.sort((a, b) => b[5] - a[5])
write('world-cities.json', {
  attribution: 'GeoNames — CC BY 4.0',
  // name, other names (|), country (ISO 3166-1 alpha-2), latitude, longitude, population
  rows: cities,
})

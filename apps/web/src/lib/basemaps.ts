import type { Basemap } from '@eodia/contracts'
import { type RefObject, useLayoutEffect, useState } from 'react'

/**
 * Les fonds de carte : d'où viennent leurs tuiles et comment elles sont teintes, en clair et en
 * sombre — les mêmes pour la carte et pour les miniatures qui permettent de les choisir.
 */

export const OSM_CREDIT =
  '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a>'
export const CARTO_CREDIT = `${OSM_CREDIT} &copy; <a href="https://carto.com/attributions">CARTO</a>`
const TOPO_CREDIT = `${OSM_CREDIT}, SRTM &copy; <a href="https://opentopomap.org">OpenTopoMap</a> (CC-BY-SA)`

export interface TileSource {
  readonly url: string
  readonly attribution: string
  readonly subdomains?: string
  /** The deepest zoom it draws; beyond, its tiles are enlarged. */
  readonly maxNativeZoom?: number
}

const OSM: TileSource = {
  url: 'https://tile.openstreetmap.org/{z}/{x}/{y}.png',
  attribution: OSM_CREDIT,
}
const TOPO: TileSource = {
  url: 'https://{s}.tile.opentopomap.org/{z}/{x}/{y}.png',
  attribution: TOPO_CREDIT,
  subdomains: 'abc',
  maxNativeZoom: 17,
}

/** The tiles of a basemap — the plain one is CARTO's when the instance has its key. */
export function tileSource(
  basemap: Basemap,
  carto: string | null,
  dark: boolean,
): TileSource | null {
  if (basemap === 'none') return null
  if (basemap === 'topo') return TOPO
  if (basemap === 'plain' && carto) {
    return {
      url: `https://basemaps.cartocdn.com/rastertiles/${dark ? 'dark' : 'light'}_nolabels/{z}/{x}/{y}{r}.png?key=${encodeURIComponent(carto)}`,
      attribution: CARTO_CREDIT,
    }
  }
  return OSM
}

/** OpenStreetMap has no dark tiles: its light ones, turned. */
const TURNED = 'invert(1) hue-rotate(180deg)'

/** How a basemap's tiles are restyled — CARTO's plain ones come in both already. */
export function tileLook(
  basemap: Basemap,
  dark: boolean,
  carto: boolean,
  tint: string,
): { filter?: string; opacity?: number } {
  switch (basemap) {
    case 'plain':
      if (carto) return {}
      return dark
        ? { filter: 'grayscale(1) invert(1) brightness(0.78) contrast(0.8)' }
        : { filter: 'grayscale(1) brightness(1.08) contrast(0.82)', opacity: 0.85 }
    case 'tinted':
      return { filter: `url(#${tint})` }
    case 'osm':
      return dark ? { filter: `${TURNED} brightness(0.9) contrast(0.85) saturate(0.6)` } : {}
    case 'soft':
      return dark
        ? { filter: `${TURNED} brightness(0.85) contrast(0.8) saturate(0.35)` }
        : { filter: 'saturate(0.45) brightness(1.05) contrast(0.88)' }
    case 'topo':
      return dark
        ? { filter: `${TURNED} brightness(0.85) contrast(0.85) saturate(0.5)` }
        : { filter: 'saturate(0.85) contrast(0.92)' }
    default:
      return {}
  }
}

let canvas: CanvasRenderingContext2D | null | undefined

/** A CSS colour — `oklch(…)` included — as red, green and blue from 0 to 1. */
function rgb(css: string): [number, number, number] | null {
  if (canvas === undefined) {
    const c = document.createElement('canvas')
    c.width = c.height = 1
    canvas = c.getContext('2d', { willReadFrequently: true })
  }
  if (!canvas || !css) return null
  canvas.clearRect(0, 0, 1, 1)
  canvas.fillStyle = '#000'
  canvas.fillStyle = css
  canvas.fillRect(0, 0, 1, 1)
  const [r = 0, g = 0, b = 0] = canvas.getImageData(0, 0, 1, 1).data
  return [r / 255, g / 255, b / 255]
}

const mix = (a: readonly number[], b: readonly number[], t: number) =>
  a.map((v, i) => v + ((b[i] ?? 0) - v) * t)

/** The tinted basemap's two inks per channel: the dark of the map, then its light. */
export type Duotone = readonly [
  readonly [number, number],
  readonly [number, number],
  readonly [number, number],
]

/**
 * The tinted basemap's colours, from the accent, the text and the background around `el`: the
 * map's light becomes the background faintly tinted, its dark the accent deepened by the text —
 * so in dark mode, where the background is dark, it turns over by itself.
 */
export function useDuotone(el: RefObject<HTMLElement | null>, dark: boolean): Duotone | null {
  const [tone, setTone] = useState<Duotone | null>(null)
  // Read on every render: the accent changes with the theme, which says nothing when it does.
  useLayoutEffect(() => {
    if (!el.current) return
    const css = getComputedStyle(el.current)
    const accent = rgb(css.getPropertyValue('--primary').trim())
    const fg = rgb(css.getPropertyValue('--foreground').trim())
    const bg = rgb(css.getPropertyValue('--background').trim())
    if (!accent || !fg || !bg) return
    const ink = mix(accent, fg, dark ? 0.25 : 0.35)
    const paper = mix(bg, accent, 0.1)
    const next = [0, 1, 2].map((i) => [ink[i] ?? 0, paper[i] ?? 1]) as unknown as Duotone
    setTone((prev) => (prev && JSON.stringify(prev) === JSON.stringify(next) ? prev : next))
  })
  return tone
}

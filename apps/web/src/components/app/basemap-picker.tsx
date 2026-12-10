'use client'

import { BASEMAPS, type Basemap } from '@eodia/contracts'
import { Check } from 'lucide-react'
import { type CSSProperties, useId, useRef } from 'react'
import { type Duotone, tileLook, tileSource, useDuotone } from '@/lib/basemaps'
import { $t } from '@/lib/i18n'
import { useIsDark } from '@/lib/theme'
import { cn } from '@/lib/utils'

/** A filter id usable in `url(#…)`: React's own carry colons. */
export function useFilterId(): string {
  return `tint${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`
}

/** The tinted basemap's SVG filter: grey, then from the map's dark to its light in two inks. */
export function DuotoneFilter({ id, tone }: { id: string; tone: Duotone | null }) {
  if (!tone) return null
  const row = '0.2126 0.7152 0.0722 0 0'
  return (
    <svg aria-hidden="true" width="0" height="0" className="pointer-events-none absolute">
      <filter id={id} colorInterpolationFilters="sRGB">
        <feColorMatrix type="matrix" values={`${row} ${row} ${row} 0 0 0 1 0`} />
        <feComponentTransfer>
          <feFuncR type="table" tableValues={tone[0].join(' ')} />
          <feFuncG type="table" tableValues={tone[1].join(' ')} />
          <feFuncB type="table" tableValues={tone[2].join(' ')} />
        </feComponentTransfer>
      </filter>
    </svg>
  )
}

export const basemapName = (b: Basemap): string =>
  ({
    plain: $t('Sobre'),
    tinted: $t('Teinté'),
    osm: $t('Plan OSM'),
    soft: $t('Pastel'),
    topo: $t('Relief'),
    none: $t('Aucun'),
  })[b]

const basemapHint = (b: Basemap): string =>
  ({
    plain: $t('Gris discret, en clair comme en sombre'),
    tinted: $t('Aux couleurs du thème'),
    osm: $t('OpenStreetMap : le plan en couleurs, avec ses rues et ses villes'),
    soft: $t('Le plan en couleurs adoucies'),
    topo: $t('Le relief et les courbes de niveau'),
    none: $t('Les zones seules, sans fond'),
  })[b]

// The middle of France, at zoom 6: four tiles, centred on it (in tiles, from their top left).
const ZOOM = 6
const ORIGIN = [31, 22] as const
const CENTRE = [1.43, 0.61] as const
const TILES = [
  [31, 22],
  [32, 22],
  [31, 23],
  [32, 23],
] as const
const SIZE = 128

function tileUrl(template: string, x: number, y: number, subdomains?: string): string {
  return template
    .replace('{s}', subdomains?.[0] ?? 'a')
    .replace('{z}', String(ZOOM))
    .replace('{x}', String(x))
    .replace('{y}', String(y))
    .replace('{r}', '')
}

/** A basemap in miniature, as the maps would wear it now. */
function Thumbnail({
  basemap,
  carto,
  dark,
  tint,
}: {
  basemap: Basemap
  carto: string | null
  dark: boolean
  tint: string
}) {
  const source = tileSource(basemap, carto, dark)
  if (!source) {
    return (
      <div className="absolute inset-0 bg-muted/60 bg-[radial-gradient(circle,var(--border)_1px,transparent_1px)] bg-[length:8px_8px]">
        <svg
          viewBox="0 0 60 40"
          className="absolute inset-0 m-auto h-3/4 text-primary/50"
          aria-hidden="true"
        >
          <path
            d="M22 4l9 3 8-2 6 7-2 7 5 6-4 9-10 2-6 4-9-3-6-7 2-8-5-6 5-6z"
            fill="currentColor"
            fillOpacity={0.25}
            stroke="currentColor"
            strokeWidth={1}
          />
        </svg>
      </div>
    )
  }
  const look = tileLook(basemap, dark, !!carto, tint)
  return (
    <div
      className="absolute"
      style={{
        width: SIZE * 2,
        height: SIZE * 2,
        left: `calc(50% - ${Math.round(CENTRE[0] * SIZE)}px)`,
        top: `calc(50% - ${Math.round(CENTRE[1] * SIZE)}px)`,
        ...(look.filter ? { filter: look.filter } : {}),
        ...(look.opacity !== undefined ? { opacity: look.opacity } : {}),
      }}
    >
      {TILES.map(([x, y]) => (
        <img
          key={`${x}-${y}`}
          src={tileUrl(source.url, x, y, source.subdomains)}
          alt=""
          loading="lazy"
          draggable={false}
          crossOrigin="anonymous"
          className="absolute max-w-none select-none"
          style={{
            width: SIZE,
            height: SIZE,
            left: (x - ORIGIN[0]) * SIZE,
            top: (y - ORIGIN[1]) * SIZE,
          }}
        />
      ))}
    </div>
  )
}

/**
 * The basemaps, each shown in miniature in the page's light or dark. With `inherit`, the first,
 * « Thème », chooses none: the map follows its theme's (else the plain one).
 */
export function BasemapPicker({
  value,
  onChange,
  inherit,
  carto,
  accent,
  className,
}: {
  value: Basemap | undefined
  onChange: (b: Basemap | undefined) => void
  /** The basemap of the theme, offered as the first choice. */
  inherit?: { readonly basemap: Basemap; readonly name?: string | undefined }
  carto: string | null
  /** The accent the tinted one takes, when it is not the page's. */
  accent?: string | undefined
  className?: string
}) {
  const dark = useIsDark()
  const box = useRef<HTMLDivElement>(null)
  const tint = useFilterId()
  const tone = useDuotone(box, dark)
  const chosen = inherit ? value : (value ?? 'plain')
  const tile = (
    key: string,
    basemap: Basemap,
    label: string,
    hint: string,
    on: boolean,
    pick: () => void,
  ) => (
    <button
      key={key}
      type="button"
      role="radio"
      aria-checked={on}
      title={hint}
      onClick={pick}
      className={cn(
        'group flex min-w-0 flex-col overflow-hidden rounded-lg border bg-background text-left transition',
        'hover:border-foreground/30 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
        on && 'border-primary ring-1 ring-primary',
      )}
    >
      <span className="relative block h-14 overflow-hidden bg-muted">
        <Thumbnail basemap={basemap} carto={carto} dark={dark} tint={tint} />
        {on ? (
          <span className="absolute top-1 right-1 grid size-4 place-items-center rounded-full bg-primary text-primary-foreground shadow">
            <Check className="size-3" strokeWidth={3} />
          </span>
        ) : null}
      </span>
      <span className="flex min-w-0 flex-col px-1.5 py-1">
        <span className={cn('truncate text-[11px] font-medium', on && 'text-primary')}>
          {label}
        </span>
        {key === 'theme' ? (
          <span className="truncate text-[10px] text-muted-foreground">{basemapName(basemap)}</span>
        ) : null}
      </span>
    </button>
  )
  return (
    <div
      ref={box}
      role="radiogroup"
      aria-label={$t('Fond de carte')}
      className={cn('relative grid grid-cols-3 gap-1.5', className)}
      style={accent ? ({ '--primary': accent } as CSSProperties) : undefined}
    >
      <DuotoneFilter id={tint} tone={tone} />
      {inherit
        ? tile(
            'theme',
            inherit.basemap,
            $t('Thème'),
            inherit.name
              ? $t('Celui du thème « {theme} »', { theme: inherit.name })
              : $t('Celui du thème'),
            chosen === undefined,
            () => onChange(undefined),
          )
        : null}
      {BASEMAPS.map((b) =>
        tile(b, b, basemapName(b), basemapHint(b), chosen === b, () => onChange(b)),
      )}
    </div>
  )
}

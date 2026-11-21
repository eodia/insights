'use client'

import type { VisualizationType } from '@eodia/contracts'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'

const BARS = [0.55, 0.8, 0.42, 0.68, 0.92, 0.6, 0.74, 0.48]
const ROWS = [0.9, 0.72, 0.6, 0.48, 0.36]
const BLOCK = 'rounded-md bg-foreground/[0.09]'

/** A line's shape, across the box: a few rises and falls. */
const WAVE = 'M0 70 L14 52 L28 60 L42 34 L56 44 L70 22 L84 30 L100 14'

/**
 * What a chart will look like, while its data comes: its bars, its line, its ring, its number —
 * greyed and breathing. Without a type known yet, plain bars.
 */
export function ChartSkeleton({
  type,
  className,
}: {
  type?: VisualizationType | undefined
  className?: string
}) {
  return (
    <div
      role="status"
      aria-label={$t('Chargement…')}
      className={cn('flex size-full min-h-0 motion-safe:animate-pulse', className)}
    >
      <Shape type={type} />
    </div>
  )
}

function Shape({ type }: { type: VisualizationType | undefined }) {
  switch (type) {
    case 'scalar':
    case 'trend':
      return (
        <div className="m-auto flex w-full flex-col items-center gap-2.5">
          <div className={cn(BLOCK, 'h-9 w-2/5 max-w-40 rounded-lg')} />
          {type === 'trend' ? <div className={cn(BLOCK, 'h-3 w-1/4 max-w-24')} /> : null}
        </div>
      )
    case 'progress':
      return (
        <div className="m-auto flex w-full flex-col gap-3 px-2">
          <div className={cn(BLOCK, 'h-7 w-1/3 rounded-lg')} />
          <div className="h-3 w-full rounded-full bg-foreground/[0.05]">
            <div className="h-full w-3/5 rounded-full bg-foreground/[0.09]" />
          </div>
        </div>
      )
    case 'gauge':
      return (
        <svg
          viewBox="0 0 100 60"
          className="m-auto h-full max-h-40 w-full text-foreground/[0.09]"
          aria-hidden
        >
          <path
            d="M12 54 A38 38 0 0 1 88 54"
            fill="none"
            stroke="currentColor"
            strokeWidth="10"
            strokeLinecap="round"
            opacity="0.55"
          />
          <path
            d="M12 54 A38 38 0 0 1 62 18"
            fill="none"
            stroke="currentColor"
            strokeWidth="10"
            strokeLinecap="round"
          />
        </svg>
      )
    case 'pie':
    case 'polar':
      return (
        <svg
          viewBox="0 0 100 100"
          className="m-auto h-full max-h-48 w-full text-foreground/[0.09]"
          aria-hidden
        >
          <circle
            cx="50"
            cy="50"
            r="34"
            fill="none"
            stroke="currentColor"
            strokeWidth="16"
            opacity="0.55"
          />
          <circle
            cx="50"
            cy="50"
            r="34"
            fill="none"
            stroke="currentColor"
            strokeWidth="16"
            strokeDasharray="120 214"
            transform="rotate(-90 50 50)"
          />
        </svg>
      )
    case 'radar':
      return (
        <svg
          viewBox="0 0 100 100"
          className="m-auto h-full max-h-48 w-full text-foreground/[0.09]"
          aria-hidden
        >
          <polygon
            points="50,8 90,36 76,86 24,86 10,36"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
          />
          <polygon points="50,26 74,40 64,70 34,74 26,42" fill="currentColor" />
        </svg>
      )
    case 'line':
    case 'line_race':
    case 'area':
    case 'candlestick':
      return (
        <Axes>
          <svg
            viewBox="0 0 100 80"
            preserveAspectRatio="none"
            className="size-full text-foreground/[0.09]"
            aria-hidden
          >
            {type === 'area' ? (
              <path d={`${WAVE} L100 80 L0 80 Z`} fill="currentColor" opacity="0.6" />
            ) : null}
            <path
              d={WAVE}
              fill="none"
              stroke="currentColor"
              strokeWidth="3"
              vectorEffect="non-scaling-stroke"
              strokeLinejoin="round"
              strokeLinecap="round"
            />
          </svg>
        </Axes>
      )
    case 'scatter':
    case 'bubble':
      return (
        <Axes>
          <svg
            viewBox="0 0 100 80"
            preserveAspectRatio="none"
            className="size-full text-foreground/[0.09]"
            aria-hidden
          >
            {[
              [12, 62, 3],
              [24, 48, 5],
              [36, 56, 4],
              [48, 30, 6],
              [60, 40, 3],
              [72, 20, 5],
              [86, 28, 4],
            ].map(([x, y, r]) => (
              <circle
                key={`${x}`}
                cx={x}
                cy={y}
                r={type === 'bubble' ? (r ?? 4) * 1.4 : 3}
                fill="currentColor"
              />
            ))}
          </svg>
        </Axes>
      )
    case 'row':
    case 'funnel':
      return (
        <div
          className={cn(
            'flex size-full flex-col justify-center gap-2 py-1',
            type === 'funnel' && 'items-center',
          )}
        >
          {ROWS.map((w, i) => (
            <div
              key={i}
              className={cn(BLOCK, 'h-[14%] max-h-6 rounded-sm')}
              style={{ width: `${w * 100}%` }}
            />
          ))}
        </div>
      )
    case 'table':
    case 'pivot':
      return (
        <div className="flex size-full flex-col gap-2 overflow-hidden">
          <div className="h-5 shrink-0 rounded-md bg-foreground/[0.09]" />
          {[0.85, 0.7, 0.9, 0.6, 0.78, 0.66, 0.82, 0.72].map((w, i) => (
            <div key={i} className="flex shrink-0 gap-3">
              <div
                className="h-3.5 flex-[3] rounded bg-foreground/[0.06]"
                style={{ maxWidth: `${w * 45}%` }}
              />
              <div className="h-3.5 flex-1 rounded bg-foreground/[0.06]" />
              <div className="h-3.5 flex-1 rounded bg-foreground/[0.06]" />
            </div>
          ))}
        </div>
      )
    case 'treemap':
      return (
        <div className="grid size-full grid-cols-4 grid-rows-3 gap-1">
          <div className={cn(BLOCK, 'col-span-2 row-span-3')} />
          <div className={cn(BLOCK, 'col-span-2 row-span-2 opacity-80')} />
          <div className={cn(BLOCK, 'opacity-60')} />
          <div className={cn(BLOCK, 'opacity-50')} />
        </div>
      )
    case 'calendar':
      return (
        <div className="m-auto grid w-full grid-cols-[repeat(18,minmax(0,1fr))] gap-1">
          {Array.from({ length: 18 * 7 }, (_, i) => (
            <div
              key={i}
              className="aspect-square rounded-[2px] bg-foreground/[0.09]"
              style={{ opacity: 0.35 + ((i * 7) % 5) / 8 }}
            />
          ))}
        </div>
      )
    case 'sankey':
      return (
        <svg
          viewBox="0 0 100 80"
          preserveAspectRatio="none"
          className="size-full text-foreground/[0.09]"
          aria-hidden
        >
          <rect x="2" y="6" width="6" height="68" rx="1.5" fill="currentColor" />
          <rect x="92" y="4" width="6" height="30" rx="1.5" fill="currentColor" />
          <rect x="92" y="42" width="6" height="34" rx="1.5" fill="currentColor" />
          <path
            d="M8 6 C50 6 50 4 92 4 L92 34 C50 34 50 40 8 40 Z"
            fill="currentColor"
            opacity="0.5"
          />
          <path
            d="M8 40 C50 40 50 42 92 42 L92 76 C50 76 50 74 8 74 Z"
            fill="currentColor"
            opacity="0.35"
          />
        </svg>
      )
    case 'map':
      return <div className={cn(BLOCK, 'size-full rounded-lg opacity-70')} />
    default:
      return (
        <Axes>
          <div className="flex size-full items-end gap-[6%] px-[3%]">
            {BARS.map((h, i) => (
              <div
                key={i}
                className="flex-1 rounded-t-sm bg-foreground/[0.09]"
                style={{ height: `${h * 100}%` }}
              />
            ))}
          </div>
        </Axes>
      )
  }
}

/** A chart's frame: its value axis on the left, its category axis under it. */
function Axes({ children }: { children: React.ReactNode }) {
  return (
    <div className="flex size-full min-h-0 gap-2">
      <div className="flex w-6 shrink-0 flex-col justify-between py-1">
        {[0, 1, 2, 3].map((i) => (
          <div key={i} className="h-2 rounded bg-foreground/[0.06]" />
        ))}
      </div>
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="min-h-0 flex-1 border-b border-foreground/10">{children}</div>
        <div className="flex shrink-0 justify-around pt-1.5">
          {[0, 1, 2, 3, 4].map((i) => (
            <div key={i} className="h-2 w-[10%] rounded bg-foreground/[0.06]" />
          ))}
        </div>
      </div>
    </div>
  )
}

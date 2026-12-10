'use client'

import type { ECElementEvent, EChartsOption } from 'echarts'
import {
  BarChart,
  CandlestickChart,
  CustomChart,
  FunnelChart,
  GaugeChart,
  GraphChart,
  HeatmapChart,
  LineChart,
  MapChart,
  PieChart,
  RadarChart,
  SankeyChart,
  ScatterChart,
  SunburstChart,
  TreemapChart,
} from 'echarts/charts'
import {
  CalendarComponent,
  DataZoomComponent,
  GeoComponent,
  GraphicComponent,
  GridComponent,
  LegendComponent,
  MarkAreaComponent,
  MarkLineComponent,
  MarkPointComponent,
  PolarComponent,
  RadarComponent,
  TimelineComponent,
  TitleComponent,
  TooltipComponent,
  VisualMapComponent,
} from 'echarts/components'
import * as echarts from 'echarts/core'
import { SVGRenderer } from 'echarts/renderers'
import { ZoomOut } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { $t } from '@/lib/i18n'
import { cn } from '@/lib/utils'

/**
 * One chart, drawn by echarts — only the pieces the dashboards use, rendered in SVG: crisp
 * text at any zoom, and light enough for a dashboard of twenty cards. The options come
 * whole from `lib/analytics/charts.ts`; this only draws them, follows its box's size, and
 * hands a click — or a right click — back.
 */

echarts.use([
  CandlestickChart,
  SankeyChart,
  CustomChart,
  GraphChart,
  PolarComponent,
  HeatmapChart,
  SunburstChart,
  TreemapChart,
  CalendarComponent,
  RadarChart,
  RadarComponent,
  MarkPointComponent,
  MarkAreaComponent,
  BarChart,
  LineChart,
  PieChart,
  ScatterChart,
  FunnelChart,
  GaugeChart,
  MapChart,
  GridComponent,
  GraphicComponent,
  TimelineComponent,
  TooltipComponent,
  LegendComponent,
  TitleComponent,
  MarkLineComponent,
  DataZoomComponent,
  VisualMapComponent,
  GeoComponent,
  SVGRenderer,
])

/**
 * What makes two options the same chart: their components and their series (type, name,
 * stack, coordinate system). With the same shape, only the data changed — it is merged, and
 * ECharts animates the marks from their old values to the new ones.
 */
function shapeOf(option: EChartsOption): string {
  const o = option as Record<string, unknown>
  if (o.baseOption !== undefined) return `timeline:${Math.random()}`
  const list = (v: unknown) =>
    (Array.isArray(v) ? v : v === undefined ? [] : [v]) as Record<string, unknown>[]
  return JSON.stringify({
    keys: Object.keys(o)
      .filter((k) => o[k] !== undefined)
      .sort(),
    series: list(o.series).map((s) => [s.type, s.name, s.stack, s.coordinateSystem]),
    axes: [...list(o.xAxis), ...list(o.yAxis)].map((a) => a.type),
  })
}

/**
 * Each series named by its rank and name: merged with the same ones, its marks move from their old
 * values to the new (a filter) rather than being drawn anew.
 */
function withSeriesIds(option: EChartsOption): EChartsOption {
  const o = option as Record<string, unknown>
  if (!Array.isArray(o.series)) return option
  const series = (o.series as Record<string, unknown>[]).map((s, i) =>
    s.id === undefined ? { ...s, id: `${i}:${String(s.type)}:${String(s.name ?? '')}` } : s,
  )
  return { ...option, series } as EChartsOption
}

/**
 * A chart on axes zooms with the mouse: Ctrl + wheel (a pinch on a touchpad) along its categories
 * or its dates — both axes for a cloud of points —, then a drag moves along. The wheel alone still
 * scrolls the page: a dashboard is read by scrolling past its charts.
 */
function withZoom(option: EChartsOption): EChartsOption {
  const o = option as Record<string, unknown>
  const one = (v: unknown) =>
    (Array.isArray(v) ? (v.length === 1 ? v[0] : undefined) : v) as { type?: string } | undefined
  const x = one(o.xAxis)
  // Two value axes, left and right: the zoom runs along the categories all the same.
  const y = Array.isArray(o.yAxis) && o.yAxis.length === 2 ? one(o.yAxis[0]) : one(o.yAxis)
  if (o.baseOption !== undefined || x === undefined || y === undefined) return option
  const mouse = {
    type: 'inside',
    zoomOnMouseWheel: 'ctrl',
    moveOnMouseWheel: false,
    moveOnMouseMove: true,
    preventDefaultMouseMove: false,
  }
  if (o.dataZoom !== undefined) {
    const list = (Array.isArray(o.dataZoom) ? o.dataZoom : [o.dataZoom]) as Record<
      string,
      unknown
    >[]
    return {
      ...option,
      dataZoom: list.map((z) => (z.type === 'inside' ? { ...z, ...mouse } : z)),
    } as EChartsOption
  }
  // Framed, not filtered: the marks keep their rank, which the tooltips and the clicks read.
  const frame = { ...mouse, filterMode: 'none' }
  const along = (a: { type?: string }) => a.type === 'category' || a.type === 'time'
  const dataZoom = along(x)
    ? [{ ...frame, xAxisIndex: 0 }]
    : along(y)
      ? [{ ...frame, yAxisIndex: 0 }]
      : [
          { ...frame, xAxisIndex: 0 },
          { ...frame, yAxisIndex: 0 },
        ]
  return { ...option, dataZoom } as EChartsOption
}

/** A map's regions, registered once for every chart that draws it. */
export function registerMap(name: string, geo: unknown): void {
  if (echarts.getMap(name) !== undefined && echarts.getMap(name) !== null) return
  echarts.registerMap(name, geo as Parameters<typeof echarts.registerMap>[1])
}

export function EChart({
  option,
  onClick,
  onContextMenu,
  onAxisContextMenu,
  onBandClick,
  className,
  label,
}: {
  readonly option: EChartsOption
  readonly onClick?: (event: ECElementEvent) => void
  /** A right click on a mark: the browser's own menu gives way to the one this opens. */
  readonly onContextMenu?: (event: ECElementEvent) => void
  /**
   * A right click beside the marks, on the period the axis tooltip shows: a point of a line is
   * a small target; the period under the pointer is not.
   */
  readonly onAxisContextMenu?: (dataIndex: number, at: { x: number; y: number }) => void
  /**
   * A click beside the marks, in the band of a category: its rank on the axis — `y` for
   * horizontal bars. A thin bar is a small target; its whole band is not.
   */
  readonly onBandClick?: {
    readonly axis: 'x' | 'y'
    readonly handle: (index: number, at: { x: number; y: number }) => void
  }
  readonly className?: string
  /** What the chart shows, for whoever cannot see it. */
  readonly label?: string
}) {
  const host = useRef<HTMLDivElement>(null)
  const chart = useRef<echarts.ECharts | null>(null)
  const click = useRef(onClick)
  click.current = onClick
  const menu = useRef(onContextMenu)
  menu.current = onContextMenu
  const axisMenu = useRef(onAxisContextMenu)
  axisMenu.current = onAxisContextMenu
  const band = useRef(onBandClick)
  band.current = onBandClick
  const shape = useRef<string | null>(null)
  const [zoomed, setZoomed] = useState(false)
  const waiting = useRef<typeof option | null>(null)

  useEffect(() => {
    const element = host.current
    if (element === null) return
    const instance = echarts.init(element, undefined, { renderer: 'svg' })
    chart.current = instance
    // A new instance (React mounts twice in development) has drawn nothing yet.
    shape.current = null
    waiting.current = null
    instance.on('click', (event) => click.current?.(event as ECElementEvent))
    instance.on('datazoom', () => {
      const zooms =
        (instance.getOption() as { dataZoom?: { start?: number; end?: number }[] }).dataZoom ?? []
      setZoomed(zooms.some((z) => (z.start ?? 0) > 0 || (z.end ?? 100) < 100))
    })
    // The mouse event a mark answered, so that the axis does not answer it a second time.
    let answered: unknown = null
    instance.on('contextmenu', (event) => {
      const open = menu.current
      if (open === undefined) return
      answered = event.event
      ;(event.event?.event as unknown as MouseEvent | undefined)?.preventDefault()
      // The tooltip would cover the menu.
      instance.dispatchAction({ type: 'hideTip' })
      open(event as ECElementEvent)
    })
    // The period the axis tooltip shows, as long as it shows one.
    let tip: number | null = null
    // Whether a tooltip shows, axis or mark: what the guards against a lingering one read.
    let shown = false
    instance.on('showTip', (event) => {
      const index = (event as { dataIndex?: number }).dataIndex
      tip = typeof index === 'number' ? index : null
      shown = true
    })
    instance.on('hideTip', () => {
      tip = null
      shown = false
    })
    instance.getZr().on('contextmenu', (event) => {
      const open = axisMenu.current
      const index = tip
      if (
        open === undefined ||
        index === null ||
        !instance.containPixel({ gridIndex: 0 }, [event.offsetX, event.offsetY])
      )
        return
      const native = event.event as unknown as MouseEvent
      native.preventDefault()
      // After the marks: one that was right-clicked has opened its own menu.
      queueMicrotask(() => {
        if (answered === event) return
        instance.dispatchAction({ type: 'hideTip' })
        open(index, { x: native.clientX, y: native.clientY })
      })
    })
    instance.getZr().on('click', (event) => {
      const current = band.current
      // A mark answers through `click`; only the empty band is read here.
      if (current === undefined || (event.target !== undefined && event.target !== null)) return
      const point = [event.offsetX, event.offsetY]
      if (!instance.containPixel({ gridIndex: 0 }, point)) return
      const values = instance.convertFromPixel({ gridIndex: 0 }, point) as number[] | number
      const index = Array.isArray(values) ? values[current.axis === 'x' ? 0 : 1] : values
      const native = event.event as unknown as MouseEvent
      if (typeof index === 'number' && Number.isFinite(index)) {
        current.handle(Math.round(index), { x: native.clientX, y: native.clientY })
      }
    })
    // Resized only when the size truly changes: the observer's first call, at once, would
    // redraw the chart without animation — its bars appearing whole instead of growing.
    let size = `${element.clientWidth}x${element.clientHeight}`
    const observer = new ResizeObserver(() => {
      const now = `${element.clientWidth}x${element.clientHeight}`
      if (now === size) return
      size = now
      instance.resize()
      // Drawn at last: the option waited for a size, so that it is drawn — and animated — once.
      if (waiting.current && element.clientWidth > 0 && element.clientHeight > 0) {
        const next = waiting.current
        waiting.current = null
        instance.setOption(withZoom(withSeriesIds(next)), { notMerge: true })
      }
    })
    observer.observe(element)
    // The tooltip lives out of the card (`appendTo`): ECharts can miss the pointer leaving — a
    // quick exit, a scroll that moves the chart away, the window losing focus — and leave it shown.
    const hide = () => {
      if (shown && !instance.isDisposed()) instance.dispatchAction({ type: 'hideTip' })
    }
    const away = (e: PointerEvent) => {
      if (shown && !(e.target instanceof Node && element.contains(e.target))) hide()
    }
    element.addEventListener('pointerleave', hide)
    document.addEventListener('pointermove', away, { passive: true })
    window.addEventListener('scroll', hide, { capture: true, passive: true })
    window.addEventListener('blur', hide)
    return () => {
      element.removeEventListener('pointerleave', hide)
      document.removeEventListener('pointermove', away)
      window.removeEventListener('scroll', hide, { capture: true })
      window.removeEventListener('blur', hide)
      observer.disconnect()
      instance.dispose()
      chart.current = null
    }
  }, [])

  // New data for the same chart moves its marks (ECharts' dynamic data); another chart is drawn anew.
  useEffect(() => {
    const instance = chart.current
    const element = host.current
    if (instance === null || element === null) return
    const next = shapeOf(option)
    // No size yet (a card being laid out): drawn when it has one, not now and again on resizing.
    if (shape.current === null && (element.clientWidth === 0 || element.clientHeight === 0)) {
      waiting.current = option
      shape.current = next
      return
    }
    if (waiting.current) {
      waiting.current = option
      return
    }
    if (next !== shape.current) setZoomed(false)
    instance.setOption(
      withZoom(withSeriesIds(option)),
      next === shape.current ? { notMerge: false, replaceMerge: ['series'] } : { notMerge: true },
    )
    shape.current = next
  }, [option])

  const unzoom = () => {
    const instance = chart.current
    if (instance === null) return
    const zooms = (instance.getOption() as { dataZoom?: unknown[] }).dataZoom ?? []
    zooms.forEach((_, dataZoomIndex) =>
      instance.dispatchAction({ type: 'dataZoom', dataZoomIndex, start: 0, end: 100 }),
    )
    setZoomed(false)
  }

  return (
    <div className={cn('relative size-full min-h-0', className)}>
      <div
        ref={host}
        role="img"
        aria-label={label}
        className={cn(
          'absolute inset-0',
          (onClick !== undefined || onBandClick !== undefined) && '[&_path]:cursor-pointer',
        )}
      />
      {zoomed ? (
        <button
          type="button"
          onClick={unzoom}
          className="absolute top-1 right-1 z-10 inline-flex items-center gap-1 rounded-md border bg-background/90 px-2 py-1 text-xs font-medium text-muted-foreground shadow-sm backdrop-blur transition-colors hover:text-foreground"
        >
          <ZoomOut className="size-3.5" /> {$t('Réinitialiser le zoom')}
        </button>
      ) : null}
    </div>
  )
}

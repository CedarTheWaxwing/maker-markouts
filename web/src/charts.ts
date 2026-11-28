import { ColorType, createChart, type DeepPartial, type ChartOptions } from 'lightweight-charts'

export type ChartColors = {
  ink: string
  muted: string
  rule: string
  sheet: string
  good: string
  bad: string
  grid: string
}

const FALLBACK: ChartColors = {
  ink: '#14202b',
  muted: '#5d6977',
  rule: '#c9d1da',
  sheet: '#f8f9fb',
  good: '#2453a6',
  bad: '#b3264a',
  grid: '#e3e8ee',
}

/** Read live CSS tokens so charts follow the active theme. */
export function readColors(): ChartColors {
  const s = getComputedStyle(document.documentElement)
  const get = (name: string, fallback: string) => {
    const v = s.getPropertyValue(name).trim()
    return v || fallback
  }
  return {
    ink: get('--ink', FALLBACK.ink),
    muted: get('--muted', FALLBACK.muted),
    rule: get('--rule', FALLBACK.rule),
    sheet: get('--sheet', FALLBACK.sheet),
    good: get('--good', FALLBACK.good),
    bad: get('--bad', FALLBACK.bad),
    grid: get('--chart-grid', FALLBACK.grid),
  }
}

/** @deprecated Prefer readColors() so themes apply. */
export const colors = FALLBACK

export function withAlpha(hex: string, a: number): string {
  const raw = hex.trim().replace('#', '')
  const full =
    raw.length === 3
      ? raw
          .split('')
          .map((c) => c + c)
          .join('')
      : raw
  if (full.length !== 6 || Number.isNaN(Number.parseInt(full, 16))) return `rgba(0,0,0,${a})`
  const r = Number.parseInt(full.slice(0, 2), 16)
  const g = Number.parseInt(full.slice(2, 4), 16)
  const b = Number.parseInt(full.slice(4, 6), 16)
  return `rgba(${r},${g},${b},${a})`
}

export function baseOptions(height: number, c: ChartColors = readColors()): DeepPartial<ChartOptions> {
  return {
    height,
    autoSize: true,
    layout: {
      background: { type: ColorType.Solid, color: c.sheet },
      textColor: c.muted,
      fontFamily: "'Geist Mono', ui-monospace, monospace",
      fontSize: 12,
      attributionLogo: true,
    },
    grid: { vertLines: { color: c.grid }, horzLines: { color: c.grid } },
    rightPriceScale: { borderColor: c.rule },
    timeScale: { borderColor: c.rule, timeVisible: true, secondsVisible: false, fixLeftEdge: true, fixRightEdge: true },
    crosshair: { vertLine: { color: c.muted }, horzLine: { color: c.muted } },
    localization: { locale: 'en-US' },
    // Leave the mouse wheel to the page; drag pans, pinch and axis drag zoom.
    handleScroll: { mouseWheel: false, pressedMouseMove: true, horzTouchDrag: true, vertTouchDrag: false },
    handleScale: { mouseWheel: false, pinch: true, axisPressedMouseMove: true, axisDoubleClickReset: true },
  }
}

/** Fit after layout: with `autoSize`, the first fit can run before the box has its width. */
export function fitWhenSized(chart: { timeScale(): { fitContent(): void } }): () => void {
  chart.timeScale().fitContent()
  const id = requestAnimationFrame(() => chart.timeScale().fitContent())
  return () => cancelAnimationFrame(id)
}

export { createChart }

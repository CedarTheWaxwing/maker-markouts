export function horizonLabel(s: number): string {
  if (s === 0) return 'fill'
  if (s < 60) return `${s}s`
  if (s % 60 === 0) return `${s / 60}m`
  return `${s}s`
}

export function bps(v: number | null | undefined, digits = 1): string {
  if (v === null || v === undefined) return 'n/a'
  const s = Math.abs(v).toFixed(digits)
  return v > 0 ? `+${s}` : v < 0 ? `−${s}` : s
}

export function usd(v: number): string {
  if (v >= 1000) return `$${(v / 1000).toFixed(v >= 10000 ? 0 : 1)}k`
  if (v > 0 && v < 0.01) return '<$0.01'
  return `$${v.toFixed(v < 10 ? 2 : 0)}`
}

export function count(v: number): string {
  return v.toLocaleString('en-US')
}

const day = new Intl.DateTimeFormat('en-US', { month: 'short', day: 'numeric', timeZone: 'UTC' })
const time = new Intl.DateTimeFormat('en-US', {
  month: 'short',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hour12: false,
  timeZone: 'UTC',
})

export function dateRange(a: number | null, b: number | null): string {
  if (a === null || b === null) return ''
  const x = day.format(a * 1000)
  const y = day.format(b * 1000)
  return x === y ? x : `${x} to ${y}`
}

export function fillTime(ts: number): string {
  return `${time.format(ts * 1000)} UTC`
}

export function price(v: number): string {
  if (v >= 100) return v.toFixed(2)
  if (v >= 1) return v.toFixed(4)
  return v.toPrecision(4)
}

/** Figures resting on fewer fills than this are shown muted. */
export const MIN_FILLS = 30

export function tone(v: number | null | undefined, epsilon = 0.005): 'good' | 'bad' | 'flat' {
  if (v === null || v === undefined || Math.abs(v) < epsilon) return 'flat'
  return v > 0 ? 'good' : 'bad'
}

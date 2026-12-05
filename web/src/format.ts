export function horizonLabel(s: number): string {
  if (s === 0) return 'fill'
  if (s < 60) return `${s}s`
  if (s % 60 === 0) return `${s / 60}m`
  return `${s}s`
}

/** Signed bps with one decimal: "+1.2", "−0.4". A value that rounds to zero is "0.0", never "−0.0" or "+0.0". */
export function bps(v: number | null | undefined, digits = 1): string {
  if (v === null || v === undefined) return 'n/a'
  const s = Math.abs(v).toFixed(digits)
  if (Number(s) === 0) return s
  return v > 0 ? `+${s}` : `−${s}`
}

/**
 * Compact dollars, the same everywhere: $1.4M, $14M, $893k, $13k, $1.2k, $250, $2.50.
 * One decimal below 10 of a unit, none above; a value that rounds up to the next unit moves to it.
 */
export function usd(v: number): string {
  const sign = v < 0 ? '-' : ''
  const a = Math.abs(v)
  const scaled = (x: number, unit: string) => {
    const s = x.toFixed(x < 9.95 ? 1 : 0)
    return `${sign}$${s.endsWith('.0') ? s.slice(0, -2) : s}${unit}`
  }
  if (a >= 999_500) return scaled(a / 1e6, 'M')
  if (a >= 999.5) return scaled(a / 1e3, 'k')
  if (a > 0 && a < 0.01) return `${sign}<$0.01`
  return `${sign}$${a.toFixed(a < 10 ? 2 : 0)}`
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

export function fillTime(ts: number, zone = true): string {
  return zone ? `${time.format(ts * 1000)} UTC` : time.format(ts * 1000)
}

export function price(v: number): string {
  if (v >= 100) return v.toFixed(2)
  if (v >= 1) return v.toFixed(4)
  return v.toPrecision(4)
}

/** Figures resting on fewer fills than this are shown muted. */
export const MIN_FILLS = 30

/** Colour for a bps figure. Anything that prints as 0.0 is flat, so a grey 0.0 never shows red or blue. */
export function tone(v: number | null | undefined, epsilon = 0.05): 'good' | 'bad' | 'flat' {
  if (v === null || v === undefined || Math.abs(v) < epsilon) return 'flat'
  return v > 0 ? 'good' : 'bad'
}

export function shortDate(ts: number): string {
  return day.format(ts * 1000)
}

const minute = new Intl.DateTimeFormat('en-US', {
  month: 'short',
  day: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
  hour12: false,
  timeZone: 'UTC',
})

/** "Dec 4, 14:37" in UTC, for the "data through" lines. */
export function throughTime(ts: number): string {
  return minute.format(ts * 1000)
}

/** Shown when the newest decoded fill is more than 2 hours older than the venue cutoff. */
export const DECODING_BEHIND_NOTE = 'Decoding is behind; newer fills are still queued.'

/**
 * "Newest decoded fill Dec 5, 03:41 UTC." for next to "Data through", plus the behind note when the
 * indexer says the newest decoded fill is more than 2 hours older than the venue cutoff.
 */
export function freshness(newestDecoded: number | null, behind: boolean): { line: string | null; note: string | null } {
  return {
    line: newestDecoded === null ? null : `Newest decoded fill ${throughTime(newestDecoded)} UTC.`,
    note: behind ? DECODING_BEHIND_NOTE : null,
  }
}

/**
 * Share of listed swaps that are decoded, as a whole percent. Rounds down so a
 * window that isn't finished never reads 100%, and shows "<1" rather than 0 once
 * anything is decoded.
 */
export function pctDecoded(decoded: number, listed: number): string {
  if (listed <= 0) return '0'
  const pct = Math.floor((decoded / listed) * 100)
  return pct === 0 && decoded > 0 ? '<1' : String(pct)
}

/** "3 minutes ago", "5 hours ago", "2 days ago". */
export function timeAgo(ts: number, now = Date.now() / 1000): string {
  const s = Math.max(0, now - ts)
  const unit = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'} ago`
  if (s < 60) return 'just now'
  if (s < 3600) return unit(Math.floor(s / 60), 'minute')
  if (s < 86400) return unit(Math.floor(s / 3600), 'hour')
  return unit(Math.floor(s / 86400), 'day')
}


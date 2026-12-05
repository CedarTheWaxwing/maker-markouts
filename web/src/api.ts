// Types and fetchers for the Rust API (indexer/src/bin/flint-api.rs) and the
// static snapshot (indexer/src/export.rs). Every figure pools all makers: no
// type here carries a maker.

export type HorizonStat = {
  horizon_s: number
  bps: number | null
  mean_bps: number | null
  fills: number
  notional: number
  skipped: number
}

export type PairReport = {
  pair: string
  source: string
  /** Distinct makers that traded the pair. A count only. */
  makers: number
  fills: number
  notional: number
  stats: HorizonStat[]
  /** Whether the headline may name this pair: 3+ makers and 30+ fills. */
  nameable: boolean
  /** Unix seconds this row's data runs up to. Null in the local API (no delay). */
  through: number | null
  /** True when the pair has fewer than 3 makers and runs on the pair delay. */
  pair_delay: boolean
}

export type SizeReport = {
  label: string
  min_usd: number
  max_usd: number | null
  fills: number
  notional: number
  stats: HorizonStat[]
}

/** A pair with no reference price: fill count only. */
export type UnpricedPair = { pair: string; fills: number }

/** A priced or stablecoin pair held back because a single maker traded it: fill count only. */
export type HiddenPair = { pair: string; fills: number; stablecoin: boolean }

/**
 * A dollar stablecoin pair with no time varying reference (USD1, PYUSD, USDE, USDG against USDC).
 * No markouts: only the notional weighted average fill price against $1.00, in bps.
 */
export type StablecoinPair = {
  pair: string
  makers: number
  fills: number
  notional: number
  spread_to_one_bps: number | null
  through: number | null
  pair_delay: boolean
}

export type VenueReport = {
  horizons: number[]
  max_age_s: number
  /** Every decoded fill in the window. */
  fills: number
  /** Distinct makers active in the window. A count only. */
  makers: number
  first_ts: number | null
  last_ts: number | null
  /** Fills on priced pairs: what the headline and the size buckets cover. */
  priced_fills: number
  /** Their notional in USDC. */
  notional: number
  /** Priced pairs with at least two makers. */
  pairs: PairReport[]
  /** Stablecoin pairs with at least two makers: spread to $1, no markouts. */
  stablecoins: StablecoinPair[]
  unpriced: UnpricedPair[]
  /** Single maker pairs, held back from the tables. Priced ones still count in `overall` and `by_size`. */
  hidden: HiddenPair[]
  overall: HorizonStat[]
  /** `overall` without USDT/USDC, combined the same way. Null when USDT/USDC has no scored fill in the window. */
  overall_ex_usdt: HorizonStat[] | null
  /** Size buckets with 30+ fills only. */
  by_size: SizeReport[]
  /** Buckets with 1 to 29 fills, left out of `by_size`. */
  size_buckets_hidden: number
  /** Pairs the headline names as under water: 3+ makers, 30+ fills, every horizon at least 1.0 bps below zero. Often empty. */
  underwater: string[]
  /** Same rule above zero. */
  winning: string[]
  /** Smallest against largest shown size bucket at 5m; the only source for the larger takers line. */
  size_story: SizeStory | null
  /** Unix seconds the venue wide figures run up to. Null in the local API. */
  venue_through: number | null
  /** Unix seconds fills on pairs with fewer than 3 makers run up to. Null in the local API. */
  pair_through: number | null
}

export type SizeStory = {
  /** larger_worse: largest bucket 2+ bps below the smallest. larger_better: 2+ above. neutral: within 2. */
  verdict: 'larger_worse' | 'larger_better' | 'neutral'
  smallest: string
  largest: string
  smallest_bps: number
  largest_bps: number
}

export type FillView = {
  signature: string
  event_index: number
  ts: number
  pair: string
  side: 1 | -1
  price: number
  size: number
  notional: number
  markouts: (number | null)[]
}

export type FillsResponse = {
  horizons: number[]
  max_age_s: number
  fills: FillView[]
  /** Fills in the window left out: no reference price, or a pair with a single maker. */
  left_out: number
  venue_through: number | null
  pair_through: number | null
}

export type Overview = { markouts: VenueReport; fills: FillsResponse }

export type Coverage = {
  indexing: {
    listed: number
    decoded: number
    pending: number
    missing: number
    failed: number
    api_rows: number
    fills: number
    oldest_us: number | null
    newest_us: number | null
  }
  pairs: { pair: string; fills: number; source: string | null }[]
  /** The one date range for collection, decode coverage and priced figures. Unix seconds. */
  window: { start: number; end: number } | null
  /** Unix seconds of the newest decoded swap (before the venue cutoff in the snapshot). */
  newest_decoded: number | null
  /** True when that is more than 2 hours older than the venue cutoff. */
  decoding_behind: boolean
}

export type LiveFill = {
  signature: string
  event_index: number
  ts: number
  pair: string
  side: 1 | -1
  base_atoms: number
  quote_atoms: number
}

async function get<T>(path: string): Promise<T> {
  const res = await fetch(path)
  if (!res.ok) {
    const body = await res.json().catch(() => ({}))
    throw new Error(body.error ?? `${path} returned ${res.status}`)
  }
  return res.json()
}

/** `api`: the local Rust API (default). `static`: prebuilt JSON under /data, no server. */
export const DATA_MODE: 'api' | 'static' = import.meta.env.VITE_DATA_MODE === 'static' ? 'static' : 'api'

export type WindowMeta = { key: string; label: string; start: number | null; end: number; fills: number; makers: number }

export type Meta = {
  generated_at: string
  generated_at_unix: number
  /** Unix seconds: the snapshot holds only fills before this. */
  venue_cutoff: number
  /** Unix seconds: fills on pairs with fewer than 3 makers are held to before this. */
  pair_cutoff: number
  venue_delay_minutes: number
  pair_delay_hours: number
  latest_fill: number | null
  default_window: string
  windows: WindowMeta[]
  pairs: string[]
  horizons: number[]
  /** The last scheduled updates, newest first: counts only. */
  runs: RunStats[]
}

export type RunStats = {
  started_at: number
  seconds: number
  new_listed: number
  fresh_planned: number
  fresh_left: number
  fresh_decoded: number
  backlog_planned: number
  backlog_decoded: number
  failures: number
  new_fills: number
  pending_after: number
  stopped_early: boolean
}

// Static mode reads one window folder at a time (`14d` or `all`).
let windowKey = '14d'
export const setDataWindow = (key: string) => {
  windowKey = key
}

const staticCache = new Map<string, Promise<unknown>>()
function getStatic<T>(path: string): Promise<T> {
  let p = staticCache.get(path)
  if (!p) {
    p = get<T>(`/data/${path}`).catch((e) => {
      staticCache.delete(path)
      throw e
    })
    staticCache.set(path, p)
  }
  return p as Promise<T>
}

const liveApi = {
  overview: () => get<Overview>('/api/overview'),
  coverage: () => get<Coverage>('/api/coverage'),
  health: () => get<{ ok: boolean; live: boolean }>('/api/health'),
  meta: async (): Promise<Meta | null> => null,
}

const staticApi: typeof liveApi = {
  overview: () => getStatic<Overview>(`${windowKey}/overview.json`),
  coverage: () => getStatic<Coverage>(`${windowKey}/coverage.json`),
  // No server, so no live stream.
  health: async () => ({ ok: true, live: false }),
  meta: () => getStatic<Meta>('meta.json'),
}

export const api = DATA_MODE === 'static' ? staticApi : liveApi

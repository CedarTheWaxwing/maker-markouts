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

/** A pair or fill size held back for lack of makers: fill count only. */
export type HiddenGroup = { kind: 'pair' | 'size'; label: string; fills: number }

export type VenueReport = {
  horizons: number[]
  max_age_s: number
  /** Every decoded fill in the window, shown or not. */
  fills: number
  /** Distinct makers active in the window. A count only. */
  makers: number
  first_ts: number | null
  last_ts: number | null
  /** Fills behind the figures: priced, and not held back. */
  shown_fills: number
  notional: number
  pairs: PairReport[]
  unpriced: UnpricedPair[]
  hidden: HiddenGroup[]
  overall: HorizonStat[]
  by_size: SizeReport[]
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
  /** Fills in the window left out: no reference price, or too few makers. */
  left_out: number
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
  cutoff: number
  /** How many days the snapshot trails the build (cutoff = build time minus this). */
  delay_days: number
  collecting_since: number | null
  latest_fill: number | null
  default_window: string
  windows: WindowMeta[]
  pairs: string[]
  horizons: number[]
}

// Static mode reads one window folder at a time (`30d` or `all`).
let windowKey = '30d'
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

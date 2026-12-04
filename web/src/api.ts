// Types and fetchers for the Rust API (indexer/src/bin/flint-api.rs).

export type HorizonStat = {
  horizon_s: number
  bps: number | null
  mean_bps: number | null
  fills: number
  notional: number
  skipped: number
}

export type MakerRow = {
  /** Makers are published by index only, never by wallet address. */
  maker_id: number
  fills: number
  priced_fills: number
  notional: number
  /** Notional on pairs with a reference price; the list is sorted by it. */
  priced_notional: number
  first_ts: number | null
  last_ts: number | null
  pairs: string[]
  horizons: number[]
  markouts: (number | null)[]
}

export type PairReport = {
  pair: string
  source: string | null
  fills: number
  notional: number
  first_ts: number
  last_ts: number
  stats: HorizonStat[]
}

export type MakerReport = {
  maker_id: number
  horizons: number[]
  max_age_s: number
  fills: number
  priced_fills: number
  notional: number
  first_ts: number | null
  last_ts: number | null
  pairs: PairReport[]
  overall: HorizonStat[]
  by_size: SizeReport[]
}

export type SizeReport = {
  label: string
  min_usd: number
  max_usd: number | null
  fills: number
  notional: number
  stats: HorizonStat[]
}

export type FillView = {
  signature: string
  event_index: number
  ts: number
  maker_id: number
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
  /** Fills on unpriced pairs skipped because the maker also has priced ones. */
  unpriced_left_out?: number
}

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
  pairs: { pair: string; fills: number; notional: number; source: string | null }[]
}

/** Realized PnL only: open positions (inventory, cost, mark) are not published. */
export type PnlPoint = { ts: number; realized: number }

export type PairPnl = {
  pair: string
  base: string
  fills: number
  pnl: {
    realized: number
    bought_base: number
    sold_base: number
    series: PnlPoint[]
  }
}

export type ChartData = {
  pair: string
  source: string | null
  prices: [number, number][]
  step_s: number
  fills: { ts: number; side: 1 | -1; price: number; notional: number }[]
}

export type LiveFill = {
  signature: string
  event_index: number
  ts: number
  maker_id: number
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

type MakerFile = { markouts: MakerReport; pnl: PairPnl[]; fills: FillsResponse }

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

const pairSlug = (pair: string) => pair.replace(/[^A-Za-z0-9.]/g, '_')
const makerFile = (id: number) => getStatic<MakerFile>(`${windowKey}/maker/${id}.json`)

const liveApi = {
  makers: () => get<MakerRow[]>('/api/makers'),
  markouts: (id: number) => get<MakerReport>(`/api/makers/${id}/markouts`),
  fills: (id: number, limit = 50) => get<FillsResponse>(`/api/makers/${id}/fills?limit=${limit}`),
  coverage: () => get<Coverage>('/api/coverage'),
  health: () => get<{ ok: boolean; live: boolean }>('/api/health'),
  pnl: (id: number) => get<PairPnl[]>(`/api/makers/${id}/pnl`),
  chart: (id: number, pair: string) => get<ChartData>(`/api/makers/${id}/chart?pair=${encodeURIComponent(pair)}`),
  meta: async (): Promise<Meta | null> => null,
}

const staticApi: typeof liveApi = {
  makers: () => getStatic<MakerRow[]>(`${windowKey}/makers.json`),
  markouts: (id) => makerFile(id).then((f) => f.markouts),
  fills: (id) => makerFile(id).then((f) => f.fills),
  coverage: () => getStatic<Coverage>(`${windowKey}/coverage.json`),
  // No server, so no live stream.
  health: async () => ({ ok: true, live: false }),
  pnl: (id) => makerFile(id).then((f) => f.pnl),
  chart: (id, pair) => getStatic<ChartData>(`${windowKey}/chart/${id}/${pairSlug(pair)}.json`),
  meta: () => getStatic<Meta>('meta.json'),
}

export const api = DATA_MODE === 'static' ? staticApi : liveApi

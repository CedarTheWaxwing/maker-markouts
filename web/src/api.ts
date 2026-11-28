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
  maker_id: number
  fills: number
  priced_fills: number
  notional: number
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

export type FillsResponse = { horizons: number[]; max_age_s: number; fills: FillView[] }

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

export type PnlPoint = { ts: number; inventory: number; realized: number; total: number }

export type PairPnl = {
  pair: string
  base: string
  mark_source: string
  fills: number
  pnl: {
    inventory: number
    avg_cost: number | null
    realized: number
    unrealized: number | null
    total: number | null
    mark: number | null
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

export type Lookup = { wallet: string; makers: { maker_id: number; roles: string[] }[] }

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

export const api = {
  makers: () => get<MakerRow[]>('/api/makers'),
  markouts: (id: number, pair?: string) =>
    get<MakerReport>(`/api/makers/${id}/markouts${pair ? `?pair=${encodeURIComponent(pair)}` : ''}`),
  fills: (id: number, limit = 50) => get<FillsResponse>(`/api/makers/${id}/fills?limit=${limit}`),
  coverage: () => get<Coverage>('/api/coverage'),
  health: () => get<{ ok: boolean; live: boolean }>('/api/health'),
  pnl: (id: number) => get<PairPnl[]>(`/api/makers/${id}/pnl`),
  chart: (id: number, pair: string) => get<ChartData>(`/api/makers/${id}/chart?pair=${encodeURIComponent(pair)}`),
  lookup: (wallet: string) => get<Lookup>(`/api/lookup/${encodeURIComponent(wallet)}`),
}

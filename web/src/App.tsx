import { useEffect, useState } from 'react'
import { api, DATA_MODE, setDataWindow, type Coverage, type HorizonStat, type Meta, type Overview, type StablecoinPair, type VenueReport } from './api'
import { bps, count, dateRange, freshness, timeAgo, fillTime, horizonLabel, MIN_FILLS, pctDecoded, price, throughTime, tone, usd } from './format'
import { curveGap, exUsdtLine, findings, HEADLINE_HORIZON, sizeCaption } from './insights'
import { AUTHOR } from './site'
import { LiveFeed } from './LiveFeed'
import { MarkoutCurve } from './MarkoutCurve'
import { ThemeToggle } from './ThemeToggle'
import { applyTheme, readStoredTheme, type Theme } from './theme'

/** The pair rule, as in indexer/src/guard.rs: a pair is listed once this many distinct makers traded it. */
const MIN_PAIR_MAKERS = 2

/** Also from guard.rs: pairs with fewer makers than this run on the longer pair delay. */
const VENUE_DELAY_MAKERS = 3

/**
 * "Data through Dec 4, 14:37 UTC; pairs traded by fewer than 3 makers through Dec 3, 15:37 UTC."
 * Null in the local API, which has no delay. Shown once, at the top of the page.
 */
function throughLine(venue: number | null, pair: number | null): string | null {
  if (venue === null) return null
  const tail = pair !== null ? `; pairs traded by fewer than ${VENUE_DELAY_MAKERS} makers through ${throughTime(pair)} UTC` : ''
  return `Data through ${throughTime(venue)} UTC${tail}.`
}

/**
 * The one date range for collection, decode coverage and the priced figures, plus the
 * "Data through" times. Said once, near the top, for both the static snapshot and the local API.
 */
function WindowLine({ coverage, overview }: { coverage: Coverage | null; overview: Overview | null }) {
  const w = coverage?.window
  const through = overview ? throughLine(overview.markouts.venue_through, overview.markouts.pair_through) : null
  const fresh = freshness(coverage?.newest_decoded ?? null, coverage?.decoding_behind ?? false)
  if (!w && !through && !fresh.line) return null
  const parts = [
    w && `Window: ${dateRange(w.start, w.end)} (UTC). Collection, decoding and every figure below start on the same date.`,
    through,
    fresh.line,
  ].filter(Boolean)
  return (
    <>
      <p className="window-line">{parts.join(' ')}</p>
      {fresh.note && <p className="window-line behind">{fresh.note}</p>}
    </>
  )
}

/** Old links looked like ?maker=9. There are no maker pages now, so drop the parameter and show the overview. */
function dropMakerParam() {
  const url = new URL(window.location.href)
  if (!url.searchParams.has('maker')) return
  url.searchParams.delete('maker')
  window.history.replaceState(null, '', `${url.pathname}${url.search}${url.hash}`)
}

export default function App() {
  const [overview, setOverview] = useState<Overview | null>(null)
  const [coverage, setCoverage] = useState<Coverage | null>(null)
  const [liveAvailable, setLiveAvailable] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [theme, setTheme] = useState<Theme>(() => readStoredTheme())

  // Static mode: which exported window is shown. In API mode there is one dataset.
  const [meta, setMeta] = useState<Meta | null>(null)
  const [range, setRange] = useState<string | null>(null)
  // Static mode waits for meta.json to say which windows exist before loading any data.
  const dataKey = DATA_MODE === 'static' ? range : 'api'

  // First load: the headline, overview and footer each fill in from their own
  // request, and each arrival would push everything below it down. Keep them
  // invisible (but laid out) until all of them and the web fonts are in, then
  // fade them in together. A slow network gets the page after REVEAL_CAP_MS anyway.
  const [coverageDone, setCoverageDone] = useState(false)
  const [fontsDone, setFontsDone] = useState(false)
  const [timedOut, setTimedOut] = useState(false)
  useEffect(() => {
    dropMakerParam()
    // fonts.ready alone can resolve before any font has started loading, so ask for each by name.
    Promise.allSettled(FONTS.map((f) => document.fonts.load(f))).then(() => setFontsDone(true))
    const t = setTimeout(() => setTimedOut(true), REVEAL_CAP_MS)
    return () => clearTimeout(t)
  }, [])

  useEffect(() => {
    api
      .meta()
      .then((m) => {
        if (!m) return
        setMeta(m)
        setDataWindow(m.default_window)
        setRange(m.default_window)
      })
      .catch(() => {})
  }, [])

  const changeRange = (key: string) => {
    setDataWindow(key)
    setRange(key)
  }

  useEffect(() => {
    if (dataKey === null) return
    api
      .overview()
      .then((o) => {
        setOverview(o)
        setError(null)
      })
      .catch((e) => setError(String(e.message ?? e)))
    api
      .coverage()
      .then(setCoverage)
      .catch(() => {})
      .finally(() => setCoverageDone(true))
    api
      .health()
      .then((h) => setLiveAvailable(h.live))
      .catch(() => {})
  }, [dataKey])

  const changeTheme = (next: Theme) => {
    applyTheme(next)
    setTheme(next)
  }

  const loaded = error !== null || (overview !== null && coverageDone)
  const revealed = timedOut || (loaded && fontsDone)
  const headline = overview ? findings(overview.markouts) : []

  return (
    <div className="page" data-loading={revealed ? undefined : true}>
      <header className="masthead">
        <div className="masthead-row">
          <h1>Flint maker markouts</h1>
          <ThemeToggle theme={theme} onChange={changeTheme} />
        </div>
        <Byline />
        {headline.length > 0 && <p className="headline">{headline.join(' ')}</p>}
        {DATA_MODE === 'static' && meta && range && (
          <SnapshotBar meta={meta} range={range} onRange={changeRange} coverage={coverage} />
        )}
        <WindowLine coverage={coverage} overview={overview} />
      </header>

      {error && (
        <p className="error" role="alert">
          Couldn't load the data: {error}. {DATA_MODE === 'static' ? 'The snapshot may be updating; try again shortly.' : 'Check that the API is running.'}
        </p>
      )}

      <div className="layout" data-side={liveAvailable || undefined}>
        {liveAvailable && (
          <aside className="side">
            <LiveFeed />
          </aside>
        )}
        <main>
          {overview ? (
            <VenueView overview={overview} />
          ) : (
            !error && <p className="empty">Loading.</p>
          )}
        </main>
      </div>

      <CoverageLine coverage={coverage} />
    </div>
  )
}

/** Longest the first load stays hidden while waiting for data and fonts. */
const REVEAL_CAP_MS = 2500

/** The web fonts from index.html; text reflows when each one swaps in. */
const FONTS = ['400 1em Geist', '600 1em Geist', '400 1em "Geist Mono"', '500 1em "Space Grotesk"']

/** "42% of swaps in this window decoded." The window's dates are stated once, at the top. */
function coverageSentence(c: Coverage['indexing']): string | null {
  if (c.listed <= 0) return null
  return `${pctDecoded(c.decoded, c.listed)}% of swaps in this window decoded.`
}

function VenueView({ overview }: { overview: Overview }) {
  const report = overview.markouts
  const fills = overview.fills
  const spread = report.overall.find((s) => s.horizon_s === 0)?.bps ?? null
  const later = report.overall.find((s) => s.horizon_s === HEADLINE_HORIZON)?.bps ?? null
  const gap = curveGap(report)
  const exUsdt = exUsdtLine(report)
  // Pairs whose fills feed the figures below: listed and held back priced pairs, not stablecoin pairs.
  const pricedPairs = report.pairs.length + report.hidden.filter((h) => !h.stablecoin).length

  if (report.fills === 0) return <p className="empty">No fills in this window.</p>

  return (
    <article className="venue">
      <div className="venue-head">
        <h2 className="venue-title">All makers</h2>
      </div>
      <p className="venue-summary">
        {report.priced_fills > 0 ? (
          <>
            {count(report.priced_fills)} priced fills worth {usd(report.notional)} on {pricedPairs}{' '}
            {pricedPairs === 1 ? 'pair' : 'pairs'} from {count(report.makers)} {report.makers === 1 ? 'maker' : 'makers'}.{' '}
          </>
        ) : (
          <>
            {count(report.fills)} fills in this window from {count(report.makers)}{' '}
            {report.makers === 1 ? 'maker' : 'makers'}.{' '}
          </>
        )}
        {spread !== null && later !== null ? (
          <>
            Captured <strong className={tone(spread)}>{bps(spread)} bps</strong> at the fill and{' '}
            <strong className={tone(later)}>{bps(later)} bps</strong> at {horizonLabel(HEADLINE_HORIZON)}.
          </>
        ) : report.priced_fills === 0 ? (
          'None of them is on a pair with a Binance reference price yet, so there is nothing to score.'
        ) : (
          `Too few of them have a reference trade within 60 seconds to score at ${horizonLabel(HEADLINE_HORIZON)}.`
        )}
      </p>
      {exUsdt && <p className="note ex-usdt">{exUsdt}</p>}

      <MarkoutCurve stats={report.overall} />
      {gap && <p className="note curve-note">{gap}</p>}

      <SizeTable report={report} />
      <PairTable report={report} />
      <StablecoinSection report={report} />
      <HiddenSection report={report} />

      <section className="block">
        <h3>Latest fills</h3>
        <div className="scroll">
          <table className="fills">
            <thead>
              <tr>
                <th scope="col">Time (UTC)</th>
                <th scope="col">Pair</th>
                <th scope="col">Side</th>
                <th scope="col" className="num">
                  Price
                </th>
                <th scope="col" className="num">
                  Notional
                </th>
                {fills.horizons.map((h) => (
                  <th scope="col" className="num" key={h}>
                    {horizonLabel(h)}
                  </th>
                ))}
                <th scope="col">Transaction</th>
              </tr>
            </thead>
            <tbody>
              {fills.fills.map((f) => (
                <tr key={`${f.signature}:${f.event_index}`}>
                  <td className="time">{fillTime(f.ts, false)}</td>
                  <td>{f.pair}</td>
                  <td className={f.side > 0 ? 'buy' : 'sell'}>{f.side > 0 ? 'bought' : 'sold'}</td>
                  <td className="num">{price(f.price)}</td>
                  <td className="num">{usd(f.notional)}</td>
                  {f.markouts.map((m, i) => (
                    <td
                      className={`num ${tone(m)}`}
                      key={i}
                      title={m === null ? 'No reference trade in the prior 60s' : undefined}
                    >
                      {bps(m)}
                    </td>
                  ))}
                  <td>
                    <a href={`https://solscan.io/tx/${f.signature}`} target="_blank" rel="noreferrer">
                      {f.signature.slice(0, 8)}
                    </a>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className="note">
          Side is from the maker's view. {fills.left_out > 0 && (
            <>
              {count(fills.left_out)} fills on stablecoin pairs, pairs with no reference price, or pairs traded by a
              single maker are left out.{' '}
            </>
          )}
          n/a: no reference trade in the prior 60 seconds.
        </p>
      </section>
    </article>
  )
}

function PairTable({ report }: { report: VenueReport }) {
  // The top of the page already gives both cutoffs. Repeat them here only when the listed pairs differ.
  const delayed = new Set(report.pairs.map((p) => p.through)).size > 1
  return (
    <section className="block">
      <h3>By pair</h3>
      {report.pairs.length > 0 ? (
        <div className="scroll">
          <table>
            <thead>
              <tr>
                <th scope="col">Pair</th>
                <th scope="col" className="num" title="Distinct makers that traded the pair">
                  Makers
                </th>
                <th scope="col" className="num">
                  Fills
                </th>
                <th scope="col" className="num">
                  Notional
                </th>
                {report.horizons.map((h) => (
                  <th scope="col" className="num" key={h}>
                    {horizonLabel(h)}
                  </th>
                ))}
                <th scope="col">Binance ref</th>
                {delayed && <th scope="col">Data through (UTC)</th>}
              </tr>
            </thead>
            <tbody>
              {report.pairs.map((p) => (
                <tr key={p.pair}>
                  <th scope="row">{p.pair}</th>
                  <td className="num">{count(p.makers)}</td>
                  <td className="num">{count(p.fills)}</td>
                  <td className="num">{usd(p.notional)}</td>
                  {p.stats.map((s) => (
                    <StatCell key={s.horizon_s} s={s} />
                  ))}
                  <td className="source" title={refTitle(p.source)}>
                    {refSymbol(p.source)}
                  </td>
                  {delayed && (
                    <td
                      className="time"
                      title={
                        p.pair_delay ? `Traded by fewer than ${VENUE_DELAY_MAKERS} makers, so this row lags the rest of the page` : undefined
                      }
                    >
                      {p.through === null ? '' : throughTime(p.through)}
                    </td>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <p className="empty">
          {report.hidden.length > 0
            ? `No pair was traded by at least ${MIN_PAIR_MAKERS} makers in this window, so none is listed. The figures above still cover all ${count(report.priced_fills)} priced fills.`
            : 'No fills in this window are on a pair with a reference price, so there are no pairs to list.'}
        </p>
      )}
      {report.unpriced.length > 0 && (
        <p className="note">
          No reference price: {report.unpriced.map((p) => `${p.pair} (${count(p.fills)} fills)`).join(', ')}.
        </p>
      )}
      {delayed && report.venue_through !== null && report.pair_through !== null && (
        <p className="note through">
          Pairs traded by {VENUE_DELAY_MAKERS} or more makers run through {throughTime(report.venue_through)} UTC. Pairs
          traded by {MIN_PAIR_MAKERS} makers run through {throughTime(report.pair_through)} UTC, so they lag the rest of
          the page.
        </p>
      )}
    </section>
  )
}

/** Pairs with a single maker, left out of the pair table: a fill count and nothing else. */
function HiddenSection({ report }: { report: VenueReport }) {
  if (report.hidden.length === 0) return null
  const pairs = report.hidden.map((h) => `${h.pair} (${count(h.fills)} ${h.fills === 1 ? 'fill' : 'fills'})`).join(', ')
  return (
    <section className="block">
      <h3>Not enough makers to show</h3>
      <p className="note">
        A pair is listed only when at least {MIN_PAIR_MAKERS} makers traded it in this window. These were traded by one
        maker each, so they are counted here but not scored on their own. Fills on the priced ones are still included
        in the headline curve and the fill size figures, which pool all makers.
      </p>
      <p className="note">Pairs: {pairs}.</p>
    </section>
  )
}

function CoverageLine({ coverage }: { coverage: Coverage | null }) {
  if (!coverage) return null
  const c = coverage.indexing
  const priced = coverage.pairs.filter((p) => p.source).reduce((a, p) => a + p.fills, 0)
  const total = coverage.pairs.reduce((a, p) => a + p.fills, 0)
  const sentence = coverageSentence(c)
  return (
    <footer className="coverage">
      <p>
        {sentence && `${sentence} `}
        {count(total)} maker fills decoded, {count(priced)} on priced pairs
        {c.pending > 0 && `; ${count(c.pending)} swaps still queued`}
        {c.missing > 0 && `; ${count(c.missing)} unavailable from RPC`}.
      </p>
      <p>
        Every figure pools all makers; none is shown for a single maker. Markout = side × (reference at t + Δ − fill
        price) / fill price, in bps, where side is +1 when the maker bought. Reference: last Binance trade each second,
        in USDC (USDT markets converted with USDCUSDT), at most 60s old. USDT/USDC uses 1 / USDCUSDT; EURC uses
        Binance EURUSDT converted the same way. USD1, PYUSD, USDE and USDG have no time varying reference, so they get
        a spread to $1 and no markouts. Averages are notional weighted unless marked as per fill; numbers from fewer
        than {MIN_FILLS} fills are grey and kept out of the headline.
      </p>
      <p>
        Fills are decoded from Flint's on chain match events, so amounts are what the makers actually received and gave
        up. USDC pairs only. A pair is listed on its own only when at least {MIN_PAIR_MAKERS} makers traded it in the
        window.
      </p>
      <p>Public Solana data, not affiliated with Flint.</p>
    </footer>
  )
}

/** Who built it, from site.ts. Fields left empty are skipped. */
function Byline() {
  const parts: React.ReactNode[] = []
  if (AUTHOR.name) parts.push(<span key="n">Built by {AUTHOR.name}</span>)
  if (AUTHOR.x)
    parts.push(
      <a key="x" href={`https://x.com/${AUTHOR.x}`} target="_blank" rel="noreferrer">
        @{AUTHOR.x}
      </a>,
    )
  if (AUTHOR.github)
    parts.push(
      <a key="g" href={AUTHOR.github} target="_blank" rel="noreferrer">
        GitHub
      </a>,
    )
  if (AUTHOR.contact) parts.push(<span key="c">{AUTHOR.contact}</span>)
  if (parts.length === 0) return null
  return (
    <p className="byline">
      {parts.map((p, i) => (
        <span key={i}>
          {i > 0 && ', '}
          {p}
        </span>
      ))}
    </p>
  )
}

// "binance:WIFUSDT/USDCUSDT" -> "WIFUSDT"; "binance:1/USDCUSDT" -> "1/USDCUSDT". The USDT to
// USDC conversion is explained in the footer and the full source is in the cell's tooltip.
function refSymbol(source: string | null | undefined) {
  if (!source) return ''
  const s = source.replace('binance:', '')
  return s.startsWith('1/') ? s : s.split('/')[0]
}

function refTitle(source: string): string {
  const s = source.replace('binance:', '')
  return s.startsWith('1/') ? `Binance ${s.slice(2)}, inverted: USDT in USDC` : `Binance ${s}`
}

/**
 * USD1, PYUSD, USDE and USDG against USDC: no time varying reference, so no markouts. Each row gives the
 * average fill price against $1.00. Listed on the same maker rule and delays as the pair table.
 */
function StablecoinSection({ report }: { report: VenueReport }) {
  const rows = report.stablecoins
  if (rows.length === 0) return null
  // As in By pair: the cutoffs are given at the top, and repeated here only when the rows differ.
  const delayed = new Set(rows.map((p) => p.through)).size > 1
  return (
    <section className="block">
      <h3>Stablecoin pairs</h3>
      <div className="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">Pair</th>
              <th scope="col" className="num" title="Distinct makers that traded the pair">
                Makers
              </th>
              <th scope="col" className="num">
                Fills
              </th>
              <th scope="col" className="num">
                Notional
              </th>
              <th scope="col" className="num" title="Notional weighted average fill price minus $1.00">
                Spread to $1 (bps)
              </th>
              {delayed && <th scope="col">Data through (UTC)</th>}
            </tr>
          </thead>
          <tbody>
            {rows.map((p: StablecoinPair) => (
              <tr key={p.pair}>
                <th scope="row">{p.pair}</th>
                <td className="num">{count(p.makers)}</td>
                <td className="num">{count(p.fills)}</td>
                <td className="num">{usd(p.notional)}</td>
                <td className="num">{bps(p.spread_to_one_bps)}</td>
                {delayed && <td className="time">{p.through === null ? '' : throughTime(p.through)}</td>}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="note">
        Average fill price against $1.00, notional weighted, in bps. This is a spread to $1, not a markout: these pairs
        have no time varying reference, so nothing here says what happened after the fill. They are left out of the
        headline, the curve, the summary and the fill size table.
      </p>
      {delayed && report.venue_through !== null && report.pair_through !== null && (
        <p className="note through">
          Pairs traded by {VENUE_DELAY_MAKERS} or more makers run through {throughTime(report.venue_through)} UTC. Pairs
          traded by {MIN_PAIR_MAKERS} makers run through {throughTime(report.pair_through)} UTC.
        </p>
      )}
    </section>
  )
}

/** One markout cell; muted when it rests on too few fills to mean much. */
function StatCell({ s }: { s: HorizonStat }) {
  const thin = s.bps !== null && s.fills < MIN_FILLS
  return (
    <td
      className={`num ${thin ? 'thin' : tone(s.bps)}`}
      title={thin ? `Only ${count(s.fills)} ${s.fills === 1 ? 'fill' : 'fills'}` : undefined}
    >
      {bps(s.bps)}
    </td>
  )
}

/** Adverse selection: markouts split by fill size, across all makers. */
function SizeTable({ report }: { report: VenueReport }) {
  // The indexer already drops buckets under MIN_FILLS fills and counts them.
  const rows = report.by_size
  const hidden = report.size_buckets_hidden
  if (rows.length === 0 && hidden === 0) return null
  return (
    <section className="block">
      <h3>Adverse selection by fill size</h3>
      {rows.length > 0 && (
        <div className="scroll">
          <table>
            <thead>
              <tr>
                <th scope="col">Fill size</th>
                <th scope="col" className="num">Fills</th>
                <th scope="col" className="num">Notional</th>
                {report.horizons.map((h) => (
                  <th scope="col" className="num" key={h}>
                    {horizonLabel(h)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((b) => (
                <tr key={b.label}>
                  <th scope="row">{b.label}</th>
                  <td className="num">{count(b.fills)}</td>
                  <td className="num">{usd(b.notional)}</td>
                  {b.stats.map((s) => (
                    <StatCell key={s.horizon_s} s={s} />
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {hidden > 0 && (
        <p className="note">
          {hidden} {hidden === 1 ? 'bucket' : 'buckets'} hidden, under {MIN_FILLS} fills.
        </p>
      )}
      <p className="note">
        {sizeCaption(report)} Grey: fewer than {MIN_FILLS} fills at that horizon.
      </p>
    </section>
  )
}

/** 60 -> "about an hour", 90 -> "about 90 minutes". */
function delayPhrase(minutes: number): string {
  if (minutes === 60) return 'about an hour'
  if (minutes % 60 === 0) return `about ${minutes / 60} hours`
  return `about ${minutes} minutes`
}

/** Static mode only: what this snapshot covers, how fresh it is, and the window toggle. */
function SnapshotBar({
  meta,
  range,
  onRange,
  coverage,
}: {
  meta: Meta
  range: string
  onRange: (key: string) => void
  coverage: Coverage | null
}) {
  const w = meta.windows.find((x) => x.key === range) ?? meta.windows[0]
  // Until more than one window holds different data, the toggle changes nothing.
  const distinct = new Set(meta.windows.map((x) => x.fills)).size > 1
  const c = coverage?.indexing
  const partial = c && c.pending > 0 && c.listed > 0
  const sentence = c && partial ? coverageSentence(c) : null
  return (
    <div className="snapshot">
      <div>
        <p>
          Venue wide figures run {delayPhrase(meta.venue_delay_minutes)} behind. Pairs traded by fewer than{' '}
          {VENUE_DELAY_MAKERS} makers run {meta.pair_delay_hours} hours behind.{' '}
          {count(w.fills)} fills{distinct && `, ${w.label.toLowerCase()}`}. Snapshot built{' '}
          {timeAgo(meta.generated_at_unix)}, refreshed every 30 minutes.
        </p>
        {sentence && (
          <p className="partial">
            Partial sample. {sentence} New swaps are decoded first on each run; the rest of the window fills in
            oldest first.
          </p>
        )}
      </div>
      {distinct && (
        <div className="theme-toggle" role="group" aria-label="Data window">
          {meta.windows.map((x) => (
            <button key={x.key} type="button" className="theme-btn" aria-pressed={x.key === range} onClick={() => onRange(x.key)}>
              {x.label}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

import { useEffect, useState } from 'react'
import { api, DATA_MODE, setDataWindow, type Coverage, type HorizonStat, type Meta, type Overview, type VenueReport } from './api'
import { bps, count, dateRange, shortDate, timeAgo, fillTime, horizonLabel, MIN_FILLS, pctDecoded, price, throughTime, tone, usd } from './format'
import { curveGap, findings } from './insights'
import { AUTHOR } from './site'
import { LiveFeed } from './LiveFeed'
import { MarkoutCurve } from './MarkoutCurve'
import { ThemeToggle } from './ThemeToggle'
import { applyTheme, readStoredTheme, type Theme } from './theme'

const HEADLINE_HORIZON = 60

/** The pair rule, as in indexer/src/guard.rs: a pair is listed once this many distinct makers traded it. */
const MIN_PAIR_MAKERS = 2

/** Also from guard.rs: pairs with fewer makers than this run on the longer pair delay. */
const VENUE_DELAY_MAKERS = 3

/**
 * "Data through Dec 4, 14:37 UTC; pairs traded by fewer than 3 makers through Dec 3, 15:37 UTC."
 * Null in the local API, which has no delay. `slowToo` adds the pair delay clause, for sections that
 * pool fills from every pair.
 */
function throughLine(venue: number | null, pair: number | null, slowToo = true): string | null {
  if (venue === null) return null
  const tail =
    slowToo && pair !== null
      ? `; pairs traded by fewer than ${VENUE_DELAY_MAKERS} makers through ${throughTime(pair)} UTC`
      : ''
  return `Data through ${throughTime(venue)} UTC${tail}.`
}

function Through({ venue, pair }: { venue: number | null; pair: number | null }) {
  const line = throughLine(venue, pair)
  return line ? <p className="note through">{line}</p> : null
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

/** "42% of swaps decoded for Nov 3 to Nov 24." for the window being shown. */
function coverageSentence(c: Coverage['indexing']): string | null {
  if (c.listed <= 0) return null
  const range = dateRange(
    c.oldest_us === null ? null : Math.floor(c.oldest_us / 1e6),
    c.newest_us === null ? null : Math.floor(c.newest_us / 1e6),
  )
  return `${pctDecoded(c.decoded, c.listed)}% of swaps decoded${range && ` for ${range}`}.`
}

function VenueView({ overview }: { overview: Overview }) {
  const report = overview.markouts
  const fills = overview.fills
  const spread = report.overall.find((s) => s.horizon_s === 0)?.bps ?? null
  const minute = report.overall.find((s) => s.horizon_s === HEADLINE_HORIZON)?.bps ?? null
  const gap = curveGap(report)
  const pricedPairs = report.pairs.length + report.hidden.length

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
            {pricedPairs === 1 ? 'pair' : 'pairs'}, {dateRange(report.first_ts, report.last_ts)} (UTC), from{' '}
            {count(report.makers)} {report.makers === 1 ? 'maker' : 'makers'}.{' '}
          </>
        ) : (
          <>
            {count(report.fills)} fills in this window, {dateRange(report.first_ts, report.last_ts)} (UTC), from{' '}
            {count(report.makers)} {report.makers === 1 ? 'maker' : 'makers'}.{' '}
          </>
        )}
        {spread !== null && minute !== null ? (
          <>
            Captured <strong className={tone(spread)}>{bps(spread)} bps</strong> at the fill and{' '}
            <strong className={tone(minute)}>{bps(minute)} bps</strong> a minute later.
          </>
        ) : report.priced_fills === 0 ? (
          'None of them is on a pair with a Binance reference price yet, so there is nothing to score.'
        ) : (
          'Too few of them have a reference trade within 60 seconds to score a minute out.'
        )}
      </p>

      <Through venue={report.venue_through} pair={report.pair_through} />

      <MarkoutCurve stats={report.overall} />
      {gap && <p className="note curve-note">{gap}</p>}

      <SizeTable report={report} />
      <PairTable report={report} />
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
              {count(fills.left_out)} fills on pairs with no reference price, or traded by a single maker, are left out.{' '}
            </>
          )}
          n/a: no reference trade in the prior 60 seconds.
        </p>
        <Through venue={fills.venue_through} pair={fills.pair_through} />
      </section>
    </article>
  )
}

function PairTable({ report }: { report: VenueReport }) {
  const delayed = report.venue_through !== null
  const anySlow = report.pairs.some((p) => p.pair_delay)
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
                  <td className="source" title={p.source.replace('binance:', 'Binance ')}>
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
      {delayed && report.venue_through !== null && (
        <p className="note through">
          Pairs traded by {VENUE_DELAY_MAKERS} or more makers run through {throughTime(report.venue_through)} UTC.
          {anySlow &&
            report.pair_through !== null &&
            ` Pairs traded by ${MIN_PAIR_MAKERS} makers run through ${throughTime(report.pair_through)} UTC, so they lag the rest of the page.`}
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
        maker each, so they are counted here but not scored on their own. Their fills are still included in the
        headline curve and the fill size figures, which pool all makers.
      </p>
      <p className="note">Pairs: {pairs}.</p>
      {report.pair_through !== null && (
        <p className="note through">Fill counts through {throughTime(report.pair_through)} UTC.</p>
      )}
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
        in USDC (USDT markets converted with USDCUSDT), at most 60s old. Averages are notional weighted unless marked as
        per fill; numbers from fewer than {MIN_FILLS} fills are grey and kept out of the headline.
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

// "binance:WIFUSDT/USDCUSDT" -> "WIFUSDT". The USDT to USDC conversion is
// explained in the footer and the full source is in the cell's tooltip.
function refSymbol(source: string | null | undefined) {
  return source ? source.replace('binance:', '').split('/')[0] : ''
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
  const rows = report.by_size.filter((b) => b.fills > 0)
  if (rows.length === 0) return null
  return (
    <section className="block">
      <h3>Adverse selection by fill size</h3>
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
      <p className="note">
        All makers, notional weighted, priced pairs only. Larger fills that give back more after the fill point to
        better informed takers. Grey: fewer than {MIN_FILLS} fills.
      </p>
      <Through venue={report.venue_through} pair={report.pair_through} />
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
          {meta.collecting_since !== null && ` Collecting since ${shortDate(meta.collecting_since)}.`}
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

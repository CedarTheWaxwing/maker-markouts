import { useEffect, useRef, useState } from 'react'
import { api, DATA_MODE, setDataWindow, type Coverage, type FillsResponse, type HorizonStat, type MakerReport, type MakerRow, type Meta } from './api'
import { bps, count, dateRange, shortDate, timeAgo, fillTime, horizonLabel, MIN_FILLS, price, tone, usd } from './format'
import { curveGap, findings } from './insights'
import { AUTHOR } from './site'
import { LiveFeed } from './LiveFeed'
import { MarkoutCurve } from './MarkoutCurve'
import { PnlSection } from './PnlSection'
import { PriceChart } from './PriceChart'
import { ThemeToggle } from './ThemeToggle'
import { applyTheme, readStoredTheme, type Theme } from './theme'
import { WalletLookup } from './WalletLookup'

const HEADLINE_HORIZON = 60

function useMakerFromUrl(): [number | null, (id: number) => void] {
  const read = () => {
    const v = new URLSearchParams(window.location.search).get('maker')
    return v !== null && /^\d+$/.test(v) ? Number(v) : null
  }
  const [id, setId] = useState<number | null>(read)
  useEffect(() => {
    const onPop = () => setId(read())
    window.addEventListener('popstate', onPop)
    return () => window.removeEventListener('popstate', onPop)
  }, [])
  const select = (next: number) => {
    window.history.pushState(null, '', `?maker=${next}`)
    setId(next)
  }
  return [id, select]
}

export default function App() {
  const [makers, setMakers] = useState<MakerRow[] | null>(null)
  const [coverage, setCoverage] = useState<Coverage | null>(null)
  const [liveAvailable, setLiveAvailable] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [theme, setTheme] = useState<Theme>(() => readStoredTheme())
  const [urlMaker, selectMaker] = useMakerFromUrl()
  // Static mode: which exported window is shown. In API mode there is one dataset.
  const [meta, setMeta] = useState<Meta | null>(null)
  const [range, setRange] = useState<string | null>(null)
  // Static mode waits for meta.json to say which windows exist before loading any data.
  const dataKey = DATA_MODE === 'static' ? range : 'api'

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
      .makers()
      .then((m) => {
        setMakers(m)
        setError(null)
      })
      .catch((e) => setError(String(e.message ?? e)))
    api
      .coverage()
      .then(setCoverage)
      .catch(() => {})
    api
      .health()
      .then((h) => setLiveAvailable(h.live))
      .catch(() => {})
  }, [dataKey])

  const changeTheme = (next: Theme) => {
    applyTheme(next)
    setTheme(next)
  }

  // A static window only has files for its own makers, so fall back to the first one listed.
  const inList = urlMaker !== null && makers?.some((m) => m.maker_id === urlMaker)
  const selected =
    DATA_MODE === 'static' && makers && !inList ? (makers[0]?.maker_id ?? null) : (urlMaker ?? makers?.[0]?.maker_id ?? null)

  // The headline is about the maker with the most priced notional (first in the list).
  const topMaker = makers?.find((m) => m.priced_fills > 0)?.maker_id ?? null
  const account = makers?.find((m) => m.maker_id === selected)?.account ?? null

  return (
    <div className="page">
      <header className="masthead">
        <div className="masthead-row">
          <h1>Flint maker markouts</h1>
          <ThemeToggle theme={theme} onChange={changeTheme} />
        </div>
        <Byline />
        {topMaker !== null && <Headline id={topMaker} dataKey={dataKey ?? ''} onSelect={selectMaker} />}
        {DATA_MODE === 'static' && meta && range && (
          <SnapshotBar meta={meta} range={range} onRange={changeRange} coverage={coverage} />
        )}
      </header>

      {error && (
        <p className="error" role="alert">
          Couldn't load makers: {error}. {DATA_MODE === 'static' ? 'The snapshot may be updating; try again shortly.' : 'Check that the API is running.'}
        </p>
      )}

      <div className="layout">
        <aside className="side">
          <MakerList makers={makers} selected={selected} onSelect={selectMaker} />
          <WalletLookup onSelect={selectMaker} />
          {liveAvailable && <LiveFeed selected={selected} onSelect={selectMaker} />}
        </aside>
        <main>
          {selected !== null ? (
            <MakerView id={selected} account={account} theme={theme} dataKey={dataKey ?? ''} />
          ) : (
            !error && <p className="empty">{makers && makers.length === 0 ? 'No fills in this window.' : 'Loading makers.'}</p>
          )}
        </main>
      </div>

      <CoverageLine coverage={coverage} />
    </div>
  )
}

function MakerList({
  makers,
  selected,
  onSelect,
}: {
  makers: MakerRow[] | null
  selected: number | null
  onSelect: (id: number) => void
}) {
  return (
    <nav className="makers" aria-label="Makers">
      <h2>Makers</h2>
      <p className="hint">Markout at {horizonLabel(HEADLINE_HORIZON)}</p>
      <ol>
        {(makers ?? []).map((m) => {
          const i = m.horizons.indexOf(HEADLINE_HORIZON)
          const v = i >= 0 ? m.markouts[i] : null
          return (
            <li key={m.maker_id}>
              <button
                type="button"
                aria-current={m.maker_id === selected ? 'true' : undefined}
                onClick={() => onSelect(m.maker_id)}
              >
                <span className="maker-id">{m.maker_id}</span>
                <span className="maker-meta">
                  {count(m.fills)} {m.fills === 1 ? 'fill' : 'fills'}, {usd(m.notional)}
                </span>
                <span className={`maker-score ${tone(v)}`}>{v === null ? 'unpriced' : `${bps(v)} bps`}</span>
              </button>
            </li>
          )
        })}
      </ol>
      {makers?.some((m) => m.priced_fills === 0) && (
        <p className="hint makers-note">
          Unpriced: no reference price yet for the pairs these makers trade, such as stablecoins and QQQX.
        </p>
      )}
    </nav>
  )
}

function MakerView({ id, account, theme, dataKey }: { id: number; account: string | null; theme: Theme; dataKey: string }) {
  const [report, setReport] = useState<MakerReport | null>(null)
  const [fills, setFills] = useState<FillsResponse | null>(null)
  const [error, setError] = useState<string | null>(null)
  const titleRef = useRef<HTMLHeadingElement>(null)

  // Switching makers keeps the last maker on screen (dimmed) until the new
  // data arrives, instead of collapsing the page to a loading line.
  useEffect(() => {
    let current = true
    api
      .markouts(id)
      .then((r) => current && (setReport(r), setError(null)))
      .catch((e) => current && setError(String(e.message ?? e)))
    api
      .fills(id, 50)
      .then((f) => current && setFills(f))
      .catch(() => {})
    return () => {
      current = false
    }
  }, [id, dataKey])

  if (error)
    return (
      <p className="error">
        Couldn't load maker {id}: {error}
      </p>
    )
  if (!report) return <p className="empty">Loading maker {id}.</p>

  const priced = report.pairs.filter((p) => p.source)
  const unpriced = report.pairs.filter((p) => !p.source)
  const spread = report.overall.find((s) => s.horizon_s === 0)?.bps ?? null
  const minute = report.overall.find((s) => s.horizon_s === HEADLINE_HORIZON)?.bps ?? null

  return (
    <article className="maker" aria-busy={report.maker_id !== id} data-stale={report.maker_id !== id || undefined}>
      <StickyMakerBar id={report.maker_id} spread={spread} minute={minute} titleRef={titleRef} />
      <div className="maker-head">
        <h2 className="maker-title" ref={titleRef}>
          Maker {report.maker_id}
        </h2>
        {account && report.maker_id === id && (
          <a className="maker-account" href={`https://solscan.io/account/${account}`} target="_blank" rel="noreferrer" title={account}>
            {shortKey(account)}
          </a>
        )}
      </div>
      <p className="maker-summary">
        {count(report.fills)} fills worth {usd(report.notional)} on {report.pairs.length}{' '}
        {report.pairs.length === 1 ? 'pair' : 'pairs'}, {dateRange(report.first_ts, report.last_ts)} (UTC).{' '}
        {spread !== null && minute !== null ? (
          <>
            Captured <strong className={tone(spread)}>{bps(spread)} bps</strong> at the fill and{' '}
            <strong className={tone(minute)}>{bps(minute)} bps</strong> a minute later.
          </>
        ) : (
          'No priced fills yet.'
        )}
      </p>

      <MarkoutCurve stats={report.overall} />
      {curveGap(report) && <p className="note curve-note">{curveGap(report)}</p>}

      {priced.length > 0 ? (
        <PriceChart maker={report.maker_id} pairs={priced.map((p) => p.pair)} theme={theme} dataKey={dataKey} />
      ) : (
        // Keep the section in place for makers with nothing to chart, so the page doesn't jump.
        <section className="block">
          <div className="block-head">
            <h3>Fills against the reference price</h3>
          </div>
          <div className="chart-box chart-empty">
            <p>No reference price for these pairs.</p>
          </div>
        </section>
      )}

      <SizeTable report={report} />

      <section className="block">
        <h3>By pair</h3>
        {priced.length > 0 && (
          <div className="scroll">
            <table>
              <thead>
                <tr>
                  <th scope="col">Pair</th>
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
                </tr>
              </thead>
              <tbody>
                {priced.map((p) => (
                  <tr key={p.pair}>
                    <th scope="row">{p.pair}</th>
                    <td className="num">{count(p.fills)}</td>
                    <td className="num">{usd(p.notional)}</td>
                    {p.stats.map((s) => (
                      <StatCell key={s.horizon_s} s={s} />
                    ))}
                    <td className="source" title={p.source?.replace('binance:', 'Binance ')}>
                      {refSymbol(p.source)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {unpriced.length > 0 && (
          <p className="note">
            No reference price: {unpriced.map((p) => `${p.pair} (${count(p.fills)} fills)`).join(', ')}
            .
          </p>
        )}
      </section>

      <PnlSection maker={id} theme={theme} dataKey={dataKey} />

      <section className="block">
        <h3>Latest fills</h3>
        {fills ? (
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
        ) : (
          <p className="empty">Loading fills.</p>
        )}
        <p className="note">
          {fills && (fills.unpriced_left_out ?? 0) > 0 && (
            <>
              Priced pairs only; {count(fills.unpriced_left_out ?? 0)} fills on pairs with no reference price are left out.{' '}
            </>
          )}
          n/a: no reference trade in the prior 60 seconds.
        </p>
      </section>
    </article>
  )
}

function CoverageLine({ coverage }: { coverage: Coverage | null }) {
  if (!coverage) return null
  const c = coverage.indexing
  const priced = coverage.pairs.filter((p) => p.source).reduce((a, p) => a + p.fills, 0)
  const total = coverage.pairs.reduce((a, p) => a + p.fills, 0)
  const range = dateRange(
    c.oldest_us === null ? null : Math.floor(c.oldest_us / 1e6),
    c.newest_us === null ? null : Math.floor(c.newest_us / 1e6),
  )
  return (
    <footer className="coverage">
      <p>
        Decoded {count(c.decoded)} of {count(c.listed)} swaps listed by Flint{range && `, ${range}`}
        {c.pending > 0 && `, ${count(c.pending)} still queued`}
        {c.missing > 0 && `, ${count(c.missing)} unavailable from RPC`}. {count(total)} maker fills, {count(priced)}{' '}
        priced.
      </p>
      <p>
        Markout = side × (reference at t + Δ − fill price) / fill price, in bps, where side is +1 when the maker bought.
        Reference: last Binance trade each second, in USDC (USDT markets converted with USDCUSDT), at most 60s old.
        Averages are notional weighted unless marked as per fill; numbers from fewer than {MIN_FILLS} fills are grey
        and kept out of the headline.
      </p>
      <p>
        Fills are decoded from Flint's on chain match events, so amounts are what the maker actually received and gave
        up. PnL is price only: it leaves out rebates or fees outside those events, transaction costs for quote updates,
        and any hedges on other venues. USDC pairs only.
      </p>
      <p>Public Solana data, not affiliated with Flint.</p>
    </footer>
  )
}

function shortKey(k: string) {
  return `${k.slice(0, 4)}…${k.slice(-4)}`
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

/** One or two sentences on the top maker, built from its report. Silent when the data is thin. */
function Headline({ id, dataKey, onSelect }: { id: number; dataKey: string; onSelect: (id: number) => void }) {
  const [lines, setLines] = useState<string[] | null>(null)
  useEffect(() => {
    let current = true
    api
      .markouts(id)
      .then((r) => current && setLines(findings(r)))
      .catch(() => current && setLines(null))
    return () => {
      current = false
    }
  }, [id, dataKey])
  if (!lines || lines.length === 0) return null
  return (
    <p className="headline">
      {lines.join(' ')}{' '}
      <a
        href={`?maker=${id}`}
        onClick={(e) => {
          e.preventDefault()
          onSelect(id)
        }}
      >
        See maker {id}
      </a>
    </p>
  )
}

// "binance:WIFUSDT/USDCUSDT" -> "WIFUSDT". The USDT to USDC conversion is
// explained in the footer and the full source is in the cell's tooltip.
function refSymbol(source: string | null | undefined) {
  return source ? source.replace('binance:', '').split('/')[0] : ''
}

// Pins to the top once the big title has scrolled away, so you always know
// which maker you're reading. It overlays the page instead of taking space.
function StickyMakerBar({
  id,
  spread,
  minute,
  titleRef,
}: {
  id: number
  spread: number | null
  minute: number | null
  titleRef: React.RefObject<HTMLHeadingElement | null>
}) {
  const [shown, setShown] = useState(false)
  useEffect(() => {
    const el = titleRef.current
    if (!el) return
    const io = new IntersectionObserver(([e]) => setShown(!e.isIntersecting && e.boundingClientRect.top < 0))
    io.observe(el)
    return () => io.disconnect()
  }, [titleRef])
  return (
    <div className="maker-bar" aria-hidden={!shown}>
      <div className="maker-bar-inner" data-shown={shown || undefined}>
        <span className="maker-bar-name">Maker {id}</span>
        {spread !== null && minute !== null ? (
          <span className="maker-bar-stats">
            <strong className={tone(spread)}>{bps(spread)} bps</strong> at fill,{' '}
            <strong className={tone(minute)}>{bps(minute)} bps</strong> at {horizonLabel(HEADLINE_HORIZON)}
          </span>
        ) : (
          <span className="maker-bar-stats flat">unpriced</span>
        )}
        <a className="maker-bar-top" href="#top" onClick={(e) => (e.preventDefault(), window.scrollTo({ top: 0 }))}>
          Top
        </a>
      </div>
    </div>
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

/** Markouts split by fill size: shows whether bigger fills fare worse. */
function SizeTable({ report }: { report: MakerReport }) {
  const rows = report.by_size.filter((b) => b.fills > 0)
  if (rows.length === 0) return null
  return (
    <section className="block">
      <h3>By fill size</h3>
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
      <p className="note">Notional weighted, priced pairs only. Grey: fewer than {MIN_FILLS} fills.</p>
    </section>
  )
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
  return (
    <div className="snapshot">
      <div>
        <p>
          {count(w.fills)} fills{distinct && `, ${w.label.toLowerCase()}`}.{' '}
          {meta.latest_fill !== null && `Latest fill ${timeAgo(meta.latest_fill)}, `}snapshot built{' '}
          {timeAgo(meta.generated_at_unix)}, refreshed daily.
          {meta.collecting_since !== null && ` Collecting since ${shortDate(meta.collecting_since)}.`}
        </p>
        {partial && (
          <p className="partial">
            Partial sample: {Math.floor((c.decoded / c.listed) * 100)}% of the swaps Flint lists for this period are
            decoded so far. The rest are queued, newest first, and fill in with each daily run.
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


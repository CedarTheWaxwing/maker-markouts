import { useEffect, useRef, useState } from 'react'
import { BaselineSeries, type UTCTimestamp } from 'lightweight-charts'
import { api, type PairPnl } from './api'
import { baseOptions, createChart, fitWhenSized, readColors, withAlpha } from './charts'
import { count, tone } from './format'
import { Select } from './Select'

function money(v: number | null): string {
  if (v === null) return 'n/a'
  const a = Math.abs(v)
  if (a < 0.005) return '$0.00'
  const s = a >= 1000 ? `$${(a / 1000).toFixed(1)}k` : `$${a.toFixed(2)}`
  return v < 0 ? `−${s}` : v > 0 ? `+${s}` : s
}

function qty(v: number): string {
  const a = Math.abs(v)
  const s = a >= 1000 ? a.toLocaleString('en-US', { maximumFractionDigits: 0 }) : a.toLocaleString('en-US', { maximumFractionDigits: 3 })
  return v < 0 ? `−${s}` : s
}

// One series per second: the server thins the series, but fills in one second can repeat a timestamp.
function lastPerSecond<T extends { ts: number }>(points: T[]): T[] {
  const out: T[] = []
  for (const p of points) {
    if (out.length && out[out.length - 1].ts === p.ts) out[out.length - 1] = p
    else out.push(p)
  }
  return out
}

function PnlChart({ row, theme }: { row: PairPnl; theme: string }) {
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!box.current) return
    const c = readColors()
    const chart = createChart(box.current, baseOptions(320, c))
    const pts = lastPerSecond(row.pnl.series)
    const baseline = {
      baseValue: { type: 'price' as const, price: 0 },
      topLineColor: c.good,
      topFillColor1: withAlpha(c.good, 0.18),
      topFillColor2: withAlpha(c.good, 0.02),
      bottomLineColor: c.bad,
      bottomFillColor1: withAlpha(c.bad, 0.02),
      bottomFillColor2: withAlpha(c.bad, 0.18),
      lineWidth: 2 as const,
      priceLineVisible: false,
    }
    chart
      .addSeries(BaselineSeries, { ...baseline, title: 'Realized PnL (USDC)' })
      .setData(pts.map((p) => ({ time: p.ts as UTCTimestamp, value: p.realized })))
    const cancelFit = fitWhenSized(chart)
    return () => {
      cancelFit()
      chart.remove()
    }
  }, [row, theme])
  return (
    <div
      className="chart-box"
      ref={box}
      role="img"
      aria-label={`Realized PnL over time for ${row.pair}. Final realized PnL ${money(row.pnl.realized)}.`}
    />
  )
}

export function PnlSection({ maker, theme, dataKey = '' }: { maker: number; theme: string; dataKey?: string }) {
  const [rows, setRows] = useState<PairPnl[] | null>(null)
  const [pair, setPair] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  // Keep the previous maker's rows on screen until the next ones arrive, so the page doesn't jump.
  useEffect(() => {
    let current = true
    api
      .pnl(maker)
      .then((r) => {
        if (!current) return
        setRows(r)
        setError(null)
      })
      .catch((e) => current && setError(String(e.message ?? e)))
    return () => {
      current = false
    }
  }, [maker, dataKey])

  if (error) return <p className="error">Couldn't load PnL: {error}</p>
  if (!rows) return <p className="empty">Loading PnL.</p>
  const selected = rows.find((r) => r.pair === pair) ?? rows[0]

  return (
    <section className="block">
      <div className="block-head">
        <h3>Realized PnL</h3>
        {rows.length > 1 && selected && (
          <Select label="Chart" value={selected.pair} options={rows.map((r) => r.pair)} onChange={setPair} />
        )}
      </div>
      <div className="scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">Pair</th>
              <th scope="col" className="num">Fills</th>
              <th scope="col" className="num">Bought</th>
              <th scope="col" className="num">Sold</th>
              <th scope="col" className="num">Realized</th>
              <th scope="col" className="num">Total</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.pair}>
                <th scope="row">{r.pair}</th>
                <td className="num">{count(r.fills)}</td>
                <td className="num">{qty(r.pnl.bought_base)}</td>
                <td className="num">{qty(r.pnl.sold_base)}</td>
                <td className={`num ${tone(r.pnl.realized)}`}>{money(r.pnl.realized)}</td>
                {/* Total is realized only: open positions are not published. */}
                <td className={`num strong ${tone(r.pnl.realized)}`}>{money(r.pnl.realized)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {selected && <PnlChart key={selected.pair} row={selected} theme={theme} />}
      <p className="note">
        Realized PnL only, on average cost, counting from the first indexed fill. Open positions are not shown or
        valued, so Total equals Realized.
      </p>
    </section>
  )
}

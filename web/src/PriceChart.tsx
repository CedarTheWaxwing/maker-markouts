import { useEffect, useRef, useState } from 'react'
import { LineSeries, type UTCTimestamp } from 'lightweight-charts'
import { api, type ChartData } from './api'
import { baseOptions, createChart, fitWhenSized, readColors } from './charts'
import { count } from './format'
import { Select } from './Select'

// Several fills can land in the same second; the chart needs one point per
// second per series, so same second fills merge at their notional weighted price.
function merge(fills: ChartData['fills'], side: 1 | -1) {
  const bySecond = new Map<number, { q: number; n: number }>()
  for (const f of fills) {
    if (f.side !== side || f.notional <= 0) continue
    const e = bySecond.get(f.ts) ?? { q: 0, n: 0 }
    e.q += f.price * f.notional
    e.n += f.notional
    bySecond.set(f.ts, e)
  }
  return [...bySecond.entries()]
    .sort((a, b) => a[0] - b[0])
    .map(([t, e]) => ({ time: t as UTCTimestamp, value: e.q / e.n }))
}

export function PriceChart({
  maker,
  pairs,
  theme,
  dataKey = '',
}: {
  maker: number
  pairs: string[]
  theme: string
  dataKey?: string
}) {
  const [chosen, setPair] = useState(pairs[0])
  // A newly selected maker may not trade the pair chosen for the last one.
  const pair = pairs.includes(chosen) ? chosen : pairs[0]
  const [data, setData] = useState<ChartData | null>(null)
  const [error, setError] = useState<string | null>(null)
  const box = useRef<HTMLDivElement>(null)

  // Keep the previous chart on screen until the next one arrives, so the page doesn't jump.
  useEffect(() => {
    let current = true
    api
      .chart(maker, pair)
      .then((d) => current && (setData(d), setError(null)))
      .catch((e) => current && setError(String(e.message ?? e)))
    return () => {
      current = false
    }
  }, [maker, pair, dataKey])

  useEffect(() => {
    if (!data || !box.current) return
    const c = readColors()
    const chart = createChart(box.current, baseOptions(360, c))
    const reference = chart.addSeries(LineSeries, {
      color: c.muted,
      lineWidth: 1,
      priceLineVisible: false,
      lastValueVisible: false,
      crosshairMarkerVisible: false,
      title: 'reference',
    })
    reference.setData(data.prices.map(([t, p]) => ({ time: t as UTCTimestamp, value: p })))
    const dots = { lineVisible: false, pointMarkersVisible: true, pointMarkersRadius: 2.5, priceLineVisible: false, lastValueVisible: false }
    chart.addSeries(LineSeries, { ...dots, color: c.good, title: 'maker bought' }).setData(merge(data.fills, 1))
    chart.addSeries(LineSeries, { ...dots, color: c.bad, title: 'maker sold' }).setData(merge(data.fills, -1))
    const cancelFit = fitWhenSized(chart)
    return () => {
      cancelFit()
      chart.remove()
    }
  }, [data, theme])

  const buys = data?.fills.filter((f) => f.side > 0).length ?? 0
  const sells = data ? data.fills.length - buys : 0

  return (
    <section className="block">
      <div className="block-head">
        <h3>Fills against the reference price</h3>
        {pairs.length > 1 && <Select label="Pair" value={pair} options={pairs} onChange={setPair} />}
      </div>
      {error && <p className="error">Couldn't load the chart: {error}</p>}
      <div className="chart-box" ref={box} role="img" aria-label={`Price chart for ${pair} with ${count(buys)} buys and ${count(sells)} sells`} />
      {data && (
        <p className="note">
          <span className="key good">Bought</span> {count(buys)}, <span className="key bad">sold</span> {count(sells)}.
          Line: {data.source ? data.source.replace('binance:', 'Binance ') : 'no reference'}.
          {data.fills.length >= 3000 && ' Latest 3,000 fills.'}
        </p>
      )}
    </section>
  )
}

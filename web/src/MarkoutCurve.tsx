import { useEffect, useRef, useState } from 'react'
import type { HorizonStat } from './api'
import { bps, count, horizonLabel } from './format'

type Props = { stats: HorizonStat[] }

const H = 340
const PAD = { top: 28, right: 20, bottom: 64, left: 52 }

// Draw at the container's real width so text stays a readable size on phones.
function useWidth<T extends HTMLElement>(fallback: number): [React.RefObject<T | null>, number] {
  const ref = useRef<T>(null)
  const [w, setW] = useState(fallback)
  useEffect(() => {
    if (!ref.current) return
    const ro = new ResizeObserver(([e]) => setW(Math.max(300, Math.round(e.contentRect.width))))
    ro.observe(ref.current)
    return () => ro.disconnect()
  }, [])
  return [ref, w]
}

function niceStep(range: number): number {
  const raw = range / 5
  const mag = 10 ** Math.floor(Math.log10(raw))
  const n = raw / mag
  return (n < 1.5 ? 1 : n < 3 ? 2 : n < 7 ? 5 : 10) * mag
}

// Horizons are spaced evenly by index, not by time: 0s to 5m on a linear axis
// would crush the short horizons into one point. The labels carry the scale.
export function MarkoutCurve({ stats }: Props) {
  const [ref, W] = useWidth<HTMLElement>(760)
  const points = stats.filter((s) => s.bps !== null)
  if (points.length === 0) {
    // Same box and height as a drawn curve, so switching windows doesn't move the page.
    return (
      <figure className="curve curve-empty" ref={ref}>
        <p>No priced fills, so no curve.</p>
      </figure>
    )
  }
  const values = stats.flatMap((s) => [s.bps, s.mean_bps]).filter((v): v is number => v !== null)
  let lo = Math.min(0, ...values)
  let hi = Math.max(0, ...values)
  const span = hi - lo || 1
  lo -= span * 0.15
  hi += span * 0.15
  const step = niceStep(hi - lo)
  lo = Math.floor(lo / step) * step
  hi = Math.ceil(hi / step) * step

  const innerW = W - PAD.left - PAD.right
  const innerH = H - PAD.top - PAD.bottom
  // Keep the first and last points clear of the axis labels.
  const INSET = W < 500 ? 18 : 32
  const x = (i: number) =>
    PAD.left + INSET + (stats.length === 1 ? (innerW - 2 * INSET) / 2 : (i * (innerW - 2 * INSET)) / (stats.length - 1))
  const y = (v: number) => PAD.top + ((hi - v) / (hi - lo)) * innerH

  const ticks: number[] = []
  for (let t = lo; t <= hi + step / 2; t += step) ticks.push(Math.round(t * 1e6) / 1e6)

  const path = (key: 'bps' | 'mean_bps') =>
    stats
      .map((s, i) => (s[key] === null ? null : `${x(i).toFixed(1)},${y(s[key] as number).toFixed(1)}`))
      .filter(Boolean)
      .map((p, i) => `${i === 0 ? 'M' : 'L'}${p}`)
      .join(' ')

  const last = stats[stats.length - 1]
  const summary = `Markout curve. ${stats
    .map((s) => `${horizonLabel(s.horizon_s)}: ${bps(s.bps)} bps`)
    .join(', ')}.`

  return (
    <figure className="curve" ref={ref}>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={summary}>
        {ticks.map((t) => (
          <g key={t}>
            <line className={t === 0 ? 'zero' : 'grid'} x1={PAD.left} x2={W - PAD.right} y1={y(t)} y2={y(t)} />
            <text className="tick" x={PAD.left - 10} y={y(t)} textAnchor="end" dominantBaseline="middle">
              {t === 0 ? '0' : bps(t, step < 1 ? 1 : 0)}
            </text>
          </g>
        ))}
        <text className="axis-note" x={PAD.left - 10} y={PAD.top - 14} textAnchor="end">
          bps
        </text>
        <rect className="band-good" x={PAD.left} y={y(hi)} width={innerW} height={Math.max(0, y(0) - y(hi))} />
        <rect className="band-bad" x={PAD.left} y={y(0)} width={innerW} height={Math.max(0, y(lo) - y(0))} />
        <path className="line-mean" d={path('mean_bps')} />
        <path className="line-main" d={path('bps')} />
        {stats.map((s, i) => (
          <g key={s.horizon_s}>
            {s.bps !== null && (
              <>
                <circle className={`dot ${s.bps >= 0 ? 'good' : 'bad'}`} cx={x(i)} cy={y(s.bps)} r={5} />
                <text
                  className={`value ${s.bps >= 0 ? 'good' : 'bad'}`}
                  x={x(i)}
                  y={s.bps >= 0 ? y(s.bps) - 14 : y(s.bps) + 22}
                  textAnchor="middle"
                >
                  {bps(s.bps)}
                </text>
              </>
            )}
            <text className="xlabel" x={x(i)} y={H - PAD.bottom + 24} textAnchor="middle">
              {horizonLabel(s.horizon_s)}
            </text>
            <text className="xcount" x={x(i)} y={H - PAD.bottom + 42} textAnchor="middle">
              {W < 500 ? count(s.fills) : `${count(s.fills)} fills`}
            </text>
          </g>
        ))}
      </svg>
      <figcaption>
        Solid: notional weighted. Dashed: average per fill. Above zero, price moved the makers' way.
        {last.skipped > 0 && ` ${count(last.skipped)} fills lack a fresh price at ${horizonLabel(last.horizon_s)}.`}
      </figcaption>
    </figure>
  )
}

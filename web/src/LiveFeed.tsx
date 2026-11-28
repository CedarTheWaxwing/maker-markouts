import { useEffect, useState } from 'react'
import type { LiveFill } from './api'
import { fillTime, usd } from './format'

const KEEP = 12

export function LiveFeed({ selected, onSelect }: { selected: number | null; onSelect: (id: number) => void }) {
  const [on, setOn] = useState(false)
  const [state, setState] = useState<'idle' | 'connecting' | 'open' | 'error'>('idle')
  const [fills, setFills] = useState<LiveFill[]>([])

  useEffect(() => {
    if (!on) {
      setState('idle')
      return
    }
    setState('connecting')
    const es = new EventSource('/api/live')
    es.onopen = () => setState('open')
    es.onerror = () => setState(es.readyState === EventSource.CLOSED ? 'error' : 'connecting')
    es.addEventListener('fill', (e) => {
      const f = JSON.parse((e as MessageEvent).data) as LiveFill
      setFills((prev) => [f, ...prev].slice(0, KEEP))
    })
    return () => es.close()
  }, [on])

  const status =
    state === 'open'
      ? 'Watching for new fills. Each takes a few seconds to decode.'
      : state === 'connecting'
        ? 'Connecting.'
        : state === 'error'
          ? 'Connection closed. Stop and start to retry.'
          : 'Off'

  return (
    <section className="live" aria-live="polite">
      <div className="live-head">
        <h2>Live fills</h2>
        <button type="button" className="toggle" aria-pressed={on} onClick={() => setOn(!on)}>
          {on ? 'Stop' : 'Start'}
        </button>
      </div>
      <p className="hint">{status}</p>
      {fills.length > 0 && (
        <ol className="live-list">
          {fills.map((f) => (
            <li key={`${f.signature}:${f.event_index}`} className={f.maker_id === selected ? 'mine' : undefined}>
              <button type="button" onClick={() => onSelect(f.maker_id)}>
                Maker {f.maker_id} {f.side > 0 ? 'bought' : 'sold'} {f.pair.split('/')[0]} for {usd(f.quote_atoms / 1e6)}
              </button>
              <span className="when">{fillTime(f.ts).replace(' UTC', '')}</span>
            </li>
          ))}
        </ol>
      )}
    </section>
  )
}

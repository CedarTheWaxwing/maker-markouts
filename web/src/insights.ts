// Plain sentences drawn from a maker's report, so the headline stays true as
// the snapshot refreshes. Every claim rests on at least MIN_FILLS fills; when
// the data is thinner, the sentence is left out rather than hedged.

import type { HorizonStat, MakerReport, SizeReport } from './api'
import { bps, horizonLabel, MIN_FILLS } from './format'

/** Horizon used to compare fill sizes. */
const SIZE_HORIZON = 30
/** A gap smaller than this (in bps) is not worth a sentence. */
const MIN_GAP = 2

function solid(s: HorizonStat | undefined): s is HorizonStat & { bps: number } {
  return !!s && s.bps !== null && s.fills >= MIN_FILLS
}

function at(stats: HorizonStat[], h: number) {
  return stats.find((s) => s.horizon_s === h)
}

/** "under $10" -> "fills under $10"; "$1k and up" -> "fills of $1k and up". */
function sizePhrase(b: SizeReport): string {
  return b.label.toLowerCase().startsWith('under') ? `fills under ${b.label.slice(6)}` : `fills of ${b.label}`
}

function capitalize(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1)
}

/** What happened after the fill, across all priced fills. */
function overallSentence(r: MakerReport): string | null {
  const start = at(r.overall, 0)
  if (!solid(start)) return null
  const later = r.overall.filter((s) => s.horizon_s > 0 && solid(s)) as (HorizonStat & { bps: number })[]
  if (start.bps <= 0) {
    return `Maker ${r.maker_id}'s fills start ${bps(start.bps)} bps against it at the fill.`
  }
  const gone = later.find((s) => s.bps <= 0)
  if (gone) {
    return `Maker ${r.maker_id} captures ${bps(start.bps)} bps at the fill and gives it all back within ${horizonLabel(gone.horizon_s)}.`
  }
  const last = later[later.length - 1]
  if (!last) return `Maker ${r.maker_id} captures ${bps(start.bps)} bps at the fill.`
  return `Maker ${r.maker_id} captures ${bps(start.bps)} bps at the fill and still holds ${bps(last.bps)} bps at ${horizonLabel(last.horizon_s)}.`
}

/** Smallest against largest size bucket, when both have enough fills. */
function sizeSentence(r: MakerReport): string | null {
  const ok = r.by_size.filter((b) => solid(at(b.stats, SIZE_HORIZON)))
  if (ok.length < 2) return null
  const small = ok[0]
  const large = ok[ok.length - 1]
  const s = at(small.stats, SIZE_HORIZON)!.bps!
  const l = at(large.stats, SIZE_HORIZON)!.bps!
  if (Math.abs(s - l) < MIN_GAP) return null
  const when = `by ${horizonLabel(SIZE_HORIZON)}`
  return l < s
    ? `${capitalize(sizePhrase(large))} are at ${bps(l)} bps ${when}, against ${bps(s)} for ${sizePhrase(small)}.`
    : `${capitalize(sizePhrase(large))} hold up better: ${bps(l)} bps ${when}, against ${bps(s)} for ${sizePhrase(small)}.`
}

/** Pairs that lose at every horizon, each horizon resting on enough fills. */
function pairSentence(r: MakerReport): string | null {
  const under = r.pairs
    .filter((p) => p.source && p.stats.length > 0 && p.stats.every((s) => solid(s) && s.bps < 0))
    .map((p) => p.pair.split('/')[0])
  if (under.length === 0) return null
  const names = under.length === 1 ? under[0] : `${under.slice(0, -1).join(', ')} and ${under[under.length - 1]}`
  return `${names} ${under.length === 1 ? 'is' : 'are'} underwater at every horizon.`
}

/** The headline for a maker: up to three sentences, possibly none. */
export function findings(r: MakerReport): string[] {
  return [overallSentence(r), sizeSentence(r), pairSentence(r)].filter((s): s is string => s !== null)
}

/**
 * Why the two curve lines differ. The solid line weights each fill by its
 * notional, the dashed one counts every fill once, so a solid line below the
 * dashed one means the larger fills did worse.
 */
export function curveGap(r: MakerReport): string | null {
  const last = [...r.overall].reverse().find((s) => solid(s) && s.mean_bps !== null)
  if (!last || last.mean_bps === null) return null
  const w = last.bps!
  const m = last.mean_bps
  if (Math.abs(m - w) < MIN_GAP) return null
  const when = horizonLabel(last.horizon_s)
  return m > w
    ? `At ${when} the average fill is at ${bps(m)} bps but the notional weighted line is at ${bps(w)}: small fills keep their edge and larger fills give it back, which fits larger takers being better informed.`
    : `At ${when} the notional weighted line (${bps(w)} bps) sits above the average fill (${bps(m)}): larger fills did better than small ones here.`
}

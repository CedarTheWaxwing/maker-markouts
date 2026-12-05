// Plain sentences drawn from the venue wide report, so the headline stays true
// as the snapshot refreshes. Every claim rests on at least MIN_FILLS fills;
// when the data is thinner, the sentence is left out rather than hedged.
// Figures are quoted at the fill and at HEADLINE_HORIZON, the same two the
// All makers summary uses, so the numbers match. A pair is named only when
// the indexer lists it in `underwater` (3+ makers and 30+ fills).

/** The later of the two horizons quoted in the headline and the All makers summary. */
export const HEADLINE_HORIZON = 300

import type { HorizonStat, SizeReport, VenueReport } from './api'
import { bps, horizonLabel, MIN_FILLS } from './format'

/** Horizon used to compare fill sizes. */
const SIZE_HORIZON = HEADLINE_HORIZON
/** A gap smaller than this (in bps) is not worth a sentence. */
const MIN_GAP = 2

type Solid = HorizonStat & { bps: number }

function solid(s: HorizonStat | undefined): s is Solid {
  return !!s && s.bps !== null && s.fills >= MIN_FILLS
}

function at(stats: HorizonStat[], h: number) {
  return stats.find((s) => s.horizon_s === h)
}

function capitalize(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1)
}

/** 1000 -> "$1k", 250 -> "$250". */
function dollars(v: number): string {
  return v >= 1000 ? `$${v / 1000}k` : `$${v}`
}

/** "under $10" -> "fills under $10"; "$1k and up" -> "fills of $1k and up". */
function sizePhrase(b: SizeReport): string {
  return b.label.toLowerCase().startsWith('under') ? `fills under ${b.label.slice(6)}` : `fills of ${b.label}`
}

/** What the largest fills did between the fill and SIZE_HORIZON, when that bucket is shown and solid. */
function largeFillsClause(r: VenueReport): string | null {
  const top = r.by_size.find((b) => b.max_usd === null)
  if (!top) return null
  const start = at(top.stats, 0)
  const later = at(top.stats, SIZE_HORIZON)
  if (!solid(start) || !solid(later)) return null
  const who = `fills over ${dollars(top.min_usd)}`
  const when = `within ${horizonLabel(SIZE_HORIZON)}`
  const gap = start.bps - later.bps
  if (gap >= MIN_GAP) return `${who} give back ${gap.toFixed(1)} bps ${when}`
  if (gap <= -MIN_GAP) return `${who} gain ${Math.abs(gap).toFixed(1)} bps ${when}`
  return `${who} hold ${bps(later.bps)} bps at ${horizonLabel(SIZE_HORIZON)}`
}

/** What happened after the fill across every shown fill, plus the large fill clause. */
function overallSentence(r: VenueReport): string | null {
  const start = at(r.overall, 0)
  if (!solid(start)) return null
  const lead = 'Across all makers on Flint, fills'
  const later = at(r.overall, HEADLINE_HORIZON)
  const tail = solid(later) ? ` and ${bps(later.bps)} bps at ${horizonLabel(HEADLINE_HORIZON)}` : ''
  const big = largeFillsClause(r)
  const head =
    start.bps > 0
      ? `${lead} keep ${bps(start.bps)} bps at the fill${tail}`
      : `${lead} start ${bps(start.bps)} bps against the maker at the fill${tail}`
  return `${head}${big ? `; ${big}` : ''}.`
}

/** Smallest against largest shown size bucket, when both have enough fills. */
function sizeSentence(r: VenueReport): string | null {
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

/**
 * Pairs that lose at every horizon. The indexer picks them (indexer/src/report.rs `underwater`):
 * only pairs with 3+ makers and 30+ fills, so a 2 maker pair is never named.
 */
function pairSentence(r: VenueReport): string | null {
  const under = r.underwater.map((p) => p.split('/')[0])
  if (under.length === 0) return null
  const names = under.length === 1 ? under[0] : `${under.slice(0, -1).join(', ')} and ${under[under.length - 1]}`
  return `${names} ${under.length === 1 ? 'is' : 'are'} underwater at every horizon.`
}

/** The headline for the venue: up to three sentences, possibly none. */
export function findings(r: VenueReport): string[] {
  const overall = overallSentence(r)
  // The size comparison is folded into the first sentence when the top bucket allows it.
  const size = overall && largeFillsClause(r) ? null : sizeSentence(r)
  return [overall, size, pairSentence(r)].filter((s): s is string => s !== null)
}

/**
 * Why the two curve lines differ. The solid line weights each fill by its
 * notional, the dashed one counts every fill once, so a solid line below the
 * dashed one means the larger fills did worse.
 */
export function curveGap(r: VenueReport): string | null {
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

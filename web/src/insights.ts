// Plain sentences drawn from the venue wide report, so the headline stays true
// as the snapshot refreshes. Every claim rests on at least MIN_FILLS fills;
// when the data is thinner, the sentence is left out rather than hedged.
// Figures are quoted at the fill and at HEADLINE_HORIZON, the same two the
// All makers summary uses, so the numbers match. A pair is named only when
// the indexer lists it in `underwater` (3+ makers and 30+ fills).

/** The later of the two horizons quoted in the headline and the All makers summary. */
export const HEADLINE_HORIZON = 300

import type { HorizonStat, VenueReport } from './api'
import { bps, horizonLabel, MIN_FILLS } from './format.ts'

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

/** "Under $10" -> "fills under $10"; "$1k and up" -> "fills of $1k and up". */
function sizePhrase(label: string): string {
  return label.toLowerCase().startsWith('under') ? `fills under ${label.slice(6)}` : `fills of ${label}`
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

/**
 * Smallest against largest shown size bucket at 5m, from the indexer's `size_story` (the same
 * comparison the curve note uses). Only when they are at least 2 bps apart; the numbers only.
 */
function sizeSentence(r: VenueReport): string | null {
  const story = r.size_story
  if (!story || story.verdict === 'neutral') return null
  const when = `by ${horizonLabel(SIZE_HORIZON)}`
  return `${capitalize(sizePhrase(story.largest))} are at ${bps(story.largest_bps)} bps ${when}, against ${bps(story.smallest_bps)} for ${sizePhrase(story.smallest)}.`
}

function nameList(pairs: string[]): string {
  const names = pairs.map((p) => p.split('/')[0])
  return names.length === 1 ? names[0] : `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`
}

/**
 * Pairs at least 1.0 bps below (or above) zero at every horizon. The indexer picks them
 * (indexer/src/report.rs `callouts`): only pairs with 3+ makers and 30+ fills, so a 2 maker pair, a
 * thin pair or a pair sitting at 0.0 is never named.
 */
function pairSentence(r: VenueReport): string | null {
  const parts: string[] = []
  if (r.underwater.length > 0)
    parts.push(`${nameList(r.underwater)} ${r.underwater.length === 1 ? 'is' : 'are'} underwater at every horizon.`)
  if (r.winning.length > 0)
    parts.push(`${nameList(r.winning)} ${r.winning.length === 1 ? 'keeps' : 'keep'} at least 1.0 bps at every horizon.`)
  return parts.length > 0 ? parts.join(' ') : null
}

/** The headline for the venue: up to three sentences, possibly none. */
export function findings(r: VenueReport): string[] {
  const overall = overallSentence(r)
  // The size comparison is folded into the first sentence when the top bucket allows it.
  const size = overall && largeFillsClause(r) ? null : sizeSentence(r)
  return [overall, size, pairSentence(r)].filter((s): s is string => s !== null)
}

/**
 * The note under the curve, at HEADLINE_HORIZON. The solid line weights each fill by its notional,
 * the dashed one counts every fill once. A reading of why they differ is given only when the size
 * buckets back it (indexer/src/report.rs `size_story`: the largest shown bucket at least 2 bps below,
 * or above, the smallest at 5m) and the two lines point the same way. Otherwise the numbers alone,
 * or nothing when the lines are within MIN_GAP of each other.
 */
export function curveGap(r: VenueReport): string | null {
  const at5m = at(r.overall, HEADLINE_HORIZON)
  if (!solid(at5m) || at5m.mean_bps === null) return null
  const w = at5m.bps
  const m = at5m.mean_bps
  if (Math.abs(m - w) < MIN_GAP) return null
  const when = horizonLabel(HEADLINE_HORIZON)
  const verdict = r.size_story?.verdict
  if (verdict === 'larger_worse' && m > w)
    return `At ${when} the average fill is at ${bps(m)} bps but the notional weighted line is at ${bps(w)}: small fills keep their edge and larger fills give it back, which fits larger takers being better informed.`
  if (verdict === 'larger_better' && w > m)
    return `At ${when} the notional weighted line (${bps(w)} bps) sits above the average fill (${bps(m)}): larger fills did better than small ones here.`
  return `At ${when} the average fill is at ${bps(m)} bps and the notional weighted line at ${bps(w)} bps.`
}

/**
 * The caption under the fill size table. It says larger fills give back more only on the rule the
 * narrative uses (indexer/src/report.rs `size_story`: the largest shown bucket at least 2 bps below
 * the smallest at 5m). Otherwise it describes the table and makes no claim.
 */
export function sizeCaption(r: VenueReport): string {
  const base = 'All makers, notional weighted, priced pairs only.'
  const story = r.size_story
  if (story?.verdict === 'larger_worse')
    return `${base} Larger fills give back more here: ${sizePhrase(story.largest)} are at ${bps(story.largest_bps)} bps at ${horizonLabel(SIZE_HORIZON)}, against ${bps(story.smallest_bps)} for ${sizePhrase(story.smallest)}, which points to better informed takers.`
  return `${base} Each row pools the fills in that size range.`
}

/**
 * "Excluding USDT/USDC: +x bps at the fill, +y bps at 5m", from the indexer's `overall_ex_usdt`
 * (the All makers figures without that pair, combined the same way). Null when USDT/USDC isn't
 * priced in the window, or either figure is missing.
 */
export function exUsdtLine(r: VenueReport): string | null {
  const ex = r.overall_ex_usdt
  if (!ex) return null
  const start = at(ex, 0)?.bps ?? null
  const later = at(ex, HEADLINE_HORIZON)?.bps ?? null
  if (start === null || later === null) return null
  return `Excluding USDT/USDC: ${bps(start)} bps at the fill, ${bps(later)} bps at ${horizonLabel(HEADLINE_HORIZON)}`
}

// npm test. insights.ts imports only format.ts and types, so Node runs it as is.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { HorizonStat, SizeStory, VenueReport } from '../src/api.ts'
import { exUsdtLine, sizeCaption } from '../src/insights.ts'

const stat = (horizon_s: number, bps: number | null): HorizonStat =>
  ({ horizon_s, bps, mean_bps: bps, fills: 100, notional: 1000, skipped: 0 }) as HorizonStat

const report = (over: Partial<VenueReport>): VenueReport =>
  ({ overall: [], overall_ex_usdt: null, size_story: null, by_size: [], ...over }) as VenueReport

const story = (verdict: SizeStory['verdict'], smallest_bps: number, largest_bps: number): SizeStory =>
  ({ verdict, smallest: 'Under $10', largest: '$1k and up', smallest_bps, largest_bps }) as SizeStory

test('the size caption says larger fills give back more only for a 2 bp gap at 5m', () => {
  const worse = sizeCaption(report({ size_story: story('larger_worse', 3.0, 1.0) }))
  assert.match(worse, /Larger fills give back more/)
  assert.match(worse, /fills of \$1k and up are at \+1\.0 bps at 5m, against \+3\.0 for fills under \$10/)
  // Under 2 bps the indexer says neutral; the other way round, and with too few buckets, no claim either.
  for (const r of [
    report({ size_story: story('neutral', 3.0, 1.1) }),
    report({ size_story: story('larger_better', 1.0, 3.0) }),
    report({ size_story: null }),
  ]) {
    const caption = sizeCaption(r)
    assert.doesNotMatch(caption, /give back|informed/)
    assert.match(caption, /^All makers, notional weighted, priced pairs only\./)
  }
})

test('the ex USDT line quotes the fill and 5m, and hides when USDT is not priced', () => {
  const r = report({ overall_ex_usdt: [stat(0, 2.34), stat(60, 1), stat(300, -0.04)] })
  assert.equal(exUsdtLine(r), 'Excluding USDT/USDC: +2.3 bps at the fill, 0.0 bps at 5m')
  assert.equal(exUsdtLine(report({ overall_ex_usdt: null })), null)
  assert.equal(exUsdtLine(report({ overall_ex_usdt: [stat(0, 1), stat(300, null)] })), null)
})

test('no copy uses an em dash', () => {
  const texts = [
    sizeCaption(report({ size_story: story('larger_worse', 3, 1) })),
    sizeCaption(report({})),
    exUsdtLine(report({ overall_ex_usdt: [stat(0, 1), stat(300, 1)] })) ?? '',
  ]
  for (const t of texts) assert.ok(!t.includes(String.fromCharCode(0x2014)), t)
})

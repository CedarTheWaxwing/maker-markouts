// npm test (node --test, no extra dependencies). format.ts has no imports, so Node runs it as is.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bps, DECODING_BEHIND_NOTE, freshness, tone, usd } from '../src/format.ts'

test('a value that rounds to zero prints 0.0, never -0.0 or +0.0', () => {
  for (const v of [0, -0, -0.04, 0.04, -0.049, 0.049]) assert.equal(bps(v), '0.0', String(v))
  assert.equal(bps(-0.05), '−0.1')
  assert.equal(bps(0.05), '+0.1')
  assert.equal(bps(-1.23), '−1.2')
  assert.equal(bps(12.36), '+12.4')
  assert.equal(bps(null), 'n/a')
})

test('anything that prints as 0.0 is coloured flat', () => {
  for (const v of [0, -0.04, 0.049]) assert.equal(tone(v), 'flat', String(v))
  assert.equal(tone(-0.05), 'bad')
  assert.equal(tone(0.05), 'good')
})

test('stablecoin spreads use the same one decimal format', () => {
  assert.equal(bps(-2.04), '−2.0')
  assert.equal(bps(0.344195), '+0.3')
})

test('freshness line and the behind note', () => {
  // 2026-12-05 03:41:20 UTC
  const t = 1796442080
  assert.deepEqual(freshness(t, false), { line: 'Newest decoded fill Dec 5, 03:41 UTC.', note: null })
  assert.deepEqual(freshness(t, true), { line: 'Newest decoded fill Dec 5, 03:41 UTC.', note: DECODING_BEHIND_NOTE })
  assert.equal(DECODING_BEHIND_NOTE, 'Decoding is behind; newer fills are still queued.')
  assert.deepEqual(freshness(null, true), { line: null, note: DECODING_BEHIND_NOTE })
  assert.deepEqual(freshness(null, false), { line: null, note: null })
})

test('compact money', () => {
  assert.deepEqual([1_400_000, 893_000, 13_000, 1_234, 250, 2.5].map(usd), ['$1.4M', '$893k', '$13k', '$1.2k', '$250', '$2.50'])
})

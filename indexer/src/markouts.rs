//! Markout math.
//!
//! For a maker fill at price `p`, maker side `s` (+1 bought base, -1 sold),
//! and reference price `m(t)`:
//!
//! `markout(Δ) = s × (m(t + Δ) − p) / p × 10,000` bps
//!
//! Positive means price moved the maker's way after the fill. Δ = 0 is
//! spread capture. Aggregates are notional weighted.

pub const DEFAULT_HORIZONS: &[i64] = &[0, 1, 5, 30, 60, 300];

/// Reference prices older than this at the lookup time are not used.
pub const DEFAULT_MAX_AGE_S: i64 = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Fill {
    pub ts: i64,
    pub side: i8,
    pub price: f64,
    /// Notional in USDC.
    pub notional: f64,
}

pub fn markout_bps(side: i8, fill_price: f64, reference: f64) -> f64 {
    side as f64 * (reference - fill_price) / fill_price * 10_000.0
}

/// Fill price in quote units per base unit, from atoms.
pub fn fill_price(base_atoms: u64, base_decimals: u32, quote_atoms: u64, quote_decimals: u32) -> f64 {
    let base = base_atoms as f64 / 10f64.powi(base_decimals as i32);
    let quote = quote_atoms as f64 / 10f64.powi(quote_decimals as i32);
    quote / base
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct HorizonStat {
    pub horizon_s: i64,
    /// Notional weighted mean markout in bps; `None` when no fill had a price.
    pub bps: Option<f64>,
    /// Plain mean, for comparison with the weighted figure.
    pub mean_bps: Option<f64>,
    pub fills: usize,
    pub notional: f64,
    /// Fills dropped because no fresh enough reference price existed.
    pub skipped: usize,
}

/// Markouts at each horizon. `price_at(t)` returns `(price, age_s)`.
pub fn aggregate<F>(fills: &[Fill], horizons: &[i64], max_age_s: i64, price_at: F) -> Vec<HorizonStat>
where
    F: Fn(i64) -> Option<(f64, i64)>,
{
    horizons
        .iter()
        .map(|&h| {
            let (mut wsum, mut wtot, mut sum, mut n, mut skipped) = (0.0, 0.0, 0.0, 0usize, 0usize);
            for f in fills {
                match price_at(f.ts + h) {
                    Some((m, age)) if age <= max_age_s && f.price > 0.0 => {
                        let bps = markout_bps(f.side, f.price, m);
                        wsum += bps * f.notional;
                        wtot += f.notional;
                        sum += bps;
                        n += 1;
                    }
                    _ => skipped += 1,
                }
            }
            HorizonStat {
                horizon_s: h,
                bps: (wtot > 0.0).then(|| wsum / wtot),
                mean_bps: (n > 0).then(|| sum / n as f64),
                fills: n,
                notional: wtot,
                skipped,
            }
        })
        .collect()
}

/// Fill size buckets by notional in USDC: (lower bound inclusive, upper bound exclusive, label).
pub const SIZE_BUCKETS: &[(f64, Option<f64>, &str)] = &[
    (0.0, Some(10.0), "Under $10"),
    (10.0, Some(100.0), "$10 to $100"),
    (100.0, Some(1_000.0), "$100 to $1k"),
    (1_000.0, None, "$1k and up"),
];

/// Index into `SIZE_BUCKETS` for a fill's notional.
pub fn size_bucket(notional: f64) -> usize {
    SIZE_BUCKETS
        .iter()
        .position(|(lo, hi, _)| notional >= *lo && hi.is_none_or(|h| notional < h))
        .unwrap_or(0)
}

/// Combine per pair stats for the same horizons into one notional weighted
/// set. The plain mean is weighted by fill count.
pub fn combine(parts: &[Vec<HorizonStat>], horizons: &[i64]) -> Vec<HorizonStat> {
    horizons
        .iter()
        .map(|&h| {
            let (mut wsum, mut wtot, mut sum, mut n, mut skipped) = (0.0, 0.0, 0.0, 0usize, 0usize);
            for s in parts.iter().flatten().filter(|s| s.horizon_s == h) {
                wsum += s.bps.unwrap_or(0.0) * s.notional;
                wtot += s.notional;
                sum += s.mean_bps.unwrap_or(0.0) * s.fills as f64;
                n += s.fills;
                skipped += s.skipped;
            }
            HorizonStat {
                horizon_s: h,
                bps: (wtot > 0.0).then(|| wsum / wtot),
                mean_bps: (n > 0).then(|| sum / n as f64),
                fills: n,
                notional: wtot,
                skipped,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_buckets_split_at_bounds() {
        assert_eq!(size_bucket(0.004), 0);
        assert_eq!(size_bucket(9.99), 0);
        assert_eq!(size_bucket(10.0), 1);
        assert_eq!(size_bucket(999.99), 2);
        assert_eq!(size_bucket(1_000.0), 3);
        assert_eq!(size_bucket(250_000.0), 3);
    }

    #[test]
    fn combine_weights_by_notional_and_fill_count() {
        let a = vec![HorizonStat { horizon_s: 0, bps: Some(10.0), mean_bps: Some(20.0), fills: 1, notional: 300.0, skipped: 0 }];
        let b = vec![HorizonStat { horizon_s: 0, bps: Some(-10.0), mean_bps: Some(0.0), fills: 3, notional: 100.0, skipped: 2 }];
        let c = combine(&[a, b], &[0]);
        assert!(close(c[0].bps.unwrap(), (10.0 * 300.0 - 10.0 * 100.0) / 400.0));
        assert!(close(c[0].mean_bps.unwrap(), 20.0 / 4.0));
        assert_eq!((c[0].fills, c[0].skipped), (4, 2));
        assert_eq!(combine(&[], &[0])[0].bps, None);
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn sign_follows_maker_side() {
        // Maker bought at 100, price rises to 101: +100 bps for the maker.
        assert!(close(markout_bps(1, 100.0, 101.0), 100.0));
        // Maker sold at 100, price rises to 101: adverse, -100 bps.
        assert!(close(markout_bps(-1, 100.0, 101.0), -100.0));
        // Maker sold at 100, price falls to 99.5: +50 bps.
        assert!(close(markout_bps(-1, 100.0, 99.5), 50.0));
    }

    #[test]
    fn price_from_atoms() {
        // Day 1 hand check: 3.612939167 WSOL (9 dp) for 249.502353 USDC (6 dp).
        let p = fill_price(3_612_939_167, 9, 249_502_353, 6);
        // Flint's API reported this fill at 69.058.
        assert!((p - 69.058).abs() < 1e-6, "{p}");
    }

    #[test]
    fn aggregate_is_notional_weighted() {
        let fills = vec![
            Fill { ts: 0, side: 1, price: 100.0, notional: 300.0 },  // +10 bps at Δ=1
            Fill { ts: 0, side: -1, price: 100.0, notional: 100.0 }, // -10 bps at Δ=1
        ];
        let stats = aggregate(&fills, &[1], 60, |t| (t == 1).then_some((100.1, 0)));
        let s = &stats[0];
        assert_eq!(s.fills, 2);
        assert!(close(s.bps.unwrap(), (10.0 * 300.0 - 10.0 * 100.0) / 400.0));
        assert!(close(s.mean_bps.unwrap(), 0.0));
        assert!(close(s.notional, 400.0));
    }

    #[test]
    fn stale_or_missing_prices_are_skipped() {
        let fills = vec![
            Fill { ts: 0, side: 1, price: 100.0, notional: 1.0 },
            Fill { ts: 1000, side: 1, price: 100.0, notional: 1.0 },
        ];
        // First fill: fresh price. Second: last trade 120s old.
        let stats = aggregate(&fills, &[0], 60, |t| if t < 1000 { Some((101.0, 0)) } else { Some((101.0, 120)) });
        assert_eq!((stats[0].fills, stats[0].skipped), (1, 1));
        let none = aggregate(&fills, &[0], 60, |_| None);
        assert_eq!(none[0].bps, None);
        assert_eq!(none[0].skipped, 2);
    }

    #[test]
    fn one_stat_per_horizon_in_order() {
        let fills = vec![Fill { ts: 10, side: 1, price: 1.0, notional: 1.0 }];
        let stats = aggregate(&fills, DEFAULT_HORIZONS, 60, |t| Some((1.0 + (t - 10) as f64 * 1e-4, 0)));
        let hs: Vec<i64> = stats.iter().map(|s| s.horizon_s).collect();
        assert_eq!(hs, DEFAULT_HORIZONS);
        // Price rises 1 bp per second, so markout at Δ equals Δ bps.
        for s in &stats {
            assert!((s.bps.unwrap() - s.horizon_s as f64).abs() < 1e-6, "{s:?}");
        }
    }
}

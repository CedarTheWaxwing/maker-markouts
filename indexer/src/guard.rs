//! Anonymity guard for the published, venue wide figures.
//!
//! A pair or fill size bucket is shown only when at least [`MIN_MAKERS`]
//! distinct makers traded in it and no single maker is more than
//! [`MAX_MAKER_SHARE`] of its notional. Anything else is hidden: the page lists
//! it with a fill count and no markouts.
//!
//! Hiding a group also removes its fills from every other grouping and from the
//! totals. Otherwise a hidden bucket could be recovered by subtracting the
//! shown buckets from the overall figure, and a hidden pair the same way.
//! Removing fills can push another group under the limits, so the check repeats
//! until nothing more is hidden.

use std::collections::{BTreeMap, BTreeSet};

/// Fewest distinct makers a shown group may have.
pub const MIN_MAKERS: usize = 3;
/// Largest share of a shown group's notional that one maker may hold.
pub const MAX_MAKER_SHARE: f64 = 0.70;

/// What the guard needs to know about one fill.
#[derive(Debug, Clone, Copy)]
pub struct GuardFill<'a> {
    pub maker_id: i64,
    pub pair: &'a str,
    /// Index into `markouts::SIZE_BUCKETS`.
    pub bucket: usize,
    pub notional: f64,
}

/// The pairs and size buckets that must not be shown.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    pub pairs: BTreeSet<String>,
    pub buckets: BTreeSet<usize>,
}

impl Hidden {
    /// True when a fill on `pair` in size bucket `bucket` falls in a hidden group.
    pub fn covers(&self, pair: &str, bucket: usize) -> bool {
        self.buckets.contains(&bucket) || self.pairs.contains(pair)
    }
}

/// True when one group of `(maker, notional)` fills has too few makers or is
/// dominated by one of them.
pub fn too_concentrated(fills: impl IntoIterator<Item = (i64, f64)>) -> bool {
    let mut by_maker: BTreeMap<i64, f64> = BTreeMap::new();
    for (maker, notional) in fills {
        *by_maker.entry(maker).or_default() += notional.max(0.0);
    }
    if by_maker.len() < MIN_MAKERS {
        return true;
    }
    let total: f64 = by_maker.values().sum();
    // No notional at all: shares are undefined, so show nothing.
    if total <= 0.0 {
        return true;
    }
    by_maker.values().any(|&n| n / total > MAX_MAKER_SHARE)
}

/// Decide which pairs and size buckets to hide for these fills.
pub fn hide_thin_groups(fills: &[GuardFill]) -> Hidden {
    let mut hidden = Hidden::default();
    loop {
        let before = (hidden.pairs.len(), hidden.buckets.len());

        let mut by_pair: BTreeMap<&str, Vec<(i64, f64)>> = BTreeMap::new();
        for f in fills.iter().filter(|f| !hidden.covers(f.pair, f.bucket)) {
            by_pair.entry(f.pair).or_default().push((f.maker_id, f.notional));
        }
        for (pair, group) in by_pair {
            if too_concentrated(group) {
                hidden.pairs.insert(pair.to_string());
            }
        }

        let mut by_bucket: BTreeMap<usize, Vec<(i64, f64)>> = BTreeMap::new();
        for f in fills.iter().filter(|f| !hidden.covers(f.pair, f.bucket)) {
            by_bucket.entry(f.bucket).or_default().push((f.maker_id, f.notional));
        }
        for (bucket, group) in by_bucket {
            if too_concentrated(group) {
                hidden.buckets.insert(bucket);
            }
        }

        if (hidden.pairs.len(), hidden.buckets.len()) == before {
            return hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(maker_id: i64, pair: &'static str, bucket: usize, notional: f64) -> GuardFill<'static> {
        GuardFill { maker_id, pair, bucket, notional }
    }

    #[test]
    fn needs_three_distinct_makers() {
        assert!(too_concentrated([(1, 10.0), (2, 10.0)]));
        assert!(too_concentrated([(1, 10.0), (1, 10.0), (1, 10.0)]), "three fills, one maker");
        assert!(!too_concentrated([(1, 10.0), (2, 10.0), (3, 10.0)]));
        assert!(too_concentrated(std::iter::empty::<(i64, f64)>()));
    }

    #[test]
    fn one_maker_over_seventy_percent_is_hidden() {
        // 71 of 100.
        assert!(too_concentrated([(1, 71.0), (2, 15.0), (3, 14.0)]));
        // Exactly 70 of 100 is not more than 70%.
        assert!(!too_concentrated([(1, 70.0), (2, 15.0), (3, 15.0)]));
        // Many small fills from the others don't help: the share is by notional, not count.
        let mut group = vec![(1, 900.0)];
        group.extend((0..50).map(|i| (2 + i % 2, 1.0)));
        assert!(too_concentrated(group));
    }

    #[test]
    fn zero_notional_groups_are_hidden() {
        assert!(too_concentrated([(1, 0.0), (2, 0.0), (3, 0.0)]));
    }

    #[test]
    fn thin_pair_is_hidden_and_the_rest_stay() {
        let mut fills = Vec::new();
        for m in 1..=3 {
            fills.push(fill(m, "WSOL/USDC", 0, 100.0));
            fills.push(fill(m, "WSOL/USDC", 1, 100.0));
        }
        // ORCA has only two makers.
        fills.push(fill(1, "ORCA/USDC", 0, 100.0));
        fills.push(fill(2, "ORCA/USDC", 1, 100.0));
        let hidden = hide_thin_groups(&fills);
        assert_eq!(hidden.pairs, BTreeSet::from(["ORCA/USDC".to_string()]));
        assert!(hidden.buckets.is_empty());
    }

    #[test]
    fn thin_size_bucket_is_hidden_across_pairs() {
        let mut fills = Vec::new();
        for pair in ["WSOL/USDC", "ORCA/USDC"] {
            for m in 1..=3 {
                fills.push(fill(m, pair, 0, 100.0));
            }
            // Big fills come from makers 1 and 2 only.
            fills.push(fill(1, pair, 3, 5_000.0));
            fills.push(fill(2, pair, 3, 5_000.0));
        }
        let hidden = hide_thin_groups(&fills);
        assert!(hidden.pairs.is_empty());
        assert_eq!(hidden.buckets, BTreeSet::from([3]));
        assert!(hidden.covers("WSOL/USDC", 3));
        assert!(!hidden.covers("WSOL/USDC", 0));
    }

    #[test]
    fn hiding_a_bucket_can_hide_a_pair_that_depended_on_it() {
        // Pair A looks fine with three makers, but maker 3 only ever trades big.
        // Big fills have two makers, so that bucket is hidden, which leaves A with
        // two makers. If A stayed visible, its figures minus the hidden bucket
        // would give away maker 3.
        let mut fills = vec![
            fill(1, "A/USDC", 0, 100.0),
            fill(2, "A/USDC", 0, 100.0),
            fill(3, "A/USDC", 3, 5_000.0),
            fill(1, "A/USDC", 3, 5_000.0),
        ];
        // Pair B keeps the small bucket healthy on its own.
        for m in 1..=3 {
            fills.push(fill(m, "B/USDC", 0, 100.0));
        }
        let hidden = hide_thin_groups(&fills);
        assert_eq!(hidden.buckets, BTreeSet::from([3]));
        assert_eq!(hidden.pairs, BTreeSet::from(["A/USDC".to_string()]));
    }

    #[test]
    fn dominant_maker_hides_a_pair() {
        let fills = vec![
            fill(1, "A/USDC", 0, 900.0),
            fill(2, "A/USDC", 0, 50.0),
            fill(3, "A/USDC", 0, 50.0),
        ];
        let hidden = hide_thin_groups(&fills);
        assert_eq!(hidden.pairs, BTreeSet::from(["A/USDC".to_string()]));
    }

    #[test]
    fn nothing_hidden_when_every_group_is_healthy() {
        let mut fills = Vec::new();
        for pair in ["A/USDC", "B/USDC"] {
            for bucket in [0, 2] {
                for m in 1..=4 {
                    fills.push(fill(m, pair, bucket, 100.0));
                }
            }
        }
        assert_eq!(hide_thin_groups(&fills), Hidden::default());
    }
}

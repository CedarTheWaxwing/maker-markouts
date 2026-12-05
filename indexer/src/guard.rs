//! Which pairs may be scored on their own.
//!
//! A pair is shown only when at least [`MIN_MAKERS_PER_PAIR`] distinct makers
//! traded it in the window. A pair with a single maker would be that maker's
//! markouts, so it is listed with a fill count and nothing else.
//!
//! The venue wide headline and the size buckets pool every priced fill from
//! every maker, including fills on pairs held back here.
//!
//! Delays: a pair with at least [`MIN_MAKERS_FOR_VENUE_DELAY`] makers is
//! published on the short venue delay. Any other pair is published on the long
//! pair delay, and that applies to its fills everywhere (pooled figures, size
//! buckets, latest fills, counts), not only its own row. Otherwise subtracting
//! the other pairs from the pooled totals would recover it on the short delay.
//!
//! Headline: a pair is named in the headline (as winning or losing) only when
//! it has at least [`MIN_MAKERS_TO_NAME`] distinct makers and
//! [`MIN_FILLS_TO_NAME`] fills in the window. With two makers, naming the pair
//! tells each of them how the other did.

use std::collections::{BTreeMap, BTreeSet};

/// Fewest distinct makers a pair needs before its markouts are shown.
pub const MIN_MAKERS_PER_PAIR: usize = 2;

/// Fewest distinct makers a pair needs before its fills are published on the
/// short venue delay. With fewer, one maker could subtract its own fills from
/// any figure that includes the pair and be left with the other maker's, so
/// those fills are published on the long pair delay everywhere.
pub const MIN_MAKERS_FOR_VENUE_DELAY: usize = 3;

/// Fewest distinct makers a pair needs before the headline may name it.
pub const MIN_MAKERS_TO_NAME: usize = 3;

/// Fewest fills a pair needs before the headline may name it. Also the
/// fewest fills a figure needs to be shown at full weight, and the fewest a
/// fill size bucket needs to be shown at all.
pub const MIN_FILLS: usize = 30;

/// Fewest fills a pair needs before the headline may name it.
pub const MIN_FILLS_TO_NAME: usize = MIN_FILLS;

/// Whether the headline may name a pair with this many makers and fills.
pub fn may_name(makers: usize, fills: usize) -> bool {
    makers >= MIN_MAKERS_TO_NAME && fills >= MIN_FILLS_TO_NAME
}

/// The pairs whose fills must wait for the pair delay: fewer than
/// [`MIN_MAKERS_FOR_VENUE_DELAY`] distinct makers in `fills`.
pub fn slow_pairs(fills: &[GuardFill]) -> BTreeSet<String> {
    let mut makers: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    for f in fills {
        makers.entry(f.pair).or_default().insert(f.maker_id);
    }
    makers
        .into_iter()
        .filter(|(_, m)| m.len() < MIN_MAKERS_FOR_VENUE_DELAY)
        .map(|(pair, _)| pair.to_string())
        .collect()
}

/// What the rule needs to know about one fill.
#[derive(Debug, Clone, Copy)]
pub struct GuardFill<'a> {
    pub maker_id: i64,
    pub pair: &'a str,
}

/// The pairs with too few makers to show.
pub fn thin_pairs(fills: &[GuardFill]) -> BTreeSet<String> {
    let mut makers: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    for f in fills {
        makers.entry(f.pair).or_default().insert(f.maker_id);
    }
    makers
        .into_iter()
        .filter(|(_, m)| m.len() < MIN_MAKERS_PER_PAIR)
        .map(|(pair, _)| pair.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(maker_id: i64, pair: &str) -> GuardFill<'_> {
        GuardFill { maker_id, pair }
    }

    #[test]
    fn a_pair_needs_two_distinct_makers() {
        let fills = vec![
            fill(1, "WSOL/USDC"),
            fill(2, "WSOL/USDC"),
            fill(1, "ORCA/USDC"),
            fill(1, "ORCA/USDC"),
            fill(1, "ORCA/USDC"),
        ];
        // Many fills from one maker are still one maker.
        assert_eq!(thin_pairs(&fills), BTreeSet::from(["ORCA/USDC".to_string()]));
    }

    #[test]
    fn two_makers_is_enough_whatever_their_split() {
        // No share cap: one maker with 99% of the fills still leaves the pair visible.
        let mut fills = vec![fill(2, "ORCA/USDC")];
        fills.extend((0..99).map(|_| fill(1, "ORCA/USDC")));
        assert!(thin_pairs(&fills).is_empty());
    }

    #[test]
    fn each_pair_is_judged_on_its_own_makers() {
        let fills = vec![
            fill(1, "A/USDC"),
            fill(2, "A/USDC"),
            fill(3, "B/USDC"),
            fill(3, "C/USDC"),
            fill(4, "C/USDC"),
        ];
        assert_eq!(thin_pairs(&fills), BTreeSet::from(["B/USDC".to_string()]));
    }

    #[test]
    fn fewer_than_three_makers_means_the_pair_delay() {
        let fills = vec![
            fill(1, "A/USDC"),
            fill(2, "A/USDC"),
            fill(3, "A/USDC"),
            fill(1, "B/USDC"),
            fill(2, "B/USDC"),
            fill(1, "C/USDC"),
        ];
        assert_eq!(slow_pairs(&fills), BTreeSet::from(["B/USDC".to_string(), "C/USDC".to_string()]));
    }

    #[test]
    fn the_headline_names_only_pairs_with_three_makers_and_thirty_fills() {
        assert!(!may_name(2, 63), "a 2 maker pair is never named");
        assert!(!may_name(2, 10_000));
        assert!(!may_name(3, 29), "a 3 maker pair under 30 fills is never named");
        assert!(may_name(3, 30));
        assert!(may_name(5, 400));
    }

    #[test]
    fn no_fills_hides_nothing() {
        assert!(thin_pairs(&[]).is_empty());
    }
}

//! Which pairs may be scored on their own.
//!
//! A pair is shown only when at least [`MIN_MAKERS_PER_PAIR`] distinct makers
//! traded it in the window. A pair with a single maker would be that maker's
//! markouts, so it is listed with a fill count and nothing else.
//!
//! The rule applies to pairs only. The venue wide headline and the size buckets
//! always pool every priced fill from every maker, including fills on pairs
//! held back here.

use std::collections::{BTreeMap, BTreeSet};

/// Fewest distinct makers a pair needs before its markouts are shown.
pub const MIN_MAKERS_PER_PAIR: usize = 2;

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
    fn no_fills_hides_nothing() {
        assert!(thin_pairs(&[]).is_empty());
    }
}

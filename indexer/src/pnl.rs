//! Maker PnL and inventory for the fills we can see.
//!
//! The indexer only sees fills inside its window, so inventory starts at zero
//! at the first indexed fill. Realized PnL uses average cost: buying adds to
//! the position at its fill price; selling against a long (or buying against
//! a short) realizes `(exit − average cost) × size`. Unrealized PnL marks the
//! open position at a reference price.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PnlFill {
    pub ts: i64,
    /// +1 maker bought base, -1 maker sold base.
    pub side: i8,
    pub base: f64,
    pub quote: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PnlPoint {
    pub ts: i64,
    /// Base units held after this fill. Not published.
    #[serde(skip)]
    pub inventory: f64,
    pub realized: f64,
    /// Realized plus the position marked at this fill's price. Not published.
    #[serde(skip)]
    pub total: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
/// Only realized PnL and volumes are published: the open position (inventory,
/// average cost, mark and unrealized PnL) is computed but never serialized.
pub struct PnlReport {
    #[serde(skip)]
    pub inventory: f64,
    #[serde(skip)]
    pub avg_cost: Option<f64>,
    pub realized: f64,
    #[serde(skip)]
    pub unrealized: Option<f64>,
    #[serde(skip)]
    pub total: Option<f64>,
    #[serde(skip)]
    pub mark: Option<f64>,
    pub bought_base: f64,
    pub sold_base: f64,
    pub series: Vec<PnlPoint>,
}

const EPS: f64 = 1e-12;

pub fn pnl(fills: &[PnlFill], mark: Option<f64>) -> PnlReport {
    let (mut pos, mut avg, mut realized) = (0.0f64, 0.0f64, 0.0f64);
    let (mut bought, mut sold) = (0.0, 0.0);
    let mut series = Vec::with_capacity(fills.len());
    for f in fills {
        if f.base <= 0.0 {
            continue;
        }
        let px = f.quote / f.base;
        let signed = f.side as f64 * f.base;
        if f.side > 0 {
            bought += f.base;
        } else {
            sold += f.base;
        }
        if pos.abs() < EPS || pos.signum() == signed.signum() {
            // Opening or adding: new weighted average cost.
            let new_pos = pos + signed;
            avg = (avg * pos.abs() + px * f.base) / new_pos.abs();
            pos = new_pos;
        } else {
            // Reducing, closing or flipping.
            let closing = f.base.min(pos.abs());
            realized += closing * (px - avg) * pos.signum();
            let new_pos = pos + signed;
            if new_pos.abs() < EPS {
                pos = 0.0;
                avg = 0.0;
            } else if new_pos.signum() != pos.signum() {
                // Flipped: the remainder opens at this fill's price.
                pos = new_pos;
                avg = px;
            } else {
                pos = new_pos;
            }
        }
        series.push(PnlPoint { ts: f.ts, inventory: pos, realized, total: realized + pos * (px - avg) });
    }
    let unrealized = if pos.abs() < EPS { Some(0.0) } else { mark.map(|m| pos * (m - avg)) };
    PnlReport {
        inventory: pos,
        avg_cost: (pos.abs() >= EPS).then_some(avg),
        realized,
        total: unrealized.map(|u| realized + u),
        unrealized,
        mark,
        bought_base: bought,
        sold_base: sold,
        series,
    }
}

/// Keep at most `max` points, always including the first and last.
pub fn thin<T: Clone>(points: &[T], max: usize) -> Vec<T> {
    if points.len() <= max || max < 2 {
        return points.to_vec();
    }
    let step = (points.len() - 1) as f64 / (max - 1) as f64;
    (0..max).map(|i| points[((i as f64) * step).round() as usize].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buy(base: f64, px: f64) -> PnlFill {
        PnlFill { ts: 0, side: 1, base, quote: base * px }
    }
    fn sell(base: f64, px: f64) -> PnlFill {
        PnlFill { ts: 0, side: -1, base, quote: base * px }
    }
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn round_trip_realizes_spread() {
        let r = pnl(&[buy(10.0, 1.00), sell(10.0, 1.02)], Some(5.0));
        assert!(close(r.realized, 0.2));
        assert!(close(r.inventory, 0.0));
        assert_eq!(r.avg_cost, None);
        assert_eq!(r.unrealized, Some(0.0));
        assert!(close(r.total.unwrap(), 0.2));
    }

    #[test]
    fn average_cost_across_buys() {
        let r = pnl(&[buy(1.0, 10.0), buy(3.0, 14.0), sell(2.0, 15.0)], Some(16.0));
        // Average 13; sell 2 at 15 realizes 4; 2 left marked at 16 is +6.
        assert!(close(r.realized, 4.0));
        assert!(close(r.avg_cost.unwrap(), 13.0));
        assert!(close(r.unrealized.unwrap(), 6.0));
        assert!(close(r.total.unwrap(), 10.0));
    }

    #[test]
    fn short_side_mirrors_long() {
        let r = pnl(&[sell(5.0, 2.0), buy(5.0, 1.9)], None);
        assert!(close(r.realized, 0.5));
        assert!(close(r.inventory, 0.0));
    }

    #[test]
    fn flip_opens_remainder_at_fill_price() {
        let r = pnl(&[buy(2.0, 10.0), sell(5.0, 11.0)], Some(10.5));
        // Closes 2 long for +2, opens 3 short at 11; marked at 10.5 that's +1.5.
        assert!(close(r.realized, 2.0));
        assert!(close(r.inventory, -3.0));
        assert!(close(r.avg_cost.unwrap(), 11.0));
        assert!(close(r.unrealized.unwrap(), 1.5));
    }

    #[test]
    fn no_mark_means_no_total_while_holding() {
        let r = pnl(&[buy(1.0, 10.0)], None);
        assert_eq!(r.unrealized, None);
        assert_eq!(r.total, None);
    }

    #[test]
    fn series_tracks_inventory_and_marks_at_fill_price() {
        let r = pnl(&[buy(2.0, 10.0), sell(1.0, 12.0), sell(1.0, 9.0)], None);
        let inv: Vec<f64> = r.series.iter().map(|p| p.inventory).collect();
        assert_eq!(inv, vec![2.0, 1.0, 0.0]);
        assert!(close(r.series[1].total, 2.0 + 1.0 * (12.0 - 10.0)));
        assert!(close(r.series[2].realized, 1.0));
    }

    #[test]
    fn thin_keeps_ends() {
        let v: Vec<i32> = (0..100).collect();
        let t = thin(&v, 5);
        assert_eq!(t.len(), 5);
        assert_eq!((t[0], t[4]), (0, 99));
        assert_eq!(thin(&v[..3], 5), vec![0, 1, 2]);
    }
}

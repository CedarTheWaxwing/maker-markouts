//! Venue wide reports shared by the CLI, the API and the static export.
//!
//! Every figure pools all makers. Fills carry no maker identity once they
//! leave this module, and pairs and size buckets without enough makers are held
//! back by [`crate::guard`] and reported as fill counts only.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::Serialize;

use crate::guard::{hide_thin_groups, GuardFill};
use crate::markouts::{aggregate, combine, markout_bps, size_bucket, Fill, HorizonStat, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S, SIZE_BUCKETS};
use crate::prices::{PriceSource, Reference, Series};
use crate::store::{FillRow, Store};

/// Seconds of history kept before each fill, so `m(t)` has a recent trade.
pub const PRICE_LOOKBACK_S: i64 = 120;

/// Rows in the "Latest fills" table.
pub const RECENT_FILLS: usize = 50;

#[derive(Debug, Clone, Serialize)]
pub struct PairReport {
    pub pair: String,
    pub source: String,
    /// How many distinct makers traded the pair. A count only.
    pub makers: usize,
    pub fills: usize,
    pub notional: f64,
    pub stats: Vec<HorizonStat>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SizeReport {
    pub label: String,
    /// Notional bounds in USDC: `min_usd <= notional < max_usd`.
    pub min_usd: f64,
    pub max_usd: Option<f64>,
    /// Priced fills in this bucket.
    pub fills: usize,
    pub notional: f64,
    pub stats: Vec<HorizonStat>,
}

/// A pair with no reference price: fill count only.
#[derive(Debug, Clone, Serialize)]
pub struct UnpricedPair {
    pub pair: String,
    pub fills: usize,
}

/// A pair or size bucket held back by the anonymity guard: fill count only.
#[derive(Debug, Clone, Serialize)]
pub struct HiddenGroup {
    /// `"pair"` or `"size"`.
    pub kind: &'static str,
    pub label: String,
    pub fills: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct VenueReport {
    pub horizons: Vec<i64>,
    pub max_age_s: i64,
    /// Every decoded fill in the window, shown or not.
    pub fills: usize,
    /// Distinct makers active in the window. A count only.
    pub makers: usize,
    pub first_ts: Option<i64>,
    pub last_ts: Option<i64>,
    /// Fills behind the figures below (priced, and not held back).
    pub shown_fills: usize,
    pub notional: f64,
    pub pairs: Vec<PairReport>,
    pub unpriced: Vec<UnpricedPair>,
    pub hidden: Vec<HiddenGroup>,
    /// Notional weighted across the shown pairs.
    pub overall: Vec<HorizonStat>,
    /// The same markouts split by fill size, across the shown pairs.
    pub by_size: Vec<SizeReport>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FillView {
    pub signature: String,
    pub event_index: i64,
    pub ts: i64,
    pub pair: String,
    pub side: i8,
    pub price: f64,
    pub size: f64,
    pub notional: f64,
    /// Markout per requested horizon; `None` when no fresh price existed.
    pub markouts: Vec<Option<f64>>,
}

/// The newest fills for the "Latest fills" table. Only fills on priced pairs
/// and sizes that pass the guard are kept; `left_out` says how many in the
/// window were skipped.
#[derive(Debug, Clone, Serialize)]
pub struct RecentFills {
    pub horizons: Vec<i64>,
    pub max_age_s: i64,
    pub fills: Vec<FillView>,
    pub left_out: usize,
}

/// What `GET /api/overview` and the static `overview.json` hold.
#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub markouts: VenueReport,
    pub fills: RecentFills,
}

pub async fn reference_for(store: &Store, pair: &str, start: i64, end: i64) -> Result<Option<(Reference, String)>> {
    let Some(source) = PriceSource::for_pair(pair) else { return Ok(None) };
    let symbols = source.symbols();
    let mut series = Vec::with_capacity(symbols.len());
    for symbol in &symbols {
        series.push(Series::new(store.price_series(symbol, start, end).await?));
    }
    let reference = if series.len() == 2 {
        let den = series.pop().unwrap();
        Reference::Ratio(series.pop().unwrap(), den)
    } else {
        Reference::Direct(series.pop().unwrap())
    };
    Ok(Some((reference, source.label())))
}

fn to_fill(f: &FillRow) -> Fill {
    Fill { ts: f.block_time, side: f.maker_side, price: f.price(), notional: f.notional() }
}

fn group_by_pair(rows: Vec<FillRow>) -> BTreeMap<String, Vec<FillRow>> {
    let mut by_pair: BTreeMap<String, Vec<FillRow>> = BTreeMap::new();
    for f in rows {
        by_pair.entry(f.pair.clone()).or_default().push(f);
    }
    by_pair
}

/// A window's fills split into what may be shown and what may not.
struct Partition {
    /// Every fill in the window.
    total: usize,
    makers: usize,
    /// Priced fills outside any hidden group, oldest first.
    shown: Vec<FillRow>,
    unpriced: Vec<UnpricedPair>,
    hidden: Vec<HiddenGroup>,
}

fn partition(rows: Vec<FillRow>) -> Partition {
    let total = rows.len();
    let makers = rows.iter().map(|f| f.maker_id).collect::<BTreeSet<_>>().len();
    let (priced, unpriced_rows): (Vec<FillRow>, Vec<FillRow>) =
        rows.into_iter().partition(|f| PriceSource::for_pair(&f.pair).is_some());

    let guard: Vec<GuardFill> = priced
        .iter()
        .map(|f| GuardFill { maker_id: f.maker_id, pair: &f.pair, bucket: size_bucket(f.notional()), notional: f.notional() })
        .collect();
    let hide = hide_thin_groups(&guard);

    // Fill counts for the hidden groups. A fill in a hidden pair counts there only.
    let mut pair_fills: BTreeMap<&str, usize> = BTreeMap::new();
    let mut bucket_fills: BTreeMap<usize, usize> = BTreeMap::new();
    for f in &priced {
        let bucket = size_bucket(f.notional());
        if hide.pairs.contains(&f.pair) {
            *pair_fills.entry(&f.pair).or_default() += 1;
        } else if hide.buckets.contains(&bucket) {
            *bucket_fills.entry(bucket).or_default() += 1;
        }
    }
    let mut hidden: Vec<HiddenGroup> =
        pair_fills.into_iter().map(|(pair, fills)| HiddenGroup { kind: "pair", label: pair.to_string(), fills }).collect();
    hidden.sort_by(|a, b| b.fills.cmp(&a.fills).then_with(|| a.label.cmp(&b.label)));
    hidden.extend(bucket_fills.into_iter().map(|(b, fills)| HiddenGroup {
        kind: "size",
        label: SIZE_BUCKETS[b].2.to_string(),
        fills,
    }));

    let mut unpriced: Vec<UnpricedPair> =
        group_by_pair(unpriced_rows).into_iter().map(|(pair, rows)| UnpricedPair { pair, fills: rows.len() }).collect();
    unpriced.sort_by(|a, b| b.fills.cmp(&a.fills).then_with(|| a.pair.cmp(&b.pair)));

    let shown = priced.into_iter().filter(|f| !hide.covers(&f.pair, size_bucket(f.notional()))).collect();
    Partition { total, makers, shown, unpriced, hidden }
}

struct Summary {
    pairs: Vec<PairReport>,
    overall: Vec<HorizonStat>,
    by_size: Vec<SizeReport>,
}

/// Markouts for fills that may be shown: per pair, overall and by size.
async fn summarize(store: &Store, rows: Vec<FillRow>, horizons: &[i64], max_age_s: i64) -> Result<Summary> {
    let max_h = horizons.iter().copied().max().unwrap_or(0);
    let mut pairs = Vec::new();
    let mut pair_stats: Vec<Vec<HorizonStat>> = Vec::new();
    // Per size bucket: per pair stats, fill count, notional.
    let mut size_parts: Vec<(Vec<Vec<HorizonStat>>, usize, f64)> = vec![(Vec::new(), 0, 0.0); SIZE_BUCKETS.len()];
    for (label, rows) in group_by_pair(rows) {
        let first = rows.first().unwrap().block_time;
        let last = rows.last().unwrap().block_time;
        let Some((reference, source)) = reference_for(store, &label, first - PRICE_LOOKBACK_S, last + max_h + 1).await? else {
            continue;
        };
        let fills: Vec<Fill> = rows.iter().map(to_fill).collect();
        for (b, part) in size_parts.iter_mut().enumerate() {
            let in_bucket: Vec<Fill> = fills.iter().filter(|f| size_bucket(f.notional) == b).cloned().collect();
            if in_bucket.is_empty() {
                continue;
            }
            part.1 += in_bucket.len();
            part.2 += in_bucket.iter().map(|f| f.notional).sum::<f64>();
            part.0.push(aggregate(&in_bucket, horizons, max_age_s, |t| reference.at(t)));
        }
        let stats = aggregate(&fills, horizons, max_age_s, |t| reference.at(t));
        pair_stats.push(stats.clone());
        pairs.push(PairReport {
            makers: rows.iter().map(|f| f.maker_id).collect::<BTreeSet<_>>().len(),
            fills: rows.len(),
            notional: rows.iter().map(FillRow::notional).sum(),
            pair: label,
            source,
            stats,
        });
    }
    pairs.sort_by(|a, b| b.notional.total_cmp(&a.notional));
    let overall = combine(&pair_stats, horizons);
    let by_size = SIZE_BUCKETS
        .iter()
        .zip(size_parts)
        .map(|((lo, hi, label), (parts, n, notional))| SizeReport {
            label: label.to_string(),
            min_usd: *lo,
            max_usd: *hi,
            fills: n,
            notional,
            stats: combine(&parts, horizons),
        })
        .collect();
    Ok(Summary { pairs, overall, by_size })
}

/// Markouts across every maker for fills at or after `since`, optionally for one pair.
pub async fn venue_report(
    store: &Store,
    pair: Option<&str>,
    horizons: &[i64],
    max_age_s: i64,
    since: Option<i64>,
) -> Result<VenueReport> {
    let rows = store.fills_for(None, pair, since).await?;
    let first_ts = rows.first().map(|f| f.block_time);
    let last_ts = rows.last().map(|f| f.block_time);
    let p = partition(rows);
    let shown_fills = p.shown.len();
    // A fold, not `sum()`: summing no fills would give -0.0, which prints as "-0.0" in JSON.
    let notional = p.shown.iter().fold(0.0, |a, f| a + f.notional());
    let s = summarize(store, p.shown, horizons, max_age_s).await?;
    Ok(VenueReport {
        horizons: horizons.to_vec(),
        max_age_s,
        fills: p.total,
        makers: p.makers,
        first_ts,
        last_ts,
        shown_fills,
        notional,
        pairs: s.pairs,
        unpriced: p.unpriced,
        hidden: p.hidden,
        overall: s.overall,
        by_size: s.by_size,
    })
}

/// Most recent shown fills first, each with markouts at `horizons`.
pub async fn recent_fills(
    store: &Store,
    pair: Option<&str>,
    horizons: &[i64],
    max_age_s: i64,
    limit: usize,
    since: Option<i64>,
) -> Result<RecentFills> {
    let rows = store.fills_for(None, pair, since).await?;
    let p = partition(rows);
    let left_out = p.total - p.shown.len();
    let mut rows = p.shown;
    rows.reverse();
    rows.truncate(limit);
    let max_h = horizons.iter().copied().max().unwrap_or(0);
    let mut out = Vec::with_capacity(rows.len());
    for (label, group) in group_by_pair(rows) {
        let first = group.iter().map(|f| f.block_time).min().unwrap();
        let last = group.iter().map(|f| f.block_time).max().unwrap();
        let reference = reference_for(store, &label, first - PRICE_LOOKBACK_S, last + max_h + 1).await?;
        for f in group {
            let price = f.price();
            let markouts = horizons
                .iter()
                .map(|h| {
                    let (r, _) = reference.as_ref()?;
                    let (m, age) = r.at(f.block_time + h)?;
                    (age <= max_age_s).then(|| markout_bps(f.maker_side, price, m))
                })
                .collect();
            out.push(FillView {
                size: f.base_atoms as f64 / 10f64.powi(f.base_decimals as i32),
                notional: f.notional(),
                price,
                markouts,
                ts: f.block_time,
                side: f.maker_side,
                event_index: f.event_index,
                signature: f.signature,
                pair: f.pair,
            });
        }
    }
    out.sort_by(|a, b| b.ts.cmp(&a.ts).then(a.signature.cmp(&b.signature)).then(a.event_index.cmp(&b.event_index)));
    Ok(RecentFills { horizons: horizons.to_vec(), max_age_s, fills: out, left_out })
}

/// The page's data for fills at or after `since`: venue wide markouts and the latest fills.
pub async fn overview(store: &Store, since: Option<i64>) -> Result<Overview> {
    Ok(Overview {
        markouts: venue_report(store, None, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S, since).await?,
        fills: recent_fills(store, None, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S, RECENT_FILLS, since).await?,
    })
}

/// Coverage for `/api/coverage` and the static `coverage.json`. Fill counts
/// only: pair volume stays out because it can belong to one maker.
pub async fn coverage_json(store: &Store, since: Option<i64>) -> Result<serde_json::Value> {
    let c = store.coverage(since).await?;
    let pairs: Vec<serde_json::Value> = store
        .fills_by_pair(since)
        .await?
        .into_iter()
        .map(|(pair, fills, _)| {
            let source = PriceSource::for_pair(&pair).map(|p| p.label());
            serde_json::json!({ "pair": pair, "fills": fills, "source": source })
        })
        .collect();
    Ok(serde_json::json!({ "indexing": c, "pairs": pairs }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(maker_id: i64, pair: &str, quote_usdc: u64) -> FillRow {
        FillRow {
            signature: format!("sig{maker_id}{pair}{quote_usdc}"),
            event_index: 0,
            block_time: 1_000,
            maker_id,
            pair: pair.to_string(),
            maker_side: 1,
            base_atoms: 1_000_000_000,
            quote_atoms: quote_usdc * 1_000_000,
            base_decimals: 9,
            quote_decimals: 6,
        }
    }

    #[test]
    fn partition_holds_back_pairs_without_enough_makers_and_reports_counts_only() {
        let mut rows = Vec::new();
        // WSOL: three makers, balanced.
        for maker in [1, 2, 3] {
            rows.push(row(maker, "WSOL/USDC", 50));
        }
        // ORCA: two makers.
        rows.push(row(1, "ORCA/USDC", 50));
        rows.push(row(2, "ORCA/USDC", 50));
        rows.push(row(2, "ORCA/USDC", 50));
        // A pair with no reference price.
        rows.push(row(1, "SKR/USDC", 50));

        let p = partition(rows);
        assert_eq!(p.total, 7);
        assert_eq!(p.makers, 3);
        assert_eq!(p.shown.len(), 3);
        assert!(p.shown.iter().all(|f| f.pair == "WSOL/USDC"));
        assert_eq!(p.hidden.len(), 1);
        assert_eq!((p.hidden[0].kind, p.hidden[0].label.as_str(), p.hidden[0].fills), ("pair", "ORCA/USDC", 3));
        assert_eq!((p.unpriced[0].pair.as_str(), p.unpriced[0].fills), ("SKR/USDC", 1));
    }

    #[test]
    fn hidden_figures_carry_no_markouts_or_notional() {
        let mut rows = Vec::new();
        for maker in [1, 2, 3] {
            rows.push(row(maker, "WSOL/USDC", 50));
        }
        rows.push(row(1, "ORCA/USDC", 5_000));
        let hidden = partition(rows).hidden;
        let json = serde_json::to_string(&hidden).unwrap();
        assert_eq!(json, r#"[{"kind":"pair","label":"ORCA/USDC","fills":1}]"#);
    }
}


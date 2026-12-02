//! Per maker reports shared by the CLI and the API.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use crate::markouts::{aggregate, combine, markout_bps, size_bucket, Fill, HorizonStat, SIZE_BUCKETS};
use crate::prices::{PriceSource, Reference, Series};
use crate::store::{FillRow, Store};

/// Seconds of history kept before each fill, so `m(t)` has a recent trade.
pub const PRICE_LOOKBACK_S: i64 = 120;

#[derive(Debug, Clone, Serialize)]
pub struct PairReport {
    pub pair: String,
    /// `None` when the pair has no reference price.
    pub source: Option<String>,
    pub fills: usize,
    pub notional: f64,
    pub first_ts: i64,
    pub last_ts: i64,
    pub stats: Vec<HorizonStat>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MakerReport {
    pub maker_id: Option<i64>,
    pub horizons: Vec<i64>,
    pub max_age_s: i64,
    pub fills: usize,
    pub priced_fills: usize,
    pub notional: f64,
    pub first_ts: Option<i64>,
    pub last_ts: Option<i64>,
    pub pairs: Vec<PairReport>,
    /// Notional weighted across priced pairs.
    pub overall: Vec<HorizonStat>,
    /// The same markouts split by fill size, across priced pairs.
    pub by_size: Vec<SizeReport>,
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

#[derive(Debug, Clone, Serialize)]
pub struct FillView {
    pub signature: String,
    pub event_index: i64,
    pub ts: i64,
    pub maker_id: i64,
    pub pair: String,
    pub side: i8,
    pub price: f64,
    pub size: f64,
    pub notional: f64,
    /// Markout per requested horizon; `None` when no fresh price existed.
    pub markouts: Vec<Option<f64>>,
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

pub async fn maker_report(
    store: &Store,
    maker: Option<i64>,
    pair: Option<&str>,
    horizons: &[i64],
    max_age_s: i64,
    since: Option<i64>,
) -> Result<MakerReport> {
    let rows = store.fills_for(maker, pair, since).await?;
    let fills = rows.len();
    let notional = rows.iter().map(FillRow::notional).sum();
    let first_ts = rows.first().map(|f| f.block_time);
    let last_ts = rows.last().map(|f| f.block_time);
    let max_h = horizons.iter().copied().max().unwrap_or(0);

    let mut pairs = Vec::new();
    let mut priced_fills = 0;
    let mut pair_stats: Vec<Vec<HorizonStat>> = Vec::new();
    // Per size bucket: per pair stats, priced fill count, notional.
    let mut size_parts: Vec<(Vec<Vec<HorizonStat>>, usize, f64)> = vec![(Vec::new(), 0, 0.0); SIZE_BUCKETS.len()];
    for (label, rows) in group_by_pair(rows) {
        let first = rows.first().unwrap().block_time;
        let last = rows.last().unwrap().block_time;
        let reference = reference_for(store, &label, first - PRICE_LOOKBACK_S, last + max_h + 1).await?;
        let (stats, source) = match &reference {
            Some((r, src)) => {
                priced_fills += rows.len();
                let fills: Vec<Fill> = rows.iter().map(to_fill).collect();
                for (b, part) in size_parts.iter_mut().enumerate() {
                    let in_bucket: Vec<Fill> = fills.iter().filter(|f| size_bucket(f.notional) == b).cloned().collect();
                    if in_bucket.is_empty() {
                        continue;
                    }
                    part.1 += in_bucket.len();
                    part.2 += in_bucket.iter().map(|f| f.notional).sum::<f64>();
                    part.0.push(aggregate(&in_bucket, horizons, max_age_s, |t| r.at(t)));
                }
                (aggregate(&fills, horizons, max_age_s, |t| r.at(t)), Some(src.clone()))
            }
            None => (Vec::new(), None),
        };
        pair_stats.push(stats.clone());
        pairs.push(PairReport {
            fills: rows.len(),
            notional: rows.iter().map(FillRow::notional).sum(),
            first_ts: first,
            last_ts: last,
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
    Ok(MakerReport {
        maker_id: maker,
        horizons: horizons.to_vec(),
        max_age_s,
        fills,
        priced_fills,
        notional,
        first_ts,
        last_ts,
        pairs,
        overall,
        by_size,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct PairPnl {
    pub pair: String,
    pub base: String,
    /// Where the mark price came from: a reference source, or "last fill".
    pub mark_source: String,
    pub fills: usize,
    pub pnl: crate::pnl::PnlReport,
}

/// PnL and inventory per pair, inventory starting at zero at the first indexed fill.
pub async fn maker_pnl(store: &Store, maker: i64, max_points: usize, since: Option<i64>) -> Result<Vec<PairPnl>> {
    let rows = store.fills_for(Some(maker), None, since).await?;
    let mut out = Vec::new();
    for (label, rows) in group_by_pair(rows) {
        let last = rows.last().unwrap();
        let reference = reference_for(store, &label, last.block_time - PRICE_LOOKBACK_S, last.block_time + 3600).await?;
        // Mark at the latest reference price we hold, else at the last fill.
        let (mark, mark_source) = match reference.as_ref().and_then(|(r, src)| r.at(last.block_time + 3600).map(|(m, _)| (m, src.clone()))) {
            Some((m, src)) => (m, src),
            None => (last.price(), "last fill".to_string()),
        };
        let fills: Vec<crate::pnl::PnlFill> = rows
            .iter()
            .map(|f| crate::pnl::PnlFill {
                ts: f.block_time,
                side: f.maker_side,
                base: f.base_atoms as f64 / 10f64.powi(f.base_decimals as i32),
                quote: f.notional(),
            })
            .collect();
        let mut pnl = crate::pnl::pnl(&fills, Some(mark));
        pnl.series = crate::pnl::thin(&pnl.series, max_points);
        out.push(PairPnl {
            base: label.split('/').next().unwrap_or_default().to_string(),
            pair: label,
            mark_source,
            fills: rows.len(),
            pnl,
        });
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.fills));
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
pub struct ChartFill {
    pub ts: i64,
    pub side: i8,
    pub price: f64,
    pub notional: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChartData {
    pub pair: String,
    pub source: Option<String>,
    /// (unix seconds, reference price), sampled every `step_s` and at each fill.
    pub prices: Vec<(i64, f64)>,
    pub step_s: i64,
    pub fills: Vec<ChartFill>,
}

/// Reference price line plus one marker per fill, for one maker and pair.
pub async fn chart_data(
    store: &Store,
    maker: i64,
    pair: &str,
    max_fills: usize,
    since: Option<i64>,
) -> Result<ChartData> {
    let mut rows = store.fills_for(Some(maker), Some(pair), since).await?;
    if rows.len() > max_fills {
        rows.drain(..rows.len() - max_fills);
    }
    let fills: Vec<ChartFill> = rows
        .iter()
        .map(|f| ChartFill { ts: f.block_time, side: f.maker_side, price: f.price(), notional: f.notional() })
        .collect();
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Ok(ChartData { pair: pair.into(), source: None, prices: vec![], step_s: 60, fills });
    };
    let (start, end) = (first.block_time - PRICE_LOOKBACK_S, last.block_time + 300);
    let Some((reference, source)) = reference_for(store, pair, start, end).await? else {
        return Ok(ChartData { pair: pair.into(), source: None, prices: vec![], step_s: 60, fills });
    };
    // Aim for about 4,000 samples whatever the range.
    let step_s = (((end - start) / 4000).max(1) as f64).max(1.0) as i64;
    let mut times: Vec<i64> = (start..=end).step_by(step_s as usize).collect();
    times.extend(rows.iter().map(|f| f.block_time));
    times.sort_unstable();
    times.dedup();
    let prices = times
        .into_iter()
        .filter_map(|t| reference.at(t).filter(|(_, age)| *age <= crate::markouts::DEFAULT_MAX_AGE_S).map(|(p, _)| (t, p)))
        .collect();
    Ok(ChartData { pair: pair.into(), source: Some(source), prices, step_s, fills })
}

/// Most recent fills first, each with markouts at `horizons`.
/// The newest fills for the "Latest fills" table. When the maker has fills on
/// priced pairs, only those are kept (the table is about markouts, and rows of
/// n/a read as broken); `unpriced_left_out` says how many were skipped.
#[derive(Debug, Clone, Serialize)]
pub struct RecentFills {
    pub fills: Vec<FillView>,
    pub unpriced_left_out: usize,
}

pub async fn recent_fills(
    store: &Store,
    maker: Option<i64>,
    pair: Option<&str>,
    horizons: &[i64],
    max_age_s: i64,
    limit: usize,
    since: Option<i64>,
) -> Result<RecentFills> {
    let mut rows = store.fills_for(maker, pair, since).await?;
    let priced = |f: &FillRow| PriceSource::for_pair(&f.pair).is_some();
    let mut unpriced_left_out = 0;
    if rows.iter().any(priced) {
        let before = rows.len();
        rows.retain(priced);
        unpriced_left_out = before - rows.len();
    }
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
                maker_id: f.maker_id,
                side: f.maker_side,
                event_index: f.event_index,
                signature: f.signature,
                pair: f.pair,
            });
        }
    }
    out.sort_by(|a, b| b.ts.cmp(&a.ts).then(a.signature.cmp(&b.signature)).then(a.event_index.cmp(&b.event_index)));
    Ok(RecentFills { fills: out, unpriced_left_out })
}

/// One row of the maker leaderboard (`/api/makers` and the static `makers.json`).
#[derive(Debug, Clone, Serialize)]
pub struct MakerRow {
    pub maker_id: i64,
    /// Maker account and admin wallet, when the maker accounts have been fetched.
    pub account: Option<String>,
    pub admin: Option<String>,
    pub fills: usize,
    pub priced_fills: usize,
    pub notional: f64,
    /// Notional on pairs with a reference price.
    pub priced_notional: f64,
    pub first_ts: Option<i64>,
    pub last_ts: Option<i64>,
    pub pairs: Vec<String>,
    pub horizons: Vec<i64>,
    /// Notional weighted markout per default horizon, across priced pairs.
    pub markouts: Vec<Option<f64>>,
}

/// The maker leaderboard for fills at or after `since`: makers with the most
/// priced notional first (they have curves to show), then by total notional.
pub async fn maker_rows(store: &Store, since: Option<i64>) -> Result<Vec<MakerRow>> {
    use crate::markouts::{DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S};
    let accounts = store.maker_accounts().await?;
    let mut rows = Vec::new();
    for (maker_id, _, _) in store.maker_summary(since).await? {
        let r = maker_report(store, Some(maker_id), None, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S, since).await?;
        let acct = accounts.iter().find(|a| a.maker_id as i64 == maker_id);
        rows.push(MakerRow {
            maker_id,
            account: acct.map(|a| a.account.clone()),
            admin: acct.map(|a| a.admin.clone()),
            fills: r.fills,
            priced_fills: r.priced_fills,
            notional: r.notional,
            priced_notional: r.pairs.iter().filter(|p| p.source.is_some()).fold(0.0, |a, p| a + p.notional),
            first_ts: r.first_ts,
            last_ts: r.last_ts,
            pairs: r.pairs.iter().map(|p| p.pair.clone()).collect(),
            horizons: r.horizons.clone(),
            markouts: r.overall.iter().map(|h| h.bps).collect(),
        });
    }
    rows.sort_by(|a, b| {
        b.priced_notional.total_cmp(&a.priced_notional).then(b.notional.total_cmp(&a.notional)).then(a.maker_id.cmp(&b.maker_id))
    });
    Ok(rows)
}

/// Coverage for `/api/coverage` and the static `coverage.json`.
pub async fn coverage_json(store: &Store, since: Option<i64>) -> Result<serde_json::Value> {
    let c = store.coverage(since).await?;
    let pairs: Vec<serde_json::Value> = store
        .fills_by_pair(since)
        .await?
        .into_iter()
        .map(|(pair, fills, notional)| {
            let source = PriceSource::for_pair(&pair).map(|p| p.label());
            serde_json::json!({ "pair": pair, "fills": fills, "notional": notional, "source": source })
        })
        .collect();
    Ok(serde_json::json!({ "indexing": c, "pairs": pairs }))
}


//! Venue wide reports shared by the CLI, the API and the static export.
//!
//! Every figure pools all makers. Fills carry no maker identity once they
//! leave this module. The headline and the size buckets cover every priced
//! fill; a pair gets its own row only when enough makers traded it (see
//! [`crate::guard`]), and otherwise is reported as a fill count.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use serde::Serialize;

use crate::guard::{may_name, slow_pairs, thin_pairs, GuardFill, MIN_FILLS};
use crate::markouts::{aggregate, combine, markout_bps, size_bucket, Fill, HorizonStat, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S, SIZE_BUCKETS};
use crate::prices::{is_stablecoin_pair, PriceSource, Reference, Series};
use crate::store::{FillRow, Store};

/// Seconds of history kept before each fill, so `m(t)` has a recent trade.
pub const PRICE_LOOKBACK_S: i64 = 120;

/// Rows in the "Latest fills" table.
pub const RECENT_FILLS: usize = 50;

/// Publication delays, as cutoffs in unix seconds (exclusive). `None` in the
/// local API, which shows everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Delays {
    /// Fills at or after this are left out everywhere.
    pub venue_cutoff: i64,
    /// Fills at or after this are left out everywhere when their pair has
    /// fewer than [`crate::guard::MIN_MAKERS_FOR_VENUE_DELAY`] makers in the
    /// window (judged on fills before `venue_cutoff`).
    pub pair_cutoff: i64,
}

/// Apply the delays to a window's fills. Returns the fills that may be
/// published and the pairs that were put on the pair delay.
pub fn apply_delays(rows: Vec<FillRow>, delays: Option<Delays>) -> (Vec<FillRow>, BTreeSet<String>) {
    let Some(d) = delays else { return (rows, BTreeSet::new()) };
    let rows: Vec<FillRow> = rows.into_iter().filter(|f| f.block_time < d.venue_cutoff).collect();
    let guard: Vec<GuardFill> = rows.iter().map(|f| GuardFill { maker_id: f.maker_id, pair: &f.pair }).collect();
    let slow = slow_pairs(&guard);
    let rows = rows.into_iter().filter(|f| f.block_time < d.pair_cutoff || !slow.contains(&f.pair)).collect();
    (rows, slow)
}

#[derive(Debug, Clone, Serialize)]
pub struct PairReport {
    pub pair: String,
    pub source: String,
    /// How many distinct makers traded the pair. A count only.
    pub makers: usize,
    pub fills: usize,
    pub notional: f64,
    pub stats: Vec<HorizonStat>,
    /// Whether the headline may name this pair: at least 3 makers and 30 fills
    /// (see [`crate::guard::may_name`]).
    pub nameable: bool,
    /// Unix seconds the row's data runs up to (exclusive): the venue cutoff,
    /// or the pair cutoff for a pair with fewer than 3 makers. `None` without delays.
    pub through: Option<i64>,
    /// True when the row is on the pair delay.
    pub pair_delay: bool,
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

/// A dollar stablecoin pair with no time varying reference (USD1, PYUSD,
/// USDE, USDG against USDC). No markouts: only the average fill price against
/// $1.00. Listed on the same maker rule and delays as every other pair.
#[derive(Debug, Clone, Serialize)]
pub struct StablecoinPair {
    pub pair: String,
    /// Distinct makers that traded the pair. A count only.
    pub makers: usize,
    pub fills: usize,
    pub notional: f64,
    /// Notional weighted average fill price minus $1.00, in bps. A spread to
    /// $1, not a markout: it says nothing about what happened after the fill.
    pub spread_to_one_bps: Option<f64>,
    /// Same as [`PairReport::through`] and [`PairReport::pair_delay`].
    pub through: Option<i64>,
    pub pair_delay: bool,
}

/// A pair with no reference price: fill count only.
#[derive(Debug, Clone, Serialize)]
pub struct UnpricedPair {
    pub pair: String,
    pub fills: usize,
}

/// A priced or stablecoin pair with too few makers to show on its own: fill count only.
#[derive(Debug, Clone, Serialize)]
pub struct HiddenPair {
    pub pair: String,
    pub fills: usize,
    /// True for a dollar stablecoin pair, whose fills feed no pooled figure.
    pub stablecoin: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct VenueReport {
    pub horizons: Vec<i64>,
    pub max_age_s: i64,
    /// Every decoded fill in the window.
    pub fills: usize,
    /// Distinct makers active in the window. A count only.
    pub makers: usize,
    pub first_ts: Option<i64>,
    pub last_ts: Option<i64>,
    /// Fills on priced pairs: what the headline and the size buckets cover.
    pub priced_fills: usize,
    /// Their notional in USDC.
    pub notional: f64,
    /// Priced pairs with enough makers to show on their own.
    pub pairs: Vec<PairReport>,
    /// Dollar stablecoin pairs with enough makers: spread to $1 only. Not in
    /// any figure that pools markouts (headline, curve, summary, size table).
    pub stablecoins: Vec<StablecoinPair>,
    pub unpriced: Vec<UnpricedPair>,
    /// Priced and stablecoin pairs held back for having a single maker. Their fills still count in `overall` and `by_size`.
    pub hidden: Vec<HiddenPair>,
    /// Notional weighted across every priced fill, all makers combined.
    pub overall: Vec<HorizonStat>,
    /// `overall` without [`EX_PAIR`], combined the same way. `None` when
    /// that pair has no scored fill in the window (not priced, or no fills),
    /// so the page hides the line.
    pub overall_ex_usdt: Option<Vec<HorizonStat>>,
    /// The same markouts split by fill size, across every priced fill. Only
    /// buckets with at least [`MIN_FILLS`] fills; the rest are counted in
    /// `size_buckets_hidden`.
    pub by_size: Vec<SizeReport>,
    /// Size buckets left out of `by_size` for having 1 to 29 fills.
    pub size_buckets_hidden: usize,
    /// Pairs the headline names as losing: nameable (3+ makers, 30+ fills)
    /// and at least [`CALLOUT_MIN_BPS`] below zero at every horizon, each
    /// horizon resting on 30+ fills. Empty when no pair qualifies, and the
    /// headline then names no pair.
    pub underwater: Vec<String>,
    /// The same rule the other way: at least [`CALLOUT_MIN_BPS`] above zero at every horizon.
    pub winning: Vec<String>,
    /// Smallest against largest shown size bucket at [`STORY_HORIZON_S`].
    /// The page's line about larger takers being better informed (or not)
    /// is written only from this. `None` when either bucket lacks
    /// [`MIN_FILLS`] fills at that horizon.
    pub size_story: Option<SizeStory>,
    /// Unix seconds the venue wide figures run up to (exclusive). `None` without delays.
    pub venue_through: Option<i64>,
    /// Unix seconds fills on pairs with fewer than 3 makers run up to (exclusive). `None` without delays.
    pub pair_through: Option<i64>,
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
/// with enough makers are kept; `left_out` says how many in the window were
/// skipped.
#[derive(Debug, Clone, Serialize)]
pub struct RecentFills {
    pub horizons: Vec<i64>,
    pub max_age_s: i64,
    pub fills: Vec<FillView>,
    pub left_out: usize,
    /// Same as [`VenueReport::venue_through`] and [`VenueReport::pair_through`].
    pub venue_through: Option<i64>,
    pub pair_through: Option<i64>,
}

/// What `GET /api/overview` and the static `overview.json` hold.
#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub markouts: VenueReport,
    pub fills: RecentFills,
}

pub async fn reference_for(store: &Store, pair: &str, start: i64, end: i64) -> Result<Option<(Reference, String)>> {
    let Some(source) = PriceSource::for_pair(pair) else { return Ok(None) };
    let series = |symbol: &'static str| async move { Ok::<_, anyhow::Error>(Series::new(store.price_series(symbol, start, end).await?)) };
    let reference = match source {
        PriceSource::Direct(s) => Reference::Direct(series(s).await?),
        PriceSource::ViaUsdt(s) => Reference::Ratio(series(s).await?, series(crate::prices::USDC_USDT).await?),
        PriceSource::Inverse(s) => Reference::Inverse(series(s).await?),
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

/// A window's fills split by whether they have a price and whether their pair may be shown.
struct Partition {
    /// Every fill in the window.
    total: usize,
    makers: usize,
    /// Fills on priced pairs, oldest first. These feed the headline and the size buckets.
    priced: Vec<FillRow>,
    /// Fills on dollar stablecoin pairs with no time varying reference. They feed only their own table.
    stable: Vec<FillRow>,
    unpriced: Vec<UnpricedPair>,
    /// Priced and stablecoin pairs with too few makers to show on their own.
    thin: BTreeSet<String>,
}

impl Partition {
    /// Priced fills on pairs that may be shown, oldest first.
    fn shown(&self) -> impl Iterator<Item = &FillRow> {
        self.priced.iter().filter(|f| !self.thin.contains(&f.pair))
    }

    /// Thin pairs with their fill counts, most fills first.
    fn hidden(&self) -> Vec<HiddenPair> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for f in self.priced.iter().chain(&self.stable).filter(|f| self.thin.contains(&f.pair)) {
            *counts.entry(&f.pair).or_default() += 1;
        }
        let mut hidden: Vec<HiddenPair> =
            counts.into_iter().map(|(pair, fills)| HiddenPair { pair: pair.to_string(), fills, stablecoin: is_stablecoin_pair(pair) }).collect();
        hidden.sort_by(|a, b| b.fills.cmp(&a.fills).then_with(|| a.pair.cmp(&b.pair)));
        hidden
    }
}

fn partition(rows: Vec<FillRow>) -> Partition {
    let total = rows.len();
    let makers = rows.iter().map(|f| f.maker_id).collect::<BTreeSet<_>>().len();
    let (priced, rest): (Vec<FillRow>, Vec<FillRow>) = rows.into_iter().partition(|f| PriceSource::for_pair(&f.pair).is_some());
    let (stable, unpriced_rows): (Vec<FillRow>, Vec<FillRow>) = rest.into_iter().partition(|f| is_stablecoin_pair(&f.pair));

    let guard: Vec<GuardFill> =
        priced.iter().chain(&stable).map(|f| GuardFill { maker_id: f.maker_id, pair: &f.pair }).collect();
    let thin = thin_pairs(&guard);

    let mut unpriced: Vec<UnpricedPair> =
        group_by_pair(unpriced_rows).into_iter().map(|(pair, rows)| UnpricedPair { pair, fills: rows.len() }).collect();
    unpriced.sort_by(|a, b| b.fills.cmp(&a.fills).then_with(|| a.pair.cmp(&b.pair)));

    Partition { total, makers, priced, stable, unpriced, thin }
}

/// The stablecoin table: one row per listed stablecoin pair, most notional first.
fn stablecoin_rows(rows: &[FillRow], thin: &BTreeSet<String>, delays: Option<Delays>, slow: &BTreeSet<String>) -> Vec<StablecoinPair> {
    let mut by_pair: BTreeMap<&str, Vec<&FillRow>> = BTreeMap::new();
    for f in rows.iter().filter(|f| !thin.contains(&f.pair)) {
        by_pair.entry(&f.pair).or_default().push(f);
    }
    let mut out: Vec<StablecoinPair> = by_pair
        .into_iter()
        .map(|(pair, fills)| {
            let notional = fills.iter().fold(0.0, |a, f| a + f.notional());
            // Notional weighted average price: total quote over total base.
            let base: f64 = fills.iter().map(|f| f.base_atoms as f64 / 10f64.powi(f.base_decimals as i32)).sum();
            let spread_to_one_bps = (base > 0.0).then(|| (notional / base - 1.0) * 1e4);
            let pair_delay = delays.is_some() && slow.contains(pair);
            StablecoinPair {
                pair: pair.to_string(),
                makers: fills.iter().map(|f| f.maker_id).collect::<BTreeSet<_>>().len(),
                fills: fills.len(),
                notional,
                spread_to_one_bps,
                through: delays.map(|d| if pair_delay { d.pair_cutoff } else { d.venue_cutoff }),
                pair_delay,
            }
        })
        .collect();
    out.sort_by(|a, b| b.notional.total_cmp(&a.notional));
    out
}

/// The pair left out of `overall_ex_usdt`, so readers can see the pooled
/// figure without the stablecoin pair priced from 1/USDCUSDT.
pub const EX_PAIR: &str = "USDT/USDC";

/// `overall` without [`EX_PAIR`]: `None` unless that pair has a scored fill.
pub fn overall_without(pair_stats: &[(String, Vec<HorizonStat>)], horizons: &[i64], pair: &str) -> Option<Vec<HorizonStat>> {
    let scored = pair_stats.iter().any(|(l, s)| l == pair && s.iter().any(|h| h.bps.is_some()));
    if !scored {
        return None;
    }
    let rest: Vec<Vec<HorizonStat>> = pair_stats.iter().filter(|(l, _)| l != pair).map(|(_, s)| s.clone()).collect();
    Some(combine(&rest, horizons))
}

struct Summary {
    pairs: Vec<PairReport>,
    overall: Vec<HorizonStat>,
    overall_ex_usdt: Option<Vec<HorizonStat>>,
    by_size: Vec<SizeReport>,
}

/// Markouts for the given priced fills: per pair, overall and by size.
async fn summarize(
    store: &Store,
    rows: Vec<FillRow>,
    horizons: &[i64],
    max_age_s: i64,
    delays: Option<Delays>,
    slow: &BTreeSet<String>,
) -> Result<Summary> {
    let max_h = horizons.iter().copied().max().unwrap_or(0);
    let mut pairs = Vec::new();
    let mut pair_stats: Vec<(String, Vec<HorizonStat>)> = Vec::new();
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
        pair_stats.push((label.clone(), stats.clone()));
        let pair_delay = delays.is_some() && slow.contains(&label);
        let makers = rows.iter().map(|f| f.maker_id).collect::<BTreeSet<_>>().len();
        pairs.push(PairReport {
            nameable: may_name(makers, rows.len()),
            through: delays.map(|d| if pair_delay { d.pair_cutoff } else { d.venue_cutoff }),
            pair_delay,
            makers,
            fills: rows.len(),
            notional: rows.iter().map(FillRow::notional).sum(),
            pair: label,
            source,
            stats,
        });
    }
    pairs.sort_by(|a, b| b.notional.total_cmp(&a.notional));
    let all: Vec<Vec<HorizonStat>> = pair_stats.iter().map(|(_, s)| s.clone()).collect();
    let overall = combine(&all, horizons);
    let overall_ex_usdt = overall_without(&pair_stats, horizons, EX_PAIR);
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
    Ok(Summary { pairs, overall, overall_ex_usdt, by_size })
}

/// Markouts across every maker for fills at or after `since`, optionally for one pair.
pub async fn venue_report(
    store: &Store,
    pair: Option<&str>,
    horizons: &[i64],
    max_age_s: i64,
    since: Option<i64>,
    delays: Option<Delays>,
) -> Result<VenueReport> {
    let (rows, slow) = apply_delays(store.fills_for(None, pair, since).await?, delays);
    let first_ts = rows.first().map(|f| f.block_time);
    let last_ts = rows.last().map(|f| f.block_time);
    let p = partition(rows);
    let hidden = p.hidden();
    let stablecoins = stablecoin_rows(&p.stable, &p.thin, delays, &slow);
    let priced_fills = p.priced.len();
    // A fold, not `sum()`: summing no fills would give -0.0, which prints as "-0.0" in JSON.
    let notional = p.priced.iter().fold(0.0, |a, f| a + f.notional());
    // Score every priced fill: the headline and size buckets pool them all. Only the pair rows skip thin pairs.
    let s = summarize(store, p.priced, horizons, max_age_s, delays, &slow).await?;
    let pairs: Vec<PairReport> = s.pairs.into_iter().filter(|r| !p.thin.contains(&r.pair)).collect();
    let underwater = callouts(&pairs, Callout::Under);
    let winning = callouts(&pairs, Callout::Over);
    let (by_size, size_buckets_hidden) = shown_buckets(s.by_size);
    let size_story = size_story(&by_size);
    Ok(VenueReport {
        horizons: horizons.to_vec(),
        max_age_s,
        fills: p.total,
        makers: p.makers,
        first_ts,
        last_ts,
        priced_fills,
        notional,
        pairs,
        stablecoins,
        unpriced: p.unpriced,
        hidden,
        overall: s.overall,
        overall_ex_usdt: s.overall_ex_usdt,
        by_size,
        size_buckets_hidden,
        underwater,
        winning,
        size_story,
        venue_through: delays.map(|d| d.venue_cutoff),
        pair_through: delays.map(|d| d.pair_cutoff),
    })
}

/// How far from zero (bps) every horizon must be before the headline calls a
/// pair underwater or winning. Anything closer rounds to about nothing.
pub const CALLOUT_MIN_BPS: f64 = 1.0;

/// Which way a headline pair callout goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Callout {
    Under,
    Over,
}

/// Pairs the headline may name: nameable (3+ makers, 30+ fills), and at
/// least [`CALLOUT_MIN_BPS`] below (or above) zero at every horizon, with at
/// least [`MIN_FILLS`] fills behind each.
pub fn callouts(pairs: &[PairReport], way: Callout) -> Vec<String> {
    let clears = |b: f64| match way {
        Callout::Under => b <= -CALLOUT_MIN_BPS,
        Callout::Over => b >= CALLOUT_MIN_BPS,
    };
    pairs
        .iter()
        .filter(|p| p.nameable)
        .filter(|p| !p.stats.is_empty() && p.stats.iter().all(|s| s.fills >= MIN_FILLS && s.bps.is_some_and(clears)))
        .map(|p| p.pair.clone())
        .collect()
}

/// Horizon the size comparison is read at (5m, the headline's later horizon).
pub const STORY_HORIZON_S: i64 = 300;
/// Smallest gap (bps) between the size buckets worth a sentence.
pub const STORY_MIN_GAP_BPS: f64 = 2.0;

/// What the size buckets say about larger takers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeVerdict {
    /// The largest bucket is at least 2 bps below the smallest: larger fills give their edge back.
    LargerWorse,
    /// The largest bucket is at least 2 bps above the smallest.
    LargerBetter,
    /// Within 2 bps of each other: no story.
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SizeStory {
    pub verdict: SizeVerdict,
    pub smallest: String,
    pub largest: String,
    pub smallest_bps: f64,
    pub largest_bps: f64,
}

/// Compare the smallest and largest shown size buckets at [`STORY_HORIZON_S`].
pub fn size_story(shown: &[SizeReport]) -> Option<SizeStory> {
    if shown.len() < 2 {
        return None;
    }
    let at = |b: &SizeReport| {
        b.stats.iter().find(|s| s.horizon_s == STORY_HORIZON_S).filter(|s| s.fills >= MIN_FILLS).and_then(|s| s.bps)
    };
    let (small, large) = (shown.first()?, shown.last()?);
    let (s, l) = (at(small)?, at(large)?);
    let verdict = if l <= s - STORY_MIN_GAP_BPS {
        SizeVerdict::LargerWorse
    } else if l >= s + STORY_MIN_GAP_BPS {
        SizeVerdict::LargerBetter
    } else {
        SizeVerdict::Neutral
    };
    Some(SizeStory { verdict, smallest: small.label.clone(), largest: large.label.clone(), smallest_bps: s, largest_bps: l })
}

/// Size buckets with at least [`MIN_FILLS`] fills, and how many with 1 to 29 fills were left out.
pub fn shown_buckets(buckets: Vec<SizeReport>) -> (Vec<SizeReport>, usize) {
    let hidden = buckets.iter().filter(|b| b.fills > 0 && b.fills < MIN_FILLS).count();
    (buckets.into_iter().filter(|b| b.fills >= MIN_FILLS).collect(), hidden)
}

/// Most recent shown fills first, each with markouts at `horizons`.
pub async fn recent_fills(
    store: &Store,
    pair: Option<&str>,
    horizons: &[i64],
    max_age_s: i64,
    limit: usize,
    since: Option<i64>,
    delays: Option<Delays>,
) -> Result<RecentFills> {
    let (rows, _) = apply_delays(store.fills_for(None, pair, since).await?, delays);
    let p = partition(rows);
    let mut rows: Vec<FillRow> = p.shown().cloned().collect();
    let left_out = p.total - rows.len();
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
    Ok(RecentFills {
        horizons: horizons.to_vec(),
        max_age_s,
        fills: out,
        left_out,
        venue_through: delays.map(|d| d.venue_cutoff),
        pair_through: delays.map(|d| d.pair_cutoff),
    })
}

/// The page's data for fills at or after `since`: venue wide markouts and the latest fills.
pub async fn overview(store: &Store, since: Option<i64>, delays: Option<Delays>) -> Result<Overview> {
    Ok(Overview {
        markouts: venue_report(store, None, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S, since, delays).await?,
        fills: recent_fills(store, None, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S, RECENT_FILLS, since, delays).await?,
    })
}

/// Coverage for `/api/coverage` and the static `coverage.json`. Fill counts
/// only: pair volume stays out because it can belong to one maker.
///
/// With delays, fill counts follow the same delays as the overview, so a
/// count can't be subtracted to see a slow pair's recent fills. The queue
/// counts (listed, decoded, pending) cover swaps up to the venue cutoff.
///
/// `window` is the one date range the page states for collection, decode
/// coverage and the priced figures: see [`data_window`].
pub async fn coverage_json(store: &Store, since: Option<i64>, delays: Option<Delays>) -> Result<serde_json::Value> {
    let mut c = store.coverage(since).await?;
    let (rows, _) = apply_delays(store.fills_for(None, None, since).await?, delays);
    c.fills = rows.len() as i64;
    let window = data_window(&c, rows.first().map(|f| f.block_time), rows.last().map(|f| f.block_time), delays);
    let newest_decoded = store.newest_decoded(delays.map(|d| d.venue_cutoff)).await?;
    // Against the venue cutoff in the snapshot; against the newest listed swap in the local API.
    let reference = delays.map(|d| d.venue_cutoff).or(c.newest_us.map(|us| us.div_euclid(1_000_000)));
    let decoding_behind = decoding_behind(newest_decoded, reference);
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for f in rows {
        *counts.entry(f.pair).or_default() += 1;
    }
    let mut counts: Vec<(String, i64)> = counts.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let pairs: Vec<serde_json::Value> = counts
        .into_iter()
        .map(|(pair, fills)| {
            let source = PriceSource::for_pair(&pair).map(|p| p.label());
            serde_json::json!({ "pair": pair, "fills": fills, "source": source })
        })
        .collect();
    Ok(serde_json::json!({
        "indexing": c,
        "pairs": pairs,
        "window": window,
        "newest_decoded": newest_decoded,
        "decoding_behind": decoding_behind,
    }))
}

/// The page says decoding is behind when the newest decoded swap is more than
/// this many seconds older than the venue cutoff.
pub const DECODE_BEHIND_S: i64 = 2 * 3600;

/// True when the newest decoded swap is more than [`DECODE_BEHIND_S`] older
/// than `reference` (the venue cutoff), or nothing is decoded yet.
pub fn decoding_behind(newest_decoded: Option<i64>, reference: Option<i64>) -> bool {
    match (newest_decoded, reference) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(n), Some(r)) => r - n > DECODE_BEHIND_S,
    }
}

/// The window's single date range, unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DataWindow {
    /// The oldest swap listed in the window. Collection, decode coverage and
    /// every priced figure start here. Decoded fills come from listed swaps,
    /// so none is older; the earlier of the two is taken all the same, so the
    /// stated start can never be later than a published fill.
    pub start: i64,
    /// The venue cutoff with delays, else the newest listed swap or fill.
    pub end: i64,
}

/// One start date for collection, decode coverage and the priced range.
/// `None` when nothing is listed or decoded in the window.
pub fn data_window(c: &crate::store::Coverage, first_fill: Option<i64>, last_fill: Option<i64>, delays: Option<Delays>) -> Option<DataWindow> {
    let listed_start = c.oldest_us.map(|us| us.div_euclid(1_000_000));
    let start = [listed_start, first_fill].into_iter().flatten().min()?;
    let end = match delays {
        Some(d) => d.venue_cutoff,
        None => [c.newest_us.map(|us| us.div_euclid(1_000_000)), last_fill].into_iter().flatten().max()?,
    };
    Some(DataWindow { start, end })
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
    fn single_maker_pairs_are_held_back_but_stay_in_the_priced_fills() {
        let rows = vec![
            // WSOL: two makers, lopsided. There is no share cap, so it is shown.
            row(1, "WSOL/USDC", 50),
            row(1, "WSOL/USDC", 50),
            row(1, "WSOL/USDC", 50),
            row(2, "WSOL/USDC", 50),
            // ORCA: one maker.
            row(1, "ORCA/USDC", 50),
            row(1, "ORCA/USDC", 50),
            // A pair with no reference price.
            row(1, "SKR/USDC", 50),
        ];

        let p = partition(rows);
        assert_eq!(p.total, 7);
        assert_eq!(p.makers, 2);
        // Headline and size figures cover every priced fill, thin pairs included.
        assert_eq!(p.priced.len(), 6);
        // Latest fills and pair rows cover shown pairs only.
        assert_eq!(p.shown().count(), 4);
        assert!(p.shown().all(|f| f.pair == "WSOL/USDC"));
        let hidden = p.hidden();
        assert_eq!((hidden[0].pair.as_str(), hidden[0].fills), ("ORCA/USDC", 2));
        assert_eq!((p.unpriced[0].pair.as_str(), p.unpriced[0].fills), ("SKR/USDC", 1));
    }

    fn stat(horizon_s: i64, bps: f64, fills: usize) -> HorizonStat {
        HorizonStat { horizon_s, bps: Some(bps), mean_bps: Some(bps), fills, notional: 1.0, skipped: 0 }
    }

    fn pair_at(pair: &str, makers: usize, fills: usize, bps: &[f64]) -> PairReport {
        PairReport {
            pair: pair.into(),
            source: "binance:X".into(),
            makers,
            fills,
            notional: 1.0,
            stats: bps.iter().enumerate().map(|(i, b)| stat(i as i64, *b, fills)).collect(),
            nameable: crate::guard::may_name(makers, fills),
            through: None,
            pair_delay: false,
        }
    }

    #[test]
    fn a_pair_is_called_out_only_when_every_horizon_is_a_full_bp_from_zero() {
        let pairs = vec![
            // USDT on the live page: -0.0 everywhere. Never named.
            pair_at("USDT/USDC", 3, 14_000, &[-0.04, -0.03, -0.04, -0.02, -0.01, -0.04]),
            // Under water at most horizons but 0.9 bps at one: not named.
            pair_at("ORCA/USDC", 3, 400, &[-3.0, -2.0, -0.9, -4.0, -5.0, -6.0]),
            // Exactly 1.0 bps under at the closest horizon: named.
            pair_at("WIF/USDC", 3, 400, &[-1.0, -2.0, -3.0, -4.0, -5.0, -6.0]),
            // Above water by at least 1 bps everywhere: named as winning.
            pair_at("BOME/USDC", 4, 300, &[1.2, 1.0, 3.0, 2.0, 1.5, 4.0]),
            // Far under water, but 2 makers: never named.
            pair_at("WSOL/USDC", 2, 63, &[-9.0, -9.0, -9.0, -9.0, -9.0, -9.0]),
            // 3 makers, 29 fills: never named.
            pair_at("RENDER/USDC", 3, 29, &[-9.0, -9.0, -9.0, -9.0, -9.0, -9.0]),
        ];
        assert_eq!(callouts(&pairs, Callout::Under), vec!["WIF/USDC".to_string()]);
        assert_eq!(callouts(&pairs, Callout::Over), vec!["BOME/USDC".to_string()]);
    }

    #[test]
    fn the_ex_usdt_figure_pools_every_other_pair_and_needs_usdt_priced() {
        let h = [0, 300];
        let wsol = vec![stat(0, 4.0, 50), stat(300, 2.0, 50)];
        let orca = vec![stat(0, 8.0, 50), stat(300, -2.0, 50)];
        let usdt = vec![stat(0, -0.02, 500), stat(300, -0.01, 500)];
        let with = vec![("WSOL/USDC".to_string(), wsol.clone()), ("USDT/USDC".to_string(), usdt), ("ORCA/USDC".to_string(), orca.clone())];
        // The same combine the overall figure uses, over the other pairs.
        let ex = overall_without(&with, &h, EX_PAIR).unwrap();
        let expected = combine(&[wsol.clone(), orca.clone()], &h);
        assert_eq!(ex.iter().map(|s| s.bps).collect::<Vec<_>>(), expected.iter().map(|s| s.bps).collect::<Vec<_>>());
        assert_eq!(ex[0].bps, Some(6.0));
        assert_eq!(ex[1].bps, Some(0.0));
        assert_eq!(ex[0].fills, 100);
        // No USDT/USDC in the window: hidden.
        let without = vec![("WSOL/USDC".to_string(), wsol), ("ORCA/USDC".to_string(), orca)];
        assert!(overall_without(&without, &h, EX_PAIR).is_none());
        // USDT/USDC with fills but no price in reach: hidden too.
        let unscored = vec![HorizonStat { horizon_s: 0, bps: None, mean_bps: None, fills: 0, notional: 0.0, skipped: 5 }];
        let mut no_price = with.clone();
        no_price[1].1 = unscored;
        assert!(overall_without(&no_price, &h, EX_PAIR).is_none());
    }

    fn bucket(label: &str, bps_5m: f64, fills: usize) -> SizeReport {
        SizeReport { label: label.into(), min_usd: 0.0, max_usd: None, fills, notional: 1.0, stats: vec![stat(0, 5.0, fills), stat(300, bps_5m, fills)] }
    }

    #[test]
    fn the_larger_takers_story_needs_a_two_bp_gap_at_five_minutes() {
        let verdict = |small: f64, large: f64| {
            size_story(&[bucket("Under $10", small, 100), bucket("$10 to $100", 0.0, 100), bucket("$1k and up", large, 40)]).map(|s| s.verdict)
        };
        assert_eq!(verdict(4.0, 2.0), Some(SizeVerdict::LargerWorse));
        assert_eq!(verdict(4.0, 2.1), Some(SizeVerdict::Neutral));
        assert_eq!(verdict(4.0, 6.0), Some(SizeVerdict::LargerBetter));
        assert_eq!(verdict(-1.0, -1.5), Some(SizeVerdict::Neutral));
        // The largest shown bucket is short of 30 fills at 5m: no story at all.
        let thin = vec![bucket("Under $10", 4.0, 100), bucket("$1k and up", -8.0, 29)];
        assert_eq!(size_story(&thin), None);
        // One shown bucket: nothing to compare.
        assert_eq!(size_story(&[bucket("Under $10", 4.0, 100)]), None);
    }

    #[test]
    fn decoding_is_behind_past_two_hours_before_the_cutoff() {
        let cutoff = Some(100_000);
        assert!(!decoding_behind(Some(100_000 - 7_200), cutoff));
        assert!(decoding_behind(Some(100_000 - 7_201), cutoff));
        assert!(decoding_behind(None, cutoff));
        assert!(!decoding_behind(None, None));
    }

    #[test]
    fn hidden_pairs_carry_a_fill_count_and_nothing_else() {
        let mut rows = Vec::new();
        for maker in [1, 2] {
            rows.push(row(maker, "WSOL/USDC", 50));
        }
        rows.push(row(1, "ORCA/USDC", 5_000));
        let json = serde_json::to_string(&partition(rows).hidden()).unwrap();
        assert_eq!(json, r#"[{"pair":"ORCA/USDC","fills":1,"stablecoin":false}]"#);
    }
}


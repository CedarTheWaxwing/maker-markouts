//! Reference prices from Binance public trade history.
//!
//! `m(t)` is the last Binance trade in the latest second at or before `t`.
//! For pairs Binance only lists against USDT, the USDC price is the USDT
//! price divided by USDC/USDT at the same second (USDT has traded about
//! 12 bps away from USDC, which would bias every markout otherwise).
//!
//! USDT/USDC is priced from Binance USDCUSDT, inverted: USDT in USDC is
//! 1 / USDCUSDT at the same second. EURC/USDC uses Binance EURUSDT converted
//! with USDCUSDT like any other USDT market.
//!
//! The other dollar stablecoins quoted in USDC (USD1, PYUSD, USDE, USDG) have
//! no Binance market, and a fixed $1.00 has no time dimension: markouts
//! against it come out the same at every horizon and only measure distance
//! from $1. So they get no markouts. [`is_stablecoin_pair`] marks them for a
//! separate table of spread to $1.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use tokio::time::sleep;

pub const BINANCE_DATA_API: &str = "https://data-api.binance.vision";

/// How a Flint pair is priced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PriceSource {
    /// A Binance market quoted in USDC.
    Direct(&'static str),
    /// A Binance USDT market, converted with USDCUSDT.
    ViaUsdt(&'static str),
    /// One over a Binance market: USDT in USDC is 1 / USDCUSDT.
    Inverse(&'static str),
}

pub const USDC_USDT: &str = "USDCUSDT";

/// Dollar stablecoin pairs with no time varying reference. They get no
/// markouts; the report shows their spread to $1 in a table of their own.
pub const STABLECOIN_PAIRS: &[&str] = &["USD1/USDC", "PYUSD/USDC", "USDE/USDC", "USDG/USDC"];

pub fn is_stablecoin_pair(label: &str) -> bool {
    STABLECOIN_PAIRS.contains(&label)
}

impl PriceSource {
    pub fn for_pair(label: &str) -> Option<Self> {
        Some(match label {
            "WSOL/USDC" => Self::Direct("SOLUSDC"),
            "ORCA/USDC" => Self::ViaUsdt("ORCAUSDT"),
            "WIF/USDC" => Self::ViaUsdt("WIFUSDT"),
            "BOME/USDC" => Self::ViaUsdt("BOMEUSDT"),
            "RENDER/USDC" => Self::ViaUsdt("RENDERUSDT"),
            "PUMP/USDC" => Self::ViaUsdt("PUMPUSDT"),
            "EURC/USDC" => Self::ViaUsdt("EURUSDT"),
            "USDT/USDC" => Self::Inverse(USDC_USDT),
            _ => return None,
        })
    }

    /// Binance symbols this source needs.
    pub fn symbols(&self) -> Vec<&'static str> {
        match self {
            Self::Direct(s) => vec![s],
            Self::ViaUsdt(s) => vec![s, USDC_USDT],
            Self::Inverse(s) => vec![s],
        }
    }

    /// Label recorded next to every markout.
    pub fn label(&self) -> String {
        match self {
            Self::Direct(s) => format!("binance:{s}"),
            Self::ViaUsdt(s) => format!("binance:{s}/{USDC_USDT}"),
            Self::Inverse(s) => format!("binance:1/{s}"),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct AggTrade {
    #[serde(rename = "a")]
    pub id: u64,
    #[serde(rename = "p")]
    pub price: String,
    #[serde(rename = "T")]
    pub time_ms: i64,
}

/// Last trade price per second, sorted by second.
pub fn bucket_last_per_second(trades: &[AggTrade]) -> Vec<(i64, f64)> {
    let mut out: Vec<(i64, f64)> = Vec::new();
    let mut sorted: Vec<&AggTrade> = trades.iter().collect();
    sorted.sort_by_key(|t| (t.time_ms, t.id));
    for t in sorted {
        let Ok(p) = t.price.parse::<f64>() else { continue };
        let sec = t.time_ms.div_euclid(1000);
        match out.last_mut() {
            Some((s, last)) if *s == sec => *last = p,
            _ => out.push((sec, p)),
        }
    }
    out
}

/// Merge `[start, end]` windows that overlap or touch.
pub fn merge_windows(mut w: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    w.sort();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (s, e) in w {
        match out.last_mut() {
            Some((_, le)) if s <= *le + 1 => *le = (*le).max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

pub struct Binance {
    http: reqwest::Client,
    base: String,
}

impl Binance {
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            http: reqwest::Client::builder()
                .user_agent("maker-markouts/0.1")
                .timeout(Duration::from_secs(30))
                .build()
                .expect("http client"),
            base: base.into(),
        }
    }

    /// Every aggregated trade with `start_ms <= T <= end_ms`.
    pub async fn agg_trades(&self, symbol: &str, start_ms: i64, end_ms: i64) -> Result<Vec<AggTrade>> {
        let mut out: Vec<AggTrade> = Vec::new();
        // Binance caps a time range at one hour; walk the window in hour steps,
        // then page inside a step by trade id.
        let mut step_start = start_ms;
        while step_start <= end_ms {
            let step_end = (step_start + 3_600_000 - 1).min(end_ms);
            let mut page = self
                .get(&format!(
                    "{}/api/v3/aggTrades?symbol={symbol}&startTime={step_start}&endTime={step_end}&limit=1000",
                    self.base
                ))
                .await?;
            loop {
                let full = page.len() == 1000;
                let last_id = page.last().map(|t| t.id);
                out.extend(page.into_iter().filter(|t| t.time_ms <= step_end));
                if !full {
                    break;
                }
                let next = last_id.unwrap() + 1;
                page = self
                    .get(&format!("{}/api/v3/aggTrades?symbol={symbol}&fromId={next}&limit=1000", self.base))
                    .await?;
                if page.first().is_none_or(|t| t.time_ms > step_end) {
                    break;
                }
            }
            step_start = step_end + 1;
        }
        Ok(out)
    }

    async fn get(&self, url: &str) -> Result<Vec<AggTrade>> {
        for attempt in 0..6u32 {
            // Stay well under Binance's request weight limit.
            sleep(Duration::from_millis(150)).await;
            let resp = self.http.get(url).send().await;
            match resp {
                Ok(r) if r.status().is_success() => return r.json().await.context("binance json"),
                Ok(r) if r.status().as_u16() == 429 || r.status().as_u16() == 418 || r.status().is_server_error() => {
                    tracing::warn!(status = %r.status(), attempt, "binance throttled");
                }
                Ok(r) => bail!("binance {}: {}", r.status(), r.text().await.unwrap_or_default()),
                Err(e) => tracing::warn!(error = %e, attempt, "binance request failed"),
            }
            sleep(Duration::from_millis(1000 * 2u64.pow(attempt))).await;
        }
        bail!("binance: gave up on {url}")
    }
}

/// Per second price series for lookups.
#[derive(Debug, Clone, Default)]
pub struct Series {
    secs: Vec<i64>,
    px: Vec<f64>,
}

impl Series {
    pub fn new(mut points: Vec<(i64, f64)>) -> Self {
        points.sort_by_key(|p| p.0);
        points.dedup_by_key(|p| p.0);
        Self { secs: points.iter().map(|p| p.0).collect(), px: points.iter().map(|p| p.1).collect() }
    }

    pub fn len(&self) -> usize {
        self.secs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.secs.is_empty()
    }

    /// Latest price at or before `t`, with its age in seconds.
    pub fn at(&self, t: i64) -> Option<(f64, i64)> {
        let i = self.secs.partition_point(|&s| s <= t);
        (i > 0).then(|| (self.px[i - 1], t - self.secs[i - 1]))
    }
}

/// A pair's reference price: one series, a USDT series over USDCUSDT, or one over a series.
pub enum Reference {
    Direct(Series),
    Ratio(Series, Series),
    Inverse(Series),
}

impl Reference {
    pub fn at(&self, t: i64) -> Option<(f64, i64)> {
        match self {
            Self::Direct(s) => s.at(t),
            Self::Ratio(num, den) => {
                let (a, age_a) = num.at(t)?;
                let (b, age_b) = den.at(t)?;
                (b > 0.0).then(|| (a / b, age_a.max(age_b)))
            }
            Self::Inverse(s) => {
                let (p, age) = s.at(t)?;
                (p > 0.0).then(|| (1.0 / p, age))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(id: u64, p: &str, ms: i64) -> AggTrade {
        AggTrade { id, price: p.into(), time_ms: ms }
    }

    #[test]
    fn keeps_last_trade_in_each_second() {
        let trades = vec![trade(2, "10.5", 1_000_900), trade(1, "10.0", 1_000_100), trade(3, "11.0", 1_002_000)];
        assert_eq!(bucket_last_per_second(&trades), vec![(1000, 10.5), (1002, 11.0)]);
    }

    #[test]
    fn same_millisecond_uses_trade_id_order() {
        let trades = vec![trade(8, "2.0", 5_000), trade(7, "1.0", 5_000)];
        assert_eq!(bucket_last_per_second(&trades), vec![(5, 2.0)]);
    }

    #[test]
    fn series_lookup_is_at_or_before() {
        let s = Series::new(vec![(100, 1.0), (105, 2.0)]);
        assert_eq!(s.at(99), None);
        assert_eq!(s.at(100), Some((1.0, 0)));
        assert_eq!(s.at(104), Some((1.0, 4)));
        assert_eq!(s.at(105), Some((2.0, 0)));
        assert_eq!(s.at(200), Some((2.0, 95)));
    }

    #[test]
    fn ratio_converts_usdt_to_usdc_and_takes_older_age() {
        let r = Reference::Ratio(Series::new(vec![(10, 1.0012)]), Series::new(vec![(8, 1.0012)]));
        let (p, age) = r.at(12).unwrap();
        assert!((p - 1.0).abs() < 1e-12);
        assert_eq!(age, 4);
    }

    #[test]
    fn windows_merge_when_overlapping_or_adjacent() {
        assert_eq!(merge_windows(vec![(10, 20), (0, 5), (6, 8), (19, 30), (40, 41)]), vec![(0, 8), (10, 30), (40, 41)]);
    }

    #[test]
    fn pair_sources() {
        assert_eq!(PriceSource::for_pair("WSOL/USDC").unwrap().symbols(), vec!["SOLUSDC"]);
        assert_eq!(PriceSource::for_pair("ORCA/USDC").unwrap().label(), "binance:ORCAUSDT/USDCUSDT");
        assert!(PriceSource::for_pair("QQQX/USDC").is_none());
    }

    #[test]
    fn usdt_is_one_over_usdcusdt_and_eurc_uses_eurusdt() {
        let usdt = PriceSource::for_pair("USDT/USDC").unwrap();
        assert_eq!(usdt.symbols(), vec!["USDCUSDT"]);
        assert_eq!(usdt.label(), "binance:1/USDCUSDT");
        let eurc = PriceSource::for_pair("EURC/USDC").unwrap();
        assert_eq!(eurc.symbols(), vec!["EURUSDT", "USDCUSDT"]);
        assert_eq!(eurc.label(), "binance:EURUSDT/USDCUSDT");
        for pair in ["QQQX/USDC", "POPCAT/USDC", "SKR/USDC", "ME/USDC", "GRASS/USDC"] {
            assert!(PriceSource::for_pair(pair).is_none(), "{pair}");
            assert!(!is_stablecoin_pair(pair));
        }
        // No reference and no markouts for the other dollar stablecoins.
        for pair in STABLECOIN_PAIRS {
            assert!(PriceSource::for_pair(pair).is_none(), "{pair}");
            assert!(is_stablecoin_pair(pair));
        }
    }

    #[test]
    fn inverse_reference_moves_with_usdcusdt_and_keeps_the_staleness_rule() {
        // USDC at 1.0010 USDT, then 0.9990: USDT in USDC goes from about 0.9990 to about 1.0010.
        let r = Reference::Inverse(Series::new(vec![(100, 1.0010), (200, 0.9990)]));
        let (a, age_a) = r.at(150).unwrap();
        let (b, age_b) = r.at(230).unwrap();
        assert!((a - 1.0 / 1.0010).abs() < 1e-12 && age_a == 50);
        assert!((b - 1.0 / 0.9990).abs() < 1e-12 && age_b == 30);
        assert!(b > a);
        assert_eq!(r.at(99), None);
    }
}

//! Reference prices from Binance public trade history.
//!
//! `m(t)` is the last Binance trade in the latest second at or before `t`.
//! For pairs Binance only lists against USDT, the USDC price is the USDT
//! price divided by USDC/USDT at the same second (USDT has traded about
//! 12 bps away from USDC, which would bias every markout otherwise).
//!
//! Dollar stablecoins quoted in USDC (USDT, USD1, PYUSD, USDE, USDG) use a
//! fixed 1.0 peg reference: Binance has no USDC market for most of them, and
//! the peg is what a maker on these pairs is quoting around. EURC/USDC uses
//! Binance EURUSDT converted with USDCUSDT.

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
    /// A fixed 1.0 USDC reference, for dollar stablecoins.
    Peg,
}

pub const USDC_USDT: &str = "USDCUSDT";

/// Source label for pairs on the fixed 1.0 peg reference.
pub const PEG_LABEL: &str = "peg:1.0";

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
            "USDT/USDC" | "USD1/USDC" | "PYUSD/USDC" | "USDE/USDC" | "USDG/USDC" => Self::Peg,
            _ => return None,
        })
    }

    /// Binance symbols this source needs.
    pub fn symbols(&self) -> Vec<&'static str> {
        match self {
            Self::Direct(s) => vec![s],
            Self::ViaUsdt(s) => vec![s, USDC_USDT],
            Self::Peg => vec![],
        }
    }

    /// Label recorded next to every markout.
    pub fn label(&self) -> String {
        match self {
            Self::Direct(s) => format!("binance:{s}"),
            Self::ViaUsdt(s) => format!("binance:{s}/{USDC_USDT}"),
            Self::Peg => PEG_LABEL.to_string(),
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

/// A pair's reference price: one series, a USDT series over USDCUSDT, or a fixed price.
pub enum Reference {
    Direct(Series),
    Ratio(Series, Series),
    /// The same price at every second, never stale.
    Fixed(f64),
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
            Self::Fixed(p) => Some((*p, 0)),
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
    fn stablecoins_use_the_peg_and_eurc_uses_eurusdt() {
        for pair in ["USDT/USDC", "USD1/USDC", "PYUSD/USDC", "USDE/USDC", "USDG/USDC"] {
            let s = PriceSource::for_pair(pair).unwrap();
            assert_eq!(s, PriceSource::Peg, "{pair}");
            assert!(s.symbols().is_empty());
            assert_eq!(s.label(), "peg:1.0");
        }
        let eurc = PriceSource::for_pair("EURC/USDC").unwrap();
        assert_eq!(eurc.symbols(), vec!["EURUSDT", "USDCUSDT"]);
        assert_eq!(eurc.label(), "binance:EURUSDT/USDCUSDT");
        for pair in ["QQQX/USDC", "POPCAT/USDC", "SKR/USDC", "ME/USDC", "GRASS/USDC"] {
            assert!(PriceSource::for_pair(pair).is_none(), "{pair}");
        }
        assert_eq!(Reference::Fixed(1.0).at(123), Some((1.0, 0)));
    }
}

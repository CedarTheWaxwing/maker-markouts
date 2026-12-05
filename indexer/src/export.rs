//! Static snapshot export: the same JSON the API serves, written to files so
//! the page can be hosted without a server.
//!
//! Layout under the output folder:
//!
//! ```text
//! meta.json                  generated_at, venue_cutoff, pair_cutoff, delays, windows, pairs, runs
//! <window>/overview.json     same as GET /api/overview: { markouts, fills }
//! <window>/coverage.json     same as GET /api/coverage
//! ```
//!
//! `<window>` is `14d` (rolling, [`DEFAULT_WINDOW_DAYS`], configurable) and `all`. Output is written to a
//! temporary folder first and swapped in only when every file succeeded.
//!
//! Privacy: the snapshot is built from a trimmed copy of the database holding
//! only fills older than [`VENUE_DELAY_MINUTES`], with no maker wallet
//! addresses. Fills on pairs traded by fewer than 3 makers in the window are
//! held to [`PAIR_DELAY_HOURS`] everywhere (see [`crate::report::apply_delays`]).
//! Every figure pools all makers, pairs with a single maker are held back from
//! the pair table (see [`crate::guard`]), and no file carries a maker index. As a last check, the written files are scanned for every maker
//! address the database knows, and the export fails if one turns up.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::markouts::DEFAULT_HORIZONS;
use crate::report::{coverage_json, overview, Delays};
use crate::store::Store;

/// Venue wide figures (headline, curve, size table, latest fills, and pairs
/// traded by at least 3 makers) hold fills older than this many minutes.
pub const VENUE_DELAY_MINUTES: i64 = 60;
/// Fills on pairs traded by fewer than 3 makers in the window are published
/// only once they are this many hours old, in every figure.
pub const PAIR_DELAY_HOURS: i64 = 24;

/// Length of the rolling window the page shows by default, in days. The
/// decode backlog uses the same window: queued swaps older than its start are
/// never planned, so they drop out of the backlog (see [`window_start`]).
pub const DEFAULT_WINDOW_DAYS: u32 = 14;

/// Start of the rolling window (unix seconds): `days` before the venue cutoff.
/// The snapshot's rolling window and the decode backlog both start here.
pub fn window_start(now: i64, days: u32) -> i64 {
    delays(now).venue_cutoff - days as i64 * 86_400
}

/// Most transactions one scheduled run decodes (new swaps plus backlog).
/// Sized for the Helius free plan (1M credits a month, 1 credit per
/// getTransaction): 48 runs a day for 30 days at the full cap is 864,000
/// calls, leaving room for the maker account refresh (10 credits a run). At
/// `--rps 3` a full run of RPC calls takes about 4 minutes, well inside the
/// 30 minute schedule. Override with `--max-decode` or `MAX_DECODES_PER_RUN`.
pub const MAX_DECODES_PER_RUN: i64 = 600;

/// Build fails if the cap outgrows the Helius free plan: 1M credits a month,
/// 1 per getTransaction plus 10 per run for the maker account refresh, 48 runs
/// a day, 31 day month. 600 gives 907,680; 690 would give 1,041,600, over the
/// plan before any retry, so the cap stays at 600.
const _: () = assert!((MAX_DECODES_PER_RUN + 10) * 48 * 31 <= 1_000_000);
const _: () = assert!(DAILY_DECODE_BUDGET * 31 <= 1_000_000);

/// A run stops decoding after this many RPC failures in a row (each already
/// retried with backoff), so an outage or a rate limit doesn't burn the run.
/// The swaps it didn't reach stay queued for the next run.
pub const MAX_RPC_FAILURES_IN_A_ROW: usize = 20;

/// Most transactions all runs together may plan in any 24 hours. The Helius
/// free plan is 1M credits a month, about 33,000 a day; this leaves room for
/// RPC retries and the maker account refresh. Runs can now come from two
/// triggers (the Cloudflare Worker and GitHub's own schedule as a fallback),
/// so the budget, not the run count, keeps the plan's limit. Override with
/// `DAILY_DECODE_BUDGET`.
pub const DAILY_DECODE_BUDGET: i64 = 30_000;

/// This run's cap: the per run cap, cut to what is left of the daily budget
/// after `used` (transactions planned by runs in the last 24 hours).
pub fn run_cap(per_run: i64, daily_budget: i64, used: i64) -> i64 {
    per_run.min(daily_budget - used).max(0)
}

/// Scheduled updates listed in `meta.json`, newest first.
pub const RUNS_IN_META: i64 = 10;

/// Largest file the export will write.
pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
/// Significant digits kept for decimal numbers.
const SIG_DIGITS: i32 = 6;

pub struct ExportOptions {
    /// Length of the rolling window in days.
    pub days: u32,
    pub out: PathBuf,
    /// "Now" in unix seconds. The cutoffs come from it (see [`delays`]), and
    /// the rolling window ends at the venue cutoff.
    pub now: i64,
}

#[derive(Debug, Default)]
pub struct ExportSummary {
    pub files: usize,
    pub bytes: usize,
    pub largest: (String, usize),
}

#[derive(Serialize)]
struct WindowMeta {
    key: String,
    label: String,
    /// Unix seconds; `None` for all history.
    start: Option<i64>,
    end: i64,
    fills: i64,
    makers: usize,
}

/// Every wallet address and account key held for the makers.
pub fn wallet_strings(makers: &[crate::makers::MakerAccount]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in makers {
        out.extend([m.account.clone(), m.admin.clone(), m.withdraw_authority.clone()]);
        out.extend(m.quoting_authorities.iter().cloned());
    }
    out.retain(|w| !w.is_empty());
    out.sort();
    out.dedup();
    out
}

/// Fail if any file under `dir` contains one of `wallets`.
pub fn find_wallets(dir: &Path, wallets: &[String]) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            find_wallets(&path, wallets)?;
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(&path)?).into_owned();
        if wallets.iter().any(|w| text.contains(w.as_str())) {
            bail!("{} contains a maker wallet address", path.display());
        }
    }
    Ok(())
}

/// Round every decimal in a JSON value to `SIG_DIGITS` significant digits. Integers are untouched.
pub fn round_floats(v: &mut Value) {
    match v {
        Value::Number(n) if n.is_f64() => {
            let x = n.as_f64().unwrap_or(0.0);
            if let Some(r) = serde_json::Number::from_f64(round_sig(x, SIG_DIGITS)) {
                *n = r;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(round_floats),
        Value::Object(map) => map.values_mut().for_each(round_floats),
        _ => {}
    }
}

fn round_sig(x: f64, sig: i32) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let digits = sig - 1 - x.abs().log10().floor() as i32;
    let m = 10f64.powi(digits);
    (x * m).round() / m
}

/// Writes JSON files into a folder and keeps count.
struct Writer {
    root: PathBuf,
    summary: ExportSummary,
}

impl Writer {
    fn write<T: Serialize>(&mut self, rel: &str, value: &T) -> Result<()> {
        let mut v = serde_json::to_value(value)?;
        round_floats(&mut v);
        let text = serde_json::to_string(&v)?;
        if text.len() > MAX_FILE_BYTES {
            bail!("{rel} would be {} bytes, over the {MAX_FILE_BYTES} byte limit", text.len());
        }
        let path = self.root.join(rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, &text).with_context(|| format!("write {}", path.display()))?;
        self.summary.files += 1;
        self.summary.bytes += text.len();
        if text.len() > self.summary.largest.1 {
            self.summary.largest = (rel.to_string(), text.len());
        }
        Ok(())
    }
}

/// Write the whole snapshot, then swap it into `opts.out`.
pub async fn write_snapshot(store: &Store, opts: &ExportOptions) -> Result<ExportSummary> {
    let name = opts.out.file_name().context("output path needs a folder name")?.to_string_lossy().to_string();
    let parent = opts.out.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent)?;
    let tmp = parent.join(format!(".{name}.tmp"));
    if tmp.exists() {
        std::fs::remove_dir_all(&tmp)?;
    }
    std::fs::create_dir_all(&tmp)?;

    // Build from a trimmed copy, never from the live database. The copy goes in
    // the system temp folder, not beside the output: that folder is the web
    // app's public/ and a copy left there by a crash would ship with the site.
    let db_copy = std::env::temp_dir().join(format!("flint-publish-{}.db", std::process::id()));
    remove_db_files(&db_copy);
    let result = async {
        // Every wallet the database knows, read before trimming, to check the output against.
        let wallets = wallet_strings(&store.maker_accounts().await?);
        store.copy_to(&db_copy).await.context("copy database")?;
        let published = Store::open_file(&db_copy).await?;
        published.trim_for_publishing(delays(opts.now).venue_cutoff).await.context("trim database")?;
        let r = write_all(&published, opts, &tmp).await;
        published.pool.close().await;
        let summary = r?;
        find_wallets(&tmp, &wallets).context("wallet check")?;
        Ok(summary)
    }
    .await;
    remove_db_files(&db_copy);
    let summary = match result {
        Ok(s) => s,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };

    // Swap: old output aside, new output in, old output removed.
    let old = parent.join(format!(".{name}.old"));
    if old.exists() {
        std::fs::remove_dir_all(&old)?;
    }
    if opts.out.exists() {
        std::fs::rename(&opts.out, &old).context("move previous output aside")?;
    }
    if let Err(e) = std::fs::rename(&tmp, &opts.out) {
        // Put the previous output back so the site keeps working.
        if old.exists() {
            let _ = std::fs::rename(&old, &opts.out);
        }
        return Err(e).context("move new output into place");
    }
    if old.exists() {
        std::fs::remove_dir_all(&old)?;
    }
    Ok(summary)
}

/// The cutoffs (exclusive, unix seconds) for a snapshot built at `now`.
pub fn delays(now: i64) -> Delays {
    Delays { venue_cutoff: now - VENUE_DELAY_MINUTES * 60, pair_cutoff: now - PAIR_DELAY_HOURS * 3600 }
}

fn remove_db_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

/// `store` must already be trimmed to the cutoff (see `write_snapshot`).
async fn write_all(store: &Store, opts: &ExportOptions, root: &Path) -> Result<ExportSummary> {
    let mut w = Writer { root: root.to_path_buf(), summary: ExportSummary::default() };
    let d = delays(opts.now);
    let end = d.venue_cutoff;
    let rolling_key = format!("{}d", opts.days);
    let windows = [
        (rolling_key.clone(), if opts.days == 1 { "Last day".to_string() } else { format!("Last {} days", opts.days) }, Some(window_start(opts.now, opts.days))),
        ("all".to_string(), "All history".to_string(), None),
    ];

    let mut window_meta = Vec::new();
    // Last published fill across all history, after the delays.
    let mut latest_fill = None;
    let mut pairs: Vec<String> = Vec::new();
    for (key, label, since) in &windows {
        let o = overview(store, *since, Some(d)).await?;
        w.write(&format!("{key}/overview.json"), &o)?;
        w.write(&format!("{key}/coverage.json"), &coverage_json(store, *since, Some(d)).await?)?;
        window_meta.push(WindowMeta {
            key: key.clone(),
            label: label.clone(),
            start: *since,
            end,
            fills: o.markouts.fills as i64,
            makers: o.markouts.makers,
        });
        if since.is_none() {
            let m = &o.markouts;
            latest_fill = m.last_ts;
            // Pairs with a published fill, so a new pair on the pair delay isn't named early.
            pairs.extend(m.pairs.iter().map(|p| p.pair.clone()));
            pairs.extend(m.hidden.iter().map(|p| p.pair.clone()));
            pairs.extend(m.unpriced.iter().map(|p| p.pair.clone()));
            pairs.sort();
        }
    }

    w.write(
        "meta.json",
        &json!({
            "generated_at": iso_utc(opts.now),
            "generated_at_unix": opts.now,
            "venue_cutoff": d.venue_cutoff,
            "pair_cutoff": d.pair_cutoff,
            "venue_delay_minutes": VENUE_DELAY_MINUTES,
            "pair_delay_hours": PAIR_DELAY_HOURS,
            "latest_fill": latest_fill,
            "default_window": rolling_key,
            "windows": window_meta,
            "pairs": pairs,
            "horizons": DEFAULT_HORIZONS,
            // What the last scheduled updates listed and decoded: counts only.
            "runs": store.recent_runs(RUNS_IN_META).await?,
        }),
    )?;
    Ok(w.summary)
}

/// Unix seconds as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso_utc(ts: i64) -> String {
    let (days, secs) = (ts.div_euclid(86_400), ts.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_window_is_14_days_back_from_the_venue_cutoff() {
        assert_eq!(DEFAULT_WINDOW_DAYS, 14);
        let now = 2_000_000_000;
        assert_eq!(window_start(now, DEFAULT_WINDOW_DAYS), now - VENUE_DELAY_MINUTES * 60 - 14 * 86_400);
    }


    #[test]
    fn the_daily_budget_cuts_the_run_cap() {
        assert_eq!(run_cap(600, 30_000, 0), 600);
        assert_eq!(run_cap(600, 30_000, 29_700), 300);
        assert_eq!(run_cap(600, 30_000, 30_000), 0);
        assert_eq!(run_cap(600, 30_000, 31_000), 0);
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_utc(1_795_556_732), "2026-11-24T21:45:32Z");
    }

    #[test]
    fn rounding_keeps_integers_and_six_digits() {
        let mut v = json!({ "a": 1.23456789, "b": 69.05800000147083, "c": 0.000123456789, "n": 3912, "t": [1795556732i64, 1.16559] });
        round_floats(&mut v);
        assert_eq!(v, json!({ "a": 1.23457, "b": 69.058, "c": 0.000123457, "n": 3912, "t": [1795556732i64, 1.16559] }));
    }

    #[test]
    fn wallet_scan_finds_addresses_in_nested_files() {
        let makers = vec![crate::makers::MakerAccount {
            maker_id: 1,
            account: "AcctAcctAcctAcctAcctAcctAcctAcct1111".into(),
            admin: "AdminAdminAdminAdminAdminAdminAdmin111".into(),
            withdraw_authority: "WithdrawWithdrawWithdrawWithdraw1111".into(),
            quoting_authorities: vec!["QuoterQuoterQuoterQuoterQuoter11111".into()],
        }];
        let wallets = wallet_strings(&makers);
        assert_eq!(wallets.len(), 4);

        let dir = std::env::temp_dir().join(format!("flint-wallet-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("30d")).unwrap();
        std::fs::write(dir.join("meta.json"), r#"{"pairs":["ORCA/USDC"]}"#).unwrap();
        std::fs::write(dir.join("30d").join("overview.json"), r#"{"fills":[{"signature":"abc"}]}"#).unwrap();
        assert!(find_wallets(&dir, &wallets).is_ok());

        std::fs::write(dir.join("30d").join("leak.json"), r#"{"x":"QuoterQuoterQuoterQuoterQuoter11111"}"#).unwrap();
        assert!(find_wallets(&dir, &wallets).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! Static snapshot export: the same JSON the API serves, written to files so
//! the page can be hosted without a server.
//!
//! Layout under the output folder:
//!
//! ```text
//! meta.json                  generated_at, cutoff, delay_days, collecting_since, windows, pairs
//! <window>/overview.json     same as GET /api/overview: { markouts, fills }
//! <window>/coverage.json     same as GET /api/coverage
//! ```
//!
//! `<window>` is `30d` (rolling, configurable) and `all`. Output is written to a
//! temporary folder first and swapped in only when every file succeeded.
//!
//! Privacy: the snapshot is built from a trimmed copy of the database holding
//! only fills older than [`SNAPSHOT_DELAY_DAYS`], with no maker wallet
//! addresses. Every figure pools all makers, pairs with a single maker are held
//! back from the pair table (see [`crate::guard`]), and no file carries a maker
//! index. As a last check, the written files are scanned for every maker
//! address the database knows, and the export fails if one turns up.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::markouts::DEFAULT_HORIZONS;
use crate::report::{coverage_json, overview};
use crate::store::Store;

/// The published snapshot only holds fills older than this many days.
pub const SNAPSHOT_DELAY_DAYS: i64 = 7;

/// Largest file the export will write.
pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
/// Significant digits kept for decimal numbers.
const SIG_DIGITS: i32 = 6;

pub struct ExportOptions {
    /// Length of the rolling window in days.
    pub days: u32,
    pub out: PathBuf,
    /// "Now" in unix seconds. The snapshot holds fills before `now` minus
    /// [`SNAPSHOT_DELAY_DAYS`], and the rolling window ends at that cutoff.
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
        published.trim_for_publishing(cutoff(opts.now)).await.context("trim database")?;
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

/// The newest fill time a snapshot built at `now` may contain (exclusive).
pub fn cutoff(now: i64) -> i64 {
    now - SNAPSHOT_DELAY_DAYS * 86_400
}

fn remove_db_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}

/// `store` must already be trimmed to the cutoff (see `write_snapshot`).
async fn write_all(store: &Store, opts: &ExportOptions, root: &Path) -> Result<ExportSummary> {
    let mut w = Writer { root: root.to_path_buf(), summary: ExportSummary::default() };
    let end = cutoff(opts.now);
    let rolling_key = format!("{}d", opts.days);
    let windows = [
        (rolling_key.clone(), if opts.days == 1 { "Last day".to_string() } else { format!("Last {} days", opts.days) }, Some(end - opts.days as i64 * 86_400)),
        ("all".to_string(), "All history".to_string(), None),
    ];

    let mut window_meta = Vec::new();
    for (key, label, since) in &windows {
        w.write(&format!("{key}/overview.json"), &overview(store, *since).await?)?;
        w.write(&format!("{key}/coverage.json"), &coverage_json(store, *since).await?)?;
        window_meta.push(WindowMeta {
            key: key.clone(),
            label: label.clone(),
            start: *since,
            end,
            fills: store.coverage(*since).await?.fills,
            makers: store.maker_summary(*since).await?.len(),
        });
    }

    let pairs: Vec<String> = store.fills_by_pair(None).await?.into_iter().map(|(p, _, _)| p).collect();
    w.write(
        "meta.json",
        &json!({
            "generated_at": iso_utc(opts.now),
            "generated_at_unix": opts.now,
            "cutoff": end,
            "delay_days": SNAPSHOT_DELAY_DAYS,
            "collecting_since": store.earliest_fill_ts().await?,
            "latest_fill": store.latest_fill_ts().await?,
            "default_window": rolling_key,
            "windows": window_meta,
            "pairs": pairs,
            "horizons": DEFAULT_HORIZONS,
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

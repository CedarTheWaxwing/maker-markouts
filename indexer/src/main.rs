use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use flint_indexer::decode::{decode_transaction, parse_rpc_json};
use flint_indexer::export::{run_cap, window_start, write_snapshot, ExportOptions, DAILY_DECODE_BUDGET, DEFAULT_WINDOW_DAYS, MAX_DECODES_PER_RUN, MAX_RPC_FAILURES_IN_A_ROW};
use flint_indexer::flint_api::{FlintApi, MAINNET_API, MAX_FILLS_PER_CALL};
use flint_indexer::markouts::{HorizonStat, DEFAULT_HORIZONS, DEFAULT_MAX_AGE_S};
use flint_indexer::report::{reference_for, venue_report, PRICE_LOOKBACK_S};
use flint_indexer::prices::{bucket_last_per_second, merge_windows, Binance, PriceSource, BINANCE_DATA_API};
use flint_indexer::rpc::{Rpc, PUBLIC_MAINNET_RPC};
use flint_indexer::store::{RunStats, Store};
use tokio::task::JoinSet;

#[derive(Parser)]
#[command(about = "Indexes Flint Spot maker fills from Solana mainnet")]
struct Cli {
    /// SQLite database URL.
    #[arg(long, env = "DATABASE_URL", default_value = "sqlite://data/flint.db")]
    db: String,
    /// Solana RPC URL. Can hold an API key, so its value is never shown in help.
    #[arg(long, env = "SOLANA_RPC_URL", default_value = PUBLIC_MAINNET_RPC, hide_env_values = true, hide_default_value = true)]
    rpc: String,
    /// Flint public API base URL.
    #[arg(long, env = "FLINT_API_URL", default_value = MAINNET_API)]
    api: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Fetch Flint's pair and spot list.
    Pairs,
    /// List fill signatures for a pair from Flint's API into the queue.
    List {
        #[arg(long, default_value = "WSOL/USDC")]
        pair: String,
        #[arg(long, default_value_t = 7.0)]
        days: f64,
    },
    /// Fetch queued transactions from Solana RPC and decode maker fills.
    Decode {
        /// Max transactions this run.
        #[arg(long, default_value_t = 500)]
        limit: i64,
        /// Requests per second to the RPC, shared across workers.
        #[arg(long, default_value_t = 3.0)]
        rps: f64,
        #[arg(long, default_value_t = 4)]
        workers: usize,
        /// Don't keep raw transaction JSON.
        #[arg(long)]
        no_raw: bool,
    },
    /// pairs + list + decode.
    Backfill {
        #[arg(long, default_value = "WSOL/USDC")]
        pair: String,
        #[arg(long, default_value_t = 7.0)]
        days: f64,
        #[arg(long, default_value_t = 500)]
        limit: i64,
        #[arg(long, default_value_t = 3.0)]
        rps: f64,
    },
    /// Fetch Binance reference prices around every decoded fill of a pair.
    Prices {
        #[arg(long, default_value = "WSOL/USDC")]
        pair: String,
    },
    /// Print venue wide markouts per pair and overall (pairs with a single maker are held back, as on the site).
    Markouts {
        #[arg(long)]
        pair: Option<String>,
        /// Comma separated horizons in seconds.
        #[arg(long, value_delimiter = ',', default_values_t = DEFAULT_HORIZONS.to_vec())]
        horizons: Vec<i64>,
        /// Max age in seconds of the reference price at lookup time.
        #[arg(long, default_value_t = DEFAULT_MAX_AGE_S)]
        max_age: i64,
    },
    /// Print individual fills with their reference prices, for checking by hand.
    Check {
        #[arg(long)]
        maker: Option<i64>,
        #[arg(long)]
        pair: Option<String>,
        #[arg(long, default_value_t = 5)]
        n: usize,
    },
    /// Refresh Flint maker accounts (admin, withdraw authority, quoting keys) from RPC.
    Makers,
    /// Print coverage and per maker totals.
    Stats,
    /// Update the database incrementally, then write the static JSON snapshot.
    Export {
        /// Rolling window shown by default on the static page, in days. Also how far back
        /// pairs are listed, and the decode backlog: queued swaps older than it are skipped.
        #[arg(long, default_value_t = DEFAULT_WINDOW_DAYS)]
        days: u32,
        /// Output folder (replaced atomically).
        #[arg(long, default_value = "../web/public/data")]
        out: std::path::PathBuf,
        /// Comma separated pairs to index (default: every pair Flint lists).
        #[arg(long, value_delimiter = ',')]
        pairs: Option<Vec<String>>,
        /// Most transactions to decode this run: new swaps first, then the backlog.
        #[arg(long, env = "MAX_DECODES_PER_RUN", default_value_t = MAX_DECODES_PER_RUN)]
        max_decode: i64,
        /// Most transactions all runs together may plan in any 24 hours (RPC plan limit).
        #[arg(long, env = "DAILY_DECODE_BUDGET", default_value_t = DAILY_DECODE_BUDGET)]
        daily_budget: i64,
        /// RPC requests per second.
        #[arg(long, default_value_t = 3.0)]
        rps: f64,
        /// Skip indexing and only write the snapshot from the database as it is.
        #[arg(long)]
        no_index: bool,
    },
    /// Decode a saved getTransaction JSON file and print the result.
    DecodeFile { path: String },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse();

    if let Cmd::DecodeFile { path } = &cli.cmd {
        let json = std::fs::read_to_string(path)?;
        println!("{:#?}", decode_transaction(&parse_rpc_json(&json)?)?);
        return Ok(());
    }

    if let Some(path) = cli.db.strip_prefix("sqlite://") {
        if let Some(dir) = std::path::Path::new(path.split('?').next().unwrap()).parent() {
            std::fs::create_dir_all(dir).ok();
        }
    }
    let store = Store::open(&cli.db).await.context("open database")?;
    let api = FlintApi::new(&cli.api);

    match cli.cmd {
        Cmd::Pairs => pairs(&store, &api).await?,
        Cmd::List { pair, days } => {
            list(&store, &api, &pair, days).await?;
        }
        Cmd::Decode { limit, rps, workers, no_raw } => {
            let sigs = store.pending(limit, MAX_ATTEMPTS).await?;
            decode(&store, Arc::new(Rpc::new(&cli.rpc, rps)), sigs, workers, !no_raw).await?;
        }
        Cmd::Backfill { pair, days, limit, rps } => {
            pairs(&store, &api).await?;
            list(&store, &api, &pair, days).await?;
            let sigs = store.pending(limit, MAX_ATTEMPTS).await?;
            decode(&store, Arc::new(Rpc::new(&cli.rpc, rps)), sigs, 4, true).await?;
            stats(&store).await?;
        }
        Cmd::Stats => stats(&store).await?,
        Cmd::Export { days, out, pairs, max_decode, daily_budget, rps, no_index } => {
            if no_index {
                // No RPC and nothing saved, but reference prices still come from
                // Binance, so a newly priced pair isn't published as all n/a.
                fetch_prices(&store).await?;
            } else {
                let used = store.planned_since(now_us() / 1_000_000 - 86_400).await?;
                let cap = run_cap(max_decode, daily_budget, used);
                tracing::info!(cap, per_run = max_decode, daily_budget, used_last_24h = used, "decode cap");
                update(&store, &api, &cli.rpc, days, pairs, cap, rps).await?;
            }
            let opts = ExportOptions { days, out: out.clone(), now: now_us() / 1_000_000 };
            let s = write_snapshot(&store, &opts).await.context("write snapshot")?;
            tracing::info!(
                out = %out.display(),
                files = s.files,
                kib = s.bytes / 1024,
                largest = %s.largest.0,
                largest_kib = s.largest.1 / 1024,
                "snapshot written"
            );
        }
        Cmd::Makers => {
            let makers = refresh_makers(&store, &Rpc::new(&cli.rpc, 2.0)).await?;
            for m in &makers {
                println!("maker {:>3}  account {}  admin {}  quoting keys {}", m.maker_id, m.account, m.admin, m.quoting_authorities.len());
            }
        }
        Cmd::Prices { pair } => prices(&store, &pair).await?,
        Cmd::Markouts { pair, horizons, max_age } => markouts(&store, pair.as_deref(), &horizons, max_age).await?,
        Cmd::Check { maker, pair, n } => check(&store, maker, pair.as_deref(), n).await?,
        Cmd::DecodeFile { .. } => unreachable!(),
    }
    Ok(())
}

async fn refresh_makers(store: &Store, rpc: &Rpc) -> Result<Vec<flint_indexer::makers::MakerAccount>> {
    let accounts = rpc
        .program_accounts_with_prefix(flint_indexer::decode::FLINT_PROGRAM, &flint_indexer::makers::MAKER_DISCRIMINATOR)
        .await?;
    let makers: Vec<_> = accounts.iter().filter_map(|(k, d)| flint_indexer::makers::parse_maker(k, d)).collect();
    store.upsert_makers(&makers, now_us() / 1_000_000).await?;
    Ok(makers)
}

/// The incremental update behind `export`: pairs, new fill signatures, decoding,
/// maker accounts and reference prices. Each step only fetches what's new.
async fn update(
    store: &Store,
    api: &FlintApi,
    rpc_url: &str,
    days: u32,
    pairs_arg: Option<Vec<String>>,
    max_decode: i64,
    rps: f64,
) -> Result<()> {
    let started = SystemTime::now();
    let mut run = RunStats { started_at: now_us() / 1_000_000, ..Default::default() };
    // Before listing: on the first run with a cursor, everything queued so far is backlog.
    store.init_decode_cursor().await?;
    pairs(store, api).await.context("list pairs")?;
    let strict = pairs_arg.is_some();
    let targets = match pairs_arg {
        Some(p) => p,
        None => store.pair_labels().await?,
    };
    let mut failed = Vec::new();
    for pair in &targets {
        match list(store, api, pair, days as f64).await {
            Ok(n) => run.new_listed += n as i64,
            Err(e) => {
                tracing::warn!(pair, error = %e, "listing failed");
                failed.push(pair.clone());
            }
        }
    }
    // A named pair must work; across every pair, tolerate a few odd ones.
    if (strict && !failed.is_empty()) || failed.len() * 10 > targets.len() {
        bail!("listing failed for {} of {} pairs: {}", failed.len(), targets.len(), failed.join(", "));
    }
    // New swaps since the last run first (newest first), then the backlog inside the visible window, oldest first.
    let window_start = window_start(now_us() / 1_000_000, days);
    let plan = store.decode_plan(max_decode, Some(window_start * 1_000_000), MAX_ATTEMPTS).await?;
    run.fresh_planned = plan.fresh.len() as i64;
    run.fresh_left = plan.fresh_left;
    run.backlog_planned = plan.backlog.len() as i64;
    tracing::info!(new = plan.fresh.len(), new_left = plan.fresh_left, backlog = plan.backlog.len(), cap = max_decode, "decode plan");
    let rpc = Arc::new(Rpc::new(rpc_url, rps));
    let fresh = decode(store, rpc.clone(), plan.fresh, 4, false).await.context("decode new swaps")?;
    run.fresh_decoded = fresh.decoded as i64;
    run.failures += fresh.failures as i64;
    run.new_fills += fresh.fills as i64;
    run.stopped_early = fresh.stopped_early;
    // Every new swap was tried (decoded, marked, or left pending with an
    // attempt counted, to retry as backlog), so the cursor can move past them.
    // A run stopped by RPC failures keeps the cursor where it was, and so
    // does a run with new swaps left over: they stay new for the next run.
    if !fresh.stopped_early {
        if let Some(pos) = &plan.cursor_after_fresh {
            store.advance_decode_cursor(pos).await?;
        }
        let backlog = decode(store, rpc, plan.backlog, 4, false).await.context("decode backlog")?;
        run.backlog_decoded = backlog.decoded as i64;
        run.failures += backlog.failures as i64;
        run.new_fills += backlog.fills as i64;
        run.stopped_early = backlog.stopped_early;
    }
    if let Err(e) = refresh_makers(store, &Rpc::new(rpc_url, rps)).await {
        tracing::warn!(error = %e, "maker accounts not refreshed, keeping the stored ones");
    }
    run.pending_after = store.pending_since(window_start * 1_000_000).await?;
    run.seconds = started.elapsed().map(|d| d.as_secs() as i64).unwrap_or(0);
    // Recorded before prices, so a Binance outage doesn't lose the counts.
    store.record_run(&run).await?;
    tracing::info!(
        new_listed = run.new_listed,
        new_decoded = run.fresh_decoded,
        new_left = run.fresh_left,
        backlog_decoded = run.backlog_decoded,
        failures = run.failures,
        new_fills = run.new_fills,
        pending_after = run.pending_after,
        stopped_early = run.stopped_early,
        seconds = run.seconds,
        "run summary"
    );
    if let Ok(path) = std::env::var("GITHUB_STEP_SUMMARY") {
        let line = format!(
            "| new swaps listed | new decoded | new left | backlog decoded | failures | new fills | pending after |\n|---|---|---|---|---|---|---|\n| {} | {} | {} | {} | {} | {} | {} |\n",
            run.new_listed, run.fresh_decoded, run.fresh_left, run.backlog_decoded, run.failures, run.new_fills, run.pending_after
        );
        let _ = std::fs::OpenOptions::new().append(true).create(true).open(path).and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    }
    fetch_prices(store).await
}

/// Reference prices for every priced pair with fills. Binance only, no RPC.
async fn fetch_prices(store: &Store) -> Result<()> {
    for (label, _, _) in store.fills_by_pair(None).await? {
        if PriceSource::for_pair(&label).is_some() {
            prices(store, &label).await.with_context(|| format!("prices for {label}"))?;
        }
    }
    Ok(())
}

async fn pairs(store: &Store, api: &FlintApi) -> Result<()> {
    let pairs = api.list_pairs().await?;
    store.upsert_pairs(&pairs).await?;
    tracing::info!(pairs = pairs.len(), "stored pairs");
    Ok(())
}

fn now_us() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_micros() as i64
}

/// Page Flint's fill history newest first. First catch up from now to the
/// newest listed fill, then extend back to `days` ago from the oldest.
async fn list(store: &Store, api: &FlintApi, pair: &str, days: f64) -> Result<usize> {
    let (base, quote) = pair.split_once('/').context("pair must look like BASE/QUOTE")?;
    let target_start = now_us() - (days * 86_400e6) as i64;
    let cursor = store.cursor(pair).await?;

    // Ranges to walk, each as (end exclusive, stop at or below).
    let mut ranges = vec![];
    match cursor {
        None => ranges.push((0i64, target_start)),
        Some(c) => {
            ranges.push((0, c.newest_us));
            if c.oldest_us > target_start {
                ranges.push((c.oldest_us + 1, target_start));
            }
        }
    }

    let mut total_new = 0;
    let mut pages = 0;
    for (mut end, stop) in ranges {
        loop {
            let mut page = api.get_fills(base, quote, stop.max(0) as u64, end.max(0) as u64, MAX_FILLS_PER_CALL).await?;
            pages += 1;
            if page.is_empty() {
                break;
            }
            let oldest = page.iter().map(|f| f.ts_micros() as i64).min().unwrap();
            let full_page = page.len() as u32 >= MAX_FILLS_PER_CALL;
            page.retain(|f| f.ts_micros() as i64 >= stop);
            total_new += store.enqueue_page(pair, &page).await?;
            if !full_page || oldest <= stop {
                break;
            }
            // Include the boundary microsecond again so fills sharing it are not lost;
            // duplicates are ignored. If a whole page shares one timestamp, step past it.
            let next_end = oldest + 1;
            end = if end != 0 && next_end >= end { oldest } else { next_end };
        }
    }
    tracing::info!(pair, pages, new_signatures = total_new, "listed fills");
    Ok(total_new)
}

/// A swap that failed this many runs is left out of later runs.
const MAX_ATTEMPTS: i64 = 5;

struct DecodeOutcome {
    /// True when the run stopped after too many RPC failures in a row.
    stopped_early: bool,
    decoded: usize,
    fills: usize,
    /// RPC errors, decode errors and swaps the RPC no longer has.
    failures: usize,
}

/// Decode `sigs` in order with a few workers sharing the RPC's rate limit.
/// Stops taking new signatures after [`MAX_RPC_FAILURES_IN_A_ROW`] RPC
/// failures in a row; the rest stay queued.
async fn decode(store: &Store, rpc: Arc<Rpc>, sigs: Vec<String>, workers: usize, keep_raw: bool) -> Result<DecodeOutcome> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    tracing::info!(queued = sigs.len(), "decoding");
    let sigs = Arc::new(tokio::sync::Mutex::new(sigs.into_iter()));
    let failures_in_a_row = Arc::new(AtomicUsize::new(0));
    let mut set = JoinSet::new();
    for _ in 0..workers.max(1) {
        let (store, rpc, sigs, streak) = (store.clone(), rpc.clone(), sigs.clone(), failures_in_a_row.clone());
        set.spawn(async move {
            let (mut ok, mut fills, mut errs) = (0usize, 0usize, 0usize);
            loop {
                if streak.load(Ordering::Relaxed) >= MAX_RPC_FAILURES_IN_A_ROW {
                    break;
                }
                let Some(sig) = sigs.lock().await.next() else { break };
                let result = rpc.get_transaction(&sig).await;
                if result.is_err() {
                    streak.fetch_add(1, Ordering::Relaxed);
                } else {
                    streak.store(0, Ordering::Relaxed);
                }
                match result {
                    Ok(Some((tx, raw))) => match decode_transaction(&tx) {
                        Ok(d) => {
                            if !d.skipped_kinds.is_empty() {
                                tracing::debug!(sig, kinds = ?d.skipped_kinds, "skipped event kinds");
                            }
                            fills += store.save_decoded(&d, keep_raw.then_some(raw.as_str())).await?;
                            ok += 1;
                        }
                        Err(e) => {
                            errs += 1;
                            tracing::warn!(sig, error = %e, "decode failed");
                            store.mark(&sig, "failed", Some(&e.to_string())).await?;
                        }
                    },
                    Ok(None) => {
                        store.mark(&sig, "missing", Some("rpc returned null")).await?;
                        errs += 1;
                    }
                    Err(e) => {
                        errs += 1;
                        tracing::warn!(sig, error = %e, "rpc failed, will retry next run");
                        store.bump_attempt(&sig, &e.to_string()).await?;
                    }
                }
            }
            anyhow::Ok((ok, fills, errs))
        });
    }
    let (mut ok, mut fills, mut errs) = (0, 0, 0);
    while let Some(r) = set.join_next().await {
        let (a, b, c) = r??;
        ok += a;
        fills += b;
        errs += c;
    }
    let stopped_early = failures_in_a_row.load(Ordering::Relaxed) >= MAX_RPC_FAILURES_IN_A_ROW;
    if stopped_early {
        tracing::warn!(left = sigs.lock().await.len(), "stopped after {MAX_RPC_FAILURES_IN_A_ROW} RPC failures in a row");
    }
    tracing::info!(decoded = ok, new_fills = fills, errors = errs, "decode done");
    Ok(DecodeOutcome { stopped_early, decoded: ok, fills, failures: errs })
}

/// Windows closer than this are fetched as one, to save requests.
const PRICE_JOIN_GAP_S: i64 = 600;

async fn prices(store: &Store, pair: &str) -> Result<()> {
    let source = PriceSource::for_pair(pair).with_context(|| format!("no price source for {pair}"))?;
    let max_h = *DEFAULT_HORIZONS.iter().max().unwrap();
    let fills = store.fills_for(None, Some(pair), None).await?;
    let windows = merge_windows(fills.iter().map(|f| (f.block_time - PRICE_LOOKBACK_S, f.block_time + max_h + 1)).collect());
    // Join near neighbours so a busy pair costs a handful of requests, not one per fill.
    let mut joined: Vec<(i64, i64)> = Vec::new();
    for w in windows {
        match joined.last_mut() {
            Some(last) if w.0 - last.1 <= PRICE_JOIN_GAP_S => last.1 = w.1,
            _ => joined.push(w),
        }
    }
    let binance = Binance::new(BINANCE_DATA_API);
    for symbol in source.symbols() {
        let have = store.price_windows(symbol).await?;
        let todo: Vec<_> = joined.iter().filter(|w| !have.iter().any(|h| h.0 <= w.0 && w.1 <= h.1)).collect();
        tracing::info!(symbol, windows = joined.len(), to_fetch = todo.len(), "fetching prices");
        for &&(s, e) in &todo {
            let trades = binance.agg_trades(symbol, s * 1000, e * 1000 + 999).await?;
            let points = bucket_last_per_second(&trades);
            store.save_prices(symbol, (s, e), &points, trades.len()).await?;
            tracing::info!(symbol, start = s, secs = e - s, trades = trades.len(), seconds_with_trades = points.len(), "saved window");
        }
    }
    Ok(())
}

fn print_stats(title: &str, stats: &[HorizonStat]) {
    println!("{title}");
    println!("  horizon   wtd_bps   mean_bps   fills  skipped   notional_usdc");
    for s in stats {
        let f = |v: Option<f64>| v.map(|x| format!("{x:>9.2}")).unwrap_or_else(|| format!("{:>9}", "n/a"));
        println!("  {:>6}s {} {}  {:>6}  {:>7}  {:>14.2}", s.horizon_s, f(s.bps), f(s.mean_bps), s.fills, s.skipped, s.notional);
    }
}

async fn markouts(store: &Store, pair: Option<&str>, horizons: &[i64], max_age: i64) -> Result<()> {
    let r = venue_report(store, pair, horizons, max_age, None, None).await?;
    for p in &r.pairs {
        print_stats(
            &format!("{}  ({} fills, {} makers, source {}, max age {max_age}s)", p.pair, p.fills, p.makers, p.source),
            &p.stats,
        );
    }
    for p in &r.unpriced {
        println!("{}: {} fills, no price source (skipped)", p.pair, p.fills);
    }
    for h in &r.hidden {
        println!("not enough makers to show {}: {} fills (still in the combined figures)", h.pair, h.fills);
    }
    print_stats(&format!("all makers ({} of {} fills priced, notional weighted)", r.priced_fills, r.fills), &r.overall);
    for b in r.by_size.iter().filter(|b| b.fills > 0) {
        print_stats(&format!("size {}  ({} priced fills, ${:.0})", b.label, b.fills, b.notional), &b.stats);
    }
    Ok(())
}

async fn check(store: &Store, maker: Option<i64>, pair: Option<&str>, n: usize) -> Result<()> {
    let fills = store.fills_for(maker, pair, None).await?;
    let step = (fills.len() / n.max(1)).max(1);
    for f in fills.iter().step_by(step).take(n) {
        let Some((reference, label)) = reference_for(store, &f.pair, f.block_time - PRICE_LOOKBACK_S, f.block_time + 302).await? else {
            continue;
        };
        println!(
            "{} #{} maker {} {} side {:+} t={} price {:.6} notional {:.2} ({label})",
            &f.signature[..12],
            f.event_index,
            f.maker_id,
            f.pair,
            f.maker_side,
            f.block_time,
            f.price(),
            f.notional()
        );
        for h in [0i64, 5, 60] {
            match reference.at(f.block_time + h) {
                Some((m, age)) => println!(
                    "    +{h:>2}s m={m:.6} (age {age}s) markout {:+.2} bps",
                    flint_indexer::markouts::markout_bps(f.maker_side, f.price(), m)
                ),
                None => println!("    +{h:>2}s no price"),
            }
        }
    }
    Ok(())
}

async fn stats(store: &Store) -> Result<()> {
    let c = store.coverage(None).await?;
    let fmt = |us: Option<i64>| {
        us.map(|u| format!("{}s", u / 1_000_000)).unwrap_or_else(|| "none".into())
    };
    println!(
        "signatures listed {} | decoded {} | pending {} | missing {} | failed {}",
        c.listed, c.decoded, c.pending, c.missing, c.failed
    );
    println!("api fill rows {} | decoded maker fills {}", c.api_rows, c.fills);
    println!("time range {} to {} (unix)", fmt(c.oldest_us), fmt(c.newest_us));
    println!("maker  fills  notional_usdc");
    for (maker, n, quote_atoms) in store.maker_summary(None).await? {
        println!("{maker:>5}  {n:>5}  {:>12.2}", quote_atoms as f64 / 1e6);
    }
    Ok(())
}

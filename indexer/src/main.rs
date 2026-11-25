use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use flint_indexer::decode::{decode_transaction, parse_rpc_json};
use flint_indexer::flint_api::{FlintApi, MAINNET_API, MAX_FILLS_PER_CALL};
use flint_indexer::rpc::{Rpc, PUBLIC_MAINNET_RPC};
use flint_indexer::store::Store;
use tokio::task::JoinSet;

#[derive(Parser)]
#[command(about = "Indexes Flint Spot maker fills from Solana mainnet")]
struct Cli {
    /// SQLite database URL.
    #[arg(long, env = "DATABASE_URL", default_value = "sqlite://data/flint.db")]
    db: String,
    /// Solana RPC URL.
    #[arg(long, env = "SOLANA_RPC_URL", default_value = PUBLIC_MAINNET_RPC)]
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
    /// Print coverage and per maker totals.
    Stats,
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
        Cmd::List { pair, days } => list(&store, &api, &pair, days).await?,
        Cmd::Decode { limit, rps, workers, no_raw } => {
            decode(&store, Arc::new(Rpc::new(&cli.rpc, rps)), limit, workers, !no_raw).await?
        }
        Cmd::Backfill { pair, days, limit, rps } => {
            pairs(&store, &api).await?;
            list(&store, &api, &pair, days).await?;
            decode(&store, Arc::new(Rpc::new(&cli.rpc, rps)), limit, 4, true).await?;
            stats(&store).await?;
        }
        Cmd::Stats => stats(&store).await?,
        Cmd::DecodeFile { .. } => unreachable!(),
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
async fn list(store: &Store, api: &FlintApi, pair: &str, days: f64) -> Result<()> {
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
    Ok(())
}

async fn decode(store: &Store, rpc: Arc<Rpc>, limit: i64, workers: usize, keep_raw: bool) -> Result<()> {
    const MAX_ATTEMPTS: i64 = 5;
    let sigs = store.pending(limit, MAX_ATTEMPTS).await?;
    tracing::info!(queued = sigs.len(), "decoding");
    let sigs = Arc::new(tokio::sync::Mutex::new(sigs.into_iter()));
    let mut set = JoinSet::new();
    for _ in 0..workers.max(1) {
        let (store, rpc, sigs) = (store.clone(), rpc.clone(), sigs.clone());
        set.spawn(async move {
            let (mut ok, mut fills, mut errs) = (0usize, 0usize, 0usize);
            loop {
                let Some(sig) = sigs.lock().await.next() else { break };
                match rpc.get_transaction(&sig).await {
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
    tracing::info!(decoded = ok, new_fills = fills, errors = errs, "decode done");
    Ok(())
}

async fn stats(store: &Store) -> Result<()> {
    let c = store.coverage().await?;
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
    for (maker, n, quote_atoms) in store.maker_summary().await? {
        println!("{maker:>5}  {n:>5}  {:>12.2}", quote_atoms as f64 / 1e6);
    }
    Ok(())
}

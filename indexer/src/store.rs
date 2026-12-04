//! SQLite storage. Every write is an upsert or `INSERT OR IGNORE` keyed on
//! natural keys, so reruns and crashes never double count.

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

use crate::decode::DecodedTx;
use crate::flint_api::{FillEvent, ListedPair};

#[derive(Clone)]
pub struct Store {
    pub pool: SqlitePool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub newest_us: i64,
    pub oldest_us: i64,
}

#[derive(Debug, Clone)]
pub struct FillRow {
    pub signature: String,
    pub event_index: i64,
    pub block_time: i64,
    pub maker_id: i64,
    pub pair: String,
    pub maker_side: i8,
    pub base_atoms: u64,
    pub quote_atoms: u64,
    pub base_decimals: u32,
    pub quote_decimals: u32,
}

impl FillRow {
    pub fn price(&self) -> f64 {
        crate::markouts::fill_price(self.base_atoms, self.base_decimals, self.quote_atoms, self.quote_decimals)
    }

    pub fn notional(&self) -> f64 {
        self.quote_atoms as f64 / 10f64.powi(self.quote_decimals as i32)
    }
}

#[derive(Debug, Default, serde::Serialize)]
pub struct Coverage {
    pub listed: i64,
    pub decoded: i64,
    pub pending: i64,
    pub missing: i64,
    pub failed: i64,
    pub api_rows: i64,
    pub fills: i64,
    pub oldest_us: Option<i64>,
    pub newest_us: Option<i64>,
}

impl Store {
    pub async fn open(url: &str) -> Result<Self> {
        Self::open_with(SqliteConnectOptions::from_str(url)?).await
    }

    /// Open (or create) a database file by path.
    pub async fn open_file(path: &std::path::Path) -> Result<Self> {
        Self::open_with(SqliteConnectOptions::new().filename(path)).await
    }

    async fn open_with(opts: SqliteConnectOptions) -> Result<Self> {
        let opts = opts
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(std::time::Duration::from_secs(30));
        let pool = SqlitePoolOptions::new().max_connections(4).connect_with(opts).await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        Ok(Self { pool })
    }

    /// Write a consistent copy of the whole database to `path` (which must not exist).
    pub async fn copy_to(&self, path: &std::path::Path) -> Result<()> {
        sqlx::query("VACUUM INTO ?").bind(path.to_string_lossy().as_ref()).execute(&self.pool).await?;
        Ok(())
    }

    /// Delete everything a published snapshot must not contain: every fill,
    /// listing and swap at or after `cutoff` (unix seconds), prices from an hour
    /// past it (fills just before the cutoff still need them for markouts), raw
    /// transactions, and the maker accounts table with its wallet addresses.
    /// Only for a throwaway copy made with `copy_to`.
    pub async fn trim_for_publishing(&self, cutoff: i64) -> Result<()> {
        let cutoff_us = cutoff * 1_000_000;
        let mut tx = self.write_tx().await?;
        sqlx::query("DELETE FROM fills WHERE block_time IS NULL OR block_time >= ?").bind(cutoff).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM fill_queue WHERE ts_us >= ?").bind(cutoff_us).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM api_fills WHERE ts_us >= ?").bind(cutoff_us).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM swaps WHERE signature NOT IN (SELECT signature FROM fills)").execute(&mut *tx).await?;
        sqlx::query("DELETE FROM prices WHERE ts >= ?").bind(cutoff + 3600).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM raw_txs").execute(&mut *tx).await?;
        sqlx::query("DELETE FROM makers").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Start a write transaction that takes the write lock up front. A plain
    /// (deferred) transaction that reads before it writes can't wait for the
    /// lock: if another connection committed in between, SQLite returns
    /// "database is locked" at once instead of using the busy timeout.
    async fn write_tx(&self) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>> {
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    pub async fn upsert_pairs(&self, pairs: &[ListedPair]) -> Result<()> {
        let mut tx = self.write_tx().await?;
        for lp in pairs {
            for spot in [&lp.base, &lp.quote].into_iter().flatten() {
                let Some(id) = spot.id.as_ref().map(|i| i.id as i64) else { continue };
                sqlx::query(
                    "INSERT INTO spots (id, name, mint, decimals) VALUES (?, ?, ?, ?)
                     ON CONFLICT(id) DO UPDATE SET name = excluded.name, mint = excluded.mint, decimals = excluded.decimals",
                )
                .bind(id)
                .bind(&spot.name)
                .bind(&spot.mint)
                .bind(spot.decimals as i64)
                .execute(&mut *tx)
                .await?;
            }
            let Some(pair) = &lp.pair else { continue };
            sqlx::query(
                "INSERT INTO pairs (base_id, quote_id, label, fee_hbps) VALUES (?, ?, ?, ?)
                 ON CONFLICT(base_id, quote_id) DO UPDATE SET label = excluded.label, fee_hbps = excluded.fee_hbps",
            )
            .bind(pair.base_id.unwrap_or(0) as i64)
            .bind(pair.quote_id.unwrap_or(0) as i64)
            .bind(&pair.label)
            .bind(lp.fee_hbps as i64)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn cursor(&self, pair: &str) -> Result<Option<Cursor>> {
        let row = sqlx::query("SELECT newest_us, oldest_us FROM list_cursors WHERE pair = ?")
            .bind(pair)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| Cursor { newest_us: r.get(0), oldest_us: r.get(1) }))
    }

    /// Store one page of listed fills and widen the pair's cursor to cover it, atomically.
    pub async fn enqueue_page(&self, pair: &str, fills: &[FillEvent]) -> Result<usize> {
        if fills.is_empty() {
            return Ok(0);
        }
        let mut tx = self.write_tx().await?;
        let mut added = 0;
        let mut row_index: std::collections::HashMap<&str, i64> = Default::default();
        for f in fills {
            let ts = f.ts_micros() as i64;
            let r = sqlx::query("INSERT OR IGNORE INTO fill_queue (signature, pair, ts_us, slot) VALUES (?, ?, ?, ?)")
                .bind(&f.signature)
                .bind(pair)
                .bind(ts)
                .bind(f.slot as i64)
                .execute(&mut *tx)
                .await?;
            added += r.rows_affected() as usize;
            let idx = row_index.entry(f.signature.as_str()).or_insert(0);
            sqlx::query(
                "INSERT OR IGNORE INTO api_fills (signature, row_index, pair, taker_side, price, size, ts_us)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&f.signature)
            .bind(*idx)
            .bind(pair)
            .bind(f.side as i64)
            .bind(f.price.as_ref().map(|d| d.value.as_str()).unwrap_or(""))
            .bind(f.size.as_ref().map(|d| d.value.as_str()).unwrap_or(""))
            .bind(ts)
            .execute(&mut *tx)
            .await?;
            *idx += 1;
        }
        let newest = fills.iter().map(|f| f.ts_micros() as i64).max().unwrap();
        let oldest = fills.iter().map(|f| f.ts_micros() as i64).min().unwrap();
        sqlx::query(
            "INSERT INTO list_cursors (pair, newest_us, oldest_us) VALUES (?, ?, ?)
             ON CONFLICT(pair) DO UPDATE SET
                newest_us = max(newest_us, excluded.newest_us),
                oldest_us = min(oldest_us, excluded.oldest_us)",
        )
        .bind(pair)
        .bind(newest)
        .bind(oldest)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(added)
    }

    /// The next signatures to decode, oldest first.
    ///
    /// The published site only shows swaps older than the snapshot delay, so
    /// those must be decoded before anything newer. Every swap inside that
    /// visible window is older than every swap outside it, so one ascending sort
    /// by time does it: the visible window fills in from its oldest end, then
    /// the newer swaps follow in the order they will become visible.
    pub async fn pending(&self, limit: i64, max_attempts: i64) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT signature FROM fill_queue WHERE status = 'pending' AND attempts < ?
             ORDER BY ts_us ASC, signature ASC LIMIT ?",
        )
        .bind(max_attempts)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|r| r.get(0)).collect())
    }

    /// Save a decoded transaction and mark it done in one database transaction.
    pub async fn save_decoded(&self, d: &DecodedTx, raw_json: Option<&str>) -> Result<usize> {
        let mut tx = self.write_tx().await?;
        let mut inserted = 0;
        for f in &d.fills {
            // Base and quote come from Flint's pair list, not from which side is USDC:
            // cross pairs such as POPCAT/WSOL have no USDC side at all.
            let Some((base, quote, _)) = Self::pair_of_in(&mut tx, f.maker_buy_spot, f.maker_sell_spot).await? else {
                tracing::warn!(sig = %d.signature, buy = f.maker_buy_spot, sell = f.maker_sell_spot, "fill on an unknown pair, not stored");
                continue;
            };
            let (side, base_atoms, quote_atoms) = f.oriented(base);
            let r = sqlx::query(
                "INSERT OR IGNORE INTO fills
                 (signature, event_index, slot, block_time, maker_id, base_spot, quote_spot, maker_side, base_atoms, quote_atoms, trade_idx)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&d.signature)
            .bind(f.event_index as i64)
            .bind(d.slot as i64)
            .bind(d.block_time)
            .bind(f.maker_id as i64)
            .bind(base as i64)
            .bind(quote as i64)
            .bind(side as i64)
            .bind(base_atoms as i64)
            .bind(quote_atoms as i64)
            .bind(f.trade_idx as i64)
            .execute(&mut *tx)
            .await?;
            inserted += r.rows_affected() as usize;
        }
        for (i, s) in d.swaps.iter().enumerate() {
            sqlx::query(
                "INSERT OR IGNORE INTO swaps
                 (signature, swap_index, fee_payer, taker_buy_spot, taker_sell_spot, taker_buy_atoms, taker_sell_atoms, fee_atoms)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&d.signature)
            .bind(i as i64)
            .bind(&d.fee_payer)
            .bind(s.taker_buy_spot as i64)
            .bind(s.taker_sell_spot as i64)
            .bind(s.taker_buy_atoms as i64)
            .bind(s.taker_sell_atoms as i64)
            .bind(s.fee_atoms as i64)
            .execute(&mut *tx)
            .await?;
        }
        if let Some(raw) = raw_json {
            sqlx::query("INSERT OR IGNORE INTO raw_txs (signature, json) VALUES (?, ?)")
                .bind(&d.signature)
                .bind(raw)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("UPDATE fill_queue SET status = 'decoded', attempts = attempts + 1, last_error = NULL WHERE signature = ?")
            .bind(&d.signature)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(inserted)
    }

    pub async fn mark(&self, signature: &str, status: &str, error: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE fill_queue SET status = ?, attempts = attempts + 1, last_error = ? WHERE signature = ?")
            .bind(status)
            .bind(error)
            .bind(signature)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Record a retryable error without giving up on the signature.
    pub async fn bump_attempt(&self, signature: &str, error: &str) -> Result<()> {
        sqlx::query("UPDATE fill_queue SET attempts = attempts + 1, last_error = ? WHERE signature = ?")
            .bind(error)
            .bind(signature)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Indexing counts, limited to fills at or after `since` (unix seconds) when given.
    pub async fn coverage(&self, since: Option<i64>) -> Result<Coverage> {
        let since_us = since.map(|s| s * 1_000_000);
        let r = sqlx::query(
            "SELECT count(*),
                    sum(status = 'decoded'), sum(status = 'pending'), sum(status = 'missing'), sum(status = 'failed'),
                    min(ts_us), max(ts_us)
             FROM fill_queue WHERE (?1 IS NULL OR ts_us >= ?1)",
        )
        .bind(since_us)
        .fetch_one(&self.pool)
        .await?;
        let api_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM api_fills WHERE (?1 IS NULL OR ts_us >= ?1)")
            .bind(since_us)
            .fetch_one(&self.pool)
            .await?;
        let fills: i64 = sqlx::query_scalar("SELECT count(*) FROM fills WHERE quote_spot = 0 AND (?1 IS NULL OR block_time >= ?1)")
            .bind(since)
            .fetch_one(&self.pool)
            .await?;
        Ok(Coverage {
            listed: r.get(0),
            decoded: r.get::<Option<i64>, _>(1).unwrap_or(0),
            pending: r.get::<Option<i64>, _>(2).unwrap_or(0),
            missing: r.get::<Option<i64>, _>(3).unwrap_or(0),
            failed: r.get::<Option<i64>, _>(4).unwrap_or(0),
            api_rows,
            fills,
            oldest_us: r.get(5),
            newest_us: r.get(6),
        })
    }

    /// Decoded fills with pair label and decimals, oldest first, optionally from `since` (unix seconds).
    pub async fn fills_for(&self, maker: Option<i64>, pair: Option<&str>, since: Option<i64>) -> Result<Vec<FillRow>> {
        let rows = sqlx::query(
            "SELECT f.signature, f.event_index, f.block_time, f.maker_id, p.label, f.maker_side,
                    f.base_atoms, f.quote_atoms, b.decimals, q.decimals
             FROM fills f
             JOIN pairs p ON p.base_id = f.base_spot AND p.quote_id = f.quote_spot
             JOIN spots b ON b.id = f.base_spot
             JOIN spots q ON q.id = f.quote_spot
             WHERE f.block_time IS NOT NULL
               AND f.quote_spot = 0
               AND (?1 IS NULL OR f.maker_id = ?1)
               AND (?2 IS NULL OR p.label = ?2)
               AND (?3 IS NULL OR f.block_time >= ?3)
             ORDER BY f.block_time, f.signature, f.event_index",
        )
        .bind(maker)
        .bind(pair)
        .bind(since)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| FillRow {
                signature: r.get(0),
                event_index: r.get(1),
                block_time: r.get(2),
                maker_id: r.get(3),
                pair: r.get(4),
                maker_side: r.get::<i64, _>(5) as i8,
                base_atoms: r.get::<i64, _>(6) as u64,
                quote_atoms: r.get::<i64, _>(7) as u64,
                base_decimals: r.get::<i64, _>(8) as u32,
                quote_decimals: r.get::<i64, _>(9) as u32,
            })
            .collect())
    }

    pub async fn price_windows(&self, symbol: &str) -> Result<Vec<(i64, i64)>> {
        let rows = sqlx::query("SELECT start_s, end_s FROM price_windows WHERE symbol = ?")
            .bind(symbol)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// Save one fetched window's per second prices and record the window, atomically.
    pub async fn save_prices(&self, symbol: &str, window: (i64, i64), points: &[(i64, f64)], trades: usize) -> Result<()> {
        let mut tx = self.write_tx().await?;
        for (ts, px) in points {
            sqlx::query("INSERT OR REPLACE INTO prices (symbol, ts, price) VALUES (?, ?, ?)")
                .bind(symbol)
                .bind(ts)
                .bind(px)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT OR REPLACE INTO price_windows (symbol, start_s, end_s, trades) VALUES (?, ?, ?, ?)")
            .bind(symbol)
            .bind(window.0)
            .bind(window.1)
            .bind(trades as i64)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn price_series(&self, symbol: &str, start: i64, end: i64) -> Result<Vec<(i64, f64)>> {
        let rows = sqlx::query("SELECT ts, price FROM prices WHERE symbol = ? AND ts BETWEEN ? AND ? ORDER BY ts")
            .bind(symbol)
            .bind(start)
            .bind(end)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.into_iter().map(|r| (r.get(0), r.get(1))).collect())
    }

    /// Decoded fills per pair: (pair, fills, notional in USDC).
    pub async fn fills_by_pair(&self, since: Option<i64>) -> Result<Vec<(String, i64, f64)>> {
        let rows = sqlx::query(
            "SELECT p.label, count(*), sum(f.quote_atoms) / 1e6
             FROM fills f JOIN pairs p ON p.base_id = f.base_spot AND p.quote_id = f.quote_spot
             WHERE f.quote_spot = 0 AND (?1 IS NULL OR f.block_time >= ?1)
             GROUP BY p.label ORDER BY count(*) DESC, p.label",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
    }

    /// Queue one live signature without moving the pair's listing cursor, so a
    /// later backfill still fills any gap before live mode started.
    /// Returns false when the signature was already known.
    pub async fn enqueue_live(&self, pair: &str, f: &FillEvent) -> Result<bool> {
        let r = sqlx::query("INSERT OR IGNORE INTO fill_queue (signature, pair, ts_us, slot) VALUES (?, ?, ?, ?)")
            .bind(&f.signature)
            .bind(pair)
            .bind(f.ts_micros() as i64)
            .bind(f.slot as i64)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() == 1)
    }

    /// The listed pair joining spots `a` and `b`, either way round: (base, quote, label).
    pub async fn pair_of(&self, a: u16, b: u16) -> Result<Option<(u16, u16, String)>> {
        let mut conn = self.pool.acquire().await?;
        Self::pair_of_in(&mut conn, a, b).await
    }

    async fn pair_of_in(conn: &mut sqlx::SqliteConnection, a: u16, b: u16) -> Result<Option<(u16, u16, String)>> {
        let row = sqlx::query(
            "SELECT base_id, quote_id, label FROM pairs
             WHERE (base_id = ?1 AND quote_id = ?2) OR (base_id = ?2 AND quote_id = ?1)",
        )
        .bind(a as i64)
        .bind(b as i64)
        .fetch_optional(&mut *conn)
        .await?;
        Ok(row.map(|r| (r.get::<i64, _>(0) as u16, r.get::<i64, _>(1) as u16, r.get(2))))
    }

    pub async fn upsert_makers(&self, makers: &[crate::makers::MakerAccount], now: i64) -> Result<()> {
        let mut tx = self.write_tx().await?;
        for m in makers {
            sqlx::query(
                "INSERT INTO makers (maker_id, account, admin, withdraw_authority, quoting_authorities, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT(maker_id) DO UPDATE SET account = excluded.account, admin = excluded.admin,
                    withdraw_authority = excluded.withdraw_authority,
                    quoting_authorities = excluded.quoting_authorities, updated_at = excluded.updated_at",
            )
            .bind(m.maker_id as i64)
            .bind(&m.account)
            .bind(&m.admin)
            .bind(&m.withdraw_authority)
            .bind(serde_json::to_string(&m.quoting_authorities)?)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn maker_accounts(&self) -> Result<Vec<crate::makers::MakerAccount>> {
        let rows = sqlx::query(
            "SELECT maker_id, account, admin, withdraw_authority, quoting_authorities FROM makers ORDER BY maker_id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| crate::makers::MakerAccount {
                maker_id: r.get::<i64, _>(0) as u16,
                account: r.get(1),
                admin: r.get(2),
                withdraw_authority: r.get(3),
                quoting_authorities: serde_json::from_str(&r.get::<String, _>(4)).unwrap_or_default(),
            })
            .collect())
    }

    /// Every pair label Flint lists, alphabetically.
    pub async fn pair_labels(&self) -> Result<Vec<String>> {
        Ok(sqlx::query_scalar("SELECT label FROM pairs ORDER BY label").fetch_all(&self.pool).await?)
    }

    /// Block time of the oldest decoded fill (unix seconds).
    pub async fn earliest_fill_ts(&self) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar("SELECT min(block_time) FROM fills WHERE quote_spot = 0").fetch_one(&self.pool).await?)
    }

    /// Block time of the newest decoded fill (unix seconds).
    pub async fn latest_fill_ts(&self) -> Result<Option<i64>> {
        Ok(sqlx::query_scalar("SELECT max(block_time) FROM fills WHERE quote_spot = 0").fetch_one(&self.pool).await?)
    }

    /// (maker_id, fills, notional in quote atoms) per maker.
    pub async fn maker_summary(&self, since: Option<i64>) -> Result<Vec<(i64, i64, i64)>> {
        let rows = sqlx::query(
            "SELECT maker_id, count(*), sum(quote_atoms) FROM fills
             WHERE quote_spot = 0 AND (?1 IS NULL OR block_time >= ?1)
             GROUP BY maker_id ORDER BY sum(quote_atoms) DESC, maker_id",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.into_iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
    }
}

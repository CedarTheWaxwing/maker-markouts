//! The published overview pools every maker: no maker identity in the JSON,
//! single maker pairs held back from the pair table with counts only, and the
//! headline and size buckets always covering every priced fill.

use flint_indexer::report::{coverage_json, overview, Delays};
use flint_indexer::store::Store;

async fn insert_fill(store: &Store, sig: &str, ts: i64, maker: i64, base_spot: i64, quote_usdc: i64) {
    sqlx::query(
        "INSERT INTO fills (signature, event_index, slot, block_time, maker_id, base_spot, quote_spot, maker_side,
                            base_atoms, quote_atoms, trade_idx)
         VALUES (?, 0, 1, ?, ?, ?, 0, 1, 1000000000, ?, 0)",
    )
    .bind(sig)
    .bind(ts)
    .bind(maker)
    .bind(base_spot)
    .bind(quote_usdc * 1_000_000)
    .execute(&store.pool)
    .await
    .unwrap();
}

/// Spots and pairs for WSOL/USDC (priced via SOLUSDC) and ORCA/USDC, plus one flat reference price for SOLUSDC:
/// every WSOL fill below is at 100 and the reference sits at 100.01, so each scores +1 bps.
async fn empty_venue() -> Store {
    let store = Store::open("sqlite::memory:").await.unwrap();
    for (id, name, decimals) in [(0, "USDC", 6), (2, "WSOL", 9), (7, "ORCA", 9)] {
        sqlx::query("INSERT INTO spots (id, name, mint, decimals) VALUES (?, ?, ?, ?)")
            .bind(id)
            .bind(name)
            .bind(format!("mint{id}"))
            .bind(decimals)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    for (base, label) in [(2, "WSOL/USDC"), (7, "ORCA/USDC")] {
        sqlx::query("INSERT INTO pairs (base_id, quote_id, label, fee_hbps) VALUES (?, 0, ?, 0)")
            .bind(base)
            .bind(label)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    let points: Vec<(i64, f64)> = (800..2_200).map(|t| (t, 100.01)).collect();
    store.save_prices("SOLUSDC", (800, 2_200), &points, points.len()).await.unwrap();
    // ORCA is priced through USDT: ORCAUSDT / USDCUSDT = 100.01 as well.
    store.save_prices("ORCAUSDT", (800, 2_200), &points, points.len()).await.unwrap();
    let usdt: Vec<(i64, f64)> = (800..2_200).map(|t| (t, 1.0)).collect();
    store.save_prices("USDCUSDT", (800, 2_200), &usdt, usdt.len()).await.unwrap();
    store
}

async fn fill_wsol(store: &Store, maker: i64, n: i64) {
    for i in 0..n {
        insert_fill(store, &format!("w{maker}-{i}"), 1_000 + i, maker, 2, 100).await;
    }
}

#[tokio::test]
async fn overview_pools_makers_and_holds_back_single_maker_pairs() {
    let store = empty_venue().await;
    // WSOL: three makers. ORCA: one maker, so it is held back.
    for maker in [1, 2, 3] {
        fill_wsol(&store, maker, 40).await;
    }
    for i in 0..10 {
        insert_fill(&store, &format!("o1-{i}"), 1_000 + i, 1, 7, 100).await;
    }

    let o = overview(&store, None, None).await.unwrap();
    let report = &o.markouts;
    assert_eq!((report.fills, report.makers, report.priced_fills), (130, 3, 130));

    assert_eq!(report.pairs.len(), 1);
    let wsol = &report.pairs[0];
    assert_eq!((wsol.pair.as_str(), wsol.makers, wsol.fills), ("WSOL/USDC", 3, 120));
    for s in &wsol.stats {
        assert!((s.bps.unwrap() - 1.0).abs() < 1e-6, "{s:?}");
    }

    // ORCA appears as a count and nothing else.
    assert_eq!(report.hidden.len(), 1);
    assert_eq!((report.hidden[0].pair.as_str(), report.hidden[0].fills), ("ORCA/USDC", 10));

    // Latest fills: shown pairs only, ORCA counted as left out.
    assert_eq!(o.fills.fills.len(), 50);
    assert!(o.fills.fills.iter().all(|f| f.pair == "WSOL/USDC"));
    assert_eq!(o.fills.left_out, 10);
}

#[tokio::test]
async fn two_makers_are_enough_for_a_pair() {
    let store = empty_venue().await;
    fill_wsol(&store, 1, 90).await;
    fill_wsol(&store, 2, 10).await;
    let report = overview(&store, None, None).await.unwrap().markouts;
    assert_eq!(report.pairs.len(), 1);
    assert_eq!(report.pairs[0].makers, 2);
    assert!(report.hidden.is_empty());
}

#[tokio::test]
async fn headline_and_size_buckets_show_even_when_every_pair_has_one_maker() {
    let store = empty_venue().await;
    fill_wsol(&store, 1, 40).await;
    let o = overview(&store, None, None).await.unwrap();
    let report = &o.markouts;

    // No pair row, one held back pair.
    assert!(report.pairs.is_empty());
    assert_eq!((report.hidden[0].pair.as_str(), report.hidden[0].fills), ("WSOL/USDC", 40));
    // The combined headline and the size buckets still cover its fills.
    assert_eq!(report.priced_fills, 40);
    for s in &report.overall {
        assert!((s.bps.unwrap() - 1.0).abs() < 1e-6, "{s:?}");
        assert_eq!(s.fills, 40);
    }
    let sized: Vec<_> = report.by_size.iter().filter(|b| b.fills > 0).collect();
    assert_eq!(sized.len(), 1);
    assert_eq!((sized[0].label.as_str(), sized[0].fills), ("$100 to $1k", 40));
    // The per fill table still leaves the held back pair out.
    assert!(o.fills.fills.is_empty());
    assert_eq!(o.fills.left_out, 40);
}

#[tokio::test]
async fn overview_json_has_no_maker_identity() {
    let store = empty_venue().await;
    for maker in [1, 2, 3] {
        fill_wsol(&store, maker, 5).await;
    }
    let json = serde_json::to_string(&overview(&store, None, None).await.unwrap()).unwrap();
    assert!(!json.contains("maker_id"), "{json}");
    // Counts of makers are allowed; nothing else about them is.
    assert!(json.contains(r#""makers":3"#));
}

// Delays in these tests: the venue cutoff sits at t = 1,800 and the pair cutoff
// at t = 1,500. Fills at 1,000 to 1,499 are old enough for both, fills at 1,500
// to 1,799 only for the venue delay, fills at 1,800 or later for neither.
const DELAYS: Delays = Delays { venue_cutoff: 1_800, pair_cutoff: 1_500 };

/// `n` fills for `maker` on a pair (`base`: 2 is WSOL, 7 is ORCA) from time `from`.
async fn fills_at(store: &Store, base: i64, maker: i64, from: i64, n: i64) {
    for i in 0..n {
        insert_fill(store, &format!("b{base}-m{maker}-t{}", from + i), from + i, maker, base, 100).await;
    }
}

#[tokio::test]
async fn venue_cutoff_leaves_out_the_last_hour_everywhere() {
    let store = empty_venue().await;
    // WSOL has 3 makers, so it runs on the venue delay.
    for maker in [1, 2, 3] {
        fills_at(&store, 2, maker, 1_790, 20).await; // 1,790 to 1,809: 10 before the venue cutoff, 10 after
    }
    let o = overview(&store, None, Some(DELAYS)).await.unwrap();
    let r = &o.markouts;
    assert_eq!((r.fills, r.priced_fills), (30, 30));
    assert_eq!(r.last_ts, Some(1_799));
    assert_eq!(r.overall[0].fills, 30);
    assert_eq!((r.venue_through, r.pair_through), (Some(1_800), Some(1_500)));
    let wsol = &r.pairs[0];
    assert_eq!((wsol.fills, wsol.through, wsol.pair_delay), (30, Some(1_800), false));
    assert!(o.fills.fills.iter().all(|f| f.ts < 1_800));
    assert_eq!(o.fills.fills.len(), 30);
}

#[tokio::test]
async fn pairs_with_two_makers_wait_for_the_pair_delay_in_every_figure() {
    let store = empty_venue().await;
    // WSOL: 3 makers, venue delay. ORCA: 2 makers, pair delay.
    for maker in [1, 2, 3] {
        fills_at(&store, 2, maker, 1_400, 300).await; // 1,400 to 1,699
    }
    for maker in [1, 2] {
        fills_at(&store, 7, maker, 1_400, 300).await;
    }
    let o = overview(&store, None, Some(DELAYS)).await.unwrap();
    let r = &o.markouts;

    let wsol = r.pairs.iter().find(|p| p.pair == "WSOL/USDC").unwrap();
    let orca = r.pairs.iter().find(|p| p.pair == "ORCA/USDC").unwrap();
    assert_eq!((wsol.fills, wsol.through, wsol.pair_delay), (900, Some(1_800), false));
    // ORCA keeps only fills before the pair cutoff: 100 per maker.
    assert_eq!((orca.fills, orca.makers, orca.through, orca.pair_delay), (200, 2, Some(1_500), true));

    // The pooled figures leave out the same ORCA fills, so subtracting WSOL
    // from them gives ORCA on the pair delay and nothing newer.
    assert_eq!(r.fills, 1_100);
    assert_eq!(r.priced_fills, 1_100);
    assert_eq!(r.overall[0].fills, 1_100);
    assert_eq!(r.by_size.iter().map(|b| b.fills).sum::<usize>(), 1_100);
    assert!(o.fills.fills.iter().filter(|f| f.pair == "ORCA/USDC").all(|f| f.ts < 1_500));

    let c = coverage_json(&store, None, Some(DELAYS)).await.unwrap();
    assert_eq!(c["indexing"]["fills"], 1_100);
    let orca_count = c["pairs"].as_array().unwrap().iter().find(|p| p["pair"] == "ORCA/USDC").unwrap()["fills"].clone();
    assert_eq!(orca_count, 200);
}

#[tokio::test]
async fn a_pair_moves_to_the_venue_delay_when_a_third_maker_trades_it() {
    let store = empty_venue().await;
    for maker in [1, 2] {
        fills_at(&store, 2, maker, 1_400, 300).await;
    }
    let before = overview(&store, None, Some(DELAYS)).await.unwrap().markouts;
    assert_eq!((before.pairs[0].makers, before.pairs[0].fills, before.pairs[0].pair_delay), (2, 200, true));
    assert_eq!(before.pairs[0].through, Some(1_500));

    // A third maker trades the pair inside the last 24 hours.
    fills_at(&store, 2, 3, 1_600, 10).await;
    let after = overview(&store, None, Some(DELAYS)).await.unwrap().markouts;
    let wsol = &after.pairs[0];
    assert_eq!((wsol.makers, wsol.fills, wsol.pair_delay), (3, 610, false));
    assert_eq!(wsol.through, Some(1_800));
}

#[tokio::test]
async fn a_second_maker_seen_only_inside_the_pair_delay_does_not_list_the_pair() {
    let store = empty_venue().await;
    fills_at(&store, 2, 1, 1_000, 40).await;
    // Maker 2's only fill is newer than the pair cutoff, so it is not published yet.
    fills_at(&store, 2, 2, 1_600, 1).await;
    let r = overview(&store, None, Some(DELAYS)).await.unwrap().markouts;
    assert!(r.pairs.is_empty());
    assert_eq!((r.hidden[0].pair.as_str(), r.hidden[0].fills), ("WSOL/USDC", 40));
    assert_eq!(r.makers, 1);
}

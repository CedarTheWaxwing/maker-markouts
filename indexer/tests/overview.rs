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

// Headline naming, peg references, small size buckets and the date window.

/// `n` fills for `maker` on `base` from time 1,000, each for 1 base unit at `quote_usdc` (whole USDC per unit,
/// in millionths so stablecoin prices like 1.0001 fit).
async fn fills_priced(store: &Store, base: i64, maker: i64, n: i64, base_atoms: i64, quote_micro: i64) {
    for i in 0..n {
        sqlx::query(
            "INSERT INTO fills (signature, event_index, slot, block_time, maker_id, base_spot, quote_spot, maker_side,
                                base_atoms, quote_atoms, trade_idx)
             VALUES (?, 0, 1, ?, ?, ?, 0, 1, ?, ?, 0)",
        )
        .bind(format!("p{base}-m{maker}-{i}"))
        .bind(1_000 + i)
        .bind(maker)
        .bind(base)
        .bind(base_atoms)
        .bind(quote_micro)
        .execute(&store.pool)
        .await
        .unwrap();
    }
}

/// Adds USDT/USDC (priced as 1 / USDCUSDT) to the venue.
async fn add_usdt_pair(store: &Store) {
    sqlx::query("INSERT INTO spots (id, name, mint, decimals) VALUES (3, 'USDT', 'mint3', 6)").execute(&store.pool).await.unwrap();
    sqlx::query("INSERT INTO pairs (base_id, quote_id, label, fee_hbps) VALUES (3, 0, 'USDT/USDC', 0)").execute(&store.pool).await.unwrap();
}

#[tokio::test]
async fn headline_never_names_a_two_maker_pair_or_a_thin_three_maker_pair() {
    let store = empty_venue().await;
    // WSOL: 2 makers, 63 fills at 101 against a 100.01 reference, so under water at every horizon.
    fills_priced(&store, 2, 1, 40, 1_000_000_000, 101_000_000).await;
    fills_priced(&store, 2, 2, 23, 1_000_000_000, 101_000_000).await;
    // ORCA: 3 makers but 29 fills, also under water.
    for (maker, n) in [(1, 10), (2, 10), (3, 9)] {
        fills_priced(&store, 7, maker, n, 1_000_000_000, 101_000_000).await;
    }
    let r = overview(&store, None, None).await.unwrap().markouts;
    let wsol = r.pairs.iter().find(|p| p.pair == "WSOL/USDC").unwrap();
    let orca = r.pairs.iter().find(|p| p.pair == "ORCA/USDC").unwrap();
    assert!(wsol.stats.iter().all(|s| s.bps.unwrap() < 0.0));
    assert!(orca.stats.iter().all(|s| s.bps.unwrap() < 0.0));
    assert_eq!((wsol.makers, wsol.fills, wsol.nameable), (2, 63, false));
    assert_eq!((orca.makers, orca.fills, orca.nameable), (3, 29, false));
    assert!(r.underwater.is_empty(), "{:?}", r.underwater);

    // One more ORCA fill: 3 makers and 30 fills, so the headline may name it.
    fills_priced(&store, 7, 4, 1, 1_000_000_000, 101_000_000).await;
    let r = overview(&store, None, None).await.unwrap().markouts;
    assert_eq!(r.underwater, vec!["ORCA/USDC".to_string()]);
}

/// Adds a 6 decimal spot and its USDC pair (`id`, `name`), e.g. USD1/USDC or EURC/USDC.
async fn add_pair(store: &Store, id: i64, name: &str) {
    sqlx::query("INSERT INTO spots (id, name, mint, decimals) VALUES (?, ?, ?, 6)")
        .bind(id)
        .bind(name)
        .bind(format!("mint{id}"))
        .execute(&store.pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO pairs (base_id, quote_id, label, fee_hbps) VALUES (?, 0, ?, 0)")
        .bind(id)
        .bind(format!("{name}/USDC"))
        .execute(&store.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn usdt_reference_is_one_over_usdcusdt_and_moves_with_it() {
    let store = Store::open("sqlite::memory:").await.unwrap();
    sqlx::query("INSERT INTO spots (id, name, mint, decimals) VALUES (0, 'USDC', 'mint0', 6)").execute(&store.pool).await.unwrap();
    add_usdt_pair(&store).await;
    // USDC costs 1.0010 USDT until t = 1,029, then 1.0000: USDT in USDC rises from 1/1.0010 to 1.0.
    let points: Vec<(i64, f64)> = (800..2_200).map(|t| (t, if t < 1_030 { 1.0010 } else { 1.0 })).collect();
    store.save_prices("USDCUSDT", (800, 2_200), &points, points.len()).await.unwrap();
    // Makers buy USDT at 0.9990 USDC (1 USDT for 999,000 micro USDC), at t = 1,000 to 1,019.
    for maker in [1, 2, 3] {
        fills_priced(&store, 3, maker, 20, 1_000_000, 999_000).await;
    }
    let r = overview(&store, None, None).await.unwrap().markouts;
    let usdt = r.pairs.iter().find(|p| p.pair == "USDT/USDC").unwrap();
    assert_eq!(usdt.source, "binance:1/USDCUSDT");
    let at = |h: i64| usdt.stats.iter().find(|s| s.horizon_s == h).unwrap();
    // At the fill (and 5s later) the reference is 1/1.0010; 5 minutes later every fill sees 1.0.
    let early = (1.0 / 1.0010 - 0.999) / 0.999 * 1e4;
    let late = (1.0 - 0.999) / 0.999 * 1e4;
    assert!((at(0).bps.unwrap() - early).abs() < 1e-6, "{:?}", at(0));
    assert!((at(300).bps.unwrap() - late).abs() < 1e-6, "{:?}", at(300));
    assert!(at(300).bps.unwrap() > at(0).bps.unwrap() + 9.0, "the reference varies with time");
    assert_eq!(at(0).skipped, 0);
    assert_eq!(r.priced_fills, 60);
}

#[tokio::test]
async fn stablecoin_pairs_never_feed_the_headline_curve_or_size_table() {
    let store = empty_venue().await;
    add_pair(&store, 4, "USD1").await;
    add_pair(&store, 5, "PYUSD").await;
    // WSOL: 3 makers, 40 fills each at 101 against 100.01: under water, so the headline may name it.
    for maker in [1, 2, 3] {
        fills_priced(&store, 2, maker, 40, 1_000_000_000, 101_000_000).await;
    }
    // USD1: 3 makers, 50 fills each, 1,000 USD1 for 999.80 USDC: 2 bps under $1. Larger than WSOL by far.
    for maker in [1, 2, 3] {
        fills_priced(&store, 4, maker, 50, 1_000_000_000, 999_800_000).await;
    }
    // PYUSD: one maker, so held back with a count.
    fills_priced(&store, 5, 1, 5, 1_000_000_000, 1_000_000_000).await;

    let o = overview(&store, None, None).await.unwrap();
    let r = &o.markouts;
    // Headline, curve, summary and size table cover WSOL only.
    assert_eq!(r.priced_fills, 120);
    assert!((r.notional - 12_120.0).abs() < 1e-6, "{}", r.notional);
    assert!(r.overall.iter().all(|s| s.fills == 120));
    assert_eq!(r.by_size.iter().map(|b| b.fills).sum::<usize>(), 120);
    assert_eq!(r.underwater, vec!["WSOL/USDC".to_string()]);
    assert!(r.pairs.iter().all(|p| p.pair == "WSOL/USDC"));
    // USD1 gets its own row: no markouts, only the spread to $1.
    assert_eq!(r.stablecoins.len(), 1);
    let usd1 = &r.stablecoins[0];
    assert_eq!((usd1.pair.as_str(), usd1.makers, usd1.fills), ("USD1/USDC", 3, 150));
    assert!((usd1.spread_to_one_bps.unwrap() + 2.0).abs() < 1e-6, "{usd1:?}");
    assert!(r.hidden.iter().any(|h| h.pair == "PYUSD/USDC" && h.fills == 5));
    assert!(r.unpriced.is_empty());
    // Latest fills carry markouts, so stablecoin fills stay out of it and are counted as left out.
    assert!(o.fills.fills.iter().all(|f| f.pair == "WSOL/USDC"));
    assert_eq!(o.fills.left_out, 155);
}

#[tokio::test]
async fn stablecoin_pairs_follow_the_same_listing_and_delay_rules() {
    let store = empty_venue().await;
    add_pair(&store, 4, "USD1").await;
    // Two makers: listed, on the pair delay.
    for maker in [1, 2] {
        fills_at_base(&store, 4, maker, 1_400, 300).await;
    }
    let r = overview(&store, None, Some(DELAYS)).await.unwrap().markouts;
    let usd1 = &r.stablecoins[0];
    assert_eq!((usd1.pair.as_str(), usd1.makers, usd1.pair_delay, usd1.through), ("USD1/USDC", 2, true, Some(1_500)));
    assert_eq!(usd1.fills, 200);

    // One maker: held back with a count only.
    let store = empty_venue().await;
    add_pair(&store, 4, "USD1").await;
    fills_at_base(&store, 4, 1, 1_000, 40).await;
    let r = overview(&store, None, None).await.unwrap().markouts;
    assert!(r.stablecoins.is_empty());
    assert_eq!((r.hidden[0].pair.as_str(), r.hidden[0].fills), ("USD1/USDC", 40));
}

#[tokio::test]
async fn eurc_joins_eurusdt_and_usdcusdt_at_each_second() {
    let store = Store::open("sqlite::memory:").await.unwrap();
    sqlx::query("INSERT INTO spots (id, name, mint, decimals) VALUES (0, 'USDC', 'mint0', 6)").execute(&store.pool).await.unwrap();
    add_pair(&store, 6, "EURC").await;
    // EURUSDT trades every 3 seconds, USDCUSDT every 7, on different seconds; both inside the 60s rule.
    let eur: Vec<(i64, f64)> = (800..2_200).step_by(3).map(|t| (t, 1.0820)).collect();
    let usdc: Vec<(i64, f64)> = (801..2_200).step_by(7).map(|t| (t, 1.0012)).collect();
    store.save_prices("EURUSDT", (800, 2_200), &eur, eur.len()).await.unwrap();
    store.save_prices("USDCUSDT", (800, 2_200), &usdc, usdc.len()).await.unwrap();
    // Makers buy EURC at 1.0800 USDC.
    for maker in [1, 2, 3] {
        fills_priced(&store, 6, maker, 20, 1_000_000, 1_080_000).await;
    }
    let r = overview(&store, None, None).await.unwrap().markouts;
    let eurc = r.pairs.iter().find(|p| p.pair == "EURC/USDC").unwrap();
    assert_eq!(eurc.source, "binance:EURUSDT/USDCUSDT");
    let expected = (1.0820 / 1.0012 - 1.08) / 1.08 * 1e4;
    for s in &eurc.stats {
        assert_eq!((s.fills, s.skipped), (60, 0), "{s:?}");
        assert!((s.bps.unwrap() - expected).abs() < 1e-6, "{s:?}");
    }

    // With no EURUSDT history at all (never fetched), every horizon is skipped: the n/a on the live page.
    let store = Store::open("sqlite::memory:").await.unwrap();
    sqlx::query("INSERT INTO spots (id, name, mint, decimals) VALUES (0, 'USDC', 'mint0', 6)").execute(&store.pool).await.unwrap();
    add_pair(&store, 6, "EURC").await;
    store.save_prices("USDCUSDT", (800, 2_200), &usdc, usdc.len()).await.unwrap();
    for maker in [1, 2, 3] {
        fills_priced(&store, 6, maker, 20, 1_000_000, 1_080_000).await;
    }
    let r = overview(&store, None, None).await.unwrap().markouts;
    assert!(r.pairs[0].stats.iter().all(|s| s.bps.is_none() && s.skipped == 60));
}

#[tokio::test]
async fn latest_fills_show_the_newest_fills_each_pair_delay_allows() {
    let store = empty_venue().await;
    // WSOL: 3 makers, venue delay, newest fills at 1,790 to 1,799 (and some after the cutoff).
    for maker in [1, 2, 3] {
        fills_at(&store, 2, maker, 1_790, 15).await; // 1,790 to 1,804
    }
    // ORCA: 2 makers, pair delay, fills at 1,460 to 1,559.
    for maker in [1, 2] {
        fills_at(&store, 7, maker, 1_460, 100).await;
    }
    let f = overview(&store, None, Some(DELAYS)).await.unwrap().fills;
    // Newest first, and the newest fill is the last one before the venue cutoff.
    assert!(f.fills.windows(2).all(|w| w[0].ts >= w[1].ts));
    assert_eq!(f.fills[0].ts, 1_799);
    assert_eq!(f.fills.len(), 50);
    let wsol: Vec<i64> = f.fills.iter().filter(|x| x.pair == "WSOL/USDC").map(|x| x.ts).collect();
    let orca: Vec<i64> = f.fills.iter().filter(|x| x.pair == "ORCA/USDC").map(|x| x.ts).collect();
    // All 30 WSOL fills before 1,800, then ORCA from 1,499 down: nothing newer than the pair cutoff.
    assert_eq!(wsol.len(), 30);
    assert!(wsol.iter().all(|&t| (1_790..1_800).contains(&t)));
    assert_eq!(orca.len(), 20);
    assert_eq!(orca[0], 1_499);
    assert!(orca.iter().all(|&t| t < 1_500));
}

/// Like `fills_at`, for a 6 decimal base at 1.0 USDC per unit.
async fn fills_at_base(store: &Store, base: i64, maker: i64, from: i64, n: i64) {
    for i in 0..n {
        sqlx::query(
            "INSERT INTO fills (signature, event_index, slot, block_time, maker_id, base_spot, quote_spot, maker_side,
                                base_atoms, quote_atoms, trade_idx)
             VALUES (?, 0, 1, ?, ?, ?, 0, 1, 100000000, 100000000, 0)",
        )
        .bind(format!("s{base}-m{maker}-t{}", from + i))
        .bind(from + i)
        .bind(maker)
        .bind(base)
        .execute(&store.pool)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn size_buckets_under_thirty_fills_are_hidden_and_counted() {
    let store = empty_venue().await;
    for maker in [1, 2, 3] {
        fill_wsol(&store, maker, 15).await; // 45 fills of $100: "$100 to $1k"
    }
    // 12 fills of $50 ("$10 to $100") and 3 of $2,000 ("$1k and up").
    fills_priced(&store, 2, 4, 12, 500_000_000, 50_000_000).await;
    fills_priced(&store, 2, 5, 3, 20_000_000_000, 2_000_000_000).await;
    let r = overview(&store, None, None).await.unwrap().markouts;
    let shown: Vec<(&str, usize)> = r.by_size.iter().map(|b| (b.label.as_str(), b.fills)).collect();
    assert_eq!(shown, vec![("$100 to $1k", 45)]);
    assert_eq!(r.size_buckets_hidden, 2);
    // The pooled curve still covers every priced fill.
    assert_eq!(r.overall[0].fills, 60);
}

#[tokio::test]
async fn one_date_window_covers_collection_decoding_and_priced_fills() {
    let store = empty_venue().await;
    for (sig, ts) in [("q-old", 900), ("q-a", 960), ("q-b", 1_000)] {
        sqlx::query("INSERT INTO fill_queue (signature, pair, ts_us, slot, status) VALUES (?, 'WSOL/USDC', ?, 1, 'decoded')")
            .bind(sig)
            .bind(ts * 1_000_000)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    for maker in [1, 2, 3] {
        fill_wsol(&store, maker, 10).await; // 1,000 to 1,009
    }
    insert_fill(&store, "before-window", 920, 1, 2, 100).await;

    let since = Some(950);
    let c = coverage_json(&store, since, Some(DELAYS)).await.unwrap();
    // The window starts at the oldest swap listed after `since`, and ends at the venue cutoff.
    assert_eq!(c["window"], serde_json::json!({ "start": 960, "end": 1_800 }));
    // Decode coverage counts the same window: the swap at 900 is outside it.
    assert_eq!(c["indexing"]["listed"], 2);
    assert_eq!(c["indexing"]["oldest_us"], 960_000_000);
    // Priced figures sit inside it too: the fill at 920 is left out.
    let r = overview(&store, since, Some(DELAYS)).await.unwrap().markouts;
    assert_eq!(r.priced_fills, 30);
    assert!(r.first_ts.unwrap() >= 960);

    // All history: the window starts at the oldest of the listed swaps and fills.
    let c = coverage_json(&store, None, None).await.unwrap();
    assert_eq!(c["window"], serde_json::json!({ "start": 900, "end": 1_009 }));
}

#[tokio::test]
async fn coverage_reports_the_newest_decoded_fill_and_whether_decoding_is_behind() {
    let store = empty_venue().await;
    for (sig, ts, status) in [("a", 1_000, "decoded"), ("b", 1_500, "decoded"), ("c", 1_700, "pending"), ("d", 1_900, "decoded")] {
        sqlx::query("INSERT INTO fill_queue (signature, pair, ts_us, slot, status) VALUES (?, 'WSOL/USDC', ?, 1, ?)")
            .bind(sig)
            .bind(ts * 1_000_000)
            .bind(status)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    // Venue cutoff 1,800: the swap at 1,900 is after it, so the newest decoded one is 1,500. 300s behind: fine.
    let c = coverage_json(&store, None, Some(DELAYS)).await.unwrap();
    assert_eq!((c["newest_decoded"].as_i64(), c["decoding_behind"].as_bool()), (Some(1_500), Some(false)));
    // A cutoff more than 2 hours after the newest decoded swap: behind.
    let late = Delays { venue_cutoff: 1_900 + 7_201, pair_cutoff: 1_500 };
    let c = coverage_json(&store, None, Some(late)).await.unwrap();
    assert_eq!((c["newest_decoded"].as_i64(), c["decoding_behind"].as_bool()), (Some(1_900), Some(true)));
}

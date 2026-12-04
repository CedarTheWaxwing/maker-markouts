//! The published overview pools every maker: no maker identity in the JSON,
//! single maker pairs held back from the pair table with counts only, and the
//! headline and size buckets always covering every priced fill.

use flint_indexer::report::overview;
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

    let o = overview(&store, None).await.unwrap();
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
    let report = overview(&store, None).await.unwrap().markouts;
    assert_eq!(report.pairs.len(), 1);
    assert_eq!(report.pairs[0].makers, 2);
    assert!(report.hidden.is_empty());
}

#[tokio::test]
async fn headline_and_size_buckets_show_even_when_every_pair_has_one_maker() {
    let store = empty_venue().await;
    fill_wsol(&store, 1, 40).await;
    let o = overview(&store, None).await.unwrap();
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
    let json = serde_json::to_string(&overview(&store, None).await.unwrap()).unwrap();
    assert!(!json.contains("maker_id"), "{json}");
    // Counts of makers are allowed; nothing else about them is.
    assert!(json.contains(r#""makers":3"#));
}

//! The published overview pools every maker: no maker identity in the JSON,
//! thin pairs held back with counts only, and the rest scored as one venue.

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

async fn venue_store() -> Store {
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
    // WSOL: three makers, 40 fills each at 100 USDC, price 100. The reference sits at 100.01: +1 bps for every fill.
    for maker in [1, 2, 3] {
        for i in 0..40 {
            insert_fill(&store, &format!("w{maker}-{i}"), 1_000 + i, maker, 2, 100).await;
        }
    }
    // ORCA: two makers only, so it must be held back.
    for maker in [1, 2] {
        for i in 0..10 {
            insert_fill(&store, &format!("o{maker}-{i}"), 1_000 + i, maker, 7, 100).await;
        }
    }
    let points: Vec<(i64, f64)> = (800..2_200).map(|t| (t, 100.01)).collect();
    store.save_prices("SOLUSDC", (800, 2_200), &points, points.len()).await.unwrap();
    store
}

#[tokio::test]
async fn overview_pools_makers_and_holds_back_thin_pairs() {
    let store = venue_store().await;
    let o = overview(&store, None).await.unwrap();
    let report = &o.markouts;

    assert_eq!((report.fills, report.makers, report.shown_fills), (140, 3, 120));
    assert_eq!(report.pairs.len(), 1);
    let wsol = &report.pairs[0];
    assert_eq!((wsol.pair.as_str(), wsol.makers, wsol.fills), ("WSOL/USDC", 3, 120));
    for s in &report.overall {
        assert!((s.bps.unwrap() - 1.0).abs() < 1e-6, "{s:?}");
        assert_eq!(s.fills, 120);
    }
    // All fills are $100, so only that size bucket has figures.
    let sized: Vec<_> = report.by_size.iter().filter(|b| b.fills > 0).collect();
    assert_eq!(sized.len(), 1);
    assert_eq!(sized[0].label, "$100 to $1k");

    // ORCA appears as a count and nothing else.
    assert_eq!(report.hidden.len(), 1);
    assert_eq!((report.hidden[0].kind, report.hidden[0].label.as_str(), report.hidden[0].fills), ("pair", "ORCA/USDC", 20));
    assert!(report.pairs.iter().all(|p| p.pair != "ORCA/USDC"));

    // Latest fills: shown pairs only, ORCA counted as left out.
    assert_eq!(o.fills.fills.len(), 50);
    assert!(o.fills.fills.iter().all(|f| f.pair == "WSOL/USDC"));
    assert_eq!(o.fills.left_out, 20);
}

#[tokio::test]
async fn overview_json_has_no_maker_identity() {
    let store = venue_store().await;
    let json = serde_json::to_string(&overview(&store, None).await.unwrap()).unwrap();
    assert!(!json.contains("maker_id"), "{json}");
    // Counts of makers are allowed; nothing else about them is.
    assert!(json.contains(r#""makers":3"#));
}

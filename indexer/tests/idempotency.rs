//! Reruns must never double count: saving the same decoded transactions or
//! listing the same API page twice leaves every table unchanged.

use flint_indexer::decode::{decode_transaction, parse_rpc_json};
use flint_indexer::flint_api::{Decimal, FillEvent, Timestamp};
use flint_indexer::store::Store;

const FIXTURES: &[&str] = &["single_spot2_takerbuy", "multi_spot2_takersell", "multi_spot5_takerbuy", "cross_popcat_wsol"];

async fn memory_store() -> Store {
    let store = Store::open("sqlite::memory:").await.unwrap();
    // Fills are stored against Flint's pair list, so the pairs must be known.
    for (base, quote, label) in [(2, 0, "WSOL/USDC"), (5, 0, "CBBTC/USDC"), (19, 2, "POPCAT/WSOL")] {
        sqlx::query("INSERT INTO pairs (base_id, quote_id, label, fee_hbps) VALUES (?, ?, ?, 0)")
            .bind(base)
            .bind(quote)
            .bind(label)
            .execute(&store.pool)
            .await
            .unwrap();
    }
    store
}

async fn count(store: &Store, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}")).fetch_one(&store.pool).await.unwrap()
}

fn fixture(name: &str) -> (flint_indexer::decode::DecodedTx, String) {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let json = std::fs::read_to_string(path).unwrap();
    (decode_transaction(&parse_rpc_json(&json).unwrap()).unwrap(), json)
}

fn api_fill(sig: &str, ts: u64) -> FillEvent {
    FillEvent {
        pair: None,
        side: 1,
        price: Some(Decimal { value: "69.0".into() }),
        size: Some(Decimal { value: "1.0".into() }),
        slot: 1,
        ts: Some(Timestamp { micros: ts }),
        signature: sig.into(),
    }
}

#[tokio::test]
async fn saving_twice_adds_nothing() {
    let store = memory_store().await;
    let mut expected_fills = 0;
    for name in FIXTURES {
        let (d, raw) = fixture(name);
        expected_fills += d.fills.len();
        store.save_decoded(&d, Some(&raw)).await.unwrap();
    }
    let first = (count(&store, "fills").await, count(&store, "swaps").await, count(&store, "raw_txs").await);
    assert_eq!(first.0 as usize, expected_fills);

    for name in FIXTURES {
        let (d, raw) = fixture(name);
        assert_eq!(store.save_decoded(&d, Some(&raw)).await.unwrap(), 0, "{name}");
    }
    let second = (count(&store, "fills").await, count(&store, "swaps").await, count(&store, "raw_txs").await);
    assert_eq!(first, second);
}

#[tokio::test]
async fn cross_pair_fill_is_stored_on_its_own_pair() {
    let store = memory_store().await;
    let (d, raw) = fixture("cross_popcat_wsol");
    store.save_decoded(&d, Some(&raw)).await.unwrap();
    let row: (i64, i64, i64, i64, i64) =
        sqlx::query_as("SELECT base_spot, quote_spot, maker_side, base_atoms, quote_atoms FROM fills")
            .fetch_one(&store.pool)
            .await
            .unwrap();
    assert_eq!(row, (19, 2, -1, 62_847_953_771, 23_862_819), "POPCAT/WSOL, maker sold POPCAT");
    // Reports cover USDC pairs only, so this fill stays out of them.
    assert!(store.fills_for(None, None, None).await.unwrap().is_empty());
}

#[tokio::test]
async fn listing_twice_adds_nothing_and_widens_cursor() {
    let store = memory_store().await;
    let page = vec![api_fill("sigA", 300), api_fill("sigA", 300), api_fill("sigB", 200), api_fill("sigC", 100)];
    assert_eq!(store.enqueue_page("WSOL/USDC", &page).await.unwrap(), 3);
    assert_eq!(store.enqueue_page("WSOL/USDC", &page).await.unwrap(), 0);
    assert_eq!(count(&store, "fill_queue").await, 3);
    assert_eq!(count(&store, "api_fills").await, 4);

    store.enqueue_page("WSOL/USDC", &[api_fill("sigD", 50), api_fill("sigE", 400)]).await.unwrap();
    let c = store.cursor("WSOL/USDC").await.unwrap().unwrap();
    assert_eq!((c.oldest_us, c.newest_us), (50, 400));
}

#[tokio::test]
async fn queue_runs_oldest_first_so_the_visible_window_fills_before_newer_swaps() {
    let store = memory_store().await;
    // Times in microseconds; the snapshot cutoff sits at 1,000. Listed newest first, as Flint's API returns them.
    let page = vec![
        api_fill("newer_b", 2_000),
        api_fill("newer_a", 1_500),
        api_fill("visible_c", 900),
        api_fill("visible_b", 500),
        api_fill("visible_a", 100),
    ];
    store.enqueue_page("WSOL/USDC", &page).await.unwrap();

    // A run too small for everything takes only swaps inside the visible window, oldest to newest.
    assert_eq!(store.pending(3, 5).await.unwrap(), vec!["visible_a", "visible_b", "visible_c"]);
    // Then the swaps newer than the cutoff, still oldest first.
    assert_eq!(
        store.pending(10, 5).await.unwrap(),
        vec!["visible_a", "visible_b", "visible_c", "newer_a", "newer_b"]
    );
}

#[tokio::test]
async fn decoded_signatures_leave_the_queue() {
    let store = memory_store().await;
    let (d, raw) = fixture("single_spot2_takerbuy");
    store.enqueue_page("WSOL/USDC", &[api_fill(&d.signature, 10), api_fill("other", 5)]).await.unwrap();
    assert_eq!(store.pending(10, 5).await.unwrap().len(), 2);
    store.save_decoded(&d, Some(&raw)).await.unwrap();
    assert_eq!(store.pending(10, 5).await.unwrap(), vec!["other".to_string()]);
}

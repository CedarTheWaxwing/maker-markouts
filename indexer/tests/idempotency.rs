//! Reruns must never double count: saving the same decoded transactions or
//! listing the same API page twice leaves every table unchanged.

use flint_indexer::decode::{decode_transaction, parse_rpc_json};
use flint_indexer::flint_api::{Decimal, FillEvent, Timestamp};
use flint_indexer::store::Store;

const FIXTURES: &[&str] = &["single_spot2_takerbuy", "multi_spot2_takersell", "multi_spot5_takerbuy"];

async fn memory_store() -> Store {
    Store::open("sqlite::memory:").await.unwrap()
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
async fn decoded_signatures_leave_the_queue() {
    let store = memory_store().await;
    let (d, raw) = fixture("single_spot2_takerbuy");
    store.enqueue_page("WSOL/USDC", &[api_fill(&d.signature, 10), api_fill("other", 5)]).await.unwrap();
    assert_eq!(store.pending(10, 5).await.unwrap().len(), 2);
    store.save_decoded(&d, Some(&raw)).await.unwrap();
    assert_eq!(store.pending(10, 5).await.unwrap(), vec!["other".to_string()]);
}

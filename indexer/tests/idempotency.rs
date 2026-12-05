//! Reruns must never double count: saving the same decoded transactions or
//! listing the same API page twice leaves every table unchanged.

use flint_indexer::decode::{decode_transaction, parse_rpc_json};
use flint_indexer::flint_api::{Decimal, FillEvent, Timestamp};
use flint_indexer::export::{window_start, DEFAULT_WINDOW_DAYS};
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

/// Queue times in microseconds. "old_*" were queued before the decode cursor
/// was made, so they are backlog; "new_*" arrive after it.
async fn queue_with_cursor(store: &Store) {
    store
        .enqueue_page("WSOL/USDC", &[api_fill("old_c", 300), api_fill("old_b", 200), api_fill("old_a", 100), api_fill("too_old", 10)])
        .await
        .unwrap();
    store.init_decode_cursor().await.unwrap();
    store.enqueue_page("WSOL/USDC", &[api_fill("new_c", 600), api_fill("new_b", 500), api_fill("new_a", 400)]).await.unwrap();
}

#[tokio::test]
async fn new_swaps_are_decoded_before_the_backlog() {
    let store = memory_store().await;
    queue_with_cursor(&store).await;
    // The visible window starts at 50, so "too_old" is not spent on.
    let plan = store.decode_plan(100, Some(50), 5).await.unwrap();
    // New swaps newest first, so the page's latest fills come first; backlog oldest first.
    assert_eq!(plan.fresh, vec!["new_c", "new_b", "new_a"]);
    assert_eq!(plan.fresh_left, 0);
    assert_eq!(plan.backlog, vec!["old_a", "old_b", "old_c"]);
    assert_eq!(plan.cursor_after_fresh.unwrap().signature, "new_c");
}

#[tokio::test]
async fn the_per_run_cap_covers_new_swaps_and_backlog_together() {
    let store = memory_store().await;
    queue_with_cursor(&store).await;

    // Room for 4: all 3 new swaps, then 1 from the backlog, oldest first.
    let plan = store.decode_plan(4, Some(50), 5).await.unwrap();
    assert_eq!(plan.fresh, vec!["new_c", "new_b", "new_a"]);
    assert_eq!(plan.backlog, vec!["old_a"]);

    // Room for 2 (missed runs, more new swaps than the cap): the newest two,
    // no backlog, and the cursor stays so the one left over is still new.
    let plan = store.decode_plan(2, Some(50), 5).await.unwrap();
    assert_eq!(plan.fresh, vec!["new_c", "new_b"]);
    assert_eq!(plan.fresh_left, 1);
    assert!(plan.backlog.is_empty());
    assert!(plan.cursor_after_fresh.is_none());
    for sig in &plan.fresh {
        store.mark(sig, "decoded", None).await.unwrap();
    }
    // The next run finishes the new swaps before any backlog, then moves the cursor.
    let next = store.decode_plan(2, Some(50), 5).await.unwrap();
    assert_eq!(next.fresh, vec!["new_a"]);
    assert_eq!(next.fresh_left, 0);
    assert_eq!(next.backlog, vec!["old_a"]);
    assert_eq!(next.cursor_after_fresh.unwrap().signature, "new_a");
}

#[tokio::test]
async fn the_decode_cursor_never_moves_back() {
    let store = memory_store().await;
    queue_with_cursor(&store).await;
    let far = flint_indexer::store::QueuePos { ts_us: 600, signature: "new_c".into() };
    let near = flint_indexer::store::QueuePos { ts_us: 400, signature: "new_a".into() };
    store.advance_decode_cursor(&far).await.unwrap();
    // A retried run that planned earlier tries to move it back.
    store.advance_decode_cursor(&near).await.unwrap();
    assert_eq!(store.decode_cursor().await.unwrap(), Some(far));
}

#[tokio::test]
async fn a_failed_new_swap_is_retried_as_backlog() {
    let store = memory_store().await;
    queue_with_cursor(&store).await;
    let plan = store.decode_plan(3, Some(50), 5).await.unwrap();
    store.advance_decode_cursor(plan.cursor_after_fresh.as_ref().unwrap()).await.unwrap();
    store.mark("new_a", "decoded", None).await.unwrap();
    store.bump_attempt("new_b", "rpc: gave up after 7 attempts").await.unwrap();
    store.mark("new_c", "missing", Some("rpc returned null")).await.unwrap();
    let next = store.decode_plan(100, Some(50), 5).await.unwrap();
    assert!(next.fresh.is_empty());
    // new_b is retried in time order with the rest of the backlog; new_c is unavailable and counted apart.
    assert_eq!(next.backlog, vec!["old_a", "old_b", "old_c", "new_b"]);
    assert_eq!(store.coverage(None).await.unwrap().missing, 1);
}

#[tokio::test]
async fn running_the_same_batch_twice_gives_the_same_fill_count() {
    let store = memory_store().await;
    let decoded: Vec<_> = FIXTURES.iter().map(|n| fixture(n)).collect();
    let page: Vec<FillEvent> = decoded.iter().enumerate().map(|(i, (d, _))| api_fill(&d.signature, 100 + i as u64)).collect();
    store.enqueue_page("WSOL/USDC", &page).await.unwrap();

    // Two runs plan before either saves (an overlap, or a retry of a run that died after saving).
    let first = store.decode_plan(100, None, 5).await.unwrap();
    let second = store.decode_plan(100, None, 5).await.unwrap();
    assert_eq!(first, second);

    let run = |plan: flint_indexer::store::DecodePlan| {
        let store = store.clone();
        let decoded = decoded.clone();
        async move {
            for sig in plan.fresh.iter().chain(&plan.backlog) {
                let (d, _) = decoded.iter().find(|(d, _)| &d.signature == sig).unwrap();
                store.save_decoded(d, None).await.unwrap();
            }
            if let Some(pos) = &plan.cursor_after_fresh {
                store.advance_decode_cursor(pos).await.unwrap();
            }
            count(&store, "fills").await
        }
    };
    let after_first = run(first).await;
    let after_second = run(second).await;
    assert_eq!(after_first, decoded.iter().map(|(d, _)| d.fills.len() as i64).sum::<i64>());
    assert_eq!(after_first, after_second);
    // And a third run finds nothing left to do.
    assert_eq!(store.decode_plan(100, None, 5).await.unwrap(), Default::default());
}

#[tokio::test]
async fn run_counts_are_kept_newest_first() {
    let store = memory_store().await;
    for (started_at, fresh) in [(1_000, 120), (2_800, 140), (1_900, 600)] {
        let run = flint_indexer::store::RunStats { started_at, fresh_planned: fresh, fresh_decoded: fresh, ..Default::default() };
        store.record_run(&run).await.unwrap();
    }
    let runs = store.recent_runs(2).await.unwrap();
    assert_eq!(runs.iter().map(|r| (r.started_at, r.fresh_decoded)).collect::<Vec<_>>(), vec![(2_800, 140), (1_900, 600)]);
}

#[tokio::test]
async fn planned_decodes_are_summed_over_the_last_day() {
    let store = memory_store().await;
    for (started_at, fresh, backlog) in [(1_000, 100, 500), (90_000, 600, 0), (95_000, 200, 400)] {
        let run = flint_indexer::store::RunStats { started_at, fresh_planned: fresh, backlog_planned: backlog, ..Default::default() };
        store.record_run(&run).await.unwrap();
    }
    // A day before t = 96,000 is t = 9,600: the run at 1,000 no longer counts.
    assert_eq!(store.planned_since(96_000 - 86_400).await.unwrap(), 1_200);
    assert_eq!(store.planned_since(200_000).await.unwrap(), 0);
}

#[tokio::test]
async fn swaps_older_than_the_14_day_window_drop_out_of_the_backlog() {
    let store = memory_store().await;
    let now: i64 = 2_000_000_000;
    let start = window_start(now, DEFAULT_WINDOW_DAYS);
    let us = |s: i64| (s * 1_000_000) as u64;
    store
        .enqueue_page(
            "WSOL/USDC",
            &[
                api_fill("day_13", us(start + 86_400)),
                api_fill("at_start", us(start)),
                api_fill("just_before", us(start - 1)),
                api_fill("day_15", us(start - 86_400)),
            ],
        )
        .await
        .unwrap();
    // Everything queued so far is backlog.
    store.init_decode_cursor().await.unwrap();
    let plan = store.decode_plan(100, Some(start * 1_000_000), 5).await.unwrap();
    assert!(plan.fresh.is_empty());
    assert_eq!(plan.backlog, vec!["at_start", "day_13"]);
    // Pending counts the same window, so the dropped swaps aren't reported as backlog either.
    assert_eq!(store.pending_since(start * 1_000_000).await.unwrap(), 2);
}

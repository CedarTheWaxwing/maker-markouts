# Flint Markouts: spec sheet and build log

Living document. The spec sections change when a decision changes; the build log at the bottom only grows. `HANDOFF.md` holds the original brief and reasoning.

Not affiliated with Flint Labs.

## 1. Summary

| | |
| --- | --- |
| What | Public web app that grades each Flint Spot market maker's fills |
| Who it's for | Flint Labs reviewers (portfolio piece for the full stack engineer role) |
| Shape | One page, backed by a Rust indexer and API |
| Budget | $0, free tiers only |
| Target | About 6 working days from day 1 |
| Status | Day 2 done: Rust indexer decodes real fills, 100% coverage on WSOL/USDC, reruns idempotent. Prices and markouts next. |

## 2. Scope

**In (v1):**

* Maker picker: choose a Flint maker by ID (about 10 are active). Optional lookup from a wallet to its maker via the maker account's admin and quoting authorities.
* Summary cards: fill count, notional, average markout, realized PnL
* Markout curve at 0, 1s, 5s, 30s, 1m, 5m (notional weighted, overall and per pair)
* Leaderboard of makers by markout (possible because all fills are public)
* Price chart with fill markers (buys and sells colored, sized by notional)
* Fills table
* PnL per pair (realized and mark to market) and inventory over time
* Coverage line ("412 of 430 fills decoded, Nov 17 to Nov 24")
* Live mode toggle (off by default), fed by Flint's public fill stream
* Optional Solana wallet connect to fill in the wallet lookup

**Out (v1):** logins, trading or signing, Flint Perps, Flint branding, on chain programs, pairs without a free price source (tokenized stocks such as QQQX, XNVDA).

**Pairs for v1:** WSOL/USDC first, then ORCA, WIF, BOME, RENDER, ME, POPCAT against USDC (confirm each has a Binance market on day 3).

Fills in the 24h to 2026-11-24, by pair (Flint API): USD1/USDC 1000+, USDT/USDC 979, SKR 813, QQQX 802, ORCA 442, EURC 269, PYUSD 226, BOME 148, WIF 125, RENDER 102, ME 93, POPCAT 91, USDE 86, WSOL 61. 30 of 231 pairs traded. Most volume is stablecoins and pairs without a free price source, so v1 covers a minority of fills; the coverage line must say that.

## 3. Markout math

For a maker fill at price `p`, notional `n`, maker side `s` (+1 bought, minus 1 sold), reference price `m(t)`:

* Markout at horizon Δ in bps: `s × (m(t + Δ) − p) / p × 10,000`
* Δ = 0 is spread capture
* Aggregate: notional weighted mean per horizon, with fill count shown
* Horizons configurable, default `[0, 1, 5, 30, 60, 300]` seconds
* Every markout row records its price source
* `m(t)` is the last Binance trade at or before second `t` (not a true mid; say so in the README)

## 4. Flint on chain format (verified 2026-11-24)

* **Program:** `FLiNTXPwppyoJabCoxc2uiiRygAHpmMXajiDXo2Ub1z` (mainnet, executable, upgradeable loader). IDL: https://docs.flintlabs.dev/codama.json (Codama format).
* **Instruction tag:** first byte. `0` = oracle fair update (makers pushing quotes, most of the program's traffic), `6` = `swap` (cross), `11` = `globalSwap` (base to quote), `8` = event log (self CPI, see below).
* **globalSwap args:** `atomsIn u64, takerBuy u8, baseHookAccountsLen u8`. Accounts: taker, instructions sysvar, spotMarket, globalMarket, taker base ATA, base vault, taker quote ATA, quote vault.
* **Events:** the program calls itself with tag `8`. Payload: 8 bytes header, then repeated `{kind u32, len u32, body[len]}`.
  * `12` matchV2: `makerId u16, makerBuy u16, makerSell u16, pad u16, buyOrderId {u64,u64}, sellOrderId {u64,u64}, baseAtoms u64, quoteAtoms u64, priceBuySide u32, priceSellSide u32, tradeIdx u32, pad u32`. One per maker filled (pro rata).
  * `1` tradeSettlement: `makerId, makerBuy, makerSell, pad (u16 each), makerBuyAtoms u64, makerSellAtoms u64`
  * `7` swap: `takerBuy u16, takerSell u16, pad u32, takerBuyAtoms u64, takerSellAtoms u64, feeAtoms u64`
  * `makerBuy` and `makerSell` are spot IDs (0 = USDC quote, 2 = WSOL). Maker side follows from which spot the maker bought.
* **Makers** are numeric `makerId` (u16), not wallets. Maker account PDA: seeds `"maker"` + makerId (u16 LE); holds admin, withdraw authority and up to 32 quoting authorities.
* **Hand check:** tx `4wcToKRp…PHAMRX` (Jupiter route). matchV2 gave maker 5 sold 3.612939167 WSOL for 249.502353 USDC, price field 69058; Flint's API reports the same fill at 69.058. Taker fee 1247 atoms (0.001247 USDC). `priceSellSide` read as 1 here; meaning unclear, verify on more fills.

## 5. Data sources

| Need | Source | Notes |
| --- | --- | --- |
| Fill list (signatures) | Flint public API `HistoricalService.GetFills` at `https://mainnet.api.flint.trade` | gRPC web, no auth needed in practice (docs say session auth). Per pair, newest first, max 1000 rows per call, 30 day window. No maker ID. |
| Maker attribution | Solana RPC `getTransaction` on each signature, decode matchV2 in Rust | This is the Rust and Solana core of the project |
| Live fills | Flint `MarketDataService.SubscribeFills` stream (public) | Signature per fill, then decode |
| Pairs, stats | `ListPairs` (231 pairs), `StatsService.GetSummary` (10 active makers, about 5,200 fills and $380k volume per 24h) | Public |
| Reference price | Binance aggTrades via `data-api.binance.vision` | `api.binance.com` returns 451 from here; the vision mirror works. Millisecond trades. |
| Rejected | Paging `getSignaturesForAddress` on the program | Dominated by oracle updates (several per second); far too many calls for a free tier. Pyth Benchmarks now returns unauthorized. |

## 6. Stack

| Layer | Choice | Status |
| --- | --- | --- |
| Indexer | Rust, tokio, Solana JSON RPC, hand written decoder for the event layout above | Done (`indexer/`) |
| Flint API client | Rust, `reqwest` with gRPC web framing, `prost` messages written by hand (no `protoc`) | Done |
| Storage | SQLite via `sqlx` for now; Postgres (Neon or Supabase free tier) at deploy | SQLite done |
| Price reference | Binance aggTrades, bucketed per second | Chosen |
| API | Rust, `axum` | Not started |
| Frontend | React, TypeScript, Vite, `lightweight-charts`, `@solana/wallet-adapter` | Not started |
| Deploy | Docker on Cloud Run | Not started |

## 7. Data model (draft)

* `fills`: signature, event_index, slot, block_time, maker_id, pair, maker_side, base_atoms, quote_atoms, price. Unique on (signature, event_index).
* `swaps`: signature, taker, taker_buy_spot, taker_sell_spot, fee_atoms (context for fills)
* `fill_queue`: signature, pair, ts, status (pending, decoded, failed), from the Flint API listing
* `prices`: pair, ts (second), price, source. Unique on (pair, ts, source).
* `makers`: maker_id, admin, quoting_authorities, first_seen
* Markouts computed on read and cached per maker.

## 8. API (draft)

* `GET /makers` (list with headline stats, leaderboard)
* `GET /makers/:id/fills`
* `GET /makers/:id/markouts?horizons=0,1,5,30,60,300`
* `GET /makers/:id/pnl`
* `GET /coverage`
* `GET /lookup/:wallet` (wallet to maker ID)
* `GET /live` (WebSocket or SSE, live mode only)

## 9. Milestones

| Day | Work | Done when | Status |
| --- | --- | --- | --- |
| 1 | Open questions, scaffold repo | Program ID and layout known; one real fill decoded by hand | Done |
| 2 | Rust indexer: Flint API listing, RPC fetch, decoder, idempotent storage | Re-run adds no duplicates; decoder tests pass on saved real transactions | Done |
| 3 | Prices and markouts | Curve for one maker, checked by hand | Pending |
| 4 | API and first page | Pick a maker, see real numbers | Pending |
| 5 | Chart, PnL, inventory, coverage, leaderboard, live mode, wallet lookup | Smooth with thousands of fills | Pending |
| 6 | Deploy, README, demo video | Public URL works from a fresh browser | Pending |

## 10. Open questions

| # | Question | Answer | Status |
| --- | --- | --- | --- |
| Q1 | Flint Spot program ID and fill layout | See section 4; decoded one fill by hand | Answered |
| Q2 | Which wallets are makers | Makers are numeric IDs (about 10 active). Show all of them; wallet lookup is optional. | Answered |
| Q3 | Per second reference price | Binance aggTrades via `data-api.binance.vision` | Answered for Binance listed assets |
| Q4 | Free tier RPC limits | Public mainnet RPC answered every call today. Volume is small: about 5,200 fills per day, so a 7 day backfill is roughly 36k `getTransaction` calls. Check Helius free tier quota at signup. | Partly answered |
| Q5 | Meaning of `priceSellSide` and the price unit per pair | Not needed: price is computed from `quoteAtoms` and `baseAtoms` with spot decimals | Closed |
| Q7 | Does the public RPC hold up for a full backfill | It throttles (429) often at 3 rps; retries cope. Watch it on bigger pairs; Helius free tier is the fallback. | Open |
| Q6 | Does `HistoricalService.GetFills` stay public | Works without auth today; docs say session auth. If it closes, fall back to the public `SubscribeFills` stream plus RPC. | Open |

## 11. Decisions

| Date | Decision | Why |
| --- | --- | --- |
| 2026-11-24 | Free tiers only | It's a demo |
| 2026-11-24 | Rust `axum` API, not TS | Listing leads with Rust for backend |
| 2026-11-24 | Live mode as an off by default toggle | Covers real time streaming without an always on cost |
| 2026-11-24 | Own git repo in `flint-markouts` | Parent `C:\Projects` repo was tracking everything |
| 2026-11-24 | Pick makers by ID, not wallet | On chain, makers are numeric IDs; fills are in takers' transactions |
| 2026-11-24 | Get signatures from Flint's API, decode on chain in Rust | Paging the program's signatures is mostly oracle updates; the API listing is cheap and the decode keeps the Rust and Solana work real |
| 2026-11-24 | Binance last trade as reference price; skip stock pairs in v1 | Free, millisecond data; no free source found for tokenized stocks |
| 2026-11-24 | Compute price from atoms, not the event's price fields | Atoms are exact and checked by tests; the price fields' units are unclear |
| 2026-11-24 | Keep raw transaction JSON in `raw_txs` | Decoder fixes can be replayed without spending RPC calls |
| 2026-11-24 | Rust build output and local DB on `D:\dev\flint-markouts\` (`target`, `data`) | `C:` is nearly full. (Briefly used `F:`, which turned out to be a network share; SQLite in WAL mode isn't safe there and builds were 5x slower.) |
## 12. Build log

Newest at the bottom. One entry per working session: what was done, what was learned, what's next.

### 2026-11-24

* Read `HANDOFF.md`. Settled stack, free tier budget and live mode toggle; recorded them in `HANDOFF.md`.
* `git init` in `flint-markouts`. Created this spec sheet.
* Day 1 research:
  * Found Flint's docs (docs.flintlabs.dev) with a full Codama IDL and a gRPC API. Confirmed program `FLiNT…Ub1z` is live on mainnet.
  * Recent program transactions are almost all oracle fair updates (tag 0) from quoting authorities.
  * Flint's public API answers over gRPC web: 231 pairs, 10 active makers, about 5,200 fills per day. `HistoricalService.GetFills` returned WSOL/USDC fills with signatures, no auth.
  * Decoded a Jupiter routed `globalSwap` by hand: events come through a self CPI (tag 8). matchV2 gave maker 5, 3.6129 WSOL for 249.50 USDC at 69.058, matching the API.
  * Biggest change from the brief: makers are IDs, not wallets, so the page becomes a maker picker plus leaderboard.
  * Price: `api.binance.com` is geo blocked (451); `data-api.binance.vision` works. Pyth Benchmarks needs auth.
* Next: scaffold `indexer/` (Rust), `web/` (Vite), `docs/`; save a few real swap transactions as decoder test fixtures.

### 2026-11-24 (day 2)

* Installed Rust (rustup via winget). `C:` is full, so builds use `CARGO_TARGET_DIR=D:/dev/flint-markouts/target` and the local DB lives at `D:/dev/flint-markouts/data/flint.db`. (First put both on `F:`, which is a network share on the Plex machine; moved them to `D:` after the DB copy passed `integrity_check`. Full build: 11m36s on `F:`, 2m16s on `D:`.)
* Suspected Flint's `GetFills` ignored older windows when `start` is set. Wrong: on ORCA, `start` and hand filtering return the same 260 fills. WSOL/USDC simply had 1 fill in the 6 days before the last 24h (maker 5 came back after a gap), so a 7 day WSOL window holds only about 62 fills. Kept a local time filter as a guard.
* Saved 11 real mainnet transactions as fixtures in `indexer/tests/fixtures/` (single and multi maker, taker buy and sell, spots 1, 2 and 5, one oracle update, one version 1 transaction).
* Checked across 45 real swaps that the accounting closes exactly: makers' received atoms plus the fee equal the taker's input, makers' given atoms equal the taker's output, and per maker matches sum to the settlement event. These are now unit tests.
* Wrote the indexer (`indexer/src`): `decode.rs` (event decoder), `flint_api.rs` (gRPC web client), `rpc.rs` (paced RPC with 429 backoff), `store.rs` (SQLite, idempotent writes, per pair cursors), `main.rs` (CLI: `pairs`, `list`, `decode`, `backfill`, `stats`, `decode-file`).
* Tests: 8 decoder tests, 3 idempotency tests, all passing.
* First real run surprises: some transactions are now version 1 (fixed by allowing `maxSupportedTransactionVersion: 1`); the public RPC throttles often.
* Result for WSOL/USDC over 24h: 50 of 50 signatures decoded, 61 maker fills, matching Flint's 61 API rows exactly. Every fill was maker 5. Rerun added 0 signatures and 0 fills.
* Found that WSOL/USDC is thin (about 40 to 60 fills a day); counted 24h fills for all 231 pairs (see section 2).
* ORCA/USDC 7 day backfill, first pass: 1,992 transactions decoded in 53 minutes on the public RPC (about 0.6 per second with throttling), 2,079 new maker fills. 1,555 older signatures still pending (hit the 2,000 per run limit); 8 came back null from the RPC (marked `missing`, retry on another RPC). Makers seen: 9 (2,333 fills, $22.5k), 5 (61, $12.5k, WSOL only), 0 (2 fills).
* Next (day 3): Binance price ingest, markout computation and tests, check a few markouts by hand.

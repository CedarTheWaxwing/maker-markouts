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
| Status | Day 6 nearly done: README, DEMO shot list, Dockerfile and Cloud Run scripts ready and checked; gcloud installed. Left: sign in to gcloud and deploy, record the video, write the DM. |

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

**Pairs for v1:** ORCA/USDC (main demo pair) and WSOL/USDC, then WIF, BOME, RENDER, PUMP against USDC.

| Flint pair | Binance source | Binance trades per 24h (2026-11-24) |
| --- | --- | --- |
| WSOL/USDC | SOLUSDC | 140k |
| ORCA/USDC | ORCAUSDT / USDCUSDT | 9k (about one every 9s, so short horizons are coarse) |
| WIF/USDC | WIFUSDT / USDCUSDT | 15k |
| BOME/USDC | BOMEUSDT / USDCUSDT | 16k |
| RENDER/USDC | RENDERUSDT / USDCUSDT | 19k |
| PUMP/USDC | PUMPUSDT / USDCUSDT | 78k |
| EURC/USDC | EURUSDT / USDCUSDT | 1,000+ an hour (checked 2026-12-05; EURUSDC also exists) |
| USDT/USDC | 1 / USDCUSDT | busy (the conversion market every USDT pair already uses) |

Stablecoin pairs, no markouts: USD1/USDC, PYUSD/USDC, USDE/USDC, USDG/USDC have no Binance market, and a fixed $1.00 has no time dimension (every horizon gives the same number, which only measures distance from $1). They get their own table with the notional weighted average fill price against $1.00 in bps, labeled a spread to $1, on the same maker rule and delays as every other pair, and feed no pooled figure.

Not priced: POPCAT and SKR (no Binance market), ME (Binance USDC and USDT markets disagree, 0.057 against 0.036), GRASS, tokenized stocks (QQQX).

Fills in the 24h to 2026-11-24, by pair (Flint API): USD1/USDC 1000+, USDT/USDC 979, SKR 813, QQQX 802, ORCA 442, EURC 269, PYUSD 226, BOME 148, WIF 125, RENDER 102, ME 93, POPCAT 91, USDE 86, WSOL 61. 30 of 231 pairs traded. Most volume is stablecoins and pairs without a free price source, so v1 covers a minority of fills; the coverage line must say that.

## 3. Markout math

For a maker fill at price `p`, notional `n`, maker side `s` (+1 bought, minus 1 sold), reference price `m(t)`:

* Markout at horizon Δ in bps: `s × (m(t + Δ) − p) / p × 10,000`
* Δ = 0 is spread capture
* Aggregate: notional weighted mean per horizon, with fill count shown
* Horizons configurable, default `[0, 1, 5, 30, 60, 300]` seconds
* Every markout row records its price source
* `m(t)` is the last Binance trade in the latest second at or before `t` (not a true mid; say so in the README)
* USDT markets are converted to USDC: `m(t) = PAIRUSDT(t) / USDCUSDT(t)`. USDT traded about 12 bps above USDC on 2026-11-24, which would otherwise shift every markout.
* A reference price older than `max_age` (default 60s) at lookup time is not used; the fill is counted as skipped for that horizon.
* USDT/USDC uses `m(t) = 1 / USDCUSDT(t)`, with the same 60s staleness rule. EURC uses `EURUSDT(t) / USDCUSDT(t)`, each series at its own latest second at or before `t`, the age being the older of the two.
* Fill time is the block time (1 second resolution).
* Fill price is `quote / base` from atoms and spot decimals.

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
| API | Rust, `axum` (`indexer/src/bin/flint-api.rs`), 60s in memory cache | Done |
| Frontend | React, TypeScript, Vite (`web/`); markout curve is hand drawn SVG; price and PnL charts use `lightweight-charts` 5; wallet connect uses the injected `window.solana` provider (no adapter library) | Done |
| Deploy | Docker on Cloud Run (baked SQLite snapshot) | Dockerfile + scripts ready; awaiting gcloud |

## 7. Data model (draft)

* `fills`: signature, event_index, slot, block_time, maker_id, pair, maker_side, base_atoms, quote_atoms, price. Unique on (signature, event_index).
* `swaps`: signature, taker, taker_buy_spot, taker_sell_spot, fee_atoms (context for fills)
* `fill_queue`: signature, pair, ts, status (pending, decoded, failed), from the Flint API listing
* `prices`: pair, ts (second), price, source. Unique on (pair, ts, source).
* `makers`: maker_id, admin, quoting_authorities, first_seen
* `decode_cursor`: one row, (ts_us, signature) in queue order: where the last scheduled run's new swap decoding stopped. Only moves forward.
* Markouts computed on read and cached per maker.

## 8. API (draft)

Built (day 4):

* `GET /api/health`
* `GET /api/makers` (leaderboard: fills, notional, pairs, markout per default horizon)
* `GET /api/makers/{id}/markouts?horizons=0,1,5,30,60,300&max_age=60&pair=ORCA/USDC` (per pair and overall)
* `GET /api/makers/{id}/fills?limit=100&pair=` (latest fills with per fill markouts; max 1000)
* `GET /api/coverage` (indexing counts, fills per pair, price source per pair)
* Serves the built web app at `/` when `WEB_DIST` is set.
* Bad input returns 400 with a JSON error; horizons limited to 12 values, 0 to 3600s.

Built (day 5):

* `GET /api/makers/{id}/pnl` (per pair: inventory, average cost, realized, open position, total, thinned series)
* `GET /api/makers/{id}/chart?pair=` (reference price samples plus up to 3,000 fills)
* `GET /api/lookup/{wallet}` (makers where the wallet is admin, withdraw authority, quoting key or the maker account)
* `GET /api/live` (server sent events, only when started with `LIVE=1`; sends an `open` event at once so proxies don't hold the stream)

## 9. Milestones

| Day | Work | Done when | Status |
| --- | --- | --- | --- |
| 1 | Open questions, scaffold repo | Program ID and layout known; one real fill decoded by hand | Done |
| 2 | Rust indexer: Flint API listing, RPC fetch, decoder, idempotent storage | Re-run adds no duplicates; decoder tests pass on saved real transactions | Done |
| 3 | Prices and markouts | Curve for one maker, checked by hand | Done |
| 4 | API and first page | Pick a maker, see real numbers | Done |
| 5 | Chart, PnL, inventory, coverage, leaderboard, live mode, wallet lookup | Smooth with thousands of fills | Done |
| 6 | Deploy, README, demo video | Public URL works from a fresh browser | In progress (README + DEMO + Docker done; Cloud Run not yet) |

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
| 2026-11-25 | Price USDT markets through USDCUSDT at the same second | A 12 bps USDT premium would bias every markout |
| 2026-11-25 | Skip reference prices older than 60s by default, and show skipped counts | Thin Binance markets (ORCA) would otherwise score fills against stale prices |
| 2026-11-25 | Live mode follows Flint's public `SubscribeFills` stream, then decodes each transaction on chain | The stream gives signatures within seconds; decoding keeps maker attribution on chain, not from the API |
| 2026-11-25 | Live signatures don't move the listing cursor | Otherwise a later backfill would skip the gap before live mode started |
| 2026-11-25 | Wallet connect through `window.solana`, not `@solana/wallet-adapter` | Only the public key is needed; avoids a large dependency tree |
| 2026-11-25 | Charts ignore the mouse wheel | Page scrolling kept getting captured; drag and pinch still pan and zoom |
| 2026-11-27 | Fonts: Geist (body), Space Grotesk (headings), Geist Mono (numbers, tables, charts), replacing Archivo | Same families as flint.trade, so the page reads as made for their audience; their custom Flint Numeric face is left out because the app is not affiliated |
| 2026-11-25 | Compute markouts on read, not stored | A few thousand fills per maker compute in milliseconds; no cache to invalidate |
| 2026-11-25 | Bake SQLite into the Cloud Run image; max instances 1 | Free tier scale to zero without Postgres; one instance avoids SQLite writer conflicts |
| 2026-11-24 | Compute price from atoms, not the event's price fields | Atoms are exact and checked by tests; the price fields' units are unclear |
| 2026-11-24 | Keep raw transaction JSON in `raw_txs` | Decoder fixes can be replayed without spending RPC calls |
| 2026-12-04 | Near live snapshot: venue wide figures `VENUE_DELAY_MINUTES` = 60, pairs with fewer than 3 makers `PAIR_DELAY_HOURS` = 24 (both in `indexer/src/export.rs`), replacing the 7 day delay | All figures pool makers; the remaining risk was 2 maker pairs, where one maker subtracts its own fills |
| 2026-12-04 | The pair delay applies to a slow pair's fills in every figure (pooled headline, curve, size table, latest fills, counts), not only its own row | Otherwise the pooled totals minus the listed pairs give the slow pairs an hour behind, and a maker on a 2 maker pair subtracts its own fills from that |
| 2026-12-04 | Decode new swaps first (decode cursor), then the backlog oldest first inside the visible window; `MAX_DECODES_PER_RUN` = 600 | Keeps the page near live while the backlog drains; 48 runs a day at 600 stays under the Helius free plan's 1M credits a month |
| 2026-12-04 | Snapshot every 30 minutes on the existing GitHub Actions workflow (cron `7,37 * * * *`) | Repo is public, so standard runners are free; minimum schedule interval is 5 minutes |
| 2026-12-04 | The headline names a pair (winning or losing) only with 3+ distinct makers and 30+ fills in the window (`guard::may_name`) | With 2 makers, naming the pair tells each maker how the other did; the headline had called a 2 maker, 63 fill WSOL pair underwater |
| 2026-12-04 | Price USDT, USD1, PYUSD, USDE and USDG against USDC with a fixed 1.0 peg, EURC with EURUSDT / USDCUSDT | Stablecoin pairs carry most of the volume; the peg is what makers quote around and needs no feed |
| 2026-12-04 | Headline and All makers summary both quote the fill and 5m; fill size buckets under 30 fills are dropped from the export and counted | The two places gave different numbers; a bucket under 30 fills can be one or two makers' fills |
| 2026-12-05 | Drop the fixed 1.0 peg. USDT/USDC uses 1 / USDCUSDT; USD1, PYUSD, USDE, USDG get a "Stablecoin pairs" table of spread to $1 and no markouts | A constant reference gives the same markout at every horizon and only measures distance from $1 |
| 2026-12-05 | Decode new swaps newest first, and move the decode cursor only once every new swap is taken | With missed runs the new swaps outnumber the cap; oldest first left the newest fills undecoded (the page stopped at Dec 4 08:31) |
| 2026-12-05 | Start the Snapshot workflow from a Cloudflare Worker cron (`worker/`) via `workflow_dispatch`; keep GitHub's schedule as a fallback that skips itself while the Worker's runs arrive; cap decoding at `DAILY_DECODE_BUDGET` = 30,000 a day | GitHub ran one scheduled run in 8 hours; the site is already on Cloudflare; the daily budget keeps two triggers inside the Helius free plan |
| 2026-12-05 | Headline names a pair only when every horizon is at least 1.0 bps from zero (plus 3+ makers, 30+ fills); interpretive sentences come only from the indexer's `size_story` | The headline called USDT underwater at -0.0 everywhere, and the curve note told a larger takers story the size table didn't show |
| 2026-12-05 | Keep `MAX_DECODES_PER_RUN` at 600 | The Helius free plan allows about 690 per run at 48 runs a day; the lag comes from GitHub skipping scheduled runs, not the cap |
| 2026-12-05 | Default window 14 days (`DEFAULT_WINDOW_DAYS`), shared by the snapshot, listing and the decode backlog; swaps older than its start drop out of the backlog | Half the decodes to finish the visible window, and the page stays nearer live inside the Helius free plan |
| 2026-12-05 | Still 600, not 690, for `MAX_DECODES_PER_RUN` (checked at compile time in `export.rs`) | 690 x 48 runs x 31 days plus the 10 credit maker refresh a run is 1,041,600 credits, over the 1M a month plan before any retry; 600 gives 907,680. `DAILY_DECODE_BUDGET` (30,000) would cut 690 back to 625 a run anyway |
| 2026-12-04 | One date window per view (`coverage.window`): the oldest listed swap in the window, or an older published fill if one exists, to the venue cutoff | Collection, decode coverage and the priced range each showed their own start date |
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

### 2026-11-25 (day 3)

* Mapped Flint pairs to Binance markets (table in section 2). Most liquid volume on Binance is in USDT markets, and USDC/USDT was 1.0012, so USDT prices are converted per second.
* Wrote `prices.rs` (Binance aggTrades client with hour steps and trade id paging, per second last trade buckets, window merging, USDT conversion) and `markouts.rs` (markout formula, notional weighted aggregate with staleness skip). Migration `0002_prices.sql` adds `prices` and `price_windows`.
* New CLI commands: `prices --pair`, `markouts [--maker] [--pair] [--horizons] [--max-age]`, `check` (prints fills with reference prices for checking by hand).
* Tests: 22 total, all passing (8 decoder, 6 prices, 5 markouts, 3 idempotency). One test had the wrong expected value (69.057); atoms give exactly 69.058, matching Flint's API.
* Fetched prices: 7 SOLUSDC windows, 52 ORCAUSDT and USDCUSDT windows, about 6 minutes. Rerun fetched nothing.
* First markouts (maker side, notional weighted, max age 60s):

  | Horizon | Maker 9 on ORCA (2,265 fills) | Maker 5 on WSOL (61 fills) |
  | --- | --- | --- |
  | 0s | +9.1 bps | −2.5 bps |
  | 1s | +5.4 | −2.6 |
  | 5s | +7.2 | −2.6 |
  | 30s | +13.1 | −1.9 |
  | 60s | +16.6 | −2.2 |
  | 5m | +4.1 | −0.2 |

  Maker 9 earns spread and the price keeps moving its way for a minute. Maker 5's flat −2 bps at every horizon looks like a pricing offset against Binance's last trade, not adverse selection. ORCA skips 6% to 13% of fills per horizon at 60s max age, and 27% to 52% at 10s.
* Hand check: recomputed two fills (one WSOL, one ORCA with USDT conversion) in a separate Python script from raw Binance trades. Fill prices, maker sides (against Flint's taker side), reference prices, ages and markouts all matched to 0.01 bps.
* Noticed: fills listed under ORCA include other pairs (SKR, POPCAT, USDT) from multi hop routes in the same transaction. They are stored and attributed correctly but have no price source.
* Next (day 4): `axum` API over these queries and the first React page.

### 2026-11-25 (day 4)

* Moved report logic into the library (`report.rs`: `maker_report`, `recent_fills`, `reference_for`) so the CLI and API share one code path. CLI output unchanged.
* Built `flint-api` (`axum`): five read only endpoints, input validation, a 60 second in memory cache (first `/api/makers` call 0.6s, cached under 0.1s), optional static serving of the web build.
* Scaffolded `web/` (Vite, React 19, TypeScript). One page: maker list (sorted by notional, markout at 1m), maker title and one line summary, markout curve (hand drawn SVG, horizons spaced evenly by index, solid notional weighted line, dashed plain average, good and adverse bands), per pair table with reference source, latest 50 fills with per fill markouts and Solscan links, coverage and method footer. Selected maker lives in the URL (`?maker=9`).
* Design: cool paper and navy ink, blue for good and crimson for adverse (not green and red), Archivo with its width axis (wide for titles, condensed for the maker list and table headers), tabular figures. The curve is the one loud element.
* Checked in the browser pane at desktop and phone widths: both makers render, URL updates, no console errors. Fixed label collisions on the curve (halo and edge inset), dust fills showing as $0.00 (now `<$0.01`), and a phone overflow (grid column needed `minmax(0, 1fr)`).
* `.claude/launch.json` starts both servers (`api` on 8787, `web` on 5173 with `/api` proxied).
* Known gaps: chart text is small on phones; many latest ORCA fills show n/a at short horizons because Binance ORCA trades are sparse (correct, but worth explaining on the page); maker 0 has only unpriced fills.
* Next (day 5): price chart with fill markers (`lightweight-charts`), PnL per pair and inventory, live mode, wallet lookup.

### 2026-11-25 (day 5)

* Probed first: Flint's public `SubscribeFills` stream works over gRPC web (fills arrive within seconds, each with a signature; about one every 20 to 60 seconds across all pairs). `getProgramAccounts` with the maker discriminator returns all 10 maker accounts (IDs 0 to 9) in one public RPC call.
* Rust: `pnl.rs` (average cost PnL, flips, inventory series, thinning; 7 tests), `makers.rs` (maker account parser and wallet roles; 2 tests), `live.rs` (streaming gRPC web frame parser, reconnect with backoff, decode and store each new transaction, broadcast; 2 tests). New CLI command `makers`. Four new API routes (section 8). 33 tests pass.
* PnL check: maker 5 on WSOL, average cost method gives +$0.8886; an independent cash flow calculation (cash plus inventory at the mark) gives the same +$0.8886.
* Web: price chart (reference line plus blue and red fill dots, same second fills merged at notional weighted price), PnL table and two pane PnL and inventory chart, wallet lookup (paste or connect), live feed toggle, n/a explanation under the fills table, markout curve drawn at the real container width so text stays readable on phones.
* Browser checks: maker 9 and 5 views, wallet lookup (maker 5's admin address selects maker 5), live feed showed a real fill (maker 1 bought USD1 for $23), phone layout. Fixed: charts swallowing the page scroll, a blank left part in charts (fit ran before sizing), "−$0.00" for tiny values, and the SSE stream stuck behind the Vite proxy until the first event.
* Not tested: the connect wallet button (no wallet extension in the browser pane).
* Finished the 7 day ORCA backfill: 3,998 of 4,009 listed signatures decoded (10 unavailable from the public RPC, 1 pending), 4,198 maker fills overall. The run's final price step failed because an old copy of the binary didn't know migration 3; reran it with the current build (57 new price windows).
* Maker 9 on ORCA over the full 7 days (3,909 fills, $47k): weighted markout +6.2 bps at the fill, +2.3 at 5s, +5.3 at 1m, +11.9 at 5m. The plain per fill average is much higher (+11.8 at the fill, +24.2 at 1m), so its small fills do well and its large fills do worse. Worth stating on the page and in the DM.
* Next (day 6): deploy (Docker, Cloud Run, Postgres or a persistent SQLite volume), README with architecture diagram, demo video.

### 2026-11-25 (day 6)

* Chose a baked SQLite snapshot in the image over Postgres for v1: keeps Cloud Run at min instances 0 and $0, and the local DB already holds the 7 day window (~109 MB after WAL checkpoint).
* Added `Dockerfile` (Rust release API + Vite `dist` + `data/flint.db`), `.dockerignore`, `scripts/prepare-deploy.ps1`, `scripts/deploy-cloudrun.ps1` (Cloud Build remote image build, so Docker Desktop is optional), `scripts/run-local-prod.ps1`.
* Wrote root `README.md` (architecture, formula, local and Cloud Run steps, known limits, not affiliated) and `DEMO.md` (60 to 90s shot list).
* Staged `data/flint.db` (108.6 MB) and production web build. Release `flint-api` smoke test: `/api/health` ok, `/` 200, 4 makers, 4,887 fills / 4,585 decoded.
* Started `winget install Google.CloudSDK`; installer is waiting on an administrator UAC prompt. No public URL until that finishes and a GCP project is chosen.
* Next: accept the UAC prompt (or install gcloud yourself), `gcloud auth login`, then `.\scripts\deploy-cloudrun.ps1 -ProjectId YOUR_GCP_PROJECT`. Record the demo from the public URL using `DEMO.md`.

### 2026-11-27 (day 6 review)

* Reviewed the day 6 work: Dockerfile, `.dockerignore`, three deploy scripts, README and DEMO. Also found three color themes (Ink, Spot, Dashboard) added in `ThemeToggle.tsx`, `theme.ts` and `Select.tsx` that weren't logged; checked all three in the browser pane, charts follow the theme, no console errors.
* Checks: 33 Rust tests pass; web type check, lint (2 minor warnings) and production build pass; clippy has 2 style warnings.
* Fixed a deploy blocker: with no `.gcloudignore`, `gcloud builds submit` follows `.gitignore`, which excludes `data/`, so the snapshot the Dockerfile copies was never uploaded (`gcloud meta list-files-for-upload` confirmed it). Added `.gcloudignore` that includes `.gitignore` and re-adds `data/flint.db`; confirmed the upload list now has it and still excludes `node_modules`, `target`, `dist` and WAL files.
* Trimmed the snapshot: `raw_txs` was 96 of 109 MB and the API never reads it. `prepare-deploy.ps1` now deletes it from the deploy copy only and vacuums (12 MB, integrity check ok, all fills kept).
* Fetched Binance prices for WIF, BOME and RENDER fills (never fetched before, so those pairs showed n/a everywhere). Restaged the snapshot.
* Fixed README and DEMO copy that said fill markers are sized by notional (they are all one size).
* gcloud 594 is installed now; no account or project is set. Docker is not installed (not needed: the deploy script builds with Cloud Build).
* Still open: `gcloud auth login` and a GCP project with billing (Cloud Build and Artifact Registry need billing enabled even on the free tier), deploy, check the URL from a fresh browser, record the video, write the DM, replace `Owner: [your name]` in HANDOFF.md. Live mode on Cloud Run only runs while an instance is up; with min instances 0 the stream stops when idle.
* Switched fonts to match flint.trade/perps, which loads Geist, Geist Mono, Space Grotesk and a custom Flint Numeric face (checked in the browser with `document.fonts`). The app now uses Geist for body text, Space Grotesk for headings and the maker title, and Geist Mono for numbers, table headers, maker IDs and both chart libraries; Flint Numeric is deliberately not used. Removed the Archivo width axis settings. Checked in the browser: all three faces load, no page overflow, tables and charts fine in the Ink and Dashboard themes.
* Spacing and type pass: the sidebar overflowed its 220px column (Geist Mono maker rows were 262px wide) and touched the main column. Sidebar is now 248px with a 48px gap and its rows can shrink. Maker IDs moved from Geist Mono 800 to Space Grotesk 500; the title is Space Grotesk 600 with lighter tracking; nothing on the page is heavier than 600 now.
* Fixed the jump when switching makers: the maker view was remounted on every click and theme change, collapsing to a loading line, and makers without priced pairs dropped the chart sections, which made the browser re-anchor the scroll (once all the way to the top). Now the previous maker stays on screen dimmed until the next loads, charts redraw in place on theme change, and unpriced makers get same height empty states. Measured while scrolled 900px down: switching makers now moves the view 15 to 25px at most (it jumped to 0 before).
* Sticky navigation: on desktop the sidebar (maker list, lookup, live) stays pinned while scrolling; at every width a slim bar pins to the top once the big maker title scrolls away, showing the maker, its markout at the fill and at 1m, and a Top link. The bar is a zero height sticky element with an overlay, so showing it never moves the page.
* Cut wordy copy: masthead, maker list hint, unpriced summary, empty curve and chart states (dropped the extra note), curve caption, price chart note, PnL note, n/a note, coverage footer, live feed status, wallet lookup miss. Empty states and the summary still reserve the same height as the real content.

### 2026-11-28 (local demo)

* Decided not to host: the deliverable is the repo, a recorded video and the DM. No push yet; commits stay local.
* Committed days 3 to 6 (`f3467dc`). Tracked the trimmed 12 MB snapshot (`data/flint.db`) so a fresh clone runs without a backfill; `.claude/` and `.cursor/` stay untracked.
* Added `scripts/start.ps1` and `scripts/start.sh`: build the release API and the page (incrementally), then serve both on port 8080 from the snapshot. Removed `run-local-prod.ps1` and Vite's template `web/README.md`.
* Rewrote `README.md` for local use: screenshot, the maker 9 finding, one command run, how it works, working on it, known limits. Cloud Run kept as an optional note.
* Fresh clone test (clone into a scratch folder, empty build folder, run `start.ps1`) found two real bugs, both fixed and retested:
  * Windows checkouts converted migrations to CRLF, which changed their checksums, so `flint-api` refused the snapshot ("migration 1 was previously applied but has been modified"). Added `.gitattributes` forcing LF repo wide.
  * The start scripts only built when no binary existed, and cargo didn't track migration files, so a stale binary could carry old checksums. Scripts now always build incrementally, and `indexer/build.rs` reruns on migration changes.
* Final clone test: release build plus page build, server up, page 200, makers load, the clone's snapshot unchanged after running. Screenshot for the README taken with headless Edge from that clone (`docs/screenshot.png`).
* Added markouts by fill size: four buckets by notional (under $10, $10 to $100, $100 to $1k, $1k and up), notional weighted across priced pairs, in the API (`by_size` on the markouts report), the CLI (`markouts` prints them) and a new table on the page. Pulled the cross pair combining into `markouts::combine`, now also used for the overall curve. 2 new tests (35 total).
* Maker 9 on ORCA (snapshot): under $10, +9.5 bps at the fill and +23.3 at 1m (3,041 fills); $10 to $100, +7.3 and +34.0 (832); $100 to $1k, +7.5 at the fill but −0.5 at 5s, −4.1 at 30s, −1.7 at 1m (77); $1k and up is a single fill. Cross checked the $100 to $1k bucket in a separate Python script from raw prices: +7.52 at the fill over 73 fills and −1.68 at 1m over 74 fills, matching exactly.
* Cells resting on fewer than 30 fills are now greyed with a tooltip, in the size table and the by pair table.

### 2026-11-28 (hosted static snapshot)

* Decision: host a free static snapshot refreshed daily, keep live mode local. GitHub Actions runs the export and deploys straight to Cloudflare Pages (direct upload); no daily data commits. The SQLite database persists in the Actions cache under a new key each run (`flint-db-<run_id>-<attempt>`, restored by prefix, newest wins); with no cache it starts from the committed `data/flint.db` and catches up. Manual runs have a "fresh" option to test that path.
* Rust: `flint-indexer export` (incremental update of pairs, listings, decoding, maker accounts and prices, then the snapshot). Every report and store query takes an optional window start; the API passes none, so local mode is unchanged. The maker leaderboard and coverage builders moved into the library and are shared by the API and the export. Snapshot: `meta.json`, `maker_accounts.json`, and per window (`30d`, `all`) `makers.json`, `coverage.json`, `maker/<id>.json`, `chart/<id>/<pair>.json`; 6 significant digits, 2 MB file limit, temp folder swapped in only on success. 3 new tests (38 total).
* Secrets: RPC errors are logged with `without_url()` and the CLI hides the `SOLANA_RPC_URL` value in `--help`. Checked with a fake key in the URL: it appeared 0 times in help or error output.
* Web: one data layer, `VITE_DATA_MODE=static|api` (default api). Static mode reads `/data`, hides live mode, runs wallet lookup against the exported maker accounts, and shows "Snapshot data: …, updated …. Collecting since Nov 18." with a window toggle (rolling 30 days by default, All history) and a "Run locally for live mode" link (`VITE_README_URL`).
* Verified: run 1 from a copy of the committed snapshot (the no cache path), WSOL/USDC, 1 day window: caught up in 2m38s. Run 2 straight after: 0 new signatures, 0 decodes, 0 price windows, finished in 2.8s, and every file except `meta.json` timestamps byte identical. Static build served by a plain file server: all panels render from `/data/*.json`, no `/api` requests, wallet lookup works, live feed hidden. Live API and static export agree on makers, fills, coverage and markouts. Found and fixed: page requested the default window before reading `meta.json` (404s), a stale error not clearing, "Last 1 days", an empty coverage footer, and no empty state for a window with no fills.
* Checks: clippy 0 warnings (fixed the 2 old ones), 38 tests pass, release build, web typecheck, both web builds; lint has 1 old warning in `LiveFeed.tsx`.
* Not run here: the workflow itself (needs the repo on GitHub and the three secrets).


### 2026-12-01 (first hosted run, cross pair fix)

* First workflow run deployed to `maker-markouts.pages.dev` from the no cache path: 27,414 fills, 5 makers, 127k signatures still queued (each run decodes up to 20,000, newest first).
* Bug found on the live page: maker 9 showed −6,075.6 bps at 1m. Cause: three fills on Nov 30 were POPCAT for WSOL on the POPCAT/WSOL pair, stored as WSOL/USDC at about $2.6M per SOL. Flint now lists about 210 cross pairs (neither side USDC); the store assumed every fill was quoted in USDC.
* A second detail found on chain: a match event's two amounts are not in a fixed spot order. On USDC pairs the non USDC amount comes first; on POPCAT/WSOL the WSOL amount comes first. The decoder now ties each group of matches (maker, buy spot, sell spot) to its settlement event, which reports atoms per spot, and takes whichever order sums to it. Without a settlement, a USDC pair keeps the old order and a cross pair is left unresolved (counted, not stored).
* Base and quote now come from Flint's pair list when saving a fill. Reports, the export and the live feed cover USDC pairs only, since every notional is in USDC; cross pair fills are stored correctly but not shown.
* Migration 4 repairs existing databases: transactions whose taker swap has no USDC side lose their fills and swaps and go back in the queue, so the next run decodes them again.
* Verified: new fixture from the real POPCAT/WSOL transaction (decoder and store tests), and on a copy of the snapshot with the bad row planted the way the old code wrote it, the migration requeued it and the decode stored it as POPCAT/WSOL (maker sold 62.85 POPCAT for 0.0239 WSOL). Export from that copy: maker 9 at +5.2 bps at 1m, no fill priced above $100k. Clippy 0 warnings, 40 tests pass.
* Page: removed the header tagline (the not affiliated line moved to the footer). The by pair, PnL and latest fills tables no longer scroll sideways at 1920px: short reference and mark cells with the full source on hover, "Time (UTC)" in the header, page width 1360px.
* Workflow: a push to `main` touching `web/` now runs in UI only mode (export with `--no-index`, build, deploy; no cache save, no cache cleanup), a few minutes instead of a data run that takes about 45 while the backlog drains. UI runs use their own concurrency group, so a push can't cancel a waiting data run, and a newer push replaces an older UI run. With no cached database a UI run fails instead of deploying the older committed snapshot.

### 2026-12-02 (first impression pass)

* The 02:01 UTC data run deployed the cross pair fix: maker 9 at −2.4 bps at 1m on live data (was −6,075.6).
* Makers are ranked by priced notional, then total notional (`priced_notional` added to the maker rows in the API and `makers.json`), so the page opens on the maker with a full curve (maker 9) instead of maker 7 (QQQX only, unpriced).
* Headline under the title, built from the top maker's report in `web/src/insights.ts`, never hardcoded, so it stays true as the data refreshes. Up to three sentences: what happens after the fill, smallest against largest size bucket at 30s, and pairs underwater at every horizon. A sentence is dropped, not hedged, when any number in it rests on fewer than 30 fills (the same rule that greys table cells), so the $1k and up bucket (23 fills) stays out for now. On live data: "Maker 9 captures +4.6 bps at the fill and gives it all back within 1s. Fills of $100 to $1k are at +3.7 bps by 30s, against +12.8 for fills under $10. WIF is underwater at every horizon."
* Caption under the curve explains the gap between the two lines when it is at least 2 bps (live: per fill +6.5 against −1.5 weighted at 5m, so larger fills give the edge back).
* Snapshot line: latest fill age and snapshot build age shown apart; the 30 days / all history toggle is hidden until the two windows differ; a "Partial sample" line gives the decoded share of swaps Flint lists while the queue is not empty (39% on live data).
* Byline from `web/src/site.ts` (empty fields are skipped; only the GitHub link is filled in so far). Maker account shown next to the title, shortened, linking to Solscan.
* Footer methodology: markout sign, notional weighting, the 30 fill rule, and what PnL leaves out (rebates or fees outside the match events, transaction costs, hedges elsewhere). USDC pairs only.
* Checked in a local static preview on a copy of the live snapshot (re-sorted the way the new export sorts) at 1920px and phone width. Clippy 0 warnings, 40 tests pass, typecheck clean.
* Stopping point for the demo. Centered the main column on screens 1640px and wider (maker list in the left margin). Added a note under the maker list explaining "unpriced". README: live link, headline described rather than pinned to old numbers, and known limits (Binance only pricing, USDC pairs only, partial sample, what PnL leaves out). Deferred: stablecoin pricing, a venue wide view, a QQQ feed, hourly refresh.
* Latest fills: when a maker has fills on priced pairs, the table now lists only those (picked before the 50 row limit, so it stays full) and says how many unpriced fills were left out. On maker 9 the table had been mostly n/a rows from SKR, POPCAT, ME and stablecoin fills. Makers with no priced fills keep their full table. `recent_fills` returns `RecentFills { fills, unpriced_left_out }`; the API and the export pass both through.

### 2026-12-04 (venue wide view, decode order)

* Decode coverage: the queue now runs oldest first (Store::pending, ORDER BY ts_us ASC). Everything older than the snapshot delay is older than everything newer, so the visible window decodes from its oldest end before any newer swap. Before, it ran newest first, so runs spent their 6,000 transactions inside the hidden 7 days and only about 12% of the visible window was decoded. Run size and rate are unchanged (--max-decode 6000, --rps 3); no new services or dependencies. Test: queue_runs_oldest_first_so_the_visible_window_fills_before_newer_swaps.
* Coverage line: "X% of swaps decoded for <date range>", from the window's own queue counts (the export trims the queue to the visible window first), rounded down so an unfinished window never reads 100%.
* The site no longer singles out a maker. Removed: per maker pages and files, the Makers list, maker numbers and labels, per maker PnL (and pnl.rs), the per maker price chart, and the maker field in the API's live events. ?maker=N is dropped from the URL and the overview loads. API: /api/overview, /api/coverage, /api/health, /api/live. Static files: meta.json, <window>/overview.json, <window>/coverage.json.
* Anonymity guard, first version (replaced later the same day, see the follow-up below): a pair or size bucket needed at least 3 distinct makers and no maker above 70% of its notional, with a fixpoint over pairs and sizes. Coverage pairs no longer carry notional. The export fails if any written file contains a maker wallet the database knows.
* Dropped the price chart: it plotted fills of one maker, and a venue wide version would show fills of hidden pairs. lightweight-charts is left in package.json (removing it means touching the lockfile) but no longer imported.
* Headline is built from the venue report: "Across all makers on Flint, fills keep +X bps at the fill and Y bps at 5m; fills over  give back Z bps within 30s." Clauses resting on fewer than 30 fills are dropped.
* Committed snapshot (data/flint.db) has only 4 active makers, so the local view differs from the hosted one.

### 2026-12-04 (guard replaced: 2 makers per pair)

* Problem: after the first version went live the page was empty. The hosted overview.json had 15,428 fills from 5 makers, and the 3 maker, 70% share rule held back all 5 priced pairs (ORCA 4,268, RENDER 626, BOME 403, WIF 212, WSOL 61 fills), which also emptied the headline, the curve and the size table. The SPEC already said there were 5 makers; the rule should have been checked against that before it shipped.
* New rule (indexer/src/guard.rs, `thin_pairs`): a pair is listed when at least 2 distinct makers traded it in the visible window. No share cap, no size bucket rule, no fixpoint. Reasoning: the page has no maker labels, addresses, inventory or PnL, and the data is delayed 7 days, so a pair level aggregate does not expose one maker's book. A pair with a single maker would be that maker's book, so it is held back.
* The venue headline, the curve and the fill size buckets always pool every priced fill, including those on held back pairs. `VenueReport.shown_fills` is now `priced_fills`; `hidden` is a list of `{ pair, fills }`.
* Held back pairs sit under "Not enough makers to show" with a fill count. Their fills are left out of the pair table and the Latest fills table (counted in `left_out`), but not out of the pooled figures.
* Known leak, accepted: pooled totals minus the listed pairs equals the held back pair, so its fill count and, roughly, its notional and markouts can be recovered by subtraction. The hidden list already shows its fill count. This is consistent with the reasoning above (the figure is one pair, with no identity attached) but it is not a hard guarantee.
* Empty states: with no listed pair the page says that no pair was traded by at least 2 makers in this window and that the figures above still cover all priced fills. With no priced fills it says that none is on a pair with a Binance reference price. The old "No priced fills to show yet" is gone.
* Tests: guard (4 unit tests in guard.rs), report.rs (2), tests/overview.rs (single maker pair held back, 2 makers enough, headline and sizes still shown when every pair has one maker, no maker identity in the JSON).

### 2026-12-04 (near live: 1 hour venue delay, 24 hour pair delay)

* Delays: `SNAPSHOT_DELAY_DAYS` (7) is replaced by `VENUE_DELAY_MINUTES` (60) and `PAIR_DELAY_HOURS` (24) in `indexer/src/export.rs`. The export trims its database copy at the venue cutoff. A pair traded by fewer than 3 distinct makers in the window (counted on fills before the venue cutoff, `guard::slow_pairs`) has its fills held to the pair cutoff everywhere: pair row, pooled headline and curve, size table, latest fills, hidden pair counts, coverage counts and `meta.json` (`report::apply_delays`). The 2 maker minimum for a pair row and the "Not enough makers to show" list are unchanged and judged after the delay, so a second maker seen only in the last 24 hours doesn't list a pair yet.
* Every report carries `venue_through` and `pair_through`; each pair row carries `through` and `pair_delay`. The page shows a "Data through <time> UTC" line under the summary, the size table, the pair table (plus a "Data through (UTC)" column per row), the held back list and the latest fills. The snapshot line now reads "Venue wide figures run about an hour behind. Pairs traded by fewer than 3 makers run 24 hours behind." The coverage line is unchanged and refreshed each run. The local API (no delay) shows none of these lines.
* Known limit: when a pair goes from 2 to 3 makers, its last 23 hours appear at once. If the third maker's share in that span is small, most of the jump belongs to the other two; the 3 maker rule doesn't guard the size of each maker's share.
* Decode order: each run makes the decode cursor if it has none (at the newest swap already queued, so the existing queue counts as backlog), lists new swaps, then plans: every pending swap after the cursor, oldest first, then the backlog at or before the cursor and inside the visible window, oldest first, at most `MAX_DECODES_PER_RUN` (600) in all (`Store::decode_plan`). After the new swaps are tried the cursor moves to the last one taken (`Store::advance_decode_cursor`, never backwards). A new swap whose RPC call failed stays pending with an attempt counted and is retried as backlog; after 5 failed runs it is skipped. Swaps the RPC returns null for stay `missing`, counted apart.
* RPC: JSON-RPC errors that mean rate limiting or an unhealthy node (codes 429, -32429, -32005, -32603, or a "rate limit" or "too many requests" message) are retried with the existing backoff instead of failing at once. A run stops decoding after 20 RPC failures in a row (`MAX_RPC_FAILURES_IN_A_ROW`) and then keeps the cursor where it was.
* Schedule: `.github/workflows/snapshot.yml` runs at `7,37 * * * *` (was `0 6 * * *`), job timeout 45 minutes (was 120), `--max-decode` dropped from the workflow so the 600 default applies. Data runs already queue behind each other in one concurrency group. The repo is public, so standard runners cost nothing; GitHub may delay scheduled runs under load and disables schedules after 60 days without repo activity. Cloudflare Pages lists 500 builds a month on the free plan and doesn't say whether direct uploads count; 30 minute deploys are about 1,440 a month.
* Tests (55 pass): `guard` slow pair rule; `tests/overview.rs` venue cutoff, 2 maker pair held to the pair cutoff in every figure and in coverage, a pair moving from 2 to 3 makers, a second maker seen only inside the pair delay; `tests/idempotency.rs` new swaps before backlog, the per run cap across both, the cursor never moving back, a failed new swap retried as backlog, and two overlapping runs of the same batch giving the same fill count; `rpc` transient error rule. Clippy clean, web typecheck clean.
* Not done here: no run against real data and no browser check. C: was full during the session, so builds and test output went to `D:/dev/flint-markouts/target` as section 11 says.

### 2026-12-04 (cleanup after near live)

* Headline pair rule: each pair row carries `nameable` (`guard::may_name`: 3+ distinct makers and 30+ fills, `MIN_MAKERS_TO_NAME` and `MIN_FILLS_TO_NAME`). The report's `underwater` list holds nameable pairs below zero at every horizon with 30+ fills behind each; `web/src/insights.ts` names only those. When none qualify the headline uses only the all makers curve and fill size figures. The "WSOL is underwater at every horizon" sentence (2 makers, 63 fills) is gone.
* Stablecoin pricing: `PriceSource::Peg` (label `peg:1.0`, no Binance symbols, `Reference::Fixed(1.0)`) for USDT/USDC, USD1/USDC, PYUSD/USDC, USDE/USDC and USDG/USDC. EURC/USDC is `ViaUsdt("EURUSDT")`. The Binance ref column shows "peg ref" with a tooltip. QQQX, POPCAT, SKR, ME and GRASS stay unpriced. Peg pairs go through the same 2 maker listing rule and 3 maker delay rule as every other pair, and their fills now count in the pooled curve and size table.
* Horizons: the headline and the All makers summary both quote the fill and 5m (`HEADLINE_HORIZON` = 300 in `insights.ts`, also used for the size comparison), so the numbers match.
* Fill size table: `by_size` keeps only buckets with 30+ fills; `size_buckets_hidden` counts buckets with 1 to 29. The page adds "<n> bucket(s) hidden, under 30 fills." under the table. The pooled curve still covers every priced fill.
* One date window: `coverage.json` (and `/api/coverage`) carries `window: { start, end }` (`report::data_window`). Start is the oldest listed swap in the window, or an older published fill if one exists, which can't happen today since fills come from listed swaps; end is the venue cutoff, or the newest swap or fill without delays. The page states it once near the top: "Window: <start> to <end> (UTC). Collection, decoding and every figure below start on the same date." The All makers summary and the coverage sentence no longer carry their own dates, and `collecting_since` is gone from `meta.json` and the snapshot line.
* Data through: said once, on the same top line (venue time plus the time for pairs with fewer than 3 makers). By pair repeats it, with the per row column, only when its rows have different cutoffs; that note therefore only says "3 or more makers" when such a pair is listed. The lines under the summary, size table, latest fills and held back list are gone.
* Tests (62 pass): `guard` naming rule (2 maker pair never named, 3 maker pair under 30 fills never named); `prices` peg and EURC sources; `tests/overview.rs` headline naming end to end, peg markouts against 1.0 with no price series, peg pairs on the listing and delay rules, small size buckets hidden and counted, and one date window shared by coverage and the priced figures. Clippy clean, web typecheck and lint clean (one existing LiveFeed warning).
* Not done here: no run against real data and no browser check. EURUSDT prices are fetched on the next scheduled run.

### 2026-12-05 (stablecoin pricing, live data gap)

* Grid: the Spot theme's 48px background grid is gone; the page uses the plain paper colour in every theme.
* Pricing: `PriceSource::Peg` and `Reference::Fixed` are removed. USDT/USDC is `PriceSource::Inverse("USDCUSDT")` (label `binance:1/USDCUSDT`, shown as "1/USDCUSDT"), `Reference::Inverse`, same staleness rule. USD1, PYUSD, USDE and USDG against USDC are `prices::STABLECOIN_PAIRS`: no reference, no markouts. The report's `stablecoins` rows carry makers, fills, notional, `spread_to_one_bps` (notional weighted average fill price minus $1.00, total quote over total base), `through` and `pair_delay`, under the same 2 maker listing rule and 3 maker delay rule. A single maker stablecoin pair goes to the held back list (`HiddenPair.stablecoin`). Stablecoin fills feed no pooled figure (headline, curve, All makers summary, size table) and stay out of Latest fills (counted in `left_out`). The page adds a "Stablecoin pairs" table with "Spread to $1 (bps)".
* EURC n/a: the EURUSDT x USDCUSDT join was correct; EURUSDT history had never been fetched. EURC was priced in df3b905, and the only run since was a UI only push run, which skips indexing and so never fetched prices. Binance has EURUSDT with 1,000+ trades an hour (EURCUSDT doesn't exist). Fix: UI only runs (`--no-index`) now fetch missing Binance prices too (no RPC, nothing saved), and the next data run saves them. Test: the join with EURUSDT every 3s and USDCUSDT every 7s on different seconds, and all n/a when EURUSDT has no history.
* Latest fills gap: a decoding gap, not the table cutoff. The hosted snapshot of Dec 5 04:50 UTC had every fill (all pairs) ending Dec 4 08:31 while swaps were listed through Dec 5 03:43. Since the 30 minute schedule went in (Dec 4 21:28 UTC) GitHub ran one scheduled data run (Dec 5 03:01); the rest were UI only pushes. That run listed about 20 hours of new swaps and took the 600 oldest of them, which ended at 08:31. Fix: new swaps are decoded newest first (`Store::decode_plan`), the backlog gets nothing until every new swap fits, and the cursor moves only then (`fresh_left` > 0 keeps it). Tests: the plan with more new swaps than the cap, and Latest fills showing the newest fills each pair's delay allows (3 maker pair to the venue cutoff, 2 maker pair to the pair cutoff, newest first).
* Run counts: migration `0006_decode_runs.sql`. Each update records new swaps listed, new swaps planned, left over and decoded, backlog planned and decoded, failures (RPC errors, decode errors, missing), new fills, pending in the window afterwards, wall time and whether it stopped early. Logged as one "run summary" line, appended to the GitHub job summary, and published in `meta.json` as `runs` (last 10, counts only).
* Throughput (estimate; `runs` will give measured numbers from the next data run): the one run on the new code decoded the cap, 600 swaps, and its whole job took 7m14s. The 30 day window listed 199,582 swaps (about 6,650 a day on average); the user saw pending grow 88k to 105k across the 20 hours between the last two data runs, which suggests closer to 20,000 a day recently. Budget: Helius free plan, 1M credits a month, 1 per getTransaction, about 33,000 a day, so at most about 690 per run at 48 runs a day. To clear 105k pending within 7 days needs 105,000 + 7 x new per day decodes: at 6,650 a day that is 21,700 a day, 452 per run at 48 runs (600 covers it); at 20,000 a day it is 35,000 a day, over the free plan, so catching up would take about 9 days at the full 690 per run. The cap stays at 600. The binding limit today is GitHub skipping scheduled runs: at 1 run a day no cap inside the plan keeps up.
* Money: `usd()` is compact everywhere ($1.4M, $14M, $893k, $13k, $1.2k, $250, $2.50); a value that rounds up to the next unit moves to it.
* Tests (67 pass): `prices` USDT source and the inverse reference moving with USDCUSDT; `tests/overview.rs` USDT markouts changing with USDCUSDT across horizons, stablecoin pairs never feeding the headline, curve or size table, stablecoin listing and delay rules, the EURC join, Latest fills cutoff; `tests/idempotency.rs` newest first new swaps with a cap smaller than the new swaps, run counts kept newest first. Clippy clean, web typecheck and lint clean.
* Not done here: no run against real data and no browser check.

### 2026-12-05 (external trigger)

* `worker/`: a Cloudflare Worker with a cron trigger (`7,37 * * * *`) that POSTs a `workflow_dispatch` for `snapshot.yml` on `main` with a fine-grained GitHub token (`GH_DISPATCH_TOKEN`, Actions: read and write on this repository only, stored as a Worker secret). No public URL (`workers_dev = false`). A failed dispatch throws, so it shows in the Worker's cron logs. Tests: `node --test` in `worker/` (dispatch URL, method, auth and body; a 401 throws; a missing token throws).
* `.github/workflows/trigger-worker.yml`: tests and deploys the Worker with the existing `CLOUDFLARE_API_TOKEN` (which now also needs Workers Scripts: Edit) on any push that changes `worker/`, or by hand. Nothing is installed locally.
* `snapshot.yml`: GitHub's schedule stays as a fallback. A new `gate` job skips a scheduled run when a `workflow_dispatch` run was created in the last 45 minutes. The concurrency group moved from the workflow to the `snapshot` job, so a skipped fallback run never takes a dispatched run's place in the queue.
* Daily budget: `DAILY_DECODE_BUDGET` = 30,000 (env or `--daily-budget`), in `indexer/src/export.rs`. Before each update the cap is `min(MAX_DECODES_PER_RUN, budget - planned in the last 24 hours)` from `decode_runs` (`export::run_cap`, `Store::planned_since`), so duplicate or extra runs can't push RPC use past the Helius free plan (about 33,000 credits a day). Tests: `run_cap` unit test, `planned_since` summing only the last day's runs.
* Tests: 69 Rust tests pass, 3 Worker tests pass; clippy clean. Not done here: the Worker is not deployed (needs `GH_DISPATCH_TOKEN` and the Workers permission on the Cloudflare token), and nothing has run against real data.

### 2026-12-05 (headline polish, freshness, zero format)

* Pair callouts: `report::callouts` replaces `underwater`. A pair is named only when it is nameable (3+ makers, 30+ fills) and every horizon, each with 30+ fills, is at least `CALLOUT_MIN_BPS` (1.0) below zero (`underwater`) or above it (`winning`, new: "X keeps at least 1.0 bps at every horizon."). Otherwise no pair is named. USDT at -0.0 everywhere is no longer called underwater.
* Narrative: `report::size_story` compares the smallest and largest shown size buckets at 5m (`STORY_HORIZON_S`), each needing 30+ fills there: `larger_worse` when the largest is at least 2 bps below the smallest, `larger_better` when 2 bps above, else `neutral`; `None` with fewer than two shown buckets. The curve note (`insights.ts` `curveGap`, now at 5m) says "small fills keep their edge and larger fills give it back, which fits larger takers being better informed" only for `larger_worse` with the per fill average above the notional weighted line, and "larger fills did better than small ones here" only for `larger_better` with the lines the other way. Otherwise it gives the two numbers alone, or nothing when they are within 2 bps. The headline's size sentence reads the same `size_story` and gives numbers only ("hold up better" is gone).
* Freshness: `coverage.json` carries `newest_decoded` (newest decoded swap before the venue cutoff, `Store::newest_decoded`; a swap time is public chain data and names no pair or maker) and `decoding_behind` (`report::decoding_behind`: more than `DECODE_BEHIND_S`, 2 hours, before the venue cutoff, or nothing decoded; against the newest listed swap in the local API). The top line adds "Newest decoded fill <time> UTC." and, when behind, a second line "Decoding is behind; newer fills are still queued."
* Numbers: `bps()` prints "0.0" for anything that rounds to zero (never "−0.0" or "+0.0"), and `tone()` treats those as flat. The stablecoin spread uses one decimal like the rest of the page.
* Tests: Rust 73 pass (callout threshold with USDT at -0.0, a horizon at 0.9 bps, exactly 1.0 bps, winning, 2 makers, 29 fills; size story at 2.0 and 2.1 bps gaps, thin largest bucket, one bucket; decoding behind at 7,200 and 7,201 seconds; coverage `newest_decoded` before the cutoff). Web: new `npm test` (`node --test` with type stripping, no extra installs), 5 pass (zero formatting, flat tone at zero, one decimal stablecoin spread, the freshness line and note, compact money). Clippy clean, web typecheck and lint clean.
* Not done here: no run against real data and no browser check.

### 2026-12-05 (14 day window, size caption, ex USDT line)

* Window: `export::DEFAULT_WINDOW_DAYS` = 14 is the `--days` default and `snapshot.yml` passes `--days 14`. `export::window_start` (14 days before the venue cutoff) sets the snapshot's rolling window (`14d`, "Last 14 days"), and the decode backlog and `pending_after` use the same start, so queued swaps older than it are never planned. Listing also looks back 14 days. The page reads the default window from `meta.json`; `api.ts` starts at `14d`.
* Decode cap: kept at 600. Math: Helius free plan 1M credits a month, 1 per getTransaction, 10 per run for the maker account refresh, 48 runs a day. 690 gives (690 + 10) x 48 x 31 = 1,041,600 (1,008,000 in a 30 day month), over the plan with no room for retries; 600 gives 907,680. The daily budget (30,000, or 930,000 in 31 days) would also cut 690 to 625 a run. Compile time asserts in `export.rs` fail the build if either constant outgrows the plan.
* Fill size caption: `insights.ts` `sizeCaption` says "Larger fills give back more here" with the two buckets' 5m figures only when `size_story` is `larger_worse` (largest shown bucket at least 2 bps below the smallest at 5m), the rule the narrative uses. Otherwise "All makers, notional weighted, priced pairs only. Each row pools the fills in that size range."
* Ex USDT line: the report's `overall_ex_usdt` is `overall` without USDT/USDC, built with the same `combine` over the other priced pairs (`report::overall_without`). `None` when USDT/USDC has no scored fill in the window. The page shows "Excluding USDT/USDC: +x bps at the fill, +y bps at 5m" under the All makers summary, and hides it when the field is null.
* Tests: Rust 76 pass (default window start, swaps before the 14 day start dropped from the backlog and pending count, the ex USDT figure matching `combine` over the other pairs and hidden when USDT is absent or unscored). Web 8 pass (caption only claims larger fills give back more on `larger_worse`, ex USDT line text and hiding, no em dashes). Clippy clean, web typecheck and lint clean (one existing LiveFeed warning).
* Not done here: no run against real data and no browser check. The first data run after this lists and exports 14 days; the old `30d` folder is replaced since the export swaps the whole output folder.

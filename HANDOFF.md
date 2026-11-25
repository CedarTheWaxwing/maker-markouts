# Handoff: Flint maker markouts

A small public web app that shows how good a Solana market maker's fills on **Flint Spot** were: a markout curve, PnL per pair, inventory over time, and every fill on a price chart. It exists to support an application to Flint Labs (full stack engineer) by proving, in their stack, the skills the role asks for.

Owner: [your name]. Started from a planning conversation in the Hyerlo repo (`C:\Projects\hyerlo`).

## 1. Why this project

Flint Labs is hiring a full stack engineer (Rust for backend and on chain, React and TypeScript for frontend). My background is Hyerlo, a crypto trading journal: a custom WebGL chart engine, a Go plus ClickHouse candle pipeline, and perps exchange sync. The two gaps against the listing are **Rust** and **Solana**. This project closes both with real work on Flint's own product, and gives me something concrete to send the founders.

What it must show, mapped to the listing:

| Listing asks for | This project shows it with |
| --- | --- |
| Rust for backend and on chain systems | The fill decoder and indexer, written in Rust |
| React and TypeScript frontend | The whole web app |
| Trading interfaces, charts, real time market data | Fills on a price chart, markout curve, live updating view |
| Solana wallet flows (bonus) | Optional "connect wallet to view your own fills" |
| Low latency, performance, data intensive apps | Fast decoding, smooth chart with many fills, efficient queries |
| Market making, prop AMMs (bonus) | Markouts are the core metric makers use to judge fill quality |

## 2. What Flint is (verify against flint.trade before relying on it)

* **Flint Spot** is live on Solana mainnet. Professional market makers plug their pricing and risk models into a prop AMM. Flint's client libraries, servers and on chain matching engine handle gas, priority fees, transaction landing and pro rata fills, and route quotes to aggregators: Jupiter, DFlow, OKX and Titan.
* **Flint Perps** is an on chain order book perps exchange with cross margin and multi asset collateral. Not live; a mainnet closed alpha is planned by the end of 2026.
* Backed by DRW Labs. Team from Jump Trading, Jito, dYdX, Drift, Anza and Coinbase. Reports list Joshua Watts and David Gorski (CTO) as cofounders.

Takers mostly reach Flint through aggregators, so the people who care about Flint fills directly are **makers**. That's why this is a maker tool, not a trader journal.

## 3. Goal and non goals

**Goal:** paste any maker wallet (or pick a known one) and, within seconds, see:

1. **Markout curve:** average markout in basis points at +1s, +5s, +30s, +1m and +5m after each fill, weighted by notional, overall and per pair.
2. **Fills:** a table plus fill markers on a price chart (buys and sells colored, sized by notional).
3. **PnL per pair:** realized and mark to market, plus inventory over time.
4. **Coverage line:** how many fills were decoded and over what time range, so the numbers are honest.

**Non goals (for v1):**

* No accounts, logins or billing. Public on chain data only.
* No trading, quoting or signing transactions on anyone's behalf.
* No Flint Perps (not live).
* Not affiliated with Flint. Don't use their logo or present it as an official Flint product.

## 4. Markout definitions

For a maker fill at price `p`, notional `n`, and maker side `s` (+1 if the maker bought, −1 if the maker sold), with reference mid price `m(t)`:

* **Markout at horizon Δ (bps):** `s × (m(t + Δ) − p) / p × 10,000`
  * Positive: price moved in the maker's favor after the fill (good fill).
  * Negative: adverse selection (the taker knew something).
* **Spread capture (Δ = 0):** the same formula using `m(t)`.
* **Aggregate:** notional weighted mean per horizon, overall and per pair. Show the fill count next to each number.
* Horizons: 0, 1s, 5s, 30s, 1m, 5m (make this list configurable).

## 5. Architecture

```
Solana RPC (Helius or similar)
        │  signatures + transactions for a wallet / Flint program
        ▼
Rust indexer (decode Flint fills) ──► Postgres or SQLite (fills, cursors)
        │
Reference prices (Pyth, Binance trades, or Jupiter quotes) ──► price store (per second)
        │
Rust or TS API (fills, markouts, PnL per wallet)  ──►  React + TypeScript app
                                                        (chart, markout curve, tables,
                                                         optional Solana wallet connect)
```

Components:

1. **Indexer (Rust).** Given a wallet, page through its transaction signatures, fetch transactions, keep only those that touch the Flint program, and decode fills: pair, side, size, price, slot, block time, transaction signature. Store a cursor per wallet so re-runs are incremental and idempotent (unique key on signature + instruction index).
2. **Price reference.** Per second mid prices for each pair across the fill window. Pick one source and record it on every markout so results are reproducible.
3. **API.** Endpoints such as `GET /wallets/:address/fills`, `/markouts?horizons=…`, `/pnl`. Markouts are computed in the API (or precomputed at index time) and cached per wallet.
4. **Web app (React + TS).** Single page: wallet input, summary cards, markout curve, PnL per pair, inventory chart, fills on a price chart, fills table. Optional wallet connect fills in the address.
5. **Deploy.** Docker images on Google Cloud Run (same as Hyerlo), or any simple host. One public URL.
6. **Live mode (optional toggle).** The Rust backend subscribes to the Flint program's logs over Solana's websocket and pushes new fills to the page over WebSocket or SSE, so fills and markouts update as they happen. Covers the listing's "low latency data streaming" and "real time market data". Off by default; turn it on for the demo video and when sending the DM.

### Stack

| Layer | Choice |
| --- | --- |
| Indexer | Rust, tokio, Solana JSON RPC (`solana-client` or `reqwest`), `borsh` or Anchor for decoding |
| Storage | Postgres via `sqlx` (SQLite fine for local work) |
| Price reference | Pyth or Binance trades, stored per second |
| API | Rust, `axum` |
| Frontend | React, TypeScript, Vite; `lightweight-charts` (or the Hyerlo engine if it works outside Vue); `@solana/wallet-adapter` for optional connect |
| Deploy | Docker on Google Cloud Run |

Not covered by this project: writing on chain programs (Anchor). That would be a separate small project; mention it honestly in the DM.

### Budget: free tiers only

This is a demo, so everything runs at $0. Prices quoted from memory, check them when signing up.

* **RPC:** Helius (or similar) free tier. Backfill a limited window (for example the last 7 days) for one or two maker wallets, store the results, and serve pages from the database, never from RPC per visit.
* **Postgres:** Neon or Supabase free tier.
* **API and web:** Cloud Run, scales to zero, stays inside the free tier at demo traffic.
* **Live mode:** needs an always on process, so keep it as a toggle, or run it on a free tier e2 micro VM.
* **Prices:** Binance public API and Pyth, both free.
* **Domain:** none; use the `run.app` URL.

If the free RPC tier is too slow for the backfill, the fallback is one paid month (about $49), but try shrinking the window first.

## 6. Open questions to answer first (day 1)

1. **Can Flint fills be decoded?** Need the Flint Spot program ID and the instruction or event layout (an Anchor IDL if there is one). Check their docs, GitHub and on chain IDL. If none is public, decode from observed transactions, or ask Flint (a natural reason to contact them).
2. **Which wallets are makers?** Find maker wallets from the program's transactions so the demo has a good default.
3. **Reference price source** at one second resolution for short horizons. Options: Pyth on chain prices, Binance spot trades for the same asset, Jupiter quote mids. One minute candles are too coarse for +1s and +5s.
4. **RPC limits.** Provider rate limits and history depth for `getSignaturesForAddress` and `getTransaction`. Plan paging and backoff accordingly.

If question 1 fails outright, fall back to markouts for a maker's fills on another Solana venue with a public layout, and keep the Flint framing for later.

## 7. Plan (about 4 to 6 days)

| Day | Work | Done when |
| --- | --- | --- |
| 1 | Answer the open questions. Scaffold repo: `indexer/` (Rust), `web/` (React + TS + Vite), `docs/` | Program ID and layout known; one real fill decoded by hand |
| 2 | Rust indexer: paging, decoding, idempotent storage, cursor per wallet, rate limit backoff | Re-running for a maker wallet adds no duplicates; unit tests on decoding |
| 3 | Price reference ingest and markout computation, with unit tests on the formula | Markout curve numbers for one wallet, checked by hand for a few fills |
| 4 | API plus React page: summary, markout curve, fills table | Paste a wallet, see real numbers |
| 5 | Price chart with fill markers, PnL per pair, inventory, coverage line, optional wallet connect | Smooth with thousands of fills |
| 6 | Deploy, README with an architecture diagram, 90 second demo video | Public URL works from a fresh browser |

## 8. Lessons to carry over from Hyerlo

* **Idempotent, incremental ingestion.** Unique keys plus a stored cursor, so re-runs and crashes never double count. Scan for gaps instead of trusting the newest stored row.
* **Respect venue limits.** Pace requests globally, back off on 429, retry a bounded number of times.
* **Record the data source** on derived numbers (Hyerlo stores candle source priority) so results are explainable.
* **Show coverage honestly** ("412 of 430 fills decoded"), the way Hyerlo's Run Kept and R Multiple widgets do.
* **Chart engine reuse:** Hyerlo's engine (`components/trades/hyerlo-chart/engine/ChartEngine.ts`, `WebGLBackend.ts`) is TypeScript. It may be usable outside Vue behind a React wrapper, but how much depends on Vue hasn't been checked. If it's tightly coupled, use a lightweight chart library for v1.

## 9. Definition of done

* Public URL; a reviewer sees real data for a default maker wallet within seconds, no login.
* Rust indexer with tests for decoding and idempotency; markout math tested.
* README: what it is, architecture diagram, data sources, the markout formula, known limits, and a clear "not affiliated with Flint" note.
* A 60 to 90 second demo video.
* A short DM to the Flint CTO or founder linking the app, the video and the repo, offering a paid trial task.

## 10. Writing style for this project

No em dashes, en dashes or hyphens as punctuation in docs, UI copy or commits; use commas, periods, colons or parentheses. Keep `-` only in code, paths, URLs and required formats.

## Sources

* Flint Labs on Solana Jobs: https://jobs.solana.com/companies/flint-labs
* Flint Trade launches on chain prop AMM: https://solanacompass.com/news/flint-trade-launches-on-chain-prop-amm-for-solana-spot-market-makers
* Flint Trade joins Frontier Traders: https://solanacompass.com/news/flint-trade-joins-frontier-traders-as-an-official-solana-market-maker-venue
* Flint site: https://flint.trade/

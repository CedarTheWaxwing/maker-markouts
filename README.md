# Flint maker markouts

Where the price went after each Flint Spot market maker's fills: a markout curve per maker, fills on a price chart, realized PnL, all decoded from public Solana data.

**Live demo:** [maker-markouts.pages.dev](https://maker-markouts.pages.dev)

**60 second video:** _link coming_

**Headline:** maker 9 earns a few bps at the fill, but its larger fills give that edge back within seconds while its small fills keep earning: larger takers tend to know where the price is going. The live page writes its headline from the current data and leaves out any claim resting on fewer than 30 fills.

**Data:** the hosted page is a static snapshot refreshed daily at 06:00 UTC. It shows the last 30 days by default; an "All history" toggle appears once more than 30 days have been collected. Flint's own API keeps about 30 days, so the collected history grows past what Flint offers.

Built as a portfolio piece for the Flint Labs full stack engineer role. **Not affiliated with Flint Labs.**

![Maker 9's markout curve and price chart](docs/screenshot.png)

## What it found

From the first week of data (Nov 2026, before the hosted snapshot). Over 7 days of ORCA/USDC (nearly 4,000 fills), maker 9 earns spread: **+6.2 bps** at the fill and **+5.3 bps** a minute later, notional weighted. The plain average per fill is far higher (+11.7 and +24.0 bps), so its small fills do well and its large fills do noticeably worse. Split by size, fills under $100 earn about +7 to +9 bps at the fill and +23 to +34 bps a minute later, while fills of $100 to $1k start at +7.5 bps and fall to about zero within 30 seconds: larger takers tend to know where the price is going. Maker 5 on WSOL/USDC sits at about **−2 bps** at every horizon, which looks like a steady pricing offset rather than adverse selection.

## Run locally (live mode)

Needs [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 20 or later. The repo includes a 12 MB snapshot of the indexed data (`data/flint.db`), so there is nothing to backfill.

```powershell
.\scripts\start.ps1
```

```sh
./scripts/start.sh
```

The first run builds the API and the page (a few minutes), then serves both at http://127.0.0.1:8080. Later runs start in seconds. Add `-Live` (or `LIVE=1`) to follow Flint's live fill stream; new fills are decoded on chain and appear in the sidebar.

## What's on the page

* Maker list with each maker's markout at 1 minute; makers are shown as "Maker N" only, never by wallet
* Markout curve at 0, 1s, 5s, 30s, 1m and 5m: notional weighted, with the plain average for comparison
* The same markouts split by fill size (under $10 to $1k and up); figures resting on fewer than 30 fills are greyed
* Fills on the reference price, realized PnL per pair, and the latest fills with Solscan transaction links
* Coverage line stating how much was decoded and what is priced

Priced pairs: ORCA, WSOL, WIF, BOME, RENDER and PUMP against USDC. Stablecoins, tokenized stocks and tokens without a Binance market are listed but not scored.

## How it works

```
Flint public API             Solana RPC              Binance public data
(fill list, live stream)     (getTransaction)        (trades, per second)
        │                          │                          │
        └──────────►  Rust indexer: decode maker fills  ◄─────┘
                                   │
                                   ▼
                        SQLite (fills, prices, makers)
                                   │
                                   ▼
                  Rust API (axum)  ──►  React page (Vite)
                  markouts on read      SVG curve, lightweight-charts
```

1. **List.** Flint's public API lists fill signatures per pair.
2. **Decode.** The indexer fetches each transaction and decodes Flint's own event log: the program calls itself with tag `8`, and each `matchV2` event names the maker, the spots and the exact atoms. Tests check on real mainnet transactions that maker amounts plus the fee equal what the taker paid.
3. **Price.** Binance trades are bucketed per second; USDT markets are converted to USDC at the same second (USDT traded about 12 bps above USDC).
4. **Serve.** The API computes markouts and PnL on request; the page draws them.

Makers are numeric IDs on chain, not wallets. The indexer stores each maker's account and keys for internal use, but the page and the exported files never include them.

## Markout

For a maker fill at price `p`, maker side `s` (+1 bought, −1 sold) and reference price `m(t)`:

```
markout(Δ) = s × (m(t + Δ) − p) / p × 10,000   (bps)
```

Positive means the price moved the maker's way. `m(t)` is the last Binance trade in the latest second at or before `t`, not a true mid; prices older than 60 seconds are not used. Fill times are Solana block times (1 second).

## Hosted snapshot (static mode)

The page can also run with no server: `flint-indexer export` updates the database incrementally (new pairs, new fill signatures, decoding, maker accounts, Binance prices), then writes the same JSON the API serves into `web/public/data`. The page built with `VITE_DATA_MODE=static` reads those files instead of calling the API. Live mode is off there, and a line under the title says the data is delayed and how fresh it is.

```powershell
cd indexer
cargo run --release --bin flint-indexer -- export --days 30 --out ../web/public/data
cd ../web
$env:VITE_DATA_MODE = "static"; npm run build    # dist/ is the whole site
```

Output: `meta.json`, then per window (`30d`, `all`): `makers.json`, `coverage.json`, `maker/<id>.json` (markouts, size buckets, realized PnL, recent fills) and `chart/<id>/<pair>.json`. The snapshot is built from a trimmed copy of the database: only fills older than `SNAPSHOT_DELAY_DAYS` (7, in `indexer/src/export.rs`), and no maker wallet addresses. Numbers are rounded to 6 significant digits, no file may exceed 2 MB, and the folder is replaced only after every file is written. Useful flags: `--pairs ORCA/USDC,WSOL/USDC` to index a few pairs, `--no-index` to export the database as it is, `--max-decode` to cap one run.

### Daily refresh on GitHub Actions and Cloudflare Pages (free)

`.github/workflows/snapshot.yml` runs daily at 06:00 UTC (and on demand). It restores the database from the Actions cache, runs the export, saves the database under a new cache key, builds the page in static mode and deploys `web/dist` to Cloudflare Pages. If anything fails, nothing is deployed and the previous snapshot stays live. If the cache is gone (first run, or unused for 7 days), it starts from the committed `data/flint.db` and catches up; tick **fresh** when running it manually to test that path.

A push to `main` that changes `web/` runs the same workflow in UI only mode: it exports from the cached database with `--no-index` (nothing new is fetched), builds and deploys the page, and saves nothing back, so a page change is live in a few minutes. If no cached database exists it stops rather than deploy the older committed data.

One time setup:

1. **Solana RPC.** Create a free key at [Helius](https://www.helius.dev). The public RPC is too slow for daily catch up.
2. **Cloudflare.** In the dashboard: Workers & Pages, Create, Pages, Upload assets, and name the project `maker-markouts` (upload any placeholder file once; the workflow replaces it). Then My Profile, API Tokens, Create Token, with the **Cloudflare Pages: Edit** permission. Note your Account ID from the Workers & Pages overview.
3. **GitHub.** In the repo: Settings, Secrets and variables, Actions, and add three repository secrets: `SOLANA_RPC_URL` (the Helius URL with its key), `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`. If the Pages project has another name, add a repository variable `CF_PAGES_PROJECT`.
4. **First run.** Actions, Daily snapshot, Run workflow. The first catch up decodes at most 20,000 transactions per run, so a full 30 days across every pair can take a few daily runs.

Costs stay at zero: Actions minutes are free for public repos (2,000 a month for private; a run takes roughly 5 to 15 minutes), Cloudflare Pages' free plan has unlimited bandwidth and 500 deploys a month, and the Helius free tier covers the daily volume. Secrets are only read from GitHub secrets; the indexer never prints the RPC URL.

## Working on it

```powershell
cd indexer
cargo test                                  # 33 tests: decoder, prices, markouts, PnL, idempotent storage
cargo run -- backfill --pair ORCA/USDC      # list and decode fills into indexer/data/flint.db
cargo run -- prices --pair ORCA/USDC        # fetch Binance prices around those fills
cargo run -- markouts --maker 9             # print markouts in the terminal

$env:PORT = "8787"                          # the dev page forwards /api here
cargo run --bin flint-api                   # also reads DATABASE_URL and LIVE=1

cd ../web
npm install
npm run dev                                 # page with hot reload on :5173
```

The CLI and API default to `indexer/data/flint.db`, a working database of your own; set `DATABASE_URL=sqlite://../data/flint.db` to use the committed snapshot instead. The public Solana RPC throttles heavily; a free Helius key (`SOLANA_RPC_URL`) speeds up large backfills.

Decisions, data notes and a dated build log are in [`SPEC.md`](SPEC.md). The original brief is [`HANDOFF.md`](HANDOFF.md), and [`DEMO.md`](DEMO.md) is the shot list for the demo video. A `Dockerfile` and Cloud Run scripts exist in `scripts/` if it ever needs hosting.

## Known limits

* Only fills Flint's public API lists are indexed; history beyond about 30 days isn't available there.
* ORCA trades thinly on Binance, so short horizons skip some fills.
* Pricing is Binance only, so stablecoin pairs (USDT, PYUSD, USD1, USDG, USDE, EURC), QQQX and tokens without a Binance market (SKR, ME, GRASS, POPCAT) are unpriced. Makers that trade only those (7, 1 and 0 at the moment) show no markouts.
* USDC pairs only. Cross pairs such as POPCAT/WSOL are decoded and stored but left out of the reports, since every notional is in USDC.
* The hosted snapshot is a partial sample until the decode queue clears (each daily run decodes up to 20,000 transactions, newest first); the page says how much is decoded.
* PnL is price only: no rebates or fees outside Flint's match events, no transaction costs, no hedges on other venues.
* PnL is realized only, starting from a maker's first indexed fill, so it covers the fills shown, not a maker's whole book. Open positions are not published.

Not affiliated with, endorsed by, or connected to Flint Labs.

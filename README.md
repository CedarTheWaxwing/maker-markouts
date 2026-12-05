# Flint maker markouts

Where the price went after Flint Spot market maker fills, pooled across every maker: a venue wide markout curve, adverse selection by fill size, markouts by pair, and the latest fills, all decoded from public Solana data. No maker is shown on its own.

**Live demo:** [maker-markouts.pages.dev](https://maker-markouts.pages.dev)

**60 second video:** _link coming_

**Headline:** the page writes it from the current data, for example "Across all makers on Flint, fills keep +X bps at the fill and Y bps at 5m; fills over $1k give back Z bps within 5m." Larger fills tend to give the edge back because larger takers tend to know where the price is going. Any claim resting on fewer than 30 fills is left out.

**Data:** the hosted page is a static snapshot refreshed every 30 minutes. Venue wide figures run about an hour behind; fills on pairs traded by fewer than 3 makers run 24 hours behind, in every figure. It shows the last 30 days by default; an "All history" toggle appears once more than 30 days have been collected. Flint's own API keeps about 30 days, so the collected history grows past what Flint offers.

Built as a portfolio piece for the Flint Labs full stack engineer role. **Not affiliated with Flint Labs.**

## What it shows

* **Spread captured** at the fill, and the **markout** at 1s, 5s, 30s, 1m and 5m, notional weighted across all makers, with the plain average per fill as a dashed line. The gap between the two lines is size: when the weighted line sits below the dashed one, large fills did worse than small ones.
* **Adverse selection by fill size**: the same markouts split into under $10, $10 to $100, $100 to $1k and $1k and up.
* **By pair**: fills, notional, markouts, the number of makers that traded it, and the Binance reference used.

## Who is hidden

No page, file or API response carries a maker ID, a maker wallet or per maker PnL. Old `?maker=N` links load the overview.

A pair is listed only when at least 2 distinct makers traded it in the visible window (`indexer/src/guard.rs`, with tests). A pair with one maker is listed under "Not enough makers to show" with a fill count and no markouts, and is left out of the pair table and the latest fills. The headline, the curve and the fill size table always pool every priced fill from all makers, including those on held back pairs.

Delays (`VENUE_DELAY_MINUTES` = 60 and `PAIR_DELAY_HOURS` = 24 in `indexer/src/export.rs`): a pair traded by 3 or more makers in the window is published an hour behind. A pair traded by fewer than 3 is published 24 hours behind, and that holds for its fills everywhere: its own row, the pooled headline, curve and size table, the latest fills and the fill counts. With 2 makers, one maker could otherwise subtract its own fills (or subtract the other pairs from the pooled totals) and read the other maker's recent numbers. The top of the page says once what time the data runs through; By pair repeats it only when its rows differ. The export also scans every file it writes for each maker wallet it knows and fails if one turns up. Transaction links stay, so anyone can look a single fill up on Solscan.

## Run locally (live mode)

Needs [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 20 or later. The repo includes a 12 MB snapshot of the indexed data (`data/flint.db`), so there is nothing to backfill.

```powershell
.\scripts\start.ps1
```

```sh
./scripts/start.sh
```

The first run builds the API and the page (a few minutes), then serves both at http://127.0.0.1:8080. Later runs start in seconds. Add `-Live` (or `LIVE=1`) to follow Flint's live fill stream; new fills are decoded on chain and appear in a "Live fills" list beside the page (without maker names).

## What's on the page

* A window line: one date range for collection, decoding and every figure, plus the "Data through" times
* A headline sentence about the venue, written from the data, at the fill and 5m. It names a pair only when 3 or more makers and 30 or more fills back it
* Markout curve at 0, 1s, 5s, 30s, 1m and 5m: notional weighted across all makers, with the plain average for comparison
* Adverse selection by fill size (under $10 to $1k and up); buckets with fewer than 30 fills are hidden and counted, and cells resting on fewer than 30 fills are greyed
* By pair: makers, fills, notional, markouts, Binance reference (USDT/USDC uses 1/USDCUSDT)
* Stablecoin pairs (USD1, PYUSD, USDE, USDG against USDC): makers, fills, notional and the average fill price against $1.00 in bps. A spread to $1, not a markout, and left out of every pooled figure
* Latest fills: time, pair, side, price, notional, markouts and a Solscan transaction link
* "Not enough makers to show": pairs and sizes held back, with fill counts only
* Coverage line: "X% of swaps decoded for <date range>", for the window being shown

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
4. **Serve.** The API computes venue wide markouts on request; the page draws them.

Each run decodes every swap listed since the last run first, newest first (a decode cursor in the database marks where the last finished batch of new swaps ended), then spends what is left of `MAX_DECODES_PER_RUN` (600, in `indexer/src/export.rs`) on the backlog inside the visible window, oldest first. When runs were missed and the new swaps outnumber the cap, the newest go first and the rest stay new for the next run, so the latest fills always land. Each run's counts (new swaps listed, new decoded, backlog decoded, failures) go to the job summary and to `meta.json` under `runs`. RPC calls are paced (`--rps 3`) and retried with backoff; a run stops decoding after 20 RPC failures in a row. Swaps the RPC no longer has are counted apart as unavailable.

Makers are numeric IDs on chain, not wallets. The indexer stores each maker's id, account and keys for internal use, but the page and the exported files never include them.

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

Output: `meta.json`, then per window (`30d`, `all`): `overview.json` (venue wide markouts, size buckets, by pair, held back groups, latest fills) and `coverage.json`. The snapshot is built from a trimmed copy of the database: only fills older than `VENUE_DELAY_MINUTES` (60), with fills on pairs traded by fewer than 3 makers held to `PAIR_DELAY_HOURS` (24), and no maker wallet addresses. Numbers are rounded to 6 significant digits, no file may exceed 2 MB, and the folder is replaced only after every file is written. Useful flags: `--pairs ORCA/USDC,WSOL/USDC` to index a few pairs, `--no-index` to export the database as it is, `--max-decode` to cap one run.

### Refresh every 30 minutes on GitHub Actions and Cloudflare Pages (free)

`.github/workflows/snapshot.yml` runs every 30 minutes, started by a small Cloudflare Worker (`worker/`, cron `7,37 * * * *`) through `workflow_dispatch`, because GitHub runs its own schedule late or not at all under load. The workflow keeps GitHub's schedule as a fallback: a scheduled run skips itself when the Worker dispatched one in the last 45 minutes. Whichever trigger fires, the indexer caps decoding at `DAILY_DECODE_BUDGET` (30,000 transactions in any 24 hours, in `indexer/src/export.rs`), so extra runs can't take RPC use past the free plan. Runs are incremental and queue behind each other, never side by side; a retried run adds no duplicate fills. It restores the database from the Actions cache, runs the export, saves the database under a new cache key, builds the page in static mode and deploys `web/dist` to Cloudflare Pages. If anything fails, nothing is deployed and the previous snapshot stays live. If the cache is gone (first run, or unused for 7 days), it starts from the committed `data/flint.db` and catches up; tick **fresh** when running it manually to test that path.

A push to `main` that changes `web/` runs the same workflow in UI only mode: it exports from the cached database with `--no-index` (nothing new is fetched), builds and deploys the page, and saves nothing back, so a page change is live in a few minutes. If no cached database exists it stops rather than deploy the older committed data.

One time setup:

1. **Solana RPC.** Create a free key at [Helius](https://www.helius.dev). The public RPC is too slow for 30 minute runs.
2. **Cloudflare.** In the dashboard: Workers & Pages, Create, Pages, Upload assets, and name the project `maker-markouts` (upload any placeholder file once; the workflow replaces it). Then My Profile, API Tokens, Create Token, with the **Cloudflare Pages: Edit** permission. Note your Account ID from the Workers & Pages overview.
3. **GitHub.** In the repo: Settings, Secrets and variables, Actions, and add three repository secrets: `SOLANA_RPC_URL` (the Helius URL with its key), `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`. If the Pages project has another name, add a repository variable `CF_PAGES_PROJECT`.
4. **First run.** Actions, Snapshot, Run workflow. Each run decodes at most 600 transactions, new swaps first, so a full 30 day backlog fills in over many runs.
5. **Trigger.** Create a fine-grained GitHub token (Settings, Developer settings, Fine-grained tokens) for this repository only, with **Actions: Read and write** and nothing else, and add it as the repository secret `GH_DISPATCH_TOKEN`. Give the Cloudflare token **Workers Scripts: Edit** as well. Then Actions, Deploy snapshot trigger, Run workflow (it also runs on any push that changes `worker/`). It tests and deploys the Worker and stores the token as a Worker secret. The Worker has no public URL; its cron runs show under Workers & Pages, maker-markouts-trigger, Logs.

Costs: standard Actions runners are free for public repos (a private repo's free allowance would not cover 48 runs a day). The Helius free plan has 1M credits a month; 48 runs a day at the 600 cap is at most 864,000 `getTransaction` calls. Cloudflare Pages' free plan lists 500 builds a month; 48 deploys a day is about 1,440 a month, so check that direct uploads don't count against it. GitHub may delay scheduled runs under load, and disables schedules in a public repo after 60 days with no repo activity. Secrets are only read from GitHub secrets; the indexer never prints the RPC URL.

## Working on it

```powershell
cd indexer
cargo test                                  # 73 tests: decoder, prices, markouts, anonymity guard, delays, decode order, cap and daily budget, headline rules, idempotent storage
cd ../web; npm test; cd ../indexer          # number, money and freshness formatting (node --test, no extra installs)
cargo run -- backfill --pair ORCA/USDC      # list and decode fills into indexer/data/flint.db
cargo run -- prices --pair ORCA/USDC        # fetch Binance prices around those fills
cargo run -- markouts                       # print venue wide markouts in the terminal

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
* USDT/USDC is priced as 1 / Binance USDCUSDT and EURC/USDC as EURUSDT / USDCUSDT. USD1, PYUSD, USDE and USDG have no Binance market and get a spread to $1 instead of markouts. QQQX and tokens without a usable Binance market (SKR, ME, GRASS, POPCAT) are unpriced: their fills are counted but not scored.
* GitHub runs scheduled workflows late or not at all under load: between the 30 minute schedule going in (Dec 4 21:28 UTC) and Dec 5 05:00 UTC only one scheduled run happened. The Cloudflare Worker trigger fixes that once it is deployed; until then the page can lag well past the delays it states.
* USDC pairs only. Cross pairs such as POPCAT/WSOL are decoded and stored but left out of the reports, since every notional is in USDC.
* The hosted snapshot is a partial sample until the decode queue clears (each run decodes up to 600 transactions: new swaps first, then the backlog oldest first); the page says what share of the visible window is decoded.
* Pairs traded by a single maker in the window are not scored on their own; they sit under "Not enough makers to show" but still count in the pooled headline and size figures.
* Figures are price only: no rebates or fees outside Flint's match events, no transaction costs, no hedges on other venues. There is no PnL view; PnL pooled across makers isn't meaningful.

Not affiliated with, endorsed by, or connected to Flint Labs.

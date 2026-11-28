# Demo video (60 to 90 seconds)

Record against the public Cloud Run URL (or local `flint-api` with `WEB_DIST` set). Phone width optional as a 5 second cut at the end.

## Setup before recording

* Default maker should load with real ORCA numbers (maker 9).
* Live mode on only if you want the feed clip; otherwise leave it off.
* Browser zoom 100%, hide bookmarks bar, use a clean profile.
* Have maker 5's admin wallet on the clipboard for the lookup beat.

## Shot list

| t | Screen | Say |
| --- | --- | --- |
| 0:00 | Masthead + makerboard | "This grades Flint Spot market makers by markout: where price went after each fill. Public Solana data, not affiliated with Flint." |
| 0:12 | Select maker 9, markout curve | "Maker 9 on ORCA. Notional weighted markout across horizons; the dashed line is the plain average so you can see small fills looking better than large ones." |
| 0:22 | By fill size table | "Split by size: small fills keep earning, $100 to $1k fills give it all back within 30 seconds." |
| 0:28 | Price chart, hover a few fills | "Same fills on the Binance reference price. Blue where the maker bought, red where it sold." |
| 0:40 | PnL table + inventory chart | "Average cost PnL per pair and inventory over the window." |
| 0:50 | Fills table, open one Solscan link | "Every fill links out on chain. Short horizons show n/a when Binance has no fresh trade." |
| 1:00 | Paste wallet → maker 5 | "Wallet lookup resolves admin and quoting keys to a maker ID." |
| 1:10 | Coverage line (and live feed if on) | "Coverage states how many fills were decoded and which pairs have a price source." |
| 1:20 | End on curve or leaderboard | "Rust indexer and API, React front end, one public URL." |

Trim to land between 60 and 90 seconds. Export 1080p; drop the file next to the README or link it from the DM later.

## Recording tips

* Do one uninterrupted take; cut dead air after.
* Do not scroll while talking over the curve; pause, then scroll.
* If live mode is on, wait for one real fill before that beat, or skip it.

# Demo video (60 to 90 seconds)

Record against the local app: run `scripts\start.ps1`, then open http://127.0.0.1:8080. Phone width optional as a 5 second cut at the end.

## Setup before recording

* The page should show at least one pair with markouts. If every pair sits under "Not enough makers to show", record against a database with more active makers.
* Live mode on only if you want the feed clip; otherwise leave it off.
* Browser zoom 100%, hide bookmarks bar, use a clean profile.

## Shot list

| t | Screen | Say |
| --- | --- | --- |
| 0:00 | Masthead + headline | "This scores Flint Spot market makers as a group by markout: where price went after each fill. Public Solana data, not affiliated with Flint." |
| 0:12 | Markout curve | "All makers combined. Notional weighted markout across horizons; the dashed line is the plain average so you can see small fills looking better than large ones." |
| 0:25 | Adverse selection by fill size table | "Split by size: small fills keep earning, larger fills give it back within 30 seconds." |
| 0:38 | By pair table | "By pair: fills, notional, markouts and the Binance reference used." |
| 0:48 | Not enough makers to show | "Pairs that only one maker traded are counted but not listed, though their fills still count in the combined figures." |
| 0:55 | Fills table, open one Solscan link | "Every fill links out on chain. Short horizons show n/a when Binance has no fresh trade." |
| 1:10 | Coverage line (and live feed if on) | "Coverage states what share of swaps are decoded for the dates shown." |
| 1:20 | End on the curve | "Rust indexer and API, React front end, runs locally with one command." |

Trim to land between 60 and 90 seconds. Export 1080p and link it from the DM.

## Recording tips

* Do one uninterrupted take; cut dead air after.
* Do not scroll while talking over the curve; pause, then scroll.
* If live mode is on, wait for one real fill before that beat, or skip it.

-- Fills on cross pairs (for example POPCAT/WSOL) were stored as if quoted in
-- USDC, with the amounts in the wrong columns. A Flint swap trades on one pair,
-- so those fills sit in transactions whose taker swap has no USDC side. Drop
-- them and queue the transactions again; the fixed decoder stores them right.
CREATE TEMP TABLE cross_txs AS
    SELECT DISTINCT signature FROM swaps WHERE taker_buy_spot <> 0 AND taker_sell_spot <> 0;

DELETE FROM fills WHERE signature IN (SELECT signature FROM cross_txs);
DELETE FROM swaps WHERE signature IN (SELECT signature FROM cross_txs);
UPDATE fill_queue SET status = 'pending', attempts = 0, last_error = NULL
    WHERE signature IN (SELECT signature FROM cross_txs);

DROP TABLE cross_txs;

-- Last trade price per second per Binance symbol (only seconds that had trades).
CREATE TABLE IF NOT EXISTS prices (
    symbol  TEXT NOT NULL,
    ts      INTEGER NOT NULL,   -- unix seconds
    price   REAL NOT NULL,
    PRIMARY KEY (symbol, ts)
) WITHOUT ROWID;

-- Time windows already fetched per symbol, so reruns skip them.
CREATE TABLE IF NOT EXISTS price_windows (
    symbol    TEXT NOT NULL,
    start_s   INTEGER NOT NULL,
    end_s     INTEGER NOT NULL,
    trades    INTEGER NOT NULL,
    PRIMARY KEY (symbol, start_s, end_s)
);

-- Spots and pairs as Flint's API lists them.
CREATE TABLE IF NOT EXISTS spots (
    id        INTEGER PRIMARY KEY,
    name      TEXT NOT NULL,
    mint      TEXT NOT NULL,
    decimals  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pairs (
    base_id   INTEGER NOT NULL,
    quote_id  INTEGER NOT NULL,
    label     TEXT NOT NULL UNIQUE,
    fee_hbps  INTEGER NOT NULL,
    PRIMARY KEY (base_id, quote_id)
);

-- Signatures listed by Flint's public fill history, waiting to be decoded on chain.
CREATE TABLE IF NOT EXISTS fill_queue (
    signature   TEXT PRIMARY KEY,
    pair        TEXT NOT NULL,
    ts_us       INTEGER NOT NULL,
    slot        INTEGER NOT NULL,
    status      TEXT NOT NULL DEFAULT 'pending',  -- pending | decoded | missing | failed
    attempts    INTEGER NOT NULL DEFAULT 0,
    last_error  TEXT
);
CREATE INDEX IF NOT EXISTS fill_queue_status ON fill_queue (status, ts_us);

-- Rows Flint's API reported, kept to measure coverage (API rows vs decoded fills).
CREATE TABLE IF NOT EXISTS api_fills (
    signature  TEXT NOT NULL,
    row_index  INTEGER NOT NULL,   -- position among this signature's rows in one listing
    pair       TEXT NOT NULL,
    taker_side INTEGER NOT NULL,
    price      TEXT NOT NULL,
    size       TEXT NOT NULL,
    ts_us      INTEGER NOT NULL,
    PRIMARY KEY (signature, row_index)
);

-- How far each pair's listing reaches, so reruns only fetch what's new or older.
CREATE TABLE IF NOT EXISTS list_cursors (
    pair        TEXT PRIMARY KEY,
    newest_us   INTEGER NOT NULL,
    oldest_us   INTEGER NOT NULL
);

-- One row per maker match event, decoded from the transaction.
CREATE TABLE IF NOT EXISTS fills (
    signature    TEXT NOT NULL,
    event_index  INTEGER NOT NULL,
    slot         INTEGER NOT NULL,
    block_time   INTEGER,
    maker_id     INTEGER NOT NULL,
    base_spot    INTEGER NOT NULL,
    quote_spot   INTEGER NOT NULL,
    maker_side   INTEGER NOT NULL,   -- +1 maker bought base, -1 maker sold base
    base_atoms   INTEGER NOT NULL,
    quote_atoms  INTEGER NOT NULL,
    trade_idx    INTEGER NOT NULL,
    PRIMARY KEY (signature, event_index)
);
CREATE INDEX IF NOT EXISTS fills_maker_time ON fills (maker_id, block_time);

CREATE TABLE IF NOT EXISTS swaps (
    signature         TEXT NOT NULL,
    swap_index        INTEGER NOT NULL,
    fee_payer         TEXT NOT NULL,
    taker_buy_spot    INTEGER NOT NULL,
    taker_sell_spot   INTEGER NOT NULL,
    taker_buy_atoms   INTEGER NOT NULL,
    taker_sell_atoms  INTEGER NOT NULL,
    fee_atoms         INTEGER NOT NULL,
    PRIMARY KEY (signature, swap_index)
);

-- Raw getTransaction results, so decoding can be rerun without spending RPC calls.
CREATE TABLE IF NOT EXISTS raw_txs (
    signature  TEXT PRIMARY KEY,
    json       TEXT NOT NULL
);

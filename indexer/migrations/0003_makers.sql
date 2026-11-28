-- Flint maker accounts, refreshed with `flint-indexer makers`.
CREATE TABLE IF NOT EXISTS makers (
    maker_id             INTEGER PRIMARY KEY,
    account              TEXT NOT NULL,
    admin                TEXT NOT NULL,
    withdraw_authority   TEXT NOT NULL,
    quoting_authorities  TEXT NOT NULL,   -- JSON array of base58 keys
    updated_at           INTEGER NOT NULL
);

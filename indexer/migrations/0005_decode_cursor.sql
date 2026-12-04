-- Where the last run's new swap decoding stopped, as (ts_us, signature) in
-- fill_queue order. Pending swaps after it are new and go first; pending swaps
-- at or before it are backlog. One row.
CREATE TABLE IF NOT EXISTS decode_cursor (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    ts_us      INTEGER NOT NULL,
    signature  TEXT NOT NULL
);

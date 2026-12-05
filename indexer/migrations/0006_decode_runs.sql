-- One row per scheduled update: what it listed and decoded. Counts only, so
-- the last few runs can be published in meta.json to show throughput.
CREATE TABLE IF NOT EXISTS decode_runs (
    started_at      INTEGER PRIMARY KEY,  -- unix seconds
    seconds         INTEGER NOT NULL,     -- wall time of listing, decoding and prices
    new_listed      INTEGER NOT NULL,     -- swaps the listing added to the queue
    fresh_planned   INTEGER NOT NULL,     -- new swaps (after the decode cursor) taken this run
    fresh_left      INTEGER NOT NULL,     -- new swaps that didn't fit under the cap
    fresh_decoded   INTEGER NOT NULL,
    backlog_planned INTEGER NOT NULL,
    backlog_decoded INTEGER NOT NULL,
    failures        INTEGER NOT NULL,     -- RPC errors, decode errors and swaps the RPC no longer has
    new_fills       INTEGER NOT NULL,
    pending_after   INTEGER NOT NULL,     -- pending swaps in the visible window after the run
    stopped_early   INTEGER NOT NULL      -- 1 when the run stopped after too many RPC failures in a row
);

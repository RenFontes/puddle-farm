-- Indexes for the PostgreSQL-backed read paths that replaced Redis snapshots
-- and precomputed statistics.
CREATE INDEX IF NOT EXISTS leaderboard_entries_player_board
    ON leaderboard_entries (player_id, board, scope_char_id, char_id);

CREATE INDEX IF NOT EXISTS leaderboard_entries_legend_lookup
    ON leaderboard_entries (player_id, char_id)
    WHERE board = 'legend' AND scope_char_id = -1;

-- Ingestion health previously used a Redis heartbeat updated after every
-- successful pull. Store it in PostgreSQL so the API can still distinguish
-- "puller is alive but no new matches" from "puller is failing".
CREATE TABLE ingestion_heartbeat (
    id SMALLINT PRIMARY KEY CHECK (id = 1),
    last_successful_pull TIMESTAMPTZ NOT NULL
);

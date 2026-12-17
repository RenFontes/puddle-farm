CREATE TABLE leaderboard_snapshots (
    board TEXT NOT NULL CHECK (board IN ('global', 'character', 'legend')),
    scope_char_id SMALLINT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (board, scope_char_id),
    CHECK (
        (board = 'character' AND scope_char_id >= 0)
        OR (board IN ('global', 'legend') AND scope_char_id = -1)
    )
);

CREATE TABLE leaderboard_entries (
    board TEXT NOT NULL,
    scope_char_id SMALLINT NOT NULL,
    rank INTEGER NOT NULL,
    player_id BIGINT NOT NULL,
    player_name TEXT NOT NULL,
    char_id SMALLINT NOT NULL,
    rating BIGINT NOT NULL,
    PRIMARY KEY (board, scope_char_id, rank),
    FOREIGN KEY (board, scope_char_id)
        REFERENCES leaderboard_snapshots (board, scope_char_id)
        ON DELETE CASCADE
);

CREATE INDEX leaderboard_entries_player_char
    ON leaderboard_entries (player_id, char_id);
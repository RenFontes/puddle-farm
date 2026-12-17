-- These composite indexes were added for the old daily character-window
-- statistics jobs. Current queries filter player+character through
-- games_id_char_a / games_id_char_b, or scan recent games by timestamp, so
-- these indexes are no longer used.
DROP INDEX IF EXISTS games_char_a_timestamp;
DROP INDEX IF EXISTS games_char_b_timestamp;

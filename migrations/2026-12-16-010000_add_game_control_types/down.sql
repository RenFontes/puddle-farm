SET LOCAL lock_timeout = '1s';

ALTER TABLE player_ratings DROP COLUMN control;

ALTER TABLE games
    DROP COLUMN control_b,
    DROP COLUMN control_a;

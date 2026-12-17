-- Game rows repeated both player names as text (~34 bytes per row). Store
-- each distinct name once and reference it by a 4-byte integer instead.
CREATE TABLE name_catalog (
    id SERIAL PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

INSERT INTO name_catalog (name)
SELECT DISTINCT name
FROM (
    SELECT name_a AS name FROM games
    UNION
    SELECT name_b AS name FROM games
) AS distinct_names
ON CONFLICT (name) DO NOTHING;

ALTER TABLE games ADD COLUMN name_a_id INTEGER;
ALTER TABLE games ADD COLUMN name_b_id INTEGER;

UPDATE games AS game
SET name_a_id = catalog.id
FROM name_catalog AS catalog
WHERE catalog.name = game.name_a;

UPDATE games AS game
SET name_b_id = catalog.id
FROM name_catalog AS catalog
WHERE catalog.name = game.name_b;

ALTER TABLE games
    ALTER COLUMN name_a_id SET NOT NULL,
    ALTER COLUMN name_b_id SET NOT NULL;

ALTER TABLE games
    ADD CONSTRAINT games_name_a_id_fkey
        FOREIGN KEY (name_a_id) REFERENCES name_catalog(id),
    ADD CONSTRAINT games_name_b_id_fkey
        FOREIGN KEY (name_b_id) REFERENCES name_catalog(id);

ALTER TABLE games
    DROP COLUMN name_a,
    DROP COLUMN name_b;

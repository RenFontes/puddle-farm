ALTER TABLE games
    ADD COLUMN name_a TEXT,
    ADD COLUMN name_b TEXT;

UPDATE games AS game
SET name_a = catalog.name
FROM name_catalog AS catalog
WHERE catalog.id = game.name_a_id;

UPDATE games AS game
SET name_b = catalog.name
FROM name_catalog AS catalog
WHERE catalog.id = game.name_b_id;

ALTER TABLE games
    ALTER COLUMN name_a SET NOT NULL,
    ALTER COLUMN name_b SET NOT NULL;

ALTER TABLE games
    DROP COLUMN name_a_id,
    DROP COLUMN name_b_id;

DROP TABLE name_catalog;

-- The 44.2 snapshot contains stale episode index entries. Rebuild from table rows.
REINDEX tv_episodes;
ALTER TABLE tv_episodes ADD COLUMN last_update_indexer NUMERIC DEFAULT 0;
ALTER TABLE tv_shows ADD COLUMN seasons_order TEXT DEFAULT 'default';
UPDATE tv_shows SET seasons_order='dvd' WHERE dvdorder=1;
ALTER TABLE tv_shows ADD COLUMN show_size NUMERIC DEFAULT 0;
CREATE TEMP TABLE sizes(showid INTEGER PRIMARY KEY, size INTEGER);
INSERT INTO sizes SELECT showid,sum(bytes) FROM
 (SELECT showid,location,max(file_size) AS bytes FROM tv_episodes
  NOT INDEXED WHERE location<>'' GROUP BY showid,location)
 GROUP BY showid;
UPDATE tv_shows SET show_size=coalesce((SELECT size FROM sizes WHERE showid=indexer_id),0);
DROP TABLE temp.sizes;

CREATE TABLE imdb_info_new (
 indexer_id INTEGER PRIMARY KEY, imdb_id TEXT, tmdb_id INTEGER, title TEXT, year NUMERIC,
 akas TEXT, runtimes NUMERIC, genres TEXT, countries TEXT, country_codes TEXT,
 certificates TEXT, rating TEXT, votes INTEGER, last_update NUMERIC);
INSERT INTO imdb_info_new
 SELECT indexer_id,imdb_id,CASE WHEN digits THEN cast(trim(certificates) AS INTEGER) ELSE 0 END,
 title,year,akas,runtimes,genres,countries,country_codes,
 CASE WHEN digits THEN '' ELSE certificates END,rating,votes,last_update FROM
 (SELECT *,trim(ifnull(certificates,''))<>'' AND trim(certificates) NOT GLOB '*[^0-9]*' AS digits FROM imdb_info);
DROP TABLE imdb_info;
ALTER TABLE imdb_info_new RENAME TO imdb_info;
CREATE UNIQUE INDEX IF NOT EXISTS idx_indexer_id ON tv_shows(indexer_id);
CREATE INDEX IF NOT EXISTS idx_episode_summary ON tv_episodes(showid,season,episode,status,airdate);
UPDATE db_version SET db_minor_version=9;

CREATE INDEX IF NOT EXISTS idx_scene_exceptions_lookup ON scene_exceptions(indexer_id,show_name,season);
CREATE INDEX IF NOT EXISTS idx_results_name ON results(name);
CREATE INDEX IF NOT EXISTS idx_scene_names_name ON scene_names(name);
CREATE TABLE IF NOT EXISTS show_dir_mtime(indexer_id INTEGER PRIMARY KEY, location TEXT, mtime REAL, last_disk_refresh INTEGER);
DELETE FROM scene_names WHERE rowid NOT IN (SELECT min(rowid) FROM scene_names GROUP BY indexer_id,name);
CREATE UNIQUE INDEX IF NOT EXISTS idx_scene_names_indexer_name ON scene_names(indexer_id,name);
CREATE INDEX IF NOT EXISTS idx_results_release ON results(provider,name,indexerid,season,episodes);
CREATE TABLE IF NOT EXISTS tvdb_season_types(indexer_id INTEGER PRIMARY KEY,payload TEXT,last_refreshed INTEGER);
UPDATE db_version SET db_version=6;

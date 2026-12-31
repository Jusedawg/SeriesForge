use rusqlite::{Connection, OpenFlags};
use std::{error::Error, fs, path::Path};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

// Only accept the source layout inspected for this fork. Never upgrade in place.
pub fn migrate(source: &Path, output: &Path) -> Result<()> {
    fs::create_dir(output)?;
    for (name, sql) in [
        ("sickchill.db", include_str!("main.sql")),
        ("cache.db", include_str!("cache.sql")),
        (
            "failed.db",
            "CREATE TABLE IF NOT EXISTS dead_urls (url TEXT PRIMARY KEY, name TEXT, provider TEXT, date NUMERIC);",
        ),
    ] {
        let src = Connection::open_with_flags(source.join(name), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        src.execute_batch("PRAGMA mmap_size=536870912;")?;
        let version: i64 = src.query_row("SELECT db_version FROM db_version", [], |r| r.get(0))?;
        if name == "sickchill.db" {
            let minor: i64 =
                src.query_row("SELECT db_minor_version FROM db_version", [], |r| r.get(0))?;
            if (version, minor) != (44, 2) {
                return Err("Expected main schema 44.2".into());
            }
        } else if version != 1 {
            return Err("Expected auxiliary schema 1".into());
        }
        eprintln!("Snapshotting {name}");
        let path = output.join(format!("{name}.partial"));
        let mut db = Connection::open(&path)?;
        db.execute_batch(
            "PRAGMA cache_size=-65536; PRAGMA temp_store=MEMORY; PRAGMA trusted_schema=OFF;",
        )?;
        rusqlite::backup::Backup::new(&src, &mut db)?.run_to_completion(
            16384,
            std::time::Duration::from_millis(10),
            None,
        )?;
        eprintln!("Upgrading {name}");
        db.execute_batch("PRAGMA mmap_size=536870912;")?;
        let tx = db.transaction()?;
        tx.execute_batch(sql)?;
        tx.commit()?;
        let check: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(check.into());
        }
        drop(db);
        fs::rename(path, output.join(name))?;
        eprintln!("{name} verified");
    }
    Ok(())
}

#[test]
fn upgrades_legacy_profiles_and_shared_files() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE db_version(db_version,db_minor_version);
    INSERT INTO db_version VALUES(44,2);
    CREATE TABLE tv_shows(indexer_id,dvdorder,quality);
    INSERT INTO tv_shows VALUES(1,1,2199024111440);
    CREATE TABLE tv_episodes(showid,location,file_size,season,episode,status,airdate);
    INSERT INTO tv_episodes VALUES(1,'shared',100,1,1,4,100),(1,'shared',100,1,2,4,100),(1,'',300,1,3,3,100);
    CREATE TABLE imdb_info(indexer_id,imdb_id,title,year,akas,runtimes,genres,countries,country_codes,certificates,rating,votes,last_update);
    INSERT INTO imdb_info(indexer_id,certificates) VALUES(1,' 123 '),(2,'TV-14');")?;
    db.execute_batch(include_str!("main.sql"))?;
    let ok:bool=db.query_row("SELECT seasons_order='dvd' AND show_size=100 AND quality=2199024111440 AND db_minor_version=9 FROM tv_shows,db_version",[],|r|r.get(0))?;
    assert!(ok);
    let moved:i64=db.query_row("SELECT count(*) FROM imdb_info WHERE (tmdb_id=123 AND certificates='') OR (tmdb_id=0 AND certificates='TV-14')",[],|r|r.get(0))?;
    assert_eq!(moved, 2);
    Ok(())
}

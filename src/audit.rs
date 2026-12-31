use crate::release::{final_mask, label, parse};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default, Serialize)]
pub struct Audit {
    rows: u64,
    release_names: u64,
    filename_fallbacks: u64,
    missing_names: u64,
    unreadable_names: u64,
    parsed: u64,
    no_stored_quality: u64,
    invalid_status: u64,
    insufficient_tags: u64,
    exact: u64,
    disagreements: u64,
    hevc_names: u64,
    correction_names: u64,
    episode_matches: u64,
    episode_conflicts: u64,
    final_quality: u64,
    outside_final_mask: u64,
    profile_excluded: u64,
    differences: BTreeMap<String, u64>,
}
pub fn run(db: &Connection) -> rusqlite::Result<Audit> {
    let mut a = Audit::default();
    let mut stmt=db.prepare("SELECT e.status,cast(e.release_name AS BLOB),cast(e.location AS BLOB),s.quality,s.anime,e.season,e.episode
        FROM tv_episodes e NOT INDEXED LEFT JOIN tv_shows s ON s.indexer_id=e.showid")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        a.rows += 1;
        let status = row.get::<_, Option<i64>>(0)?.unwrap_or(-1);
        let stored = status.max(0) as u64 / 100;
        let profile = row.get::<_, Option<u64>>(3)?.unwrap_or_default();
        if label(stored).is_some() && matches!(status % 100, 2 | 4 | 9 | 12) {
            if stored & final_mask(profile) != 0 {
                a.final_quality += 1
            } else {
                a.outside_final_mask += 1
            }
        }
        let mut input = None;
        for idx in [1, 2] {
            if let rusqlite::types::ValueRef::Blob(raw) = row.get_ref(idx)? {
                match std::str::from_utf8(raw) {
                    Ok(s) if !s.trim().is_empty() => {
                        input = Some(s);
                        if idx == 1 {
                            a.release_names += 1
                        } else {
                            a.filename_fallbacks += 1
                        }
                        break;
                    }
                    Err(_) => a.unreadable_names += 1,
                    _ => {}
                }
            }
        }
        let Some(name) = input else {
            a.missing_names += 1;
            continue;
        };
        let r = parse(name, row.get::<_, Option<bool>>(4)?.unwrap_or_default());
        if r.codec == "HEVC" {
            a.hevc_names += 1
        }
        if !r.correction.is_empty() {
            a.correction_names += 1
        }
        if let (Some(season), Some(ep)) = (r.season, r.episode) {
            let n = row.get::<_, Option<u32>>(6)?;
            if row.get::<_, Option<u32>>(5)? == Some(season)
                && n.is_some_and(|x| x >= ep && x <= r.end.unwrap_or(ep))
            {
                a.episode_matches += 1
            } else {
                a.episode_conflicts += 1
            }
        }
        if r.flag != 0 {
            a.parsed += 1;
            if (profile | profile >> 22) & r.flag == 0 {
                a.profile_excluded += 1
            }
        }
        if stored == 0 || stored == 1 << 21 {
            a.no_stored_quality += 1
        } else if label(stored).is_none() || !matches!(status % 100, 2 | 4 | 6 | 9 | 10 | 11 | 12) {
            a.invalid_status += 1
        } else if r.flag == 0 {
            a.insufficient_tags += 1
        } else if r.flag == stored {
            a.exact += 1
        } else {
            a.disagreements += 1;
            *a.differences
                .entry(format!(
                    "{} -> {}",
                    label(stored).unwrap(),
                    r.quality.unwrap()
                ))
                .or_default() += 1;
        }
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separates_missing_evidence_from_disagreement() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE tv_shows(indexer_id,quality,anime);
        INSERT INTO tv_shows VALUES(1,32768,0);
        CREATE TABLE tv_episodes(showid,season,episode,status,release_name,location);
        INSERT INTO tv_episodes VALUES
        (1,1,1,3276804,'Series.S01E01.720p.x265',''),
        (1,1,2,404,NULL,'Series.S01E02.720p.x265.mkv'),
        (1,1,3,404,NULL,'Series.S01E03.mkv'),
        (1,1,4,3,'',NULL),
        (1,1,5,404,NULL,x'FFFE'),
        (1,1,6,6645356,'Series.S01E06.720p.x265','');",
        )
        .unwrap();
        let a = run(&db).unwrap();
        assert_eq!(
            (
                a.rows,
                a.exact,
                a.disagreements,
                a.missing_names,
                a.insufficient_tags,
                a.invalid_status
            ),
            (6, 1, 1, 2, 1, 1)
        );
        assert_eq!(a.unreadable_names, 1);
    }
}

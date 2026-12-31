use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Default, Clone, Serialize, Debug)]
pub struct Stats {
    pub episodes: u64,
    pub downloaded: u64,
    pub snatched: u64,
    pub total: u64,
    pub wanted: u64,
    pub next_air: Option<i64>,
    pub previous_air: Option<i64>,
}

impl Stats {
    // Match home.py's regular-season counts and Python ordinal dates.
    pub fn record(&mut self, season: i64, episode: i64, date: i64, status: i64, today: i64) {
        self.episodes += 1;
        if season <= 0 {
            return;
        }
        if date >= today && matches!(status, 1 | 3) {
            self.next_air = Some(self.next_air.map_or(date, |v| v.min(date)));
        }
        if date <= 1 {
            return;
        }
        if status != 1 && status != i64::MIN {
            self.previous_air = Some(self.previous_air.unwrap_or_default().max(date));
        }
        if episode <= 0 {
            return;
        }
        let flag = status / 100;
        let valid = status >= 0 && (flag == 0 || (flag <= 1 << 21 && flag.count_ones() == 1));
        let downloaded = valid && matches!(status % 100, 4 | 6);
        let snatched = valid && matches!(status % 100, 2 | 9 | 12);
        self.downloaded += u64::from(downloaded);
        self.snatched += u64::from(snatched);
        self.wanted += u64::from(status == 3 && date <= today);
        self.total +=
            u64::from(downloaded || snatched || (date <= today && matches!(status, 3 | 5 | 11)));
    }
}

pub fn today(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT cast(julianday(date('now','localtime'))-1721424.5 AS INTEGER)",
        [],
        |r| r.get(0),
    )
}

pub fn aggregate(db: &Connection, day: i64) -> rusqlite::Result<HashMap<i64, Stats>> {
    let mut stmt = db.prepare(
        "SELECT showid,season,episode,airdate,status FROM tv_episodes WHERE showid IS NOT NULL",
    )?;
    let mut rows = stmt.query([])?;
    let mut map = HashMap::<i64, Stats>::new();
    while let Some(row) = rows.next()? {
        map.entry(row.get(0)?).or_default().record(
            row.get::<_, Option<i64>>(1)?.unwrap_or_default(),
            row.get::<_, Option<i64>>(2)?.unwrap_or_default(),
            row.get::<_, Option<i64>>(3)?.unwrap_or_default(),
            row.get::<_, Option<i64>>(4)?.unwrap_or(i64::MIN),
            day,
        );
    }
    Ok(map)
}

#[test]
fn counts() {
    let mut s = Stats::default();
    for (season, date, status) in [
        (1, 90, 26214404),
        (1, 80, 6),
        (1, 90, 209715212),
        (1, 100, 3),
        (1, 120, 1),
        (0, 101, 4),
        (1, 1, 4),
        (1, 99, 5),
        (1, 110, 3),
        (1, 90, 304),
    ] {
        s.record(season, 1, date, status, 100);
    }
    assert_eq!(
        (s.episodes, s.downloaded, s.snatched, s.total, s.wanted),
        (10, 2, 1, 5, 1)
    );
    assert_eq!((s.next_air, s.previous_air), (Some(100), Some(110)));
}

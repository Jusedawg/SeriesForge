use rusqlite::Connection;
use serde::{Deserialize, Serialize};

// Bit positions are part of the HEVC fork's on-disk format (sickchill/common.py).
pub(crate) const LABELS: [&str; 22] = [
    "SDTV",
    "SD DVD",
    "720p HDTV",
    "RawHD",
    "1080p HDTV",
    "720p WEB-DL",
    "1080p WEB-DL",
    "720p BluRay",
    "1080p BluRay",
    "4K UHD TV",
    "4K UHD WEB-DL",
    "4K UHD BluRay",
    "8K UHD TV",
    "8K UHD WEB-DL",
    "8K UHD BluRay",
    "720p HEVC",
    "1080p HEVC",
    "720p HEVC WEB-DL",
    "1080p HEVC WEB-DL",
    "4K UHD HEVC",
    "8K UHD HEVC",
    "Unknown",
];

fn labels(mask: u64) -> Vec<&'static str> {
    LABELS
        .iter()
        .enumerate()
        .filter_map(|(bit, &s)| (mask & (1 << bit) != 0).then_some(s))
        .collect()
}

#[derive(Serialize, Clone)]
pub struct Show {
    id: i64,
    stats: crate::stats::Stats,
    size: u64,
    name: String,
    network: String,
    status: String,
    year: i64,
    anime: bool,
    paused: bool,
    allowed: Vec<&'static str>,
    preferred: Vec<&'static str>,
    hevc: bool,
    #[serde(skip)]
    search: String,
}

#[derive(Default, Serialize, Copy, Clone)]
pub struct Summary {
    shows: usize,
    episodes: u64,
    downloaded: u64,
    snatched: u64,
    total: u64,
    wanted: u64,
    size: u64,
    hevc: usize,
}
pub struct Catalog {
    pub shows: Vec<Show>,
    pub summary: Summary,
    pub day: i64,
}

pub fn load(db: &Connection) -> rusqlite::Result<Catalog> {
    let tx = db.unchecked_transaction()?;
    let day = crate::stats::today(db)?;
    let mut stats = crate::stats::aggregate(db, day)?;
    let mut query=db.prepare("SELECT indexer_id, coalesce(show_name,''),coalesce(custom_name,''),
        coalesce(network,''),coalesce(status,''),coalesce(startyear,0),coalesce(anime,0),
        coalesce(paused,0),coalesce(quality,0),coalesce(genre,''),coalesce(show_size,0) FROM tv_shows WHERE indexer_id IS NOT NULL")?;
    let mut shows = query
        .query_map([], |r| {
            let id: i64 = r.get(0)?;
            let original: String = r.get(1)?;
            let custom: String = r.get(2)?;
            let network: String = r.get(3)?;
            let genre: String = r.get(9)?;
            let search = format!("{original} {custom} {network} {genre} {id}").to_lowercase();
            let mask: u64 = r.get(8)?;
            let allowed = labels(mask);
            let preferred = labels(mask >> 22);
            let hevc = allowed.iter().chain(&preferred).any(|s| s.contains("HEVC"));
            Ok(Show {
                id,
                stats: stats.remove(&id).unwrap_or_default(),
                size: r.get(10)?,
                name: if custom.is_empty() { original } else { custom },
                network,
                status: r.get(4)?,
                year: r.get(5)?,
                anime: r.get(6)?,
                paused: r.get(7)?,
                allowed,
                preferred,
                hevc,
                search,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    shows.sort_by_cached_key(|s| (s.name.to_lowercase(), s.id));
    drop(query);
    tx.commit()?;
    let mut summary = Summary {
        shows: shows.len(),
        ..Default::default()
    };
    for show in &shows {
        summary.episodes += show.stats.episodes;
        summary.downloaded += show.stats.downloaded;
        summary.snatched += show.stats.snatched;
        summary.total += show.stats.total;
        summary.wanted += show.stats.wanted;
        summary.size += show.size;
        summary.hevc += usize::from(show.hevc);
    }
    Ok(Catalog {
        shows,
        summary,
        day,
    })
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub q: String,
    pub kind: String,
    pub page: usize,
}

#[derive(Serialize)]
pub struct Page {
    pub summary: Summary,
    pub total: usize,
    pub items: Vec<Show>,
    pub pages: usize,
    pub page: usize,
}

pub fn list(catalog: &Catalog, filter: &Filter) -> Page {
    const SIZE: usize = 50;
    let q = filter.q.trim().to_lowercase();
    let matches: Vec<_> = catalog
        .shows
        .iter()
        .filter(|s| {
            (match filter.kind.as_str() {
                "anime" => s.anime,
                "series" => !s.anime,
                "wanted" => s.stats.wanted > 0,
                "paused" => s.paused,
                "active" => !s.paused,
                "hevc" => s.hevc,
                _ => true,
            }) && (q.is_empty() || s.search.contains(&q))
        })
        .collect();
    let total = matches.len();
    let pages = total.div_ceil(SIZE).max(1);
    let page = filter.page.clamp(1, pages);
    let items = matches
        .into_iter()
        .skip((page - 1) * SIZE)
        .take(SIZE)
        .cloned()
        .collect();
    Page {
        summary: catalog.summary,
        total,
        items,
        pages,
        page,
    }
}

#[derive(Serialize)]
pub struct Episode {
    id: i64,
    season: i64,
    episode: i64,
    name: String,
    status: &'static str,
    quality: Vec<&'static str>,
}

pub fn episodes(db: &Connection, id: i64, page: usize) -> rusqlite::Result<Vec<Episode>> {
    let mut stmt = db.prepare_cached(
        "SELECT season,episode,coalesce(name,''),coalesce(status,-1),episode_id
       FROM tv_episodes WHERE showid=?1 AND season>=0 AND episode>=0
       ORDER BY season DESC, episode DESC, episode_id DESC LIMIT 51 OFFSET ?2",
    )?;
    stmt.query_map(
        (
            id,
            page.saturating_sub(1)
                .saturating_mul(50)
                .min(i64::MAX as usize),
        ),
        |row| {
            let value: i64 = row.get(3)?;
            let status = match value % 100 {
                1 => "Unaired",
                2 => "Snatched",
                3 => "Wanted",
                4 => "Downloaded",
                5 => "Skipped",
                6 => "Archived",
                7 => "Ignored",
                9 => "Proper",
                10 => "Subtitled",
                11 => "Failed",
                12 => "Snatched best",
                _ => "Unknown",
            };
            Ok(Episode {
                id: row.get(4)?,
                season: row.get(0)?,
                episode: row.get(1)?,
                name: row.get(2)?,
                status,
                quality: labels(value.max(0) as u64 / 100),
            })
        },
    )?
    .collect()
}

pub fn demo() -> rusqlite::Result<Connection> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE tv_shows(indexer_id INTEGER PRIMARY KEY, show_name,custom_name,network,status,startyear,anime,paused,quality,genre,show_size);
    CREATE TABLE tv_episodes(episode_id INTEGER PRIMARY KEY,showid,season,episode,name,status,airdate,release_name,release_group);
    CREATE TABLE history(showid,season,episode,quality,action,resource,date);
    WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<12000)
    INSERT INTO tv_shows SELECT i, printf('Series %05d',i),'','Network '||(i%12),
      CASE WHEN i%3=0 THEN 'Ended' ELSE 'Continuing' END,1990+i%35,i%8=0,i%5=0,
      CASE WHEN i%3=0 THEN 32768+(262144<<22) ELSE 64 END,'Drama',0 FROM ids;
    WITH RECURSIVE eps(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM eps WHERE n<99)
    INSERT INTO tv_episodes SELECT NULL,indexer_id,1+n/20,1+n%20,'Episode '||(n+1),
      CASE WHEN n>94 THEN 3 WHEN indexer_id%3=0 THEN 26214404 ELSE 6404 END,730000,NULL,NULL FROM tv_shows CROSS JOIN eps;
    CREATE INDEX idx_showid ON tv_episodes(showid);")?;
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fork_flags() {
        assert_eq!(
            labels(7 << 15),
            ["720p HEVC", "1080p HEVC", "720p HEVC WEB-DL"]
        );
        assert_eq!(
            labels((7u64 << 40) >> 22),
            ["1080p HEVC WEB-DL", "4K UHD HEVC", "8K UHD HEVC"]
        );
        assert_eq!(labels(1 << 21), ["Unknown"]);
    }
    #[test]
    fn paging_and_quality() {
        let db = demo().unwrap();
        let shows = load(&db).unwrap();
        let p = list(
            &shows,
            &Filter {
                page: usize::MAX,
                ..Default::default()
            },
        );
        assert_eq!((p.pages, p.items[49].id), (240, 12000));
        let p = list(
            &shows,
            &Filter {
                kind: "hevc".into(),
                ..Default::default()
            },
        );
        assert_eq!((p.total, p.items[0].id), (4000, 3));
        assert_eq!(p.items[0].preferred, ["1080p HEVC WEB-DL"]);
        let p = list(
            &shows,
            &Filter {
                q: "SERIES 00003".into(),
                ..Default::default()
            },
        );
        assert_eq!(p.total, 1);
        let eps = episodes(&db, 3, 2).unwrap();
        assert_eq!(eps.len(), 50);
        assert_eq!(eps[0].quality, ["1080p HEVC WEB-DL"]);
        assert_eq!(eps[0].status, "Downloaded");
    }
}

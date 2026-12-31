use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

const MASK: u64 = (1 << 22) - 1;
pub fn label(flag: u64) -> Option<&'static str> {
    if !flag.is_power_of_two() || flag >= 1 << 21 {
        return None;
    }
    Some(crate::library::LABELS[flag.trailing_zeros() as usize])
}
pub fn final_mask(profile: u64) -> u64 {
    let preferred = (profile >> 22) & MASK;
    if preferred != 0 {
        preferred
    } else {
        profile & MASK
    }
}

static EP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^a-z0-9])(?:s([0-9]{1,4})[ ._-]*e|([0-9]{1,2})x)([0-9]{1,4})(?:[ ._-]*e([0-9]{1,4})|-([0-9]{1,3})\b)?").unwrap()
});
static RES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:^|[^0-9])(?:(?:[0-9]{3,4}x)?(360|480|576|720|1080|2160|4320)([pi])?\b|([48])k\b)",
    )
    .unwrap()
});
static CODEC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:[hx][ .-]?26[45]|hevc|avc|xvid|divx|mpeg[ .-]?2)\b").unwrap()
});
static SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(blue?[ .-]?ray|b[dr](?:rip|mux|remux)|hd[ .-]?dvd|dvd(?:rip|mux|scr|s)?|web(?:[ .-]?(?:dl|rip|mux|hd|uhd))?|amzn|amazon|netflix|itunes|hdtv|pdtv|sdtv|dsr|satrip|tvrip|rawhd|truehd)\b").unwrap()
});
static FIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(proper|repack|real)[0-9]*\b").unwrap());

#[derive(Serialize, Debug)]
pub struct Release {
    pub title: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub end: Option<u32>,
    pub resolution: Option<u32>,
    pub source: &'static str,
    pub codec: &'static str,
    pub group: String,
    pub correction: String,
    pub quality: Option<&'static str>,
    pub flag: u64,
    #[serde(skip)]
    key: String,
}
fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}
fn base(s: &str) -> String {
    let name = s
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_lowercase();
    match name.rsplit_once('.') {
        Some((stem, "mkv" | "avi" | "mp4" | "m4v" | "ts" | "mov" | "wmv" | "nzb" | "torrent")) => {
            stem.to_owned()
        }
        _ => name,
    }
}

pub fn parse(name: &str, anime: bool) -> Release {
    let raw = base(name);
    let s = raw.replace('_', " ");
    let caps = EP.captures(&s);
    let num = |i: usize| caps.as_ref()?.get(i)?.as_str().parse::<u32>().ok();
    let (season, episode, end) = (num(1).or_else(|| num(2)), num(3), num(4).or_else(|| num(5)));
    let marker = caps.as_ref().map(|c| c.get(0).unwrap());
    let tail = &s[marker.map_or(0, |m| m.end())..];
    let end = EP
        .captures(tail)
        .and_then(|c| c.get(3)?.as_str().parse().ok())
        .or(end);
    let res = RES.captures(tail);
    let resolution = res.as_ref().and_then(|c| {
        c.get(1).map(|v| v.as_str().parse().unwrap()).or_else(|| {
            c.get(3)
                .map(|v| if v.as_str() == "4" { 2160 } else { 4320 })
        })
    });
    let interlaced = res
        .as_ref()
        .and_then(|c| c.get(2))
        .is_some_and(|m| m.as_str() == "i");
    let codec = match CODEC.find(tail).map(|m| m.as_str()) {
        Some("hevc") => "HEVC",
        Some("avc") => "AVC",
        Some("xvid") => "Xvid",
        Some("divx") => "DivX",
        Some(v) if v.ends_with('5') => "HEVC",
        Some(v) if v.ends_with('4') => "AVC",
        Some(_) => "MPEG2",
        None => "Unknown",
    };
    let mut source = "Unknown";
    for m in SOURCE.find_iter(tail) {
        let v = m.as_str();
        if v.starts_with('b') || (v.starts_with("hd") && v.ends_with("dvd")) {
            source = "BluRay";
            break;
        }
        if v.starts_with("dvd") {
            source = "DVD";
            break;
        }
        if v.starts_with("web") || matches!(v, "amzn" | "amazon" | "netflix" | "itunes") {
            source = "WEB-DL"
        } else if source == "Unknown" {
            source = if matches!(v, "hdtv" | "truehd" | "rawhd") {
                "HDTV"
            } else {
                "TV"
            }
        }
    }
    let hevc = codec == "HEVC";
    let flag = match resolution {
        _ if codec == "MPEG2" || tail.contains("rawhd") => 8,
        Some(1080) if interlaced && source == "HDTV" && codec == "AVC" => 8,
        _ if interlaced => 0,
        Some(h @ (720 | 1080)) => {
            let full = usize::from(h == 1080);
            match source {
                "BluRay" => [128, 256][full],
                _ if anime => [4, 16][full],
                "WEB-DL" if hevc => [131072, 262144][full],
                "WEB-DL" => [32, 64][full],
                _ if hevc => [32768, 65536][full],
                "HDTV" => [4, 16][full],
                _ => 0,
            }
        }
        Some(h @ (2160 | 4320)) => {
            let full = usize::from(h == 4320);
            match source {
                "BluRay" => [2048, 16384][full],
                "WEB-DL" if hevc => [524288, 1048576][full],
                "WEB-DL" => [1024, 8192][full],
                "HDTV" => [512, 4096][full],
                _ if hevc => [524288, 1048576][full],
                _ => 0,
            }
        }
        _ if source == "DVD" || (source == "BluRay" && codec != "Unknown") => 2,
        Some(360 | 480 | 576) => 1,
        None if source == "HDTV" && codec == "Unknown" => 4,
        None if matches!(source, "TV" | "HDTV") || (source == "WEB-DL" && codec != "Unknown") => 1,
        _ => 0,
    };
    let title_end = marker.map_or_else(
        || {
            res.as_ref().map_or(s.len(), |c| {
                s.len() - tail.len() + c.get(0).unwrap().start()
            })
        },
        |m| m.start(),
    );
    let title = s[..title_end]
        .trim_matches([' ', '.', '-'])
        .replace('.', " ");
    let group = tail
        .rsplit_once('-')
        .map(|(_, g)| g.trim())
        .filter(|g| {
            !g.is_empty()
                && !matches!(*g, "dl" | "rip" | "ray" | "dvd" | "265" | "264")
                && !CODEC.is_match(g)
                && !RES.is_match(g)
                && g.chars().all(|c| c.is_ascii_alphanumeric())
        })
        .unwrap_or("")
        .to_owned();
    let correction = FIX
        .find(tail)
        .map_or(String::new(), |m| m.as_str().to_uppercase());
    Release {
        title,
        season,
        episode,
        end,
        resolution,
        source,
        codec,
        group,
        correction,
        flag,
        quality: label(flag),
        key: normalize(&raw),
    }
}

pub struct Existing<'a> {
    pub status: i64,
    pub profile: u64,
    pub season: u32,
    pub episode: u32,
    pub title: &'a str,
    pub prior: &'a str,
    pub group: &'a str,
    pub history: &'a [String],
    pub anime: bool,
}
#[derive(Serialize, Debug, PartialEq)]
pub enum Decision {
    UnknownQuality,
    WrongEpisode,
    WrongShow,
    OutsideProfile,
    Protected,
    Duplicate,
    Wanted,
    Upgrade,
    Final,
    NotPreferred,
    Proper,
    UnverifiedCorrection,
}

pub fn decide(r: &Release, e: &Existing, propers: bool) -> Decision {
    use Decision::*;
    if r.season != Some(e.season) || r.episode != Some(e.episode) || r.end.is_some() {
        return WrongEpisode;
    }
    if r.title.is_empty() || normalize(&r.title) != normalize(e.title) {
        return WrongShow;
    }
    if r.quality.is_none() {
        return UnknownQuality;
    }
    if (e.profile | (e.profile >> 22)) & r.flag == 0 {
        return OutsideProfile;
    }
    let prior = parse(e.prior, e.anime);
    if prior.key == r.key || e.history.iter().any(|n| normalize(&base(n)) == r.key) {
        return Duplicate;
    }
    if matches!(e.status, -1 | 3 | 11) {
        return Wanted;
    }
    let old = e.status.max(0) as u64 / 100;
    if !matches!(e.status % 100, 2 | 4 | 9 | 12)
        || (old != 0 && old != 1 << 21 && label(old).is_none())
    {
        return Protected;
    }
    let finals = final_mask(e.profile);
    if old & finals == 0 {
        return if r.flag & finals != 0 {
            Upgrade
        } else {
            NotPreferred
        };
    }
    if propers && old == r.flag && !r.correction.is_empty() {
        let group = if prior.group.is_empty() {
            e.group
        } else {
            &prior.group
        };
        if !r.group.is_empty()
            && r.group.eq_ignore_ascii_case(group)
            && prior.codec == r.codec
            && r.codec != "Unknown"
            && prior.season == r.season
            && prior.episode == r.episode
            && prior.end.is_none()
            && normalize(&prior.title) == normalize(&r.title)
            && (prior.flag == 0 || prior.flag == old)
            && prior.correction.is_empty()
        {
            return Proper;
        }
        return UnverifiedCorrection;
    }
    if old == r.flag { Duplicate } else { Final }
}
#[derive(serde::Deserialize)]
pub struct Candidate {
    pub name: String,
    #[serde(default)]
    pub propers: bool,
}
#[derive(Serialize)]
pub struct Preview {
    pub release: Release,
    pub decision: Decision,
    pub paused: bool,
}

pub fn preview(db: &rusqlite::Connection, id: i64, input: Candidate) -> rusqlite::Result<Preview> {
    let tx = db.unchecked_transaction()?;
    let (status,profile,season,episode,title,custom,anime,paused,prior,group,showid):
        (i64,u64,u32,u32,String,String,bool,bool,String,String,i64)=tx.query_row(
        "SELECT coalesce(e.status,-1),coalesce(s.quality,0),e.season,e.episode,coalesce(s.show_name,''),
         coalesce(s.custom_name,''),coalesce(s.anime,0),coalesce(s.paused,0),coalesce(e.release_name,''),
         coalesce(e.release_group,''),e.showid FROM tv_episodes e JOIN tv_shows s ON e.showid=s.indexer_id WHERE e.episode_id=?",
        [id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get(9)?,r.get(10)?)))?;
    let release = parse(&input.name, anime);
    let history=tx.prepare("SELECT resource FROM history WHERE showid=? AND season=? AND episode=? AND quality=? AND action%100 IN(2,4,9,12) AND resource IS NOT NULL ORDER BY date DESC")?
        .query_map((showid,season,episode,release.flag),|row|row.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let title = if !custom.is_empty() && normalize(&custom) == normalize(&release.title) {
        custom
    } else {
        title
    };
    let previous = if prior.is_empty() || matches!(status % 100, 2 | 9 | 12) {
        history.first().unwrap_or(&prior)
    } else {
        &prior
    };
    let existing = Existing {
        season,
        episode,
        profile,
        status,
        title: &title,
        prior: previous,
        group: &group,
        history: &history,
        anime,
    };
    let decision = decide(&release, &existing, input.propers);
    Ok(Preview {
        release,
        decision,
        paused,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Decision::*;
    #[test]
    fn source_codec_and_resolution() {
        for (name, flag) in [
            ("720p.HEVC", 32768),
            ("1080p.h.265", 65536),
            ("720p_WEB-DL_x265", 131072),
            ("1080p.WEBRip.H265", 262144),
            ("2160p.WEB.DL.HEVC", 524288),
            ("4320p.AMZN.WEB-DL.X265", 1048576),
            ("4K.UHD.BluRay.x265", 2048),
            ("720p.BDRip.x265", 128),
            ("1080p.HDTV.x264", 16),
            ("1080p.WEB-DL.AVC", 64),
            ("720p.HDTV.H.264", 4),
            ("480p.DVDRip.XviD", 2),
            ("1080i.HDTV.MPEG2", 8),
            ("2160p.HDTV.x265", 512),
            ("720p", 0),
            ("x265", 0),
            ("unmarked", 0),
        ] {
            let r = parse(
                &format!(r"C:\TV\HEVC\Example.S01E02.{name}-TEAM.mkv"),
                false,
            );
            assert_eq!(r.flag, flag, "{name}");
            assert_eq!(
                (r.season, r.episode, r.group.as_str()),
                (Some(1), Some(2), "team")
            );
        }
        assert_eq!(parse("Example.2x03.720p.WEB-DL.x265", true).flag, 4);
        assert_eq!(parse("Example.S01E01E02.1080p", false).end, Some(2));
    }
    #[test]
    fn year_season() {
        let r = parse("Example.S2016E37.720p.WEB-DL.H.265", false);
        assert_eq!(
            (r.season, r.episode, r.flag),
            (Some(2016), Some(37), 131072)
        );
    }

    fn existing() -> Existing<'static> {
        Existing {
            status: 404,
            profile: 4 | ((32768 | 65536) << 22),
            season: 1,
            episode: 2,
            title: "Example",
            prior: "Example.S01E02.720p.HDTV.x264-A",
            group: "",
            history: &[],
            anime: false,
        }
    }
    #[test]
    fn priority_and_guards() {
        let mut e = existing();
        let r = parse("Example.S01E02.720p.x265-Team", false);
        assert_eq!(decide(&r, &e, false), Upgrade);
        for status in [1, 5, 7, 406, 6645356] {
            e.status = status;
            assert_eq!(decide(&r, &e, false), Protected)
        }
        e.status = 3;
        assert_eq!(decide(&r, &e, false), Wanted);
        for (name, d) in [
            ("Other.S01E02.720p.x265", WrongShow),
            ("Example.S01E03.720p.x265", WrongEpisode),
            ("Example.S01E02-E03.720p.x265", WrongEpisode),
            ("Example.S01E02.S01E03.720p.x265", WrongEpisode),
            ("Example.S01E02.1080p.WEB-DL.x264", OutsideProfile),
            ("Example.S01E02", UnknownQuality),
        ] {
            assert_eq!(decide(&parse(name, false), &e, false), d);
        }
        for base in [2, 4, 9, 12] {
            e.status = 6553600 + base;
            assert_eq!(decide(&r, &e, false), Final)
        }
        e.profile = 4 | 32768;
        e.status = 404;
        assert_eq!(decide(&r, &e, false), Final);
        e.profile = 65536 | (32768 << 22);
        e.status = 6553604;
        assert_eq!(decide(&r, &e, false), Upgrade);
    }
    #[test]
    fn matching_corrections_only() {
        let mut e = existing();
        e.profile = 4;
        for tag in ["PROPER", "REAL", "REPACK2"] {
            let r = parse(&format!("Example.S01E02.{tag}.720p.HDTV.h264-A"), false);
            assert_eq!(decide(&r, &e, true), Proper);
            assert_eq!(decide(&r, &e, false), Duplicate);
        }
        for suffix in ["h264-B", "h264", "Xvid-A"] {
            assert_eq!(
                decide(
                    &parse(&format!("Example.S01E02.PROPER.720p.HDTV.{suffix}"), false),
                    &e,
                    true
                ),
                UnverifiedCorrection
            );
        }
        let history = ["Example.S01E02.PROPER.720p.HDTV.x264-A.mkv".to_owned()];
        e.history = &history;
        assert_eq!(
            decide(
                &parse("Example S01E02 PROPER 720p HDTV x264-A", false),
                &e,
                true
            ),
            Duplicate
        );
    }
}

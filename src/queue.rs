use crate::library::{self, Catalog, Show};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    path::Path,
    sync::{Arc, Condvar, Mutex, RwLock},
    thread,
    time::{Duration, Instant},
};

type Result<T> = rusqlite::Result<T>;
type Shared = Arc<RwLock<Catalog>>;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Add,
    Remove,
    Refresh,
    Update,
    All,
}
#[derive(Deserialize)]
pub struct Request {
    pub action: Action,
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub title: String,
}
#[derive(Serialize, Debug)]
pub struct Status {
    workers: usize,
    queued: usize,
    running: usize,
    completed: usize,
    failed: usize,
    recovered: usize,
    recent: Vec<(i64, String, String, String)>,
}
struct Job {
    key: i64,
    id: i64,
    kind: String,
    title: String,
}
pub struct Queue {
    store: Mutex<Connection>,
    wake: Condvar,
    catalog: Shared,
    workers: usize,
    recovered: usize,
    stop: AtomicBool,
    _lock: Option<std::fs::File>,
}

pub fn open(
    path: Option<&Path>,
    catalog: Shared,
    workers: usize,
) -> std::result::Result<Arc<Queue>, Box<dyn std::error::Error>> {
    let lock = if let Some(path) = path {
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("db.lock"))?;
        lock.try_lock()?;
        Some(lock)
    } else {
        None
    };
    let db = if let Some(p) = path {
        Connection::open(p)?
    } else {
        Connection::open_in_memory()?
    };
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA trusted_schema=OFF;
        CREATE TABLE IF NOT EXISTS membership(show INTEGER PRIMARY KEY,title TEXT NOT NULL,removed INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS jobs(seq INTEGER PRIMARY KEY,show INTEGER NOT NULL,kind TEXT NOT NULL,title TEXT NOT NULL,
            priority INTEGER NOT NULL,state TEXT DEFAULT 'queued',error TEXT DEFAULT '',episodes INTEGER DEFAULT 0);
        CREATE INDEX IF NOT EXISTS dispatch ON jobs(state,priority,seq);
        CREATE UNIQUE INDEX IF NOT EXISTS active ON jobs(show,kind) WHERE state IN ('queued','running');")?;
    let recovered = db.execute("UPDATE jobs SET state='queued' WHERE state='running'", [])?;
    let q = Arc::new(Queue {
        store: Mutex::new(db),
        wake: Condvar::new(),
        catalog,
        workers,
        recovered,
        stop: AtomicBool::new(false),
        _lock: lock,
    });
    restore(&q.store.lock().unwrap(), &mut q.catalog.write().unwrap())?;
    Ok(q)
}
fn restore(db: &Connection, catalog: &mut Catalog) -> Result<()> {
    let mut query = db.prepare("SELECT show,title,removed FROM membership")?;
    let mut rows = query.query([])?;
    while let Some(r) = rows.next()? {
        catalog.membership(r.get(0)?, r.get(1)?, r.get(2)?);
    }
    Ok(())
}

impl Queue {
    pub fn replace(&self, mut catalog: Catalog) -> Result<()> {
        let db = self.store.lock().unwrap();
        restore(&db, &mut catalog)?;
        *self.catalog.write().unwrap() = catalog;
        Ok(())
    }
    pub fn enqueue(&self, r: Request) -> Result<usize> {
        let mut db = self.store.lock().unwrap();
        let catalog = self.catalog.read().unwrap();
        let tx = db.transaction()?;
        let count = {
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO jobs(show,kind,title,priority) VALUES(?,?,?,?)",
            )?;
            if matches!(r.action, Action::All) {
                let mut n = 0;
                for s in catalog.shows.iter().filter(|s| !s.local && !s.removed) {
                    n += insert.execute(params![s.id, "refresh", "", 2])?;
                }
                n
            } else {
                let current = catalog.positions.get(&r.id).map(|&i| &catalog.shows[i]);
                let title = r.title.trim();
                if r.id <= 0
                    || title.len() > 240
                    || (current.is_none() && (!matches!(r.action, Action::Add) || title.is_empty()))
                {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                let (kind, priority) = match r.action {
                    Action::Add => ("add", 0),
                    Action::Remove => ("remove", 0),
                    Action::Refresh => ("refresh", 2),
                    Action::Update => ("update", 1),
                    Action::All => unreachable!(),
                };
                if priority == 0 {
                    tx.execute("DELETE FROM jobs WHERE show=? AND priority=0 AND kind<>? AND state='queued'",params![r.id,kind])?;
                } else if current.is_some_and(|s| s.removed || s.local) {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                insert.execute(params![
                    r.id,
                    kind,
                    if current.is_none() { title } else { "" },
                    priority
                ])?
            }
        };
        tx.commit()?;
        self.wake.notify_all();
        Ok(count)
    }
    pub fn status(&self) -> Result<Status> {
        let db = self.store.lock().unwrap();
        let mut s = Status {
            workers: self.workers,
            queued: 0,
            running: 0,
            completed: 0,
            failed: 0,
            recovered: self.recovered,
            recent: vec![],
        };
        let mut stmt = db.prepare("SELECT state,count(*) FROM jobs GROUP BY state")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let n = r.get(1)?;
            match r.get::<_, String>(0)?.as_str() {
                "queued" => s.queued = n,
                "running" => s.running = n,
                "done" => s.completed = n,
                _ => s.failed = n,
            }
        }
        s.recent = db
            .prepare("SELECT show,kind,state,error FROM jobs ORDER BY seq DESC LIMIT 8")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<Vec<_>>>()?;
        Ok(s)
    }
    fn claim(db: &Connection) -> Result<Option<Job>> {
        // The store mutex serializes selection and claim. Workers release it during source reads.
        let job=db.query_row("SELECT seq,show,kind,title FROM jobs WHERE state='queued' ORDER BY priority,seq LIMIT 1",[],
            |r|Ok(Job{key:r.get(0)?,id:r.get(1)?,kind:r.get(2)?,title:r.get(3)?})).optional()?;
        if let Some(j) = &job {
            db.execute("UPDATE jobs SET state='running' WHERE seq=?", [j.key])?;
        }
        Ok(job)
    }
    fn step(&self, read: &impl Fn(i64) -> Result<Show>) -> Result<bool> {
        let mut db = self.store.lock().unwrap();
        let Some(job) = Self::claim(&db)? else {
            let _wait = self
                .wake
                .wait_timeout(db, Duration::from_millis(250))
                .unwrap();
            return Ok(false);
        };
        if matches!(job.kind.as_str(), "add" | "remove") {
            let removed = job.kind == "remove";
            let tx = db.transaction()?;
            tx.execute("INSERT INTO membership VALUES(?,?,?) ON CONFLICT(show) DO UPDATE SET removed=excluded.removed",params![job.id,job.title,removed])?;
            tx.execute("UPDATE jobs SET state='done' WHERE seq=?", [job.key])?;
            tx.commit()?;
            self.catalog
                .write()
                .unwrap()
                .membership(job.id, job.title, removed);
        } else {
            drop(db);
            let result = read(job.id);
            let db = self.store.lock().unwrap();
            match result {
                Ok(mut show) => {
                    let mut cat = self.catalog.write().unwrap();
                    if let Some(&i) = cat.positions.get(&job.id) {
                        let prev = &mut cat.shows[i];
                        show.removed = prev.removed;
                        if job.kind == "update" {
                            *prev = show
                        } else {
                            prev.stats = show.stats
                        }
                        db.execute(
                            "UPDATE jobs SET state='done',episodes=? WHERE seq=?",
                            params![prev.stats.episodes, job.key],
                        )?;
                    } else {
                        db.execute("UPDATE jobs SET state='failed',error='Missing catalog entry' WHERE seq=?",[job.key])?;
                    }
                }
                Err(e) => {
                    db.execute(
                        "UPDATE jobs SET state='failed',error=? WHERE seq=?",
                        params![e.to_string(), job.key],
                    )?;
                }
            }
        }
        Ok(true)
    }
    pub fn start(
        self: &Arc<Self>,
        readers: Vec<Arc<Mutex<Connection>>>,
    ) -> Vec<thread::JoinHandle<()>> {
        readers
            .into_iter()
            .map(|reader| {
                let queue = self.clone();
                thread::spawn(move || {
                    while !queue.stop.load(Ordering::Relaxed) {
                        if let Err(e) =
                            queue.step(&|id| library::read_one(&reader.lock().unwrap(), id))
                        {
                            eprintln!("Queue storage error: {e}");
                            thread::sleep(Duration::from_secs(1));
                        }
                    }
                })
            })
            .collect()
    }
}
pub fn stress(
    path: &Path,
    catalog: Shared,
    readers: Vec<Arc<Mutex<Connection>>>,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let n = readers.len();
    let request = |action, id| Request {
        action,
        id,
        title: String::new(),
    };
    let q = open(Some(path), catalog.clone(), n)?;
    let total = q.enqueue(request(Action::All, 0))?;
    if total == 0 {
        return Err("Expected a fresh stress database and nonempty library".into());
    }
    let duplicates = q.enqueue(request(Action::All, 0))?;
    assert_eq!(duplicates, 0);
    let interrupted = Queue::claim(&q.store.lock().unwrap())?.unwrap();
    drop(q);
    let q = open(Some(path), catalog.clone(), n)?;
    assert_eq!(q.recovered, 1);
    let start = Instant::now();
    let threads = q.start(readers);
    let count = || {
        q.store
            .lock()
            .unwrap()
            .query_row("SELECT count(*) FROM jobs WHERE state='done'", [], |r| {
                r.get::<_, usize>(0)
            })
    };
    let wait = |ready: &dyn Fn() -> bool| {
        while !ready() {
            assert!(
                start.elapsed() < Duration::from_secs(180),
                "queue timed out"
            );
            thread::sleep(Duration::from_millis(1))
        }
    };
    wait(&|| count().unwrap() > 0);
    let id = interrupted.id;
    let removed = || {
        let c = catalog.read().unwrap();
        c.shows[c.positions[&id]].removed
    };
    let mut timings = Vec::new();
    for action in [Action::Remove, Action::Add] {
        let before = removed();
        let t = Instant::now();
        q.enqueue(request(action, id))?;
        wait(&|| removed() != before);
        timings.push((t.elapsed(), count()?));
    }
    q.enqueue(request(Action::Update, id))?;
    wait(&|| {
        let s = q.status().unwrap();
        s.running + s.queued == 0
    });
    let elapsed = start.elapsed();
    q.stop.store(true, Ordering::Relaxed);
    q.wake.notify_all();
    for t in threads {
        t.join().expect("worker panic");
    }
    let status = q.status()?;
    let (distinct, episodes): (usize, u64) = q.store.lock().unwrap().query_row(
        "SELECT count(DISTINCT show),sum(episodes) FROM jobs WHERE kind='refresh' AND state='done'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let expected: u64 = catalog
        .read()
        .unwrap()
        .shows
        .iter()
        .map(|s| s.stats.episodes)
        .sum();
    assert_eq!(episodes, expected);
    assert_eq!(distinct, total);
    assert_eq!(status.completed, total + 3);
    assert_eq!(status.failed, 0);
    assert!(!removed());
    println!(
        "workers={n} shows={distinct} episodes={episodes} completed={} failed={} duplicates_skipped={total} recovered={} elapsed={elapsed:?} remove_and_add_latency_and_completed_count={timings:?}",
        status.completed, status.failed, status.recovered
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Arc<Queue> {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE tv_shows(indexer_id,show_name,custom_name,network,status,startyear,anime,paused,quality,genre,show_size);
            CREATE TABLE tv_episodes(showid,season,episode,airdate,status);
            INSERT INTO tv_shows(indexer_id,show_name) VALUES(1,'One'),(2,'Two');").unwrap();
        open(None, Arc::new(RwLock::new(library::load(&db).unwrap())), 2).unwrap()
    }
    fn req(action: Action, id: i64) -> Request {
        Request {
            action,
            id,
            title: String::new(),
        }
    }
    #[test]
    fn priorities_dedup_and_fifo() {
        let q = fixture();
        assert_eq!(q.enqueue(req(Action::All, 0)).unwrap(), 2);
        assert_eq!(q.enqueue(req(Action::Refresh, 1)).unwrap(), 0);
        q.enqueue(req(Action::Update, 2)).unwrap();
        q.enqueue(req(Action::Remove, 1)).unwrap();
        let db = q.store.lock().unwrap();
        for (kind, id) in [("remove", 1), ("update", 2), ("refresh", 1), ("refresh", 2)] {
            let job = Queue::claim(&db).unwrap().unwrap();
            assert_eq!((job.kind.as_str(), job.id), (kind, id));
        }
    }
    #[test]
    fn failure_does_not_block_later_jobs() {
        let q = fixture();
        q.enqueue(req(Action::Refresh, 1)).unwrap();
        q.step(&|_| Err(rusqlite::Error::QueryReturnedNoRows))
            .unwrap();
        q.enqueue(Request {
            action: Action::Add,
            id: 3,
            title: "New".into(),
        })
        .unwrap();
        q.step(&|_| unreachable!()).unwrap();
        let status = q.status().unwrap();
        assert_eq!((status.completed, status.failed, status.running), (1, 1, 0));
        assert!(q.catalog.read().unwrap().positions.contains_key(&3));
        assert_eq!(q.enqueue(req(Action::All, 0)).unwrap(), 2);
    }
    #[test]
    fn last_membership_action_wins() {
        let q = fixture();
        q.enqueue(req(Action::Remove, 1)).unwrap();
        q.enqueue(req(Action::Add, 1)).unwrap();
        assert_eq!(q.status().unwrap().queued, 1);
        q.step(&|_| unreachable!()).unwrap();
        assert!(!q.catalog.read().unwrap().shows[0].removed);
    }
}

mod audit;
mod library;
mod migrate;
mod queue;
mod release;
mod stats;
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
};
use library::{Catalog, Filter};
use rusqlite::{Connection, OpenFlags};
use std::{
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

#[derive(Clone)]
struct App {
    queue: Arc<queue::Queue>,
    shows: Arc<RwLock<Catalog>>,
    db: Arc<Mutex<Connection>>,
}

async fn jobs(State(app): State<App>) -> Result<Json<queue::Status>, StatusCode> {
    let q = app.queue;
    tokio::task::spawn_blocking(move || q.status())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}
async fn enqueue(
    State(app): State<App>,
    Json(request): Json<queue::Request>,
) -> Result<Json<usize>, StatusCode> {
    let q = app.queue;
    tokio::task::spawn_blocking(move || q.enqueue(request))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .map_err(|_| StatusCode::BAD_REQUEST)
}

async fn shows(State(app): State<App>, Query(filter): Query<Filter>) -> Json<library::Page> {
    Json(library::list(&app.shows.read().unwrap(), &filter))
}

async fn episodes(
    State(app): State<App>,
    Path(id): Path<i64>,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<library::Episode>>, StatusCode> {
    tokio::task::spawn_blocking(move || library::episodes(&app.db.lock().unwrap(), id, filter.page))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .map_err(|err| {
            eprintln!("{err}");
            StatusCode::SERVICE_UNAVAILABLE
        })
}

async fn preview(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(input): Json<release::Candidate>,
) -> Result<Json<release::Preview>, StatusCode> {
    if input.name.trim().is_empty() || input.name.len() > 2048 {
        return Err(StatusCode::BAD_REQUEST);
    }
    tokio::task::spawn_blocking(move || release::preview(&app.db.lock().unwrap(), id, input))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => StatusCode::NOT_FOUND,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        })
}

fn version(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("PRAGMA data_version", [], |row| row.get(0))
}

fn refresh(app: App, db: Connection, mut current: i64) {
    loop {
        std::thread::sleep(Duration::from_secs(30));
        let update = (|| -> rusqlite::Result<()> {
            let next = version(&db)?;
            if current != next || stats::today(&db)? != app.shows.read().unwrap().day {
                let rows = library::load(&db)?;
                app.queue.replace(rows)?;
                current = next;
            }
            Ok(())
        })();
        if let Err(err) = update {
            eprintln!("Keeping previous catalog: {err}");
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(arg) = std::env::args_os().nth(1) else {
        eprintln!(
            "Usage: seriesforge <database> | --demo | --parse NAME | --stress DATABASE | --audit DATABASE | --migrate SOURCE NEW_DIRECTORY"
        );
        std::process::exit(2);
    };
    if arg == "--migrate" {
        let args: Vec<_> = std::env::args_os().skip(2).collect();
        if args.len() != 2 {
            return Err("Usage: seriesforge --migrate SOURCE NEW_DIRECTORY".into());
        }
        return migrate::migrate(args[0].as_ref(), args[1].as_ref());
    }
    if arg == "--parse" {
        let name = std::env::args().nth(2).ok_or("Expected a release name")?;
        println!(
            "{}",
            serde_json::to_string_pretty(&release::parse(&name, false))?
        );
        return Ok(());
    }
    let audit = arg == "--audit";
    let stress = arg == "--stress";
    let arg = if audit || stress {
        std::env::args_os().nth(2).ok_or("Expected database path")?
    } else {
        arg
    };
    let demo = arg == "--demo";
    let open = || -> rusqlite::Result<Connection> {
        let db = Connection::open_with_flags(
            &arg,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA mmap_size=536870912; PRAGMA cache_size=-16384;")?;
        Ok(db)
    };
    let db = if demo { library::demo()? } else { open()? };
    if !demo {
        let schema: (i64, i64) = db.query_row(
            "SELECT db_version,db_minor_version FROM db_version",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if schema != (44, 9) {
            return Err(
                "Expected 44.9. Use --migrate SOURCE NEW_DIRECTORY for the 44.2 fork.".into(),
            );
        }
    }
    if audit {
        println!("{}", serde_json::to_string_pretty(&audit::run(&db)?)?);
        return Ok(());
    }
    let reader = if demo { None } else { Some(open()?) };
    let current = reader
        .as_ref()
        .map(version)
        .transpose()?
        .unwrap_or_default();
    let start = Instant::now();
    let rows = library::load(&db)?;
    eprintln!("Loaded {} shows in {:?}", rows.shows.len(), start.elapsed());
    let catalog = Arc::new(RwLock::new(rows));
    let workers = std::env::var("SERIESFORGE_WORKERS")
        .unwrap_or_else(|_| "4".into())
        .parse::<usize>()?;
    if !(1..=16).contains(&workers) {
        return Err("SERIESFORGE_WORKERS must be 1 through 16".into());
    }
    let db = Arc::new(Mutex::new(db));
    let readers = (0..workers)
        .map(|_| {
            if demo {
                Ok(db.clone())
            } else {
                open().map(|c| Arc::new(Mutex::new(c)))
            }
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if stress {
        let folder = std::env::temp_dir().join(format!(
            "seriesforge-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir(&folder)?;
        let file = folder.join("stress.db");
        queue::stress(&file, catalog, readers)?;
        std::fs::remove_file(&file)?;
        std::fs::remove_file(file.with_extension("db.lock"))?;
        std::fs::remove_dir(folder)?;
        return Ok(());
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8185").await?;
    let sidecar = std::path::Path::new(&arg).with_extension("seriesforge.db");
    let queue = queue::open(
        (!demo).then_some(sidecar.as_path()),
        catalog.clone(),
        workers,
    )?;
    let _workers = queue.start(readers);
    let state = App {
        queue,
        shows: catalog,
        db,
    };
    if let Some(reader) = reader {
        let app = state.clone();

        std::thread::spawn(move || refresh(app, reader, current));
    }
    let router =
        Router::new()
            .route(
                "/",
                get(move || async move {
                    Html(include_str!("index.html").replace(
                        "{{mode}}",
                        if demo {
                            "Demo library"
                        } else {
                            "Local library"
                        },
                    ))
                }),
            )
            .route("/preview/{id}", post(preview))
            .route("/queue", get(jobs).post(enqueue))
            .route("/shows", get(shows))
            .route("/episodes/{id}", get(episodes))
            .layer(axum::middleware::from_fn(
                |headers: HeaderMap,
                 request: axum::extract::Request,
                 next: axum::middleware::Next| async move {
                    if !matches!(
                        headers.get("host").and_then(|v| v.to_str().ok()),
                        Some("127.0.0.1:8185" | "localhost:8185")
                    ) {
                        return Err(StatusCode::FORBIDDEN);
                    }
                    let mut response = next.run(request).await;
                    response
                        .headers_mut()
                        .insert("cache-control", "no-store".parse().unwrap());
                    Ok(response)
                },
            ))
            .with_state(state);
    eprintln!("Open http://127.0.0.1:8185");
    axum::serve(listener, router).await?;
    Ok(())
}

# SeriesForge

SeriesForge is a Rust TV library manager built for large collections. Browse a library, see which episodes are missing, and check whether a release matches your HEVC preferences. A persistent priority queue keeps interactive changes responsive while the library refreshes.

**v0.4.0 · Local preview**
SeriesForge reads a compatible SickChill SQLite database and keeps its own changes separately. It runs as a native executable with an embedded web interface. Python, Docker, and a separate web server are unnecessary.

## Quick start

Install stable Rust 1.89 or newer and a C compiler for bundled SQLite. On Windows, use the Visual Studio C++ build tools with the Windows SDK.

~~~powershell
git clone https://github.com/Jusedawg/SeriesForge.git
cd SeriesForge
cargo build --release --locked
.\target\release\seriesforge.exe --demo
~~~

Open [127.0.0.1:8185](http://127.0.0.1:8185). The demo creates 12,000 shows and 1.2 million episodes in memory. Try **Refresh all shows**, then remove and restore a show while the queue drains. Stop the server with Ctrl+C. Demo changes disappear on exit.

The server listens on loopback and has no login. Use it on a trusted machine and keep it off public networks.

## Open an existing library

SeriesForge expects schema 44.9 from the [SickChill HEVC fork](https://github.com/Jusedawg/SickChill). Its 22-bit allowed and preferred quality fields differ from stock SickChill profiles. A matching schema version alone does not establish profile compatibility.

~~~powershell
.\target\release\seriesforge.exe "D:\TV\Library\sickchill.db"
~~~

The source opens read-only. The directory must be writable so SeriesForge can create **sickchill.seriesforge.db** beside the source. This companion database holds job history and library membership. Keep it with the corresponding source when moving the library. Use a consistent SQLite backup or stop the application before copying files.

### Upgrading the HEVC fork from 44.2

Use a consistent offline copy containing sickchill.db, cache.db, and failed.db. The destination directory must be new.

~~~powershell
.\target\release\seriesforge.exe --migrate "D:\TV\Snapshot" "D:\TV\Upgraded"
.\target\release\seriesforge.exe "D:\TV\Upgraded\sickchill.db"
~~~

The migration targets the fork's main 44.2 layout with custom names and preferred words, cache version 1 with a results table, and failed version 1. It rebuilds episode indexes, preserves DVD ordering, calculates show sizes, adds TMDB metadata support, and upgrades the cache and failed-download tables. It checks each output with SQLite integrity_check before renaming it. If a step fails, retry with a fresh destination and keep the original snapshot.

## Working with shows

| Action | Behavior |
| --- | --- |
| Add a local show | Enter a TVDB ID and title. New entries have no episodes until matching data exists in the source. An existing ID restores its entry. |
| Remove or restore | Changes SeriesForge membership only. Use the Removed shows filter to restore a show. Media files and source records stay intact. |
| Update metadata | Reloads the selected show's metadata, quality profile, and episode statistics from SQLite. |
| Refresh episodes | Recalculates episode statistics for one show. |
| Refresh all shows | Queues a refresh for each visible source-backed show across the library, independent of search filters. |

The **Activity** panel shows pending, running, completed, failed, and recovered work. Add, remove, and restore requests take priority over metadata updates, followed by background refreshes. Equal priorities run in submission order as workers become available. Running work finishes normally. A second request for the same show and action is ignored while the first is queued or running. Interrupted jobs return to the queue at startup.

The default pool uses four workers. Set SERIESFORGE_WORKERS to a value from 1 through 16 before launching.

~~~powershell
$env:SERIESFORGE_WORKERS = "4"
.\target\release\seriesforge.exe "D:\TV\Library\sickchill.db"
~~~

The catalog stays in memory. Every 30 seconds a dedicated reader checks for source commits and a change of local date. The previous snapshot stays available while a replacement loads. The toolbar Refresh button rereads the current view.

## Release and quality checks

Open a show and click **Check release** on an episode. Paste a candidate name and choose **Preview only**. Enable **Include corrections** to check PROPER, REPACK, and REAL releases against available group, codec, episode, and history information.

~~~powershell
.\target\release\seriesforge.exe --parse "Example.S2016E37.720p.WEB-DL.H.265-GROUP.mkv"
.\target\release\seriesforge.exe --audit "D:\TV\Library\sickchill.db"
~~~

- The parser recognizes numbered episodes, SD through 8K, HEVC, AVC, and common broadcast, web, and disc sources.
- The first preferred quality is final. When the preferred list is empty, the first allowed quality is final.
- The audit compares saved releases or filenames with stored qualities and prints aggregate JSON. Missing evidence and disagreements are reported separately. No records are rewritten.
- The HEVC badge describes a profile. Release checks use names and database metadata without scanning media files.
- Progress counts downloaded and archived regular episodes. Specials, episode zero, and unknown dates are excluded from the progress denominator. Recorded size counts shared file locations once per show.

## Stress test

~~~powershell
.\target\release\seriesforge.exe --stress "D:\TV\Library\sickchill.db"
~~~

The command uses a temporary queue and a read-only source. It submits the entire library twice, simulates an interrupted claim, restarts the queue, and inserts remove, restore, and metadata update requests while workers run. It checks distinct show completions, episode counts, duplicate suppression, and failures.

One Windows release-build run per worker count on a local SQLite snapshot gave these results. Times cover queue processing after startup and submission. They exclude external services, media scanning, and browser rendering.

| Workers | Shows | Episodes | Jobs completed | Failures | Elapsed |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 11,974 | 588,509 | 11,977 | 0 | 3.60 s |
| 4 | 11,974 | 588,509 | 11,977 | 0 | 2.51 s |
| 8 | 11,974 | 588,509 | 11,977 | 0 | 2.39 s |

## Development

~~~powershell
cargo fmt --check
cargo test --release --locked
cargo clippy --release --locked --all-targets -- -D warnings
~~~

Please keep personal database files, media paths, and configuration secrets out of issues and commits. Synthetic release names and minimal test fixtures are useful for reproducing parser issues.

## Scope and roadmap

SeriesForge currently handles local browsing, queue management, and release previews. Keep your existing automation for online TVDB updates, provider searches, scheduled downloads, and post-processing. Future work includes external metadata synchronization, scene aliases, date-based releases, absolute anime numbering, and season packs.

## License and origins

SeriesForge grew out of [Jusedawg's HEVC fork](https://github.com/Jusedawg/SickChill) of [SickChill](https://github.com/SickChill/SickChill). It preserves that fork's quality flags and database conventions. Distributed under [GPL-3.0-or-later](LICENSE).

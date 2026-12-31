# SickChill Rust 0.3.0

This release covers browsing the HEVC fork's SQLite library. It runs independently of the Python server. Keep Python running for search providers, scheduled updates, downloads, post-processing and changes to your library.

## Start on Windows

From the repository root, build with stable Rust and a C compiler for the bundled SQLite library.

    cargo build --release --locked --manifest-path rust/Cargo.toml
    .\rust\target\release\sickchill-v03.exe --demo

Open http://127.0.0.1:8184 on the same machine. Press Ctrl+C to stop. To use the current HEVC fork, replace the demo option with the database path.

    .\rust\target\release\sickchill-v03.exe "D:\SickChill\data\sickchill.db"

The example path is illustrative. Use the database in the configured SickChill data directory. Browsing opens a 44.9 database read-only. For a separate snapshot of a running instance, use SQLite's backup facility so pending WAL data is included. The server has no login. Keep it on loopback and avoid exposing it through a proxy.

Quality masks assume the fork's 22-bit fields. Stock 16-bit SickChill profiles can have different meanings for the same values. HEVC filtering examines allowed and preferred profiles. Episode quality comes from stored episode status. This viewer does not inspect media files.

## Upgrade a copied 44.2 database set

Run once on a consistent, offline snapshot of the fork. The output directory must be new.

    .\rust\target\release\sickchill-v03.exe --migrate .\Data .\Data\rust-v0.2
    .\rust\target\release\sickchill-v03.exe .\Data\rust-v0.2\sickchill.db

The migration reads the original files using SQLite backup. It targets main 44.2 with custom_name and rls_prefer_words, cache 1 with results, and failed 1. It rebuilds episode indexes, adds a covering index, backfills season order and stored size, and upgrades IMDb metadata. Cache 6 deduplicates scene names and adds lookup indexes and TVDB data tables. Failed 1 gains dead_urls. Each database is checked separately before its final rename. If a step fails, leave the incomplete output aside and retry with a new destination. Do not mix files across snapshots. Do not use this command to upgrade a live installation.

The summary covers the entire library even while filtering. Recorded size uses database metadata, counting a shared location once per show. Episode counts include specials, but progress excludes specials, episode zero and unknown dates. Downloaded includes archived. Wanted counts only aired wanted episodes. Air dates follow the Python home list with specials disabled. The HEVC badge refers to a profile and does not confirm a downloaded codec.

## Release checks

    .\rust\target\release\sickchill-v03.exe .\Data\rust-v0.2\sickchill.db
    .\rust\target\release\sickchill-v03.exe --parse "Example.S2016E37.720p.WEB-DL.H.265-GROUP.mkv"
    .\rust\target\release\sickchill-v03.exe --audit .\Data\rust-v0.2\sickchill.db

Open a show and choose **Check release** on one episode. Paste a candidate name and choose **Preview only**. The same check is available through POST /preview/{episode_id} with a JSON body containing name and an optional propers boolean. A paused show is marked separately. No action is scheduled.

This checks automatic quality selection for one numbered episode. Titles must match the show or custom title after normalization. Single-episode SxxExx and 1x02 names are supported. Alternate scene numbering, date-only names, absolute anime numbering and packs need separate matching. A preferred quality wins even if its numeric flag is lower. With no preferences the first allowed quality is final. Include corrections enables stricter checks for a same-quality PROPER, REAL or REPACK against the prior group, codec, episode and available history. No manual override or media inspection is performed.

The audit reads one stored release name per episode or falls back to its filename. It prints aggregate JSON without filenames. Compare exact with disagreements only. Missing names, insufficient tags, unknown stored quality and invalid statuses are separate. The difference map is stored quality to inferred quality. Episode-number conflicts are independent of quality comparisons. Outside-final counts describe profiles only and do not constitute a download queue. Never use a disagreement alone to change a stored quality.

## Behavior and verification

The sorted catalog lives in memory. Every 30 seconds a dedicated connection checks SQLite data_version and the local date. It rebuilds the catalog and statistics together after a commit or date change. A failed refresh keeps the previous snapshot. Refresh requests the current snapshot. Restart after replacing the database file. Show pages contain at most 50 rows. Each episode request reads one show using the existing showid index and asks for one additional row to detect the next page.

    cargo test --release --locked --manifest-path rust/Cargo.toml
    cargo clippy --release --locked --manifest-path rust/Cargo.toml --all-targets -- -D warnings

The demo creates 12,000 synthetic shows and 1.2 million episodes in memory. It does not access your library. Test the last show page at /shows?page=240, a search at /shows?q=series%2011999, HEVC profiles at /shows?kind=hevc and episode details at /episodes/3.

## Next migration steps

1. Measure real database latency, memory use and background activity. Compare the same operations in both implementations.
2. Review historical disagreements and add scene aliases and absolute episode mapping before automating release selection.
3. Port the queue with bounded workers, deduplication and priority for interactive add/remove operations.
4. Move writes and download integrations one at a time. Give each operation one owner to prevent duplicate downloads and concurrent state changes.

//! Throwaway trial of the crabsim file (spec issue 478, step F1): one SQLite file holding models,
//! their history and the results, saved, opened and queried as crabsim would, by several processes
//! at once. `crabsim-file-trial --folder <folder> [--mb 500] [--quick]` prints its numbers.
//!
//! The results tables and the history are those of `catalogue/src/store.rs` and `history.rs`.

use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

type R<T> = Result<T, Box<dyn std::error::Error>>;

const TABLES: &str = "
CREATE TABLE files (path TEXT PRIMARY KEY, version INTEGER, text TEXT, counter INTEGER);
CREATE TABLE versions (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, hash TEXT NOT NULL, text BLOB NOT NULL);
CREATE INDEX versions_by_path ON versions (path);
CREATE TABLE entries (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, at INTEGER NOT NULL, author TEXT NOT NULL, wording TEXT NOT NULL, before INTEGER, after INTEGER NOT NULL);
CREATE INDEX entries_by_path ON entries (path);
CREATE TABLE statistics (run TEXT NOT NULL, observation INTEGER NOT NULL, object TEXT NOT NULL, class TEXT NOT NULL, built_in_class TEXT NOT NULL, statistic TEXT NOT NULL, value REAL NOT NULL);
CREATE INDEX statistics_by_run ON statistics (run, statistic, object);
CREATE INDEX statistics_by_object ON statistics (run, object);
";
const APPLICATION_ID: i64 = 0x6372_6162;
/// The undo history's limit for a model.
const HISTORY_BYTES: i64 = 50 << 20;
const STATISTICS: [&str; 13] = ["working_share", "blocked_share", "waiting_share", "failed_share", "paused_share", "entered", "left", "mean_mus", "max_mus", "mean_time_s", "throughput_per_hour", "setup_share", "unplanned_share"];

// --- What is saved ---

/// How a crabsim file is written.
#[derive(Clone, Copy)]
struct Way {
    name: &'static str,
    journal: &'static str,
    synchronous: &'static str,
    /// The log's content is moved into the file after each save.
    move_in: bool,
    /// The model's text is kept once, as the newest version of its history.
    once: bool,
    /// History texts are compressed.
    packed: bool,
    /// Asks for the file every millisecond while another program writes, rather than as SQLite
    /// does, after 1, 2, 5 and up to 100 ms.
    eager: bool,
}

const WAL: Way = Way { name: "log, flushed at the save and when moved in", journal: "WAL", synchronous: "FULL", move_in: true, once: false, packed: false, eager: false };
const WAYS: [Way; 8] = [
    WAL,
    Way { name: "log, flushed only when moved in", synchronous: "NORMAL", ..WAL },
    Way { name: "log, never moved in by the save", move_in: false, ..WAL },
    Way { name: "log, history packed", packed: true, ..WAL },
    Way { name: "log, text kept once", once: true, ..WAL },
    Way { name: "older journal", journal: "DELETE", move_in: false, ..WAL },
    Way { name: "log, asking every millisecond", eager: true, ..WAL },
    // Kept once and compressed: only the history holds the text, and the file's row names it.
    Way { name: "log, text kept once and packed", once: true, packed: true, eager: true, ..WAL },
];
const PACKED: usize = 7;
const OLDER_PACKED: Way = Way { name: "older journal, text kept once and packed", once: true, packed: true, journal: "DELETE", move_in: false, ..WAL };

fn way(name: &str) -> Way {
    WAYS.into_iter().chain([OLDER_PACKED]).find(|way| way.name == name).unwrap()
}

fn open(file: &Path, way: Way) -> rusqlite::Result<Connection> {
    let mut connection = Connection::open(file)?;
    connection.busy_timeout(Duration::from_secs(10))?;
    if way.eager {
        connection.busy_handler(Some(|tries| {
            std::thread::sleep(Duration::from_millis(1));
            tries < 10_000
        }))?;
    }
    connection.query_row(&format!("PRAGMA journal_mode = {}", way.journal), [], |row| row.get::<_, String>(0))?;
    connection.pragma_update(None, "synchronous", way.synchronous)?;
    // Only the save moves the log in, when asked to; otherwise as SQLite does by itself.
    if way.move_in {
        connection.pragma_update(None, "wal_autocheckpoint", 0)?;
    }
    Ok(connection)
}

/// A model's text of about `bytes`, different for each `counter` near its start and its end.
fn model(bytes: usize, counter: u64) -> String {
    // Most changes make the text longer or shorter, which moves everything after them: SQLite would
    // write only the pages that differ otherwise.
    let mut text = format!("{{\"format_version\": 5, \"counter\": {counter}, \"note\": \"{}\", \"instances\": [\n", "x".repeat(counter as usize % 29));
    let mut n = 0u64;
    while text.len() + 60 < bytes {
        let x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 47;
        text.push_str(&format!("  {{ \"name\": \"Station {n}\", \"class\": \"Station\", \"position\": {{ \"x\": {x}.0, \"y\": {}.5 }}, \"attributes\": {{ \"process_time\": \"{}.{}s\", \"capacity\": {} }} }},\n", n / 40, n % 97, n % 10, 1 + n % 4));
        n += 1;
    }
    text.push_str(&format!("], \"last\": {counter} }}"));
    text
}

fn packed(text: &str) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(text.as_bytes()).unwrap();
    encoder.finish().unwrap()
}

fn unpacked(bytes: &[u8]) -> String {
    let mut text = String::new();
    flate2::read::ZlibDecoder::new(bytes).read_to_string(&mut text).unwrap();
    text
}

struct Saved {
    /// Until the save is in the log, or in the file with the older journal.
    commit: Duration,
    /// Until it is moved into the file.
    whole: Duration,
    moved: bool,
}

/// One change of a model: its text, its step of the history and the history's limit, in one
/// transaction.
fn save(connection: &mut Connection, way: Way, path: &str, text: &str, counter: u64) -> rusqlite::Result<Saved> {
    let began = Instant::now();
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let hash = format!("{counter:064x}");
    if way.packed {
        transaction.prepare("INSERT INTO versions (path, hash, text) VALUES (?1, ?2, ?3)")?.execute((path, &hash, packed(text)))?;
    } else {
        transaction.prepare("INSERT INTO versions (path, hash, text) VALUES (?1, ?2, ?3)")?.execute((path, &hash, text))?;
    }
    let version = transaction.last_insert_rowid();
    let kept = (!way.once).then_some(text);
    transaction
        .prepare("INSERT INTO files (path, version, text, counter) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (path) DO UPDATE SET version = ?2, text = ?3, counter = ?4")?
        .execute((path, version, kept, counter as i64))?;
    transaction.execute("INSERT INTO entries (path, at, author, wording, before, after) VALUES (?1, 0, 'user', 'moved Station 1', ?2, ?2)", (path, version))?;
    loop {
        transaction.execute("DELETE FROM versions WHERE path = ?1 AND id NOT IN (SELECT after FROM entries WHERE path = ?1)", [path])?;
        let (count, size): (i64, i64) = transaction.query_row(
            "SELECT (SELECT COUNT(*) FROM entries WHERE path = ?1), (SELECT COALESCE(SUM(OCTET_LENGTH(text)), 0) FROM versions WHERE path = ?1)",
            [path],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if count <= 1 || (count <= 200 && size <= HISTORY_BYTES) {
            break;
        }
        transaction.execute("DELETE FROM entries WHERE id = (SELECT MIN(id) FROM entries WHERE path = ?1)", [path])?;
    }
    transaction.commit()?;
    let commit = began.elapsed();
    let moved = !way.move_in || move_in(connection)?;
    Ok(Saved { commit, whole: began.elapsed(), moved })
}

/// Moves the log's content into the file as far as nobody still reads what it replaces, without
/// waiting for anyone, and says whether all of it is in.
fn move_in(connection: &Connection) -> rusqlite::Result<bool> {
    connection.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| Ok(row.get::<_, i64>(0)? == 0 && row.get::<_, i64>(1)? == row.get::<_, i64>(2)?))
}

/// One observation's figures, `objects` times 13 rows, in transactions of at most `at_once` rows.
fn observation(connection: &mut Connection, run: &str, number: usize, objects: usize, at_once: usize) -> rusqlite::Result<(Duration, Duration)> {
    let (began, mut longest) = (Instant::now(), Duration::ZERO);
    let rows = objects * STATISTICS.len();
    let mut row = 0;
    while row < rows {
        let one = Instant::now();
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut insert = transaction.prepare("INSERT INTO statistics VALUES (?1, ?2, ?3, 'Station', 'Station', ?4, ?5)")?;
            for row in row..rows.min(row + at_once) {
                let object = row / STATISTICS.len();
                insert.execute((run, number as i64, format!("Station {object}"), STATISTICS[row % STATISTICS.len()], (row * 31 % 1000) as f64 / 1000.0))?;
            }
        }
        transaction.commit()?;
        longest = longest.max(one.elapsed());
        row = row.saturating_add(at_once);
        // Another program waiting asks every millisecond: gives it its turn.
        if row < rows {
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    Ok((began.elapsed(), longest))
}

// --- Measuring ---

struct Times(Vec<f64>);

impl Times {
    fn at(&self, share: f64) -> f64 {
        let mut sorted = self.0.clone();
        sorted.sort_by(f64::total_cmp);
        sorted.get(((sorted.len() as f64 - 1.0) * share).round() as usize).copied().unwrap_or(f64::NAN)
    }
    fn words(&self) -> String {
        format!("{:.1} | {:.1} | {:.1}", self.at(0.5), self.at(0.95), self.at(1.0))
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn mb(file: &Path) -> f64 {
    std::fs::metadata(file).map_or(0.0, |found| found.len() as f64 / 1e6)
}

fn beside(file: &Path, end: &str) -> PathBuf {
    PathBuf::from(format!("{}{end}", file.display()))
}

/// Drops what the system keeps of a file in memory, so the next opening reads the disk. On Windows
/// opening it unbuffered does so while no other handle is open.
fn forget_cached(file: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _ = std::fs::OpenOptions::new().read(true).custom_flags(0x2000_0000).open(file);
    }
    #[cfg(unix)]
    {
        let _ = File::open(file).map(|file| file.sync_all());
        let _ = std::fs::write("/proc/sys/vm/drop_caches", "3");
    }
}

fn whole(file: &Path) -> String {
    let check = || -> rusqlite::Result<String> { Connection::open(file)?.query_row("PRAGMA quick_check", [], |row| row.get(0)) };
    check().unwrap_or_else(|error| error.to_string())
}

/// Makes a crabsim file with `size` MB of results, a large model, a middle one and a small one.
fn make(file: &Path, size: f64) -> R<()> {
    for end in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(beside(file, end));
    }
    let mut connection = Connection::open(file)?;
    connection.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    connection.pragma_update(None, "synchronous", "OFF")?;
    connection.pragma_update(None, "application_id", APPLICATION_ID)?;
    connection.pragma_update(None, "user_version", 1)?;
    connection.execute_batch(TABLES)?;
    for (path, bytes) in MODELS {
        save(&mut connection, WAL, path, &model(bytes, 0), 0)?;
    }
    let mut run = 0;
    while mb(file) < size {
        run += 1;
        for number in 0..5 {
            observation(&mut connection, &format!("run-{run}"), number, 1000, usize::MAX)?;
        }
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    }
    Ok(())
}

const MODELS: [(&str, usize); 3] = [("network.json", 3_400_000), ("line-6006.json", 2_300_000), ("demo.json", 6_000)];

/// Today's way: the file written beside, flushed and swapped in, the old one kept by a hard link
/// until the step is done, and the history in a database of its own (ADR 0048).
fn today(folder: &Path, count: usize) -> R<()> {
    for (path, bytes) in MODELS {
        let history = folder.join("history.sqlite");
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(beside(&history, end));
        }
        let mut connection = open(&history, Way { move_in: false, ..WAL })?;
        connection.execute_batch(TABLES)?;
        let file = folder.join(path);
        std::fs::write(&file, model(bytes, 0))?;
        let mut times = Vec::new();
        for counter in 0..count as u64 + 20 {
            let text = model(bytes, counter);
            let began = Instant::now();
            let (new, was) = (folder.join("new"), folder.join("was"));
            let mut out = File::create(&new)?;
            out.write_all(text.as_bytes())?;
            out.sync_all()?;
            drop(out);
            std::fs::hard_link(&file, &was)?;
            std::fs::rename(&new, &file)?;
            save(&mut connection, Way { once: true, move_in: false, ..WAL }, path, &text, counter)?;
            std::fs::remove_file(&was)?;
            if counter >= 20 {
                times.push(ms(began.elapsed()));
            }
        }
        println!("| models folder, as today | {path} | {} | |", Times(times).words());
        std::fs::remove_file(&file)?;
    }
    Ok(())
}

/// Saves in each way in turn, a few at a time, so a disk that is slower for a while is so for all.
fn saves(file: &Path, ways: &[Way], count: usize) -> R<()> {
    for (path, bytes) in MODELS {
        let mut open_ways = ways.iter().map(|&way| Ok((way, format!("{path} {}", way.name), open(file, way)?, Vec::new(), Vec::new()))).collect::<rusqlite::Result<Vec<_>>>()?;
        // The history full first, as it is after an hour's work.
        for round in 0..(count + 20) as u64 / 5 {
            for (way, path, connection, commits, wholes) in &mut open_ways {
                for counter in round * 5..round * 5 + 5 {
                    let text = model(bytes, counter);
                    let saved = save(connection, *way, path, &text, counter)?;
                    // A connection of another way may still hold what it read last, never for long.
                    if counter >= 20 {
                        commits.push(ms(saved.commit));
                        wholes.push(ms(saved.whole));
                    }
                }
            }
        }
        for (way, path, connection, commits, wholes) in open_ways {
            println!("| {} | {} | {} | {:.1} |", way.name, path.split(' ').next().unwrap(), Times(wholes).words(), Times(commits).at(0.5));
            connection.execute("DELETE FROM versions WHERE path = ?1", [&path])?;
            connection.execute("DELETE FROM entries WHERE path = ?1", [&path])?;
            connection.execute("DELETE FROM files WHERE path = ?1", [&path])?;
        }
    }
    Ok(())
}

/// What the disk itself takes, to compare one computer with another.
fn disk(folder: &Path) -> R<()> {
    for (name, bytes) in [("4 kB", 4096), ("3.4 MB", 3_400_000), ("14 MB", 14_000_000)] {
        let (path, content) = (folder.join("disk"), vec![7u8; bytes]);
        std::fs::write(&path, &content)?;
        let mut times = Vec::new();
        for _ in 0..30 {
            let began = Instant::now();
            let mut out = std::fs::OpenOptions::new().write(true).open(&path)?;
            out.write_all(&content)?;
            out.sync_all()?;
            times.push(ms(began.elapsed()));
        }
        println!("| {name} written over and flushed | {} |", Times(times).words());
        std::fs::remove_file(&path)?;
    }
    let text = model(MODELS[0].1, 3);
    let (began, mut size) = (Instant::now(), 0);
    for _ in 0..10 {
        size = packed(&text).len();
    }
    println!("| Packing 3.4 MB into {} kB | {:.1} | | |", size / 1000, ms(began.elapsed()) / 10.0);
    let bytes = packed(&text);
    let began = Instant::now();
    for _ in 0..10 {
        assert_eq!(unpacked(&bytes).len(), text.len());
    }
    println!("| Unpacking it | {:.1} | | |", ms(began.elapsed()) / 10.0);
    Ok(())
}

/// What the window does when a file opens: is it crabsim's, which version, its tables, its files
/// with their texts, and its history's newest entries.
fn opening(file: &Path) -> rusqlite::Result<usize> {
    let connection = open(file, WAL)?;
    assert_eq!(connection.query_row("PRAGMA application_id", [], |row| row.get::<_, i64>(0))?, APPLICATION_ID);
    connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
    let read = connection.prepare("SELECT path, text FROM files")?.query_map([], |row| Ok(row.get::<_, String>(1)?.len()))?.sum::<rusqlite::Result<usize>>()?;
    connection.prepare("SELECT id, wording FROM entries ORDER BY id DESC LIMIT 50")?.query_map([], |row| row.get::<_, i64>(0))?.count();
    Ok(read)
}

fn open_and_copy(file: &Path, folder: &Path) -> R<()> {
    // Texts kept in `files` again, whichever way came last.
    let mut connection = open(file, WAL)?;
    for (path, bytes) in MODELS {
        save(&mut connection, WAL, path, &model(bytes, 1), 1)?;
    }
    drop(connection);
    let (mut cold, mut warm) = (Vec::new(), Vec::new());
    for _ in 0..7 {
        forget_cached(file);
        let began = Instant::now();
        opening(file)?;
        cold.push(ms(began.elapsed()));
        let began = Instant::now();
        opening(file)?;
        warm.push(ms(began.elapsed()));
    }
    println!("| Opening, not in memory | {} |", Times(cold).words());
    println!("| Opening again | {} |", Times(warm).words());
    let mut times = Vec::new();
    for _ in 0..5 {
        let safety = folder.join("safety.crabsim");
        let _ = std::fs::remove_file(&safety);
        let began = Instant::now();
        let connection = open(file, WAL)?;
        connection.execute("ATTACH ?1 AS safety", [safety.to_str().unwrap()])?;
        connection.execute_batch("CREATE TABLE safety.files AS SELECT * FROM main.files")?;
        connection.execute_batch("DETACH safety")?;
        times.push(ms(began.elapsed()));
    }
    println!("| Safety copy of the models | {} |", Times(times).words());
    let _ = std::fs::remove_file(folder.join("safety.crabsim"));
    forget_cached(file);
    let began = Instant::now();
    let answer = whole(file);
    println!("| Checking the whole file (`quick_check`: {answer}) | {:.0} | | |", ms(began.elapsed()));
    let copy = folder.join("copy.crabsim");
    let _ = std::fs::remove_file(&copy);
    let began = Instant::now();
    open(file, WAL)?.execute("VACUUM INTO ?1", [copy.to_str().unwrap()])?;
    println!("| Save a copy, compacted (`VACUUM INTO`) | {:.0} | | |", ms(began.elapsed()));
    std::fs::remove_file(&copy)?;
    let began = Instant::now();
    std::fs::copy(file, &copy)?;
    println!("| Copying the file as Explorer does | {:.0} | | |", ms(began.elapsed()));
    std::fs::remove_file(&copy)?;
    let connection = open(file, WAL)?;
    let began = Instant::now();
    let rows = connection.query_row(HEAVY, [], |row| row.get::<_, i64>(0))?;
    println!("| A query over every result ({rows} objects) | {:.0} | | |", ms(began.elapsed()));
    Ok(())
}

const HEAVY: &str = "SELECT count(*) FROM (SELECT object, statistic, AVG(value) FROM statistics GROUP BY object, statistic)";

// --- Several programs at once ---

/// One of the programs at work on the file, as a process of its own.
fn worker(arguments: &[String]) -> R<()> {
    let (role, file, way, seconds) = (arguments[0].as_str(), Path::new(&arguments[1]), way(&arguments[2]), arguments[3].parse::<u64>()?);
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut errors: Vec<String> = Vec::new();
    let mut times = Vec::new();
    let mut extra = String::new();
    let mut failed = |error: rusqlite::Error| errors.push(error.to_string());
    match role {
        // The window's user changing the large model, five times a second.
        "window" | "agent" => {
            let mut connection = open(file, way)?;
            let (path, bytes) = if role == "window" { MODELS[0] } else { MODELS[2] };
            let (mut counter, mut late) = (1000u64, 0);
            while Instant::now() < until {
                counter += 1;
                let text = model(bytes, counter);
                match save(&mut connection, way, path, &text, counter) {
                    Ok(saved) => {
                        times.push(ms(saved.commit));
                        late += usize::from(!saved.moved);
                    }
                    Err(error) => failed(error),
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            if way.move_in {
                extra = format!("{late} not moved in at once");
            }
        }
        // The window reading a model and where it stands, as it draws.
        "reader" => {
            let connection = open(file, way)?;
            while Instant::now() < until {
                let began = Instant::now();
                match connection.query_row("SELECT COALESCE(f.text, v.text), (SELECT count(*) FROM entries) FROM files f JOIN versions v ON v.id = f.version WHERE f.path = 'network.json'", [], |row| {
                    let kept = row.get_ref(0)?;
                    let kept = kept.as_bytes()?;
                    Ok(if kept.starts_with(b"{") { kept.len() } else { unpacked(kept).len() })
                }) {
                    Ok(_) => times.push(ms(began.elapsed())),
                    Err(error) => failed(error),
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        // An agent asking about every result, again and again.
        "query" => {
            while Instant::now() < until {
                let began = Instant::now();
                let ask = || -> rusqlite::Result<i64> {
                    let connection = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
                    connection.busy_timeout(Duration::from_secs(2))?;
                    connection.query_row(HEAVY, [], |row| row.get(0))
                };
                match ask() {
                    Ok(_) => times.push(ms(began.elapsed())),
                    Err(error) => failed(error),
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        // A run storing an observation a second: `objects` objects, `at_once` rows at a time.
        "run" => {
            let (objects, at_once) = (arguments[4].parse::<usize>()?, arguments[5].parse::<usize>()?);
            let mut connection = open(file, way)?;
            let (mut number, mut longest) = (0, Duration::ZERO);
            while Instant::now() < until {
                number += 1;
                match observation(&mut connection, "run-now", number, objects, at_once) {
                    Ok((all, one)) => {
                        if way.move_in {
                            move_in(&connection)?;
                        }
                        times.push(ms(all));
                        longest = longest.max(one);
                    }
                    Err(error) => failed(error),
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            extra = format!("longest transaction {:.0} ms", ms(longest));
        }
        _ => unreachable!(),
    }
    errors.sort();
    let refused = errors.len();
    errors.dedup();
    println!("| {} | {} | {} | {refused} {} | {extra} |", role, times.len(), Times(times).words(), errors.join("; "));
    Ok(())
}

fn start(arguments: &[&str]) -> R<Child> {
    Ok(Command::new(std::env::current_exe()?).arg("--worker").args(arguments).stdout(Stdio::piped()).spawn()?)
}

fn together(file: &Path, results: Option<&Path>, way: Way, seconds: u64, objects: usize, at_once: usize) -> R<()> {
    println!("\n**{}{}**, a run storing {} rows a second{}\n", way.name, if results.is_some() { ", results in a file of their own" } else { "" }, objects * STATISTICS.len(), if at_once < objects * 13 { format!(", {at_once} at a time with 3 ms between") } else { String::new() });
    println!("| Program | times | median ms | 95% | longest | refused | |\n|---|---|---|---|---|---|---|");
    // One program alone can change the journal.
    drop(open(file, way)?);
    let (file_text, seconds_text) = (file.to_str().unwrap(), seconds.to_string());
    let (objects, at_once) = (objects.to_string(), at_once.to_string());
    let mut all = Vec::new();
    for role in ["window", "agent", "reader", "query", "run"] {
        let file_text = if role == "query" || role == "run" { results.and_then(Path::to_str).unwrap_or(file_text) } else { file_text };
        all.push(start(&[role, file_text, way.name, &seconds_text, &objects, &at_once])?);
    }
    let began = Instant::now();
    let mut log: f64 = 0.0;
    while began.elapsed() < Duration::from_secs(seconds) {
        log = log.max(mb(&beside(file, "-wal")));
        std::thread::sleep(Duration::from_millis(50));
    }
    for mut child in all {
        let mut said = String::new();
        child.stdout.take().unwrap().read_to_string(&mut said)?;
        print!("{said}");
        child.wait()?;
    }
    let left: Vec<&str> = ["-wal", "-shm", "-journal"].into_iter().filter(|end| beside(file, end).exists()).collect();
    println!("\nThe log grew to {log:.0} MB. Left beside the file once all had closed it: {}.", if left.is_empty() { "nothing".into() } else { left.join(", ") });
    Ok(())
}

// --- What can go wrong ---

/// Saves until it is killed, saying nothing.
fn victim(arguments: &[String]) -> R<()> {
    let way = way(&arguments[1]);
    let pause = Duration::from_millis(arguments.get(2).map_or(Ok(0), |pause| pause.parse())?);
    let mut connection = open(Path::new(&arguments[0]), way)?;
    let mut counter = connection.query_row("SELECT counter FROM files WHERE path = 'network.json'", [], |row| row.get::<_, i64>(0))? as u64;
    println!("ready");
    loop {
        counter += 1;
        save(&mut connection, way, "network.json", &model(MODELS[0].1, counter), counter)?;
        std::thread::sleep(pause);
    }
}

/// Kills a program in the middle of its saves and looks whether every save is whole.
fn kills(folder: &Path, way: Way, count: u64) -> R<()> {
    let file = folder.join("killed.crabsim");
    make(&file, 0.0)?;
    let (mut torn, mut failed, mut in_a_save, mut last) = (0, Vec::new(), 0, 0);
    for round in 0..count {
        let mut child = Command::new(std::env::current_exe()?).arg("--victim").arg(&file).arg(way.name).stdout(Stdio::piped()).spawn()?;
        child.stdout.take().unwrap().read_exact(&mut [0; 5])?;
        std::thread::sleep(Duration::from_millis(20 + round * 37 % 200));
        child.kill()?;
        child.wait()?;
        in_a_save += usize::from(mb(&beside(&file, "-wal")) + mb(&beside(&file, "-journal")) > 0.0);
        let look = || -> rusqlite::Result<(i64, bool)> {
            let connection = open(&file, way)?;
            let (text, counter, hash): (String, i64, String) =
                connection.query_row("SELECT COALESCE(f.text, v.text), f.counter, v.hash FROM files f JOIN versions v ON v.id = f.version WHERE f.path = 'network.json'", [], |row| {
                    let kept = row.get_ref(0)?.as_bytes()?;
                    Ok((if kept.starts_with(b"{") { String::from_utf8_lossy(kept).into_owned() } else { unpacked(kept) }, row.get(1)?, row.get(2)?))
                })?;
            Ok((counter, text == model(MODELS[0].1, counter as u64) && hash == format!("{counter:064x}")))
        };
        match look() {
            Ok((counter, same)) => {
                torn += usize::from(!same || counter < last);
                last = counter;
            }
            Err(error) => failed.push(error.to_string()),
        }
    }
    println!("- {}: killed {count} times ({in_a_save} with a journal left), after {last} saves: {torn} torn or lost, {} that didn't open {failed:?}, `quick_check` {}", way.name, failed.len(), whole(&file));
    std::fs::remove_file(&file)?;
    Ok(())
}

/// Copies the file with Explorer's means while it is being saved, as a user or a backup may.
fn copies(folder: &Path, way: Way, pause: &str, count: usize) -> R<()> {
    let (file, copy) = (folder.join("copied.crabsim"), folder.join("a copy.crabsim"));
    make(&file, 30.0)?;
    let mut child = Command::new(std::env::current_exe()?).arg("--victim").arg(&file).arg(way.name).arg(pause).stdout(Stdio::piped()).spawn()?;
    child.stdout.take().unwrap().read_exact(&mut [0; 5])?;
    let (mut refused, mut damaged) = (Vec::new(), Vec::new());
    for _ in 0..count {
        match std::fs::copy(&file, &copy) {
            Ok(_) => {
                let answer = whole(&copy);
                if answer != "ok" {
                    damaged.push(answer.lines().next().unwrap_or_default().chars().take(80).collect::<String>());
                }
            }
            Err(error) => refused.push(error.to_string()),
        }
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(beside(&copy, end));
        }
    }
    child.kill()?;
    child.wait()?;
    println!("- {}: copied {count} times during saves {pause} ms apart: {} refused, {} copies damaged; for example {:?} {:?}", way.name, refused.len(), damaged.len(), refused.first(), damaged.first());
    for end in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(beside(&file, end));
    }
    Ok(())
}

/// Saves now and then for a while in a folder something else watches, such as OneDrive's.
fn watched(file: &Path, way: Way, seconds: u64) -> R<()> {
    let (mut times, mut errors, mut late) = (Vec::new(), Vec::new(), 0);
    let mut connection = open(file, way)?;
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut counter = 5000;
    while Instant::now() < until {
        counter += 1;
        match save(&mut connection, way, "network.json", &model(MODELS[0].1, counter), counter) {
            Ok(saved) => {
                times.push(ms(saved.whole));
                late += usize::from(!saved.moved);
            }
            Err(error) => errors.push(error.to_string()),
        }
        // Now a change right after the other, now a pause in which what watches gets its turn.
        std::thread::sleep(Duration::from_millis(if counter % 10 == 0 { 8000 } else { 700 }));
    }
    println!("- {}: {} saves in {seconds} s: median, 95%, longest {} ms; {late} not moved in at once, {} refused {:?}", way.name, times.len(), Times(times).words(), errors.len(), errors.first());
    drop(connection);
    let mut beside_it: Vec<_> = std::fs::read_dir(file.parent().unwrap())?.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    beside_it.sort();
    println!("- `quick_check` {}; in the folder: {}", whole(file), beside_it.join(", "));
    Ok(())
}

fn main() -> R<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.first().map(String::as_str) {
        Some("--worker") => return worker(&arguments[1..]),
        Some("--victim") => return victim(&arguments[1..]),
        _ => {}
    }
    let given = |name: &str| arguments.iter().position(|argument| argument == name).and_then(|at| arguments.get(at + 1)).cloned();
    let has = |name: &str| arguments.iter().any(|argument| argument == name);
    let folder = PathBuf::from(given("--folder").ok_or("--folder <folder> is missing")?).join("crabsim-file-trial");
    let size: f64 = given("--mb").map_or(Ok(500.0), |mb| mb.parse())?;
    let seconds = given("--seconds").map_or(Ok(20), |seconds| seconds.parse())?;
    let count = given("--saves").map_or(Ok(40), |saves| saves.parse())?;
    std::fs::create_dir_all(&folder)?;
    let file = folder.join("Seat line.crabsim");
    println!("## {} ({})\n", given("--title").unwrap_or_else(|| folder.display().to_string()), std::env::consts::OS);
    let began = Instant::now();
    make(&file, size)?;
    println!("A crabsim file of {:.0} MB, made in {:.0} s. SQLite {}.\n", mb(&file), began.elapsed().as_secs_f64(), rusqlite::version());

    if has("--watched") {
        watched(&file, WAYS[PACKED], seconds)?;
        watched(&file, OLDER_PACKED, seconds)?;
    } else {
        println!("### The disk, in ms\n\n| | median | 95% | longest |\n|---|---|---|---|");
        disk(&folder)?;
        println!("\n### One save, in ms\n\n| Way | Model | median | 95% | longest | median until committed |\n|---|---|---|---|---|---|");
        today(&folder, count)?;
        saves(&file, &[WAL, WAYS[1], WAYS[3], WAYS[PACKED]], count)?;
        saves(&file, &[WAYS[5], OLDER_PACKED], count)?;
        println!("\n### Opening and copying, in ms\n\n| | median | 95% | longest |\n|---|---|---|---|");
        open_and_copy(&file, &folder)?;
        println!("\n### Window, agent, query and run at once, {seconds} s");
        let results = folder.join("results.sqlite");
        make(&results, size)?;
        let mut ways = vec![
            (WAL, None, 20, usize::MAX),
            (WAYS[PACKED], None, 20, usize::MAX),
            (WAYS[PACKED], None, 6000, usize::MAX),
            (WAYS[PACKED], None, 6000, 2000),
            (WAYS[PACKED], Some(results.as_path()), 6000, usize::MAX),
        ];
        if has("--network") {
            ways = vec![(OLDER_PACKED, None, 20, usize::MAX), (WAYS[5], None, 20, usize::MAX)];
        }
        for (way, results, objects, at_once) in ways {
            if let Err(error) = together(&file, results, way, seconds, objects, at_once) {
                println!("\nended: {error}");
            }
        }
        println!("\nAfter all of it `quick_check` says {}.\n\n### What can go wrong\n", whole(&file));
        for way in [WAYS[PACKED], WAL, WAYS[5]] {
            kills(&folder, way, if has("--quick") { 10 } else { 60 })?;
        }
        for (way, pause) in [(WAL, "0"), (WAL, "500"), (WAYS[5], "500")] {
            copies(&folder, way, pause, 40)?;
        }
    }
    std::fs::remove_dir_all(&folder)?;
    println!();
    Ok(())
}

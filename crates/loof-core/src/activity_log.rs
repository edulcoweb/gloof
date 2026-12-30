//! Activity log: the gestures of the editor and the events of the shell, kept in a ring on
//! disk to find out afterwards what happened. `activity-log.jsonl` sits next to
//! `shell-incidents.jsonl` in the profile's log folder, so a named or candidate profile
//! has its own and the diagnostic bundle, which takes every file of that folder, carries it.
//!
//! One JSON object per line: `{ timestamp_unix_ms, source, event, details }`. The ring is two
//! generations of at most [`GENERATION_EVENTS`] lines: the file is appended to, and when it is full
//! it becomes `activity-log.jsonl.previous` (the older one goes). A read keeps the last
//! [`loof_ipc::activity::RING_EVENTS`] events of the two, so the file never holds more than twice
//! that, and each line is at most [`loof_ipc::activity::MAX_EVENT_BYTES`]. A crash can only leave a
//! last line cut short: a reader skips a line that does not parse, and the next write starts on a
//! new line.
//!
//! Nothing here blocks a caller. Events from Settings and the Saves go through a queue to one
//! writer thread, which writes whatever is waiting in a single append; the events of the shell's
//! life ([`note_now`]), rare and often last words, are appended at once.
//!
//! What gets in is cut down first ([`sanitize`]): a kind from a closed list, a few scalar details,
//! every string a short word without path separators.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use loof_ipc::activity::{
    Entries, Entry, Event, MAX_EVENT_BYTES, RING_EVENTS, SETTINGS_EVENTS, SOURCE_CORE,
    SOURCE_SETTINGS,
};
use loof_profile::logs;
use serde_json::{Map, Value, json};

pub(crate) const FILE: &str = "activity-log.jsonl";
/// Lines in one generation of the ring.
pub(crate) const GENERATION_EVENTS: usize = RING_EVENTS;
const MAX_KEYS: usize = 12;
const MAX_ITEMS: usize = 24;
const MAX_WORD_CHARS: usize = 64;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// -------------------------------------------------------------------------------------------------
// What may come in
// -------------------------------------------------------------------------------------------------

/// A word the log may keep: letters, digits, spaces, `-`, `_` and `.`, at most 64 characters. A path
/// separator, a drive colon or a control character becomes `?`, so a personal path typed as a name
/// cannot be read back.
fn word(text: &str) -> String {
    text.chars()
        .take(MAX_WORD_CHARS)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '?'
            }
        })
        .collect()
}

fn scalar(value: &Value) -> Option<Value> {
    match value {
        Value::String(text) => Some(Value::String(word(text))),
        Value::Bool(_) => Some(value.clone()),
        Value::Number(number) if number.is_i64() || number.is_u64() => Some(value.clone()),
        _ => None,
    }
}

/// The details of an event cut down: at most 12 keys of `[a-z0-9_]`, each a scalar or a list of
/// at most 24 scalars. Anything else (a float, a nested object, a null) is dropped.
fn sanitize_details(details: &Value) -> Value {
    let mut kept = Map::new();
    let Some(object) = details.as_object() else {
        return Value::Object(kept);
    };
    for (key, value) in object {
        if kept.len() >= MAX_KEYS {
            break;
        }
        let key_ok = !key.is_empty()
            && key.len() <= 24
            && key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !key_ok {
            continue;
        }
        let value = match value {
            Value::Array(items) => Some(Value::Array(
                items.iter().take(MAX_ITEMS).filter_map(scalar).collect(),
            )),
            other => scalar(other),
        };
        if let Some(value) = value {
            kept.insert(key.clone(), value);
        }
    }
    Value::Object(kept)
}

/// The line of an event, newline included, or `None` for a kind that is not allowed for `source`.
/// A line over [`MAX_EVENT_BYTES`] keeps its kind and says it was cut.
pub(crate) fn sanitize(source: &str, event: &str, details: &Value, at: u64) -> Option<Vec<u8>> {
    let allowed = match source {
        SOURCE_SETTINGS => SETTINGS_EVENTS.contains(&event),
        SOURCE_CORE => {
            !event.is_empty()
                && event.len() <= 32
                && event.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        }
        _ => false,
    };
    if !allowed {
        return None;
    }
    let build = |details: Value| {
        let mut line = serde_json::to_vec(&json!({
            "timestamp_unix_ms": at,
            "source": source,
            "event": event,
            "details": details,
        }))
        .ok()?;
        line.push(b'\n');
        Some(line)
    };
    let line = build(sanitize_details(details))?;
    if line.len() <= MAX_EVENT_BYTES {
        return Some(line);
    }
    build(json!({ "cut": true }))
}

// -------------------------------------------------------------------------------------------------
// The ring
// -------------------------------------------------------------------------------------------------

/// The two files of a log folder and the state needed to append to them.
pub(crate) struct Ring {
    dir: PathBuf,
    /// Lines in the current generation, counted from the file at the first write.
    lines: Option<usize>,
    /// The file ends in a cut line (a crash): the next write starts on a new one.
    needs_break: bool,
}

impl Ring {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            lines: None,
            needs_break: false,
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.join(FILE)
    }

    fn previous(&self) -> PathBuf {
        logs::previous_generation(&self.path())
    }

    /// Reads the state of the file once: how many lines it holds and whether its last one is cut.
    fn inspect(&mut self) -> io::Result<()> {
        if self.lines.is_some() {
            return Ok(());
        }
        let mut bytes = Vec::new();
        match fs::File::open(self.path()) {
            Ok(mut file) => {
                file.read_to_end(&mut bytes)?;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.needs_break = bytes.last().is_some_and(|last| *last != b'\n');
        self.lines = Some(bytes.iter().filter(|b| **b == b'\n').count());
        Ok(())
    }

    /// Appends the lines in one write. A full generation becomes the previous one first.
    pub(crate) fn append(&mut self, lines: &[Vec<u8>]) -> io::Result<()> {
        if lines.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        self.inspect()?;
        let held = self.lines.unwrap_or(0);
        if held >= GENERATION_EVENTS {
            let previous = self.previous();
            match fs::remove_file(&previous) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            fs::rename(self.path(), previous)?;
            self.lines = Some(0);
            self.needs_break = false;
        }
        let mut buffer = Vec::with_capacity(lines.iter().map(Vec::len).sum::<usize>() + 1);
        if self.needs_break {
            buffer.push(b'\n');
        }
        for line in lines {
            buffer.extend_from_slice(line);
        }
        // One write: the old and the new core of a restart append at the same time, and smaller
        // writes would interleave their lines.
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path())?;
        file.write_all(&buffer)?;
        file.flush()?;
        self.needs_break = false;
        self.lines = Some(self.lines.unwrap_or(0) + lines.len());
        Ok(())
    }
}

/// The parsed lines of a file, in order; a line that does not parse (cut by a crash, or foreign) is
/// skipped.
fn read_lines(path: &Path) -> Vec<Entry> {
    let mut bytes = Vec::new();
    let Ok(mut file) = fs::File::open(path) else {
        return Vec::new();
    };
    if file.seek(SeekFrom::Start(0)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| serde_json::from_str::<Entry>(line).ok())
        .collect()
}

/// The last `limit` events of the ring, the most recent first.
pub(crate) fn read_recent(dir: &Path, limit: usize) -> Vec<Entry> {
    let ring = Ring::new(dir.to_owned());
    let mut entries = read_lines(&ring.previous());
    entries.extend(read_lines(&ring.path()));
    let start = entries.len().saturating_sub(limit);
    let mut recent = entries.split_off(start);
    recent.reverse();
    recent
}

// -------------------------------------------------------------------------------------------------
// The writer
// -------------------------------------------------------------------------------------------------

/// The log folder of the profile this process runs as. Never in a test build: a unit test that saves
/// or restarts would write into the log of the real profile of whoever runs it, and a log that is
/// read to find out what happened must hold only what happened.
fn log_dir() -> Option<PathBuf> {
    if cfg!(test) { None } else { logs::dir() }
}

struct Writer {
    ring: Mutex<Option<Ring>>,
    queue: OnceLock<Sender<Vec<u8>>>,
}

static WRITER: Writer = Writer {
    ring: Mutex::new(None),
    queue: OnceLock::new(),
};

impl Writer {
    fn with_ring<R>(&self, work: impl FnOnce(&mut Ring) -> R) -> Option<R> {
        let mut guard = self
            .ring
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if guard.is_none() {
            *guard = log_dir().map(Ring::new);
        }
        guard.as_mut().map(work)
    }

    fn write(&self, lines: &[Vec<u8>]) {
        if let Some(Err(error)) = self.with_ring(|ring| ring.append(lines)) {
            eprintln!("[loof-core] activity log unavailable ({error})");
        }
    }

    /// The queue to the writer thread, started on first use.
    fn sender(&self) -> &Sender<Vec<u8>> {
        self.queue.get_or_init(|| {
            let (sender, receiver) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("activity-log".into())
                .spawn(move || drain(receiver));
            if let Err(error) = spawned {
                eprintln!("[loof-core] activity log thread not started ({error})");
            }
            sender
        })
    }
}

/// Waits for an event, then takes whatever else is waiting and writes it all in one append.
fn drain(receiver: Receiver<Vec<u8>>) {
    while let Ok(first) = receiver.recv() {
        let mut batch = vec![first];
        batch.extend(receiver.try_iter());
        WRITER.write(&batch);
    }
}

/// Queues events from Settings; the call returns at once and the write comes later. Gives how many
/// were kept (a kind that is not allowed is dropped).
pub(crate) fn record_settings(events: &[Event]) -> usize {
    let at = now_ms();
    let mut kept = 0;
    for event in events {
        if let Some(line) = sanitize(SOURCE_SETTINGS, &event.event, &event.details, at) {
            kept += 1;
            let _ = WRITER.sender().send(line);
        }
    }
    kept
}

/// Queues an event of the core (a Save, a refusal). The write comes later, grouped.
pub(crate) fn note(event: &str, details: Value) {
    if let Some(line) = sanitize(SOURCE_CORE, event, &details, now_ms()) {
        let _ = WRITER.sender().send(line);
    }
}

/// Appends an event of the core at once: the life of the shell, rare, and often a process's last
/// words.
pub(crate) fn note_now(event: &str, details: Value) {
    if let Some(line) = sanitize(SOURCE_CORE, event, &details, now_ms()) {
        WRITER.write(&[line]);
    }
}

/// The ring for the sheet of Settings, the most recent first.
pub(crate) fn read() -> Entries {
    let events = log_dir()
        .map(|dir| read_recent(&dir, RING_EVENTS))
        .unwrap_or_default();
    Entries { events }
}

// -------------------------------------------------------------------------------------------------
// Commands
// -------------------------------------------------------------------------------------------------

/// `settings.activity.record` and `settings.activity.read`.
pub(crate) fn handle_command(method: &str, params: &Value) -> Result<Value, loof_ipc::RpcError> {
    use loof_ipc::activity::{MAX_EVENTS_PER_CALL, Record, method as m};
    let refuse = |message: String| loof_ipc::RpcError {
        code: -32602,
        message,
    };
    match method {
        m::RECORD => {
            let record: Record = serde_json::from_value(params.clone())
                .map_err(|error| refuse(format!("invalid activity events: {error}")))?;
            if record.events.len() > MAX_EVENTS_PER_CALL {
                return Err(refuse(format!(
                    "at most {MAX_EVENTS_PER_CALL} activity events per call"
                )));
            }
            Ok(json!({ "status": "ok", "kept": record_settings(&record.events) }))
        }
        m::READ => Ok(serde_json::to_value(read()).unwrap_or_else(|_| json!({ "events": [] }))),
        other => Err(loof_ipc::RpcError {
            code: -32601,
            message: format!("unknown activity method: {other}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "loof-activity-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn line(n: usize) -> Vec<u8> {
        sanitize(
            SOURCE_SETTINGS,
            "module_added",
            &json!({ "n": n }),
            n as u64,
        )
        .unwrap()
    }

    #[test]
    fn the_ring_keeps_the_last_events_and_stays_bounded() {
        let root = temp_root("ring");
        let mut ring = Ring::new(root.clone());
        let total = GENERATION_EVENTS * 2 + 500;
        for start in (0..total).step_by(100) {
            let batch: Vec<_> = (start..(start + 100).min(total)).map(line).collect();
            ring.append(&batch).unwrap();
        }
        let recent = read_recent(&root, RING_EVENTS);
        assert_eq!(recent.len(), RING_EVENTS);
        // The most recent first, and none lost between the two generations.
        assert_eq!(recent[0].details["n"], total - 1);
        assert_eq!(recent[RING_EVENTS - 1].details["n"], total - RING_EVENTS);
        let size = |name: &str| fs::metadata(root.join(name)).map(|m| m.len()).unwrap_or(0);
        let held = size(FILE) + size(&format!("{FILE}.previous"));
        assert!(
            held <= 2 * (GENERATION_EVENTS * MAX_EVENT_BYTES) as u64,
            "{held}"
        );
        assert!(fs::read_to_string(root.join(FILE)).unwrap().lines().count() <= GENERATION_EVENTS);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_line_cut_by_a_crash_is_skipped_and_the_next_write_starts_clean() {
        let root = temp_root("crash");
        fs::create_dir_all(&root).unwrap();
        let mut good = line(1);
        good.extend_from_slice(b"{\"timestamp_unix_ms\":2,\"source\":\"set");
        fs::write(root.join(FILE), good).unwrap();

        // A new process: the ring learns the file again from disk.
        let mut ring = Ring::new(root.clone());
        ring.append(&[line(3)]).unwrap();

        let recent = read_recent(&root, RING_EVENTS);
        let seen: Vec<_> = recent.iter().map(|e| e.details["n"].clone()).collect();
        assert_eq!(seen, [json!(3), json!(1)]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_missing_or_foreign_file_reads_as_empty() {
        let root = temp_root("empty");
        assert!(read_recent(&root, 10).is_empty());
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join(FILE), b"not json\n\xff\xfe\n{}\n").unwrap();
        assert!(read_recent(&root, 10).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn no_path_and_no_free_text_gets_in() {
        let line = sanitize(
            SOURCE_SETTINGS,
            "object_renamed",
            &json!({
                "from": r"C:\Users\alex\Documents\secret.txt",
                "to": "D:/Home/taxes",
                "note": "x".repeat(500),
                "nested": { "a": 1 },
                "ratio": 0.5,
                "Bad-Key": "ignored",
                "modules": ["clock", "a\\b"],
            }),
            5,
        )
        .unwrap();
        let text = String::from_utf8(line).unwrap();
        assert!(!text.contains('\\') && !text.contains('/'), "{text}");
        assert!(!text.contains("C:") && !text.contains("D:"), "{text}");
        let entry: Entry = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(entry.details["from"], "C??Users?alex?Documents?secret.txt");
        assert_eq!(entry.details["to"], "D??Home?taxes");
        assert_eq!(entry.details["note"].as_str().unwrap().chars().count(), 64);
        assert!(entry.details.get("nested").is_none());
        assert!(entry.details.get("ratio").is_none());
        assert!(entry.details.get("Bad-Key").is_none());
        assert_eq!(entry.details["modules"], json!(["clock", "a?b"]));
    }

    #[test]
    fn only_known_kinds_come_from_settings() {
        assert!(sanitize(SOURCE_SETTINGS, "module_added", &Value::Null, 1).is_some());
        assert!(sanitize(SOURCE_SETTINGS, "window_title", &Value::Null, 1).is_none());
        assert!(sanitize(SOURCE_SETTINGS, "", &Value::Null, 1).is_none());
        assert!(sanitize("somebody", "module_added", &Value::Null, 1).is_none());
        assert!(sanitize(SOURCE_CORE, "save", &Value::Null, 1).is_some());
        assert!(sanitize(SOURCE_CORE, "Bad Kind", &Value::Null, 1).is_none());
    }

    #[test]
    fn an_oversized_event_keeps_its_kind_and_says_it_was_cut() {
        let many: Vec<String> = (0..MAX_ITEMS).map(|_| "w".repeat(MAX_WORD_CHARS)).collect();
        let details: Map<String, Value> = (0..MAX_KEYS)
            .map(|i| (format!("k{i}"), json!(many)))
            .collect();
        let line = sanitize(SOURCE_SETTINGS, "discard", &Value::Object(details), 1).unwrap();
        assert!(line.len() <= MAX_EVENT_BYTES);
        let entry: Entry = serde_json::from_slice(&line).unwrap();
        assert_eq!(entry.event, "discard");
        assert_eq!(entry.details, json!({ "cut": true }));
    }

    #[test]
    fn a_test_build_never_writes_the_log_of_the_real_profile() {
        assert!(log_dir().is_none());
        note_now("save", json!({}));
        assert_eq!(record_settings(&[Event::new("undo", json!({}))]), 1);
        assert!(read().events.is_empty());
    }

    #[test]
    fn the_command_refuses_a_long_batch_and_a_bad_shape() {
        let events: Vec<_> = (0..65).map(|_| json!({ "event": "undo" })).collect();
        let error = handle_command(
            loof_ipc::activity::method::RECORD,
            &json!({ "events": events }),
        )
        .unwrap_err();
        assert_eq!(error.code, -32602);
        let error = handle_command(loof_ipc::activity::method::RECORD, &json!({ "events": 3 }))
            .unwrap_err();
        assert_eq!(error.code, -32602);
    }
}

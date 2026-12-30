//! "Save a diagnostic bundle": one zip the user attaches to a bug report after a crash or
//! a rollback. Nothing leaves the machine: the core writes the zip in a folder of its own under
//! `%TEMP%`, Settings copies it where the user chose (no path crosses the IPC), and the user
//! decides whether to send it.
//!
//! What goes in, and nothing else ([`select`]):
//! - `summary.txt`: gloof version, installation kind, profile, Windows version, the list of files;
//! - `logs/*`: every file of the profile's log folder (crash reports, `ui-host.log`,
//!   `shell-incidents.jsonl`, `activity-log.jsonl`, their `.previous` generations,
//!   `uninstall.log`), never its sub-folders
//!   but one: `logs/perf/*`, the [`PERF_JOURNALS_KEPT`] most recent journals of the performance
//!   recipe with their `.txt` summaries;
//! - `update/*.json`: the open transaction, the rollback history, the channel and dismissed offer of
//!   the install root, and, for the [`TRANSACTIONS_KEPT`] most recent transactions, their
//!   `guardian.log`, `health.json` and `transaction.json`;
//! - `taskbar-recovery.state`, the taskbar undo marker, when one is pending.
//!
//! Never: `gloof.toml`, Themes, Effects, Modules, Settings preferences, the data copies of a
//! transaction (`data\`, `failed-data\`) or its packages. Files above [`MAX_FILE_BYTES`] are listed
//! in the summary as skipped. The user's profile folder is replaced by `%USERPROFILE%` in every
//! file and in the summary.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use loof_ipc::RpcError;
use loof_ipc::maintenance::{DiagnosticsExported, ExportDiagnostics};
use loof_profile::install;
use serde_json::Value;

/// A log file is bounded to 1 MiB plus its previous generation; anything far larger is
/// not one of ours.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Transactions of the install root whose records go in, the most recent first.
const TRANSACTIONS_KEPT: usize = 3;
/// Files of the install root's `update\` folder that go in.
const UPDATE_FILES: [&str; 4] = [
    "transaction.json",
    "history.json",
    "channel.json",
    "dismissed.json",
];
/// Files of one transaction folder that go in.
const TRANSACTION_FILES: [&str; 3] = ["guardian.log", "health.json", "transaction.json"];
/// Sub-folder of the log folder where the performance recipe of Settings writes.
const PERF_FOLDER: &str = "perf";
/// Performance journals that go in, the most recent first, each with its `.txt` summary.
const PERF_JOURNALS_KEPT: usize = 3;
const SUMMARY: &str = "summary.txt";
const MASK: &str = "%USERPROFILE%";

/// Where the bundle reads from. `None` for a root this copy does not have.
#[derive(Clone, Debug, Default)]
pub(crate) struct Roots {
    pub logs: Option<PathBuf>,
    pub update: Option<PathBuf>,
    pub taskbar_marker: Option<PathBuf>,
}

/// One file of the bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Name inside the zip, `/`-separated.
    pub name: String,
    pub path: PathBuf,
}

/// What [`select`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    pub entries: Vec<Entry>,
    /// Too large to be one of ours: named in the summary, not copied.
    pub skipped: Vec<String>,
}

impl Selection {
    fn take(&mut self, name: String, path: PathBuf) {
        match path.metadata() {
            Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_FILE_BYTES => {
                self.entries.push(Entry { name, path });
            }
            Ok(metadata) if metadata.is_file() => self.skipped.push(name),
            _ => {}
        }
    }
}

fn file_name(path: &Path) -> Option<String> {
    path.file_name()?.to_str().map(str::to_owned)
}

/// The files of the bundle, in the order of the zip.
pub(crate) fn select(roots: &Roots) -> Selection {
    let mut selection = Selection::default();
    if let Some(logs) = &roots.logs
        && let Ok(entries) = std::fs::read_dir(logs)
    {
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .map(|entry| entry.path())
            .collect();
        files.sort();
        for path in files {
            if let Some(name) = file_name(&path) {
                selection.take(format!("logs/{name}"), path);
            }
        }
        for (_, journal) in newest(&logs.join(PERF_FOLDER), |name| {
            name.starts_with("perf-") && name.ends_with(".json")
        })
        .into_iter()
        .take(PERF_JOURNALS_KEPT)
        {
            let summary = journal.with_extension("txt");
            for path in [journal, summary] {
                if let Some(name) = file_name(&path) {
                    selection.take(format!("logs/{PERF_FOLDER}/{name}"), path);
                }
            }
        }
    }
    if let Some(update) = &roots.update {
        for name in UPDATE_FILES {
            selection.take(format!("update/{name}"), update.join(name));
        }
        let transactions = std::fs::read_dir(update)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path());
        for (_, folder) in by_recency(transactions).into_iter().take(TRANSACTIONS_KEPT) {
            let Some(id) = file_name(&folder) else {
                continue;
            };
            for name in TRANSACTION_FILES {
                selection.take(format!("update/{id}/{name}"), folder.join(name));
            }
        }
    }
    if let Some(marker) = &roots.taskbar_marker
        && let Some(name) = file_name(marker)
    {
        selection.take(name, marker.clone());
    }
    selection
}

/// The files of `folder` whose name `keep` accepts, the most recent first.
fn newest(folder: &Path, keep: impl Fn(&str) -> bool) -> Vec<(SystemTime, PathBuf)> {
    let files = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| file_name(path).is_some_and(|name| keep(&name)));
    by_recency(files)
}

/// `paths` with their modification time, the most recent first; the name breaks ties so that the
/// order never depends on the disk.
fn by_recency(paths: impl Iterator<Item = PathBuf>) -> Vec<(SystemTime, PathBuf)> {
    let mut dated: Vec<(SystemTime, PathBuf)> = paths
        .map(|path| {
            let modified = path
                .metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (modified, path)
        })
        .collect();
    dated.sort_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    dated
}

/// `haystack` with every ASCII-case-insensitive occurrence of `needle` replaced.
fn replace_ignoring_case(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() || haystack.len() < needle.len() {
        return haystack.to_owned();
    }
    let (bytes, wanted) = (haystack.as_bytes(), needle.as_bytes());
    let mut out = String::with_capacity(haystack.len());
    let (mut start, mut index) = (0, 0);
    while index + wanted.len() <= bytes.len() {
        if bytes[index..index + wanted.len()].eq_ignore_ascii_case(wanted)
            && haystack.is_char_boundary(index)
            && haystack.is_char_boundary(index + wanted.len())
        {
            out.push_str(&haystack[start..index]);
            out.push_str(replacement);
            index += wanted.len();
            start = index;
        } else {
            index += 1;
        }
    }
    out.push_str(&haystack[start..]);
    out
}

/// `text` with the user's profile folder replaced by `%USERPROFILE%`, as written plainly, with
/// forward slashes or escaped in JSON (`C:\\Users\\name`).
pub(crate) fn mask_personal_paths(text: &str, home: Option<&Path>) -> String {
    let Some(home) = home.and_then(Path::to_str).filter(|home| home.len() > 3) else {
        return text.to_owned();
    };
    let home = home.trim_end_matches(['\\', '/']);
    let escaped = home.replace('\\', r"\\");
    let forward = home.replace('\\', "/");
    let mut masked = replace_ignoring_case(text, &escaped, MASK);
    masked = replace_ignoring_case(&masked, home, MASK);
    replace_ignoring_case(&masked, &forward, MASK)
}

/// The Windows version, from the kernel (no manifest lie).
fn windows_version() -> String {
    use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid, sized OSVERSIONINFOW for the duration of the call.
    let status = unsafe { windows::Wdk::System::SystemServices::RtlGetVersion(&mut info) };
    if status.is_ok() {
        format!(
            "{}.{}.{}",
            info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
        )
    } else {
        "unknown".to_owned()
    }
}

fn summary(selection: &Selection, installation: &str, home: Option<&Path>) -> String {
    let profile = loof_profile::Profile::current()
        .ok()
        .and_then(loof_profile::Profile::name)
        .unwrap_or("default");
    let mut text = format!(
        "gloof diagnostic bundle\n\
         created: {}\n\
         gloof version: {}\n\
         installation: {installation}\n\
         profile: {profile}\n\
         windows: {}\n\n\
         Saved on this PC only: nothing was sent. Your settings, themes, effects and modules are not\n\
         included; your user folder reads {MASK}.\n\nfiles:\n",
        loof_profile::logs::utc_timestamp(SystemTime::now()),
        env!("CARGO_PKG_VERSION"),
        windows_version(),
    );
    for entry in &selection.entries {
        let bytes = entry.path.metadata().map_or(0, |metadata| metadata.len());
        text.push_str(&format!("- {} ({bytes} bytes)\n", entry.name));
    }
    for name in &selection.skipped {
        text.push_str(&format!(
            "- {name} (skipped: larger than {MAX_FILE_BYTES} bytes)\n"
        ));
    }
    mask_personal_paths(&text, home)
}

/// Writes the zip at `destination` (through a `.partial` file renamed at the end). Returns the
/// names of its entries.
pub(crate) fn write_bundle(
    destination: &Path,
    selection: &Selection,
    installation: &str,
    home: Option<&Path>,
) -> std::io::Result<Vec<String>> {
    use zip::write::SimpleFileOptions;
    let partial = destination.with_extension("zip.partial");
    let written = (|| {
        let file = std::fs::File::create(&partial)?;
        let mut zip = zip::ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut names = vec![SUMMARY.to_owned()];
        zip.start_file(SUMMARY, options)
            .map_err(std::io::Error::other)?;
        zip.write_all(summary(selection, installation, home).as_bytes())?;
        for entry in &selection.entries {
            // A log rotated or removed since the selection is left out, not a failure.
            let Ok(bytes) = std::fs::read(&entry.path) else {
                continue;
            };
            let text = mask_personal_paths(&String::from_utf8_lossy(&bytes), home);
            zip.start_file(entry.name.as_str(), options)
                .map_err(std::io::Error::other)?;
            zip.write_all(text.as_bytes())?;
            names.push(entry.name.clone());
        }
        zip.finish().map_err(std::io::Error::other)?;
        Ok(names)
    })();
    match written {
        Ok(names) => {
            std::fs::rename(&partial, destination)?;
            Ok(names)
        }
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            Err(error)
        }
    }
}

/// The install root when the running core is a Velopack install (`current\` next to `Update.exe`).
fn velopack_root(exe: &Path) -> Option<PathBuf> {
    let current = exe.parent()?;
    let named_current = file_name(current).is_some_and(|name| name.eq_ignore_ascii_case("current"));
    let root = current.parent()?;
    (named_current && install::update_exe(root).is_file()).then(|| root.to_path_buf())
}

fn running_roots() -> (Roots, &'static str) {
    let exe = std::env::current_exe().ok();
    let root = exe.as_deref().and_then(velopack_root);
    let installation = match (&exe, &root) {
        (Some(exe), Some(_)) if install::public_install_root(exe).is_some() => "public install",
        (_, Some(_)) => "other Velopack install",
        _ => "not installed by a setup",
    };
    let profile = loof_profile::Profile::current().ok();
    let roots = Roots {
        logs: loof_profile::logs::dir(),
        update: root.as_deref().map(install::update::dir),
        taskbar_marker: profile.and_then(loof_profile::Profile::taskbar_recovery_marker),
    };
    (roots, installation)
}

/// `gloof-diagnostics-2026-10-20T21-04-05.zip`, from a UTC timestamp.
fn default_file_name(timestamp: &str) -> String {
    let stamp: String = timestamp
        .chars()
        .take(19)
        .map(|character| if character == ':' { '-' } else { character })
        .collect();
    format!("gloof-diagnostics-{stamp}.zip")
}

/// The core's own folder for the bundle, `%TEMP%\gloof-diagnostics\`: no path crosses the IPC.
/// Settings copies the bundle where the user chose, then removes it. Earlier
/// bundles left there are removed first, so the folder holds one at most.
fn destination(temp: &Path, timestamp: &str) -> std::io::Result<PathBuf> {
    let folder = temp.join(BUNDLE_DIR);
    std::fs::create_dir_all(&folder)?;
    for entry in std::fs::read_dir(&folder)?.flatten() {
        let path = entry.path();
        let ours = file_name(&path)
            .is_some_and(|name| name.starts_with("gloof-diagnostics-") && name.contains(".zip"));
        if ours && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(folder.join(default_file_name(timestamp)))
}

const BUNDLE_DIR: &str = "gloof-diagnostics";

/// `settings.system.diagnostics.export`.
pub fn handle_command(params: &Value) -> Result<Value, RpcError> {
    let ExportDiagnostics {} =
        serde_json::from_value(params.clone()).map_err(|error| RpcError {
            code: -32602,
            message: format!("invalid params: {error}"),
        })?;
    let refused = |message: String| RpcError {
        code: -32000,
        message,
    };
    let timestamp = loof_profile::logs::utc_timestamp(SystemTime::now());
    let path = destination(&std::env::temp_dir(), &timestamp)
        .map_err(|error| refused(format!("No room for the bundle: {error}")))?;
    let (roots, installation) = running_roots();
    let home = dirs::home_dir();
    let files = write_bundle(&path, &select(&roots), installation, home.as_deref())
        .map_err(|error| refused(format!("The bundle was not written: {error}")))?;
    crate::diagnostics::record(
        "diagnostics_exported",
        serde_json::json!({ "files": files.len() }),
    );
    // A crash waiting on Home now offers to send the report.
    crate::crash_notice::mark_saved();
    serde_json::to_value(DiagnosticsExported {
        path: path.display().to_string(),
        files,
    })
    .map_err(|error| refused(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scratch(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("loof-diagnostics-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn names(selection: &Selection) -> Vec<&str> {
        selection
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    #[test]
    fn the_bundle_takes_logs_and_update_records_and_nothing_else() {
        let root = scratch("select");
        let (logs, update, data) = (root.join("logs"), root.join("update"), root.join("roaming"));
        write(&logs.join("crash.log"), "panic");
        write(&logs.join("shell-incidents.jsonl"), "{}");
        write(&logs.join("activity-log.jsonl"), "{}");
        write(&logs.join("activity-log.jsonl.previous"), "{}");
        write(&logs.join("ui-host.log.previous"), "old");
        // A named profile's own log folder is not this profile's.
        write(&logs.join("profile-test").join("crash.log"), "other");
        for name in UPDATE_FILES {
            write(&update.join(name), "{}");
        }
        write(&update.join("guardian.lock"), "");
        write(&update.join("n.nupkg"), "package");
        for id in ["t1", "t2", "t3", "t4"] {
            let folder = update.join(id);
            write(&folder.join("guardian.log"), "log");
            write(&folder.join("health.json"), "{}");
            write(&folder.join("n-1.nupkg"), "package");
            write(&folder.join("data").join("gloof.toml"), "secret = 1");
            write(&folder.join("failed-data").join("gloof.toml"), "secret = 2");
            // Distinct modification times: t4 is the most recent.
            std::thread::sleep(std::time::Duration::from_millis(20));
            fs::write(folder.join("guardian.log"), "log").unwrap();
            filetime_touch(&folder);
        }
        write(&data.join("gloof.toml"), "secret = 3");
        let marker = data.join(loof_profile::TASKBAR_RECOVERY_MARKER_FILE);
        write(&marker, "version=1\n");

        let selection = select(&Roots {
            logs: Some(logs),
            update: Some(update),
            taskbar_marker: Some(marker),
        });
        assert_eq!(
            names(&selection),
            [
                "logs/activity-log.jsonl",
                "logs/activity-log.jsonl.previous",
                "logs/crash.log",
                "logs/shell-incidents.jsonl",
                "logs/ui-host.log.previous",
                "update/transaction.json",
                "update/history.json",
                "update/channel.json",
                "update/dismissed.json",
                "update/t4/guardian.log",
                "update/t4/health.json",
                "update/t3/guardian.log",
                "update/t3/health.json",
                "update/t2/guardian.log",
                "update/t2/health.json",
                "taskbar-recovery.state",
            ]
        );
        assert!(selection.skipped.is_empty());
        for entry in &selection.entries {
            let text = fs::read_to_string(&entry.path).unwrap();
            assert!(!text.contains("secret"), "{}", entry.name);
            assert!(!entry.name.ends_with(".nupkg"), "{}", entry.name);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_bundle_takes_the_three_newest_performance_journals_and_their_summaries() {
        let root = scratch("perf");
        let (logs, perf) = (root.join("logs"), root.join("logs").join(PERF_FOLDER));
        for stamp in ["1", "2", "3", "4"] {
            write(&perf.join(format!("perf-0.1.0-{stamp}.json")), "{}");
            write(&perf.join(format!("perf-0.1.0-{stamp}.txt")), "summary");
            // Distinct modification times: 4 is the most recent.
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        write(&perf.join("notes.json"), "{}");

        let selection = select(&Roots {
            logs: Some(logs),
            ..Roots::default()
        });
        assert_eq!(
            names(&selection),
            [
                "logs/perf/perf-0.1.0-4.json",
                "logs/perf/perf-0.1.0-4.txt",
                "logs/perf/perf-0.1.0-3.json",
                "logs/perf/perf-0.1.0-3.txt",
                "logs/perf/perf-0.1.0-2.json",
                "logs/perf/perf-0.1.0-2.txt",
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Bumps a folder's modification time by creating and removing a file in it.
    fn filetime_touch(folder: &Path) {
        let probe = folder.join(".touch");
        fs::write(&probe, "").unwrap();
        fs::remove_file(probe).unwrap();
    }

    #[test]
    fn missing_roots_give_an_empty_bundle_and_oversized_files_are_named_not_copied() {
        assert_eq!(select(&Roots::default()), Selection::default());
        let root = scratch("large");
        let logs = root.join("logs");
        fs::create_dir_all(&logs).unwrap();
        let file = fs::File::create(logs.join("huge.log")).unwrap();
        file.set_len(MAX_FILE_BYTES + 1).unwrap();
        drop(file);
        let selection = select(&Roots {
            logs: Some(logs),
            ..Roots::default()
        });
        assert!(selection.entries.is_empty());
        assert_eq!(selection.skipped, ["logs/huge.log"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_user_folder_is_masked_in_every_spelling() {
        let home = Path::new(r"C:\Users\Jean Dupont");
        let text = r#"exe C:\Users\Jean Dupont\AppData\Local\gloof\current\gloof-core.exe
json {"executable":"C:\\Users\\Jean Dupont\\AppData\\Local\\gloof"}
slash c:/users/jean dupont/Desktop
upper C:\USERS\JEAN DUPONT\x
other D:\Users\Jean Dupontel"#;
        let masked = mask_personal_paths(text, Some(home));
        assert!(
            !masked.to_ascii_lowercase().contains("jean dupont\\"),
            "{masked}"
        );
        assert!(masked.contains(r"exe %USERPROFILE%\AppData\Local\gloof"));
        assert!(masked.contains(r#""executable":"%USERPROFILE%\\AppData"#));
        assert!(masked.contains("slash %USERPROFILE%/Desktop"));
        assert!(masked.contains(r"upper %USERPROFILE%\x"));
        // Another drive is not the user's folder.
        assert!(masked.contains(r"D:\Users\Jean Dupontel"));
        assert_eq!(mask_personal_paths("C:\\x", None), "C:\\x");
        assert_eq!(replace_ignoring_case("éa", "a", "b"), "éb");
    }

    #[test]
    fn the_zip_holds_the_summary_then_the_masked_files() {
        let root = scratch("zip");
        let logs = root.join("logs");
        write(&logs.join("crash.log"), r"at C:\Users\Jean\AppData");
        let selection = select(&Roots {
            logs: Some(logs),
            ..Roots::default()
        });
        let destination = root.join("bundle.zip");
        let files = write_bundle(
            &destination,
            &selection,
            "test",
            Some(Path::new(r"C:\Users\Jean")),
        )
        .unwrap();
        assert_eq!(files, ["summary.txt", "logs/crash.log"]);
        assert!(!root.join("bundle.zip.partial").exists());
        let mut archive = zip::ZipArchive::new(fs::File::open(&destination).unwrap()).unwrap();
        let mut read = |name: &str| {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut archive.by_name(name).unwrap(), &mut text).unwrap();
            text
        };
        assert_eq!(read("logs/crash.log"), r"at %USERPROFILE%\AppData");
        let summary = read("summary.txt");
        assert!(summary.contains("- logs/crash.log (24 bytes)"), "{summary}");
        assert!(summary.contains("nothing was sent"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_bundle_goes_to_the_cores_own_folder_which_keeps_one_at_most() {
        let temp = scratch("destination");
        let folder = temp.join(BUNDLE_DIR);
        write(&folder.join("gloof-diagnostics-old.zip"), "old");
        write(&folder.join("gloof-diagnostics-old.zip.partial"), "old");
        write(&folder.join("other.txt"), "kept");
        let path = destination(&temp, "2026-10-20T21:04:05.123Z").unwrap();
        assert_eq!(
            path,
            folder.join("gloof-diagnostics-2026-10-20T21-04-05.zip")
        );
        let mut left: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .filter_map(|entry| file_name(&entry.path()))
            .collect();
        left.sort();
        assert_eq!(left, ["other.txt"]);
        fs::remove_dir_all(temp).unwrap();
    }
}

// Console app spawned with CREATE_NO_WINDOW by the core → no window pops up on right-click.
//! loof-jumplist — isolated helper: reads an app's jump list **tasks** and prints them as JSON.
//!
//! Launched by `loof-core` on a right-click on a dock icon. Argument: the app's **exe
//! path**. Output: on stdout, a JSON array of [`RawJumpTask`] (the type shared with `loof-ipc`) —
//! the `customDestinations-ms` tasks whose targets point at that exe. Nothing else on stdout (the
//! core parses it); diagnostics go to stderr.
//!
//! This binary is **deliberately separate** from `loof-core`: reading jump lists is the behavior
//! that got the spike flagged by Defender (*infostealer* profile). Isolating it in an ephemeral
//! process keeps that behavior — and its imports — out of the permanent daemon.

use std::io::Read;
use std::path::{Path, PathBuf};

use loof_ipc::dock::RawJumpTask;
use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistStream,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, SHCreateMemStream, ShellLink};
use windows::core::Interface;

const MAX_DESTINATION_FILES: usize = 128;
const MAX_DESTINATION_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_TOTAL_INPUT_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TASKS: usize = 64;
const MAX_LABEL_BYTES: usize = 1024;
const MAX_FIELD_BYTES: usize = 8 * 1024;

fn main() {
    let Some(exe) = std::env::args().nth(1) else {
        eprintln!("usage: loof-jumplist <path-to-the-app-exe>");
        print!("[]");
        return;
    };

    // SAFETY: COM (STA) at the head of the thread; required by the shell (loading shell links,
    // property store).
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let tasks = tasks_for_exe(&exe);
    // A single write to stdout: the JSON, nothing else (the core parses it as is).
    match serde_json::to_string(&tasks) {
        Ok(json) => print!("{json}"),
        Err(e) => {
            eprintln!("[loof-jumplist] serialization failed: {e}");
            print!("[]");
        }
    }
}

/// Folder `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations`.
fn custom_dest_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| {
        PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Recent")
            .join("CustomDestinations")
    })
}

/// The tasks of the file whose targets match `exe`. The file name is a non-standard CRC64 that we
/// **do not try to reproduce**: we scan the files and match by target. Full path,
/// case-insensitive, first; fall back to the basename.
fn tasks_for_exe(exe: &str) -> Vec<RawJumpTask> {
    let Some(dir) = custom_dest_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let exe_lower = exe.to_lowercase();
    let exe_base = base_name(&exe_lower);

    // We keep the best match: a full-path match wins over a basename match.
    let mut best: Option<(bool, Vec<RawJumpTask>)> = None; // (full_path_match, tasks)
    let mut files = 0usize;
    let mut input_bytes = 0u64;
    for entry in entries.flatten() {
        if files >= MAX_DESTINATION_FILES {
            break;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let len = metadata.len();
        if !metadata.is_file() || len > MAX_DESTINATION_FILE_BYTES {
            continue;
        }
        if input_bytes.saturating_add(len) > MAX_TOTAL_INPUT_BYTES {
            break;
        }
        files += 1;
        input_bytes += len;
        let tasks = parse_file(&entry.path());
        if tasks.is_empty() {
            continue;
        }
        let full = tasks.iter().any(|t| {
            t.path
                .as_deref()
                .is_some_and(|p| p.to_lowercase() == exe_lower)
        });
        let base = tasks.iter().any(|t| {
            t.path
                .as_deref()
                .is_some_and(|p| base_name(&p.to_lowercase()) == exe_base)
        });
        if !full && !base {
            continue;
        }
        // An exact match freezes the result; otherwise we keep the first basename match.
        if full {
            return tasks;
        }
        if best.is_none() {
            best = Some((false, tasks));
        }
    }
    best.map(|(_, t)| t).unwrap_or_default()
}

fn base_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Binary header of a *shell link*: `HeaderSize = 0x0000004C` then the `LinkCLSID`
/// `{00021401-0000-0000-C000-000000000046}` (Data1/2/3 little-endian, Data4 big-endian). Reliable
/// separator in the `customDestinations-ms` container (a series of shell links interleaved with
/// category frames that we skip by latching on to this header alone).
const SHLINK_HEADER: [u8; 20] = [
    0x4C, 0, 0, 0, 0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46,
];

/// Parses a `customDestinations-ms` into tasks (one shell link = one task, separator included).
fn parse_file(path: &Path) -> Vec<RawJumpTask> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_DESTINATION_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_DESTINATION_FILE_BYTES
    {
        return Vec::new();
    }
    if bytes.len() < SHLINK_HEADER.len() {
        return Vec::new();
    }
    let offsets: Vec<usize> = (0..=bytes.len() - SHLINK_HEADER.len())
        .filter(|&i| bytes[i..i + SHLINK_HEADER.len()] == SHLINK_HEADER)
        .take(MAX_TASKS + 1)
        .collect();
    offsets
        .iter()
        .take(MAX_TASKS)
        .enumerate()
        .filter_map(|(index, &offset)| {
            let end = offsets.get(index + 1).copied().unwrap_or(bytes.len());
            load_task(&bytes[offset..end]).filter(task_within_budgets)
        })
        .collect()
}

/// Loads a bounded slice starting with a shell link and turns it into a [`RawJumpTask`].
/// `IPersistStream::Load` reads exactly the link and ignores any frame that follows it.
fn load_task(bytes: &[u8]) -> Option<RawJumpTask> {
    // SAFETY: COM initialized in `main`; `SHCreateMemStream` copies the buffer, the COM objects are
    // released on Drop; the getters write into locally sized buffers.
    unsafe {
        let stream = SHCreateMemStream(Some(bytes))?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistStream = link.cast().ok()?;
        persist.Load(&stream).ok()?;

        let path = {
            let mut buf = [0u16; 1024];
            // pfd = null (we do not want the WIN32_FIND_DATA), fflags = 0 (stored path, no
            // resolution).
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)
                .ok()
                .map(|()| wide_to_string(&buf))
                .filter(|s| !s.is_empty())
        };
        let args = {
            let mut buf = [0u16; 1024];
            link.GetArguments(&mut buf)
                .ok()
                .map(|()| wide_to_string(&buf))
                .filter(|s| !s.is_empty())
                .unwrap_or_default()
        };
        let icon = {
            let mut buf = [0u16; 1024];
            let mut idx = 0i32;
            link.GetIconLocation(&mut buf, &mut idx)
                .ok()
                .map(|()| wide_to_string(&buf))
                .filter(|s| !s.is_empty())
        };
        // The label lives in PKEY_Title (property store), NOT in the link's description (empty).
        let label = task_title(&link);
        // A shell link with neither title nor target is a visual separator (measured on Steam's
        // jump list).
        let separator = label.is_none() && path.is_none();
        Some(RawJumpTask {
            label,
            path,
            args,
            icon,
            separator,
        })
    }
}

fn task_within_budgets(task: &RawJumpTask) -> bool {
    task.label
        .as_ref()
        .is_none_or(|value| value.len() <= MAX_LABEL_BYTES)
        && task
            .path
            .as_ref()
            .is_none_or(|value| value.len() <= MAX_FIELD_BYTES)
        && task.args.len() <= MAX_FIELD_BYTES
        && task
            .icon
            .as_ref()
            .is_none_or(|value| value.len() <= MAX_FIELD_BYTES)
}

/// Displayed title of a task: `PKEY_Title` from its property store (cast `IShellLinkW` →
/// `IPropertyStore`).
fn task_title(link: &IShellLinkW) -> Option<String> {
    // SAFETY: COM initialized in `main`; `PropVariantToStringAlloc` allocates a string freed after
    // copying.
    unsafe {
        let store: IPropertyStore = link.cast().ok()?;
        let pv = store.GetValue(&PKEY_Title).ok()?;
        let s = PropVariantToStringAlloc(&pv).ok()?;
        let out = s.to_string().ok();
        CoTaskMemFree(Some(s.0 as *const core::ffi::c_void));
        out.filter(|s| !s.is_empty())
    }
}

fn wide_to_string(w: &[u16]) -> String {
    let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_fields_have_explicit_output_budgets() {
        let mut task = RawJumpTask {
            label: Some("Open".into()),
            path: Some("C:\\App\\app.exe".into()),
            args: "--new".into(),
            icon: None,
            separator: false,
        };
        assert!(task_within_budgets(&task));
        task.args = "x".repeat(MAX_FIELD_BYTES + 1);
        assert!(!task_within_budgets(&task));
    }

    #[test]
    fn oversized_destination_file_is_rejected_before_parsing() {
        let path =
            std::env::temp_dir().join(format!("loof-jumplist-oversized-{}", std::process::id()));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_DESTINATION_FILE_BYTES + 1).unwrap();
        assert!(parse_file(&path).is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn basename_matching_accepts_both_windows_separators() {
        assert_eq!(base_name("C:\\Tools\\app.exe"), "app.exe");
        assert_eq!(base_name("C:/Tools/app.exe"), "app.exe");
    }
}

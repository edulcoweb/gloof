//! Performance sampler: what a process costs, read with **one system call per snapshot**.
//!
//! The performance recipe of Settings measures, for each gloof process, the CPU time, the thread
//! wake-ups (context switches), the working set and the private bytes, plus the same per thread.
//! A script would read them through WMI
//! raw counters, which is slow and itself wakes the machine up; here a single
//! `NtQuerySystemInformation(SystemProcessInformation)` returns every process and every thread at
//! once, and the figures mean the same thing: **wake-ups = context switches**, summed over the
//! live threads of the process.
//!
//! The `windows` crate exposes only reduced `SYSTEM_PROCESS_INFORMATION` / `SYSTEM_THREAD_INFORMATION`
//! structs (the interesting fields are `Reserved`), so [`RawProcessInformation`] and
//! [`RawThreadInformation`] below restate the documented x64 layout (phnt / Process Hacker). Their
//! size and the offset of every field we read are checked at compile time, and the buffer is parsed
//! with bounds-checked byte reads: the only `unsafe` here is the system calls themselves.
//!
//! Besides the snapshot, a few per-process and per-thread helpers complete the picture:
//! [`image_path`] (is it the right exe), [`gui_resources`] (GDI and USER handles) and
//! [`thread_name`] (the name Rust gave the thread, the `Builder::name` of the loop that burns).
//! Handles are opened, used and closed inside each function; there is no WMI and no PowerShell.

use std::mem::{offset_of, size_of};
use std::path::PathBuf;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HLOCAL, LocalFree, STATUS_INFO_LENGTH_MISMATCH,
};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources, GetThreadDescription, OpenProcess, OpenThread,
    PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::core::PWSTR;

/// One thread of a [`ProcessSample`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadSample {
    /// Thread id.
    pub tid: u32,
    /// Context switches since the thread started (the "wake-ups" counter; wraps at 2^32).
    pub context_switches: u32,
    /// Kernel + user time of the thread, in units of 100 ns.
    pub cpu_100ns: u64,
}

/// One process at the moment of a [`snapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSample {
    /// Process id.
    pub pid: u32,
    /// Image name without a directory (`gloof-core.exe`); empty when the system does not give one.
    pub image_name: String,
    /// Context switches of the **live threads**, summed.
    pub context_switches: u64,
    /// Kernel + user time of the process (threads that ended included), in units of 100 ns.
    pub cpu_100ns: u64,
    /// Working set, in bytes.
    pub working_set: u64,
    /// Private bytes (the private commit charge), in bytes.
    pub private_bytes: u64,
    /// Private working set, in bytes: the Memory column of the Task Manager.
    pub private_working_set: u64,
    /// Every live thread of the process.
    pub threads: Vec<ThreadSample>,
}

/// `SYSTEM_PROCESS_INFORMATION`, x64 (phnt). Only restated to anchor the offsets we read.
#[repr(C)]
#[allow(dead_code)] // layout mirror: only some fields are read, through `offset_of!`
struct RawProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: RawUnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    operation_counts: [i64; 6],
}

/// `SYSTEM_THREAD_INFORMATION`, x64 (phnt).
#[repr(C)]
#[allow(dead_code)] // layout mirror: only some fields are read, through `offset_of!`
struct RawThreadInformation {
    kernel_time: i64,
    user_time: i64,
    create_time: i64,
    wait_time: u32,
    start_address: usize,
    unique_process: usize,
    unique_thread: usize,
    priority: i32,
    base_priority: i32,
    context_switches: u32,
    thread_state: u32,
    wait_reason: u32,
}

/// `UNICODE_STRING` (`Length` and `MaximumLength` in bytes; `Buffer` points into the same buffer).
#[repr(C)]
#[allow(dead_code)] // layout mirror: only some fields are read, through `offset_of!`
struct RawUnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: usize,
}

// The documented x64 sizes: a process entry is 0x100 bytes, a thread entry 0x50, and the thread
// array follows the process entry right away. A layout drift fails the build, not the figures.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<RawProcessInformation>() == 0x100);
    assert!(size_of::<RawThreadInformation>() == 0x50);
    assert!(offset_of!(RawProcessInformation, working_set_private_size) == 8);
    assert!(offset_of!(RawProcessInformation, user_time) == 40);
    assert!(offset_of!(RawProcessInformation, kernel_time) == 48);
    assert!(offset_of!(RawProcessInformation, image_name) == 56);
    assert!(offset_of!(RawProcessInformation, unique_process_id) == 80);
    assert!(offset_of!(RawProcessInformation, working_set_size) == 144);
    assert!(offset_of!(RawProcessInformation, private_page_count) == 200);
    assert!(offset_of!(RawThreadInformation, unique_thread) == 48);
    assert!(offset_of!(RawThreadInformation, context_switches) == 64);
    assert!(offset_of!(RawUnicodeString, buffer) == 8);
};

/// Which processes of the system buffer to keep.
enum Selection<'a> {
    /// Those whose pid is in the slice.
    Pids(&'a [u32]),
    /// Those whose image name equals this one, ignoring ASCII case.
    Image(&'a str),
}

/// A snapshot of the processes whose pid is in `pids` (those that are not running are absent from
/// the result; an empty slice gives an empty result without asking the system anything).
///
/// `Err` carries the failing `NTSTATUS`.
pub fn snapshot(pids: &[u32]) -> Result<Vec<ProcessSample>, String> {
    if pids.is_empty() {
        return Ok(Vec::new());
    }
    with_system_buffer(|bytes| parse_processes(bytes, &Selection::Pids(pids), true))
}

/// The pids of the processes whose image name is `image_name` (`gloof-core.exe`), ignoring case.
pub fn pids_named(image_name: &str) -> Result<Vec<u32>, String> {
    with_system_buffer(|bytes| {
        parse_processes(bytes, &Selection::Image(image_name), false)
            .into_iter()
            .map(|process| process.pid)
            .collect()
    })
}

/// The full Win32 path of the image of `pid`, `None` if the process is gone or refuses the query.
pub fn image_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: the handle is opened, used and closed in this function.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = vec![0_u16; 32_768];
    let mut length = buffer.len() as u32;
    // SAFETY: `buffer` holds `length` UTF-16 units, which the call updates to what it wrote.
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    close(process);
    queried.ok()?;
    let path = String::from_utf16_lossy(buffer.get(..length as usize)?);
    Some(PathBuf::from(path))
}

/// The GDI and USER handles of `pid`, `(gdi, user)`; `None` if the process cannot be opened.
pub fn gui_resources(pid: u32) -> Option<(u32, u32)> {
    // GetGuiResources documents PROCESS_QUERY_INFORMATION; the limited right is the fallback.
    // SAFETY: the handle is opened, used and closed in this function.
    let process = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) }
        .or_else(|_| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        .ok()?;
    // SAFETY: a valid process handle; the call only reads it.
    let counts = unsafe {
        (
            GetGuiResources(process, GR_GDIOBJECTS),
            GetGuiResources(process, GR_USEROBJECTS),
        )
    };
    close(process);
    Some(counts)
}

/// The name of the thread `tid` (what `std::thread::Builder::name` set), `None` if the thread is
/// gone, cannot be opened or has no name.
pub fn thread_name(tid: u32) -> Option<String> {
    // SAFETY: the handle is opened, used and closed in this function.
    let thread = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid) }.ok()?;
    // SAFETY: a valid thread handle; on success the call returns a string that the system
    // allocated and that we free with `LocalFree` after copying it.
    let described = unsafe { GetThreadDescription(thread) };
    close(thread);
    let text = described.ok()?;
    if text.is_null() {
        return None;
    }
    // SAFETY: `text` is the NUL-terminated string just returned, valid until `LocalFree`.
    let name = unsafe { text.to_string() }.ok();
    // SAFETY: `text` was allocated by the system for us and is freed exactly once.
    unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    name.filter(|name| !name.is_empty())
}

fn close(handle: HANDLE) {
    // SAFETY: the handle was opened by the caller and is closed exactly once.
    let _ = unsafe { CloseHandle(handle) };
}

/// Fills a buffer with `SystemProcessInformation` (growing it when the system says it is too
/// small) and hands its bytes to `read`.
fn with_system_buffer<T>(read: impl FnOnce(&[u8]) -> T) -> Result<T, String> {
    // Several hundred processes weigh about a megabyte; the buffer is `u64`s for 8-byte alignment.
    let mut words = vec![0_u64; (1 << 20) / 8];
    for _ in 0..16 {
        let capacity = words.len() * 8;
        let mut needed = 0_u32;
        // SAFETY: `words` is writable for `capacity` bytes, `needed` is a valid out-parameter.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                words.as_mut_ptr().cast(),
                capacity as u32,
                &mut needed,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            // Processes may appear between two calls: ask for a little more than announced.
            let wanted = (needed as usize).max(capacity) + (64 << 10);
            words = vec![0_u64; wanted.div_ceil(8)];
            continue;
        }
        if status.0 < 0 {
            return Err(format!(
                "NtQuerySystemInformation: NTSTATUS {:#010x}",
                status.0
            ));
        }
        // SAFETY: the buffer holds `capacity` initialized bytes (zeroed, then written by the call).
        let bytes = unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), capacity) };
        return Ok(read(bytes));
    }
    Err("NtQuerySystemInformation: the process list kept growing".into())
}

/// Walks the `SYSTEM_PROCESS_INFORMATION` entries of `bytes`, keeping the selected ones. Every
/// read is bounds-checked: a truncated or odd buffer yields fewer entries, never a panic.
fn parse_processes(
    bytes: &[u8],
    selection: &Selection<'_>,
    with_threads: bool,
) -> Vec<ProcessSample> {
    const PROCESS_SIZE: usize = size_of::<RawProcessInformation>();
    const THREAD_SIZE: usize = size_of::<RawThreadInformation>();
    let mut found = Vec::new();
    let mut offset = 0_usize;
    while offset + PROCESS_SIZE <= bytes.len() {
        let entry = &bytes[offset..];
        let pid = read_u64(entry, offset_of!(RawProcessInformation, unique_process_id)) as u32;
        let image_name = image_name_of(bytes, entry);
        let selected = match selection {
            Selection::Pids(pids) => pids.contains(&pid),
            Selection::Image(wanted) => image_name.eq_ignore_ascii_case(wanted),
        };
        if selected {
            let declared = read_u32(entry, offset_of!(RawProcessInformation, number_of_threads));
            let room = (bytes.len() - offset - PROCESS_SIZE) / THREAD_SIZE;
            let count = (declared as usize).min(room);
            let mut threads = Vec::new();
            let mut context_switches = 0_u64;
            for index in 0..count {
                let thread = &entry[PROCESS_SIZE + index * THREAD_SIZE..];
                let switches = read_u32(thread, offset_of!(RawThreadInformation, context_switches));
                context_switches += u64::from(switches);
                if with_threads {
                    threads.push(ThreadSample {
                        tid: read_u64(thread, offset_of!(RawThreadInformation, unique_thread))
                            as u32,
                        context_switches: switches,
                        cpu_100ns: times_100ns(
                            read_u64(thread, offset_of!(RawThreadInformation, kernel_time)),
                            read_u64(thread, offset_of!(RawThreadInformation, user_time)),
                        ),
                    });
                }
            }
            found.push(ProcessSample {
                pid,
                image_name,
                context_switches,
                cpu_100ns: times_100ns(
                    read_u64(entry, offset_of!(RawProcessInformation, kernel_time)),
                    read_u64(entry, offset_of!(RawProcessInformation, user_time)),
                ),
                working_set: read_u64(entry, offset_of!(RawProcessInformation, working_set_size)),
                private_bytes: read_u64(
                    entry,
                    offset_of!(RawProcessInformation, private_page_count),
                ),
                private_working_set: read_u64(
                    entry,
                    offset_of!(RawProcessInformation, working_set_private_size),
                ),
                threads,
            });
        }
        let next = read_u32(entry, offset_of!(RawProcessInformation, next_entry_offset)) as usize;
        if next == 0 {
            break;
        }
        offset += next;
    }
    found
}

/// The image name of the entry: its `UNICODE_STRING` points into the system buffer itself, so the
/// pointer is turned back into an offset and refused if it leaves the buffer.
fn image_name_of(bytes: &[u8], entry: &[u8]) -> String {
    let at = offset_of!(RawProcessInformation, image_name);
    let length = usize::from(read_u16(entry, at + offset_of!(RawUnicodeString, length)));
    let pointer = read_u64(entry, at + offset_of!(RawUnicodeString, buffer)) as usize;
    let Some(start) = pointer.checked_sub(bytes.as_ptr() as usize) else {
        return String::new();
    };
    let Some(text) = start
        .checked_add(length)
        .and_then(|end| bytes.get(start..end))
    else {
        return String::new();
    };
    let units: Vec<u16> = text
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

/// Kernel + user time, from two signed 100 ns counters read as raw numbers.
fn times_100ns(kernel: u64, user: u64) -> u64 {
    kernel.saturating_add(user)
}

fn read_u16(bytes: &[u8], at: usize) -> u16 {
    bytes
        .get(at..at + 2)
        .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64(bytes: &[u8], at: usize) -> u64 {
    bytes.get(at..at + 8).map_or(0, |b| {
        u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn own_sample() -> ProcessSample {
        let mut samples = snapshot(&[std::process::id()]).expect("snapshot");
        assert_eq!(samples.len(), 1, "the test process is in the snapshot once");
        samples.remove(0)
    }

    #[test]
    fn own_pid_is_found_with_its_figures() {
        let sample = own_sample();
        assert_eq!(sample.pid, std::process::id());
        let exe = std::env::current_exe().unwrap();
        assert!(
            sample
                .image_name
                .eq_ignore_ascii_case(exe.file_name().unwrap().to_str().unwrap()),
            "image name {:?} vs {exe:?}",
            sample.image_name
        );
        assert!(sample.working_set > 0);
        assert!(sample.private_bytes > 0);
        assert!(sample.private_working_set > 0 && sample.private_working_set <= sample.working_set);
        assert!(!sample.threads.is_empty());
        let summed: u64 = sample
            .threads
            .iter()
            .map(|t| u64::from(t.context_switches))
            .sum();
        assert_eq!(sample.context_switches, summed);
    }

    #[test]
    fn empty_pid_list_is_empty() {
        assert!(snapshot(&[]).unwrap().is_empty());
    }

    #[test]
    fn unknown_pid_is_absent() {
        // Pids are multiples of 4; u32::MAX - 1 is not even a valid one.
        assert!(snapshot(&[u32::MAX - 1]).unwrap().is_empty());
    }

    #[test]
    fn cpu_grows_after_a_busy_loop() {
        let before = own_sample().cpu_100ns;
        let start = Instant::now();
        let mut x = 0_u64;
        while start.elapsed() < Duration::from_millis(200) {
            x = std::hint::black_box(x.wrapping_add(1));
        }
        let after = own_sample().cpu_100ns;
        assert!(after > before, "cpu {before} -> {after}");
    }

    #[test]
    fn named_thread_is_named_and_its_context_switches_grow() {
        let (tid_tx, tid_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let (finish_tx, finish_rx) = mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("perf-test-worker".into())
            .spawn(move || {
                // SAFETY: GetCurrentThreadId has no preconditions.
                let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
                tid_tx.send(tid).unwrap();
                go_rx.recv().unwrap();
                for _ in 0..40 {
                    std::thread::sleep(Duration::from_millis(2));
                }
                done_tx.send(()).unwrap();
                finish_rx.recv().unwrap();
            })
            .unwrap();
        let tid = tid_rx.recv().unwrap();

        assert_eq!(thread_name(tid).as_deref(), Some("perf-test-worker"));
        let find = |sample: ProcessSample| {
            sample
                .threads
                .into_iter()
                .find(|t| t.tid == tid)
                .expect("the worker thread is in the snapshot")
        };
        let before = find(own_sample());
        go_tx.send(()).unwrap();
        done_rx.recv().unwrap();
        let after = find(own_sample());
        finish_tx.send(()).unwrap();
        worker.join().unwrap();

        assert!(
            after.context_switches > before.context_switches,
            "context switches {} -> {}",
            before.context_switches,
            after.context_switches
        );
    }

    #[test]
    fn unknown_thread_has_no_name() {
        assert_eq!(thread_name(u32::MAX - 1), None);
    }

    #[test]
    fn pids_named_finds_the_test_exe() {
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_str().unwrap().to_uppercase();
        let pids = pids_named(&name).unwrap();
        assert!(pids.contains(&std::process::id()), "{pids:?}");
        assert!(pids_named("no-such-image.exe").unwrap().is_empty());
    }

    #[test]
    fn image_path_is_the_current_exe() {
        let path = image_path(std::process::id()).expect("own image path");
        let exe = std::env::current_exe().unwrap();
        assert!(
            path.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .eq_ignore_ascii_case(exe.to_string_lossy().trim_start_matches(r"\\?\")),
            "{path:?} vs {exe:?}"
        );
        assert_eq!(image_path(u32::MAX - 1), None);
    }

    #[test]
    fn gui_resources_of_own_process_are_available() {
        assert!(gui_resources(std::process::id()).is_some());
        assert_eq!(gui_resources(u32::MAX - 1), None);
    }

    #[test]
    fn parser_reads_a_synthetic_buffer_and_ignores_a_truncated_one() {
        const P: usize = 0x100;
        const T: usize = 0x50;
        let name: Vec<u8> = "Gloof-Core.exe"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        // Two processes (2 threads, then 1), the name stored after them in the same buffer.
        let name_at = 2 * P + 3 * T;
        let mut bytes = vec![0_u8; name_at + name.len()];
        bytes[name_at..].copy_from_slice(&name);
        let base = bytes.as_ptr() as usize;
        let put32 =
            |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        let put64 =
            |b: &mut Vec<u8>, at: usize, v: u64| b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        // First process: pid 4000, named, 2 threads.
        put32(&mut bytes, 0, (P + 2 * T) as u32);
        put32(&mut bytes, 4, 2);
        put64(&mut bytes, 8, 45_678);
        put64(&mut bytes, 40, 7); // user time
        put64(&mut bytes, 48, 5); // kernel time
        bytes[56..58].copy_from_slice(&(name.len() as u16).to_le_bytes());
        put64(&mut bytes, 64, (base + name_at) as u64);
        put64(&mut bytes, 80, 4000);
        put64(&mut bytes, 144, 123_456);
        put64(&mut bytes, 200, 654_321);
        for (index, (tid, switches)) in [(11_u64, 100_u32), (12, 23)].into_iter().enumerate() {
            let at = P + index * T;
            put64(&mut bytes, at + 48, tid);
            put32(&mut bytes, at + 64, switches);
            put64(&mut bytes, at, 3); // kernel
            put64(&mut bytes, at + 8, 4); // user
        }
        // Second process: pid 4004, no name, 1 thread, last of the list.
        let second = P + 2 * T;
        put32(&mut bytes, second + 4, 1);
        put64(&mut bytes, second + 80, 4004);
        put32(&mut bytes, second + P + 64, 9);
        put64(&mut bytes, second + P + 48, 21);

        let all = parse_processes(&bytes, &Selection::Pids(&[4000, 4004]), true);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].pid, 4000);
        assert_eq!(all[0].image_name, "Gloof-Core.exe");
        assert_eq!(all[0].cpu_100ns, 12);
        assert_eq!(all[0].working_set, 123_456);
        assert_eq!(all[0].private_bytes, 654_321);
        assert_eq!(all[0].private_working_set, 45_678);
        assert_eq!(all[0].context_switches, 123);
        assert_eq!(all[0].threads.len(), 2);
        assert_eq!(all[0].threads[1].tid, 12);
        assert_eq!(all[0].threads[1].cpu_100ns, 7);
        assert_eq!(all[1].image_name, "");
        assert_eq!(all[1].context_switches, 9);

        let named = parse_processes(&bytes, &Selection::Image("gloof-core.EXE"), false);
        assert_eq!(named.len(), 1);
        assert!(named[0].threads.is_empty());
        assert_eq!(named[0].context_switches, 123);

        // Cut inside the second process's threads: the entry is still read, with the threads
        // that fit, and nothing panics.
        let cut = &bytes[..second + P + 10];
        let partial = parse_processes(cut, &Selection::Pids(&[4004]), true);
        assert_eq!(partial.len(), 1);
        assert!(partial[0].threads.is_empty());
        assert!(parse_processes(&bytes[..10], &Selection::Pids(&[4000]), true).is_empty());
    }
}

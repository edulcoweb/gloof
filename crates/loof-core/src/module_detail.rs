//! `system.module_detail`: what a Bar module's Flyout shows beyond its chip.
//!
//! Each read happens only when a Flyout asks, on a worker ([`crate::system_worker`]), and
//! never while every Flyout is closed (the Flyout stops asking when it closes). The chips keep
//! their own topics; nothing here publishes.
//!
//! - CPU and Memory: a process snapshot (Toolhelp, then `GetProcessTimes` and
//!   `GetProcessMemoryInfo` per process), grouped by executable and named by the file description
//!   Windows shows (`Microsoft Edge`). A processor share needs two snapshots: the first request
//!   after a pause answers `ready = false` and the Flyout keeps its rows reserved.
//! - Memory figures: `GlobalMemoryStatusEx`, the call the `ram` topic already makes.
//! - Network: `GetAdaptersAddresses`, the adapter of the default route and its IPv4 address.
//! - Disk: every local fixed, removable or RAM volume (`GetLogicalDrives`), never a network share
//!   or an optical drive, with critical-error dialogs turned off for the read.
//! - Volume: [`crate::audio_control`].
//! - The Bar Modules: [`crate::bar_modules`], each in its own file.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use loof_ipc::RpcError;
use loof_ipc::module_detail::{
    AppUsage, Connection, DetailModule, DiskDetail, DiskVolume, MemoryDetail, NetworkDetail,
    ProcessorDetail,
};
use loof_ipc::net::Link;
use serde_json::Value;

/// Rows of a "Top apps" list.
const TOP: usize = 3;
/// A previous snapshot older than this is no base for a share: the Flyout was closed meanwhile.
const STALE: Duration = Duration::from_secs(10);
/// Display names remembered by executable; cleared when full.
const NAMES_LIMIT: usize = 256;

/// Answers `system.module_detail` with the struct of the requested module.
pub fn handle(params: &Value) -> Result<Value, RpcError> {
    let module = DetailModule::from_params(params).ok_or_else(|| RpcError {
        code: -32602,
        message: "module_detail: unknown module".to_owned(),
    })?;
    if let Some(outcome) = crate::bar_modules::detail(module) {
        return outcome;
    }
    let value = match module {
        DetailModule::Cpu => serde_json::to_value(processor_detail()),
        DetailModule::Ram => serde_json::to_value(memory_detail()),
        DetailModule::Net => serde_json::to_value(network_detail()),
        DetailModule::Disk => serde_json::to_value(disk_detail()),
        DetailModule::Vol => {
            let detail = crate::audio_control::detail().map_err(|message| RpcError {
                code: -32042,
                message,
            })?;
            serde_json::to_value(detail)
        }
        DetailModule::Media
        | DetailModule::WindowsUpdate
        | DetailModule::Privacy
        | DetailModule::Language
        | DetailModule::Mic
        | DetailModule::Gpu
        | DetailModule::Bluetooth
        | DetailModule::Brightness
        | DetailModule::Weather
        | DetailModule::Datetime => unreachable!("answered by bar_modules::detail"),
    };
    value.map_err(|error| RpcError {
        code: -32603,
        message: format!("module_detail: {error}"),
    })
}

// ── Processes ────────────────────────────────────────────────────────────────────────────────

/// One process as a snapshot sees it.
#[derive(Clone, Debug, Default, PartialEq)]
struct ProcessSample {
    pid: u32,
    /// Executable file name as Toolhelp gives it (`msedge.exe`).
    exe: String,
    /// Creation time: a reused pid never inherits the times of the process it replaces.
    created: u64,
    /// Kernel plus user time, in 100 ns units.
    cpu: Option<u64>,
    /// Private working set, in bytes (the Task Manager "Memory" column).
    memory: Option<u64>,
}

/// The processor times of the previous CPU snapshot, by pid and creation time.
struct Previous {
    at: Instant,
    times: HashMap<(u32, u64), u64>,
}

static PREVIOUS: Mutex<Option<Previous>> = Mutex::new(None);
static NAMES: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// What an executable uses, summed over its processes, with one pid to name it by.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    exe: String,
    pid: u32,
    value: f64,
}

/// Groups `items` (executable, pid, value) by executable, case-insensitively, and keeps the `TOP`
/// largest positive ones, largest first (ties by name, so the order is stable).
fn top_groups(items: impl IntoIterator<Item = (String, u32, f64)>) -> Vec<Group> {
    let mut groups: HashMap<String, Group> = HashMap::new();
    for (exe, pid, value) in items {
        if !(value.is_finite() && value > 0.) {
            continue;
        }
        groups
            .entry(exe.to_lowercase())
            .and_modify(|group| group.value += value)
            .or_insert(Group { exe, pid, value });
    }
    let mut groups: Vec<Group> = groups.into_values().collect();
    groups.sort_by(|a, b| {
        b.value
            .total_cmp(&a.value)
            .then_with(|| a.exe.to_lowercase().cmp(&b.exe.to_lowercase()))
    });
    groups.truncate(TOP);
    groups
}

/// Share of the whole processor (every logical processor) each process used between two
/// snapshots `elapsed` apart (100 ns units): its time delta over `elapsed × cpus`, in percent.
fn processor_shares(
    previous: &HashMap<(u32, u64), u64>,
    current: &[ProcessSample],
    elapsed: u64,
    cpus: u32,
) -> Vec<(String, u32, f64)> {
    let capacity = elapsed as f64 * f64::from(cpus.max(1));
    if capacity <= 0. {
        return Vec::new();
    }
    current
        .iter()
        .filter_map(|process| {
            let now = process.cpu?;
            let before = previous.get(&(process.pid, process.created))?;
            let share = now.saturating_sub(*before) as f64 / capacity * 100.;
            Some((process.exe.clone(), process.pid, share.min(100.)))
        })
        .collect()
}

fn processor_detail() -> ProcessorDetail {
    let now = Instant::now();
    let current = processes();
    let times = current
        .iter()
        .filter_map(|process| Some(((process.pid, process.created), process.cpu?)))
        .collect();
    let previous = PREVIOUS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .replace(Previous { at: now, times });
    let Some(previous) = previous.filter(|previous| now.duration_since(previous.at) < STALE) else {
        return ProcessorDetail::default();
    };
    let elapsed = now.duration_since(previous.at).as_nanos() / 100;
    let shares = processor_shares(
        &previous.times,
        &current,
        u64::try_from(elapsed).unwrap_or(u64::MAX),
        processor_count(),
    );
    ProcessorDetail {
        ready: true,
        top: named(top_groups(shares)),
    }
}

fn memory_detail() -> MemoryDetail {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a writable MEMORYSTATUSEX whose `dwLength` names its own size.
    let figures = unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok();
    let top = processes()
        .into_iter()
        .filter_map(|process| Some((process.exe, process.pid, process.memory? as f64)));
    let mut detail = MemoryDetail {
        top: named(top_groups(top)),
        ..Default::default()
    };
    if figures {
        detail.total = status.ullTotalPhys;
        detail.used = status.ullTotalPhys.saturating_sub(status.ullAvailPhys);
        // The commit charge and its limit, as Task Manager's "Committed".
        detail.commit_limit = status.ullTotalPageFile;
        detail.committed = status
            .ullTotalPageFile
            .saturating_sub(status.ullAvailPageFile);
    }
    detail
}

/// The groups with the name Windows shows for their executable.
fn named(groups: Vec<Group>) -> Vec<AppUsage> {
    groups
        .into_iter()
        .map(|group| AppUsage {
            name: display_name(&group.exe, group.pid),
            value: group.value,
        })
        .collect()
}

/// The applications that use most of something, from (pid, value) pairs (the GPU Flyout):
/// processes of one executable are one application, named as Windows names it. The executable
/// comes from the path of the process; a process that cannot be opened (a protected one, `dwm`)
/// keeps the name of the process list, and `fallback` stands for one that has left meanwhile.
pub(crate) fn top_apps(
    items: impl IntoIterator<Item = (u32, f64)>,
    fallback: &str,
) -> Vec<AppUsage> {
    let mut listed: Option<HashMap<u32, String>> = None;
    let groups = top_groups(items.into_iter().map(|(pid, value)| {
        let exe = image_path(pid)
            .and_then(|path| {
                let path = String::from_utf16_lossy(&path[..path.len().saturating_sub(1)]);
                path.rsplit(['\\', '/'])
                    .next()
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
            })
            .or_else(|| listed.get_or_insert_with(process_names).get(&pid).cloned())
            .unwrap_or_else(|| fallback.to_owned());
        (exe, pid, value)
    }));
    named(groups)
}

/// The executable name of every process of the session, from the process list alone: no handle,
/// so it names the processes that refuse one.
fn process_names() -> HashMap<u32, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let mut names = HashMap::new();
    // SAFETY: a process snapshot with no pid; the handle is closed below.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return names;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry` is a writable PROCESSENTRY32W whose `dwSize` names its own size.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        let length = entry
            .szExeFile
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(entry.szExeFile.len());
        names.insert(
            entry.th32ProcessID,
            String::from_utf16_lossy(&entry.szExeFile[..length]),
        );
        // SAFETY: same snapshot and entry as Process32FirstW.
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot handle is owned here and closed once.
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    names
}

/// The executable without its extension: the name of a process whose file says nothing.
fn exe_stem(exe: &str) -> String {
    let stem = exe.rsplit_once('.').map_or(exe, |(stem, _)| stem);
    if stem.is_empty() {
        exe.to_owned()
    } else {
        stem.to_owned()
    }
}

/// The file description of the executable of `pid` (`Microsoft Edge` for `msedge.exe`),
/// remembered by executable name; the stem of the name when the file cannot be read.
fn display_name(exe: &str, pid: u32) -> String {
    let key = exe.to_lowercase();
    if let Some(name) = NAMES
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&key)
    {
        return name.clone();
    }
    let name = image_path(pid)
        .and_then(|path| file_description(&path))
        .unwrap_or_else(|| exe_stem(exe));
    let mut names = NAMES.lock().unwrap_or_else(|poison| poison.into_inner());
    if names.len() >= NAMES_LIMIT {
        names.clear();
    }
    names.insert(key, name.clone());
    name
}

/// Logical processors of every group, at least one.
fn processor_count() -> u32 {
    use windows::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
    // SAFETY: plain query without pointers.
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1)
}

/// A process handle closed when dropped.
struct ProcessHandle(windows::Win32::Foundation::HANDLE);

impl ProcessHandle {
    /// Opens `pid` with `PROCESS_QUERY_LIMITED_INFORMATION` only: it is enough for the times and
    /// for `GetProcessMemoryInfo`. Never `PROCESS_VM_READ`, which is the access credential-dumping
    /// tools ask for and which security products watch.
    fn open(pid: u32) -> Option<Self> {
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY: OpenProcess only reads its arguments; the handle it returns is owned here.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Self)
    }
}

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by OpenProcess and is closed once.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

fn filetime(time: windows::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// Every process of the session that answers: Toolhelp for the list, then one limited handle per
/// process for its times and memory. A process that refuses keeps its row without values.
fn processes() -> Vec<ProcessSample> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows::Win32::System::Threading::GetProcessTimes;

    // SAFETY: a process snapshot with no pid; the handle is closed below.
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut samples = Vec::new();
    // SAFETY: `entry` is a writable PROCESSENTRY32W whose `dwSize` names its own size.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        let pid = entry.th32ProcessID;
        // The System Idle Process is the idle time, not an application.
        if pid != 0 {
            let length = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szExeFile.len());
            let mut sample = ProcessSample {
                pid,
                exe: String::from_utf16_lossy(&entry.szExeFile[..length]),
                ..Default::default()
            };
            if let Some(handle) = ProcessHandle::open(pid) {
                let (mut created, mut exited, mut kernel, mut user) = (
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                );
                // SAFETY: the handle is open with a query right; the four FILETIMEs are writable.
                if unsafe {
                    GetProcessTimes(handle.0, &mut created, &mut exited, &mut kernel, &mut user)
                }
                .is_ok()
                {
                    sample.created = filetime(created);
                    sample.cpu = Some(filetime(kernel).saturating_add(filetime(user)));
                }
                let mut counters = PROCESS_MEMORY_COUNTERS_EX2 {
                    cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
                    ..Default::default()
                };
                // SAFETY: `counters` is a writable PROCESS_MEMORY_COUNTERS_EX2 and `cb` its size;
                // the extended layout starts with PROCESS_MEMORY_COUNTERS, as the API expects.
                let read = unsafe {
                    GetProcessMemoryInfo(
                        handle.0,
                        (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                        counters.cb,
                    )
                };
                if read.is_ok() {
                    sample.memory = Some(counters.PrivateWorkingSetSize as u64);
                } else {
                    // Before the extended counters: the whole working set.
                    let mut basic = PROCESS_MEMORY_COUNTERS {
                        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                        ..Default::default()
                    };
                    // SAFETY: as above, with the basic layout and its own size.
                    if unsafe { GetProcessMemoryInfo(handle.0, &mut basic, basic.cb) }.is_ok() {
                        sample.memory = Some(basic.WorkingSetSize as u64);
                    }
                }
            }
            samples.push(sample);
        }
        // SAFETY: same snapshot and entry as Process32FirstW.
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    // SAFETY: the snapshot handle is owned here and closed once.
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    samples
}

/// Full Win32 path of the executable of `pid`, NUL-terminated.
fn image_path(pid: u32) -> Option<Vec<u16>> {
    use windows::Win32::System::Threading::{PROCESS_NAME_WIN32, QueryFullProcessImageNameW};
    use windows::core::PWSTR;

    let handle = ProcessHandle::open(pid)?;
    let mut buffer = vec![0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: `buffer` holds `length` writable units; the call writes at most that many and
    // updates `length` to the characters written (without the NUL).
    unsafe {
        QueryFullProcessImageNameW(
            handle.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    buffer.truncate(length as usize);
    buffer.push(0);
    Some(buffer)
}

/// `FileDescription` of the version resource of the file at `path` (NUL-terminated), in its
/// first declared language, or US English Unicode without a translation table.
fn file_description(path: &[u16]) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    use windows::core::PCWSTR;

    let file = PCWSTR(path.as_ptr());
    // SAFETY: `path` is NUL-terminated and outlives the calls.
    let size = unsafe { GetFileVersionInfoSizeW(file, None) };
    if size == 0 {
        return None;
    }
    // A u32 buffer keeps every value of the block aligned for the u16 reads below.
    let mut block = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: `block` holds at least `size` writable bytes.
    unsafe { GetFileVersionInfoW(file, None, size, block.as_mut_ptr().cast()) }.ok()?;

    let query = |key: &str| -> Option<(*const u16, u32)> {
        let wide: Vec<u16> = key.encode_utf16().chain(std::iter::once(0)).collect();
        let mut value: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut length = 0u32;
        // SAFETY: `block` is the version block just read; on success `value` points inside it
        // and `length` counts its units (characters for a string, bytes for binary data).
        let found = unsafe {
            VerQueryValueW(
                block.as_ptr().cast(),
                PCWSTR(wide.as_ptr()),
                &mut value,
                &mut length,
            )
        };
        (found.as_bool() && !value.is_null() && length > 0)
            .then_some((value.cast_const().cast::<u16>(), length))
    };
    let (language, codepage) = match query("\\VarFileInfo\\Translation") {
        // SAFETY: a translation entry is two u16 values inside `block`, which is still alive.
        Some((pair, length)) if length >= 4 => unsafe { (pair.read(), pair.add(1).read()) },
        _ => (0x0409, 0x04b0),
    };
    let (text, length) = query(&format!(
        "\\StringFileInfo\\{language:04x}{codepage:04x}\\FileDescription"
    ))?;
    // SAFETY: `text` points at `length` u16 characters inside `block`, aligned by its type.
    let units = unsafe { std::slice::from_raw_parts(text, length as usize) };
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    let description = String::from_utf16_lossy(&units[..end]).trim().to_owned();
    (!description.is_empty()).then_some(description)
}

// ── Network ──────────────────────────────────────────────────────────────────────────────────

/// One adapter as `GetAdaptersAddresses` reports it, reduced to what the choice needs.
#[derive(Clone, Debug, Default, PartialEq)]
struct Adapter {
    if_type: u32,
    up: bool,
    alias: String,
    description: String,
    ipv4: Option<[u8; 4]>,
    gateway: bool,
    metric: u32,
}

const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_LOOPBACK: u32 = 24;
const IF_TYPE_WIFI: u32 = 71;
const IF_TYPE_TUNNEL: u32 = 131;
const IF_TYPE_WWAN_PP: u32 = 243;
const IF_TYPE_WWAN_PP2: u32 = 244;

fn link_of(if_type: u32) -> Link {
    match if_type {
        IF_TYPE_ETHERNET => Link::Ethernet,
        IF_TYPE_WIFI => Link::Wifi,
        IF_TYPE_WWAN_PP | IF_TYPE_WWAN_PP2 => Link::Cellular,
        _ => Link::Other,
    }
}

/// The adapter of the default route: up, with an IPv4 address, not a loopback or a tunnel; one
/// with a gateway first, then the lowest IPv4 metric, as Windows routes.
fn default_adapter(adapters: &[Adapter]) -> Option<&Adapter> {
    adapters
        .iter()
        .filter(|adapter| {
            adapter.up
                && adapter.ipv4.is_some()
                && !matches!(adapter.if_type, IF_TYPE_LOOPBACK | IF_TYPE_TUNNEL)
        })
        .min_by_key(|adapter| (!adapter.gateway, adapter.metric))
}

fn ipv4_text([a, b, c, d]: [u8; 4]) -> String {
    format!("{a}.{b}.{c}.{d}")
}

fn network_detail() -> NetworkDetail {
    let adapters = adapters();
    NetworkDetail {
        connection: default_adapter(&adapters).map(|adapter| Connection {
            kind: link_of(adapter.if_type),
            alias: adapter.alias.clone(),
            description: adapter.description.clone(),
            ipv4: adapter.ipv4.map(ipv4_text),
        }),
    }
}

/// The IPv4 adapters of the machine, with their gateways and first unicast address.
fn adapters() -> Vec<Adapter> {
    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
        GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let flags = GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER
        | GAA_FLAG_INCLUDE_GATEWAYS;
    // u64 units keep the list aligned for the structures the call writes into it.
    let mut size = 16 * 1024u32;
    let mut buffer: Vec<u64>;
    let mut attempts = 0;
    loop {
        buffer = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: `buffer` holds at least `size` writable bytes; on overflow the call only
        // updates `size` to what it needs.
        let status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET.0),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>()),
                &mut size,
            )
        };
        attempts += 1;
        if status == ERROR_SUCCESS.0 {
            break;
        }
        if status != ERROR_BUFFER_OVERFLOW.0 || attempts >= 3 {
            return Vec::new();
        }
    }
    let text = |text: windows::core::PWSTR| {
        // SAFETY: the adapter strings are NUL-terminated and live inside `buffer`.
        if text.is_null() {
            String::new()
        } else {
            unsafe { text.to_string() }.unwrap_or_default()
        }
    };
    let mut adapters = Vec::new();
    let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !next.is_null() {
        // SAFETY: every node of the list lives inside `buffer`, which outlives the walk.
        let adapter = unsafe { &*next };
        let mut ipv4 = None;
        let mut unicast = adapter.FirstUnicastAddress;
        while ipv4.is_none() && !unicast.is_null() {
            // SAFETY: unicast nodes live inside `buffer`.
            let address = unsafe { &*unicast }.Address;
            let socket = address.lpSockaddr;
            if !socket.is_null()
                && usize::try_from(address.iSockaddrLength).unwrap_or(0)
                    >= std::mem::size_of::<SOCKADDR_IN>()
                // SAFETY: a non-null socket address of at least SOCKADDR_IN's size.
                && unsafe { (*socket).sa_family } == AF_INET
            {
                // SAFETY: an AF_INET socket address is a SOCKADDR_IN; the address is read in
                // network order, byte by byte.
                let raw = unsafe { (*socket.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr };
                ipv4 = Some(raw.to_ne_bytes());
            }
            // SAFETY: as above.
            unicast = unsafe { &*unicast }.Next;
        }
        adapters.push(Adapter {
            if_type: adapter.IfType,
            up: adapter.OperStatus == IfOperStatusUp,
            alias: text(adapter.FriendlyName),
            description: text(adapter.Description),
            ipv4,
            gateway: !adapter.FirstGatewayAddress.is_null(),
            metric: adapter.Ipv4Metric,
        });
        next = adapter.Next;
    }
    adapters
}

// ── Disk ─────────────────────────────────────────────────────────────────────────────────────

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_RAMDISK: u32 = 6;

/// The row of a volume of drive type `kind`, or none for a kind the Flyout leaves out (a share,
/// an optical drive) and for a removable drive without media. A fixed volume that does not
/// answer keeps its row, marked unreadable.
fn volume_row(
    letter: char,
    kind: u32,
    label: Option<String>,
    space: Option<(u64, u64)>,
) -> Option<DiskVolume> {
    let fallback = match kind {
        DRIVE_FIXED => "Local Disk",
        DRIVE_REMOVABLE => "USB Drive",
        DRIVE_RAMDISK => "RAM Disk",
        _ => return None,
    };
    if kind == DRIVE_REMOVABLE && space.is_none() {
        return None;
    }
    let label = label
        .map(|label| label.trim().to_owned())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| fallback.to_owned());
    let (total, free) = space.unwrap_or_default();
    Some(DiskVolume {
        root: format!("{letter}:\\"),
        label,
        total,
        free,
        readable: space.is_some(),
    })
}

/// Turns the "insert a disk" and similar dialogs off for the thread while it reads volumes.
struct QuietErrors(windows::Win32::System::Diagnostics::Debug::THREAD_ERROR_MODE);

impl QuietErrors {
    fn new() -> Self {
        use windows::Win32::System::Diagnostics::Debug::{
            SEM_FAILCRITICALERRORS, SetThreadErrorMode, THREAD_ERROR_MODE,
        };
        let mut previous = THREAD_ERROR_MODE(0);
        // SAFETY: `previous` is a writable mode the call fills with the former one.
        let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut previous)) };
        Self(previous)
    }
}

impl Drop for QuietErrors {
    fn drop(&mut self) {
        // SAFETY: restores the mode read when the guard was made.
        let _ =
            unsafe { windows::Win32::System::Diagnostics::Debug::SetThreadErrorMode(self.0, None) };
    }
}

fn disk_detail() -> DiskDetail {
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows::core::PCWSTR;

    let _quiet = QuietErrors::new();
    // SAFETY: plain query without pointers.
    let drives = unsafe { GetLogicalDrives() };
    let mut volumes = Vec::new();
    for (index, letter) in ('A'..='Z').enumerate() {
        if drives & (1 << index) == 0 {
            continue;
        }
        let root: Vec<u16> = format!("{letter}:\\")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let path = PCWSTR(root.as_ptr());
        // SAFETY: `root` is NUL-terminated and outlives every call below.
        let kind = unsafe { GetDriveTypeW(path) };
        if !matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK) {
            continue;
        }
        let mut name = [0u16; 261];
        // SAFETY: `name` is a writable buffer the call fills with a NUL-terminated label.
        let label = unsafe { GetVolumeInformationW(path, Some(&mut name), None, None, None, None) }
            .ok()
            .map(|()| {
                let end = name
                    .iter()
                    .position(|&unit| unit == 0)
                    .unwrap_or(name.len());
                String::from_utf16_lossy(&name[..end])
            });
        let (mut total, mut free) = (0u64, 0u64);
        // SAFETY: both outputs are writable u64 values.
        let space = unsafe { GetDiskFreeSpaceExW(path, None, Some(&mut total), Some(&mut free)) }
            .ok()
            .filter(|()| total > 0)
            .map(|()| (total, free));
        volumes.extend(volume_row(letter, kind, label, space));
    }
    DiskDetail { volumes }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(pid: u32, exe: &str, cpu: u64) -> ProcessSample {
        ProcessSample {
            pid,
            exe: exe.to_owned(),
            created: 7,
            cpu: Some(cpu),
            memory: None,
        }
    }

    #[test]
    fn processor_shares_are_deltas_over_the_whole_machine() {
        let previous = HashMap::from([((1, 7), 100), ((2, 7), 0), ((3, 9), 0)]);
        let current = [
            sample(1, "msedge.exe", 300),
            sample(2, "msedge.exe", 100),
            // Same pid, another process: no base, no share.
            sample(3, "code.exe", 500),
            sample(4, "new.exe", 50),
        ];
        // 1 000 units elapsed on 2 processors: 2 000 units of capacity.
        let shares = processor_shares(&previous, &current, 1_000, 2);
        assert_eq!(
            shares,
            vec![
                ("msedge.exe".to_owned(), 1, 10.),
                ("msedge.exe".to_owned(), 2, 5.)
            ]
        );
        assert!(processor_shares(&previous, &current, 0, 2).is_empty());
        // A clock that went back never yields a negative share.
        let back = processor_shares(&previous, &[sample(1, "a.exe", 50)], 1_000, 1);
        assert_eq!(back, vec![("a.exe".to_owned(), 1, 0.)]);
    }

    #[test]
    fn groups_sum_by_executable_and_keep_the_three_largest() {
        let groups = top_groups([
            ("msedge.exe".to_owned(), 10, 4.),
            ("MSEDGE.EXE".to_owned(), 11, 4.1),
            ("code.exe".to_owned(), 20, 4.6),
            ("explorer.exe".to_owned(), 30, 1.2),
            ("idle.exe".to_owned(), 40, 0.),
            ("nan.exe".to_owned(), 50, f64::NAN),
            ("b.exe".to_owned(), 60, 1.2),
        ]);
        let names: Vec<(&str, u32)> = groups
            .iter()
            .map(|group| (group.exe.as_str(), group.pid))
            .collect();
        assert_eq!(
            names,
            [("msedge.exe", 10), ("code.exe", 20), ("b.exe", 60)],
            "summed, largest first, ties by name"
        );
        assert!((groups[0].value - 8.1).abs() < 1e-9);
        assert!(top_groups(Vec::new()).is_empty());
    }

    #[test]
    fn an_executable_without_description_is_named_by_its_stem() {
        assert_eq!(exe_stem("msedge.exe"), "msedge");
        assert_eq!(exe_stem("Registry"), "Registry");
        assert_eq!(exe_stem("a.b.exe"), "a.b");
        assert_eq!(exe_stem(".exe"), ".exe");
    }

    fn adapter(if_type: u32, gateway: bool, metric: u32) -> Adapter {
        Adapter {
            if_type,
            up: true,
            alias: format!("{if_type}-{metric}"),
            ipv4: Some([192, 168, 1, 24]),
            gateway,
            metric,
            ..Default::default()
        }
    }

    #[test]
    fn the_default_route_adapter_has_a_gateway_then_the_lowest_metric() {
        let adapters = [
            adapter(IF_TYPE_LOOPBACK, true, 1),
            adapter(IF_TYPE_TUNNEL, true, 1),
            adapter(IF_TYPE_ETHERNET, false, 5),
            adapter(IF_TYPE_WIFI, true, 50),
            adapter(IF_TYPE_ETHERNET, true, 25),
            Adapter {
                up: false,
                ..adapter(IF_TYPE_ETHERNET, true, 0)
            },
            Adapter {
                ipv4: None,
                ..adapter(IF_TYPE_ETHERNET, true, 0)
            },
        ];
        assert_eq!(default_adapter(&adapters), Some(&adapters[4]));
        assert_eq!(default_adapter(&adapters[2..4]), Some(&adapters[3]));
        assert_eq!(default_adapter(&adapters[..2]), None);
        assert_eq!(link_of(IF_TYPE_WIFI), Link::Wifi);
        assert_eq!(link_of(IF_TYPE_ETHERNET), Link::Ethernet);
        assert_eq!(link_of(IF_TYPE_WWAN_PP2), Link::Cellular);
        assert_eq!(link_of(1), Link::Other);
        assert_eq!(ipv4_text([192, 168, 1, 24]), "192.168.1.24");
    }

    #[test]
    fn volumes_keep_local_drives_and_name_unlabelled_ones_like_explorer() {
        let fixed = volume_row('C', DRIVE_FIXED, Some("Windows".into()), Some((100, 25)));
        assert_eq!(
            fixed,
            Some(DiskVolume {
                root: "C:\\".into(),
                label: "Windows".into(),
                total: 100,
                free: 25,
                readable: true,
            })
        );
        let unlabelled = volume_row('D', DRIVE_FIXED, Some(" ".into()), Some((1, 1))).unwrap();
        assert_eq!(unlabelled.label, "Local Disk");
        let silent = volume_row('E', DRIVE_FIXED, None, None).unwrap();
        assert!(!silent.readable);
        assert_eq!(silent.title(), "Local Disk (E:)");
        assert_eq!(
            volume_row('F', DRIVE_REMOVABLE, None, None),
            None,
            "no media"
        );
        assert_eq!(
            volume_row('F', DRIVE_REMOVABLE, None, Some((58, 46)))
                .unwrap()
                .label,
            "USB Drive"
        );
        assert_eq!(volume_row('G', 4, None, Some((1, 1))), None, "a share");
        assert_eq!(
            volume_row('H', 5, None, Some((1, 1))),
            None,
            "an optical drive"
        );
    }

    #[test]
    fn unknown_modules_are_refused() {
        let error = handle(&serde_json::json!({ "module": "bat" })).unwrap_err();
        assert_eq!(error.code, -32602);
    }

    #[test]
    fn live_details_read_on_this_machine() {
        let memory = memory_detail();
        assert!(memory.total > 0 && memory.used <= memory.total);
        assert!(memory.commit_limit >= memory.committed);
        assert!(memory.top.len() <= TOP);
        let first = processor_detail();
        assert!(first.top.len() <= TOP);
        let disks = disk_detail();
        assert!(
            disks.volumes.iter().any(|volume| volume.readable),
            "the system drive is readable"
        );
        let _ = network_detail();
    }

    #[test]
    #[ignore = "prints the live details, for a look by hand"]
    fn print_live_details() {
        let _ = processor_detail();
        std::thread::sleep(Duration::from_millis(1500));
        eprintln!("{:#?}", processor_detail());
        eprintln!("{:#?}", memory_detail());
        eprintln!("{:#?}", network_detail());
        eprintln!("{:#?}", disk_detail());
        eprintln!("{:#?}", crate::audio_control::detail());
    }
}

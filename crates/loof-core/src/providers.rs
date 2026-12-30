//! System providers: each runs on its own thread and publishes on its topic through the
//! [`Publisher`].
//!
//! Batch in **direct Win32** (aligned with "the core does system"): **cpu** + **ram**
//! (`GetSystemTimes` / `GlobalMemoryStatusEx`), **bat** (`GetSystemPowerStatus`) and **net**
//! (`GetIfTable2`, rate by deltas; connection state in [`crate::network`]). Audio (Core Audio COM,
//! event-driven) comes next.
//! The clock stays rendered on the UI side (no IPC for a tick per second). Common contract:
//! snapshot on subscription (handled by the `Publisher`) then deltas along the polls.
//!
//! NB: `sysinfo` was ruled out — its PDF/PDH CPU counter returned 0 on the dev machine
//! (zero load even under stress). Direct Win32 is reliable and dependency-free.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::publisher::Publisher;
use crate::service_supervisor::{ServiceContext, ServiceSupervisor};

/// Starts all the providers.
pub fn register_all(supervisor: &mut ServiceSupervisor, publisher: Arc<Publisher>) {
    let cpu_publisher = publisher.clone();
    supervisor.spawn("provider-cpu-ram", move |context| {
        run_cpu_ram(context, cpu_publisher.clone())
    });
    let battery_publisher = publisher.clone();
    supervisor.spawn("provider-battery", move |context| {
        run_battery(context, battery_publisher.clone())
    });
    let network_publisher = publisher.clone();
    supervisor.spawn("provider-network", move |context| {
        run_network(context, network_publisher.clone())
    });
    let disk_publisher = publisher.clone();
    supervisor.spawn("provider-disk", move |context| {
        run_disk(context, disk_publisher.clone())
    });
    crate::bar_modules::register_all(supervisor, &publisher);
    crate::audio::register(supervisor, publisher);
}

/// Used space on the Windows system drive, polled slowly because capacity changes are not a
/// high-frequency signal. The renderer only receives the bounded percentage.
fn run_disk(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    loop {
        context.heartbeat();
        if let Some(pct) = read_system_disk_load() {
            publisher.publish("disk", json!({ "pct": pct }));
        }
        if !context.wait(Duration::from_secs(15)) {
            return Ok(());
        }
    }
}

fn read_system_disk_load() -> Option<i64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;

    let root = std::env::var("SystemDrive")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(|value| format!("{}\\", value.trim_end_matches(['\\', '/'])))
        .unwrap_or_else(|| "C:\\".to_owned());
    let wide = root
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let (mut available, mut total, mut free) = (0u64, 0u64, 0u64);
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut available),
            Some(&mut total),
            Some(&mut free),
        )
    }
    .ok()?;
    if total == 0 {
        return None;
    }
    Some(((total.saturating_sub(free) as f64 / total as f64 * 100.0).round() as i64).clamp(0, 100))
}

/// CPU (global load %) + RAM (% used), polled every ~1.5 s.
fn run_cpu_ram(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    let mut prev = None;
    let _ = read_cpu_usage(&mut prev);
    while context.wait(Duration::from_millis(1500)) {
        context.heartbeat();
        // Without a subscriber (surfaces asleep under a full screen), nothing is read.
        if !publisher.has_subscribers("cpu") && !publisher.has_subscribers("ram") {
            continue;
        }
        if let Some(pct) = read_cpu_usage(&mut prev) {
            publisher.publish("cpu", json!({ "pct": pct }));
        }
        if let Some(pct) = read_ram_load() {
            publisher.publish("ram", json!({ "pct": pct }));
        }
    }
    Ok(())
}

/// Global CPU load over the interval since the last call. `GetSystemTimes` gives the cumulative
/// idle/kernel/user times; the load is computed by **deltas** (the kernel time **includes** idle
/// on Windows → `busy = (kernel + user) - idle`). First call = 0 (no delta yet).
fn read_cpu_usage(prev: &mut Option<(u64, u64, u64)>) -> Option<i64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;

    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;

    let as_u64 = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    let (i, k, u) = (as_u64(idle), as_u64(kernel), as_u64(user));

    let usage = match *prev {
        Some(previous) => cpu_usage_from_samples(previous, (i, k, u)),
        None => 0,
    };
    *prev = Some((i, k, u));
    Some(usage)
}

fn cpu_usage_from_samples(
    (previous_idle, previous_kernel, previous_user): (u64, u64, u64),
    (idle, kernel, user): (u64, u64, u64),
) -> i64 {
    let idle_delta = idle.saturating_sub(previous_idle);
    let total = kernel
        .saturating_sub(previous_kernel)
        .saturating_add(user.saturating_sub(previous_user));
    if total == 0 {
        return 0;
    }
    let busy = total.saturating_sub(idle_delta);
    ((busy as f64 / total as f64 * 100.0).round() as i64).clamp(0, 100)
}

/// % of physical memory used (`GlobalMemoryStatusEx.dwMemoryLoad`, already in 0–100).
fn read_ram_load() -> Option<i64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(i64::from(status.dwMemoryLoad).clamp(0, 100))
}

/// Battery through `GetSystemPowerStatus`, slow polling (the state hardly moves). Cleanly declares
/// itself **absent** on a machine without a battery (the widget hides) rather than crashing.
fn run_battery(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    loop {
        context.heartbeat();
        publisher.publish("bat", read_battery());
        if !context.wait(Duration::from_secs(5)) {
            return Ok(());
        }
    }
}

fn read_battery() -> Value {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return json!({ "present": null, "pct": null, "ac": null });
    }
    battery_payload(status)
}

fn battery_payload(status: windows::Win32::System::Power::SYSTEM_POWER_STATUS) -> Value {
    const UNKNOWN: u8 = 255;
    const NO_SYSTEM_BATTERY: u8 = 128;

    if status.BatteryFlag != UNKNOWN && status.BatteryFlag & NO_SYSTEM_BATTERY != 0 {
        return json!({ "present": false, "pct": null, "ac": ac_state(status.ACLineStatus) });
    }
    let present = (status.BatteryFlag != UNKNOWN).then_some(true);
    let pct = (status.BatteryLifePercent != UNKNOWN)
        .then_some(i64::from(status.BatteryLifePercent).clamp(0, 100));
    json!({
        "present": present,
        "pct": pct,
        "ac": ac_state(status.ACLineStatus),
    })
}

fn ac_state(value: u8) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Network: up/down rate (bytes/s) through IP Helper (`GetIfTable2`) by polling, and connection
/// state ([`crate::network`]). The rate is computed by **deltas** of the cumulative
/// In/OutOctets counters over the real elapsed time.
fn run_network(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    let mut prev: Option<(u64, u64, Instant)> = None;
    let mut connection = crate::network::Connection::new();
    loof_winsys::watch_trace::name_thread("provider-network");
    while context.wait(Duration::from_millis(1500)) {
        context.heartbeat();
        // The tick is one wake-up; the calls below wake the thread again inside the system
        // (IP Helper, WinRT): their cost shows as CPU here and as wake-ups in the thread census.
        loof_winsys::watch_trace::tick("tick");
        loof_winsys::watch_trace::report_if_due();
        // Without a subscriber, nothing is read; resuming starts again from a fresh measurement
        // rather than from an average over the whole pause.
        if !publisher.has_subscribers(loof_ipc::net::TOPIC) {
            prev = None;
            connection.pause();
            loof_winsys::watch_trace::note("tick without a subscriber");
            continue;
        }
        let Some(NetCounters {
            in_octets: in_oct,
            out_octets: out_oct,
            receive_speed,
            transmit_speed,
            links,
        }) = loof_winsys::watch_trace::measure("read counters", read_net_counters)
        else {
            continue;
        };
        let connectivity =
            loof_winsys::watch_trace::measure("connection state", || connection.poll(&links));
        let now = Instant::now();
        let (down, up) = match prev {
            Some((pi, po, pt)) => {
                let secs = now.duration_since(pt).as_secs_f64().max(0.001);
                let d = (in_oct.saturating_sub(pi) as f64 / secs) as u64;
                let u = (out_oct.saturating_sub(po) as f64 / secs) as u64;
                (d, u)
            }
            None => (0, 0),
        };
        let resumed = prev.is_none();
        prev = Some((in_oct, out_oct, now));
        if resumed {
            continue;
        }
        let pct = network_utilization_pct(down, up, receive_speed, transmit_speed);
        let status = net_status(down, up, pct, !links.hardware.is_empty(), connectivity);
        publisher.publish(
            loof_ipc::net::TOPIC,
            serde_json::to_value(status).unwrap_or(Value::Null),
        );
    }
    Ok(())
}

/// Payload of the `net` topic. Without a connection state (profiles refused), `online` keeps its
/// former meaning, restricted to hardware links.
fn net_status(
    down: u64,
    up: u64,
    pct: i64,
    hardware_up: bool,
    connectivity: Option<crate::network::Connectivity>,
) -> loof_ipc::net::NetStatus {
    use loof_ipc::net::{Access, NetStatus};
    let base = NetStatus {
        down,
        up,
        pct,
        online: hardware_up,
        ..NetStatus::default()
    };
    match connectivity {
        Some(state) => NetStatus {
            online: state.access > Access::None,
            link: Some(state.link),
            access: Some(state.access),
            bars: state.bars,
            name: state.name,
            metered: state.metered,
            vpn: state.vpn,
            airplane: state.airplane,
            ..base
        },
        None => base,
    }
}

/// Percentage of the busiest direction. Rates are in bytes/s and Win32 link speeds in
/// bits/s. A missing speed yields 0 rather than a false saturated level.
fn network_utilization_pct(
    down_bytes_per_second: u64,
    up_bytes_per_second: u64,
    receive_bits_per_second: u64,
    transmit_bits_per_second: u64,
) -> i64 {
    let utilization = |bytes_per_second: u64, link_bits_per_second: u64| {
        if link_bits_per_second == 0 {
            return 0.0;
        }
        bytes_per_second as f64 * 8.0 / link_bits_per_second as f64 * 100.0
    };
    utilization(down_bytes_per_second, receive_bits_per_second)
        .max(utilization(up_bytes_per_second, transmit_bits_per_second))
        .round()
        .clamp(0.0, 100.0) as i64
}

/// Cumulative counters and capacities of the `up` interfaces, and links seen at this poll.
struct NetCounters {
    in_octets: u64,
    out_octets: u64,
    receive_speed: u64,
    transmit_speed: u64,
    links: crate::network::Links,
}

/// Bits of `MIB_IF_ROW2.InterfaceAndOperStatusFlags`: hardware interface, NDIS filter
/// interface (one more row for the same card, with the same counters).
const IF_FLAG_HARDWARE: u8 = 0b01;
const IF_FLAG_FILTER: u8 = 0b10;

/// Totals over the operational non-loopback interfaces, excluding filter interfaces (which would
/// repeat their card's counters), and links: `up` hardware interfaces and VPN.
fn read_net_counters() -> Option<NetCounters> {
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;

    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24; // IANA ifType

    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) }.0 != 0 || table.is_null() {
        return None;
    }

    let t = unsafe { &*table };
    let rows = t.Table.as_ptr(); // flexible array: `NumEntries` rows actually allocated
    let mut counters = NetCounters {
        in_octets: 0,
        out_octets: 0,
        receive_speed: 0,
        transmit_speed: 0,
        links: crate::network::Links::default(),
    };
    for i in 0..t.NumEntries as usize {
        let row = unsafe { &*rows.add(i) };
        let flags = row.InterfaceAndOperStatusFlags._bitfield;
        if row.OperStatus != IfOperStatusUp
            || row.Type == IF_TYPE_SOFTWARE_LOOPBACK
            || flags & IF_FLAG_FILTER != 0
        {
            continue;
        }
        counters.in_octets = counters.in_octets.saturating_add(row.InOctets);
        counters.out_octets = counters.out_octets.saturating_add(row.OutOctets);
        counters.receive_speed = counters.receive_speed.saturating_add(row.ReceiveLinkSpeed);
        counters.transmit_speed = counters
            .transmit_speed
            .saturating_add(row.TransmitLinkSpeed);
        let hardware = flags & IF_FLAG_HARDWARE != 0;
        if hardware {
            counters.links.hardware.push(row.InterfaceGuid.to_u128());
        }
        let description = String::from_utf16_lossy(
            &row.Description[..row
                .Description
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(row.Description.len())],
        );
        counters.links.vpn |= crate::network::looks_like_vpn(row.Type, hardware, &description);
    }
    unsafe { FreeMibTable(table as *const core::ffi::c_void) };
    counters.links.hardware.sort_unstable();
    counters.links.hardware.dedup();
    Some(counters)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Power::SYSTEM_POWER_STATUS;

    #[test]
    fn cpu_usage_is_saturating_and_bounded() {
        assert_eq!(cpu_usage_from_samples((10, 20, 10), (20, 30, 20)), 50);
        assert_eq!(cpu_usage_from_samples((10, 20, 10), (50, 30, 20)), 0);
        assert_eq!(cpu_usage_from_samples((10, 20, 10), (5, 5, 5)), 0);
        assert_eq!(
            cpu_usage_from_samples((0, 0, 0), (0, u64::MAX, u64::MAX)),
            100
        );
    }

    #[test]
    fn network_utilization_uses_the_busiest_direction_and_stays_bounded() {
        assert_eq!(
            network_utilization_pct(12_500_000, 0, 1_000_000_000, 1_000_000_000),
            10
        );
        assert_eq!(
            network_utilization_pct(0, 6_250_000, 1_000_000_000, 100_000_000),
            50
        );
        assert_eq!(network_utilization_pct(u64::MAX, u64::MAX, 1, 1), 100);
        assert_eq!(network_utilization_pct(50, 50, 0, 0), 0);
    }

    #[test]
    fn online_follows_the_connection_and_only_hardware_links_without_it() {
        use crate::network::Connectivity;
        use loof_ipc::net::{Access, Link};

        let unread = net_status(10, 2, 1, false, None);
        assert!(!unread.online);
        assert_eq!((unread.link, unread.access), (None, None));
        assert!(net_status(10, 2, 1, true, None).online);

        let local = Connectivity {
            link: Link::Wifi,
            access: Access::Local,
            bars: Some(3),
            ..Connectivity::default()
        };
        let status = net_status(10, 2, 1, true, Some(local));
        assert!(status.online);
        assert_eq!(status.link, Some(Link::Wifi));
        assert_eq!(status.access, Some(Access::Local));
        assert_eq!(status.bars, Some(3));

        let offline = net_status(0, 0, 0, true, Some(Connectivity::default()));
        assert!(!offline.online);
        assert_eq!(
            serde_json::to_value(offline).unwrap()["link"],
            json!("none")
        );
    }

    #[test]
    fn battery_unknown_sentinels_never_become_percentages() {
        let unknown = SYSTEM_POWER_STATUS {
            ACLineStatus: 255,
            BatteryFlag: 255,
            BatteryLifePercent: 255,
            ..Default::default()
        };
        assert_eq!(
            battery_payload(unknown),
            json!({ "present": null, "pct": null, "ac": null })
        );

        let no_battery = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: 128,
            BatteryLifePercent: 255,
            ..Default::default()
        };
        assert_eq!(
            battery_payload(no_battery),
            json!({ "present": false, "pct": null, "ac": true })
        );

        let charging_unknown_level = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: 8,
            BatteryLifePercent: 255,
            ..Default::default()
        };
        assert_eq!(
            battery_payload(charging_unknown_level),
            json!({ "present": true, "pct": null, "ac": true })
        );
    }

    #[test]
    fn system_disk_load_is_available_and_bounded() {
        let pct = read_system_disk_load().expect("the Windows system drive is readable");
        assert!((0..=100).contains(&pct));
    }
}

//! The performance counters of the GPU Module, read through PDH (`pdh.dll`), with no driver
//! of any vendor:
//!
//! - `\GPU Engine(*)\Utilization Percentage`: one instance per process and per engine of a card
//!   (`pid_4242_luid_0x00000000_0x0000D2E4_phys_0_eng_0_engtype_3D`). The load of a card and the
//!   load of each process come from it.
//! - `\GPU Adapter Memory(*)\Dedicated Usage` and `Shared Usage`: bytes in use, one instance per
//!   card (`luid_0x00000000_0x0000D2E4_phys_0`).
//!
//! The names and the sums are pure and tested; only [`Counters`] touches PDH.

use std::collections::{HashMap, HashSet};

use windows::Win32::System::Performance::{
    PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::{PCWSTR, w};

/// The LUID of a card, which names it in every counter and in the D3DKMT calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Luid {
    pub high: u32,
    pub low: u32,
}

impl Luid {
    /// The identifier the `gpu` topic carries (`00000000_0000d2e4`).
    pub(super) fn id(self) -> String {
        format!("{:08x}_{:08x}", self.high, self.low)
    }
}

/// One engine of one card used by one process, with the share of that engine it took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct EngineSample {
    pub pid: u32,
    pub luid: Luid,
    /// The engine, among those of its card (`phys_0_eng_3`): unique per card, whatever its type.
    pub engine: (u32, u32),
    pub percent: f64,
}

/// A decimal number at the start of `text`, then the `_` that ends it (or the end of the text).
fn number(text: &str) -> Option<(u32, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let value = text.get(..digits)?.parse().ok()?;
    let rest = &text[digits..];
    match rest.strip_prefix('_') {
        Some(rest) => Some((value, rest)),
        None => rest.is_empty().then_some((value, rest)),
    }
}

/// `0x0000D2E4` at the start of `text`, then its `_` or the end.
fn hex(text: &str) -> Option<(u32, &str)> {
    let text = text.strip_prefix("0x")?;
    let digits = text.bytes().take_while(u8::is_ascii_hexdigit).count();
    let value = u32::from_str_radix(text.get(..digits)?, 16).ok()?;
    let rest = &text[digits..];
    match rest.strip_prefix('_') {
        Some(rest) => Some((value, rest)),
        None => rest.is_empty().then_some((value, rest)),
    }
}

/// `luid_0x00000000_0x0000D2E4_` at the start of `text`.
fn luid(text: &str) -> Option<(Luid, &str)> {
    let (high, rest) = hex(text.strip_prefix("luid_")?)?;
    let (low, rest) = hex(rest)?;
    Some((Luid { high, low }, rest))
}

/// An instance of `GPU Engine`: `pid_<pid>_luid_<high>_<low>_phys_<n>_eng_<n>_engtype_<type>`.
pub(super) fn parse_engine(name: &str, percent: f64) -> Option<EngineSample> {
    let (pid, rest) = number(name.strip_prefix("pid_")?)?;
    let (luid, rest) = luid(rest)?;
    let (physical, rest) = number(rest.strip_prefix("phys_")?)?;
    let (engine, rest) = number(rest.strip_prefix("eng_")?)?;
    // The type (`3D`, `Copy`, `VideoDecode`…) is a name; it does not take part in the sums, but a
    // name without one is not an engine.
    if rest.strip_prefix("engtype_")?.is_empty() {
        return None;
    }
    Some(EngineSample {
        pid,
        luid,
        engine: (physical, engine),
        percent,
    })
}

/// An instance of `GPU Adapter Memory`: `luid_<high>_<low>_phys_<n>`.
pub(super) fn parse_memory(name: &str) -> Option<Luid> {
    let (luid, rest) = luid(name)?;
    number(rest.strip_prefix("phys_")?)?;
    Some(luid)
}

/// What the engine counters say at one sample.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Reading {
    /// Load of each real card, 0–100: its busiest engine.
    pub loads: HashMap<Luid, f32>,
    /// Load of each process, 0–100: its busiest engine; the largest ones, largest first.
    pub apps: Vec<(u32, f32)>,
}

/// Processes kept per sample: the Flyout groups them by application and shows three.
const APPS_KEPT: usize = 32;
/// Below this a process uses nothing a person would call a load.
const NOISE: f64 = 0.05;

/// The load of each card of `real` and of each process, from the instances of one sample.
///
/// An engine is busy for the sum of what every process took of it (a process cannot be above its
/// engine), and a card for its busiest engine: Task Manager's GPU column. The 3D engine is the one
/// a game fills; a video decode saturating the card on its own engine is a load too. Summing the
/// engines would claim 200 % of a card whose two engines are half used.
pub(super) fn aggregate(samples: &[EngineSample], real: &HashSet<Luid>) -> Reading {
    let mut engines: HashMap<(Luid, (u32, u32)), f64> = HashMap::new();
    let mut by_process: HashMap<(u32, Luid, (u32, u32)), f64> = HashMap::new();
    for sample in samples {
        if !real.contains(&sample.luid) || !sample.percent.is_finite() || sample.percent < 0. {
            continue;
        }
        *engines.entry((sample.luid, sample.engine)).or_default() += sample.percent;
        *by_process
            .entry((sample.pid, sample.luid, sample.engine))
            .or_default() += sample.percent;
    }
    let mut loads: HashMap<Luid, f32> = real.iter().map(|luid| (*luid, 0.)).collect();
    for ((luid, _), total) in engines {
        let load = loads.entry(luid).or_default();
        *load = load.max(total.min(100.) as f32);
    }
    let mut processes: HashMap<u32, f64> = HashMap::new();
    for ((pid, _, _), percent) in by_process {
        let load = processes.entry(pid).or_default();
        *load = load.max(percent.min(100.));
    }
    let mut apps: Vec<(u32, f32)> = processes
        .into_iter()
        .filter(|(_, load)| *load > NOISE)
        .map(|(pid, load)| (pid, load as f32))
        .collect();
    // The pid breaks a tie so that the order does not depend on the hash map.
    apps.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    apps.truncate(APPS_KEPT);
    Reading { loads, apps }
}

/// The three counters of the Module, in one PDH query. It lives on the provider's thread only (a
/// PDH handle is not made to be shared) and exists only while a Bar declares the Module.
pub(super) struct Counters {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    dedicated: PDH_HCOUNTER,
    shared: PDH_HCOUNTER,
}

impl Counters {
    /// Opens the query; `None` when Windows has no GPU counters (a machine without a WDDM 2.x
    /// graphics driver, a virtual machine): the Module then draws nothing.
    pub(super) fn open() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: a null data source is the live system; `query` is writable.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let add = |path: PCWSTR| {
            let mut counter = PDH_HCOUNTER::default();
            // SAFETY: `query` is open, `path` is a NUL-terminated literal, `counter` is writable.
            (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) } == 0).then_some(counter)
        };
        let counters = (|| {
            Some(Self {
                query,
                engines: add(w!("\\GPU Engine(*)\\Utilization Percentage"))?,
                dedicated: add(w!("\\GPU Adapter Memory(*)\\Dedicated Usage"))?,
                shared: add(w!("\\GPU Adapter Memory(*)\\Shared Usage"))?,
            })
        })();
        if counters.is_none() {
            // SAFETY: the query was opened above and is closed once.
            unsafe { PdhCloseQuery(query) };
        }
        counters
    }

    /// Takes a sample of every counter. A rate needs two samples: the first one reads nothing.
    pub(super) fn collect(&self) -> bool {
        // SAFETY: the query is open.
        unsafe { PdhCollectQueryData(self.query) == 0 }
    }

    /// Every instance of `GPU Engine` with its load since the previous sample.
    pub(super) fn engines(&self) -> Vec<EngineSample> {
        formatted(self.engines, PDH_FMT(PDH_FMT_DOUBLE.0 | NOCAP100))
            .into_iter()
            .filter_map(|(name, value)| parse_engine(&name, value.double()))
            .collect()
    }

    /// Dedicated video memory in use, in bytes, by card.
    pub(super) fn dedicated(&self) -> HashMap<Luid, u64> {
        memory(self.dedicated)
    }

    /// Shared system memory in use by the cards, in bytes, by card.
    pub(super) fn shared(&self) -> HashMap<Luid, u64> {
        memory(self.shared)
    }
}

impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: the query is closed once; this closes its counters with it.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// `PDH_FMT_NOCAP100`: a value above 100 stays above 100. A process may sum several instances of
/// one engine, and capping each one first would hide it.
const NOCAP100: u32 = 0x0000_8000;

fn memory(counter: PDH_HCOUNTER) -> HashMap<Luid, u64> {
    formatted(counter, PDH_FMT_LARGE)
        .into_iter()
        .filter_map(|(name, value)| Some((parse_memory(&name)?, value.large())))
        .collect()
}

/// A formatted value of PDH, whichever format was asked.
#[derive(Clone, Copy)]
struct Value {
    status: u32,
    double: f64,
    large: i64,
}

impl Value {
    /// The value, or `0` for an instance PDH could not compute yet (the first sample).
    fn double(self) -> f64 {
        if self.valid() { self.double } else { 0. }
    }

    fn large(self) -> u64 {
        if self.valid() {
            u64::try_from(self.large).unwrap_or(0)
        } else {
            0
        }
    }

    /// `PDH_CSTATUS_VALID_DATA` or `PDH_CSTATUS_NEW_DATA`.
    fn valid(self) -> bool {
        self.status == 0 || self.status == 1
    }
}

/// Every instance of a wildcard counter with its formatted value. PDH sizes the buffer on a first
/// call that answers `PDH_MORE_DATA`; the second call fills it. The instances come and go with the
/// processes, so the size is asked at every sample.
fn formatted(counter: PDH_HCOUNTER, format: PDH_FMT) -> Vec<(String, Value)> {
    let (mut size, mut count) = (0u32, 0u32);
    // SAFETY: a null buffer with a zero size only asks for the size.
    let status =
        unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, None) };
    if status != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    // Eight bytes per unit keep the items (which hold a pointer and an f64) aligned.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    // SAFETY: `buffer` holds `size` writable bytes, aligned for the items.
    let status = unsafe {
        PdhGetFormattedCounterArrayW(counter, format, &mut size, &mut count, Some(items))
    };
    if status != 0 {
        return Vec::new();
    }
    // SAFETY: on success `items` points at `count` initialised items inside `buffer`, whose names
    // point inside it too; `buffer` outlives this loop.
    let items = unsafe { std::slice::from_raw_parts(items, count as usize) };
    items
        .iter()
        .filter_map(|item| {
            let name = unsafe { item.szName.to_string() }.ok()?;
            // SAFETY: both members are plain 8-byte numbers of a union that PDH filled whole.
            let (double, large) = unsafe {
                (
                    item.FmtValue.Anonymous.doubleValue,
                    item.FmtValue.Anonymous.largeValue,
                )
            };
            Some((
                name,
                Value {
                    status: item.FmtValue.CStatus,
                    double,
                    large,
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const D3: Luid = Luid {
        high: 0,
        low: 0xd2e4,
    };
    const IGPU: Luid = Luid {
        high: 0,
        low: 0x1111,
    };

    fn engine(pid: u32, luid: Luid, engine: u32, percent: f64) -> EngineSample {
        EngineSample {
            pid,
            luid,
            engine: (0, engine),
            percent,
        }
    }

    #[test]
    fn an_engine_instance_is_read_whatever_the_type() {
        let sample = parse_engine(
            "pid_4242_luid_0x00000000_0x0000D2E4_phys_0_eng_3_engtype_VideoDecode",
            12.5,
        )
        .unwrap();
        assert_eq!(sample, engine(4242, D3, 3, 12.5));
        // A type with underscores or spaces is still a type.
        assert!(
            parse_engine(
                "pid_1_luid_0x00000001_0x00000002_phys_0_eng_10_engtype_Compute_1",
                0.
            )
            .is_some()
        );
        assert!(
            parse_engine(
                "pid_1_luid_0x00000001_0x00000002_phys_1_eng_0_engtype_High Priority 3D",
                0.
            )
            .is_some()
        );
    }

    #[test]
    fn what_is_not_an_engine_instance_is_refused() {
        for name in [
            "",
            "_Total",
            "pid_x_luid_0x00000000_0x0000D2E4_phys_0_eng_0_engtype_3D",
            "pid_1_luid_0x00000000_phys_0_eng_0_engtype_3D",
            "pid_1_luid_0x00000000_0x0000D2E4_phys_0_eng_0",
            "pid_1_luid_0x00000000_0x0000D2E4_phys_0_eng_0_engtype_",
            "pid_1_luid_0xZZ_0x0000D2E4_phys_0_eng_0_engtype_3D",
            "luid_0x00000000_0x0000D2E4_phys_0",
        ] {
            assert_eq!(parse_engine(name, 1.), None, "{name:?}");
        }
    }

    #[test]
    fn a_memory_instance_names_its_card() {
        assert_eq!(parse_memory("luid_0x00000000_0x0000D2E4_phys_0"), Some(D3));
        assert_eq!(parse_memory("luid_0x00000000_0x0000d2e4_phys_12"), Some(D3));
        for name in [
            "",
            "luid_0x00000000_0x0000D2E4",
            "luid_0x00000000_0x0000D2E4_phys_",
            "pid_1_luid_0x00000000_0x0000D2E4_phys_0",
        ] {
            assert_eq!(parse_memory(name), None, "{name:?}");
        }
        assert_eq!(D3.id(), "00000000_0000d2e4");
    }

    #[test]
    fn a_card_is_as_loaded_as_its_busiest_engine() {
        let real = HashSet::from([D3]);
        let samples = [
            // Two processes on the 3D engine: 30 + 25 = 55.
            engine(1, D3, 0, 30.),
            engine(2, D3, 0, 25.),
            // A copy engine at 40: lower than the 3D engine.
            engine(1, D3, 1, 40.),
        ];
        let reading = aggregate(&samples, &real);
        assert_eq!(reading.loads[&D3], 55.);
    }

    #[test]
    fn an_engine_never_counts_above_one_hundred() {
        let real = HashSet::from([D3]);
        let samples = [engine(1, D3, 0, 80.), engine(2, D3, 0, 70.)];
        assert_eq!(aggregate(&samples, &real).loads[&D3], 100.);
    }

    #[test]
    fn a_card_without_a_busy_engine_is_idle_not_absent() {
        let real = HashSet::from([D3, IGPU]);
        let reading = aggregate(&[engine(1, D3, 0, 10.)], &real);
        assert_eq!(reading.loads[&IGPU], 0.);
        assert_eq!(reading.loads.len(), 2);
    }

    #[test]
    fn a_card_that_is_not_real_is_ignored() {
        let indirect = Luid { high: 0, low: 9 };
        let real = HashSet::from([D3]);
        let samples = [engine(1, indirect, 0, 90.), engine(2, D3, 0, 10.)];
        let reading = aggregate(&samples, &real);
        assert!(!reading.loads.contains_key(&indirect));
        assert_eq!(reading.apps, [(2, 10.)]);
    }

    #[test]
    fn a_process_is_its_busiest_engine_and_the_list_is_largest_first() {
        let real = HashSet::from([D3]);
        let samples = [
            engine(7, D3, 0, 5.),
            engine(7, D3, 1, 20.),
            engine(3, D3, 0, 20.),
            engine(9, D3, 2, 0.01),
            engine(4, D3, 0, 41.),
        ];
        let reading = aggregate(&samples, &real);
        // A tie goes to the lower pid; the noise is not listed.
        assert_eq!(reading.apps, [(4, 41.), (3, 20.), (7, 20.)]);
    }

    #[test]
    fn the_list_of_processes_is_bounded() {
        let real = HashSet::from([D3]);
        let samples: Vec<_> = (1..=100)
            .map(|pid| engine(pid, D3, pid, f64::from(pid) / 10.))
            .collect();
        let reading = aggregate(&samples, &real);
        assert_eq!(reading.apps.len(), APPS_KEPT);
        assert_eq!(reading.apps[0].0, 100);
    }

    #[test]
    fn a_value_that_is_not_a_number_counts_for_nothing() {
        let real = HashSet::from([D3]);
        let samples = [engine(1, D3, 0, f64::NAN), engine(2, D3, 0, -3.)];
        let reading = aggregate(&samples, &real);
        assert_eq!(reading.loads[&D3], 0.);
        assert!(reading.apps.is_empty());
    }
}

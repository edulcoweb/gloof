//! The graphics cards of this machine and what only the graphics kernel interface (D3DKMT,
//! `gdi32.dll`) tells about them: their kind, their name, the size of their memory and, when the
//! driver reports it, their temperature. No vendor library (NVML, ADLX) and no kernel driver of a
//! third party: `KMTQAITYPE_ADAPTERPERFDATA` (WDDM 2.4) is the one source of the temperature, the
//! call Task Manager makes.

use std::collections::HashMap;

use loof_ipc::gpu::GpuAdapter;
use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_ADAPTERINFO, D3DKMT_ADAPTERREGISTRYINFO, D3DKMT_ADAPTERTYPE,
    D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_QUERYADAPTERINFO, D3DKMT_SEGMENTSIZEINFO,
    D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo, KMTQAITYPE_ADAPTERPERFDATA,
    KMTQAITYPE_ADAPTERREGISTRYINFO, KMTQAITYPE_ADAPTERTYPE, KMTQAITYPE_GETSEGMENTSIZE,
    KMTQUERYADAPTERINFOTYPE,
};

use super::counters::Luid;

// The bits of `D3DKMT_ADAPTERTYPE`, in the order of the header.
const RENDER_SUPPORTED: u32 = 1 << 0;
const SOFTWARE_DEVICE: u32 = 1 << 2;
const HYBRID_DISCRETE: u32 = 1 << 4;
const HYBRID_INTEGRATED: u32 = 1 << 5;
const INDIRECT_DISPLAY_DEVICE: u32 = 1 << 6;
const COMPUTE_ONLY: u32 = 1 << 11;

/// Below this much dedicated memory a card is an integrated one (they reserve 64 MB to 512 MB and
/// share the system memory) unless Windows says otherwise.
const DISCRETE_MEMORY: u64 = 1 << 30;

/// Whether the adapter of type `bits` is a real graphics card: it renders, and it is neither
/// - a software device (Microsoft Basic Render Driver, WARP),
/// - an indirect display device (a DisplayLink dock or any other USB display: it draws nothing of
///   its own and the cards that feed it are already counted), nor
/// - a compute-only device (an NPU), which has no graphics engine to be loaded.
pub(super) fn is_real_gpu(bits: u32) -> bool {
    bits & RENDER_SUPPORTED != 0
        && bits & (SOFTWARE_DEVICE | INDIRECT_DISPLAY_DEVICE | COMPUTE_ONLY) == 0
}

/// Whether a card is a discrete one: Windows says so on a hybrid machine (`HybridDiscrete`,
/// `HybridIntegrated`), otherwise it is the card with memory of its own.
pub(super) fn is_discrete(bits: u32, dedicated: u64) -> bool {
    if bits & HYBRID_DISCRETE != 0 {
        return true;
    }
    if bits & HYBRID_INTEGRATED != 0 {
        return false;
    }
    dedicated >= DISCRETE_MEMORY
}

/// A card that the driver may power down when nothing uses it (the discrete GPU of a hybrid
/// laptop). Asking its driver for anything wakes it up, so its temperature is only read while the
/// card is already working: sampling must never be the reason it is on.
pub(super) fn may_sleep(bits: u32) -> bool {
    bits & HYBRID_DISCRETE != 0
}

/// One real card, with the handle of the graphics kernel interface it is queried through.
pub(super) struct Card {
    handle: u32,
    pub luid: Luid,
    pub name: String,
    pub discrete: bool,
    pub may_sleep: bool,
    /// Bytes of memory of its own, and of system memory it may use.
    pub dedicated: u64,
    pub shared: u64,
}

impl Card {
    /// The temperature in degrees Celsius, whole; `None` when the driver does not report one.
    pub(super) fn temperature(&self) -> Option<f32> {
        let mut data = D3DKMT_ADAPTER_PERFDATA::default();
        query(self.handle, KMTQAITYPE_ADAPTERPERFDATA, &mut data)
            .then(|| temperature_of(data.Temperature))
            .flatten()
    }
}

/// The temperature of the kernel interface, in tenths of a degree, as whole degrees; `None` for a
/// value that is not one (zero is how a driver says it has no sensor).
fn temperature_of(tenths: u32) -> Option<f32> {
    (1..=1500)
        .contains(&tenths)
        .then(|| (tenths as f32 / 10.).round())
}

/// The real cards of this machine. Their handles stay open until the set is dropped.
pub(super) struct Cards(Vec<Card>);

impl Cards {
    /// Enumerates the adapters and keeps the real graphics cards, the discrete ones first (the
    /// largest memory first), then the integrated ones. Empty when the interface is unavailable.
    pub(super) fn open() -> Self {
        let mut found = Vec::new();
        for adapter in enumerate() {
            let handle = adapter.hAdapter;
            let mut kind = D3DKMT_ADAPTERTYPE::default();
            let bits = if query(handle, KMTQAITYPE_ADAPTERTYPE, &mut kind) {
                // SAFETY: the union is plain bits, and the call filled all of them.
                unsafe { kind.Anonymous.Value }
            } else {
                0
            };
            if !is_real_gpu(bits) {
                close(handle);
                continue;
            }
            let mut sizes = D3DKMT_SEGMENTSIZEINFO::default();
            query(handle, KMTQAITYPE_GETSEGMENTSIZE, &mut sizes);
            let mut registry = D3DKMT_ADAPTERREGISTRYINFO::default();
            let name = if query(handle, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut registry) {
                text(&registry.AdapterString)
            } else {
                String::new()
            };
            found.push(Card {
                handle,
                luid: Luid {
                    high: adapter.AdapterLuid.HighPart as u32,
                    low: adapter.AdapterLuid.LowPart,
                },
                name: if name.is_empty() {
                    "Graphics adapter".to_owned()
                } else {
                    name
                },
                discrete: is_discrete(bits, sizes.DedicatedVideoMemorySize),
                may_sleep: may_sleep(bits),
                dedicated: sizes.DedicatedVideoMemorySize,
                shared: sizes.SharedSystemMemorySize,
            });
        }
        found.sort_by(|a, b| {
            b.discrete
                .cmp(&a.discrete)
                .then(b.dedicated.cmp(&a.dedicated))
                .then_with(|| a.name.cmp(&b.name))
        });
        Self(found)
    }

    pub(super) fn cards(&self) -> &[Card] {
        &self.0
    }
}

impl Drop for Cards {
    fn drop(&mut self) {
        for card in &self.0 {
            close(card.handle);
        }
    }
}

/// Every adapter the interface lists, real or not, with its type bits, its name and its memory:
/// what the spike prints to show why a card was kept or left out.
#[cfg(test)]
pub(super) fn describe_all() -> Vec<String> {
    enumerate()
        .into_iter()
        .map(|adapter| {
            let handle = adapter.hAdapter;
            let mut kind = D3DKMT_ADAPTERTYPE::default();
            let answered = query(handle, KMTQAITYPE_ADAPTERTYPE, &mut kind);
            // SAFETY: the union is plain bits.
            let bits = unsafe { kind.Anonymous.Value };
            let mut registry = D3DKMT_ADAPTERREGISTRYINFO::default();
            query(handle, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut registry);
            let mut sizes = D3DKMT_SEGMENTSIZEINFO::default();
            query(handle, KMTQAITYPE_GETSEGMENTSIZE, &mut sizes);
            let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
            let perf_ok = query(handle, KMTQAITYPE_ADAPTERPERFDATA, &mut perf);
            let line = format!(
                "{:?} luid={:08x}_{:08x} type_answered={answered} bits={bits:#06x} real={} render={} display={} software={} hybrid_discrete={} hybrid_integrated={} indirect={} paravirt={} compute_only={} dedicated={} MiB shared={} MiB perfdata_ok={perf_ok} temperature_raw={} fan_rpm={} power={}",
                text(&registry.AdapterString),
                adapter.AdapterLuid.HighPart as u32,
                adapter.AdapterLuid.LowPart,
                is_real_gpu(bits),
                bits & RENDER_SUPPORTED != 0,
                bits & (1 << 1) != 0,
                bits & SOFTWARE_DEVICE != 0,
                bits & HYBRID_DISCRETE != 0,
                bits & HYBRID_INTEGRATED != 0,
                bits & INDIRECT_DISPLAY_DEVICE != 0,
                bits & (1 << 7) != 0,
                bits & COMPUTE_ONLY != 0,
                sizes.DedicatedVideoMemorySize >> 20,
                sizes.SharedSystemMemorySize >> 20,
                perf.Temperature,
                perf.FanRPM,
                perf.Power,
            );
            close(handle);
            line
        })
        .collect()
}

/// The adapters of the machine, with an open handle each.
fn enumerate() -> Vec<D3DKMT_ADAPTERINFO> {
    let mut request = D3DKMT_ENUMADAPTERS2::default();
    // SAFETY: a null array only asks for the number of adapters.
    if unsafe { D3DKMTEnumAdapters2(&mut request) }.is_err() || request.NumAdapters == 0 {
        return Vec::new();
    }
    // An adapter may appear between the two calls: the loop asks again with room for it.
    for _ in 0..3 {
        let mut adapters = vec![D3DKMT_ADAPTERINFO::default(); request.NumAdapters as usize];
        request.pAdapters = adapters.as_mut_ptr();
        // SAFETY: `pAdapters` points at `NumAdapters` writable entries.
        let status = unsafe { D3DKMTEnumAdapters2(&mut request) };
        if status.is_ok() {
            adapters.truncate(request.NumAdapters as usize);
            return adapters;
        }
        request.pAdapters = std::ptr::null_mut();
        // SAFETY: as above, asking for the count again.
        if unsafe { D3DKMTEnumAdapters2(&mut request) }.is_err() {
            break;
        }
    }
    Vec::new()
}

fn close(handle: u32) {
    let request = D3DKMT_CLOSEADAPTER { hAdapter: handle };
    // SAFETY: `handle` was returned by the enumeration and is closed once.
    let _ = unsafe { D3DKMTCloseAdapter(&request) };
}

/// Asks the interface for `kind` of adapter `handle`, into `data`; whether it answered.
fn query<T>(handle: u32, kind: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
    let mut request = D3DKMT_QUERYADAPTERINFO {
        hAdapter: handle,
        Type: kind,
        pPrivateDriverData: std::ptr::from_mut(data).cast(),
        PrivateDriverDataSize: std::mem::size_of::<T>() as u32,
    };
    // SAFETY: the buffer is `data`, and the size says so.
    unsafe { D3DKMTQueryAdapterInfo(&mut request) }.is_ok()
}

/// A NUL-terminated UTF-16 buffer as text.
fn text(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end]).trim().to_owned()
}

/// What `build` needs of a card: the figures of the sample, by card.
pub(super) struct Figures<'a> {
    pub loads: &'a HashMap<Luid, f32>,
    pub dedicated: &'a HashMap<Luid, u64>,
    pub shared: &'a HashMap<Luid, u64>,
    pub temperatures: &'a HashMap<Luid, f32>,
}

/// The `gpu` topic's adapters from the cards and one sample, in the order of `cards`.
pub(super) fn build(cards: &[Card], figures: &Figures) -> Vec<GpuAdapter> {
    cards
        .iter()
        .map(|card| {
            let (used, total) = if card.discrete {
                (figures.dedicated.get(&card.luid), card.dedicated)
            } else {
                (figures.shared.get(&card.luid), card.shared)
            };
            GpuAdapter {
                id: card.luid.id(),
                name: card.name.clone(),
                discrete: card.discrete,
                load: figures
                    .loads
                    .get(&card.luid)
                    .copied()
                    .unwrap_or(0.)
                    .round()
                    .clamp(0., 100.),
                memory_used: quantized(used.copied().unwrap_or(0)),
                memory_total: total,
                temperature: figures.temperatures.get(&card.luid).copied(),
            }
        })
        .collect()
}

/// Memory counted by 16 MiB: the page a driver gives back and takes at every frame is not a
/// change, and an idle machine republishes nothing.
fn quantized(bytes: u64) -> u64 {
    const STEP: u64 = 16 << 20;
    bytes - bytes % STEP
}

#[cfg(test)]
mod tests {
    use super::*;

    const RENDER: u32 = RENDER_SUPPORTED | 1 << 1;

    #[test]
    fn only_a_card_that_renders_for_itself_is_a_gpu() {
        assert!(is_real_gpu(RENDER));
        // A DisplayLink dock draws through the real cards, and an NPU has no graphics engine.
        assert!(!is_real_gpu(1 << 1 | INDIRECT_DISPLAY_DEVICE));
        assert!(!is_real_gpu(RENDER | INDIRECT_DISPLAY_DEVICE));
        assert!(!is_real_gpu(RENDER | SOFTWARE_DEVICE));
        assert!(!is_real_gpu(RENDER | COMPUTE_ONLY));
        // Display only (a remote display adapter), nothing to render with.
        assert!(!is_real_gpu(1 << 1));
        assert!(!is_real_gpu(0));
        // A virtual GPU of a virtual machine renders.
        assert!(is_real_gpu(RENDER | 1 << 7));
    }

    #[test]
    fn windows_says_which_card_is_discrete_else_the_memory_does() {
        assert!(is_discrete(RENDER | HYBRID_DISCRETE, 0));
        assert!(!is_discrete(RENDER | HYBRID_INTEGRATED, 16 << 30));
        assert!(is_discrete(RENDER, 16 << 30));
        assert!(!is_discrete(RENDER, 512 << 20));
        assert!(may_sleep(RENDER | HYBRID_DISCRETE));
        assert!(!may_sleep(RENDER));
    }

    #[test]
    fn the_temperature_comes_in_tenths_and_zero_means_none() {
        assert_eq!(temperature_of(0), None);
        assert_eq!(temperature_of(624), Some(62.));
        assert_eq!(temperature_of(625), Some(63.));
        assert_eq!(temperature_of(u32::MAX), None);
    }

    #[test]
    fn a_name_stops_at_its_terminator() {
        let mut units = [0u16; 8];
        for (unit, letter) in units.iter_mut().zip("RX 9070 ".encode_utf16()) {
            *unit = letter;
        }
        units[6] = 0;
        assert_eq!(text(&units), "RX 907");
        assert_eq!(text(&[]), "");
    }

    fn card(low: u32, name: &str, discrete: bool, dedicated: u64, shared: u64) -> Card {
        Card {
            handle: 0,
            luid: Luid { high: 0, low },
            name: name.into(),
            discrete,
            may_sleep: false,
            dedicated,
            shared,
        }
    }

    #[test]
    fn a_discrete_card_reports_its_own_memory_and_an_integrated_one_the_shared() {
        let cards = [
            card(1, "Radeon", true, 16 << 30, 32 << 30),
            card(2, "Arc", false, 128 << 20, 8 << 30),
        ];
        let loads = HashMap::from([(cards[0].luid, 36.6), (cards[1].luid, 4.2)]);
        let dedicated = HashMap::from([(cards[0].luid, (3 << 30) + 5), (cards[1].luid, 1 << 20)]);
        let shared = HashMap::from([(cards[1].luid, 600 << 20)]);
        let temperatures = HashMap::from([(cards[0].luid, 62.)]);
        let adapters = build(
            &cards,
            &Figures {
                loads: &loads,
                dedicated: &dedicated,
                shared: &shared,
                temperatures: &temperatures,
            },
        );
        assert_eq!(adapters[0].load, 37.);
        assert_eq!(adapters[0].memory_used, 3 << 30, "counted by 16 MiB");
        assert_eq!(adapters[0].memory_total, 16 << 30);
        assert_eq!(adapters[0].temperature, Some(62.));
        assert_eq!(adapters[0].id, "00000000_00000001");
        assert_eq!(adapters[1].load, 4.);
        assert_eq!(adapters[1].memory_used, 592 << 20);
        assert_eq!(adapters[1].memory_total, 8 << 30);
        assert_eq!(adapters[1].temperature, None);
    }

    #[test]
    fn a_card_the_counters_do_not_list_is_idle_with_no_memory_in_use() {
        let cards = [card(1, "Radeon", true, 16 << 30, 0)];
        let empty = HashMap::new();
        let adapters = build(
            &cards,
            &Figures {
                loads: &empty,
                dedicated: &empty_u64(),
                shared: &empty_u64(),
                temperatures: &empty,
            },
        );
        assert_eq!(adapters[0].load, 0.);
        assert_eq!(adapters[0].memory_used, 0);
    }

    fn empty_u64() -> HashMap<Luid, u64> {
        HashMap::new()
    }
}

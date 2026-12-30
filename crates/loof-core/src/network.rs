//! Connection state of the `net` topic: the kind of link, what it reaches, the Wi-Fi
//! signal, the name, cost, VPN and airplane mode — what the Windows network icon says, which never
//! reaches our systray (Explorer draws it).
//!
//! Sources (mockup):
//! - `Windows.Networking.Connectivity` (WinRT): `GetNetworkConnectivityLevel` (including the
//!   captive portal, `ConstrainedInternetAccess`, which `INetworkListManager::GetConnectivity`
//!   does not tell), `GetSignalBars` (the bars Windows draws, outside the APIs gated by location
//!   consent), the adapter type, `GetConnectionCost` and `ProfileName`. One API for all of it.
//! - `NetworkStatusChanged` marks the state stale; it is read again at the provider's existing
//!   1.5 s tick (no new timer). A change of the set of hardware links seen by `GetIfTable2` does
//!   the same, and a slow refresh every 30 s covers a missed event. Only the signal bars are read
//!   at every tick, and only on a wireless link.
//! - Never `WlanQueryInterface` nor `GetConnectedSsid`: since Windows 11 24H2 they need precise
//!   location consent and their first call raises a system prompt. The name is the profile name;
//!   if Windows gives none, the Bar says "Wi-Fi".
//!
//! Virtual adapters (Hyper-V, WSL, VPN) are `IfOperStatusUp` with the cable unplugged, which kept
//! `online` true: only an up *hardware* interface (`HardwareInterface` of `MIB_IF_ROW2`) now counts
//! as a link, and a profile on a hardware adapter wins over a virtual one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use loof_ipc::net::{Access, Link};
use windows::Networking::Connectivity::{
    ConnectionProfile, NetworkConnectivityLevel, NetworkCostType, NetworkInformation,
    NetworkStatusChangedEventHandler,
};

/// Ticks of the provider (1.5 s) between two refreshes without any event: 30 s.
const REFRESH_TICKS: u32 = 20;

/// What `GetIfTable2` tells about links at one poll.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Links {
    /// GUIDs of the up hardware interfaces (not loopback, not a filter, not virtual), sorted.
    pub hardware: Vec<u128>,
    /// A VPN interface is up ([`looks_like_vpn`]).
    pub vpn: bool,
}

/// VPN heuristic (no public desktop API says "a recognised VPN is on"): a non-hardware interface
/// that is up and is either a PPP link (23, the RAS VPN connections of Windows) or a proprietary
/// virtual one (53, Wintun: WireGuard, Tailscale), or whose description names a known VPN driver
/// (TAP-Windows for OpenVPN, AnyConnect, GlobalProtect's PANGP…). The WAN Miniports of Windows
/// are not tunnels. False positives remain possible (a PPPoE link, an always-on mesh VPN); the
/// Bar only says it in the tooltip.
pub fn looks_like_vpn(if_type: u32, hardware: bool, description: &str) -> bool {
    const PPP: u32 = 23;
    const PROP_VIRTUAL: u32 = 53;
    const DRIVERS: [&str; 8] = [
        "vpn",
        "tap-windows",
        "wintun",
        "wireguard",
        "openvpn",
        "anyconnect",
        "pangp",
        "tailscale",
    ];
    let description = description.to_ascii_lowercase();
    if hardware || description.starts_with("wan miniport") {
        return false;
    }
    matches!(if_type, PPP | PROP_VIRTUAL) || DRIVERS.iter().any(|word| description.contains(word))
}

/// A connection profile reduced to what the choice needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// GUID of its network adapter, when Windows gives one.
    pub adapter: Option<u128>,
    pub link: Link,
    pub access: Access,
    /// The profile Windows names for the internet connection.
    pub internet: bool,
}

/// The kind of link of an IANA interface type: 6 Ethernet, 71 Wi-Fi, 243/244 cellular.
pub fn link_of(iana_type: u32, wlan: bool, wwan: bool) -> Link {
    match (wlan, wwan, iana_type) {
        (true, _, _) | (_, _, 71) => Link::Wifi,
        (_, true, _) | (_, _, 243 | 244) => Link::Cellular,
        (_, _, 6) => Link::Ethernet,
        _ => Link::Other,
    }
}

/// The profile the Bar describes, among those with at least local access: one on an up hardware
/// adapter first (a Hyper-V or WSL switch never hides the real link), then the best access, then
/// the internet profile, then Ethernet before Wi-Fi before cellular (Windows' own preference).
pub fn choose(candidates: &[Candidate], links: &Links) -> Option<usize> {
    let rank = |candidate: &Candidate| {
        let hardware = candidate
            .adapter
            .is_some_and(|adapter| links.hardware.contains(&adapter));
        let kind = match candidate.link {
            Link::Ethernet => 3,
            Link::Wifi => 2,
            Link::Cellular => 1,
            Link::Other | Link::None => 0,
        };
        (hardware, candidate.access, candidate.internet, kind)
    };
    candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.access > Access::None)
        .max_by_key(|(index, candidate)| (rank(candidate), std::cmp::Reverse(*index)))
        .map(|(index, _)| index)
}

/// Link and access published: nothing without an up hardware interface, whatever a virtual
/// adapter's profile says (the cable-unplugged bug), else the chosen profile.
pub fn resolve(chosen: Option<&Candidate>, links: &Links) -> (Link, Access) {
    match chosen {
        Some(candidate) if !links.hardware.is_empty() => (candidate.link, candidate.access),
        _ => (Link::None, Access::None),
    }
}

/// Signal bars shown: a new level only after two concordant readings (3 s at the tick), so the
/// glyph never flickers between two arcs; the first reading and a lost signal apply at once.
#[derive(Clone, Copy, Debug, Default)]
pub struct SignalFilter {
    shown: Option<u8>,
    pending: Option<u8>,
}

impl SignalFilter {
    pub fn observe(&mut self, bars: Option<u8>) -> Option<u8> {
        match (self.shown, bars) {
            (_, None) => *self = Self::default(),
            (None, Some(bars)) => {
                self.shown = Some(bars);
                self.pending = None;
            }
            (Some(shown), Some(bars)) if shown == bars => self.pending = None,
            (Some(_), Some(bars)) if self.pending == Some(bars) => {
                self.shown = Some(bars);
                self.pending = None;
            }
            (Some(_), Some(bars)) => self.pending = Some(bars),
        }
        self.shown
    }
}

/// Connection state published on the `net` topic beside the throughput.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connectivity {
    pub link: Link,
    pub access: Access,
    pub bars: Option<u8>,
    pub name: Option<String>,
    pub metered: bool,
    pub vpn: bool,
    pub airplane: bool,
}

/// Reader of the connection state, owned by the network provider's thread.
pub struct Connection {
    stale: Arc<AtomicBool>,
    /// `NetworkStatusChanged` token, removed on drop.
    token: Option<i64>,
    /// The chosen profile, kept to read its signal bars at each tick.
    profile: Option<ConnectionProfile>,
    state: Option<Connectivity>,
    links: Option<Links>,
    signal: SignalFilter,
    ticks: u32,
}

impl Connection {
    pub fn new() -> Self {
        let stale = Arc::new(AtomicBool::new(true));
        let flag = stale.clone();
        let handler = NetworkStatusChangedEventHandler::new(move |_| {
            flag.store(true, Ordering::Release);
            Ok(())
        });
        let token = NetworkInformation::NetworkStatusChanged(&handler)
            .inspect_err(|error| {
                eprintln!("[loof-core] network status events unavailable ({error}); polling")
            })
            .ok();
        Self {
            stale,
            token,
            profile: None,
            state: None,
            links: None,
            signal: SignalFilter::default(),
            ticks: 0,
        }
    }

    /// Without subscribers nothing is read; the next poll reads everything again.
    pub fn pause(&mut self) {
        self.stale.store(true, Ordering::Release);
    }

    /// State at this tick: read again on an event, a change of hardware links or the slow
    /// refresh; otherwise only the signal bars of a wireless link. `None` when Windows refuses the
    /// connection profiles: the Bar then keeps today's static glyph.
    pub fn poll(&mut self, links: &Links) -> Option<Connectivity> {
        self.ticks = self.ticks.wrapping_add(1);
        let changed = self.links.as_ref() != Some(links);
        if self.stale.swap(false, Ordering::AcqRel)
            || changed
            || self.ticks.is_multiple_of(REFRESH_TICKS)
        {
            self.links = Some(links.clone());
            self.refresh(links);
        }
        let state = self.state.as_mut()?;
        state.vpn = links.vpn;
        if matches!(state.link, Link::Wifi | Link::Cellular) {
            let bars = self.profile.as_ref().and_then(signal_bars);
            state.bars = self.signal.observe(bars);
        } else {
            state.bars = self.signal.observe(None);
        }
        Some(state.clone())
    }

    fn refresh(&mut self, links: &Links) {
        let Some(profiles) = read_profiles() else {
            self.profile = None;
            self.state = None;
            return;
        };
        let candidates: Vec<Candidate> = profiles.iter().map(|(_, candidate)| *candidate).collect();
        let chosen = choose(&candidates, links);
        let (link, access) = resolve(chosen.map(|index| &candidates[index]), links);
        let profile = chosen
            .filter(|_| link != Link::None)
            .map(|index| profiles[index].0.clone());
        let name = profile
            .as_ref()
            .filter(|_| matches!(link, Link::Wifi | Link::Cellular))
            .and_then(|profile| profile.ProfileName().ok())
            .map(|name| name.to_string_lossy().trim().to_owned())
            .filter(|name| !name.is_empty());
        let metered = profile.as_ref().is_some_and(is_metered);
        self.profile = profile;
        self.state = Some(Connectivity {
            link,
            access,
            bars: None,
            name,
            metered,
            vpn: links.vpn,
            airplane: airplane_mode(),
        });
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            let _ = NetworkInformation::RemoveNetworkStatusChanged(token);
        }
    }
}

/// The active profiles (those Windows rates above `None`) and the internet one, with what the
/// choice needs. Saved Wi-Fi profiles out of range come back at level `None` and are dropped.
fn read_profiles() -> Option<Vec<(ConnectionProfile, Candidate)>> {
    let internet = NetworkInformation::GetInternetConnectionProfile().ok();
    let internet_adapter = internet.as_ref().and_then(adapter_id);
    let mut profiles = Vec::new();
    for profile in internet
        .iter()
        .cloned()
        .chain(NetworkInformation::GetConnectionProfiles().ok()?)
    {
        let access = profile
            .GetNetworkConnectivityLevel()
            .map(access_of)
            .unwrap_or_default();
        if access == Access::None {
            continue;
        }
        let adapter = adapter_id(&profile);
        // The internet profile also appears in the full list.
        if profiles.iter().any(|(_, candidate): &(_, Candidate)| {
            adapter.is_some() && candidate.adapter == adapter
        }) {
            continue;
        }
        let iana = profile
            .NetworkAdapter()
            .and_then(|adapter| adapter.IanaInterfaceType())
            .unwrap_or(0);
        let link = link_of(
            iana,
            profile.IsWlanConnectionProfile().unwrap_or(false),
            profile.IsWwanConnectionProfile().unwrap_or(false),
        );
        let candidate = Candidate {
            adapter,
            link,
            access,
            internet: adapter.is_some() && adapter == internet_adapter,
        };
        profiles.push((profile, candidate));
    }
    Some(profiles)
}

fn adapter_id(profile: &ConnectionProfile) -> Option<u128> {
    profile
        .NetworkAdapter()
        .and_then(|adapter| adapter.NetworkAdapterId())
        .ok()
        .map(|guid| guid.to_u128())
}

fn access_of(level: NetworkConnectivityLevel) -> Access {
    match level {
        NetworkConnectivityLevel::InternetAccess => Access::Internet,
        NetworkConnectivityLevel::ConstrainedInternetAccess => Access::Constrained,
        NetworkConnectivityLevel::LocalAccess => Access::Local,
        _ => Access::None,
    }
}

fn signal_bars(profile: &ConnectionProfile) -> Option<u8> {
    profile
        .GetSignalBars()
        .and_then(|bars| bars.Value())
        .ok()
        .map(|bars| bars.min(5))
}

/// Metered: a fixed or variable cost, roaming, or over the data limit.
fn is_metered(profile: &ConnectionProfile) -> bool {
    profile.GetConnectionCost().is_ok_and(|cost| {
        matches!(
            cost.NetworkCostType(),
            Ok(NetworkCostType::Fixed | NetworkCostType::Variable)
        ) || cost.Roaming().unwrap_or(false)
            || cost.OverDataLimit().unwrap_or(false)
    })
}

/// Airplane mode, from the radio manager's `SystemRadioState` (1 when on). No public desktop API
/// tells it; `Windows.Devices.Radios` is asynchronous and only lists radios to a native-architecture
/// build. To verify on a laptop with radios.
fn airplane_mode() -> bool {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;

    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\RadioManagement\SystemRadioState"),
            w!(""),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(adapter: u128, link: Link, access: Access, internet: bool) -> Candidate {
        Candidate {
            adapter: Some(adapter),
            link,
            access,
            internet,
        }
    }

    fn links(hardware: &[u128]) -> Links {
        Links {
            hardware: hardware.to_vec(),
            vpn: false,
        }
    }

    #[test]
    fn a_virtual_switch_never_keeps_the_machine_online() {
        // Cable unplugged: only the Hyper-V Default Switch has a profile, local access.
        let switch = [candidate(9, Link::Ethernet, Access::Local, false)];
        let chosen = choose(&switch, &links(&[]));
        assert_eq!(chosen, Some(0));
        assert_eq!(
            resolve(chosen.map(|i| &switch[i]), &links(&[])),
            (Link::None, Access::None)
        );
    }

    #[test]
    fn the_hardware_link_wins_over_a_virtual_one() {
        let profiles = [
            candidate(9, Link::Ethernet, Access::Local, false),
            candidate(1, Link::Wifi, Access::Local, false),
            candidate(7, Link::Other, Access::Internet, true),
        ];
        let hardware = links(&[1]);
        let chosen = choose(&profiles, &hardware).map(|i| &profiles[i]);
        assert_eq!(resolve(chosen, &hardware), (Link::Wifi, Access::Local));
    }

    #[test]
    fn among_hardware_links_access_then_internet_then_ethernet() {
        let hardware = links(&[1, 2]);
        let both = [
            candidate(1, Link::Wifi, Access::Internet, false),
            candidate(2, Link::Ethernet, Access::Internet, false),
        ];
        assert_eq!(choose(&both, &hardware), Some(1));
        let internet = [
            candidate(1, Link::Wifi, Access::Internet, true),
            candidate(2, Link::Ethernet, Access::Internet, false),
        ];
        assert_eq!(choose(&internet, &hardware), Some(0));
        let local = [
            candidate(1, Link::Wifi, Access::Constrained, false),
            candidate(2, Link::Ethernet, Access::Local, false),
        ];
        assert_eq!(choose(&local, &hardware), Some(0));
        assert_eq!(choose(&[], &hardware), None);
    }

    #[test]
    fn an_external_switch_still_shows_its_link() {
        // The physical NIC is bound to the switch and carries no profile of its own.
        let profiles = [candidate(9, Link::Ethernet, Access::Internet, true)];
        let hardware = links(&[1]);
        let chosen = choose(&profiles, &hardware).map(|i| &profiles[i]);
        assert_eq!(
            resolve(chosen, &hardware),
            (Link::Ethernet, Access::Internet)
        );
    }

    #[test]
    fn link_kinds_follow_the_profile_then_the_iana_type() {
        assert_eq!(link_of(6, false, false), Link::Ethernet);
        assert_eq!(link_of(71, false, false), Link::Wifi);
        assert_eq!(link_of(6, true, false), Link::Wifi);
        assert_eq!(link_of(243, false, false), Link::Cellular);
        assert_eq!(link_of(0, false, true), Link::Cellular);
        assert_eq!(link_of(23, false, false), Link::Other);
    }

    #[test]
    fn vpn_heuristic_names_tunnels_not_switches() {
        assert!(looks_like_vpn(23, false, "Contoso VPN"));
        assert!(looks_like_vpn(53, false, "WireGuard Tunnel"));
        assert!(looks_like_vpn(6, false, "TAP-Windows Adapter V9"));
        assert!(looks_like_vpn(
            6,
            false,
            "Cisco AnyConnect Secure Mobility Client Virtual Miniport Adapter for Windows x64"
        ));
        assert!(!looks_like_vpn(
            6,
            false,
            "Hyper-V Virtual Ethernet Adapter"
        ));
        assert!(!looks_like_vpn(23, false, "WAN Miniport (PPTP)"));
        assert!(!looks_like_vpn(71, true, "Intel(R) Wi-Fi 6E AX211 160MHz"));
    }

    #[test]
    fn signal_changes_after_two_concordant_readings() {
        let mut filter = SignalFilter::default();
        assert_eq!(filter.observe(Some(4)), Some(4));
        assert_eq!(filter.observe(Some(3)), Some(4));
        assert_eq!(filter.observe(Some(4)), Some(4));
        assert_eq!(filter.observe(Some(3)), Some(4));
        assert_eq!(filter.observe(Some(3)), Some(3));
        assert_eq!(filter.observe(Some(5)), Some(3));
        assert_eq!(filter.observe(Some(2)), Some(3));
        assert_eq!(filter.observe(Some(2)), Some(2));
        assert_eq!(filter.observe(None), None);
        assert_eq!(filter.observe(Some(1)), Some(1));
    }

    #[test]
    fn the_connection_reads_without_failing_on_this_machine() {
        // Whatever the machine's network, reading never panics and stays within bounds.
        let mut connection = Connection::new();
        if let Some(state) = connection.poll(&links(&[])) {
            assert_eq!((state.link, state.access), (Link::None, Access::None));
            assert!(state.bars.is_none_or(|bars| bars <= 5));
        }
    }
}

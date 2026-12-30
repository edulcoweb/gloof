//! What a Bar module's Flyout reads on demand, beyond the values its chip already receives.
//!
//! The Flyout asks with [`method::MODULE_DETAIL`](crate::system::method::MODULE_DETAIL) and
//! `{ "module": "<slug>" }`; the core answers with the struct of that module. Nothing is collected
//! while no Flyout is open: the Flyout asks again at its own cadence and stops when it closes.
//!
//! Every struct reads with serde defaults, so a host and a core of different versions still
//! understand each other: a missing field is empty, an unknown one is ignored.

use serde::{Deserialize, Serialize};

use crate::net::Link;

/// The modules that have a Flyout, by the slug the request carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailModule {
    Cpu,
    Ram,
    Net,
    Disk,
    Vol,
    Media,
    WindowsUpdate,
    Privacy,
    Language,
    Mic,
    Gpu,
    Bluetooth,
    Brightness,
    Weather,
    Datetime,
}

impl DetailModule {
    pub const ALL: [Self; 15] = [
        Self::Cpu,
        Self::Ram,
        Self::Net,
        Self::Disk,
        Self::Vol,
        Self::Media,
        Self::WindowsUpdate,
        Self::Privacy,
        Self::Language,
        Self::Mic,
        Self::Gpu,
        Self::Bluetooth,
        Self::Brightness,
        Self::Weather,
        Self::Datetime,
    ];

    /// The built-in Bar Modules. Each one has its own topic, its detail is a raw
    /// JSON object of its own shape, and its commands live in the `module.<type>.<name>` namespace
    /// ([`crate::bar_modules`]) instead of a `system.*` constant.
    pub const BAR_MODULES: [Self; 10] = [
        Self::Media,
        Self::WindowsUpdate,
        Self::Privacy,
        Self::Language,
        Self::Mic,
        Self::Gpu,
        Self::Bluetooth,
        Self::Brightness,
        Self::Weather,
        Self::Datetime,
    ];

    /// The slug of the request, which is also the topic and the module type.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Ram => "ram",
            Self::Net => "net",
            Self::Disk => "disk",
            Self::Vol => "vol",
            Self::Media => "media",
            Self::WindowsUpdate => "windows_update",
            Self::Privacy => "privacy",
            Self::Language => "language",
            Self::Mic => "mic",
            Self::Gpu => "gpu",
            Self::Bluetooth => "bluetooth",
            Self::Brightness => "brightness",
            Self::Weather => "weather",
            Self::Datetime => "datetime",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|module| module.slug() == slug)
    }

    /// One of [`Self::BAR_MODULES`].
    pub fn is_bar_module(self) -> bool {
        Self::BAR_MODULES.contains(&self)
    }

    /// Reads `{ "module": "<slug>" }`; anything else asks for nothing.
    pub fn from_params(params: &serde_json::Value) -> Option<Self> {
        params
            .get("module")
            .and_then(serde_json::Value::as_str)
            .and_then(Self::from_slug)
    }
}

/// One application of a "Top apps" list: its display name and what it uses (a share of the whole
/// processor in percent for CPU, bytes of private working set for memory).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppUsage {
    pub name: String,
    pub value: f64,
}

/// CPU Flyout: the three applications that use the processor most since the previous request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessorDetail {
    /// False on the first request (or after a long pause): a share needs two samples, the list
    /// stays reserved until the next one.
    pub ready: bool,
    pub top: Vec<AppUsage>,
}

/// Memory Flyout: used and total physical memory, the commit charge and its limit, and the three
/// applications with the largest private working set. Bytes throughout.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryDetail {
    pub used: u64,
    pub total: u64,
    pub committed: u64,
    pub commit_limit: u64,
    pub top: Vec<AppUsage>,
}

impl MemoryDetail {
    /// Used share of physical memory, between 0 and 1; 0 when the total is unknown.
    pub fn used_fraction(&self) -> f32 {
        fraction(self.used, self.total)
    }
}

/// The words a Flyout row shows for the kind of a link.
pub fn link_label(link: Link) -> &'static str {
    match link {
        Link::Wifi => "Wi-Fi",
        Link::Ethernet => "Ethernet",
        Link::Cellular => "Cellular",
        Link::Other | Link::None => "Network",
    }
}

/// The connection that carries the default route: its kind, the interface alias and description
/// Windows shows, and its first IPv4 address.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    /// The kind of link ([crate::net::Link], shared with the `net` topic).
    pub kind: Link,
    /// Interface alias (`Wi-Fi`, `Ethernet 2`).
    pub alias: String,
    /// Adapter description (`Intel(R) Wi-Fi 6 AX201 160MHz`).
    pub description: String,
    pub ipv4: Option<String>,
}

impl Connection {
    /// What names the connection beside its kind: the alias, unless it only repeats the kind
    /// (`Wi-Fi` for a Wi-Fi adapter), then the adapter's description.
    pub fn name(&self) -> &str {
        let alias = self.alias.trim();
        if alias.is_empty() || alias.eq_ignore_ascii_case(link_label(self.kind)) {
            let description = self.description.trim();
            if !description.is_empty() {
                return description;
            }
        }
        alias
    }
}

/// NET Flyout: the connection of the default route, if any.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkDetail {
    pub connection: Option<Connection>,
}

/// One volume of the Disk Flyout, in drive-letter order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskVolume {
    /// `C:\`.
    pub root: String,
    /// The volume label, or the name Explorer gives an unlabelled one (`Local Disk`).
    pub label: String,
    pub total: u64,
    pub free: u64,
    /// False when the volume did not answer: its row says so, without a bar.
    pub readable: bool,
}

/// Share of a volume from which its bar turns to the warning color.
pub const DISK_WARN_FRACTION: f32 = 0.9;

impl DiskVolume {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    /// Used share, between 0 and 1.
    pub fn used_fraction(&self) -> f32 {
        fraction(self.used(), self.total)
    }

    /// Nearly full: the bar takes the warning color.
    pub fn warns(&self) -> bool {
        self.readable && self.total > 0 && self.used_fraction() >= DISK_WARN_FRACTION
    }

    /// `C:`, from the root.
    pub fn letter(&self) -> String {
        self.root.trim_end_matches(['\\', '/']).to_owned()
    }

    /// `Windows (C:)`, as Explorer names it.
    pub fn title(&self) -> String {
        let label = self.label.trim();
        if label.is_empty() {
            self.letter()
        } else {
            format!("{label} ({})", self.letter())
        }
    }
}

/// Disk Flyout: every local volume.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskDetail {
    pub volumes: Vec<DiskVolume>,
}

/// One active audio output.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioOutput {
    /// Endpoint id, which [`method::SET_OUTPUT`](crate::system::method::SET_OUTPUT) takes back.
    pub id: String,
    pub name: String,
    /// The default output for the console role.
    pub default: bool,
}

/// Volume Flyout: the active outputs, and whether the default one can be switched from gloof.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioDetail {
    pub outputs: Vec<AudioOutput>,
    /// False when Windows refuses the interface that switches outputs: the list is read-only and
    /// the Flyout leads to Sound settings.
    pub switchable: bool,
}

/// Whether `root` is exactly a drive root such as `D:\`: the only thing
/// [`method::OPEN_DRIVE`](crate::system::method::OPEN_DRIVE) opens.
pub fn is_drive_root(root: &str) -> bool {
    let bytes = root.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// Longest endpoint id accepted by [`method::SET_OUTPUT`](crate::system::method::SET_OUTPUT);
/// real ids are about 55 characters.
pub const MAX_ENDPOINT_ID_LEN: usize = 512;

/// The endpoint id of `{ "id": "..." }`, if it has the shape of one: not empty, bounded, without a
/// NUL. Whether it names an active output is for the core to check.
pub fn endpoint_id(params: &serde_json::Value) -> Option<&str> {
    params
        .get("id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= MAX_ENDPOINT_ID_LEN && !id.contains('\0'))
}

fn fraction(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.
    } else {
        (part as f64 / whole as f64).clamp(0., 1.) as f32
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn modules_round_trip_through_their_slug_and_the_request() {
        for module in DetailModule::ALL {
            assert_eq!(DetailModule::from_slug(module.slug()), Some(module));
            assert_eq!(
                DetailModule::from_params(&json!({ "module": module.slug() })),
                Some(module)
            );
        }
        assert_eq!(DetailModule::from_params(&json!({ "module": "bat" })), None);
        // The slug is the config type, snake_case, never the registry id.
        assert_eq!(
            DetailModule::from_slug("windows_update"),
            Some(DetailModule::WindowsUpdate)
        );
        assert_eq!(DetailModule::from_slug("windows-update"), None);
        // The slug serializes as it reads.
        for module in DetailModule::ALL {
            assert_eq!(json!(module), json!(module.slug()));
        }
        let bar_modules: Vec<_> = DetailModule::ALL
            .into_iter()
            .filter(|module| module.is_bar_module())
            .collect();
        assert_eq!(bar_modules, DetailModule::BAR_MODULES);
        assert_eq!(DetailModule::from_params(&json!({})), None);
        assert_eq!(DetailModule::from_params(&json!("cpu")), None);
    }

    #[test]
    fn details_read_with_defaults_from_an_older_or_newer_peer() {
        let memory: MemoryDetail =
            serde_json::from_value(json!({ "used": 4, "future": true })).unwrap();
        assert_eq!(memory.used, 4);
        assert_eq!(memory.total, 0);
        assert_eq!(memory.used_fraction(), 0.);
        let network: NetworkDetail = serde_json::from_value(json!({
            "connection": { "kind": "satellite", "alias": "Sky" }
        }))
        .unwrap();
        let connection = network.connection.unwrap();
        assert_eq!(connection.kind, Link::Other);
        assert_eq!(connection.ipv4, None);
        let audio: AudioDetail =
            serde_json::from_value(json!({ "outputs": [{ "id": "x" }] })).unwrap();
        assert!(!audio.switchable);
        assert_eq!(audio.outputs[0].name, "");
    }

    #[test]
    fn a_connection_is_named_by_its_alias_unless_it_repeats_the_kind() {
        let mut connection = Connection {
            kind: Link::Wifi,
            alias: "Wi-Fi".into(),
            description: "Intel(R) Wi-Fi 6 AX201".into(),
            ipv4: None,
        };
        assert_eq!(connection.name(), "Intel(R) Wi-Fi 6 AX201");
        connection.alias = "Home".into();
        assert_eq!(connection.name(), "Home");
        connection.alias = "wi-fi".into();
        connection.description.clear();
        assert_eq!(connection.name(), "wi-fi");
    }

    #[test]
    fn a_volume_warns_from_ninety_percent_and_reads_as_explorer_names_it() {
        let volume = |total: u64, free: u64| DiskVolume {
            root: "D:\\".into(),
            label: "Data".into(),
            total,
            free,
            readable: true,
        };
        assert!(!volume(100, 11).warns());
        assert!(volume(100, 10).warns());
        assert!(volume(100, 0).warns());
        assert!(!volume(0, 0).warns(), "an empty total never warns");
        assert!(
            !DiskVolume {
                readable: false,
                ..volume(100, 0)
            }
            .warns()
        );
        assert_eq!(volume(100, 25).used(), 75);
        assert_eq!(volume(100, 25).used_fraction(), 0.75);
        assert_eq!(volume(10, 20).used(), 0, "free above total saturates");
        assert_eq!(volume(1, 1).title(), "Data (D:)");
        let unlabelled = DiskVolume {
            label: " ".into(),
            ..volume(1, 1)
        };
        assert_eq!(unlabelled.title(), "D:");
    }

    #[test]
    fn only_a_bare_drive_root_can_be_opened() {
        assert!(is_drive_root("C:\\"));
        assert!(is_drive_root("z:\\"));
        for refused in [
            "",
            "C:",
            "C:/",
            "C:\\Windows",
            "\\\\server\\share",
            "1:\\",
            "CC:\\",
            "C:\\\0",
        ] {
            assert!(!is_drive_root(refused), "{refused:?}");
        }
    }

    #[test]
    fn an_endpoint_id_is_bounded_and_without_nul() {
        assert_eq!(
            endpoint_id(&json!({ "id": "{0.0.0.00000000}.{guid}" })),
            Some("{0.0.0.00000000}.{guid}")
        );
        assert_eq!(endpoint_id(&json!({ "id": "" })), None);
        assert_eq!(endpoint_id(&json!({ "id": "a\0b" })), None);
        assert_eq!(endpoint_id(&json!({ "id": "a".repeat(513) })), None);
        assert_eq!(endpoint_id(&json!({ "id": 4 })), None);
    }
}

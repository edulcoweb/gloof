//! The `gpu` topic: the load, the video memory and the temperature of each graphics card,
//! and what its Flyout reads beyond them (the apps that use it most).
//!
//! Every field has a default, so a host and a core of different versions still understand each
//! other: a missing field is empty, an unknown one is ignored.
//!
//! The core publishes every real GPU once per sample, the discrete ones first; the Bar picks the
//! one its Module shows (the `adapter` option) and the figure (the `metric` option), because the
//! core knows no Bar options and the same topic serves every Bar.

use serde::{Deserialize, Serialize};

use crate::module_detail::AppUsage;

/// Topic the core publishes [`GpuStatus`] on.
pub const TOPIC: &str = "gpu";

/// One real graphics card, as the last sample saw it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GpuAdapter {
    /// The adapter's LUID, which Windows names its performance counters by (`00000000_0000d2e4`).
    pub id: String,
    /// The name Windows shows (`AMD Radeon RX 9070`).
    pub name: String,
    /// A discrete card, with memory of its own: its figure is the dedicated memory. An integrated
    /// one shares the system memory, and its figure is the shared memory.
    pub discrete: bool,
    /// Load, 0–100: the busiest engine of the card (3D, copy, video…), as Task Manager's GPU
    /// column states it.
    pub load: f32,
    /// Bytes in use: dedicated for a discrete card, shared for an integrated one.
    pub memory_used: u64,
    /// Bytes available to it: the dedicated memory of a discrete card, the shared memory of an
    /// integrated one; `0` when unknown.
    pub memory_total: u64,
    /// Degrees Celsius, when the driver reports it. Absent otherwise: nothing is shown instead.
    pub temperature: Option<f32>,
}

impl GpuAdapter {
    /// Share of the memory in use, 0–100; `None` when the total is unknown.
    pub fn memory_percent(&self) -> Option<f32> {
        (self.memory_total > 0).then(|| {
            (self.memory_used as f64 / self.memory_total as f64 * 100.).clamp(0., 100.) as f32
        })
    }

    /// The figure a Module follows (its `metric` option), 0–100; `None` when it is unknown.
    pub fn percent(&self, metric: Metric) -> Option<f32> {
        match metric {
            Metric::Load => Some(self.load.clamp(0., 100.)),
            Metric::Vram => self.memory_percent(),
        }
    }
}

/// What the chip of a Module measures (its `metric` option).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Metric {
    /// How busy the card is.
    #[default]
    Load,
    /// How much of its memory is in use.
    Vram,
}

impl Metric {
    /// The option as the registry spells it; an absent or unknown value is the load.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("vram") => Self::Vram,
            _ => Self::Load,
        }
    }
}

/// Payload of [`TOPIC`]: the real GPUs, the discrete ones first (the largest memory first), then
/// the integrated ones. Empty on a machine without a graphics card counted by Windows (a virtual
/// machine without GPU): the Module then draws nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GpuStatus {
    pub adapters: Vec<GpuAdapter>,
    /// The Windows measurement system is the American one: temperatures are said in Fahrenheit.
    pub fahrenheit: bool,
}

impl GpuStatus {
    /// Reads a payload; `None` for anything that is not an object.
    pub fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        serde_json::from_value(payload.clone()).ok()
    }

    /// The temperature of `adapter` in the unit Windows uses, in whole degrees; `None` when its
    /// driver does not report one.
    pub fn degrees(&self, adapter: &GpuAdapter) -> Option<i32> {
        let celsius = adapter.temperature?;
        let degrees = if self.fahrenheit {
            celsius * 9. / 5. + 32.
        } else {
            celsius
        };
        Some(degrees.round() as i32)
    }

    /// The adapter a Module shows: the one named `wanted` (case does not matter), otherwise, for
    /// `auto`, an empty name or a name that no card has (a card removed), the first one: the
    /// discrete GPU if there is one.
    pub fn pick(&self, wanted: &str) -> Option<&GpuAdapter> {
        let wanted = wanted.trim();
        if wanted.is_empty() || wanted.eq_ignore_ascii_case("auto") {
            return self.adapters.first();
        }
        self.adapters
            .iter()
            .find(|adapter| adapter.name.trim().eq_ignore_ascii_case(wanted))
            .or_else(|| self.adapters.first())
    }
}

/// What the Flyout reads beyond the topic (`system.module_detail` with `{ "module": "gpu" }`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GpuDetail {
    /// False until the provider has measured twice: the list stays reserved meanwhile.
    pub ready: bool,
    /// The apps that load a GPU most, in percent of its busiest engine, largest first.
    pub top: Vec<AppUsage>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn card(name: &str, discrete: bool) -> GpuAdapter {
        GpuAdapter {
            name: name.into(),
            discrete,
            ..GpuAdapter::default()
        }
    }

    #[test]
    fn a_payload_reads_with_defaults_from_an_older_or_newer_peer() {
        let status = GpuStatus::from_payload(&json!({
            "adapters": [{ "name": "A", "load": 12.0, "future": true }],
            "later": 1
        }))
        .unwrap();
        assert_eq!(status.adapters.len(), 1);
        assert_eq!(status.adapters[0].memory_total, 0);
        assert_eq!(status.adapters[0].temperature, None);
        assert!(!status.fahrenheit);
        assert_eq!(GpuStatus::from_payload(&json!(4)), None);
        assert_eq!(
            GpuStatus::from_payload(&json!({})),
            Some(GpuStatus::default())
        );
    }

    #[test]
    fn the_memory_share_is_bounded_and_unknown_without_a_total() {
        let mut adapter = card("A", true);
        assert_eq!(adapter.memory_percent(), None);
        adapter.memory_total = 8 << 30;
        adapter.memory_used = 2 << 30;
        assert_eq!(adapter.memory_percent(), Some(25.));
        adapter.memory_used = 20 << 30;
        assert_eq!(adapter.memory_percent(), Some(100.));
    }

    #[test]
    fn a_module_follows_the_load_unless_it_asks_for_the_memory() {
        let mut adapter = card("A", true);
        adapter.load = 37.;
        assert_eq!(adapter.percent(Metric::Load), Some(37.));
        assert_eq!(adapter.percent(Metric::Vram), None);
        adapter.memory_total = 4 << 30;
        adapter.memory_used = 1 << 30;
        assert_eq!(adapter.percent(Metric::Vram), Some(25.));
        assert_eq!(Metric::parse(Some("vram")), Metric::Vram);
        for other in [Some("load"), Some("bogus"), None] {
            assert_eq!(Metric::parse(other), Metric::Load);
        }
    }

    #[test]
    fn the_temperature_is_said_in_the_unit_of_windows() {
        let mut adapter = card("A", true);
        let mut status = GpuStatus::default();
        assert_eq!(status.degrees(&adapter), None);
        adapter.temperature = Some(62.);
        assert_eq!(status.degrees(&adapter), Some(62));
        status.fahrenheit = true;
        assert_eq!(status.degrees(&adapter), Some(144));
        adapter.temperature = Some(-10.);
        assert_eq!(status.degrees(&adapter), Some(14));
    }

    #[test]
    fn the_picked_adapter_is_the_named_one_else_the_first() {
        let status = GpuStatus {
            adapters: vec![card("Radeon RX 9070", true), card("Intel Arc", false)],
            fahrenheit: false,
        };
        let name = |wanted: &str| status.pick(wanted).map(|adapter| adapter.name.as_str());
        assert_eq!(name("auto"), Some("Radeon RX 9070"));
        assert_eq!(name("AUTO"), Some("Radeon RX 9070"));
        assert_eq!(name(""), Some("Radeon RX 9070"));
        assert_eq!(name(" intel arc "), Some("Intel Arc"));
        // A card that was removed: the Module follows the first one rather than going blank.
        assert_eq!(name("GeForce"), Some("Radeon RX 9070"));
        assert_eq!(GpuStatus::default().pick("auto"), None);
    }
}

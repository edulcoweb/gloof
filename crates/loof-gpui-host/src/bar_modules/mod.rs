//! The built-in Bar Modules, one file each (`<type>.rs`): the chip of the Module, as
//! an `impl Bar` block that reaches the Bar's private fields (this module is a child of `bar`).
//! The Flyout of each one lives in `flyouts/<type>.rs`, a child of `module_flyout` that reaches
//! its line vocabulary the same way. This file only dispatches, so that each Module is written in
//! its own files alone.
//!
//! The topic of a Module is its config type. The Bar subscribes to it only while it declares the
//! Module ([`Bar::content_topics`], performance rule "nothing without a consumer"); its last value
//! is in `self.values` under that topic. Its commands are `module.<type>.<name>` literals
//! ([`loof_ipc::bar_modules`]), sent through the Bar's link.

use gpui::{AnyElement, Context};
use loof_ipc::module_detail::DetailModule;
use serde_json::Value;

use super::{Bar, Module, Reaction};
use crate::bar_theme::ChipKind;

mod bluetooth;
mod brightness;
mod datetime;
mod gpu;
mod language;
pub(crate) mod media;
mod mic;
mod privacy;
pub(crate) mod weather;
mod windows_update;

/// A Bar Module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Media,
    WindowsUpdate,
    Privacy,
    Language,
    Mic,
    Gpu,
    Bluetooth,
    Brightness,
    Weather,
}

impl Kind {
    pub(crate) const ALL: [Self; 9] = [
        Self::Media,
        Self::WindowsUpdate,
        Self::Privacy,
        Self::Language,
        Self::Mic,
        Self::Gpu,
        Self::Bluetooth,
        Self::Brightness,
        Self::Weather,
    ];

    /// The Module of a config type (`windows_update`), `None` for any other type.
    pub(crate) fn parse(type_: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.topic() == type_)
    }

    /// The module of its detail and of its Flyout.
    pub(crate) fn detail_module(self) -> DetailModule {
        match self {
            Self::Media => DetailModule::Media,
            Self::WindowsUpdate => DetailModule::WindowsUpdate,
            Self::Privacy => DetailModule::Privacy,
            Self::Language => DetailModule::Language,
            Self::Mic => DetailModule::Mic,
            Self::Gpu => DetailModule::Gpu,
            Self::Bluetooth => DetailModule::Bluetooth,
            Self::Brightness => DetailModule::Brightness,
            Self::Weather => DetailModule::Weather,
        }
    }

    /// Its topic, which is also its config type.
    pub(crate) fn topic(self) -> &'static str {
        self.detail_module().slug()
    }

    /// Its chip (`modules.<registry id>.chip.*`).
    pub(crate) fn chip_kind(self) -> ChipKind {
        match self {
            Self::Media => ChipKind::Media,
            Self::WindowsUpdate => ChipKind::WindowsUpdate,
            Self::Privacy => ChipKind::Privacy,
            Self::Language => ChipKind::Language,
            Self::Mic => ChipKind::Mic,
            Self::Gpu => ChipKind::Gpu,
            Self::Bluetooth => ChipKind::Bluetooth,
            Self::Brightness => ChipKind::Brightness,
            Self::Weather => ChipKind::Weather,
        }
    }

    /// How it answers the hand, from its options.
    pub(crate) fn reaction(self, options: &Value) -> Reaction {
        match self {
            Self::Media => media::reaction(options),
            Self::WindowsUpdate => windows_update::reaction(options),
            Self::Privacy => privacy::reaction(options),
            Self::Language => language::reaction(options),
            Self::Mic => mic::reaction(options),
            Self::Gpu => gpu::reaction(options),
            Self::Bluetooth => bluetooth::reaction(options),
            Self::Brightness => brightness::reaction(options),
            Self::Weather => weather::reaction(options),
        }
    }
}

/// The topics of the Modules declared in `zones`, each once, in their order: the Bar Modules'
/// and the built-in ones too. A Bar without a NET chip no longer keeps the core's
/// network provider polling (about 30 of the core's wake-ups per second on the owner's machine),
/// nor receives the measures of chips it does not show.
fn content_topics(zones: &[Vec<Module>; 3]) -> Vec<String> {
    let mut topics: Vec<String> = Vec::new();
    for module in zones.iter().flatten() {
        let topic = match module {
            Module::Extra(kind, _) => kind.topic(),
            // The timer of the clock is published on the topic of its own.
            Module::DateTime { .. } => loof_ipc::datetime::TOPIC,
            Module::Resource { topic, .. } => topic,
            Module::Battery => "bat",
            Module::Volume(_) => "vol",
            Module::Notifications { .. } => loof_ipc::notifications::TOPIC_NOTIFICATIONS,
            Module::Systray(_) => loof_ipc::systray::TOPIC_SYSTRAY,
            Module::ActiveWindow { .. } | Module::Applications(_) => loof_ipc::dock::TOPIC_WINDOWS,
            _ => continue,
        };
        if !topics.iter().any(|known| known == topic) {
            topics.push(topic.to_owned());
        }
    }
    topics
}

impl Bar {
    /// The element of the Module `kind` with the `options` of its declaration, `id` being its place
    /// (`bar-{zone}-{index}`); `None` draws nothing, and no chip.
    pub(super) fn extra_module(
        &mut self,
        kind: Kind,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match kind {
            Kind::Media => self.media_chip(options, id, scale, cx),
            Kind::WindowsUpdate => self.windows_update_chip(options, id, scale, cx),
            Kind::Privacy => self.privacy_chip(options, id, scale, cx),
            Kind::Language => self.language_chip(options, id, scale, cx),
            Kind::Mic => self.mic_chip(options, id, scale, cx),
            Kind::Gpu => self.gpu_chip(options, id, scale, cx),
            Kind::Bluetooth => self.bluetooth_chip(options, id, scale, cx),
            Kind::Brightness => self.brightness_chip(options, id, scale, cx),
            Kind::Weather => self.weather_chip(options, id, scale, cx),
        }
    }

    /// Opens the Flyout of the Module `kind` under its chip `key` (`bar-{zone}-{index}`), unless it
    /// is already open from it (a second press closes it). Shared by every chip that opens its
    /// Flyout from a click or a right click.
    pub(super) fn open_module_flyout(
        &self,
        kind: Kind,
        key: &str,
        x: gpui::Pixels,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let owner = format!("module-flyout:{}:{key}", self.surface);
        if crate::popup::is_open_from(&owner) {
            return;
        }
        let parts = crate::module_flyout::Parts {
            module: kind.detail_module(),
            anchor: self.button_anchor(key, x, window, cx),
            owner,
            source: crate::module_flyout::Source::Bar(cx.entity().downgrade()),
            commands: self.commands.clone(),
            resource_monitor: false,
            icons: self.theme.icons,
            warn: self.theme.badge,
            options: self.options_at(key),
        };
        cx.defer(move |cx| crate::module_flyout::open(cx, parts));
    }

    /// The picture of an icon-cache URL at `side` physical pixels, for the Media Module (the cover
    /// of a track, the icon of an application). The covers of earlier tracks are forgotten here,
    /// and in GPUI too: a cover is its own file, and a long session would otherwise keep
    /// every one it played.
    pub(crate) fn media_image(
        &mut self,
        url: &str,
        side: u32,
    ) -> Option<std::sync::Arc<gpui::Image>> {
        let image = self.icon_image(
            url,
            side,
            super::IconUse::Plain,
            loof_ipc::dock::IconContrast::Auto,
        );
        if url.contains("/media-cover-") {
            let mut evicted = Vec::new();
            self.loaded.retain(|(held, ..), image| {
                let keep = held == url || !held.contains("/media-cover-");
                if !keep {
                    evicted.extend(image.clone());
                }
                keep
            });
            crate::image_release::release(evicted, self.loaded.values().flatten());
        }
        image
    }

    /// The options of the Bar Module at `id` (`bar-{zone}-{index}`), which its Flyout reads;
    /// `Value::Null` for any other module.
    pub(super) fn options_at(&self, id: &str) -> Value {
        let place = id
            .strip_prefix("bar-")
            .and_then(|place| place.split_once('-'));
        let module = place.and_then(|(zone, index)| {
            let (zone, index) = (zone.parse::<usize>().ok()?, index.parse::<usize>().ok()?);
            self.zones.get(zone)?.get(index)
        });
        match module {
            // The Brightness Flyout puts the Bar's own screen first: it needs to know which it is.
            Some(Module::Extra(Kind::Brightness, options)) => {
                brightness::with_screen(options, &self.screen)
            }
            // The Weather Flyout opens Settings on its Module: it needs the name of the Bar.
            Some(Module::Extra(Kind::Weather, options)) => weather::with_route(
                options,
                &loof_ipc::weather::settings_route(self.surface.as_ref()),
            ),
            Some(module) => module.flyout_options(),
            None => Value::Null,
        }
    }

    /// The topics of the Bar Modules this Bar declares: its link subscribes to them while it is
    /// awake, and to no other of their topics.
    pub(crate) fn content_topics(&self) -> Vec<String> {
        content_topics(&self.zones)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn each_kind_reads_its_config_type_and_has_its_topic_and_its_chip() {
        for kind in Kind::ALL {
            assert_eq!(Kind::parse(kind.topic()), Some(kind));
            assert!(kind.detail_module().is_bar_module(), "{kind:?}");
            assert_eq!(ChipKind::of_resource(kind.topic()), kind.chip_kind());
            let module = Module::parse(&json!({ "type": kind.topic(), "options": { "a": 1 } }));
            assert_eq!(module, Module::Extra(kind, json!({ "a": 1 })));
            assert_eq!(module.chip_kind(), Some(kind.chip_kind()));
        }
        // The registry id is not the config type.
        assert_eq!(Kind::parse("windows-update"), None);
        assert_eq!(Kind::parse("cpu"), None);
        // The timer of the Date & time Module is the tenth of the namespace and not a Module
        // of its own: its chip and its Flyout are the clock's.
        let detail: Vec<DetailModule> = Kind::ALL.map(Kind::detail_module).to_vec();
        let namespace: Vec<DetailModule> = DetailModule::BAR_MODULES
            .into_iter()
            .filter(|module| *module != DetailModule::Datetime)
            .collect();
        assert_eq!(detail, namespace);
    }

    #[test]
    fn the_content_topics_are_those_of_the_declared_bar_modules_once() {
        let zones = super::super::zones(&json!({
            "start": [{ "type": "weather" }, { "type": "cpu" }],
            "center": [{ "type": "media" }],
            "end": [{ "type": "weather", "options": { "compact": true } }, { "type": "toaster" }]
        }));
        assert_eq!(content_topics(&zones), ["weather", "cpu", "media"]);
        // A clock brings the topic of its timer, once.
        let clocks = super::super::zones(&json!({
            "start": [{ "type": "datetime" }, { "type": "weather" }],
            "end": [{ "type": "datetime" }]
        }));
        assert_eq!(content_topics(&clocks), ["datetime", "weather"]);
        assert!(content_topics(&super::super::zones(&json!({}))).is_empty());
    }

    /// A Bar subscribes to a built-in topic only while it declares its Module. The owner's
    /// Bars of the 2026-11-18 measure: none shows the network, so `net` has no subscriber.
    #[test]
    fn the_built_in_topics_follow_the_declared_modules() {
        let declared = |types: &[&str]| -> Vec<Value> {
            types.iter().map(|kind| json!({ "type": kind })).collect()
        };
        let bar = super::super::zones(&json!({
            "start": declared(&["system_menu", "brand", "weather", "active_window"]),
            "center": declared(&["media", "datetime"]),
            "end": declared(&["systray", "disk", "ram", "vol", "cpu", "vol", "notifications"])
        }));
        assert_eq!(
            content_topics(&bar),
            [
                "weather",
                "windows",
                "media",
                "datetime",
                "systray",
                "disk",
                "ram",
                "vol",
                "cpu",
                "notifications"
            ]
        );
        let second = super::super::zones(&json!({ "end": declared(&["gpu", "datetime"]) }));
        assert_eq!(content_topics(&second), ["gpu", "datetime"]);
        let all = super::super::zones(&json!({
            "start": declared(&["net", "bat", "applications"]),
            "end": [{ "type": "cpu", "options": { "enabled": false } }]
        }));
        // A Module in standby subscribes to nothing.
        assert_eq!(content_topics(&all), ["net", "bat", "windows"]);
    }
}

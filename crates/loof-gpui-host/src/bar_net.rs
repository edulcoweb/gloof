//! Connection state of the Bar's network module (mockup): the
//! live glyph (Ethernet, Wi-Fi with its signal, offline, airplane), the `--warn` dot after 4 s
//! without internet, the value words and the tooltip.
//!
//! This module decides without a window: reading the `net` topic, the delay of the dot, the
//! glyph, the words. `bar.rs` wires the hover and the popup to it. The words are shared with the
//! NET Flyout: [`headline`] and [`tip`] are the one table, so the chip, the tooltip and the
//! Flyout never diverge.

use std::time::{Duration, Instant};

use gpui::{App, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use loof_ipc::net::{Access, Link, NetStatus};
use loof_style::Rgba;

use crate::glyphs::NetGlyph;
use crate::popup::{Align, Anchor};
use crate::popup_theme::Kind;

/// Owner of the tooltip popup: the hover closes only its own.
pub const TIP_OWNER: &str = "bar-net-tip";

/// Windows passes through `LocalAccess` while its probe (NCSI) runs: the dot waits this long, so
/// a normal connection never blinks in `--warn`. Its removal is immediate.
pub const WARN_DELAY: Duration = Duration::from_secs(4);

/// Width kept for the rate, so a tick never moves the neighbours.
pub const RATE_WIDTH: f32 = 66.;

/// What the connection is, as the chip, the tooltip and the Flyout name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    /// Nothing published yet, or a core that does not read the connection.
    Unknown,
    Online(Link),
    NoInternet(Link),
    SignIn(Link),
    Offline,
    Airplane,
}

impl Condition {
    pub fn of(status: Option<&NetStatus>) -> Self {
        let Some(status) = status else {
            return Self::Unknown;
        };
        match (status.link, status.access) {
            (Some(link), Some(access)) => match access {
                Access::Internet => Self::Online(link),
                Access::Constrained => Self::SignIn(link),
                Access::Local => Self::NoInternet(link),
                Access::None if status.airplane => Self::Airplane,
                Access::None => Self::Offline,
            },
            // An older core: only `online`.
            _ if !status.online => Self::Offline,
            _ => Self::Unknown,
        }
    }

    /// The connection is held without internet: the `--warn` cases.
    pub fn warns(self) -> bool {
        matches!(self, Self::NoInternet(_) | Self::SignIn(_))
    }
}

/// The shared state word (chip in `label` mode aside) and whether it is said in `--warn`:
/// *Connected · No internet · Sign-in required · Offline · Airplane mode*. The two held-without-
/// internet words turn `--warn` only once `warned` (the delay of [`WARN_DELAY`] is over): the
/// dot, the tooltip and the Flyout turn together, none of them blinks during Windows' probe.
pub fn headline(condition: Condition, warned: bool) -> Option<(&'static str, bool)> {
    Some(match condition {
        Condition::Unknown => return None,
        Condition::Online(_) => ("Connected", false),
        Condition::NoInternet(_) => ("No internet", warned),
        Condition::SignIn(_) => ("Sign-in required", warned),
        Condition::Offline => ("Offline", false),
        Condition::Airplane => ("Airplane mode", false),
    })
}

/// Wi-Fi arcs lit for the bars Windows draws: 5 → 3, 3–4 → 2, 1–2 → 1, 0 → the dot alone.
pub fn arcs(bars: u8) -> u8 {
    match bars {
        0 => 0,
        1 | 2 => 1,
        3 | 4 => 2,
        _ => 3,
    }
}

/// Glyph of the chip; `wired` is the last link seen, struck through when offline.
pub fn glyph(status: Option<&NetStatus>, wired: bool) -> NetGlyph {
    match Condition::of(status) {
        Condition::Online(link) | Condition::NoInternet(link) | Condition::SignIn(link) => {
            match link {
                Link::Ethernet => NetGlyph::Ethernet,
                Link::Wifi => NetGlyph::Wifi {
                    arcs: status.and_then(|status| status.bars).map_or(3, arcs),
                },
                // Cellular comes later: today's glyph meanwhile.
                Link::Cellular | Link::Other | Link::None => NetGlyph::Static,
            }
        }
        Condition::Offline => NetGlyph::Offline { wired },
        Condition::Airplane => NetGlyph::Airplane,
        Condition::Unknown => NetGlyph::Static,
    }
}

/// The glyph is muted when it carries no live value: before the first event, offline, airplane.
pub fn muted(condition: Condition) -> bool {
    matches!(
        condition,
        Condition::Unknown | Condition::Offline | Condition::Airplane
    )
}

/// Arrow and rate of the busiest direction.
pub fn rate(status: &NetStatus) -> (&'static str, String) {
    if status.up > status.down {
        ("↑", loof_ipc::net::rate_label(status.up))
    } else {
        ("↓", loof_ipc::net::rate_label(status.down))
    }
}

/// Word that replaces the value: offline and airplane always; without internet, only once the dot
/// shows and only when the chip has no glyph to carry it (`leading = label`).
pub fn value_word(condition: Condition, warned: bool, icon: bool) -> Option<&'static str> {
    match condition {
        Condition::Offline => Some("offline"),
        Condition::Airplane => Some("airplane"),
        Condition::NoInternet(_) if warned && !icon => Some("no internet"),
        Condition::SignIn(_) if warned && !icon => Some("sign-in"),
        _ => None,
    }
}

/// One fact of the tooltip's second line; `warn` ones are said in `--warn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub text: String,
    pub warn: bool,
}

/// Tooltip: the name of the connection, then its facts joined by « · ».
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    pub title: String,
    pub facts: Vec<Fact>,
}

impl Tip {
    pub fn note(&self) -> String {
        self.facts
            .iter()
            .map(|fact| fact.text.as_str())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Tooltip of a status; none before the core has said anything. The missing internet
/// is said in `--warn` once `warned`, and in the neutral colour until then.
pub fn tip(status: Option<&NetStatus>, warned: bool) -> Option<Tip> {
    let fact = |text: &str, warn: bool| Fact {
        text: text.to_owned(),
        warn,
    };
    let condition = Condition::of(status);
    let status = status?;
    let (link, access) = match condition {
        Condition::Unknown => return None,
        Condition::Offline => {
            return Some(Tip {
                title: "Not connected".into(),
                facts: vec![fact("No network connection", false)],
            });
        }
        Condition::Airplane => {
            return Some(Tip {
                title: "Airplane mode".into(),
                facts: vec![fact("Wireless connections are off", false)],
            });
        }
        Condition::Online(link) => (link, fact("Internet access", false)),
        Condition::NoInternet(link) => (link, fact("No internet access", warned)),
        Condition::SignIn(link) => (link, fact("Sign-in required", warned)),
    };
    // Never asked through a location prompt: without a name, the kind of link.
    let name = status
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty());
    let (title, kind) = match link {
        Link::Ethernet => ("Ethernet".to_owned(), None),
        Link::Wifi => (name.unwrap_or("Wi-Fi").to_owned(), Some("Wi-Fi")),
        Link::Cellular => (name.unwrap_or("Cellular").to_owned(), Some("Cellular")),
        Link::Other | Link::None => (name.unwrap_or("Network").to_owned(), None),
    };
    let mut facts: Vec<Fact> = kind.map(|kind| fact(kind, false)).into_iter().collect();
    let online = matches!(condition, Condition::Online(_));
    facts.push(access);
    if let (true, Some(_), Some(bars)) = (online, kind, status.bars) {
        facts.push(fact(&format!("Signal {} of 5", bars.min(5)), false));
    }
    if status.vpn {
        facts.push(fact("VPN on", false));
    }
    if status.metered {
        facts.push(fact("Metered", false));
    }
    Some(Tip { title, facts })
}

/// What the Bar remembers of the `net` topic between two frames.
#[derive(Default)]
pub struct State {
    pub status: Option<NetStatus>,
    /// The last link seen was Ethernet: offline strikes it through rather than the Wi-Fi.
    wired: bool,
    /// Since when the connection is held without internet.
    warn_since: Option<Instant>,
    /// A frame is already asked for the end of the delay.
    pub wake_pending: bool,
    /// Hover generation of the chip (delay of its tooltip).
    pub tip_generation: u64,
    /// The tooltip shown, its anchor and its words: reopened when an event changes them.
    pub tip_shown: Option<(Anchor, Tip)>,
}

impl State {
    pub fn observe(&mut self, payload: &serde_json::Value, now: Instant) {
        self.status = NetStatus::from_payload(payload);
        let condition = Condition::of(self.status.as_ref());
        if let Condition::Online(link) | Condition::NoInternet(link) | Condition::SignIn(link) =
            condition
        {
            self.wired = link == Link::Ethernet;
        }
        if condition.warns() {
            self.warn_since.get_or_insert(now);
        } else {
            self.warn_since = None;
        }
    }

    pub fn condition(&self) -> Condition {
        Condition::of(self.status.as_ref())
    }

    /// Whether the dot shows at `now`, and how long until it does.
    pub fn warned(&self, now: Instant) -> (bool, Option<Duration>) {
        match self.warn_since {
            Some(since) => {
                let elapsed = now.saturating_duration_since(since);
                match WARN_DELAY
                    .checked_sub(elapsed)
                    .filter(|left| !left.is_zero())
                {
                    Some(left) => (false, Some(left)),
                    None => (true, None),
                }
            }
            None => (false, None),
        }
    }

    pub fn glyph(&self) -> NetGlyph {
        glyph(self.status.as_ref(), self.wired)
    }

    /// The tooltip at `now`: its warning waits for the same delay as the dot.
    pub fn tip(&self, now: Instant) -> Option<Tip> {
        tip(self.status.as_ref(), self.warned(now).0)
    }
}

/// Colours and measures of the chip for this frame.
pub struct Look {
    pub text: Rgba,
    pub muted: Rgba,
    /// The `NET` label (`Theme::label`).
    pub label: Rgba,
    pub warn: Rgba,
    /// Shape and hover of the chip (`Bar::control`).
    pub control: crate::bar::Control,
    /// Side of the glyph (`RESOURCE_ICON`).
    pub icon: f32,
}

/// Leading of the chip: the live glyph, or the `NET` label.
pub enum Leading {
    Glyph(std::sync::Arc<gpui::Image>),
    Label,
}

/// Value of the chip in text: the rate (arrow and figure), a percentage, or a state word preceded
/// by the dot in `label` mode.
pub enum Value {
    Rate(&'static str, String),
    Text(String),
    Word { word: &'static str, dot: bool },
    Pending,
}

/// The chip with a text value, at the measures of `gauge_chip` (padding 8, gap 6, radius 8).
pub fn chip(id: String, look: &Look, leading: Leading, value: Value) -> gpui::Stateful<gpui::Div> {
    let color = crate::dock_theme::color;
    let leading = match leading {
        Leading::Glyph(image) => gpui::img(image)
            .flex_none()
            .size(px(look.icon))
            .into_any_element(),
        Leading::Label => div()
            .text_color(color(look.label))
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .child("NET")
            .into_any_element(),
    };
    let value = match value {
        Value::Rate(arrow, rate) => div()
            .flex()
            .gap(px(3.))
            .min_w(px(RATE_WIDTH))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .text_color(color(look.muted))
                    .font_weight(FontWeight::MEDIUM)
                    .child(arrow),
            )
            .child(div().text_color(color(look.text)).child(rate))
            .into_any_element(),
        Value::Text(text) => div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(look.text))
            .child(text)
            .into_any_element(),
        Value::Word { word, dot } => div()
            .flex()
            .items_center()
            .gap(px(6.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(look.muted))
            .when(dot, |row| {
                row.child(
                    div()
                        .flex_none()
                        .size(px(6.))
                        .rounded_full()
                        .bg(color(look.warn)),
                )
            })
            .child(word)
            .into_any_element(),
        Value::Pending => div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color(look.muted))
            .child("—")
            .into_any_element(),
    };
    div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .gap(px(6.))
        .map(|chip| look.control.apply(chip))
        .child(leading)
        .child(value)
}

/// Tooltip type scale, that of the update item's (`bar_update`): title 12 semibold, note 11,
/// padding 12 / 8, 4 between the lines, lines of 16.
const TIP_TITLE_SIZE: f32 = 12.;
const TIP_NOTE_SIZE: f32 = 11.;
const TIP_LINE: f32 = 16.;
const TIP_PAD_X: f32 = 12.;
const TIP_PAD_Y: f32 = 8.;
const TIP_GAP: f32 = 4.;

struct TipView {
    tip: Tip,
    warn: Rgba,
}

impl Render for TipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let mut note = div()
            .flex()
            .gap(px(4.))
            .text_size(px(TIP_NOTE_SIZE))
            .line_height(px(TIP_LINE))
            .text_color(color(theme.muted));
        for (index, fact) in self.tip.facts.iter().enumerate() {
            if index > 0 {
                note = note.child("·");
            }
            note = note.child(
                div()
                    .when(fact.warn, |text| text.text_color(color(self.warn)))
                    .child(SharedString::from(fact.text.clone())),
            );
        }
        crate::popup::shell().child(
            div()
                .px(px(TIP_PAD_X))
                .py(px(TIP_PAD_Y))
                .flex()
                .flex_col()
                .gap(px(TIP_GAP))
                .whitespace_nowrap()
                .child(
                    div()
                        .text_size(px(TIP_TITLE_SIZE))
                        .line_height(px(TIP_LINE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(theme.strong))
                        .child(SharedString::from(self.tip.title.clone())),
                )
                .child(note),
        )
    }
}

/// Opens the tooltip centred below (or above) the chip, in place of its own if already open.
pub fn open_tip(cx: &mut App, anchor: Anchor, tip: Tip, warn: Rgba) {
    let (width, height) = crate::bar_update::tip_size(&tip.title, &tip.note());
    let theme = crate::popup_theme::current();
    let bounds = anchor.place(
        Align::Center,
        gpui::size(px(width), px(height)),
        theme.flyout_anchor_gap,
        theme.flyout_screen_margin,
    );
    crate::popup::open_popup_with(
        cx,
        TIP_OWNER.to_owned(),
        Kind::Flyout,
        bounds,
        Some(anchor.trigger()),
        false,
        move |_, _| TipView { tip, warn },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status(value: serde_json::Value) -> NetStatus {
        NetStatus::from_payload(&value).expect("status")
    }

    #[test]
    fn the_glyph_follows_the_link_and_the_signal() {
        let wifi = |bars| status(json!({ "link": "wifi", "access": "internet", "bars": bars }));
        let arcs_of = |bars| match glyph(Some(&wifi(bars)), false) {
            NetGlyph::Wifi { arcs } => arcs,
            other => panic!("{other:?}"),
        };
        assert_eq!([0, 1, 2, 3, 4, 5].map(arcs_of), [0, 1, 1, 2, 2, 3]);
        let unknown_signal = status(json!({ "link": "wifi", "access": "local" }));
        assert_eq!(
            glyph(Some(&unknown_signal), false),
            NetGlyph::Wifi { arcs: 3 }
        );
        let ethernet = status(json!({ "link": "ethernet", "access": "constrained" }));
        assert_eq!(glyph(Some(&ethernet), false), NetGlyph::Ethernet);
        let cellular = status(json!({ "link": "cellular", "access": "internet" }));
        assert_eq!(glyph(Some(&cellular), false), NetGlyph::Static);
        assert_eq!(glyph(None, false), NetGlyph::Static);
    }

    #[test]
    fn offline_strikes_the_last_link_and_airplane_is_a_choice() {
        let offline = status(json!({ "link": "none", "access": "none", "online": false }));
        assert_eq!(
            glyph(Some(&offline), true),
            NetGlyph::Offline { wired: true }
        );
        assert_eq!(
            glyph(Some(&offline), false),
            NetGlyph::Offline { wired: false }
        );
        let airplane = status(json!({ "link": "none", "access": "none", "airplane": true }));
        assert_eq!(glyph(Some(&airplane), true), NetGlyph::Airplane);
        // With a cable in airplane mode, the chip shows Ethernet, as Windows does.
        let cabled = status(json!({ "link": "ethernet", "access": "internet", "airplane": true }));
        assert_eq!(glyph(Some(&cabled), false), NetGlyph::Ethernet);
        // An older core says only `online`.
        let older = status(json!({ "pct": 3, "online": false }));
        assert_eq!(Condition::of(Some(&older)), Condition::Offline);
        assert!(muted(Condition::Offline) && !muted(Condition::Online(Link::Wifi)));
    }

    #[test]
    fn the_state_remembers_the_last_link() {
        let now = Instant::now();
        let mut state = State::default();
        state.observe(&json!({ "link": "ethernet", "access": "internet" }), now);
        state.observe(&json!({ "link": "none", "access": "none" }), now);
        assert_eq!(state.glyph(), NetGlyph::Offline { wired: true });
        state.observe(&json!({ "link": "wifi", "access": "internet" }), now);
        state.observe(&json!({ "link": "none", "access": "none" }), now);
        assert_eq!(state.glyph(), NetGlyph::Offline { wired: false });
    }

    #[test]
    fn the_dot_waits_four_seconds_and_leaves_at_once() {
        let start = Instant::now();
        let local = json!({ "link": "wifi", "access": "local" });
        let mut state = State::default();
        state.observe(&local, start);
        assert_eq!(state.warned(start), (false, Some(WARN_DELAY)));
        let later = start + Duration::from_millis(1500);
        state.observe(&local, later);
        assert_eq!(
            state.warned(later),
            (false, Some(Duration::from_millis(2500)))
        );
        // The captive portal continues the same wait.
        let at = start + WARN_DELAY;
        state.observe(&json!({ "link": "wifi", "access": "constrained" }), at);
        assert_eq!(state.warned(at), (true, None));
        // Internet back: the dot leaves at once, and a new loss waits again.
        state.observe(&json!({ "link": "wifi", "access": "internet" }), at);
        assert_eq!(state.warned(at), (false, None));
        state.observe(&local, at);
        assert_eq!(state.warned(at), (false, Some(WARN_DELAY)));
        // Offline never warns.
        state.observe(&json!({ "link": "none", "access": "none" }), at);
        assert_eq!(state.warned(at + WARN_DELAY), (false, None));
    }

    #[test]
    fn tooltips_name_the_connection_then_the_facts() {
        let lines = |value| {
            let tip = tip(Some(&status(value)), true).expect("tip");
            (tip.title.clone(), tip.note())
        };
        assert_eq!(
            lines(json!({ "link": "ethernet", "access": "internet", "name": "Network 3" })),
            ("Ethernet".into(), "Internet access".into())
        );
        assert_eq!(
            lines(json!({ "link": "wifi", "access": "internet", "bars": 4, "name": "Home-5G" })),
            (
                "Home-5G".into(),
                "Wi-Fi · Internet access · Signal 4 of 5".into()
            )
        );
        assert_eq!(
            lines(json!({ "link": "wifi", "access": "local", "bars": 4, "name": " " })),
            ("Wi-Fi".into(), "Wi-Fi · No internet access".into())
        );
        assert_eq!(
            lines(json!({ "link": "wifi", "access": "constrained", "name": "TRAIN_WIFI" })),
            ("TRAIN_WIFI".into(), "Wi-Fi · Sign-in required".into())
        );
        assert_eq!(
            lines(
                json!({ "link": "ethernet", "access": "internet", "vpn": true, "metered": true })
            ),
            (
                "Ethernet".into(),
                "Internet access · VPN on · Metered".into()
            )
        );
        assert_eq!(
            lines(json!({ "link": "none", "access": "none", "online": false })),
            ("Not connected".into(), "No network connection".into())
        );
        assert_eq!(
            lines(json!({ "link": "none", "access": "none", "airplane": true })),
            (
                "Airplane mode".into(),
                "Wireless connections are off".into()
            )
        );
        // Only the missing internet is said in --warn.
        let local = status(json!({ "link": "wifi", "access": "local" }));
        let warned = tip(Some(&local), true).unwrap();
        assert_eq!(
            warned
                .facts
                .iter()
                .map(|fact| fact.warn)
                .collect::<Vec<_>>(),
            [false, true]
        );
        // Nothing before the core has spoken, nor from an older core still online.
        assert_eq!(tip(None, true), None);
        assert_eq!(tip(Some(&status(json!({ "pct": 3 }))), true), None);
    }

    #[test]
    fn value_words_and_rates() {
        let wifi = Link::Wifi;
        assert_eq!(value_word(Condition::Offline, false, true), Some("offline"));
        assert_eq!(
            value_word(Condition::Airplane, false, false),
            Some("airplane")
        );
        assert_eq!(value_word(Condition::NoInternet(wifi), false, false), None);
        assert_eq!(
            value_word(Condition::NoInternet(wifi), true, false),
            Some("no internet")
        );
        assert_eq!(value_word(Condition::NoInternet(wifi), true, true), None);
        assert_eq!(
            value_word(Condition::SignIn(wifi), true, false),
            Some("sign-in")
        );
        assert_eq!(
            rate(&status(json!({ "down": 860_160, "up": 63_488 }))),
            ("↓", "840 KB/s".into())
        );
        assert_eq!(
            rate(&status(json!({ "down": 10, "up": 2048 }))),
            ("↑", "2 KB/s".into())
        );
        assert_eq!(
            headline(Condition::NoInternet(wifi), true),
            Some(("No internet", true))
        );
        assert_eq!(headline(Condition::Unknown, true), None);
    }

    #[test]
    fn the_tooltip_and_the_headline_stay_neutral_while_the_delay_runs() {
        let start = Instant::now();
        let mut state = State::default();
        state.observe(&json!({ "link": "wifi", "access": "local" }), start);
        let warn_of = |tip: Option<Tip>| {
            tip.expect("tip")
                .facts
                .iter()
                .map(|fact| fact.warn)
                .collect::<Vec<_>>()
        };
        // Same words, no `--warn` yet: nothing blinks during the probe of Windows.
        let during = start + Duration::from_secs(1);
        assert_eq!(warn_of(state.tip(during)), [false, false]);
        assert_eq!(
            state.tip(during).unwrap().note(),
            "Wi-Fi · No internet access"
        );
        assert_eq!(
            headline(state.condition(), state.warned(during).0),
            Some(("No internet", false))
        );
        // The delay over, the dot, the tooltip and the headline turn together.
        let after = start + WARN_DELAY;
        assert_eq!(warn_of(state.tip(after)), [false, true]);
        assert_eq!(
            headline(state.condition(), state.warned(after).0),
            Some(("No internet", true))
        );
        // The captive portal is held to the same delay.
        state.observe(&json!({ "link": "wifi", "access": "constrained" }), during);
        assert_eq!(warn_of(state.tip(during)), [false, false]);
        assert_eq!(warn_of(state.tip(after)), [false, true]);
    }
}

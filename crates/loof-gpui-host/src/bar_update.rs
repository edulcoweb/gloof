//! Update item of the Bar: a download glyph and its dot, at the very end of the right
//! zone, after the systray. Hard-coded, neither a module nor an option: it exists only while the
//! core announces an update (topic `update_offer`, pushed to the first Status bar of the main
//! screen only). It calls (the dot) for an offered version, a failure or a single rollback; it
//! stays during the download and the preparation, without dot or cross, its tooltip carrying the
//! progress (lesson from Zed: without it, one leaves gloof). The same item stands for the Theme
//! updates waiting in Settings › Updates, with an `info` dot; a version of gloof comes first.
//!
//! This module holds what is decided without a window: reading the event, the schedule of the
//! pulses, texts, commands and menu. `bar.rs` wires the mouse, the popups and the binding to it.

use std::time::Instant;

use gpui::{
    App, BoxShadow, Context, FontWeight, SharedString, Stateful, Window, div, point, prelude::*, px,
};
use loof_ipc::update::{
    OfferDismiss, OfferEvent, OfferState, ThemeWaiting, ThemesDismiss, UpdateOffer, method,
    size_label,
};
use loof_style::Rgba;
use serde_json::{Value, json};

use crate::popup::{Align, Anchor, Commands, MenuEntry};
use crate::popup_theme::Kind;

/// Probe keys of the item and of its cross, to anchor the tooltip and the menu.
pub const KEY: &str = "bar-update";
pub const CLOSE_KEY: &str = "bar-update-close";
/// Owner of the tooltip popup: the hover closes only its own.
pub const TIP_OWNER: &str = "bar-update-tip";

/// Period of a pulse, slower than the attention glow of the Dock: an update waits, it does not
/// press.
pub const PERIOD: f32 = 2.2;
/// Pulses when a new version appears, then one on each pointer entry.
pub const APPEARANCE_CYCLES: u32 = 3;
pub const HOVER_CYCLES: u32 = 1;

pub const GLYPH: f32 = 14.;
const DOT_SIZE: f32 = 6.;
const CLOSE: f32 = 18.;

/// Tooltip (typography scale of the design system): the title at the `body` size (12), the second
/// line at the `small` size (11), 12 px of side padding, 8 px of vertical padding and 4 px between
/// the two lines, line heights on the 4 px grid.
const TIP_TITLE_SIZE: f32 = 12.;
const TIP_NOTE_SIZE: f32 = 11.;
const TIP_LINE: f32 = 16.;
const TIP_PAD_X: f32 = 12.;
const TIP_PAD_Y: f32 = 8.;
const TIP_GAP: f32 = 4.;

// The call (mock-up): the dot rests on `palette.primary.500`, the anchor; only its
// halo is `palette.primary.200`, always pulsed, removed under reduced motion. Both are read from
// the active Theme (`popup_theme::current()`), never hard-coded.

/// What the hover explains: the item, or its cross.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tip {
    Offer,
    Dismiss,
}

/// What the item stands for: an update of gloof, with the Theme updates waiting beside it,
/// or Theme updates alone. A version of gloof comes first: its orchid dot is the call of the brand;
/// Theme updates alone have the `info` dot, the colour of a Theme update in Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    Gloof {
        offer: UpdateOffer,
        themes: Vec<ThemeWaiting>,
    },
    Themes(Vec<ThemeWaiting>),
}

impl From<UpdateOffer> for Shown {
    fn from(offer: UpdateOffer) -> Self {
        Self::Gloof {
            offer,
            themes: Vec::new(),
        }
    }
}

/// The colour of the dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    /// `primary`, its halo `primary-200`: a version of gloof.
    Gloof,
    /// `info`, its halo `info`: Theme updates alone.
    Theme,
}

impl Shown {
    /// What an event shows; `None` when it shows nothing.
    pub fn from_event(event: OfferEvent) -> Option<Self> {
        match event.offer {
            Some(offer) => Some(Self::Gloof {
                offer,
                themes: event.themes,
            }),
            None if !event.themes.is_empty() => Some(Self::Themes(event.themes)),
            None => None,
        }
    }

    /// The update of gloof, if the item stands for one.
    pub fn gloof(&self) -> Option<&UpdateOffer> {
        match self {
            Self::Gloof { offer, .. } => Some(offer),
            Self::Themes(_) => None,
        }
    }

    /// The item calls (its dot, its pulses, its cross): Theme updates always wait for an answer;
    /// an update of gloof does, unless it runs.
    pub fn calls(&self) -> bool {
        self.gloof().is_none_or(|offer| offer.state.calls())
    }

    pub fn dot(&self) -> Dot {
        match self {
            Self::Gloof { .. } => Dot::Gloof,
            Self::Themes(_) => Dot::Theme,
        }
    }

    /// The same item as `other`: the same version of gloof, or the same Theme updates. Another one
    /// starts over with its three pulses.
    fn same_item(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Gloof { offer: a, .. }, Self::Gloof { offer: b, .. }) => a.version == b.version,
            (Self::Themes(a), Self::Themes(b)) => a == b,
            _ => false,
        }
    }

    /// Title and second (muted) line of the tooltip.
    pub fn lines(&self, tip: Tip) -> (String, String) {
        match self {
            Self::Gloof { offer, themes } => {
                let (title, note) = tip_lines(tip, offer);
                let note = match (tip, offer.state, themes.as_slice()) {
                    (Tip::Offer, OfferState::Available, [only]) => {
                        format!("Open Updates · {} also has a new version", only.name)
                    }
                    (Tip::Offer, OfferState::Available, many) if !many.is_empty() => {
                        format!(
                            "Open Updates · {} Themes also have a new version",
                            many.len()
                        )
                    }
                    _ => note.to_owned(),
                };
                (title, note)
            }
            Self::Themes(themes) => theme_lines(tip, themes),
        }
    }

    /// Click on the cross: hide what the item shows.
    pub fn dismiss_command(&self) -> (&'static str, Value) {
        match self {
            Self::Gloof { offer, .. } => dismiss_command(offer),
            Self::Themes(themes) => (
                method::THEMES_DISMISS,
                serde_json::to_value(ThemesDismiss {
                    themes: themes.clone(),
                })
                .unwrap_or_else(|_| json!({})),
            ),
        }
    }

    /// Right-click menu.
    pub fn menu(&self) -> Vec<MenuEntry> {
        match self {
            Self::Gloof { offer, themes } => {
                let mut entries = menu(offer);
                if let Some(MenuEntry::Note(note)) = entries.last_mut()
                    && !themes.is_empty()
                {
                    note.push_str(&format!(" · {}", themes_count(themes.len())));
                }
                entries
            }
            Self::Themes(themes) => {
                let commands = |command: (&'static str, Value)| -> Commands { vec![command] };
                vec![
                    MenuEntry::action("Open Updates", commands(open_command())),
                    MenuEntry::action(HIDE_THEMES, commands(self.dismiss_command())),
                    MenuEntry::Separator,
                    MenuEntry::Note(theme_names(themes)),
                ]
            }
        }
    }
}

/// The cross and the menu of Theme updates alone.
const HIDE_THEMES: &str = "Hide until a Theme has a new version";

fn themes_count(count: usize) -> String {
    if count == 1 {
        "1 Theme".to_owned()
    } else {
        format!("{count} Themes")
    }
}

/// A Theme and the gloof release that ships its update: `Daylight from gloof 0.1.0-beta.11`, the
/// name alone until the release is packaged.
fn theme_and_release(theme: &ThemeWaiting) -> String {
    if theme.version.trim().is_empty() {
        theme.name.clone()
    } else {
        format!("{} from gloof {}", theme.name, theme.version)
    }
}

/// The note of the menu: the Theme and its release, or the first three names.
fn theme_names(themes: &[ThemeWaiting]) -> String {
    match themes {
        [only] => theme_and_release(only),
        many => {
            let names: Vec<&str> = many
                .iter()
                .take(3)
                .map(|theme| theme.name.as_str())
                .collect();
            let more = many.len().saturating_sub(3);
            if more == 0 {
                names.join(", ")
            } else {
                format!("{} · {more} more", names.join(", "))
            }
        }
    }
}

/// Tooltip of Theme updates alone, in the words of the mark of Composition.
fn theme_lines(tip: Tip, themes: &[ThemeWaiting]) -> (String, String) {
    let one = themes.len() == 1;
    match (tip, themes) {
        (Tip::Offer, [only]) => (
            format!("An update of {} is available", theme_and_release(only)),
            "Open Updates to review it".to_owned(),
        ),
        (Tip::Offer, many) => (
            format!("{} have a new version", themes_count(many.len())),
            "Open Updates to review them".to_owned(),
        ),
        (Tip::Dismiss, _) => (
            HIDE_THEMES.to_owned(),
            if one {
                "Settings › Updates still shows it"
            } else {
                "Settings › Updates still shows them"
            }
            .to_owned(),
        ),
    }
}

/// What an `update_offer` event shows; nothing for a payload that is missing, unreadable, or
/// without anything to show. An update of gloof without a version is dropped, its Theme updates
/// kept.
pub fn decode(payload: &Value) -> Option<Shown> {
    let mut event = serde_json::from_value::<OfferEvent>(payload.clone()).ok()?;
    event.offer = event.offer.filter(|offer| !offer.version.trim().is_empty());
    Shown::from_event(event)
}

/// Title and second (muted) line of the tooltip: the title of the status block of the Updates
/// page, where gloof is always named, then what the click does.
pub fn tip_lines(tip: Tip, offer: &UpdateOffer) -> (String, &'static str) {
    let version = &offer.version;
    match (tip, offer.state) {
        (Tip::Offer, OfferState::Available) => (
            format!("gloof {version} is available"),
            "Open Updates to see what's new",
        ),
        (Tip::Offer, OfferState::Failed) => (
            "The gloof update didn't finish".to_owned(),
            "Open Updates to try again",
        ),
        (Tip::Offer, OfferState::RolledBack) => (
            format!("gloof {version} didn't start correctly"),
            "Open Updates to try again",
        ),
        (Tip::Offer, OfferState::Downloading { percent }) => (
            format!("Downloading gloof {version} \u{b7} {percent}%"),
            "Open Updates to follow it",
        ),
        (Tip::Offer, OfferState::Preparing) => (
            format!("Preparing gloof {version}"),
            "Open Updates to follow it",
        ),
        (Tip::Dismiss, _) => (
            "Hide until the next version".to_owned(),
            "Settings › Updates still shows it",
        ),
    }
}

/// Click on the item: Settings opens its Updates page.
pub fn open_command() -> (&'static str, Value) {
    (
        loof_ipc::system::method::OPEN_SETTINGS,
        json!({ "route": "updates" }),
    )
}

/// Click on the cross: hide until a more recent version.
pub fn dismiss_command(offer: &UpdateOffer) -> (&'static str, Value) {
    (
        method::OFFER_DISMISS,
        serde_json::to_value(OfferDismiss {
            version: offer.version.clone(),
        })
        .unwrap_or_else(|_| json!({})),
    )
}

/// Right-click menu: open Updates, hide (only on a call), then a non-actionable version line,
/// with the size written as everywhere in gloof.
pub fn menu(offer: &UpdateOffer) -> Vec<MenuEntry> {
    let commands = |command: (&'static str, Value)| -> Commands { vec![command] };
    let mut entries = vec![MenuEntry::action("Open Updates", commands(open_command()))];
    if offer.state.calls() {
        entries.push(MenuEntry::action(
            "Hide until the next version",
            commands(dismiss_command(offer)),
        ));
    }
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::Note(format!(
        "gloof {} · {}",
        offer.version,
        size_label(offer.size_bytes)
    )));
    entries
}

/// Opacity of the halo after `elapsed` seconds of a series of `cycles` pulses: a raised cosine,
/// from 0 to 1 then back to 0 each period. `None` once the series is over: nothing left to
/// animate.
pub fn glow(elapsed: f32, cycles: u32) -> Option<f32> {
    if !(0. ..cycles as f32 * PERIOD).contains(&elapsed) {
        return None;
    }
    let phase = (elapsed / PERIOD).fract();
    Some(0.5 - 0.5 * (phase * std::f32::consts::TAU).cos())
}

/// Series of pulses started at `start`.
#[derive(Clone, Copy, Debug)]
struct Pulse {
    start: Instant,
    cycles: u32,
}

impl Pulse {
    fn glow(&self, now: Instant) -> Option<f32> {
        glow(
            now.saturating_duration_since(self.start).as_secs_f32(),
            self.cycles,
        )
    }
}

/// The item as the Bar holds it: what it shows, its pulses and the hover.
#[derive(Clone, Debug)]
pub struct State {
    pub shown: Shown,
    pulse: Option<Pulse>,
    hovered: bool,
    close_hovered: bool,
}

impl State {
    /// An item that has just appeared: three pulses.
    pub fn new(shown: impl Into<Shown>, now: Instant) -> Self {
        Self {
            shown: shown.into(),
            pulse: Some(Pulse {
                start: now,
                cycles: APPEARANCE_CYCLES,
            }),
            hovered: false,
            close_hovered: false,
        }
    }

    /// New event from the core: nothing removes it, a new item (another version, other Theme
    /// updates) starts over with its three pulses, the same one stays in place (its size and state
    /// are updated); it also starts over with its three pulses when it calls again (a download
    /// that fails).
    pub fn apply(current: Option<Self>, shown: Option<Shown>, now: Instant) -> Option<Self> {
        match (current, shown) {
            (_, None) => None,
            (Some(mut state), Some(shown)) if state.shown.same_item(&shown) => {
                let calls_again = !state.shown.calls() && shown.calls();
                state.shown = shown;
                if calls_again {
                    state.pulse = Some(Pulse {
                        start: now,
                        cycles: APPEARANCE_CYCLES,
                    });
                }
                Some(state)
            }
            (_, Some(shown)) => Some(Self::new(shown, now)),
        }
    }

    /// The item calls: its dot, its pulses and its cross; not during an update.
    pub fn calls(&self) -> bool {
        self.shown.calls()
    }

    /// Opacity of the halo at `now`, `None` outside a pulse, without a call or under reduced
    /// motion.
    pub fn glow(&self, now: Instant, reduced: bool) -> Option<f32> {
        if reduced || !self.calls() {
            return None;
        }
        self.pulse.and_then(|pulse| pulse.glow(now))
    }

    pub fn hovered(&self) -> bool {
        self.hovered
    }

    pub fn close_hovered(&self) -> bool {
        self.close_hovered
    }

    /// Pointer entering or leaving the item. An entry starts a pulse, unless a series is still
    /// running: it does not skip.
    pub fn hover(&mut self, hovered: bool, now: Instant) {
        if hovered && !self.hovered && self.pulse.is_none_or(|pulse| pulse.glow(now).is_none()) {
            self.pulse = Some(Pulse {
                start: now,
                cycles: HOVER_CYCLES,
            });
        }
        self.hovered = hovered;
        if !hovered {
            self.close_hovered = false;
        }
    }

    /// The pointer on the cross, which exists only on a call.
    pub fn hover_close(&mut self, hovered: bool) {
        self.close_hovered = hovered && self.calls();
    }

    /// What the tooltip must say, `None` outside a hover.
    pub fn tip(&self) -> Option<Tip> {
        match (self.hovered, self.close_hovered) {
            (false, _) => None,
            (true, true) => Some(Tip::Dismiss),
            (true, false) => Some(Tip::Offer),
        }
    }
}

/// Width and height of the tooltip: the text, estimated per character, within the frame of a small
/// popup. A Bar is not as tall as a tooltip (its window is the strip): it goes through the popup
/// window, without taking the keyboard.
pub fn tip_size(title: &str, note: &str) -> (f32, f32) {
    let text = (title.chars().count() as f32 * 6.8).max(note.chars().count() as f32 * 6.2);
    let [top, right, bottom, left] = crate::popup::shell_insets();
    (
        text + left + right + 2. * TIP_PAD_X,
        top + bottom + 2. * TIP_PAD_Y + 2. * TIP_LINE + TIP_GAP,
    )
}

/// Content of the tooltip: the title, then the muted second line.
struct TipView {
    title: String,
    note: String,
}

impl Render for TipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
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
                        .child(SharedString::from(self.title.clone())),
                )
                .child(
                    div()
                        .text_size(px(TIP_NOTE_SIZE))
                        .line_height(px(TIP_LINE))
                        .text_color(color(theme.muted))
                        .child(SharedString::from(self.note.clone())),
                ),
        )
    }
}

/// Opens the tooltip of `tip` centred below (or above) the item, in place of its own if it is
/// already open.
pub fn open_tip(cx: &mut App, anchor: Anchor, tip: Tip, shown: &Shown) {
    let (title, note) = shown.lines(tip);
    let (width, height) = tip_size(&title, &note);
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
        move |_, _| TipView { title, note },
    );
}

/// Colours and measures of the item for this frame.
pub struct Look {
    pub text: Rgba,
    pub muted: Rgba,
    /// Shape and hover of the item (`Bar::control`).
    pub control: crate::bar::Control,
    pub reduced: bool,
}

/// The styled parts of the item; `bar.rs` adds probes, mouse and popups to them.
pub struct Parts {
    pub root: Stateful<gpui::Div>,
    pub glyph: gpui::AnyElement,
    pub close: Stateful<gpui::Div>,
}

/// Download glyph and dot (on a call), then the cross, whose place is always reserved.
pub fn parts(state: &State, look: &Look, glow: Option<f32>, scale: f32) -> Parts {
    let color = crate::dock_theme::color;
    let theme = crate::popup_theme::current();
    let mut glyph = div()
        .relative()
        .flex_none()
        .size(px(GLYPH))
        .child(gpui::img(crate::glyphs::download(look.text, GLYPH, scale)).size(px(GLYPH)));
    if state.calls() {
        let mut dot = div()
            .absolute()
            .top(px(-3.))
            .right(px(-4.))
            .size(px(DOT_SIZE))
            .rounded_full();
        // Orchid for a version of gloof, `info` for Theme updates alone.
        let (fill, halo) = match state.shown.dot() {
            Dot::Gloof => (theme.primary, theme.primary_attention),
            Dot::Theme => (theme.info, theme.info),
        };
        dot = dot.bg(color(fill));
        if let Some(opacity) = glow.filter(|_| !look.reduced) {
            dot = dot.shadow(vec![BoxShadow {
                color: color(Rgba {
                    a: 0.7 * opacity,
                    ..halo
                })
                .into(),
                offset: point(px(0.), px(0.)),
                blur_radius: px(6.),
                spread_radius: px(2. * opacity),
            }]);
        }
        glyph = glyph.child(dot);
    }
    let glyph = glyph.into_any_element();
    let hovered = state.hovered() && state.calls();
    let close_ink = if state.close_hovered() {
        look.text
    } else {
        look.muted
    };
    let close = div()
        .id(SharedString::from(CLOSE_KEY))
        .relative()
        .flex_none()
        .size(px(CLOSE))
        .ml(px(2.))
        .rounded(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(close_ink))
        // The place is always reserved: invisible outside a hover, nothing moves.
        .opacity(if hovered { 1. } else { 0. })
        .hover(|style| style.bg(gpui::rgba(0xffffff1f)))
        .child("✕");
    let root = div()
        .id(SharedString::from(KEY))
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .map(|item| look.control.apply(item));
    Parts { root, glyph, close }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn offer(version: &str) -> UpdateOffer {
        UpdateOffer {
            version: version.into(),
            size_bytes: 44_400_000,
            state: OfferState::Available,
        }
    }

    fn in_state(version: &str, state: OfferState) -> UpdateOffer {
        UpdateOffer {
            state,
            ..offer(version)
        }
    }

    #[test]
    fn the_offer_event_reads_an_offer_a_null_and_garbage() {
        let payload = json!({ "offer": { "version": "0.1.0-alpha.9", "size_bytes": 44_400_000 } });
        assert_eq!(decode(&payload), Some(offer("0.1.0-alpha.9").into()));
        assert_eq!(decode(&json!({ "offer": null })), None);
        assert_eq!(decode(&json!({})), None);
        assert_eq!(decode(&json!("nothing")), None);
        assert_eq!(decode(&json!({ "offer": { "version": 9 } })), None);
        assert_eq!(
            decode(&json!({ "offer": { "version": "  ", "size_bytes": 1 } })),
            None
        );
    }

    #[test]
    fn the_tip_says_the_title_of_the_updates_page_naming_gloof() {
        let lines = |state| tip_lines(Tip::Offer, &in_state("0.1.0-alpha.9", state));
        assert_eq!(
            lines(OfferState::Failed),
            (
                "The gloof update didn't finish".to_owned(),
                "Open Updates to try again"
            )
        );
        assert_eq!(
            lines(OfferState::RolledBack),
            (
                "gloof 0.1.0-alpha.9 didn't start correctly".to_owned(),
                "Open Updates to try again"
            )
        );
        assert_eq!(
            lines(OfferState::Downloading { percent: 40 }),
            (
                "Downloading gloof 0.1.0-alpha.9 \u{b7} 40%".to_owned(),
                "Open Updates to follow it"
            )
        );
        assert_eq!(
            lines(OfferState::Preparing),
            (
                "Preparing gloof 0.1.0-alpha.9".to_owned(),
                "Open Updates to follow it"
            )
        );
    }

    #[test]
    fn a_download_shows_no_call_nor_cross_and_a_failure_calls_again() {
        let start = Instant::now();
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        let downloading = in_state("1", OfferState::Downloading { percent: 5 });
        let mut state = State::apply(None, Some(downloading.into()), start).unwrap();
        assert!(!state.calls());
        assert_eq!(state.glow(at(PERIOD / 2.), false), None, "no dot, no halo");
        state.hover(true, at(1.));
        state.hover_close(true);
        assert_eq!(state.tip(), Some(Tip::Offer), "no cross to explain");
        // The download moves on: the same element, its progress.
        let state = State::apply(
            Some(state),
            Some(in_state("1", OfferState::Downloading { percent: 60 }).into()),
            at(30.),
        )
        .unwrap();
        assert_eq!(
            state.shown.gloof().map(|offer| offer.state),
            Some(OfferState::Downloading { percent: 60 })
        );
        // It fails: the call comes back, with its three pulses.
        let failed = State::apply(
            Some(state),
            Some(in_state("1", OfferState::Failed).into()),
            at(40.),
        )
        .unwrap();
        assert!(failed.calls());
        assert!(failed.glow(at(40. + PERIOD / 2.), false).unwrap() > 0.99);
        assert!(failed.glow(at(40. + PERIOD / 2.), true).is_none());
        // No "Hide" while it runs.
        let entries = menu(&in_state("1", OfferState::Preparing));
        assert_eq!(entries.len(), 3);
        assert!(matches!(&entries[0], MenuEntry::Action { label, .. } if label == "Open Updates"));
    }

    #[test]
    fn the_glow_is_a_raised_cosine_that_ends_where_it_starts() {
        assert_eq!(glow(0., 1), Some(0.));
        let middle = glow(PERIOD / 2., 1).unwrap();
        assert!((middle - 1.).abs() < 1e-5);
        let quarter = glow(PERIOD / 4., 1).unwrap();
        assert!((quarter - 0.5).abs() < 1e-5);
        // Just before the end it is back near 0, so the stop is not seen.
        assert!(glow(PERIOD - 0.01, 1).unwrap() < 0.001);
    }

    #[test]
    fn three_cycles_when_the_offer_appears_then_still() {
        let start = Instant::now();
        let state = State::new(offer("1"), start);
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        for cycle in 0..3 {
            let base = cycle as f32 * PERIOD;
            assert!(state.glow(at(base + PERIOD / 2.), false).unwrap() > 0.99);
        }
        assert!(state.glow(at(3. * PERIOD - 0.001), false).unwrap() < 0.001);
        assert_eq!(state.glow(at(3. * PERIOD), false), None);
        assert_eq!(state.glow(at(60.), false), None);
    }

    #[test]
    fn the_pointer_entering_pulses_once_and_never_cuts_a_series() {
        let start = Instant::now();
        let at = |seconds: f32| start + Duration::from_secs_f32(seconds);
        let mut state = State::new(offer("1"), start);
        state.pulse = None;
        state.hover(true, at(10.));
        assert!(state.glow(at(10. + PERIOD / 2.), false).unwrap() > 0.99);
        assert_eq!(state.glow(at(10. + PERIOD + 0.05), false), None);
        // Leaving and entering again, after the cycle: one more.
        state.hover(false, at(13.));
        state.hover(true, at(20.));
        assert!(state.glow(at(20. + PERIOD / 2.), false).unwrap() > 0.99);
        // Entering during the appearance series does not restart anything.
        let mut fresh = State::new(offer("1"), start);
        fresh.hover(true, at(1.));
        let before = fresh.glow(at(1.5), false);
        assert_eq!(before, State::new(offer("1"), start).glow(at(1.5), false));
        assert!(fresh.glow(at(3. * PERIOD - 0.5), false).is_some());
        assert_eq!(fresh.glow(at(3. * PERIOD + 0.1), false), None);
    }

    #[test]
    fn nothing_pulses_under_reduced_motion() {
        let start = Instant::now();
        let state = State::new(offer("1"), start);
        assert_eq!(
            state.glow(start + Duration::from_secs_f32(PERIOD / 2.), true),
            None
        );
    }

    #[test]
    fn a_new_version_pulses_again_the_same_one_does_not() {
        let start = Instant::now();
        let later = start + Duration::from_secs(100);
        let state = State::apply(None, Some(offer("1").into()), start);
        assert_eq!(state.as_ref().map(|s| s.glow(start, false)), Some(Some(0.)));
        // Same version, bigger download: no new pulses.
        let same = State::apply(
            state.clone(),
            Some(
                UpdateOffer {
                    size_bytes: 5,
                    ..offer("1")
                }
                .into(),
            ),
            later,
        )
        .unwrap();
        assert_eq!(same.shown.gloof().unwrap().size_bytes, 5);
        assert_eq!(same.glow(later, false), None);
        // A more recent version starts over.
        let newer = State::apply(Some(same.clone()), Some(offer("2").into()), later).unwrap();
        assert_eq!(newer.shown.gloof().unwrap().version, "2");
        assert_eq!(newer.glow(later, false), Some(0.));
        assert!(
            newer
                .glow(later + Duration::from_secs_f32(PERIOD / 2.), false)
                .unwrap()
                > 0.99
        );
        // The core withdraws it.
        assert!(State::apply(Some(newer), None, later).is_none());
        assert!(State::apply(None, None, later).is_none());
    }

    #[test]
    fn the_tip_follows_the_hovered_part() {
        let now = Instant::now();
        let mut state = State::new(offer("0.1.0-alpha.9"), now);
        assert_eq!(state.tip(), None);
        state.hover(true, now);
        assert_eq!(state.tip(), Some(Tip::Offer));
        state.hover_close(true);
        assert_eq!(state.tip(), Some(Tip::Dismiss));
        state.hover(false, now);
        assert_eq!(state.tip(), None);
        assert!(!state.close_hovered());
        assert_eq!(
            tip_lines(Tip::Offer, state.shown.gloof().unwrap()),
            (
                "gloof 0.1.0-alpha.9 is available".to_owned(),
                "Open Updates to see what's new"
            )
        );
        assert_eq!(
            tip_lines(Tip::Dismiss, state.shown.gloof().unwrap()),
            (
                "Hide until the next version".to_owned(),
                "Settings › Updates still shows it"
            )
        );
    }

    #[test]
    fn the_commands_open_the_updates_route_and_dismiss_the_shown_version() {
        assert_eq!(
            open_command(),
            ("system.open_settings", json!({ "route": "updates" }))
        );
        assert_eq!(
            dismiss_command(&offer("0.1.0-alpha.9")),
            (
                "update.offer.dismiss",
                json!({ "version": "0.1.0-alpha.9" })
            )
        );
    }

    #[test]
    fn the_menu_opens_hides_and_names_the_download() {
        let entries = menu(&offer("0.1.0-alpha.9"));
        assert_eq!(entries.len(), 4);
        let MenuEntry::Action {
            label, commands, ..
        } = &entries[0]
        else {
            panic!("action expected");
        };
        assert_eq!(label, "Open Updates");
        assert_eq!(commands, &vec![open_command()]);
        let MenuEntry::Action {
            label, commands, ..
        } = &entries[1]
        else {
            panic!("action expected");
        };
        assert_eq!(label, "Hide until the next version");
        assert_eq!(commands, &vec![dismiss_command(&offer("0.1.0-alpha.9"))]);
        assert_eq!(entries[2], MenuEntry::Separator);
        assert_eq!(
            entries[3],
            MenuEntry::Note("gloof 0.1.0-alpha.9 · 42.3 MB".to_owned())
        );
    }

    fn theme(name: &str, version: &str) -> ThemeWaiting {
        ThemeWaiting {
            id: name.to_lowercase(),
            name: name.into(),
            version: version.into(),
        }
    }

    #[test]
    fn the_offer_event_reads_theme_updates_alone_or_beside_gloof() {
        let daylight = theme("Daylight", "1.1.0");
        let alone = json!({ "offer": null, "themes": [{ "id": "daylight", "name": "Daylight", "version": "1.1.0" }] });
        assert_eq!(decode(&alone), Some(Shown::Themes(vec![daylight.clone()])));
        let both = json!({
            "offer": { "version": "0.2.0", "size_bytes": 1 },
            "themes": [{ "id": "daylight", "name": "Daylight", "version": "1.1.0" }]
        });
        let shown = decode(&both).unwrap();
        assert_eq!(
            shown.gloof().map(|offer| offer.version.as_str()),
            Some("0.2.0")
        );
        assert_eq!(shown.dot(), Dot::Gloof, "gloof comes first");
        // A broken update of gloof does not hide the Theme updates.
        let broken = json!({
            "offer": { "version": " ", "size_bytes": 1 },
            "themes": [{ "id": "daylight", "name": "Daylight", "version": "1.1.0" }]
        });
        assert_eq!(decode(&broken), Some(Shown::Themes(vec![daylight])));
        assert_eq!(decode(&json!({ "offer": null, "themes": [] })), None);
    }

    #[test]
    fn theme_updates_alone_call_with_the_info_dot_and_their_own_words() {
        let one = Shown::Themes(vec![theme("Daylight", "0.1.0-beta.11")]);
        assert!(one.calls());
        assert_eq!(one.dot(), Dot::Theme);
        assert_eq!(
            one.lines(Tip::Offer),
            (
                "An update of Daylight from gloof 0.1.0-beta.11 is available".to_owned(),
                "Open Updates to review it".to_owned()
            )
        );
        // Until its release is packaged, the update has none to say.
        let unreleased = Shown::Themes(vec![theme("Daylight", "")]);
        assert_eq!(
            unreleased.lines(Tip::Offer).0,
            "An update of Daylight is available"
        );
        assert_eq!(unreleased.menu()[3], MenuEntry::Note("Daylight".to_owned()));
        assert_eq!(
            one.lines(Tip::Dismiss),
            (
                "Hide until a Theme has a new version".to_owned(),
                "Settings › Updates still shows it".to_owned()
            )
        );
        let four = Shown::Themes(vec![
            theme("Daylight", "1.1.0"),
            theme("Nocturne", "2.0.0"),
            theme("Paper", "1.3.0"),
            theme("Slate", "1.0.1"),
        ]);
        assert_eq!(
            four.lines(Tip::Offer),
            (
                "4 Themes have a new version".to_owned(),
                "Open Updates to review them".to_owned()
            )
        );
        let entries = four.menu();
        assert_eq!(entries.len(), 4);
        assert!(
            matches!(&entries[0], MenuEntry::Action { label, commands, .. }
            if label == "Open Updates" && commands == &vec![open_command()])
        );
        assert!(matches!(&entries[1], MenuEntry::Action { label, .. }
            if label == "Hide until a Theme has a new version"));
        assert_eq!(
            entries[3],
            MenuEntry::Note("Daylight, Nocturne, Paper · 1 more".to_owned())
        );
        assert_eq!(
            one.menu()[3],
            MenuEntry::Note("Daylight from gloof 0.1.0-beta.11".to_owned())
        );
    }

    #[test]
    fn the_cross_of_theme_updates_hides_the_ones_it_showed() {
        let daylight = theme("Daylight", "1.1.0");
        assert_eq!(
            Shown::Themes(vec![daylight]).dismiss_command(),
            (
                "update.offer.dismiss_themes",
                json!({ "themes": [{ "id": "daylight", "name": "Daylight", "version": "1.1.0" }] })
            )
        );
        assert_eq!(
            Shown::from(offer("0.2.0")).dismiss_command(),
            dismiss_command(&offer("0.2.0"))
        );
    }

    #[test]
    fn beside_gloof_the_tip_and_the_menu_count_the_themes() {
        let both = Shown::Gloof {
            offer: offer("0.1.0-alpha.9"),
            themes: vec![theme("Daylight", "1.1.0"), theme("Paper", "1.3.0")],
        };
        assert_eq!(
            both.lines(Tip::Offer),
            (
                "gloof 0.1.0-alpha.9 is available".to_owned(),
                "Open Updates · 2 Themes also have a new version".to_owned()
            )
        );
        let one = Shown::Gloof {
            offer: offer("0.1.0-alpha.9"),
            themes: vec![theme("Daylight", "1.1.0")],
        };
        assert_eq!(
            one.lines(Tip::Offer).1,
            "Open Updates · Daylight also has a new version"
        );
        // A download of gloof says only its progress.
        let running = Shown::Gloof {
            offer: in_state("1", OfferState::Preparing),
            themes: vec![theme("Daylight", "1.1.0")],
        };
        assert_eq!(running.lines(Tip::Offer).1, "Open Updates to follow it");
        assert!(!running.calls());
        assert_eq!(
            both.menu()[3],
            MenuEntry::Note("gloof 0.1.0-alpha.9 · 42.3 MB · 2 Themes".to_owned())
        );
    }

    #[test]
    fn other_theme_updates_pulse_again_the_same_ones_do_not() {
        let start = Instant::now();
        let later = start + Duration::from_secs(100);
        let daylight = Shown::Themes(vec![theme("Daylight", "1.1.0")]);
        let state = State::apply(None, Some(daylight.clone()), start);
        let same = State::apply(state, Some(daylight), later).unwrap();
        assert_eq!(same.glow(later, false), None);
        let more = Shown::Themes(vec![theme("Daylight", "1.1.0"), theme("Paper", "1.3.0")]);
        let again = State::apply(Some(same), Some(more), later).unwrap();
        assert_eq!(again.glow(later, false), Some(0.));
        // gloof arrives: another item, three pulses, its orchid dot.
        let gloof = State::apply(Some(again), Some(offer("0.2.0").into()), later).unwrap();
        assert_eq!(gloof.shown.dot(), Dot::Gloof);
        assert_eq!(gloof.glow(later, false), Some(0.));
    }
}

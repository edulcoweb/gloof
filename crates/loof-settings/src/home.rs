//! Home (the Overview): one screen, what is on the
//! desktop and the way into the editor. **Nothing here sets anything**: Carve edits the desktop, the
//! Library holds what is installed. Home only moves, sets apart, duplicates and removes the objects
//! of its map, in the draft ([`crate::home_gestures`]).
//!
//! - *The status*: two lines at the top, `gloof` (its version and the state of the updates, which
//!   lead to Updates) and `Windows` (how gloof lives with it, which leads to the part of System of
//!   the same name). They say the state that is saved; nothing here is a control.
//! - *The screen map*: the objects of each screen. A click opens one in Carve; a right click opens
//!   its menu, and a drag puts it on another edge or another screen. It takes the height
//!   the window leaves, from [`MIN_MAP_HEIGHT`] to [`MAX_MAP_HEIGHT`], so that nothing is empty
//!   under the list. The objects on no screen are set apart under it, in a strip per reason:
//!   `Display not available` and `In standby`, by choice.
//! - *On your desktop*: four synthetic cards, each a count or a name (the base Theme, the layers,
//!   the Effects that are on, the Modules the Status bars and Docks use). Home is an overview, so a
//!   click stays in Settings: each card opens the Library on the tab of its object, filtered to
//!   `In use`. Carve is entered from the plan above, whose job it is.
//! - *The health* is on the foot of the sidebar ([`Shell::render_health_foot`]), on every page. A
//!   stopped desktop still shows the `Desktop not running` banner here, whose button opens
//!   `Troubleshooting` on `Restart gloof`: System needs no desktop.
//!
//! The data comes from the model (`loof_settings_model::overview`): here we only draw it. The one
//! thing the model cannot know is whether the desktop runs; the system says so, and the answer is
//! kept for a few seconds so that painting stays cheap ([`desktop_state`]).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, SharedString, Styled, div, prelude::*, px, relative,
};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{FocusNext, FocusPrev, activatable_row, focus_ring};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::interaction::event_is_activation;
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, mix_hsla, parse_hex};
use loof_gpui_kit::tooltip::tooltip_text;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::catalog::{self, UsageFilter};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::overview::{
    self as data, CoreState, DesktopState, HealthInput, MapObject, ScreenMap, Summary, Tone,
};
use loof_settings_model::route::{Element, LibraryTab, Route};

use crate::advanced::Tool;
use crate::app::Shell;
use crate::home_status::{self, StatusRow, Tone as LineTone};
use crate::model::Link;
use crate::section::{PAGE_BOTTOM, PAGE_TOP};

/// How many columns the cards under the map have: four from [`FOUR_COLUMNS_FROM`] of column, two
/// below. The room between two columns is [`LIST_GAP`] (that of the two rows of the status, which
/// the two columns of a narrow page sit under), tightened to [`CARD_GAP`] on four columns.
const LIST_COLUMNS: usize = 4;
const LIST_COLUMNS_NARROW: usize = 2;
const LIST_GAP: f32 = 20.;
const CARD_GAP: f32 = 8.;
/// The room inside a card, between its tile, its name and its chevron.
const CARD_INNER_GAP: f32 = 8.;
/// From this width of the column of the page, the cards have four columns; below it, two.
const FOUR_COLUMNS_FROM: f32 = 640.;
/// The height of a row, of the status or of the list.
pub(crate) const ROW_HEIGHT: f32 = 50.;
/// The square at the head of a row.
const TILE: f32 = 34.;
/// What the title of the list takes, with its rule.
pub(crate) const LIST_HEAD: f32 = 32.;
/// The space between the blocks of the page.
pub(crate) const PAGE_GAP: f32 = 16.;
/// The plan takes the height that is left, between these two: a window this short lets the page
/// scroll, a tall one leaves its room under the list rather than stretching the map.
const MIN_MAP_HEIGHT: f32 = 200.;
const MAX_MAP_HEIGHT: f32 = 300.;
/// What the line under the map takes.
pub(crate) const NOTE_ROOM: f32 = 26.;
/// What the `Desktop not running` banner takes with the gap under it, when it shows: its title and
/// one line of text (56.8 px), and [`PAGE_GAP`].
const BANNER_ROOM: f32 = 72.;
/// The lines of the crash banner's text at the opening width.
const CRASH_BANNER_LINES: usize = 2;
/// What a second line of its text adds: a line of 11 px text (17.4 px) and what the rounding of the
/// banner's height takes (measured: two lines make 75 px).
const BANNER_LINE: f32 = 18.4;
/// What the banner of the link to the core takes above the page when it shows (it is not on Home
/// when the desktop banner stands for it): the 20 px above it (`header::STATUS_BANNER_TOP`) and the
/// banner itself, 48 px measured on a capture (one line of text, an icon tile of 28 px).
const LINK_BANNER_ROOM: f32 = 68.;
/// The padding of the frame around the map, and its border.
const STAGE_INSET: f32 = 19.;
/// A strip of objects set apart under the map (their display is not there, or they are in standby):
/// its height, and the gap above it, that the frame of the map gives up while it shows.
const OFFSCREEN_STRIP: f32 = 34.;
const OFFSCREEN_ROOM: f32 = OFFSCREEN_STRIP + 8.;
/// An object shows its name from this thickness: its glyph (17 px) fits beside it.
const NAME_MIN_THICKNESS: f32 = 18.;
/// ...and from this length.
const NAME_MIN_LENGTH: f32 = 90.;
/// The width of the two eyes in the tile of the `gloof` row: the monogram is 62 by 28 units.
const EYES_WIDTH: f32 = 22.;
/// The process that draws the Status bars and the Docks.
const DESKTOP_EXE: &str = "gloof-gpui-host.exe";
/// How long the answer about the desktop is kept: the sidebar is painted on every interaction.
const DESKTOP_TTL: Duration = Duration::from_secs(3);

fn caption(t: &Tokens, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(t.typography.caption))
        .text_color(t.colors.text_muted)
        .child(text.into())
}

/// A two-color object glyph: the screen frame, then what was placed on it.
pub(crate) fn glyph(kind: ObjectKind, size: f32, screen: Hsla, accent: Hsla) -> AnyElement {
    let marks = match kind {
        ObjectKind::StatusBar => Icon::GlyphBarMarks,
        ObjectKind::Dock => Icon::GlyphDockMarks,
    };
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(icon(Icon::GlyphScreen, px(size)).text_color(screen)),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .child(icon(marks, px(size)).text_color(accent)),
        )
        .into_any_element()
}

/// A card of `On your desktop`: the anatomy of a row of the status (tile, name, a line of 11 px, a
/// chevron on the right) as one Tab stop, with a mark while what it counts is not saved. The
/// bubble says the whole name and where the card leads.
fn card_row(
    t: &Tokens,
    width: f32,
    card: &DesktopCard,
    tile: impl IntoElement,
    on_activate: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    let c = t.colors;
    let body = div()
        .id(card.id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(CARD_INNER_GAP))
        // The rule under the card (the wrapper's) is part of its 50 px, as in the status.
        .min_h(px(ROW_HEIGHT - 1.))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(t.radii.sm))
        .hover(move |style| style.bg(c.control_bg_hover))
        .tooltip(tooltip_text(card.tip()))
        .child(tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.label))
                        .text_color(c.text_strong)
                        .child(SharedString::from(card.name.clone())),
                )
                .child(caption(t, card.line.clone())),
        )
        .when(card.unsaved, |row| {
            row.child(div().flex_none().size(px(7.)).rounded_full().bg(c.warn))
        })
        .child(
            icon(Icon::ChevronRight, px(14.))
                .flex_none()
                .text_color(c.text_muted),
        );
    div()
        .w(px(width))
        .border_b_1()
        .border_color(c.border_subtle)
        .child(activatable_row(body, t, on_activate))
}

/// The square at the head of a row of the list.
fn tile(t: &Tokens) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(TILE))
        .overflow_hidden()
        .border_1()
        .border_color(t.colors.border_subtle)
        .rounded(px(t.radii.sm))
        .bg(t.colors.raised)
}

/// The tile of the `gloof` row: the two eyes alone, without the brow. The left one is
/// full, the right one a ring, on the geometry of the monogram (62 by 28 units, eyes of 20 by 24,
/// 15 apart, a ring of 4).
fn eyes_tile(t: &Tokens) -> gpui::Div {
    let unit = EYES_WIDTH / 62.;
    let (width, height) = (20. * unit, 24. * unit);
    let eye = || {
        div()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .rounded(px(width / 2.))
    };
    tile(t).child(
        div()
            .flex()
            .items_center()
            .gap(px(15. * unit))
            .child(eye().bg(t.colors.primary_500))
            .child(
                eye()
                    .border(px(4. * unit))
                    .border_color(t.colors.text_strong),
            ),
    )
}

/// A row of the status: the anatomy of a row of the list (tile, name, a line of 11 px, a chevron
/// on the right) as one Tab stop. No button, no dot: it reads, and leads where `tip` says.
fn status_row(
    t: &Tokens,
    width: f32,
    id: &'static str,
    tile: impl IntoElement,
    row: &StatusRow,
    tip: &'static str,
    on_activate: impl Fn(&mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    let c = t.colors;
    let line = caption(t, row.text.clone())
        .ellipsis()
        .text_color(match row.tone {
            LineTone::Plain => c.text_muted,
            LineTone::Offer => {
                crate::updates::tone_color(t, loof_settings_model::update::Tone::Offer)
            }
            LineTone::Warn => c.warn,
        });
    let body = div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        // The rule under the row (the wrapper's) is part of its 50 px, as in the list: the plan counts
        // them so.
        .min_h(px(ROW_HEIGHT - 1.))
        .border_1()
        .border_color(gpui::transparent_black())
        .rounded(px(t.radii.sm))
        .hover(move |style| style.bg(c.control_bg_hover))
        .tooltip(tooltip_text(tip))
        .child(tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.label))
                        .text_color(c.text_strong)
                        .child(SharedString::from(row.name.clone())),
                )
                .child(line),
        )
        .child(
            icon(Icon::ChevronRight, px(14.))
                .flex_none()
                .text_color(c.text_muted),
        );
    div()
        .w(px(width))
        .border_b_1()
        .border_color(c.border_subtle)
        .child(activatable_row(body, t, on_activate))
}

fn hex_color(text: &str, fallback: Hsla) -> Hsla {
    parse_hex(text).map_or(fallback, Into::into)
}

fn tone_color(t: &Tokens, tone: Tone) -> Hsla {
    match tone {
        Tone::Ok => t.colors.ok,
        Tone::Warn => t.colors.warn,
        Tone::Info => t.colors.primary_400,
        Tone::Muted => t.colors.text_faint,
    }
}

// ---------------------------------------------------------------------------------------------
// The desktop, as the system says it
// ---------------------------------------------------------------------------------------------

/// The last answer about the desktop, and the demonstration's, which replaces the system's.
struct Probe {
    at: Instant,
    state: DesktopState,
}

static PROBE: Mutex<Option<Probe>> = Mutex::new(None);
static DEMO: Mutex<Option<DesktopState>> = Mutex::new(None);
static DEMO_MORE_EFFECTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// More layers and Modules than the profile has, for the capture of the cards with numbers.
static DEMO_MORE_LAYERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static DEMO_MORE_MODULES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether the desktop runs, and since when: the `gloof-gpui-host.exe` processes of this PC, which
/// the core launches. Read-only (a process list and a creation time). `None` when the system did
/// not answer: nothing is claimed then.
pub(crate) fn desktop_state() -> Option<DesktopState> {
    if let Some(demo) = *DEMO.lock().ok()? {
        return Some(demo);
    }
    let mut probe = PROBE.lock().ok()?;
    if let Some(known) = probe
        .as_ref()
        .filter(|known| known.at.elapsed() < DESKTOP_TTL)
    {
        return Some(known.state);
    }
    let pids = loof_winsys::perf::pids_named(DESKTOP_EXE).ok()?;
    let state = DesktopState {
        running: !pids.is_empty(),
        started_unix_ms: pids.iter().copied().filter_map(started_unix_ms).min(),
    };
    *probe = Some(Probe {
        at: Instant::now(),
        state,
    });
    Some(state)
}

/// The demonstrations of the captures (`LOOF_SETTINGS_GPUI_OFFLINE`) and the tests: the desktop is
/// what they say, whatever runs on this PC.
/// The demonstrations of the captures: this many more Effects on than the profile has.
pub(crate) fn demo_more_effects(count: usize) {
    DEMO_MORE_EFFECTS.store(count, std::sync::atomic::Ordering::Relaxed);
}

/// The demonstrations of the captures: this many more layers and Modules than the profile has.
pub(crate) fn demo_more_cards(layers: usize, modules: usize) {
    DEMO_MORE_LAYERS.store(layers, std::sync::atomic::Ordering::Relaxed);
    DEMO_MORE_MODULES.store(modules, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn demo_desktop(state: Option<DesktopState>) {
    if let Ok(mut demo) = DEMO.lock() {
        *demo = state;
    }
}

/// When process `pid` was created, in Unix milliseconds.
fn started_unix_ms(pid: u32) -> Option<u64> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // 1601-01-01 to 1970-01-01, in 100 ns ticks.
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
    // SAFETY: the handle is opened, used and closed in this function; the four out-parameters are
    // valid `FILETIME`s for the call.
    let created = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut created, mut exited, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let got = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user);
        let _ = CloseHandle(process);
        got.ok()?;
        created
    };
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    ticks
        .checked_sub(UNIX_EPOCH_TICKS)
        .map(|ticks| ticks / 10_000)
}

/// The demonstrations of Home (`LOOF_SETTINGS_GPUI_SHELL_DEMO`): the desktop has been running for
/// two hours, except in `home-down` and `home-no-core-down`, where it does not run.
pub(crate) fn apply_demo(name: &str) {
    let (now, _) = crate::updates::clock();
    let running = !matches!(name, "home-down" | "home-no-core-down");
    demo_desktop(Some(DesktopState {
        running,
        started_unix_ms: running.then(|| now.saturating_sub(2 * 3_600_000)),
    }));
}

// ---------------------------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------------------------

/// What the window leaves to the map, once the list under it has its room.
struct MapRoom {
    width: f32,
    height: f32,
    /// How many columns the list under the map has at this width.
    columns: usize,
}

/// How many columns the cards have in a column of the page `width` wide.
fn list_columns(width: f32) -> usize {
    if width < FOUR_COLUMNS_FROM {
        LIST_COLUMNS_NARROW
    } else {
        LIST_COLUMNS
    }
}

/// The room between two columns of cards.
fn card_gap(columns: usize) -> f32 {
    if columns >= LIST_COLUMNS {
        CARD_GAP
    } else {
        LIST_GAP
    }
}

/// How many rows `cards` cards take on `columns` columns. The cards stay when they count zero, so
/// the number never depends on what the desktop holds.
fn list_rows(cards: usize, columns: usize) -> usize {
    cards.div_ceil(columns.max(1))
}

// ---------------------------------------------------------------------------------------------
// The cards of `On your desktop`
// ---------------------------------------------------------------------------------------------

/// What the tile of a card draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CardTile {
    /// The four tints of the composed Theme.
    Swatch,
    Icon(Icon),
}

/// A synthetic card of `On your desktop`: what it is about, its one fact, and the tab of the Library
/// that a click opens on `In use`. A card is always there, even at zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DesktopCard {
    id: &'static str,
    tile: CardTile,
    /// The first line: the base Theme's name, or the kind of what the card counts.
    pub(crate) name: String,
    /// The line of 11 px under it: `Theme`, or how many are in use, in the words of the filter.
    pub(crate) line: String,
    pub(crate) tab: LibraryTab,
    /// Something of this kind is changed in the draft and not saved.
    unsaved: bool,
}

impl DesktopCard {
    /// Where a click leads: the card of the Theme opens the `Theme` page of the column, the
    /// others the Library, on the tab of what they count, `In use`.
    pub(crate) fn target(&self) -> loof_settings_model::column::Target {
        if self.tab == LibraryTab::Themes {
            return loof_settings_model::column::Page::Theme.target();
        }
        loof_settings_model::column::Target::Page(self.route())
    }

    /// The Library, on the tab of the object, `In use`.
    pub(crate) fn route(&self) -> Route {
        catalog::tab_route_filtered(self.tab, UsageFilter::InUse)
    }

    /// The bubble: the whole name (it is cut on a long Theme) and where the card leads.
    fn tip(&self) -> String {
        let name = self.name.as_str();
        if self.tab == LibraryTab::Themes {
            return format!("{name}. Opens the Theme page.");
        }
        let label = self.tab.label();
        if name == label {
            format!("Opens the {label} in use in the Library.")
        } else {
            format!("{name}. Opens the {label} in use in the Library.")
        }
    }
}

/// How many are in use, in the words of the filter the card opens: `6 in use`, `None in use`.
fn in_use(count: usize) -> String {
    match count {
        0 => "None in use".to_owned(),
        count => format!("{count} in use"),
    }
}

/// The cards of `On your desktop`, in their order. Adding one is adding an entry here: the rows
/// are cut from this list, whatever its length.
pub(crate) fn desktop_cards(summary: &Summary) -> Vec<DesktopCard> {
    let theme = &summary.theme;
    vec![
        DesktopCard {
            id: "home-theme",
            tile: CardTile::Swatch,
            name: theme
                .base
                .as_ref()
                .map_or("No Theme", |base| base.name.as_str())
                .to_owned(),
            line: "Theme".to_owned(),
            tab: LibraryTab::Themes,
            unsaved: theme.unsaved > 0,
        },
        DesktopCard {
            id: "home-layers",
            tile: CardTile::Icon(Icon::Layers),
            name: LibraryTab::Layers.label().to_owned(),
            line: in_use(theme.layers.len()),
            tab: LibraryTab::Layers,
            unsaved: false,
        },
        DesktopCard {
            id: "home-effects",
            tile: CardTile::Icon(Icon::NavEffects),
            name: LibraryTab::Effects.label().to_owned(),
            line: in_use(summary.effects.enabled()),
            tab: LibraryTab::Effects,
            unsaved: summary.effects.unsaved > 0,
        },
        DesktopCard {
            id: "home-modules",
            tile: CardTile::Icon(Icon::NavPackage),
            name: LibraryTab::Modules.label().to_owned(),
            line: in_use(summary.modules_used),
            tab: LibraryTab::Modules,
            unsaved: false,
        },
    ]
}

/// What stands above the plan besides the status row and the list, and takes room from it.
#[derive(Clone, Copy, Debug)]
struct Above {
    /// The `Desktop not running` banner of the page: how many lines its text takes, none when it is
    /// not there.
    desktop_banner: usize,
    /// The crash banner of the page, in the same measure.
    crash_banner: usize,
    /// The banner of the link to the core, under the header.
    link_banner: bool,
    /// The line under the map.
    note: bool,
}

impl Above {
    /// Nothing but the note under the map.
    #[cfg(test)]
    const PLAIN: Self = Self {
        desktop_banner: 0,
        crash_banner: 0,
        link_banner: false,
        note: true,
    };
}

/// The height of the frame of the map: what the window leaves once the status, the note and the
/// list (`list_rows` rows) have theirs, kept between [`MIN_MAP_HEIGHT`] and [`MAX_MAP_HEIGHT`].
/// `chrome` is what the window takes above and below the page: the header and the foot. The banners
/// above the page (`above`) take theirs, so that the page does not scroll.
fn plan_height(window: f32, chrome: f32, list_rows: usize, above: Above) -> f32 {
    let banner = |lines: usize| {
        if lines > 0 {
            BANNER_ROOM + (lines - 1) as f32 * BANNER_LINE
        } else {
            0.
        }
    };
    let list = PAGE_GAP + LIST_HEAD + list_rows.max(1) as f32 * ROW_HEIGHT;
    let fixed = chrome
        + PAGE_TOP
        + PAGE_BOTTOM
        + ROW_HEIGHT
        + PAGE_GAP
        + if above.note { NOTE_ROOM } else { 0. }
        + list
        + banner(above.desktop_banner)
        + banner(above.crash_banner)
        + if above.link_banner {
            LINK_BANNER_ROOM
        } else {
            0.
        };
    (window - fixed).clamp(MIN_MAP_HEIGHT, MAX_MAP_HEIGHT)
}

/// The line under the map. The dotted ones are the objects that are not saved yet; the sentence
/// about them is there only while there is one. While objects are set apart under the map, it says
/// once that they are dragged onto an edge. Without the core there is no line: nothing to
/// carve, and nothing the user can do from here.
fn map_note(ready: bool, objects: usize, dotted: bool, set_apart: bool) -> Option<&'static str> {
    if !ready {
        return None;
    }
    Some(match (objects == 0, set_apart, dotted) {
        (true, _, _) => "Nothing is placed on a display yet. Dock and Bar over the map add one.",
        (false, false, false) => "Click a Bar or a Dock to customize it.",
        (false, false, true) => {
            "Click a Bar or a Dock to customize it. A dotted one is not saved yet."
        }
        (false, true, false) => {
            "Click a Bar or a Dock to customize it, or drag one from below onto an edge."
        }
        (false, true, true) => {
            "Click a Bar or a Dock to customize it, or drag one from below onto an edge. A dotted \
             one is not saved yet."
        }
    })
}

/// The fill of an object, by type: the Status bar darker than the Dock.
fn object_fill(t: &Tokens, kind: ObjectKind) -> Hsla {
    match kind {
        ObjectKind::StatusBar => t.colors.primary_700,
        ObjectKind::Dock => t.colors.primary_500,
    }
}

/// Whether an object of this size names itself: not a vertical one, thick and long enough.
fn shows_name(vertical: bool, width: f32, height: f32) -> bool {
    !vertical && height >= NAME_MIN_THICKNESS && width >= NAME_MIN_LENGTH
}

impl Shell {
    pub(crate) fn render_home(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        // The row `Windows` reads where Start with Windows stands: asked once per core.
        self.refresh_advanced_system(cx);
        let mut summary = self.settings.overview_summary();
        for index in 0..DEMO_MORE_EFFECTS.load(std::sync::atomic::Ordering::Relaxed) {
            summary
                .effects
                .lines
                .push(loof_settings_model::overview::EffectLine {
                    id: format!("demo-{index}"),
                    name: format!("Demo Effect {index}"),
                    enabled: true,
                    changed: false,
                });
        }
        summary.theme.layers.extend(
            (0..DEMO_MORE_LAYERS.load(std::sync::atomic::Ordering::Relaxed))
                .map(|index| format!("Demo layer {index}")),
        );
        summary.modules_used += DEMO_MORE_MODULES.load(std::sync::atomic::Ordering::Relaxed);
        // While an object is carried, the map taken with it: the draft does not change meanwhile.
        let map = self.home_screen_map();
        let ready = !self.settings.registry().params().is_empty();
        let down = desktop_state().is_some_and(|desktop| !desktop.running);
        let core = self.home_core_state();
        let room = self.home_map_room(
            t,
            &summary,
            down,
            ready,
            matches!(core, CoreState::Connected { .. }),
        );
        let banner = down.then(|| self.home_down_banner(&core, cx));
        let crash = self.home_crash_banner(cx);
        let status = self.home_status(t, ready, room.width, cx);
        // The pointer of a press or a drag, wherever it goes, and the pill that follows it.
        let listener = self.home_pointer_listener(cx);
        let pill = self.home_pill(t);
        let map_element = self.home_map(t, &map, ready, &room, cx);
        let page = ScrollArea::new("home")
            .track_scroll(&self.scroll_handle("home"))
            .size_full()
            // The page ends with its own margin (`PAGE_BOTTOM`), which the plan counts: a trailing
            // space of the scroller on top of it would make a window of the opening height scroll.
            .end_space(0.)
            .child(crate::layout::centered(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(PAGE_GAP))
                    .px(px(t.spacing.page_padding))
                    .pt(px(PAGE_TOP))
                    .pb(px(PAGE_BOTTOM))
                    .children(banner)
                    .children(crash)
                    .child(status)
                    .child(map_element)
                    .child(self.home_on_your_desktop(t, &summary, &room, cx)),
            ));
        div()
            .relative()
            .size_full()
            .child(page)
            .children(listener)
            .children(pill)
            .into_any_element()
    }

    /// The room of the map, from the size of the window.
    fn home_map_room(
        &self,
        t: &Tokens,
        summary: &Summary,
        down: bool,
        ready: bool,
        core_answers: bool,
    ) -> MapRoom {
        // The page stops at its bound and centers: the column is what is left inside its gutters.
        let page =
            self.header_width().min(crate::layout::PAGE_MAX_WIDTH) - 2. * t.spacing.page_padding;
        let width = page.max(1.);
        let columns = list_columns(width);
        let chrome = t.spacing.header_height + crate::footer::footer_height(t);
        MapRoom {
            width,
            height: plan_height(
                self.viewport_height.get(),
                chrome,
                list_rows(desktop_cards(summary).len(), columns),
                Above {
                    // The text that names the core as well is a second line.
                    desktop_banner: match (down, core_answers) {
                        (false, _) => 0,
                        (true, true) => 1,
                        (true, false) => 2,
                    },
                    // Its text takes two lines at the opening width.
                    crash_banner: if self.advanced.system.crash.is_some() {
                        CRASH_BANNER_LINES
                    } else {
                        0
                    },
                    link_banner: self.link_banner_shown(),
                    note: ready,
                },
            ),
            columns,
        }
    }

    // -----------------------------------------------------------------------------------------
    // Status
    // -----------------------------------------------------------------------------------------

    /// What the two rows of the status say: the update status the core sent, the logon entry
    /// Windows holds and the taskbar setting as saved (the draft is the folded part of System's).
    pub(crate) fn home_status_rows(&self, ready: bool) -> [StatusRow; 2] {
        let (now, offset) = crate::updates::clock();
        let version = self
            .conn
            .update
            .as_ref()
            .map(|status| status.current_version.clone())
            .or_else(|| self.conn.core_version.clone());
        let gloof = home_status::gloof_row(
            version.as_deref(),
            self.conn.update.as_ref(),
            self.conn.link == Link::Connected,
            now,
            offset,
        );
        let taskbar = self
            .settings
            .saved_param_value("behavior.hide-taskbar")
            .ok()
            .map(|value| value == "true");
        let autostart = self
            .advanced
            .system
            .autostart
            .as_ref()
            .map(|status| status.enabled);
        [gloof, home_status::windows_row(ready, autostart, taskbar)]
    }

    /// The two rows at the top of the page, without a title: `gloof` leads to Updates, `Windows` to
    /// the part of System of the same name. Each is a Tab stop that Enter and Space play. The
    /// rows read the state that is saved, not the draft; they work without the core, where they
    /// say `Needs the core`.
    fn home_status(
        &self,
        t: &Tokens,
        ready: bool,
        column: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A width of its own, as the rows of the list have.
        let width = ((column - LIST_GAP) / 2.).floor();
        let [gloof, windows] = self.home_status_rows(ready);
        let entity = cx.entity();
        let to_updates = {
            let entity = entity.clone();
            move |_: &mut gpui::Window, cx: &mut gpui::App| {
                entity.update(cx, |shell, cx| {
                    shell.navigate(Route::new(Element::Updates), cx);
                });
            }
        };
        // A part that is locked (no core) does not open: System is shown, nothing more.
        let to_windows = move |_: &mut gpui::Window, cx: &mut gpui::App| {
            entity.update(cx, |shell, cx| {
                shell.navigate(Route::new(Element::Advanced), cx);
                shell.open_system_node("windows", cx);
            });
        };
        div()
            .flex()
            .gap(px(LIST_GAP))
            .child(status_row(
                t,
                width,
                "home-status-gloof",
                eyes_tile(t),
                &gloof,
                "Open Updates",
                to_updates,
            ))
            .child(status_row(
                t,
                width,
                "home-status-windows",
                tile(t).child(icon(Icon::NavAdvanced, px(18.)).text_color(t.colors.text_muted)),
                &windows,
                "Open System",
                to_windows,
            ))
            .into_any_element()
    }

    /// The link to the core, in the model's words.
    pub(crate) fn home_core_state(&self) -> CoreState {
        match &self.conn.link {
            Link::Connected => CoreState::Connected {
                version: self.conn.core_version.clone(),
            },
            Link::Connecting => CoreState::Connecting,
            Link::Disconnected(_) => CoreState::Disconnected,
        }
    }

    /// The crash banner: the previous core crashed, its host wrote it down. `Save report`
    /// first (the diagnostic bundle of System), then `Email` to send it or `GitHub issue` to describe it; `Dismiss`
    /// forgets the crash. Nothing leaves the machine but by the user's own message.
    fn home_crash_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let report = self.advanced.system.crash.as_ref()?;
        let (now, offset) = crate::updates::clock();
        let entity = cx.entity();
        let button =
            |id: &'static str, label: &'static str, act: fn(&mut Shell, &mut Context<Shell>)| {
                let entity = entity.clone();
                Button::new(id, label)
                    .small()
                    .on_click(move |_, cx| entity.update(cx, act))
                    .into_any_element()
            };
        let busy = self.advanced.system.diagnostics_busy;
        let mut banner = Banner::new(
            "home-crash",
            BannerKind::Warning,
            crate::crash_report::text(report, now, offset),
        )
        .title(crate::crash_report::TITLE);
        banner = if report.saved {
            banner
                .child(button(
                    "home-crash-email",
                    "Email",
                    Shell::email_crash_report,
                ))
                .child(button(
                    "home-crash-github",
                    "GitHub issue",
                    Shell::github_crash_issue,
                ))
        } else {
            let save = entity.clone();
            banner.child(
                Button::new(
                    "home-crash-save",
                    if busy {
                        "Saving\u{2026}"
                    } else {
                        "Save report"
                    },
                )
                .small()
                .disabled(busy || self.conn.link != Link::Connected)
                .on_click(move |_, cx| save.update(cx, |shell, cx| shell.save_diagnostics(cx)))
                .into_any_element(),
            )
        };
        Some(
            banner
                .child(button(
                    "home-crash-dismiss",
                    "Dismiss",
                    Shell::dismiss_crash,
                ))
                .into_any_element(),
        )
    }

    /// The `Desktop not running` banner: the way out is `Restart gloof` in System, which
    /// needs no desktop.
    fn home_down_banner(&self, core: &CoreState, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        Banner::new(
            "home-desktop-down",
            BannerKind::Warning,
            data::desktop_down_text(core),
        )
        .title(data::DESKTOP_DOWN)
        .child(
            Button::new("home-open-system", "Open System")
                .small()
                .on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        // `Troubleshooting` opens, on the line that starts the desktop again.
                        shell.navigate(Route::new(Element::Advanced), cx);
                        shell.open_system_node(Tool::RestartGloof.line_id(), cx);
                    });
                })
                .into_any_element(),
        )
        .into_any_element()
    }

    // -----------------------------------------------------------------------------------------
    // Screen map
    // -----------------------------------------------------------------------------------------

    fn home_map(
        &mut self,
        t: &Tokens,
        map: &ScreenMap,
        ready: bool,
        room: &MapRoom,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The strips of the objects set apart (without a display, in standby) take their room
        // from the frame of the map.
        let strips = [&map.offscreen, &map.standby]
            .iter()
            .filter(|objects| !objects.is_empty())
            .count();
        let room_height = room.height - OFFSCREEN_ROOM * strips as f32;
        // The map fills the frame without leaving its proportions.
        let map_width = (room.width - 2. * STAGE_INSET)
            .min((room_height - 2. * STAGE_INSET) * map.aspect)
            .max(1.);
        let map_height = map_width / map.aspect;
        let mut area = div()
            .relative()
            .flex_none()
            .w(px(map_width))
            .h(px(map_height))
            // Where it is painted, for the pointer of a drag to be read against it.
            .child(self.home_area_probe());
        for monitor in &map.monitors {
            let rect = monitor.rect;
            let big = if monitor.primary { 44. } else { 34. };
            area = area.child(
                div()
                    .absolute()
                    .left(relative(rect.x))
                    .top(relative(rect.y))
                    .w(relative(rect.width))
                    .h(relative(rect.height))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .border_1()
                    .border_color(t.colors.border)
                    .rounded(px(if monitor.primary { 9. } else { 7. }))
                    .bg(mix_hsla(t.colors.raised, 82., t.colors.bg))
                    .child(
                        div()
                            .text_size(px(big))
                            .text_color(alpha_hsla(t.colors.text_strong, 0.86))
                            .child(SharedString::from(monitor.number.to_string())),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .text_size(px(t.typography.small))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(monitor.label.clone())),
                    ),
            );
        }
        // The free edges of a drag or a Place, under the objects.
        area = area.children(self.home_zones(t, cx));
        for object in &map.objects {
            let size = (
                object.rect.width * map_width,
                object.rect.height * map_height,
            );
            area = area.child(self.home_object(t, object, size, cx));
        }
        area = area.children(self.home_marks(t, map));
        let map_focus = self.home_map_focus(cx);
        let stage = div()
            .id("home-map")
            // The keys of `Place`: the arrows and `Tab` walk the free edges, `Enter` puts.
            .track_focus(&map_focus)
            .capture_action(cx.listener(|shell, _: &FocusNext, _, cx| {
                if shell.home_place_step(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|shell, _: &FocusPrev, _, cx| {
                if shell.home_place_step(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                if shell.home_place_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            // The room the page leaves it, even when the width stops the map first: the frame takes
            // the height, the map sits in its middle, and nothing stays empty under the list.
            .h(px(room_height))
            .overflow_hidden()
            .border_1()
            .border_color(t.colors.border_subtle)
            .rounded(px(t.radii.lg))
            .bg(mix_hsla(t.colors.bg, 82., gpui::black()))
            .relative()
            .child(area)
            .child(self.home_add_buttons(t, cx));
        let note = map_note(
            ready,
            map.objects.len() + map.offscreen.len() + map.standby.len(),
            map.objects
                .iter()
                .chain(&map.offscreen)
                .chain(&map.standby)
                .any(|object| object.draft),
            strips > 0,
        );
        let offscreen = (!map.offscreen.is_empty()).then(|| {
            self.home_set_apart(t, "Display not available", "offscreen", &map.offscreen, cx)
        });
        let standby = (!map.standby.is_empty())
            .then(|| self.home_set_apart(t, "Off", "standby", &map.standby, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(stage)
            .children(offscreen)
            .children(standby)
            .children(note.map(|note| caption(t, note)))
            .into_any_element()
    }

    /// `Add` over the top right corner of the map: `Dock` and `Bar`, each the Place of a new
    /// object on a free edge of the map ([`Shell::home_begin_add`]).
    fn home_add_buttons(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.home.carry.is_some();
        let add = |id: &'static str, label: &'static str, kind: ObjectKind| {
            let entity = cx.entity();
            Button::new(id, label)
                .small()
                .icon(Icon::Plus)
                .tooltip(format!(
                    "Add a {} on a free edge",
                    crate::home_gestures::kind_word(kind)
                ))
                .disabled(busy)
                .on_click(move |window, cx| {
                    entity.update(cx, |shell, cx| shell.home_begin_add(kind, window, cx));
                })
        };
        div()
            .absolute()
            .top(px(t.spacing.sm))
            .right(px(t.spacing.sm))
            .flex()
            .gap(px(t.spacing.xs))
            .child(add("home-add-dock", "Dock", ObjectKind::Dock))
            .child(add("home-add-bar", "Bar", ObjectKind::StatusBar))
            .into_any_element()
    }

    /// The gestures every object of the map and every chip has: a left press may become
    /// a drag, and a click that was not one opens it in Carve; a right click, the Menu key and
    /// `Shift+F10` open its menu; Enter and Space open it in Carve. Carried, it fades; with its menu
    /// open, it keeps the outline of its hover.
    fn home_gestures(
        &mut self,
        t: &Tokens,
        element: gpui::Stateful<gpui::Div>,
        kind: ObjectKind,
        name: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let handle = self.home_focus(name, cx);
        let (carried, menu_open) = self.home_object_state(name);
        let menu = self.home_menu(t, name, cx);
        // Called as the column calls it: `Bottom dock`, `Top bar · Screen 2`.
        let title = self.object_title(kind, name);
        let answer = t.colors.primary_200;
        let selection = Selection::new(Object::instance(kind, name.to_owned()));
        let on_key = selection.clone();
        let (pressed, menu_name, key_name) = (name.to_owned(), name.to_owned(), name.to_owned());
        element
            .track_focus(&handle)
            .cursor_pointer()
            .hover(move |style| style.border_color(answer))
            .when(menu_open, |element| element.border_color(answer))
            .when(carried, |element| {
                element.opacity(crate::home_gestures::CARRIED_OPACITY)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |shell, event: &MouseDownEvent, _, cx| {
                    shell.home_press(kind, &pressed, event.position, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    shell.home_open_menu(kind, &menu_name, Some(event.position), window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                if crate::home_gestures::is_click(event) {
                    shell.open_carve(selection.clone(), window, cx);
                }
            }))
            .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
                // Only the object's own keys: those of its menu are the menu's.
                if !handle.is_focused(window) {
                    return;
                }
                if shell.home_object_key(kind, &key_name, event, window, cx) {
                    cx.stop_propagation();
                } else if event_is_activation(event) {
                    shell.open_carve(on_key.clone(), window, cx);
                    cx.stop_propagation();
                }
            }))
            .tooltip(tooltip_text(format!("Customize {title}")))
            .children(menu)
    }

    /// An object on the map: what it is and where, and a click opens it in Carve.
    fn home_object(
        &mut self,
        t: &Tokens,
        object: &MapObject,
        size: (f32, f32),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rect = object.rect;
        let kind = object.kind;
        let name = object.name.clone();
        let fill = object_fill(t, kind);
        let border = alpha_hsla(t.colors.primary_200, 0.35);
        let white = t.colors.on_accent;
        let vertical = object.edge.is_vertical();
        let element = div()
            .id(SharedString::from(format!(
                "map-{}-{name}",
                kind.type_key()
            )))
            .absolute()
            .left(relative(rect.x))
            .top(relative(rect.y))
            .w(relative(rect.width))
            .h(relative(rect.height))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .overflow_hidden()
            .border_2()
            .border_color(border)
            .bg(fill)
            .text_color(white)
            .text_size(px(t.typography.base));
        let mut element = self.home_gestures(t, element, kind, &name, cx);
        element = match kind {
            ObjectKind::StatusBar => element.rounded(px(5.)),
            ObjectKind::Dock => element.rounded_full(),
        };
        // A draft (new or modified instance) is drawn dotted.
        if object.draft {
            element = element.border_dashed();
        }
        // A small object shows only what fits: the glyph, then the name.
        let (width, height) = size;
        if height >= 17. && width >= 17. {
            element = element.child(glyph(kind, 17., white, white));
        }
        if shows_name(vertical, width, height) {
            let title = self.object_title(kind, &object.name);
            element = element.child(div().min_w_0().ellipsis().child(SharedString::from(title)));
        }
        focus_ring(element, t).into_any_element()
    }

    /// Objects set apart under the map, in a strip of their own under `label`: those whose display
    /// is not there (unplugged, or turned off in Windows), and those in standby by choice.
    /// They are not on any screen. Each keeps its glyph and its name, a click opens it in Carve like
    /// the others, and a drag puts it on an edge of the map; `group` names their identifiers
    /// (`map-{group}-{type}-{name}`).
    fn home_set_apart(
        &mut self,
        t: &Tokens,
        label: &'static str,
        group: &str,
        objects: &[MapObject],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut strip = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(OFFSCREEN_STRIP))
            .px(px(10.))
            .overflow_hidden()
            .border_1()
            .border_dashed()
            .border_color(t.colors.border)
            .rounded(px(t.radii.lg))
            .child(
                div()
                    .flex_none()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .child(label),
            );
        for object in objects {
            let (kind, name) = (object.kind, object.name.clone());
            let chip = div()
                .id(SharedString::from(format!(
                    "map-{group}-{}-{name}",
                    kind.type_key()
                )))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(24.))
                .px(px(8.))
                .max_w(px(180.))
                .overflow_hidden()
                .border_2()
                .border_color(alpha_hsla(t.colors.primary_200, 0.35))
                .bg(object_fill(t, kind))
                .text_color(t.colors.on_accent)
                .text_size(px(t.typography.small));
            let mut chip = self.home_gestures(t, chip, kind, &name, cx);
            chip = match kind {
                ObjectKind::StatusBar => chip.rounded(px(5.)),
                ObjectKind::Dock => chip.rounded_full(),
            };
            if object.draft {
                chip = chip.border_dashed();
            }
            strip = strip.child(focus_ring(
                chip.child(glyph(kind, 14., t.colors.on_accent, t.colors.on_accent))
                    .child(div().min_w_0().ellipsis().child(SharedString::from(name))),
                t,
            ));
        }
        strip.into_any_element()
    }

    // -----------------------------------------------------------------------------------------
    // On your desktop
    // -----------------------------------------------------------------------------------------

    /// The cards under the map (the Theme, the layers, the Effects, the Modules), on four columns
    /// (two when the column is narrow); `Share` turns the desktop into a Setup. Each card opens the
    /// Library on its tab, `In use`.
    fn home_on_your_desktop(
        &self,
        t: &Tokens,
        summary: &Summary,
        room: &MapRoom,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = room.columns as f32;
        let gap = card_gap(room.columns);
        let row_width = ((room.width - (columns - 1.) * gap) / columns).floor();
        let mut entries: Vec<AnyElement> = Vec::new();
        for card in desktop_cards(summary) {
            let tile: AnyElement =
                match card.tile {
                    CardTile::Swatch => {
                        tile(t)
                            .flex_wrap()
                            .children(summary.theme.swatch.iter().map(|color| {
                                div().size(px(16.)).bg(hex_color(color, t.colors.raised))
                            }))
                            .into_any_element()
                    }
                    CardTile::Icon(glyph) => tile(t)
                        .child(icon(glyph, px(18.)).text_color(t.colors.text_muted))
                        .into_any_element(),
                };
            let (entity, target) = (cx.entity(), card.target());
            entries.push(
                card_row(t, row_width, &card, tile, move |window, cx| {
                    let target = target.clone();
                    entity.update(cx, |shell, cx| shell.column_open(target, window, cx));
                })
                .into_any_element(),
            );
        }
        // Rows of their own, not `flex_wrap`: measured without a width, a wrapping list counts one
        // row per entry, and the page scrolls over an empty space of that height. A card more is
        // one entry more: the rows are cut from the list, `list_rows` counts them the same way.
        let per_row = room.columns.max(1);
        let mut list = div().flex().flex_col();
        let mut entries = entries.into_iter().peekable();
        while entries.peek().is_some() {
            list = list.child(
                div()
                    .flex()
                    .gap_x(px(gap))
                    .children(entries.by_ref().take(per_row)),
            );
        }
        let entity = cx.entity();
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            // The small button (28 px) and this: the 32 px of `LIST_HEAD`.
            .pb(px(LIST_HEAD - t.spacing.control_height_sm))
            .child(
                div()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .child("On your desktop"),
            )
            .child(
                Button::new("home-share", "Share this desktop")
                    .small()
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| {
                            shell.navigate(catalog::tab_route(LibraryTab::Setups), cx);
                            shell.library_open_share(cx);
                        });
                    }),
            );
        div()
            .flex()
            .flex_col()
            .child(head)
            .child(list)
            .into_any_element()
    }

    // -----------------------------------------------------------------------------------------
    // Health, at the foot of the sidebar
    // -----------------------------------------------------------------------------------------

    /// The link to the core and the desktop, on every page: two lines, on the foot of the sidebar
    /// next to its fold button. Folded, the two dots, their words in a tooltip. Which gloof
    /// runs is not here: the version is read in Updates and About, the provenance of a build that
    /// is not public sits beside the logo ([`Shell::render_provenance`]).
    pub(crate) fn render_health_foot(&self, t: &Tokens, compact: bool) -> AnyElement {
        let desktop = desktop_state();
        let core = self.home_core_state();
        let lines = data::status_lines(&core, desktop);
        let (now, offset) = crate::updates::clock();
        let last_restart = data::health_rows(&HealthInput {
            core,
            desktop,
            pending: 0,
            now_unix_ms: now,
            utc_offset_secs: offset,
        })
        .into_iter()
        .find(|row| row.label == "Last restart")
        .map(|row| format!("Last restart: {}", row.value));
        let mut foot = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(t.spacing.sm));
        for (index, line) in lines.iter().enumerate() {
            // The desktop's line (the second) also says when it last restarted.
            let tip = match (index, &last_restart) {
                (1, Some(restart)) => format!("{}. {restart}", line.text),
                _ => line.text.to_owned(),
            };
            foot = foot.child(
                div()
                    .id(("health-line", index))
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text)
                    .tooltip(tooltip_text(tip))
                    .child(
                        div()
                            .flex_none()
                            .size(px(7.))
                            .rounded_full()
                            .bg(tone_color(t, line.tone)),
                    )
                    // On the 184 px sidebar the longest line (`Desktop not running`) is close to
                    // the room beside the fold button: it is cut rather than pushed under it, and
                    // the tooltip says it whole.
                    .when(!compact, |row| {
                        // The line sits in a box of its own: measured directly in this row, GPUI
                        // keeps the cut of its first narrow pass and draws only the ellipsis.
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().ellipsis().child(line.text)),
                        )
                    }),
            );
        }
        foot.into_any_element()
    }

    /// Which gloof runs, beside the logo, only for a build that is not the public release:
    /// *Daily · 1a2b3c4d*, the whole line in its tooltip. The public release is the normal case and
    /// says nothing.
    pub(crate) fn render_provenance(&self, t: &Tokens) -> Option<AnyElement> {
        let text = loof_settings_model::about::logo_line(&self.conn.build)?;
        let whole = loof_settings_model::about::card_line(&self.conn.build).unwrap_or_default();
        Some(
            div()
                .id("home-provenance")
                .flex_1()
                .min_w_0()
                .tooltip(tooltip_text(whole))
                .child(caption(t, text).ellipsis())
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::overview::{EffectLine, EffectsSummary, ThemeSummary};

    /// A summary with `layers` layers, `effects` Effects that are on and `modules` Modules used.
    fn summary_with(layers: usize, effects: usize, modules: usize) -> Summary {
        Summary {
            theme: ThemeSummary {
                base: None,
                layers: (0..layers).map(|index| format!("Layer {index}")).collect(),
                swatch: Default::default(),
                unsaved: 0,
            },
            effects: EffectsSummary {
                lines: (0..effects)
                    .map(|index| EffectLine {
                        id: format!("effect-{index}"),
                        name: format!("Effect {index}"),
                        enabled: true,
                        changed: false,
                    })
                    .collect(),
                unsaved: 0,
            },
            modules_used: modules,
            pending: Vec::new(),
        }
    }

    fn summary(layers: usize, effects: usize) -> Summary {
        summary_with(layers, effects, 0)
    }

    /// What a window takes around the page: the header and the foot, 62 px each.
    const CHROME: f32 = 124.;

    /// Everything the page keeps around the plan and the list.
    fn kept_around() -> f32 {
        CHROME + PAGE_TOP + PAGE_BOTTOM + ROW_HEIGHT + PAGE_GAP + NOTE_ROOM
    }

    fn list_height(rows: usize) -> f32 {
        PAGE_GAP + LIST_HEAD + rows as f32 * ROW_HEIGHT
    }

    /// The words of the four cards: name (or count) and what it is about.
    fn words(summary: &Summary) -> Vec<(String, String)> {
        desktop_cards(summary)
            .into_iter()
            .map(|card| (card.name, card.line))
            .collect()
    }

    #[test]
    fn the_four_cards_say_the_theme_the_layers_the_effects_and_the_modules() {
        let mut summary = summary_with(2, 6, 12);
        summary.theme.base = Some(loof_settings_model::overview::ThemeLine {
            name: "Nord".to_owned(),
            detail: String::new(),
        });
        assert_eq!(
            words(&summary),
            [
                ("Nord".to_owned(), "Theme".to_owned()),
                ("Layers".to_owned(), "2 in use".to_owned()),
                ("Effects".to_owned(), "6 in use".to_owned()),
                ("Modules".to_owned(), "12 in use".to_owned()),
            ]
        );
    }

    #[test]
    fn the_cards_stay_at_zero_and_count_the_effects_that_are_on() {
        // Nothing on the desktop: the four cards are still there, the place does not jump.
        assert_eq!(
            words(&summary_with(0, 0, 0)),
            [
                ("No Theme".to_owned(), "Theme".to_owned()),
                ("Layers".to_owned(), "None in use".to_owned()),
                ("Effects".to_owned(), "None in use".to_owned()),
                ("Modules".to_owned(), "None in use".to_owned()),
            ]
        );
        let one = words(&summary_with(1, 1, 1));
        assert_eq!(one[1].1, "1 in use");
        assert_eq!(one[2].1, "1 in use");
        assert_eq!(one[3].1, "1 in use");
        // Only the Effects that are on count.
        let mut off = summary_with(0, 3, 0);
        off.effects.lines[0].enabled = false;
        assert_eq!(words(&off)[2].1, "2 in use");
    }

    #[test]
    fn each_card_opens_the_library_on_its_tab_in_use() {
        let routes: Vec<_> = desktop_cards(&summary(1, 1))
            .iter()
            .map(|card| (card.route(), card.route().to_path()))
            .collect();
        for ((route, path), (tab, slug)) in routes.iter().zip([
            (LibraryTab::Themes, "library/themes?usage=in-use"),
            (LibraryTab::Layers, "library/layers?usage=in-use"),
            (LibraryTab::Effects, "library/effects?usage=in-use"),
            (LibraryTab::Modules, "library/modules?usage=in-use"),
        ]) {
            assert_eq!(path, slug);
            assert_eq!(route.usage(), Some(UsageFilter::InUse));
            assert_eq!(*route, catalog::tab_route_filtered(tab, UsageFilter::InUse));
            assert!(matches!(
                route.element(),
                Element::Library { item: None, .. }
            ));
        }
        // The card of the Theme opens the `Theme` page of the column, the others the Library.
        let targets: Vec<_> = desktop_cards(&summary(1, 1))
            .iter()
            .map(DesktopCard::target)
            .collect();
        assert_eq!(
            targets[0],
            loof_settings_model::column::Page::Theme.target()
        );
        for (target, card) in targets.iter().zip(desktop_cards(&summary(1, 1))).skip(1) {
            assert_eq!(
                *target,
                loof_settings_model::column::Target::Page(card.route())
            );
        }
    }

    #[test]
    fn a_bubble_says_the_whole_name_and_where_the_card_leads() {
        let mut summary = summary(0, 0);
        summary.theme.base = Some(loof_settings_model::overview::ThemeLine {
            name: "A Theme with a very long name".to_owned(),
            detail: String::new(),
        });
        let cards = desktop_cards(&summary);
        assert_eq!(
            cards[0].tip(),
            "A Theme with a very long name. Opens the Theme page."
        );
        assert_eq!(cards[3].tip(), "Opens the Modules in use in the Library.");
    }

    #[test]
    fn four_columns_tighten_their_gap_and_two_keep_the_status_gap() {
        assert_eq!(card_gap(LIST_COLUMNS), CARD_GAP);
        assert_eq!(card_gap(LIST_COLUMNS_NARROW), LIST_GAP);
        // Four cards fill the 660 px of the opening column.
        let width = ((660. - 3. * CARD_GAP) / 4.).floor();
        assert_eq!(width, 159.);
    }

    #[test]
    fn the_cards_have_four_columns_from_640_px_of_column_and_two_below() {
        assert_eq!(FOUR_COLUMNS_FROM, 640.);
        assert_eq!(list_columns(660.), 4);
        assert_eq!(list_columns(640.), 4);
        assert_eq!(list_columns(639.), 2);
        // The narrowest page: 704 px of window, the sidebar and the gutters out.
        let narrowest = 704. - crate::nav_mode::SIDEBAR_WIDTH - 2. * 28.;
        assert_eq!(list_columns(narrowest), 2);
    }

    #[test]
    fn the_rows_are_cut_from_the_list_and_take_one_card_more_without_a_change() {
        let cards = desktop_cards(&summary(2, 9)).len();
        assert_eq!(cards, 4);
        // Four cards: one row of four, two rows of two. The count does not depend on the desktop.
        assert_eq!(list_rows(cards, LIST_COLUMNS), 1);
        assert_eq!(list_rows(cards, LIST_COLUMNS_NARROW), 2);
        assert_eq!(
            list_rows(desktop_cards(&summary(0, 0)).len(), LIST_COLUMNS),
            1
        );
        // A fifth card opens a second row on four columns, a third on two.
        assert_eq!(list_rows(cards + 1, LIST_COLUMNS), 2);
        assert_eq!(list_rows(cards + 1, LIST_COLUMNS_NARROW), 3);
        assert_eq!(list_rows(0, LIST_COLUMNS), 0);
    }

    /// The height of the page at the opening size (`layout::opening_size`, 644).
    const OPENING_HEIGHT: f32 = 644.;

    #[test]
    fn the_plan_at_the_opening_height_is_240_with_two_rows_and_290_with_one() {
        // The window is 644 px high and keeps `HOME_RESERVED_ROWS` rows for the cards: two rows
        // leave the plan its 240 px (200 px of map and its frame). The four cards take one row on
        // four columns, so the plan has 290 px there and nothing is empty under it.
        assert_eq!(plan_height(OPENING_HEIGHT, CHROME, 2, Above::PLAIN), 240.);
        assert_eq!(plan_height(OPENING_HEIGHT, CHROME, 1, Above::PLAIN), 290.);
        assert_eq!(
            plan_height(OPENING_HEIGHT, CHROME, 2, Above::PLAIN),
            crate::layout::OPENING_MAP_HEIGHT
        );
        // The frame of a plan of 240 holds a map of 200 inside its inset and border.
        assert_eq!(240. - 2. * (STAGE_INSET + 1.), 200.);
    }

    #[test]
    fn the_banner_costs_72_px_and_the_plan_is_218_with_it() {
        assert_eq!(
            plan_height(
                OPENING_HEIGHT,
                CHROME,
                1,
                Above {
                    desktop_banner: 1,
                    ..Above::PLAIN
                }
            ),
            218.
        );
        // What the banner takes, measured from the kit's: a title and one line of text at 17.4 px
        // between 10 px of padding and a 1 px border, then the gap of the page under it. A sentence
        // that wraps takes another line of 17.4 px: the room holds the one line of the opening
        // width, and only the screen says whether the sentence stays on it.
        let banner = 2. * 10. + 2. * 1. + 2. * 17.4;
        assert!((BANNER_ROOM - (banner + PAGE_GAP)).abs() < 1., "{banner}");
    }

    #[test]
    fn the_plan_takes_what_is_left() {
        // Inside the bounds, every row of the list and the banner cost exactly their height, and
        // the plan fills the rest: nothing is empty under the list.
        let window = 650.;
        let one = plan_height(window, CHROME, 1, Above::PLAIN);
        assert_eq!(one, window - kept_around() - list_height(1));
        assert!((MIN_MAP_HEIGHT..=MAX_MAP_HEIGHT).contains(&one), "{one}");
        assert_eq!(
            plan_height(window, CHROME, 2, Above::PLAIN),
            one - ROW_HEIGHT
        );
        assert_eq!(
            plan_height(
                window,
                CHROME,
                1,
                Above {
                    desktop_banner: 1,
                    ..Above::PLAIN
                }
            ),
            one - BANNER_ROOM
        );
    }

    #[test]
    fn the_plan_is_kept_between_200_and_300() {
        assert_eq!(plan_height(300., CHROME, 2, Above::PLAIN), MIN_MAP_HEIGHT);
        assert_eq!(
            plan_height(
                0.,
                CHROME,
                5,
                Above {
                    desktop_banner: 1,
                    ..Above::PLAIN
                }
            ),
            MIN_MAP_HEIGHT
        );
        assert_eq!(plan_height(2000., CHROME, 1, Above::PLAIN), MAX_MAP_HEIGHT);
        assert_eq!(
            plan_height(
                2000.,
                CHROME,
                5,
                Above {
                    desktop_banner: 1,
                    ..Above::PLAIN
                }
            ),
            MAX_MAP_HEIGHT
        );
        assert_eq!((MIN_MAP_HEIGHT, MAX_MAP_HEIGHT), (200., 300.));
        for window in [400., 500., 600., 644., 800., 1000.] {
            for rows in 1..=4 {
                for (desktop_banner, link_banner, note) in [
                    (0, false, true),
                    (1, false, true),
                    (2, false, false),
                    (0, true, true),
                    (0, true, false),
                ] {
                    let above = Above {
                        desktop_banner,
                        crash_banner: 0,
                        link_banner,
                        note,
                    };
                    let height = plan_height(window, CHROME, rows, above);
                    assert!(
                        (200. ..=300.).contains(&height),
                        "{window} {rows} {above:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_page_shares_its_margins_with_the_other_pages() {
        assert_eq!(PAGE_TOP, crate::section::PAGE_TOP);
        assert_eq!(PAGE_BOTTOM, crate::section::PAGE_BOTTOM);
    }

    /// An estimate, not a measure (no window here): `Desktop not running` and `Core not connected`
    /// beside the fold button on the 184 px sidebar. The advance of 0.5 em is that of the Latin text
    /// of the shell font, and the line is cut by an ellipsis if it is wrong; the screen decides.
    #[test]
    fn the_worst_health_lines_have_room_beside_the_fold_button() {
        let t = Tokens::fallback();
        // The foot of the sidebar: its rule, the left margin, the gap and the right margin around
        // the small button.
        let room = crate::nav_mode::SIDEBAR_WIDTH
            - 1.
            - t.spacing.xl
            - t.spacing.sm
            - t.spacing.control_height_sm
            - t.spacing.sm;
        assert_eq!(room, 127.);
        let lines = data::status_lines(
            &CoreState::Disconnected,
            Some(DesktopState {
                running: false,
                started_unix_ms: None,
            }),
        );
        assert_eq!(lines[0].text, "Core not connected");
        assert_eq!(lines[1].text, "Desktop not running");
        for line in lines {
            // The dot of 7 px and its gap of 7.
            let needed = 14. + line.text.chars().count() as f32 * t.typography.small * 0.5;
            assert!(needed <= room, "{}: {needed} px for {room}", line.text);
        }
    }

    #[test]
    fn an_object_names_itself_from_18_px_of_thickness() {
        assert!(!shows_name(false, 200., 17.));
        assert!(shows_name(false, 200., 18.));
        // 22 px was the old threshold: a thin Bar between the two now reads its name.
        assert!(shows_name(false, 200., 20.));
        // Short or vertical, it keeps its glyph only.
        assert!(!shows_name(false, 89., 30.));
        assert!(shows_name(false, 90., 30.));
        assert!(!shows_name(true, 200., 200.));
    }

    #[test]
    fn the_note_mentions_the_dotted_objects_only_when_there_is_one() {
        let plain = map_note(true, 3, false, false).unwrap();
        assert_eq!(plain, "Click a Bar or a Dock to customize it.");
        assert!(!plain.contains("dotted"));
        assert_eq!(
            map_note(true, 3, true, false),
            Some("Click a Bar or a Dock to customize it. A dotted one is not saved yet.")
        );
        assert!(
            map_note(true, 0, false, false)
                .unwrap()
                .starts_with("Nothing is placed")
        );
    }

    /// While objects are set apart under the map, the line says once that they are dragged
    /// onto an edge, and still mentions the dotted ones.
    #[test]
    fn the_note_tells_the_drag_while_objects_are_set_apart() {
        assert_eq!(
            map_note(true, 3, false, true),
            Some("Click a Bar or a Dock to customize it, or drag one from below onto an edge.")
        );
        assert_eq!(
            map_note(true, 3, true, true),
            Some(
                "Click a Bar or a Dock to customize it, or drag one from below onto an edge. A \
                 dotted one is not saved yet."
            )
        );
        assert_eq!(map_note(false, 3, true, true), None);
    }

    /// Without the core nothing can be done from the plan: no line asks for a gesture that is
    /// impossible, and the room of the line goes back to the plan.
    #[test]
    fn without_the_core_there_is_no_note_and_the_plan_takes_its_room() {
        assert_eq!(map_note(false, 0, false, false), None);
        assert_eq!(map_note(false, 3, true, false), None);
        let with = plan_height(OPENING_HEIGHT, CHROME, 2, Above::PLAIN);
        let without = plan_height(
            OPENING_HEIGHT,
            CHROME,
            2,
            Above {
                note: false,
                ..Above::PLAIN
            },
        );
        assert_eq!(without, with + NOTE_ROOM);
    }

    /// The banner of the desktop that names the core as well takes a second line.
    #[test]
    fn a_second_line_of_the_desktop_banner_takes_its_room() {
        let window = 700.;
        let one = plan_height(
            window,
            CHROME,
            1,
            Above {
                desktop_banner: 1,
                ..Above::PLAIN
            },
        );
        let two = plan_height(
            window,
            CHROME,
            1,
            Above {
                desktop_banner: 2,
                ..Above::PLAIN
            },
        );
        assert!((one - two - BANNER_LINE).abs() < 0.01, "{one} {two}");
    }

    #[test]
    fn the_crash_banner_takes_its_room_beside_the_desktop_one() {
        // A window where the plan is just under its bound: what the banner takes shows whole.
        let window = OPENING_HEIGHT + 9.;
        let plain = plan_height(window, CHROME, 1, Above::PLAIN);
        assert!(plain < MAX_MAP_HEIGHT, "{plain}");
        let crash = plan_height(
            window,
            CHROME,
            1,
            Above {
                crash_banner: CRASH_BANNER_LINES,
                ..Above::PLAIN
            },
        );
        assert!(
            (plain - crash - (BANNER_ROOM + BANNER_LINE)).abs() < 0.01,
            "{plain} {crash}"
        );
        // Both banners: the map keeps its least height, the page scrolls a little.
        let both = plan_height(
            window,
            CHROME,
            1,
            Above {
                desktop_banner: 1,
                crash_banner: CRASH_BANNER_LINES,
                ..Above::PLAIN
            },
        );
        assert_eq!(both, MIN_MAP_HEIGHT);
    }

    /// The banner of the link takes its room too: the page does not scroll for it.
    #[test]
    fn the_banner_of_the_link_takes_room_from_the_plan() {
        let window = 650.;
        let plain = plan_height(window, CHROME, 1, Above::PLAIN);
        let linked = plan_height(
            window,
            CHROME,
            1,
            Above {
                link_banner: true,
                ..Above::PLAIN
            },
        );
        assert_eq!(linked, plain - LINK_BANNER_ROOM);
        // The 20 px above it, then a banner of 48 px (one line of text between two borders and its
        // padding, measured on a capture).
        assert_eq!(LINK_BANNER_ROOM, crate::header::STATUS_BANNER_TOP + 48.);
    }

    #[test]
    fn the_banner_and_the_rows_lead_to_lines_that_exist() {
        // The button names the line it lands on; its part opens without the core.
        let (section, line) = crate::advanced::locate(Tool::RestartGloof.line_id())
            .expect("the tool is a line of System");
        assert_eq!((section.id, line), ("troubleshooting", "restart-gloof"));
        // The row `Windows` names the part, whose first line takes the focus.
        let (section, line) = crate::advanced::locate("windows").expect("the part exists");
        assert_eq!((section.id, line), ("windows", "start-with-windows"));
        assert_eq!(data::DESKTOP_DOWN, "Desktop not running");
        assert_eq!(
            data::desktop_down_text(&CoreState::Connected { version: None }),
            "The Bars and Docks are not on screen. Restart gloof, or reset the layout."
        );
    }

    #[test]
    fn a_process_says_when_it_started() {
        let (now, _) = crate::updates::clock();
        let started = started_unix_ms(std::process::id()).expect("this process has a start time");
        // This test binary started a moment ago, never in the future, never a day before.
        assert!(started <= now, "{started} <= {now}");
        assert!(now - started < 24 * 3_600_000, "{started} vs {now}");
        // A process that does not exist has none.
        assert_eq!(started_unix_ms(u32::MAX), None);
    }

    /// The statics are shared: one test holds them for the demonstration and for the system.
    #[test]
    fn the_demonstration_replaces_what_the_system_says_and_the_system_answers_without_it() {
        apply_demo("home");
        let up = desktop_state().expect("the demonstration answers");
        assert!(up.running);
        let (now, _) = crate::updates::clock();
        // Two hours, as the demonstration says it.
        let ago = up.started_unix_ms.map(|at| now - at);
        assert!(ago.is_some_and(|ago| (2 * 3_600_000..2 * 3_600_000 + 60_000).contains(&ago)));

        apply_demo("home-down");
        assert_eq!(
            desktop_state(),
            Some(DesktopState {
                running: false,
                started_unix_ms: None
            })
        );

        // Without a demonstration the process list answers: Some, whatever runs on this PC, and
        // a desktop that runs has a start time no later than now.
        demo_desktop(None);
        let real = desktop_state().expect("the system lists its processes");
        if real.running {
            assert!(real.started_unix_ms.is_none_or(|at| at <= now + 1_000));
        } else {
            assert_eq!(real.started_unix_ms, None);
        }
    }
}

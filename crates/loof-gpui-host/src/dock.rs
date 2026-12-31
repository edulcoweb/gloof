//! Dock drawn by GPUI in R2: a single drawing per item, at rest as during the gesture.
//! The mechanics take over `dock.html` and the item validated on the bridge: 5 px
//! threshold between click and drag, damped spring of the gloof-dock-organic-motion Effect (its Drag group),
//! neighbors that make room, drop when the spring settles; pickup and tilt through the group
//! transform of patch 10, drag shadow through a precomputed silhouette; wave (magnification) of
//! the gloof-dock-organic-motion Effect (its Magnification group), relaxed at pickup. Applications, icons and order come from
//! the core; clicks and drops go back to it as commands.
//!
//! The geometry is computed along the Dock's edge: `x`, `width`, `left` and `center`
//! measure along that edge whatever its side, heights measure away from it. Only the boundaries
//! (pointer, layout, glass regions) turn them into window coordinates, through [`EdgeLayout`].
use crate::args::Edge;
use crate::dock_theme::{self, Theme};
use crate::icon_filter::IconFilter;
use crate::module_presence::{self, Presence};
use gpui::{
    BoxShadow, Context, DispatchPhase, FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent,
    Window, canvas, deferred, div, img, point, prelude::*, px, rgb,
};
use loof_ipc::dock::IconContrast;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, mpsc::Sender},
    time::Instant,
};

/// Default values of the Drag group of the gloof-dock-organic-motion Effect (`effect.toml`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Organic {
    /// Effect disabled: the item follows the pointer without a spring and settles as soon as
    /// released.
    pub enabled: bool,
    pub pickup_scale: f32,
    pub rise: f32,
    pub spring: f32,
    pub momentum: f32,
    pub tilt: f32,
    pub tilt_limit: f32,
    pub pop_ms: f32,
    pub pop_easing: CubicBezier,
    /// Relaxation of the wave at pickup (`--drag-relax-duration`/`--drag-relax-easing`).
    pub relax_ms: f32,
    pub relax_easing: CubicBezier,
    /// Grouping gesture: how long a dragged icon rests over the centre of another item
    /// before the gesture switches from reordering to grouping (`--drag-group-dwell`).
    pub group_dwell_ms: f32,
    /// Size of the container growing around the target, relative to a Dock icon.
    pub group_scale: f32,
    /// Duration and easing of the grouping animation, reversed when the pointer moves away.
    pub group_ms: f32,
    pub group_easing: CubicBezier,
}

impl Default for Organic {
    fn default() -> Self {
        Self {
            enabled: true,
            pickup_scale: 2.0,
            rise: 12.,
            spring: 0.18,
            momentum: 0.8,
            tilt: 0.7,
            tilt_limit: 20.,
            pop_ms: 340.,
            pop_easing: CubicBezier::POP,
            relax_ms: 160.,
            relax_easing: CubicBezier::EASE,
            group_dwell_ms: 350.,
            group_scale: 1.15,
            group_ms: 260.,
            group_easing: CubicBezier::GROUP,
        }
    }
}

/// Default values of the Magnification group of the gloof-dock-organic-motion Effect (`effect.toml`) and the
/// `--wave-duration`/`--wave-easing` transition of the base CSS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Magnification {
    pub scale: f32,
    pub range: f32,
    pub duration_ms: f32,
    pub easing: CubicBezier,
    /// The edge of the capsule rises over the magnified icons.
    pub follow: bool,
    /// How far that edge stays above the highest icon, px.
    pub margin: f32,
    /// How round it is: the width of the gaussian that smooths it, in item strides.
    pub smoothness: f32,
}

impl Default for Magnification {
    fn default() -> Self {
        Self {
            scale: 2.0,
            range: 100.,
            duration_ms: 50.,
            easing: CubicBezier::EASE_OUT,
            follow: true,
            margin: 8.,
            smoothness: 0.9,
        }
    }
}

impl Magnification {
    /// Scale of the `dock.html` wave for a rest center at `distance` from the pointer.
    pub fn scale_at(&self, distance: f32) -> f32 {
        let distance = distance.abs();
        if distance >= self.range {
            1.
        } else {
            1. + (self.scale - 1.) * (distance / self.range * std::f32::consts::FRAC_PI_2).cos()
        }
    }
}

/// Layout that follows the Dock's edge: "along" runs along the edge, "across" away from it.
pub(crate) trait EdgeLayout: gpui::Styled + Sized {
    /// Size along the edge.
    fn along(self, edge: Edge, length: f32) -> Self {
        if edge.lateral() {
            self.h(px(length))
        } else {
            self.w(px(length))
        }
    }

    /// Size away from the edge.
    fn across(self, edge: Edge, length: f32) -> Self {
        if edge.lateral() {
            self.w(px(length))
        } else {
            self.h(px(length))
        }
    }

    /// Offset along the edge.
    fn shift_along(self, edge: Edge, offset: f32) -> Self {
        if edge.lateral() {
            self.top(px(offset))
        } else {
            self.left(px(offset))
        }
    }

    /// Margin before an element, along the edge; a negative one pulls what follows toward it.
    fn margin_before(self, edge: Edge, margin: f32) -> Self {
        if edge.lateral() {
            self.mt(px(margin))
        } else {
            self.ml(px(margin))
        }
    }

    /// Offset on the other axis, in window coordinates.
    fn shift_across(self, edge: Edge, offset: f32) -> Self {
        if edge.lateral() {
            self.left(px(offset))
        } else {
            self.top(px(offset))
        }
    }

    /// Offset toward the screen edge; negative moves into the screen.
    fn shift_to_edge(self, edge: Edge, offset: f32) -> Self {
        self.shift_across(edge, if edge.near() { -offset } else { offset })
    }

    /// Children flow along the edge.
    fn flow_along(self, edge: Edge) -> Self {
        if edge.lateral() {
            self.flex_col()
        } else {
            self.flex_row()
        }
    }

    /// Children flow away from the edge.
    fn flow_across(self, edge: Edge) -> Self {
        if edge.lateral() {
            self.flex_row()
        } else {
            self.flex_col()
        }
    }

    /// Children of a container flowing along the edge rest against the screen edge.
    fn hug_edge(self, edge: Edge) -> Self {
        if edge.near() {
            self.items_start()
        } else {
            self.items_end()
        }
    }

    /// Children of a container flowing across rest against the screen edge.
    fn pack_edge(self, edge: Edge) -> Self {
        if edge.near() {
            self.justify_start()
        } else {
            self.justify_end()
        }
    }

    /// Margins of an item slot: `along` on both sides along the edge, `outer` toward the screen
    /// edge and `inner` toward the screen.
    fn slot_margins(self, edge: Edge, along: f32, outer: f32, inner: f32) -> Self {
        let (along, outer, inner) = (px(along), px(outer), px(inner));
        match edge {
            Edge::Bottom => self.mx(along).mb(outer).mt(inner),
            Edge::Top => self.mx(along).mt(outer).mb(inner),
            Edge::Left => self.my(along).ml(outer).mr(inner),
            Edge::Right => self.my(along).mr(outer).ml(inner),
        }
    }

    /// Padding on the screen-edge side.
    fn pad_edge(self, edge: Edge, padding: f32) -> Self {
        let padding = px(padding);
        match edge {
            Edge::Bottom => self.pb(padding),
            Edge::Top => self.pt(padding),
            Edge::Left => self.pl(padding),
            Edge::Right => self.pr(padding),
        }
    }

    /// Padding at the start and the end along the edge: left and right, or top and bottom.
    fn pad_ends(self, edge: Edge, start: f32, end: f32) -> Self {
        if edge.lateral() {
            self.pt(px(start)).pb(px(end))
        } else {
            self.pl(px(start)).pr(px(end))
        }
    }

    /// Padding at both ends along the edge.
    fn pad_along(self, edge: Edge, padding: f32) -> Self {
        if edge.lateral() {
            self.py(px(padding))
        } else {
            self.px(px(padding))
        }
    }

    /// No minimum size along the edge: the element may shrink below its content.
    fn shrink_along(self, edge: Edge) -> Self {
        if edge.lateral() {
            self.min_h_0()
        } else {
            self.min_w_0()
        }
    }
}

impl<T: gpui::Styled> EdgeLayout for T {}

/// Diagnosis trace of the drag gesture: one line per frame of a drag in `dock-trace.log`,
/// next to the other logs, only while `dock-trace.on` exists there when the host starts.
mod gesture_trace {
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};

    fn file() -> Option<&'static Mutex<std::fs::File>> {
        static TRACE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();
        TRACE
            .get_or_init(|| {
                // Unit tests never write into the owner's logs.
                if cfg!(test) {
                    return None;
                }
                let dir = loof_profile::logs::dir()?;
                if !dir.join("dock-trace.on").exists() {
                    return None;
                }
                loof_profile::logs::open_bounded(&dir.join("dock-trace.log"))
                    .ok()
                    .map(Mutex::new)
            })
            .as_ref()
    }

    pub fn on() -> bool {
        file().is_some()
    }

    pub fn line(args: std::fmt::Arguments) {
        if let Some(file) = file()
            && let Ok(mut file) = file.lock()
        {
            let _ = writeln!(file, "{args}");
        }
    }
}

/// Coordinate of a window point along the edge.
fn along_of(edge: Edge, position: gpui::Point<gpui::Pixels>) -> f32 {
    f32::from(if edge.lateral() {
        position.y
    } else {
        position.x
    })
}

/// Dock surface options published by the core (`SurfaceSpec`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Screen edge the Dock rests against: the whole drawing follows it.
    pub edge: Edge,
    /// Thumbnails of the windows on hover.
    pub preview: bool,
    /// Layout of the fan of thumbnails.
    pub preview_layout: crate::preview::Layout,
    /// Live thumbnails in the previews, drawn by the GPUI popup.
    pub preview_thumbnails: bool,
    /// Auto-hide of the floating Dock; `None` when it is disabled or the Dock reserves space.
    pub auto_hide: Option<AutoHide>,
    /// What stays at the screen edge once the Dock has fully retracted. Only read with an
    /// auto-hide.
    pub collapsed_hint: crate::dock_handle::CollapsedHint,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            edge: Edge::Bottom,
            preview: true,
            preview_layout: crate::preview::Layout::default(),
            preview_thumbnails: false,
            auto_hide: None,
            collapsed_hint: crate::dock_handle::CollapsedHint::default(),
        }
    }
}

/// Representation of the window counter (`window_counter` option).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WindowCounter {
    Number,
    #[default]
    Dots,
}

/// Grouping of the pinned ones (`group_pinned` option): block at the head, at the tail, or
/// persisted order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroupPinned {
    #[default]
    Start,
    End,
    Ungrouped,
}

/// Which applications the module lists (option `show`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    All,
    /// Pinned applications only: the module works as a launcher.
    Pinned,
    /// Applications with a window only, pinned or not.
    Running,
}

impl Show {
    /// The option as written; absent or unknown is the default (`all`).
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("pinned") => Self::Pinned,
            Some("running") => Self::Running,
            _ => Self::default(),
        }
    }

    fn lists(self, entry: &Entry) -> bool {
        match self {
            Self::All => true,
            Self::Pinned => entry.pinned,
            Self::Running => !entry.windows.is_empty(),
        }
    }
}

/// Options of the `applications` module of a Dock, received in the surface declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applications {
    pub show: Show,
    /// Whether the counter is drawn at all (`show_window_counter`).
    pub show_counter: bool,
    pub counter: WindowCounter,
    /// Count from one window instead of two (`window_counter_from_one`).
    pub counter_from_one: bool,
    pub indicator: bool,
    /// Hide the indicator of the application that has focus.
    pub hide_indicator_when_focused: bool,
    pub group_pinned: GroupPinned,
    /// Separator between the block of pinned applications and the open ones.
    pub separator: bool,
    /// How far an icon must be dragged off the Dock, toward the inside of the screen, to be
    /// unpinned on release (`unpin_distance`); 0 turns the gesture off.
    pub unpin_distance: u32,
    /// How long it waits there before it is ready, in milliseconds (`unpin_delay`): a quick swing
    /// past the edge unpins nothing.
    pub unpin_delay: u32,
}

/// Product defaults of the registry (`modules.applications.*`).
impl Default for Applications {
    fn default() -> Self {
        Self {
            show: Show::default(),
            show_counter: true,
            counter: WindowCounter::default(),
            counter_from_one: true,
            indicator: false,
            hide_indicator_when_focused: true,
            group_pinned: GroupPinned::default(),
            separator: true,
            unpin_distance: 64,
            unpin_delay: 60,
        }
    }
}

impl Applications {
    /// Options of the first `applications` module declared by the surface; defaults without it.
    pub fn from_config(config: &serde_json::Value) -> Self {
        let Some(options) = applications_options(config) else {
            return Self::default();
        };
        let flag = |key: &str, fallback: bool| {
            options
                .get(key)
                .and_then(Value::as_bool)
                .unwrap_or(fallback)
        };
        let base = Self::default();
        let show = Show::parse(options.get("show").and_then(Value::as_str));
        // A running-only list has no pinned block: no grouping, no separator.
        let blocks = show != Show::Running;
        Self {
            show,
            show_counter: flag("show_window_counter", base.show_counter),
            counter: match options.get("window_counter").and_then(Value::as_str) {
                Some("number") => WindowCounter::Number,
                Some("dots") => WindowCounter::Dots,
                _ => base.counter,
            },
            counter_from_one: flag("window_counter_from_one", base.counter_from_one),
            indicator: flag("show_open_indicator", base.indicator),
            hide_indicator_when_focused: flag(
                "hide_open_indicator_when_focused",
                base.hide_indicator_when_focused,
            ),
            group_pinned: match options.get("group_pinned").and_then(Value::as_str) {
                _ if !blocks => GroupPinned::Ungrouped,
                Some("start") => GroupPinned::Start,
                Some("end") => GroupPinned::End,
                Some("ungrouped") => GroupPinned::Ungrouped,
                _ => base.group_pinned,
            },
            separator: blocks && flag("separator", base.separator),
            unpin_distance: options
                .get("unpin_distance")
                .and_then(Value::as_u64)
                .map_or(base.unpin_distance, |distance| distance.min(400) as u32),
            unpin_delay: options
                .get("unpin_delay")
                .and_then(Value::as_u64)
                .map_or(base.unpin_delay, |delay| delay.min(1_000) as u32),
        }
    }

    /// Number of windows from which the counter appears.
    fn counter_from(&self) -> usize {
        if self.counter_from_one { 1 } else { 2 }
    }

    /// Whether an app with `windows` windows wears the counter in this `style`.
    fn counts(&self, windows: usize, style: WindowCounter) -> bool {
        self.show_counter && self.counter == style && windows >= self.counter_from()
    }
}

/// Options of the first `applications` module declared by the surface (`Null` when it declares
/// none); `None` without such a module.
fn applications_options(config: &Value) -> Option<&Value> {
    static NO_OPTIONS: Value = Value::Null;
    ["start", "center", "end"]
        .iter()
        .filter_map(|zone| config.get(zone)?.as_array())
        .flatten()
        .find(|module| module.get("type").and_then(Value::as_str) == Some("applications"))
        .map(|module| module.get("options").unwrap_or(&NO_OPTIONS))
}

impl Options {
    /// The previews of the `applications` module follow its options in a new surface declaration,
    /// which the core pushes when they change without a restart. A declaration without the
    /// module keeps what was there; a module without `preview` shows them, its default: Settings
    /// removes the key when they are turned back on, and the core has migrated the legacy surface
    /// `preview` into the module's options.
    fn with_previews_of(mut self, config: &Value) -> Self {
        let Some(options) = applications_options(config) else {
            return self;
        };
        let parsed = crate::bar_applications::Options::parse(options);
        self.preview = parsed.preview;
        self.preview_layout = parsed.layout;
        self.preview_thumbnails = parsed.thumbnails;
        self
    }

    /// The edge of a declaration the core pushed: a preview or a Save moves the Dock
    /// to another one, and it lays itself out along it at the next frame. A declaration without it
    /// keeps the edge it has.
    fn with_edge_of(mut self, config: &Value) -> Self {
        if let Some(edge) = config.get("edge").and_then(Value::as_str) {
            self.edge = Edge::parse(edge);
        }
        self
    }

    /// The auto-hide and the handle of a declaration the core pushed, as `SurfaceSpec` reads
    /// them at launch: `auto_hide` is the one the Dock applies (a Dock that reserves space has none).
    /// A declaration without them (a handshake of an older core) leaves the options as they are.
    fn with_hiding_of(mut self, config: &Value) -> Self {
        let Some(enabled) = config.get("auto_hide").and_then(Value::as_bool) else {
            return self;
        };
        let number = |key: &str, fallback: u32| {
            config
                .get(key)
                .and_then(Value::as_u64)
                .map_or(fallback, |value| value.min(u64::from(u32::MAX)) as u32)
        };
        let text = |key: &str, fallback: &'static str| {
            config.get(key).and_then(Value::as_str).unwrap_or(fallback)
        };
        self.auto_hide = AutoHide::declared(config).flatten();
        debug_assert_eq!(self.auto_hide.is_some(), enabled);
        self.collapsed_hint = crate::dock_handle::CollapsedHint::parse(
            text("collapsed_hint", "handle"),
            text("collapsed_hint_width", "dock"),
            number(
                "collapsed_hint_fixed_width",
                crate::dock_handle::FIXED_DEFAULT,
            ),
        );
        self
    }
}

/// Auto-hide settings (`auto_hide_delay`, `auto_hide_wake`, `auto_hide_wake_delay`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoHide {
    pub delay_ms: u32,
    /// Thickness of the wake zone at the screen edge, in physical pixels.
    pub wake_px: u32,
    pub wake_delay_ms: u32,
}

impl AutoHide {
    /// The auto-hide of a declaration the core pushed, for a Dock or a Bar: `None` when
    /// it says nothing of it (a handshake of an older core), `Some(None)` when it is off.
    pub fn declared(config: &Value) -> Option<Option<Self>> {
        let enabled = config.get("auto_hide").and_then(Value::as_bool)?;
        let number = |key: &str, fallback: u32| {
            config
                .get(key)
                .and_then(Value::as_u64)
                .map_or(fallback, |value| value.min(u64::from(u32::MAX)) as u32)
        };
        Some(enabled.then(|| Self {
            delay_ms: number("auto_hide_delay", 800),
            wake_px: number("auto_hide_wake", 4).clamp(1, 1_024),
            wake_delay_ms: number("auto_hide_wake_delay", 50),
        }))
    }
}

/// Auto-hide state of the former web host: retraction after pointer inactivity outside
/// the Dock, wake after a pause at the screen edge.
#[derive(Clone, Copy, Debug, Default)]
pub struct HideState {
    pub hidden: bool,
    idle_since: Option<Instant>,
    wake_since: Option<Instant>,
}

impl HideState {
    /// One tick; true when the state flips. `inside`: pointer on the Dock, gesture, menu or
    /// thumbnails; `at_edge`: pointer in the wake zone.
    pub fn tick(&mut self, config: &AutoHide, inside: bool, at_edge: bool, now: Instant) -> bool {
        let elapsed = |since: Instant| now.saturating_duration_since(since).as_millis();
        if !self.hidden {
            if inside {
                self.idle_since = None;
                return false;
            }
            let since = *self.idle_since.get_or_insert(now);
            if elapsed(since) >= config.delay_ms as u128 {
                *self = Self {
                    hidden: true,
                    ..Self::default()
                };
                return true;
            }
        } else {
            if !at_edge {
                self.wake_since = None;
                return false;
            }
            let since = *self.wake_since.get_or_insert(now);
            if elapsed(since) >= config.wake_delay_ms as u128 {
                *self = Self::default();
                return true;
            }
        }
        false
    }

    /// The pointer rests on the wake band of a retracted Dock and the dwell that brings it back
    /// runs.
    pub fn waking(&self) -> bool {
        self.hidden && self.wake_since.is_some()
    }

    /// The Dock must be out whatever the pointer does (it is the object Carve has selected): a
    /// retracted one comes back at once, an extended one never starts to retract. True when the state
    /// flips.
    pub fn hold(&mut self) -> bool {
        let flipped = self.hidden;
        *self = Self::default();
        flipped
    }

    /// A fullscreen application covers the Dock's screen: the auto-hide is suspended, the Dock
    /// retracts at once and the edge no longer wakes it until the fullscreen closes. A pause at the
    /// edge counts from scratch afterwards. True when the state flips.
    pub fn suspend(&mut self) -> bool {
        let flipped = !self.hidden;
        *self = Self {
            hidden: true,
            ..Self::default()
        };
        flipped
    }
}

/// Revealed zone of an extended Dock, in physical screen pixels: the whole length of
/// its screen edge, from the edge up to the top of the tallest capsule at rest, edge gap included.
/// It contains the wake zone, the transparency between and under the capsules, and the side
/// capsules (Start, system menu). As long as the pointer stays in it, the Dock stays extended:
/// without it, a pointer resting at the edge or beside the applications capsule made the Dock
/// retract, which the wake zone extended again at once, in a loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevealZone {
    /// `rcMonitor` of the Dock's screen: left, top, right, bottom.
    pub monitor: (f32, f32, f32, f32),
    /// Height of the capsules at rest plus the gap to the edge, in physical pixels.
    pub extent: f32,
    /// Thickness of the wake zone, in physical pixels.
    pub wake: f32,
    /// Screen edge the Dock rests against.
    pub edge: Edge,
}

impl RevealZone {
    /// Band of `depth` pixels against the Dock's edge, over the whole length of that edge.
    fn band(&self, x: f32, y: f32, depth: f32) -> bool {
        let (left, top, right, bottom) = self.monitor;
        let depth = depth.max(1.);
        let inside = x >= left && x < right && y >= top && y < bottom;
        inside
            && match self.edge {
                Edge::Top => y < top + depth,
                Edge::Bottom => y >= bottom - depth,
                Edge::Left => x < left + depth,
                Edge::Right => x >= right - depth,
            }
    }

    /// Pointer in the wake zone of a retracted Dock.
    pub fn at_edge(&self, x: f32, y: f32) -> bool {
        self.band(x, y, self.wake)
    }

    /// Pointer on the extended Dock, transparency and wake zone included.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.band(x, y, self.extent.max(self.wake))
    }
}

/// `dock.html` threshold between a click and a drag, in logical pixels.
pub const DRAG_THRESHOLD: f32 = 5.;

/// Where an icon dragged off the Dock is drawn while it waits to be unpinned: it follows the
/// pointer toward the inside of the screen as far as the window lets it.
fn follow_out(out: f32, room: f32, size: f32) -> f32 {
    out.min((room - size).max(0.))
}

/// How far `at` is from the edge of the screen side of `edge`, across it: `y` for a Dock at the
/// top or the bottom, `x` for a side Dock.
fn across_of(edge: Edge, at: gpui::Point<gpui::Pixels>) -> f32 {
    if edge.lateral() {
        f32::from(at.x)
    } else {
        f32::from(at.y)
    }
}

/// Pose of the grabbed item: translation in layout, scale and tilt through the group
/// transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub tilt_deg: f32,
}

/// Index of the slot whose rest center is closest to the target position.
pub fn slot_at(centers: &[f32], from: usize, dx: f32) -> usize {
    let x = centers.get(from).copied().unwrap_or(0.) + dx;
    let mut best = 0;
    let mut best_distance = f32::INFINITY;
    for (index, center) in centers.iter().enumerate() {
        let distance = (center - x).abs();
        if distance < best_distance {
            best_distance = distance;
            best = index;
        }
    }
    best
}

/// New order after a drop: removal then insertion at the gap's index.
pub fn reorder<T>(order: &mut Vec<T>, from: usize, to: usize) {
    if from < order.len() && to < order.len() {
        let item = order.remove(from);
        order.insert(to, item);
    }
}

/// Half width of the zone, around the rest centre of an item, where a dragged icon dwells to group
/// with it, as a fraction of the item size (the middle 60 % of the icon).
pub const GROUP_ENTER: f32 = 0.3;
/// The same zone once the gesture is armed: wider, so that a trembling hand does not disarm it.
pub const GROUP_LEAVE: f32 = 0.55;

/// The item, other than `from`, whose rest centre is within `half` of `x` (the dragged icon's
/// centre), the nearest one when several are.
pub fn centre_hit(centers: &[f32], from: usize, x: f32, half: f32) -> Option<usize> {
    centers
        .iter()
        .enumerate()
        .filter(|(index, center)| *index != from && (**center - x).abs() <= half)
        .min_by(|(_, a), (_, b)| (**a - x).abs().total_cmp(&(**b - x).abs()))
        .map(|(index, _)| index)
}

/// Where the item `from`, dragged over the centre of `target`, would land so that `target` stays
/// at rest: the slot just before it when coming from before, just after it otherwise. The items
/// passed on the way keep the room they made.
pub fn stay_beside(from: usize, target: usize) -> usize {
    if target > from {
        target - 1
    } else {
        target + 1
    }
}

/// The slot of the item `from` dragged to `x` when an item gives up its place only once `x` is past
/// its centre by more than `half` (its grouping zone): forward, every item after `from` whose zone
/// `x` has left behind; backward, every item before it.
pub fn passed_slot(centers: &[f32], from: usize, x: f32, half: f32) -> usize {
    let start = centers.get(from).copied().unwrap_or(x);
    if x >= start {
        from + centers
            .iter()
            .skip(from + 1)
            .filter(|center| x > **center + half)
            .count()
    } else {
        from - centers
            .iter()
            .take(from)
            .filter(|center| x < **center - half)
            .count()
    }
}

pub(crate) fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// A group gathers the windows of the applications it holds.
fn absorb(group: &mut Entry, item: &Entry) {
    group.windows.extend(item.windows.iter().copied());
    group.minimized.extend(item.minimized.iter().copied());
    group.focused = group.focused.or(item.focused);
}

/// Timing of the grouping gesture, apart from the drawing: the dragged icon stops over
/// the centre of another item (`hovering`), stays there for the dwell (`armed`: reordering gives
/// way to grouping) and leaves it (back to `Idle`: reordering again).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum GroupIntent {
    #[default]
    Idle,
    /// Over the centre of `target` since `since`, not for long enough yet.
    Hovering { target: usize, since: Instant },
    /// The dwell is over: releasing groups the dragged item onto `target`.
    Armed { target: usize },
}

impl GroupIntent {
    /// The target a release would group onto.
    pub fn armed(&self) -> Option<usize> {
        match self {
            Self::Armed { target } => Some(*target),
            _ => None,
        }
    }

    /// One look at the gesture: `over` is the item whose centre the dragged icon is over, if any.
    /// Leaving it disarms at once; a new item restarts the dwell.
    pub fn update(&mut self, over: Option<usize>, now: Instant, dwell_ms: f32) {
        *self = match (*self, over) {
            (_, None) => Self::Idle,
            (Self::Armed { target }, Some(over)) if over == target => Self::Armed { target },
            (Self::Hovering { target, since }, Some(over)) if over == target => {
                let rested = now.saturating_duration_since(since).as_micros() as f32 / 1000.;
                if rested >= dwell_ms {
                    Self::Armed { target }
                } else {
                    Self::Hovering { target, since }
                }
            }
            (_, Some(target)) if dwell_ms <= 0. => Self::Armed { target },
            (_, Some(target)) => Self::Hovering { target, since: now },
        };
    }
}

#[derive(Clone, Debug)]
pub struct Drag {
    pub from: usize,
    pub current: usize,
    pub start_x: f32,
    pub target_dx: f32,
    vx: f32,
    vv: f32,
    grab: f32,
    dropping: bool,
    drop_dx: f32,
    /// Target block when the pinned ones are grouped: pinned or not. `None` outside grouping.
    pub block: Option<bool>,
    /// How far the pointer is beyond the face of the capsule toward the inside of the screen, in
    /// px; 0 over the Dock.
    pub out: f32,
    /// Since when the pointer is far enough off the Dock to unpin the item.
    pub out_since: Option<Instant>,
    /// How far the item is drawn off the Dock, following the pointer; it eases back once released.
    follow: f32,
}

impl Drag {
    pub fn new(from: usize, start_x: f32) -> Self {
        Self {
            from,
            current: from,
            start_x,
            target_dx: 0.,
            vx: 0.,
            vv: 0.,
            grab: 0.,
            dropping: false,
            drop_dx: 0.,
            block: None,
            out: 0.,
            out_since: None,
            follow: 0.,
        }
    }

    /// An item already released `dx` from its rest place, heading for `to`: the icon of a drop
    /// from outside the Dock, which the spring brings home like a reordered item let go there. It
    /// starts still and fully grabbed, so its pose is lifted while it is far.
    pub fn released(from: usize, dx: f32, to: f32) -> Self {
        Self {
            vx: dx,
            target_dx: dx,
            grab: 1.,
            dropping: true,
            drop_dx: to,
            ..Self::new(from, 0.)
        }
    }

    pub fn dropping(&self) -> bool {
        self.dropping
    }

    /// How far the icon is lifted, from 0 at rest to 1: it rises with the grab and, once
    /// released, settles as it nears its place. Nothing lifts without the Effect.
    pub fn lift(&self, organic: &Organic, stride: f32) -> f32 {
        if !organic.enabled {
            0.
        } else if self.dropping {
            ((self.vx - self.drop_dx).abs() / stride.max(1.)).min(1.)
        } else {
            self.grab
        }
    }

    /// One frame of the `tick` loop of `dock.html`. Returns the pose of the item
    /// and true when the drop has settled.
    pub fn step(&mut self, organic: &Organic, stride: f32, centers: &[f32]) -> (Pose, bool) {
        self.step_in(organic, stride, centers, None)
    }

    /// [`Self::step`] over `dt` seconds instead of one frame (the Liquid Effect): the same
    /// spring in closed form, so a 144 Hz screen draws the trajectory a 60 Hz one does.
    pub fn step_in(
        &mut self,
        organic: &Organic,
        stride: f32,
        centers: &[f32],
        dt: Option<f32>,
    ) -> (Pose, bool) {
        let target = if self.dropping {
            self.drop_dx
        } else {
            self.target_dx
        };
        // Frames of the reference screen this step lasts; one when it is the old per-frame step.
        let frames = dt.map_or(1., |dt| dt * crate::dock_liquid::REFERENCE_FPS);
        // Without the Effect, the neutral tokens (`--drag-spring:1`, `--drag-damp:0`) would freeze
        // the spring: direct following, like the non-organic branch of `dock.html`.
        if organic.enabled && dt.is_some() {
            self.spring_for(target, organic, frames);
        } else if organic.enabled {
            self.vv = (self.vv + (target - self.vx) * organic.spring) * organic.momentum;
            self.vx += self.vv;
        } else {
            self.vx = target;
            self.vv = 0.;
        }
        let tilt = (-self.vv * organic.tilt).clamp(-organic.tilt_limit, organic.tilt_limit);
        if organic.enabled && !self.dropping && self.grab < 1. {
            self.grab = (self.grab + 0.12 * frames).min(1.);
        }
        let lift = self.lift(organic, stride);
        let pose = Pose {
            dx: self.vx,
            // Dock at the bottom of the screen: the pickup lifts the item upward.
            dy: -organic.rise * lift,
            scale: 1. + (organic.pickup_scale - 1.) * lift,
            tilt_deg: tilt,
        };
        if !self.dropping {
            self.current = slot_at(centers, self.from, self.target_dx);
        }
        let settled = self.dropping
            && (!organic.enabled || ((self.vx - self.drop_dx).abs() < 0.4 && self.vv.abs() < 0.4));
        (pose, settled)
    }

    /// The spring over `frames` frames of the reference screen: its closed form, or whole frames
    /// when the spring has none (see [`crate::dock_liquid::drag_map`]).
    fn spring_for(&mut self, target: f32, organic: &Organic, frames: f32) {
        match crate::dock_liquid::drag_map(organic.spring, organic.momentum, frames) {
            Some(map) => {
                let (y, v) = (self.vx - target, self.vv);
                self.vx = target + map[0][0] * y + map[0][1] * v;
                self.vv = map[1][0] * y + map[1][1] * v;
            }
            None => {
                for _ in 0..(frames.round().max(1.) as usize) {
                    self.vv = (self.vv + (target - self.vx) * organic.spring) * organic.momentum;
                    self.vx += self.vv;
                }
            }
        }
    }

    /// Release: the spring target becomes the gap, measured between real centers.
    /// Drop toward a given offset: the item's place in the projected layout.
    pub fn release_to(&mut self, dx: f32) {
        self.dropping = true;
        self.drop_dx = dx;
    }
}

pub use loof_style::easing::CubicBezier;

use crate::dock_unpin::{DockAction, Leaving, Spot, Vanish, icon_center, in_window};
use loof_style::motion::Pose as AnswerPose;

pub(crate) use crate::tween::Transition;

/// Where each group of the Dock's items starts in the visual order of its entrance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct EntranceOrder {
    /// The leading modules of the applications capsule.
    leading: usize,
    apps: usize,
    /// The trailing modules of the applications capsule.
    trailing: usize,
    /// The modules of the capsule of each other zone.
    sides: [usize; 3],
    count: usize,
}

/// `filter: drop-shadow(0 10px 14px rgba(0,0,0,.5))` of `.item.dragging .ic`:
/// Gaussian blur (σ = radius / 2) of the icon's alpha, precomputed on the CPU at
/// twice the logical size. Returns the black PNG and its logical margin.
pub const DRAG_SHADOW: (f32, f32, f32) = (10., 14., 0.5);

pub fn silhouette(rgba: &[u8], width: u32, height: u32, icon: f32) -> Option<(Vec<u8>, u32, f32)> {
    let (_, radius, opacity) = DRAG_SHADOW;
    blurred_silhouette(rgba, width, height, icon, radius, opacity)
}

/// Silhouette of [`silhouette`] at the given CSS blur radius and opacity.
fn blurred_silhouette(
    rgba: &[u8],
    width: u32,
    height: u32,
    icon: f32,
    radius: f32,
    opacity: f32,
) -> Option<(Vec<u8>, u32, f32)> {
    const DENSITY: f32 = 2.;
    let side = (icon * DENSITY).round() as usize;
    let (width, height) = (width as usize, height as usize);
    if side == 0 || width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    // Alpha averaged per zone at the target density (object-fit: contain, square).
    let mut alpha = vec![0f32; side * side];
    for (index, value) in alpha.iter_mut().enumerate() {
        let (x, y) = (index % side, index / side);
        let (x0, x1) = (
            x * width / side,
            ((x + 1) * width / side).max(x * width / side + 1),
        );
        let (y0, y1) = (
            y * height / side,
            ((y + 1) * height / side).max(y * height / side + 1),
        );
        let mut sum = 0.;
        for sy in y0..y1.min(height) {
            for sx in x0..x1.min(width) {
                sum += rgba[(sy * width + sx) * 4 + 3] as f32 / 255.;
            }
        }
        *value = sum / ((x1 - x0) * (y1 - y0)) as f32;
    }
    let sigma = radius / 2. * DENSITY;
    let pad = (3. * sigma).ceil() as usize;
    let full = side + 2 * pad;
    let kernel: Vec<f32> = {
        let raw: Vec<f32> = (0..=2 * pad)
            .map(|i| (-((i as f32 - pad as f32).powi(2)) / (2. * sigma * sigma)).exp())
            .collect();
        let total: f32 = raw.iter().sum();
        raw.into_iter().map(|k| k / total).collect()
    };
    let mut padded = vec![0f32; full * full];
    for y in 0..side {
        padded[(y + pad) * full + pad..(y + pad) * full + pad + side]
            .copy_from_slice(&alpha[y * side..(y + 1) * side]);
    }
    let mut horizontal = vec![0f32; full * full];
    for y in 0..full {
        for x in 0..full {
            let mut sum = 0.;
            for (k, weight) in kernel.iter().enumerate() {
                let sx = x as isize + k as isize - pad as isize;
                if (0..full as isize).contains(&sx) {
                    sum += padded[y * full + sx as usize] * weight;
                }
            }
            horizontal[y * full + x] = sum;
        }
    }
    let mut out = vec![0u8; full * full * 4];
    for y in 0..full {
        for x in 0..full {
            let mut sum = 0.;
            for (k, weight) in kernel.iter().enumerate() {
                let sy = y as isize + k as isize - pad as isize;
                if (0..full as isize).contains(&sy) {
                    sum += horizontal[sy as usize * full + x] * weight;
                }
            }
            out[(y * full + x) * 4 + 3] = (sum * opacity * 255.).round().clamp(0., 255.) as u8;
        }
    }
    Some((out, full as u32, pad as f32 / DENSITY))
}

/// Images of an icon for an item size, a maximum magnification and a screen scale: decoding,
/// resampling and blurred silhouette, without Dock state (background computation).
fn build_images(
    path: &Path,
    icon: f32,
    lift: f32,
    scale: f32,
    filter: Option<IconFilter>,
    attention: Option<dock_theme::Glow>,
) -> Option<Images> {
    let bytes = std::fs::read(path).ok()?;
    let (rgba, width, height) = decode_rgba(&bytes)?;
    let png = |pixels: Vec<u8>, side: u32| {
        encode_rgba(&pixels, side, side).map(|png| {
            crate::image_release::shared(Arc::new(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                png,
            )))
        })
    };
    // The color treatment applies to the displayed image; the alpha, hence the silhouette, is
    // unchanged.
    let at = |logical: f32| {
        let side = (logical * scale).round().max(1.) as u32;
        let mut pixels = resample(&rgba, width, height, side)?;
        if let Some(filter) = &filter {
            filter.apply(&mut pixels);
        }
        png(pixels, side)
    };
    let shadow = silhouette(&rgba, width, height, icon)
        .and_then(|(pixels, side, margin)| png(pixels, side).map(|image| (image, margin)));
    // Halo of a Glow (Attention situation of the gloof-dock-app-response Effect, formerly the
    // gloof-dock-attention Effect), at the `attention-glow` radius.
    let glow = attention.and_then(|attention| {
        let (_, _, opacity) = DRAG_SHADOW;
        let (pixels, side, margin) =
            blurred_silhouette(&rgba, width, height, icon, attention.blur, opacity)?;
        png(glow_pixels(&pixels, attention.color), side).map(|image| (image, margin))
    });
    Some(Images {
        rest: at(icon)?,
        lifted: at(icon * lift)?,
        shadow,
        glow,
    })
}

fn decode_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buffer.truncate(info.buffer_size());
    Some((buffer, info.width, info.height))
}

pub(crate) fn encode_rgba(pixels: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(pixels).ok()?;
    }
    Some(out)
}

/// Item matrix: `scale()` and `rotate()` of `dock.html` around the `transform-origin` pivot,
/// in logical pixels (the translation stays in layout).
pub fn item_transform(center: (f32, f32), scale: f32, tilt_deg: f32) -> gpui::TransformationMatrix {
    if scale == 1. && tilt_deg == 0. {
        return gpui::TransformationMatrix::unit();
    }
    // Clockwise rotation on screen (y down), like CSS `rotate()`, then a
    // translation that keeps the pivot fixed: t = c - M·c.
    let (sin, cos) = tilt_deg.to_radians().sin_cos();
    let m = [[scale * cos, -scale * sin], [scale * sin, scale * cos]];
    gpui::TransformationMatrix {
        rotation_scale: m,
        translation: [
            center.0 - (m[0][0] * center.0 + m[0][1] * center.1),
            center.1 - (m[1][0] * center.0 + m[1][1] * center.1),
        ],
    }
}
/// Paints its child under the group transform (patch 10). Layout and hit areas
/// stay those of the untransformed child (captured gesture).
pub struct Transformed {
    child: gpui::AnyElement,
    scale: f32,
    tilt_deg: f32,
    /// `transform-origin` as a fraction of the child's bounds.
    origin: (f32, f32),
    /// `translate()` applied after the zoom, in logical pixels.
    offset: (f32, f32),
    /// Tests only: the name under which the paint reports what it drew, and the opacity the
    /// child was given (see [`probe`]).
    #[cfg(test)]
    tag: Option<(String, f32)>,
}

/// What the paint of the icons really drew, for the tests that watch the animations of the Dock
/// in a real GPUI window (`dock_render`): the rectangle of the icon after the transformation the
/// element applied, the opacity it was handed, and the strokes drawn around it.
#[cfg(test)]
pub(crate) mod probe {
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// One icon as the last paint drew it, in logical pixels of the window.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Painted {
        pub x: f32,
        pub y: f32,
        pub width: f32,
        pub height: f32,
        pub opacity: f32,
        /// How many times it was painted since the probe was cleared.
        pub paints: u32,
    }

    thread_local! {
        static ICONS: RefCell<HashMap<String, Painted>> = RefCell::new(HashMap::new());
        static RINGS: RefCell<HashMap<String, (loof_style::motion::Ring, u32)>> =
            RefCell::new(HashMap::new());
    }

    /// Forgets everything painted so far.
    pub fn clear() {
        ICONS.with(|icons| icons.borrow_mut().clear());
        RINGS.with(|rings| rings.borrow_mut().clear());
    }

    pub(super) fn icon(tag: &str, mut seen: Painted) {
        ICONS.with(|icons| {
            let mut icons = icons.borrow_mut();
            seen.paints = icons.get(tag).map_or(0, |last| last.paints) + 1;
            icons.insert(tag.to_owned(), seen);
        });
    }

    pub(super) fn ring(tag: &str, ring: loof_style::motion::Ring) {
        RINGS.with(|rings| {
            let mut rings = rings.borrow_mut();
            let paints = rings.get(tag).map_or(0, |last| last.1) + 1;
            rings.insert(tag.to_owned(), (ring, paints));
        });
    }

    /// The icon `tag` as it was last painted, if it was.
    pub fn painted(tag: &str) -> Option<Painted> {
        ICONS.with(|icons| icons.borrow().get(tag).copied())
    }

    /// The stroke last painted around the icon `tag`, if one was.
    pub fn ringed(tag: &str) -> Option<loof_style::motion::Ring> {
        RINGS.with(|rings| rings.borrow().get(tag).map(|ring| ring.0))
    }
}

impl Transformed {
    /// `.item.dragging`: pivot at the center.
    pub fn new(child: impl IntoElement, scale: f32, tilt_deg: f32) -> Self {
        Self {
            child: child.into_any_element(),
            scale,
            tilt_deg,
            origin: (0.5, 0.5),
            offset: (0., 0.),
            #[cfg(test)]
            tag: None,
        }
    }

    /// Tests only: reports what the paint drew under `tag`, `opacity` being the one the child was
    /// given.
    #[cfg(test)]
    pub fn tagged(mut self, tag: impl Into<String>, opacity: f32) -> Self {
        self.tag = Some((tag.into(), opacity));
        self
    }

    /// Zoom around `origin` (fraction of the bounds) then shift by `offset`.
    pub fn around(
        child: impl IntoElement,
        scale: f32,
        origin: (f32, f32),
        offset: (f32, f32),
    ) -> Self {
        Self {
            origin,
            offset,
            ..Self::new(child, scale, 0.)
        }
    }

    /// `.ic` of the wave: `transform-origin` at the middle of the item's screen edge.
    pub fn from_edge(child: impl IntoElement, scale: f32, edge: Edge) -> Self {
        Self {
            origin: match edge {
                Edge::Top => (0.5, 0.),
                Edge::Bottom => (0.5, 1.),
                Edge::Left => (0., 0.5),
                Edge::Right => (1., 0.5),
            },
            ..Self::new(child, scale, 0.)
        }
    }
}

impl IntoElement for Transformed {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl gpui::Element for Transformed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let pivot = (
            f32::from(bounds.origin.x) + f32::from(bounds.size.width) * self.origin.0,
            f32::from(bounds.origin.y) + f32::from(bounds.size.height) * self.origin.1,
        );
        let mut matrix = item_transform(pivot, self.scale, self.tilt_deg);
        matrix.translation[0] += self.offset.0;
        matrix.translation[1] += self.offset.1;
        #[cfg(test)]
        if let Some((tag, opacity)) = &self.tag {
            let [[a, b], [c, d]] = matrix.rotation_scale;
            let [tx, ty] = matrix.translation;
            let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            // The corners of the box the child lays out, where the transformation puts them.
            let corners = [
                (x, y),
                (x + width, y),
                (x, y + height),
                (x + width, y + height),
            ]
            .map(|(x, y)| (a * x + b * y + tx, c * x + d * y + ty));
            let (left, right) = corners
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), (x, _)| {
                    (lo.min(*x), hi.max(*x))
                });
            let (top, bottom) = corners
                .iter()
                .fold((f32::MAX, f32::MIN), |(lo, hi), (_, y)| {
                    (lo.min(*y), hi.max(*y))
                });
            probe::icon(
                tag,
                probe::Painted {
                    x: left,
                    y: top,
                    width: right - left,
                    height: bottom - top,
                    opacity: *opacity,
                    paints: 0,
                },
            );
        }
        window.loof_with_transformation(matrix, |window| self.child.paint(window, cx));
    }
}

/// A Dock application as the core publishes it: pinned and/or with windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub label: String,
    /// URL of the core's icon cache (`https://loof.icons/<file>`).
    pub icon: Option<String>,
    pub windows: Vec<loof_ipc::dock::WindowId>,
    pub focused: Option<loof_ipc::dock::WindowId>,
    /// Minimized windows of the application.
    pub minimized: Vec<loof_ipc::dock::WindowId>,
    pub pinned: bool,
    /// Applications held by a group, in the group's order; empty for an application.
    /// On a group, `windows`, `focused` and `minimized` gather those of all its applications.
    pub items: Vec<Entry>,
    /// What the item is: an application (also the kind of a group tile), or a pinned file or folder.
    pub kind: EntryKind,
    /// How the icon is drawn against its ground: the choice made for the application.
    pub contrast: IconContrast,
}

/// What a pinned item of the Dock is. The core decides it from the file
/// system when it resolves a pin; only a hint for drawing and opening reaches the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntryKind {
    /// An executable, a shortcut or a packaged application: it can run and have windows.
    #[default]
    Application,
    Folder,
    File,
}

impl EntryKind {
    /// The kind a snapshot announces (`PinnedEntry::kind`). Absent, or a kind this host does not
    /// know, is an application: the item behaves as it always did.
    pub fn from_wire(kind: Option<&str>) -> Self {
        match kind {
            Some(loof_ipc::dock::KIND_FOLDER) => Self::Folder,
            Some(loof_ipc::dock::KIND_FILE) => Self::File,
            _ => Self::Application,
        }
    }
}

impl Entry {
    /// The cache key of this item's icon: its file and the contrast of its application.
    pub(crate) fn icon_key(&self) -> Option<IconKey> {
        self.icon.clone().map(|url| (url, self.contrast))
    }

    /// A group tile rather than an application.
    pub fn is_group(&self) -> bool {
        crate::dock_group::is_group_key(&self.key)
    }

    /// A real application: it can run, show window counters and thumbnails, and be closed. Neither
    /// a group tile nor a pinned file or folder is one.
    pub fn is_application(&self) -> bool {
        !self.is_group() && self.kind == EntryKind::Application
    }

    /// A pinned item that stays pinned for good: a group, a file or a folder. Dragged past the
    /// separator it would be unpinned, which removes it, so it stays in the pinned block.
    pub fn is_permanent(&self) -> bool {
        !self.is_application()
    }

    /// Owner of the popups (Flyout, menu) opened for this item on the Dock `surface`: a second
    /// click on the tile closes them. Only a group and a folder have a Flyout.
    pub fn flyout_owner(&self, surface: &str) -> Option<String> {
        if self.is_group() {
            Some(crate::dock_group::owner(surface, &self.key))
        } else if self.kind == EntryKind::Folder {
            Some(crate::dock_folder::owner(surface, &self.key))
        } else {
            None
        }
    }
}

pub use crate::core_link::Command;

/// Delay granted to the core to read the jump list tasks before opening the menu without them.
pub(crate) const JUMPLIST_WAIT: std::time::Duration = std::time::Duration::from_millis(400);

/// Click on an item, like the taskbar but for the whole application: in the foreground with no
/// minimized window, all its windows are minimized; otherwise all come back to the foreground
/// (restored if minimized), the focused window (or the first) last to keep the focus; a pinned
/// entry without a window is launched.
pub fn click_commands(entry: &Entry) -> Vec<(&'static str, serde_json::Value)> {
    use loof_ipc::dock::method;
    use serde_json::json;
    let Some(&primary) = entry.focused.as_ref().or(entry.windows.first()) else {
        return vec![(method::LAUNCH, json!({ "app_key": entry.key }))];
    };
    if entry.focused.is_some() && entry.minimized.is_empty() {
        return entry
            .windows
            .iter()
            .map(|id| (method::MINIMIZE, json!({ "id": id })))
            .collect();
    }
    entry
        .windows
        .iter()
        .filter(|&&id| id != primary)
        .chain(std::iter::once(&primary))
        .map(|id| (method::FOCUS, json!({ "id": id })))
        .collect()
}

/// An icon's rectangle in physical screen pixels, from its edges in GPUI's screen coordinates
/// (logical pixels) and the scale of its window, like the anchors of the previews.
pub fn icon_on_screen(
    (left, top): (f32, f32),
    (right, bottom): (f32, f32),
    scale: f32,
) -> loof_ipc::dock::IconRect {
    let physical = |value: f32| (value * scale).round() as i32;
    loof_ipc::dock::IconRect {
        left: physical(left),
        top: physical(top),
        right: physical(right),
        bottom: physical(bottom),
    }
}

/// Where an icon of a surface stands on the screen, physical pixels, from its bounds in the
/// surface's window (logical pixels) and that window's origin and scale.
pub fn icon_in_window(
    bounds: gpui::Bounds<gpui::Pixels>,
    origin: gpui::Point<gpui::Pixels>,
    scale: f32,
) -> loof_ipc::dock::IconRect {
    icon_on_screen(
        (
            f32::from(origin.x + bounds.left()),
            f32::from(origin.y + bounds.top()),
        ),
        (
            f32::from(origin.x + bounds.right()),
            f32::from(origin.y + bounds.bottom()),
        ),
        scale,
    )
}

/// Tells the core where the surface shows the icons of its windows, when that changed since it
/// last told: every minimize of those windows then flies into one. `sent` keeps what was
/// told.
pub fn publish_icons(
    icons: Vec<loof_ipc::dock::WindowIcons>,
    sent: &mut Option<Vec<loof_ipc::dock::WindowIcons>>,
    commands: &Sender<Command>,
) {
    if sent.as_ref() == Some(&icons) {
        return;
    }
    let params = loof_ipc::dock::IconsRef {
        icons: icons.clone(),
    };
    if let Ok(params) = serde_json::to_value(params) {
        let _ = commands.send(Command::notify(loof_ipc::dock::method::ICONS, params));
        *sent = Some(icons);
    }
}

/// The commands of a click given from `icon`: a minimize flies the window into the icon, the
/// focus of a minimized window brings it out of it. The other commands are unchanged.
pub fn from_icon(
    commands: Vec<(&'static str, serde_json::Value)>,
    icon: Option<loof_ipc::dock::IconRect>,
) -> Vec<(&'static str, serde_json::Value)> {
    use loof_ipc::dock::method;
    let Some(icon) = icon else {
        return commands;
    };
    commands
        .into_iter()
        .map(|(name, mut params)| {
            if (name == method::MINIMIZE || name == method::FOCUS)
                && let (Some(fields), Ok(icon)) =
                    (params.as_object_mut(), serde_json::to_value(icon))
            {
                fields.insert("icon".into(), icon);
            }
            (name, params)
        })
        .collect()
}

/// Order to persist after a drag among the `listed` keys. While `show` hides part of the state,
/// `received` holds all of it: the hidden keys keep their rank and the listed ones take, in their
/// new order, the ranks the listed keys held.
fn persisted_order<'a>(received: &'a [Entry], listed: &[&'a str]) -> Vec<&'a str> {
    let mut next = listed.iter().copied();
    let mut order: Vec<&str> = received
        .iter()
        .filter_map(|entry| {
            if listed.contains(&entry.key.as_str()) {
                next.next()
            } else {
                Some(entry.key.as_str())
            }
        })
        .collect();
    order.extend(next);
    order
}

/// What the `Icon` line of an item's menu needs: the folder of the icon cache and what the icons of
/// the surface that opens the menu lie on. Without it the menu has no such line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IconMenu {
    pub icons: PathBuf,
    pub ground: PreviewGround,
}

/// Where the menu of an application opens, for its group-related entries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuContext {
    /// Pinning is on offer (not in a running-only list).
    pub allow_pin: bool,
    /// The application sits in a group: the menu offers to move it out.
    pub in_group: bool,
    /// Groups a plain application can join ("Add to <group>").
    pub groups: Vec<crate::dock_group::GroupChoice>,
    /// Settings route of this Dock's Modules page: the menu ends with "Manage applications".
    pub manage: Option<String>,
    /// The surface's icons, for the `Icon` line: its previews are drawn for this ground.
    pub(crate) icon: Option<IconMenu>,
}

/// Label of the line that opens the submenu of an item's icon.
pub const ICON: &str = "Icon";
/// The key shared by the windows of applications that could not be identified: no choice of icon
/// is kept for it.
const UNKNOWN_APP_KEY: &str = "<unknown>";

/// What a contrast choice is called in the menu.
fn contrast_label(contrast: IconContrast) -> &'static str {
    match contrast {
        IconContrast::Auto => "Auto",
        IconContrast::Inverted => "Inverted",
        IconContrast::Original => "Original",
    }
}

/// The `Icon` line of the menu of `entry`: a submenu with the `Contrast` tiles. `None` where
/// there is nothing to choose: no icon of its own (a group, an application drawn as a letter), the
/// shared key of unidentified windows, or a surface that does not say what its icons lie on.
fn icon_entry(entry: &Entry, context: &MenuContext) -> Option<crate::popup::MenuEntry> {
    use crate::popup::{MenuEntry, Pictures, Tile, Tiles};
    let menu = context.icon.as_ref()?;
    let url = entry.icon.clone()?;
    if entry.key == UNKNOWN_APP_KEY || entry.is_group() {
        return None;
    }
    let choices = [
        IconContrast::Auto,
        IconContrast::Inverted,
        IconContrast::Original,
    ];
    let (icons, on) = (menu.icons.clone(), menu.ground);
    Some(MenuEntry::Submenu {
        label: ICON.to_owned(),
        value: (!entry.contrast.is_auto()).then(|| contrast_label(entry.contrast).to_owned()),
        entries: vec![MenuEntry::Tiles(Tiles {
            title: "Contrast".to_owned(),
            tiles: choices
                .iter()
                .map(|&choice| Tile {
                    label: contrast_label(choice).to_owned(),
                    commands: vec![icon_contrast_command(&entry.key, choice)],
                })
                .collect(),
            chosen: choices
                .iter()
                .position(|&choice| choice == entry.contrast)
                .unwrap_or(0),
            ground: on.ground.background,
            pictures: Some(Pictures::new(move |cx, side| {
                spawn_contrast_previews(cx, icons.clone(), url.clone(), side, on)
            })),
        })],
    })
}

/// The end of the menu of `entry`: the `Icon` line, then "Manage applications" after its
/// separator. A menu with no such entry to end with gets the separator for the `Icon` line alone.
fn end_of_menu(entries: &mut Vec<crate::popup::MenuEntry>, entry: &Entry, context: &MenuContext) {
    use crate::popup::MenuEntry;
    let mut manage = manage_entries(context.manage.as_deref()).into_iter();
    let Some(icon) = icon_entry(entry, context) else {
        entries.extend(manage);
        return;
    };
    match manage.next() {
        Some(separator) => entries.push(separator),
        None if !entries.is_empty() => entries.push(MenuEntry::Separator),
        None => {}
    }
    entries.push(icon);
    entries.extend(manage);
}

/// Label of the entry that opens the "Manage applications" dialog of Settings.
pub const MANAGE_APPLICATIONS: &str = "Manage applications";

/// Settings route of the Modules page of the Dock `surface` (`objects/docks/<name>/modules`), if
/// the name makes a valid route. A surface name is lowercase letters, digits, `-` and `_`, which
/// the route alphabet allows.
pub fn manage_route(surface: &str) -> Option<String> {
    let route = format!("objects/docks/{surface}/modules");
    loof_ipc::system::is_valid_route_text(&route).then_some(route)
}

/// The end of a menu that opens "Manage applications" in Settings: a separator, then the entry.
/// Nothing without a route.
pub fn manage_entries(route: Option<&str>) -> Vec<crate::popup::MenuEntry> {
    use crate::popup::MenuEntry;
    let Some(route) = route else {
        return Vec::new();
    };
    vec![
        MenuEntry::Separator,
        MenuEntry::action(
            MANAGE_APPLICATIONS,
            vec![(
                loof_ipc::system::method::OPEN_SETTINGS,
                serde_json::json!({ "route": route, "action": "manage-applications" }),
            )],
        ),
    ]
}

/// Menu of a pinned file or folder: no jump list, no window to close. A folder opens in the
/// Explorer, a file in its default application, both through `app.launch` on their own key.
fn pinned_path_menu(entry: &Entry, context: &MenuContext) -> Vec<crate::popup::MenuEntry> {
    use crate::popup::MenuEntry;
    use loof_ipc::dock::method;
    use serde_json::json;
    let open = if entry.kind == EntryKind::Folder {
        "Open in Explorer"
    } else {
        "Open"
    };
    let mut entries = vec![MenuEntry::action(
        open,
        vec![(method::LAUNCH, json!({ "app_key": entry.key }))],
    )];
    if context.in_group {
        entries.push(crate::dock_group::move_out_entry(&entry.key));
    } else if context.allow_pin {
        entries.extend(crate::dock_group::add_to_group_entries(
            &entry.key,
            &context.groups,
        ));
    }
    if context.allow_pin {
        entries.push(MenuEntry::action(
            "Unpin from dock",
            vec![(
                method::PIN,
                json!({ "app_key": entry.key, "pinned": false }),
            )],
        ));
    }
    end_of_menu(&mut entries, entry, context);
    entries
}

/// The surface that holds a pin, as the menu names it ("Pin to dock", "Pin to status bar").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PinHome {
    #[default]
    Dock,
    StatusBar,
}

impl PinHome {
    fn label(self, pinned: bool) -> &'static str {
        match (self, pinned) {
            (Self::Dock, false) => "Pin to dock",
            (Self::Dock, true) => "Unpin from dock",
            (Self::StatusBar, false) => "Pin to bar",
            (Self::StatusBar, true) => "Unpin from bar",
        }
    }
}

/// Context menu of an item, like the `context_menu` view: jump list tasks, then new
/// instance, groups, pinning and closing. A pinned file or folder has its own, shorter menu.
pub fn menu_entries(
    entry: &Entry,
    jumplist: Option<&serde_json::Value>,
    context: &MenuContext,
) -> Vec<crate::popup::MenuEntry> {
    menu_entries_on(PinHome::Dock, entry, jumplist, context)
}

/// [`menu_entries`] for an application listed by `home`: only the wording of the pin entry changes.
pub fn menu_entries_on(
    home: PinHome,
    entry: &Entry,
    jumplist: Option<&serde_json::Value>,
    context: &MenuContext,
) -> Vec<crate::popup::MenuEntry> {
    use crate::popup::MenuEntry;
    use loof_ipc::dock::method;
    use serde_json::json;
    if entry.kind != EntryKind::Application {
        return pinned_path_menu(entry, context);
    }
    let mut entries = Vec::new();
    let tasks = jumplist
        .and_then(|result| result.get("tasks"))
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    for task in &tasks {
        if task.get("separator").and_then(serde_json::Value::as_bool) == Some(true) {
            entries.push(MenuEntry::Separator);
        } else if let Some(action) = task.get("action_id").filter(|action| !action.is_null()) {
            let label = task
                .get("label")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Open");
            entries.push(MenuEntry::action(
                label.to_owned(),
                // The key of the item that opened the menu: the Dock animates its icon.
                vec![(
                    method::JUMPLIST_EXEC,
                    json!({ "action_id": action, "app_key": entry.key }),
                )],
            ));
        }
    }
    if !entries.is_empty() {
        entries.push(MenuEntry::Separator);
    }
    let running = !entry.windows.is_empty();
    if running && entry.pinned {
        entries.push(MenuEntry::action(
            "New instance",
            vec![(method::LAUNCH, json!({ "app_key": entry.key }))],
        ));
    }
    let allow_pin = context.allow_pin;
    if context.in_group {
        entries.push(crate::dock_group::move_out_entry(&entry.key));
    } else if allow_pin {
        entries.extend(crate::dock_group::add_to_group_entries(
            &entry.key,
            &context.groups,
        ));
    }
    if allow_pin {
        entries.push(MenuEntry::action(
            home.label(entry.pinned),
            vec![(
                method::PIN,
                json!({ "app_key": entry.key, "pinned": !entry.pinned }),
            )],
        ));
    }
    if running {
        entries.push(MenuEntry::action(
            if entry.windows.len() > 1 {
                "Close all windows"
            } else {
                "Close"
            },
            entry
                .windows
                .iter()
                .map(|id| (method::CLOSE, json!({ "id": id })))
                .collect(),
        ));
    }
    end_of_menu(&mut entries, entry, context);
    entries
}

/// Opens the context menu of an application against `anchor` once the core has read its jump
/// list tasks (or `JUMPLIST_WAIT` has passed). The commands of the menu go out on `commands`, the
/// connection of the popup role made for the Dock that owns the application. With `over` the menu
/// opens over the popup that is open (the Flyout of a group) instead of replacing it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_item_menu(
    cx: &mut gpui::App,
    owner: String,
    anchor: gpui::Point<gpui::Pixels>,
    side: Edge,
    screen: gpui::Bounds<gpui::Pixels>,
    entry: Entry,
    context: MenuContext,
    commands: Sender<Command>,
    over: bool,
) {
    // Tests only: the menu is recorded, not opened (no popup window on the desktop).
    #[cfg(test)]
    if crate::carve_menu::spy::intercept(&owner, &[]) {
        return;
    }
    let menu_commands = commands.clone();
    let open = move |cx: &mut gpui::App, entries| {
        if over {
            crate::popup::open_menu_over(cx, owner, anchor, side, screen, entries, menu_commands);
        } else {
            crate::popup::open_menu(cx, owner, anchor, side, screen, entries, menu_commands);
        }
    };
    // A file or a folder has no jump list: nothing to wait for.
    if entry.kind != EntryKind::Application {
        open(cx, menu_entries(&entry, None, &context));
        return;
    }
    let (command, reply) = Command::request(
        loof_ipc::dock::method::JUMPLIST,
        serde_json::json!({ "app_key": entry.key }),
    );
    let _ = commands.send(command);
    cx.spawn(async move |cx| {
        let deadline = Instant::now() + JUMPLIST_WAIT;
        let jumplist = loop {
            match reply.try_recv() {
                Ok(result) => break result.ok(),
                Err(std::sync::mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                    gpui::Timer::after(std::time::Duration::from_millis(16)).await;
                }
                Err(_) => break None,
            }
        };
        let entries = menu_entries(&entry, jumplist.as_ref(), &context);
        let _ = cx.update(|cx| open(cx, entries));
    })
    .detach();
}

/// What the images of an icon depend on besides its file: one Dock's size, scale and treatment.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct IconLook {
    icons: PathBuf,
    icon: f32,
    lift: f32,
    scale: f32,
    /// The Dock's own treatment: what an icon in `Auto` is built under.
    filter: Option<IconFilter>,
    /// What the icons lie on, for the choices of contrast.
    ground: crate::icon_filter::Ground,
    attention: Option<dock_theme::Glow>,
}

/// An icon as the caches hold it: its file, and the contrast chosen for its application, since two
/// applications can share one file.
pub(crate) type IconKey = (String, IconContrast);

/// The images of each icon, by look, shared by every Dock that draws it so: building them
/// (decode, resample, silhouette, blurred halo, encode) takes tens of milliseconds an icon, too long
/// for the UI thread at start, where it delayed every surface by seconds. A surface builds what
/// its Dock lacks in the background ([`IconLook::build`]) before handing it a state.
static BUILT: std::sync::LazyLock<std::sync::Mutex<Built>> =
    std::sync::LazyLock::new(Default::default);

/// Looks of icons [`BUILT`] keeps at most. Each look of a style (size, scale, treatment,
/// halo) gets images of its own: while a style is edited live, every value a slider passes through
/// built a set for every icon, kept for as long as the host ran. A shell of several Docks of fifty
/// icons each shows a few hundred at once; past the bound, the look asked for least recently goes.
/// A Dock keeps its own handle on the images it draws, so what leaves here never leaves the screen.
const MAX_BUILT: usize = 512;

/// The images of [`BUILT`] by key, each with the turn it was last asked for.
#[derive(Default)]
struct Built {
    images: HashMap<String, (u64, Images)>,
    turn: u64,
}

impl Built {
    fn get(&mut self, key: &str) -> Option<Images> {
        self.turn += 1;
        let turn = self.turn;
        self.images.get_mut(key).map(|(used, images)| {
            *used = turn;
            images.clone()
        })
    }

    fn contains(&self, key: &str) -> bool {
        self.images.contains_key(key)
    }

    /// Keeps `images` under `key`; past [`MAX_BUILT`], the looks asked for least recently go.
    fn insert(&mut self, key: String, images: Images) {
        self.turn += 1;
        self.images.insert(key, (self.turn, images));
        while self.images.len() > MAX_BUILT {
            let Some(oldest) = self
                .images
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some((_, images)) = self.images.remove(&oldest) {
                // A Dock still drawing this look holds its images: they leave GPUI after it.
                crate::image_release::release(images.all(), []);
            }
        }
    }
}

impl IconLook {
    /// The treatment of an icon whose application has the `contrast` choice, on this Dock's tiles.
    fn filter_for(&self, contrast: IconContrast) -> Option<IconFilter> {
        IconFilter::for_choice(self.filter, contrast, self.ground)
    }

    /// Key of an icon in [`BUILT`]: what the images depend on, the filter included, not the choice
    /// itself. An `Original` that changes nothing shares the images of an `Auto` that changes
    /// nothing, and a choice that does change them gets its own, whoever shares the file.
    fn key(&self, icon: &IconKey) -> String {
        format!(
            "{} {:?} {} {} {} {} {:?}",
            icon.0,
            self.filter_for(icon.1),
            self.icons.display(),
            self.icon,
            self.lift,
            self.scale,
            self.attention,
        )
    }

    fn built(&self, icon: &IconKey) -> Option<Images> {
        BUILT.lock().ok()?.get(&self.key(icon))
    }

    /// The icons of `entries` (and of their groups' items) not built for this look yet.
    pub(crate) fn missing(&self, entries: &[Entry]) -> Vec<IconKey> {
        fn icons(entries: &[Entry], out: &mut Vec<IconKey>) {
            for entry in entries {
                out.extend(entry.icon_key());
                icons(&entry.items, out);
            }
        }
        let mut all = Vec::new();
        icons(entries, &mut all);
        let Ok(built) = BUILT.lock() else {
            return Vec::new();
        };
        let mut missing: Vec<IconKey> = all
            .into_iter()
            .filter(|icon| !built.contains(&self.key(icon)))
            .collect();
        missing.sort();
        missing.dedup();
        missing
    }

    /// Builds the images of `icons`, off the UI thread. An icon not extracted yet is left out: it
    /// is tried again with the next state.
    pub(crate) fn build(&self, icons: &[IconKey]) {
        for icon in icons {
            let images = icon_file(&self.icons, &icon.0).and_then(|path| {
                build_images(
                    &path,
                    self.icon,
                    self.lift,
                    self.scale,
                    self.filter_for(icon.1),
                    self.attention,
                )
            });
            if let (Some(images), Ok(mut built)) = (images, BUILT.lock()) {
                built.insert(self.key(icon), images);
            }
        }
    }
}

/// Images of a cache icon, resampled at the exact physical size of the screen: at rest and at
/// pickup (×`pickup_scale`). The cache provides 256 px; GPUI samples it bilinearly without
/// mipmaps, which aliases any strong reduction.
#[derive(Clone)]
struct Images {
    rest: Arc<gpui::Image>,
    lifted: Arc<gpui::Image>,
    shadow: Option<(Arc<gpui::Image>, f32)>,
    /// Attention halo: the same silhouette, in the color of the Attention situation of the
    /// gloof-dock-app-response Effect.
    glow: Option<(Arc<gpui::Image>, f32)>,
}

impl Images {
    /// Every image of the look.
    fn all(self) -> Vec<Arc<gpui::Image>> {
        [Some(self.rest), Some(self.lifted)]
            .into_iter()
            .chain([self.shadow, self.glow].map(|image| image.map(|(image, _)| image)))
            .flatten()
            .collect()
    }
}

/// Silhouette recolored for the halo, alpha strengthened: the silhouette carries the shadow's
/// opacity.
pub fn glow_pixels(silhouette: &[u8], color: loof_style::Rgba) -> Vec<u8> {
    let channel = |value: f32| (value * 255.).round().clamp(0., 255.) as u8;
    let [r, g, b] = [channel(color.r), channel(color.g), channel(color.b)];
    silhouette
        .chunks_exact(4)
        .flat_map(|pixel| {
            let alpha = pixel[3].saturating_mul(3) as f32 * color.a;
            [r, g, b, alpha.round() as u8]
        })
        .collect()
}

/// Bicubic enlargement (Catmull-Rom) in premultiplied alpha, pixel centers aligned. It keeps an
/// edge steeper than a bilinear one, which blurs the outline of a small icon barely enlarged (a
/// tray icon of 16 px on a screen at 150 %), and still never draws the source pixels as blocks.
fn upscale(rgba: &[u8], width: usize, height: usize, side: usize) -> Vec<u8> {
    let texel = |x: usize, y: usize| {
        let pixel = &rgba[(y * width + x) * 4..][..4];
        let alpha = pixel[3] as f32 / 255.;
        [
            pixel[0] as f32 * alpha,
            pixel[1] as f32 * alpha,
            pixel[2] as f32 * alpha,
            alpha,
        ]
    };
    // The four source pixels around a target one, clamped at the borders, and their weights.
    let axis = |target: usize, source: usize| {
        let position = ((target as f32 + 0.5) * source as f32 / side as f32 - 0.5)
            .clamp(0., (source - 1) as f32);
        let low = position.floor() as isize;
        let t = position - low as f32;
        let at = |offset: isize| (low + offset).clamp(0, source as isize - 1) as usize;
        let weights = [
            ((-t + 2.) * t - 1.) * t / 2.,
            ((3. * t - 5.) * t * t + 2.) / 2.,
            ((-3. * t + 4.) * t + 1.) * t / 2.,
            (t - 1.) * t * t / 2.,
        ];
        ([at(-1), at(0), at(1), at(2)], weights)
    };
    let columns: Vec<_> = (0..side).map(|x| axis(x, width)).collect();
    let mut out = vec![0u8; side * side * 4];
    for y in 0..side {
        let (ys, wy) = axis(y, height);
        for (x, (xs, wx)) in columns.iter().enumerate() {
            let mut mixed = [0f32; 4];
            for (sy, weight_y) in ys.iter().zip(wy) {
                for (sx, weight_x) in xs.iter().zip(wx) {
                    let source = texel(*sx, *sy);
                    for channel in 0..4 {
                        mixed[channel] += source[channel] * weight_x * weight_y;
                    }
                }
            }
            // The curve overshoots beside a steep edge: back within what a pixel can hold.
            let alpha = mixed[3].clamp(0., 1.);
            let target = &mut out[(y * side + x) * 4..][..4];
            if alpha <= 0. {
                continue;
            }
            for channel in 0..3 {
                target[channel] = (mixed[channel] / alpha).round().clamp(0., 255.) as u8;
            }
            target[3] = (alpha * 255.).round() as u8;
        }
    }
    out
}

/// `rgba` with each pixel repeated `factor` times along both axes.
fn replicate(rgba: &[u8], width: usize, height: usize, factor: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width * height * factor * factor * 4);
    for y in 0..height {
        let row = &rgba[y * width * 4..][..width * 4];
        let mut wide = Vec::with_capacity(width * factor * 4);
        for pixel in row.chunks_exact(4) {
            for _ in 0..factor {
                wide.extend_from_slice(pixel);
            }
        }
        for _ in 0..factor {
            out.extend_from_slice(&wide);
        }
    }
    out
}

/// Reduction by area average in premultiplied alpha: each target pixel covers exactly its share
/// of the source, with no dark halo on transparent edges. A source smaller than the target (a
/// 52 px icon enlarged for the wave) is enlarged by a bicubic curve, never by nearest neighbor: the
/// source pixels do not become blocks. A source barely larger than the target (a tray icon of
/// 32 px shown at 24) has too few pixels for whole ones to share out evenly: each is first
/// repeated, so that every target pixel takes the exact fraction of the source it covers.
pub fn resample(rgba: &[u8], width: u32, height: u32, side: u32) -> Option<Vec<u8>> {
    let (width, height, side) = (width as usize, height as usize, side as usize);
    if side == 0 || width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    if side > width || side > height {
        let mut out = upscale(rgba, width, height, side);
        crate::glyphs::bleed(&mut out, side, side);
        return Some(out);
    }
    // Eight source pixels at least for each target one, along both axes. Only for a small
    // source: a large one already has them, or near enough, and repeating it would cost.
    let small = width.min(height);
    let factor = if small <= 64 {
        (8 * side).div_ceil(small)
    } else {
        1
    };
    let repeated;
    let (rgba, width, height) = if factor > 1 {
        repeated = replicate(rgba, width, height, factor);
        (repeated.as_slice(), width * factor, height * factor)
    } else {
        (rgba, width, height)
    };
    let mut out = vec![0u8; side * side * 4];
    for y in 0..side {
        let (y0, y1) = (
            y * height / side,
            ((y + 1) * height / side).max(y * height / side + 1),
        );
        for x in 0..side {
            let (x0, x1) = (
                x * width / side,
                ((x + 1) * width / side).max(x * width / side + 1),
            );
            let mut sum = [0f32; 4];
            let mut count = 0f32;
            for sy in y0..y1.min(height) {
                for sx in x0..x1.min(width) {
                    let pixel = &rgba[(sy * width + sx) * 4..][..4];
                    let alpha = pixel[3] as f32 / 255.;
                    for channel in 0..3 {
                        sum[channel] += pixel[channel] as f32 * alpha;
                    }
                    sum[3] += alpha;
                    count += 1.;
                }
            }
            let target = &mut out[(y * side + x) * 4..][..4];
            if count == 0. || sum[3] == 0. {
                continue;
            }
            for channel in 0..3 {
                target[channel] = (sum[channel] / sum[3]).round().clamp(0., 255.) as u8;
            }
            target[3] = (sum[3] / count * 255.).round().clamp(0., 255.) as u8;
        }
    }
    // The transparent pixels around the icon take its edge colour: scaled by the wave, the
    // filtering no longer draws a dark fringe around it.
    crate::glyphs::bleed(&mut out, side, side);
    Some(out)
}

struct DockApp {
    entry: Entry,
    images: Option<Rc<Images>>,
    /// Icons of the first applications of a group tile, in the order of `tile_slots`; empty for
    /// an application.
    tile: Vec<Option<Rc<crate::dock_group::Mini>>>,
    /// Wave scale of the item (`--wave-s`), in transition toward its target.
    wave: Transition,
    /// Its place opens while an icon that came with no window does; at rest otherwise.
    presence: Presence,
}

/// The icon of an application that left the Dock with no window closing (an unpin), and its
/// place while it closes: the shape of a [`Ghost`], on the presence of the Modules.
struct PinGhost {
    entry: Entry,
    images: Option<Rc<Images>>,
    /// Its place among the items that remain, and the one that follows it (to keep the place when
    /// the list changes while it closes).
    at: usize,
    next: Option<String>,
    /// How much the wave had magnified the icon when it left.
    wave: f32,
    presence: Presence,
    /// The share of its place it takes, as of the last refresh.
    room: f32,
}

/// Paths dragged over the Dock from outside, and what dropping them now would do.
struct External {
    paths: Vec<PathBuf>,
    verdict: crate::dock_drop::Verdict,
    /// Key of the group the paths would go into, kept apart from its index: the list can change
    /// under a drag.
    onto: Option<String>,
    /// Where the pointer last was along the edge, in the window: where the paths are let go.
    along: Option<f32>,
}

/// An icon dropped into a group from outside, carried into the free cell of its tile. The
/// core's snapshot that shows it in the group waits for it to land.
struct Carry {
    /// The reorder spring, released where the paths were let go, from the centre of the tile.
    drag: Drag,
    /// Key of the group.
    tile: String,
    /// The free cell of the tile before the icon joins it, and the side of an icon there.
    cell: ((f32, f32), f32),
    images: Rc<Images>,
    /// Its pose from the centre of the tile, once the spring has stepped.
    pose: Option<Pose>,
}

/// An application that left the Dock with its last window, and its icon while it deflates away and
/// the room it took closes up.
struct Ghost {
    leave: crate::dock_response::Leave,
    images: Option<Rc<Images>>,
    /// Its place among the items shown before the state that dropped it.
    from: usize,
    /// The item that follows it in the row (`None`: it closes the row), to keep its place when the
    /// list changes while it closes up.
    next: Option<String>,
    /// How much the wave had magnified the icon when it left: the slot it takes in the drawn row
    /// and the size it deflates from, so that the row does not jump the instant the item is gone.
    wave: f32,
}

/// A set of Modules the Dock lays out together: those before the applications, those after them,
/// and the capsule of each zone without applications.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Before,
    After,
    Side(usize),
}

impl Group {
    const ALL: [Group; 5] = [
        Group::Before,
        Group::After,
        Group::Side(0),
        Group::Side(1),
        Group::Side(2),
    ];

    fn index(self) -> usize {
        match self {
            Group::Before => 0,
            Group::After => 1,
            Group::Side(zone) => 2 + zone,
        }
    }
}

/// First slot of the Modules that are leaving: they have no place of their own.
const GHOST_SLOT: usize = 100_000;

/// A Module that left with a configuration, and its place while it closes.
#[derive(Clone, Debug)]
struct ModuleGhost {
    group: Group,
    /// The number of Modules of its group that stand before it.
    at: usize,
    module: crate::bar::Module,
    presence: Presence,
    /// The share of its place it takes, as of the last refresh.
    room: f32,
    /// Where it stood, to tell it from the others.
    slot: usize,
}

pub struct Dock {
    material_surface: Option<crate::materials::Surface>,
    glass: crate::material_surface::GlassProbeSettings,
    /// The glass settings displayed when the running style change arrived: the change blends from
    /// them.
    glass_from: crate::material_surface::GlassProbeSettings,
    /// The material cross-fade of this frame, when its pair fades.
    fading: Option<crate::material_fade::MaterialFade>,
    surface: loof_ipc::SurfaceId,
    apps: Vec<DockApp>,
    icons: PathBuf,
    loaded: HashMap<IconKey, Option<Rc<Images>>>,
    /// Icons of the group tiles at the size of a tile cell, by URL and contrast.
    minis: HashMap<IconKey, Option<Rc<crate::dock_group::Mini>>>,
    /// Image computation in progress: a result from an outdated generation is ignored.
    generation: u64,
    /// Color treatment of ordinary applications (the Bar's if the Dock is linked to it).
    icon_filter: Option<IconFilter>,
    /// Scale factor of the screen at which the images are resampled.
    scale: f32,
    /// Data received during a gesture: applied at the drop, never under the pointer.
    pending: Option<Vec<Entry>>,
    commands: Sender<Command>,
    candidate: bool,
    options: Options,
    /// Options of the `applications` module, received with the surface declaration.
    applications: Applications,
    /// The layout declares an `applications` module; without it, no application item.
    listed: bool,
    /// Last core state kept while the module is removed, restored on its return.
    unlisted: Vec<Entry>,
    /// Last full state from the core while `show` hides part of it: restored when the option
    /// changes, and the source of the hidden keys of a persisted order. Empty when all is listed.
    received: Vec<Entry>,
    /// Layout modules declared around the applications: before, then after.
    modules: (Vec<crate::bar::Module>, Vec<crate::bar::Module>),
    /// Zone of the applications capsule (0 `start`, 1 `center`, 2 `end`).
    app_zone: usize,
    /// Modules of the other zones, each in its capsule.
    sides: [Vec<crate::bar::Module>; 3],
    /// Where the modules above stand in the declaration of their zone (the names Pick gives them).
    declared: Declared,
    /// Appearance resolved by the core (L3 registry); Gloof defaults before the first style.
    /// The Theme being displayed: every reader uses this one. It follows `style` while a style
    /// change is blending, and is exactly its target once the change is over.
    theme: Theme,
    /// The blend from the displayed Theme to the one the last style resolved.
    style: crate::tween::StyleTransition<Theme>,
    /// `theme` still follows `style`: refreshed at each frame until the change is over.
    styling: bool,
    hide: HideState,
    /// Animated retraction: 0 visible, 1 retracted.
    slide: Transition,
    /// Where the Dock stands in its entrance, handed by its Surface at each frame.
    entrance: crate::entrance::Scene,
    /// The play of the frame being drawn and the visual order of its items.
    entering: (crate::entrance::Play, EntranceOrder),
    /// Where the pointer is relative to the retracted Dock, for the colour of its handle.
    handle_state: crate::dock_handle::State,
    /// A fullscreen application covers the Dock's screen: no handle over it.
    handle_covered: bool,
    /// Auto-hide loop started (one per Dock).
    watching: bool,
    organic: Organic,
    /// The halo the icons are built a silhouette for: the attention animation drawn is a Glow
    /// ([`dock_theme::AppResponse::glow`]); `None` for any other, and while the Effect is off.
    attention_glow: Option<dock_theme::Glow>,
    /// The Unpin and Ungroup situations of the Effect gloof-dock-app-response, `None` when it is
    /// off: an icon leaving the Dock then only fades.
    unpin_effect: Option<dock_theme::Unpin>,
    /// The icon unpinned (or the group ungrouped) by the last action that made it leave, while it
    /// vanishes.
    vanish: Option<Vanish>,
    /// Effect gloof-dock-app-response, `None` when it is off: an icon then stays still on a launch,
    /// a click and a closed window.
    app_response: Option<dock_theme::AppResponse>,
    /// The launches whose icon answers, until their window appears.
    launches: Vec<crate::dock_launch::PendingLaunch>,
    /// The applications clicked to launch whose window has not shown yet: their icon is not faded,
    /// whatever the Effect does.
    pub(crate) lit: crate::icon_idle::Lit,
    /// A timer is out to fade the lit icons again when their time is up.
    lit_wake: bool,
    /// The focuses taken, whose icon answers with the animation the Effect chooses.
    focus_answers: Vec<crate::dock_response::FocusAnswer>,
    /// The icons that answer a closed window and stay: a window of their application closed.
    close_answers: Vec<crate::dock_response::CloseAnswer>,
    /// The icons that go away: their application left the Dock with its last window.
    ghosts: Vec<Ghost>,
    /// Icons that left with no window closing, while their place closes.
    pin_ghosts: Vec<PinGhost>,
    /// The share of its place each item takes at this frame, as of the last refresh: an icon that
    /// comes with no window opens its place. An item without an entry takes all of it.
    app_rooms: Vec<f32>,
    /// When each application last got a window: an application that is still starting has
    /// windows that come and go, which are not closes.
    arrived: HashMap<String, Instant>,
    /// A state has been shown: the first one is the list as it stands, not a succession of arrivals.
    populated: bool,
    /// The item that held the focus in the last state shown: another one taking it presses its
    /// icon, whatever made it take it.
    focused_app: Option<String>,
    /// `focused_app` is a baseline to compare the next state with: not the first state, nor the
    /// first after the Dock was covered or its applications were set aside, whose focus says
    /// nothing about what just happened.
    focus_known: bool,
    /// The clicks on the Dock that pressed an icon, so that the focus that follows is not played
    /// twice.
    clicks: crate::dock_follow::Clicks,
    /// The starts the core told, each played once.
    ledger: crate::dock_follow::Ledger,
    /// The applications that start and have no icon yet: they play a cycle when it arrives.
    expected: crate::dock_follow::Expected,
    /// What the slots of the ghosts add to the row at the last frame, with the place of each among
    /// the items: the rest layout (`place`, `content_width`) counts them, like the row does.
    leaving: Vec<(usize, f32)>,
    /// The items as the last frame painted them, for the positions in `slot_centers`.
    painted_keys: Vec<String>,
    magnification: Magnification,
    /// Last pointer position along the edge, in the window, in logical pixels.
    pointer: Option<f32>,
    /// The pointer is on the capsule, or on an item (enlarged icon above it included).
    over_capsule: bool,
    /// The pointer is within the shape the Dock takes under the wave ([`Dock::exit_zone`]): what
    /// keeps the wave up once the hand is on the Dock.
    over_zone: bool,
    over_item: Option<usize>,
    /// Logical length of the window along the edge: the capsule is centered in it.
    width: f32,
    /// Native window: auto-hide reads the real rectangle of its screen.
    hwnd: Option<isize>,
    press: Option<(usize, f32)>,
    /// Where the press was across the edge: a drag straight off the Dock starts the gesture too.
    press_across: f32,
    /// The Flyout of the pressed group tile was open at the press: the click closes it, and the
    /// release must not open it again.
    group_was_open: bool,
    drag: Option<Drag>,
    pose: Option<Pose>,
    shifts: Vec<Transition>,
    /// Offset of the pinned separator during a gesture, toward its projected place.
    separator_shift: Transition,
    /// The gesture empties a block: the separator, which will disappear at the drop, already fades
    /// out.
    separator_leaving: bool,
    /// Grouping gesture: the dwell of the dragged icon over the centre of another item.
    group: GroupIntent,
    /// Progress of the grouping animation on `merge_target`: 0 reordering, 1 ready to group.
    merge: Transition,
    /// Item the animation is on; kept while it plays back after the pointer moved away.
    merge_target: Option<usize>,
    /// The container settling to its final size once the armed gesture is released.
    settle: Transition,
    /// Item the released gesture groups onto, once it has played to the end.
    drop_group: Option<usize>,
    /// Windows animation effects are off: the grouping animation is skipped.
    reduced_motion: bool,
    /// Files dragged over the Dock from the desktop or another window, while they are over
    /// it.
    external: Option<External>,
    /// Paths dropped and sent to the core, until its snapshot shows them.
    arrival: Option<crate::dock_drop::Arrival>,
    /// The icon of a drop into a group, carried into its tile.
    carry: Option<Carry>,
    /// Slot (0 before the first item, the number of items after the last) where the icon dragged
    /// out of the Flyout of a group would land, while the pointer is over the Dock.
    flyout_drop: Option<usize>,
    /// Bounds of the window on the screen, at the last paint: the Flyout reports the pointer in
    /// screen coordinates.
    frame: gpui::Bounds<gpui::Pixels>,
    /// Bounds of the capsule of the applications in the window, at the last paint.
    capsule: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Hover in progress: generation of the thumbnails' appearance delay (a new hover cancels it).
    hover: u64,
    /// Wave of the Start and system menu modules, before then after the applications.
    module_waves: Vec<Transition>,
    /// Presence of each Module of the groups the Dock lays out, parallel to them, indexed
    /// by [`Group::index`]: a Module that came with a configuration opens its place, one that
    /// went closes it.
    presence: [Vec<Presence>; 5],
    /// The share of its place each of them takes at this frame, as of the last
    /// [`Dock::refresh_presence`]; a Module without an entry takes all of it.
    module_rooms: [Vec<f32>; 5],
    /// Modules that left with a configuration, drawn until their place is closed.
    module_ghosts: Vec<ModuleGhost>,
    /// A configuration has been received: the first one lands at once.
    composed: bool,
    /// Hovered module (enlarged icon above the capsule included).
    over_module: Option<usize>,
    /// Gloofy, Volume, Media and Weather on this Dock.
    content: shared_modules::Content,
    /// Painted bounds of the system buttons, in logical window pixels: anchor of their menu.
    module_bounds: Rc<RefCell<HashMap<usize, gpui::Bounds<gpui::Pixels>>>>,
    /// Center of each slot along the edge at the last paint, in logical window pixels: anchor of
    /// the fan, wave and neighbor offsets included.
    slot_centers: Rc<RefCell<Vec<f32>>>,
    /// What the core was last told of where the icons of the windows rest.
    icons_sent: Option<Vec<loof_ipc::dock::WindowIcons>>,
    /// Owner of the last context menu opened by this Dock: only that menu keeps the wave
    /// (a Bar popup, in the same process, does not touch it).
    menu_owner: Option<String>,
    /// Slide of the focus indicator.
    focus_slide: FocusSlide,
    /// Notification area of the `systray` module.
    pub(crate) tray: crate::systray::TrayState,
    /// Applications asking for attention (`attention` topic), and since when: each icon plays its
    /// animation from the instant its application requested it.
    attention: HashMap<String, Instant>,
    /// Measured width of the text of each date and time module, by block list, without the Theme's
    /// padding (`dock.modules.common`): the geometry of the capsule and of the wave depends on
    /// it.
    clock_widths: HashMap<Vec<String>, f32>,
    /// Measured width of the widest temperature a Weather tile writes beside its glyph, at the
    /// size of its text; `None` before the first measure.
    figure_width: Option<f32>,
    /// On a side edge, each clock's lines within the thickness of an item, and what they were
    /// fitted for: laid again only when the text, the budget or the
    /// Theme's text changes, never at every frame.
    clock_fits: HashMap<Vec<String>, ClockFit>,
    /// Clock-cadence wake-up started (one per Dock).
    ticking: bool,
    /// Generation of that wake-up: a new declaration starts it again at its cadence.
    clock: u64,
    /// A full-screen application covers the Dock's screen: no animation or redraw until it
    /// closes.
    covered: bool,
    /// A test draws the capsules as if a glass stood over them, with no material surface.
    #[cfg(test)]
    pub(crate) over_forced: bool,
    frame_trace: crate::frame_trace::FrameTrace,
    /// The attention-animation wake-up already scheduled, its deadline and its timer: a single one
    /// for the whole Dock, brought back to the nearest deadline; it disappears (the timer is
    /// dropped) when no icon asks for attention anymore.
    attention_wake: Option<(Instant, gpui::Task<()>)>,
    /// The wind over the Dock's window this frame, on the clock the glass reads too: it
    /// leans the icons and stirs the liquid where they stand on the screen.
    wind_now: crate::wind_lean::Gust,
    /// The middle of the window across the Dock, logical pixels: where its icons stand across.
    wind_middle: f32,
    /// The next frame the wind asks for, at [`WIND_FRAME`]; `None` without wind.
    wind_wake: Option<gpui::Task<()>>,
    /// Until when every frame is traced (`LOOF_DOCK_TRACE`): a change of the list of icons
    /// is recent.
    traced_until: Option<Instant>,
    /// The liquid the items float on (the Effect Liquid): the applications capsule is a
    /// liquid body whose ring is the outline of every material; `None`: the Dock moves as it
    /// always did.
    liquid: Option<loof_style::dock_body::DockBody>,
    /// The hill of the outline around the magnified items (the Effect Dock organic motion, when its
    /// background follows); `None`: the capsule keeps its rounded rectangle.
    hill: Option<dock_hill::State>,
}

/// First slot of the modules of the zones without applications; each zone takes its own range.
const SIDE_SLOTS: usize = 1_000;
/// Paint priority of the capsules of those zones, above every item of the applications capsule
/// (grabbed: 3).
const RAISED: usize = 4;

thread_local! {
    /// Auto-hide Docks, advanced at each turn of the cursor tracking.
    static AUTO_HIDE: RefCell<Vec<gpui::WeakEntity<Dock>>> = const { RefCell::new(Vec::new()) };
}

/// One auto-hide turn for each registered Dock; a closed Dock is forgotten.
pub fn tick_auto_hide(cx: &mut gpui::App) {
    let docks = AUTO_HIDE.with_borrow(|docks| docks.clone());
    let mut alive = Vec::with_capacity(docks.len());
    for dock in docks {
        if dock.update(cx, |dock, cx| dock.tick_hide(cx)).is_ok() {
            alive.push(dock);
        }
    }
    AUTO_HIDE.with_borrow_mut(|docks| *docks = alive);
}

/// Cadence of a breathing attention animation (the halo, the swelling, the veil, the dot):
/// 30 frames per second, smooth enough for what plays out in a little over a second.
const ATTENTION_FRAME: std::time::Duration = std::time::Duration::from_millis(33);
/// The wind leans the icons at 30 frames per second, the rate of a breath of attention.
const WIND_FRAME: std::time::Duration = ATTENTION_FRAME;
/// The shortest rest between two beats that is worth a wake-up: below it, the Dock redraws right
/// away (the Windows timer runs at 15.6 ms).
const ATTENTION_WAKE_MIN: std::time::Duration = std::time::Duration::from_millis(16);

/// When the Dock next has to be drawn for the attention it shows (see `Dock::attention_clock`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum AttentionClock {
    /// Nothing to draw: no attention, or a steady mark.
    Still,
    /// A beat (a hop, a shake, a ring) is under way: a frame at each refresh of the screen, for the
    /// half second it lasts, as for any other answer of the Effect; the rest that follows asks for
    /// none.
    Beat,
    /// A breath that never pauses: frames at [`ATTENTION_FRAME`].
    Breath,
    /// Every icon rests: one wake-up, for the next beat.
    Wake(std::time::Duration),
}

impl AttentionClock {
    /// How soon a frame is due: a beat first, then a breath, then the soonest wake-up, then never.
    fn soonest(self, other: Self) -> Self {
        match (self, other) {
            (Self::Beat, _) | (_, Self::Beat) => Self::Beat,
            (Self::Breath, _) | (_, Self::Breath) => Self::Breath,
            (Self::Wake(a), Self::Wake(b)) => Self::Wake(a.min(b)),
            (Self::Wake(a), Self::Still) | (Self::Still, Self::Wake(a)) => Self::Wake(a),
            (Self::Still, Self::Still) => Self::Still,
        }
    }
}

// Line of the Separator module, shared by the separator of the pinned blocks.
use dock_theme::rule;

/// How many times its rest size a text of `size` is laid under a wave of `wave`, so that it is
/// drawn with glyphs of its own size rather than stretched: the size the wave gives it, taken up to
/// the next half pixel so that the glyphs of a wave are a handful of sizes. What is left for a
/// scale to close is `wave / laid`, 4 % at most and downward. One at rest: the plain text.
fn laid_scale(size: f32, wave: f32) -> f32 {
    if wave <= 1. || size <= 0. {
        return 1.;
    }
    ((size * wave * 2.).ceil() / 2. / size).max(wave)
}

/// `.dock-layout-module { align-self: center }`: the layout modules (systray, line, gap, date and
/// time) center in the capsule, while the items stay set on its edge.
fn centered(element: impl IntoElement) -> gpui::AnyElement {
    let mut module = div().flex_none().child(element);
    module.style().align_self = Some(gpui::AlignItems::Center);
    module.into_any_element()
}

/// Slide of the focus indicator from one application to another (`moveFocusInd`).
#[derive(Clone, Debug, Default)]
struct FocusSlide {
    /// Application that had focus at the last frame.
    key: Option<String>,
    start: Option<Instant>,
    /// Gap from the old position to the new one, in logical pixels.
    dx: f32,
    stretch: f32,
    squash: f32,
    /// Stretch from the left edge (toward the right), otherwise from the right one.
    from_left: bool,
}

/// `ease-in-out`, curve of the stretch phases.
const EASE_IN_OUT: CubicBezier = CubicBezier(0.42, 0., 0.58, 1.);

impl FocusSlide {
    fn running(&self, focus: &dock_theme::Focus, now: Instant) -> bool {
        self.start.is_some_and(|start| {
            now.saturating_duration_since(start).as_secs_f32() * 1_000. < focus.slide_ms
        })
    }

    /// Remaining offset, stretch factor and fixed side at the instant `now`.
    fn pose(&self, focus: &dock_theme::Focus, now: Instant) -> (f32, f32, bool) {
        let Some(start) = self.start.filter(|_| focus.slide_ms > 0.) else {
            return (0., 1., true);
        };
        let p = (now.saturating_duration_since(start).as_secs_f32() * 1_000. / focus.slide_ms)
            .clamp(0., 1.);
        let shift = self.dx * (1. - focus.slide_easing.ease(p));
        let arrival = dock_theme::FOCUS_ARRIVAL;
        let inertia = focus.stretch_inertia;
        let segment = |a: f32, b: f32, from: f32, to: f32, easing: CubicBezier| {
            from + (to - from) * easing.ease((p - a) / (b - a))
        };
        // Keyframes of `focusShape.animate`: stretch, return, squash, rest.
        let scale = if p < inertia {
            segment(0., inertia, 1., self.stretch, EASE_IN_OUT)
        } else if p < arrival {
            segment(inertia, arrival, self.stretch, 1., EASE_IN_OUT)
        } else if p < 0.93 {
            segment(arrival, 0.93, 1., self.squash, CubicBezier::EASE_OUT)
        } else {
            segment(0.93, 1., self.squash, 1., CubicBezier::EASE_OUT)
        };
        (shift, scale, self.from_left)
    }

    /// Whether the open-window indicator of `key`, the app that has focus, is hidden at `now` when
    /// the Dock hides it on the focused app: once the slide toward it has reached
    /// [`dock_theme::Focus::open_hide_at`]. Without a slide toward that app (none, or a zero
    /// duration) it is hidden at once.
    fn hides_open_indicator(&self, key: &str, focus: &dock_theme::Focus, now: Instant) -> bool {
        match self.start {
            Some(start) if focus.slide_ms > 0. && self.key.as_deref() == Some(key) => {
                open_indicator_hidden(
                    now.saturating_duration_since(start).as_secs_f32() * 1_000. / focus.slide_ms,
                    focus.open_hide_at,
                )
            }
            _ => true,
        }
    }
}

/// The open-window indicator of the app receiving focus is hidden once the slide's `progress` (0 at
/// its start, 1 at its end, beyond after it) reaches `at` (0 hides it at once, 1 at the end).
fn open_indicator_hidden(progress: f32, at: f32) -> bool {
    progress >= at
}

/// Layout of a Dock (`start`, `center` and `end` zones): the zone that carries the block of
/// applications, the modules around it in its capsule, and those of the two other zones, each in
/// its own capsule. Without an `applications` module, the center stands in for it.
#[derive(Debug, Default)]
struct DockLayout {
    app_zone: usize,
    /// An `applications` module is declared and not in standby.
    applications: bool,
    before: Vec<crate::bar::Module>,
    after: Vec<crate::bar::Module>,
    /// Modules of the zones without applications; that of the applications stays empty.
    sides: [Vec<crate::bar::Module>; 3],
    /// Where each of them stands in the declaration of its zone.
    declared: Declared,
}

/// Where the modules of a [`DockLayout`] stand in the declaration of their zone (`start`, `center`,
/// `end`), module by module, in the order the layout holds them. The declaration also lists the
/// `applications` module and the modules the Dock does not draw, so a position is not a count:
/// it is the index Settings moves the module by, and what Pick names it with (`zone:index`).
#[derive(Clone, Debug, Default, PartialEq)]
struct Declared {
    before: Vec<usize>,
    after: Vec<usize>,
    sides: [Vec<usize>; 3],
    /// Where the `applications` module stands in the declaration of its zone, if it is declared: the
    /// slot Pick tags the marks on its icons with.
    applications: Option<usize>,
}

impl Declared {
    /// The name Pick gives the module at layout `slot` (`leading` modules around the applications
    /// come first, then those after them; the modules of another zone start at [`SIDE_SLOTS`]):
    /// its zone, 0 Start, 1 Center or 2 End, and its index in the declaration of that zone, like a
    /// module of the Bar. A slot the declaration does not know (a layout built by hand) counts the
    /// modules of its zone instead.
    fn instance(&self, app_zone: usize, leading: usize, slot: usize) -> String {
        let (zone, listed, ordinal) = if slot >= SIDE_SLOTS {
            let zone = (slot / SIDE_SLOTS - 1).min(2);
            (zone, &self.sides[zone], slot % SIDE_SLOTS)
        } else if slot < leading {
            (app_zone, &self.before, slot)
        } else {
            (app_zone, &self.after, slot - leading)
        };
        format!("{zone}:{}", listed.get(ordinal).copied().unwrap_or(ordinal))
    }

    /// The name Pick gives the `applications` module in the zone `app_zone`, like any module: `zone:index`.
    /// `None` when the declaration has none (a layout built by hand).
    fn applications_instance(&self, app_zone: usize) -> Option<String> {
        self.applications
            .map(|position| format!("{app_zone}:{position}"))
    }
}

const ZONES: [&str; 3] = ["start", "center", "end"];

/// Text of the date and time module: margin along the edge, that of the Bar (`px_2`). Its size
/// comes from the Theme (`dock.modules.text.size`).
/// Line height of a text Module, a ratio of its size.
const TEXT_LEADING: f32 = 1.2;
/// The icon of Date & time, in a share of the Dock's text: the Bar's 15 px glyph beside 12 px.
const CLOCK_ICON: f32 = 1.25;

/// The lines of a clock on a side edge, and what they were laid for.
#[derive(Clone, Debug, PartialEq)]
struct ClockFit {
    text: String,
    budget: f32,
    theme: crate::fit_text::TextFit,
    fitted: crate::fit_text::Fitted,
}

// The Modules a Dock shares with the Bar: a child of this module, so that it writes its own
// `impl Dock` with the Dock's private fields.
#[path = "dock_modules.rs"]
mod shared_modules;

// The hill of the outline: a child of this module as well, for the same reason.
#[path = "dock_hill.rs"]
mod dock_hill;
pub use shared_modules::ModuleFeed;

/// Declared layout, in order; the modules reserved for the Bar are ignored.
fn layout_modules(config: &Value) -> DockLayout {
    use crate::bar::Module;
    let is_applications = |declaration: &Value| {
        declaration.get("type").and_then(Value::as_str) == Some("applications")
    };
    // In standby (`enabled = false`): the applications keep their rank, and so their zone,
    // but the Dock lists none, as if the module were not declared.
    let in_standby = |declaration: &Value| {
        declaration
            .pointer("/options/enabled")
            .and_then(Value::as_bool)
            == Some(false)
    };
    let declarations = |zone: &str| {
        config
            .get(zone)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let app_zone = ZONES
        .iter()
        .position(|zone| declarations(zone).iter().any(is_applications))
        .unwrap_or(1);
    let mut layout = DockLayout {
        app_zone,
        ..DockLayout::default()
    };
    let mut applications = false;
    for (index, zone) in ZONES.iter().enumerate() {
        for (position, declaration) in declarations(zone).into_iter().enumerate() {
            if is_applications(&declaration) {
                applications |= index == app_zone && !in_standby(&declaration);
                if index == app_zone && layout.declared.applications.is_none() {
                    layout.declared.applications = Some(position);
                }
                continue;
            }
            let module = Module::parse(&declaration);
            if !matches!(
                module,
                Module::Separator
                    | Module::Spacer(_)
                    | Module::Start { .. }
                    | Module::SystemMenu(_)
                    | Module::Systray(_)
                    | Module::DateTime { .. }
            ) && !shared_modules::shared(&module)
            {
                continue;
            }
            match (index == app_zone, applications) {
                (true, false) => {
                    layout.before.push(module);
                    layout.declared.before.push(position);
                }
                (true, true) => {
                    layout.after.push(module);
                    layout.declared.after.push(position);
                }
                (false, _) => {
                    layout.sides[index].push(module);
                    layout.declared.sides[index].push(position);
                }
            }
        }
    }
    layout.applications = applications;
    layout
}

/// What an item is drawn on: its tile, laid on the capsule.
fn tile_ground(theme: &Theme) -> crate::icon_filter::Ground {
    crate::icon_filter::Ground {
        background: dock_theme::over(theme.fill, theme.background),
        text: theme.text,
    }
}

/// Color treatment of the Dock's application icons — its own `dock.modules.applications.icons.*`
/// tokens, which follow the Dock's treatment (`dock.app-icons.*`) until Applications has its own.
/// Its adaptive contrast looks at the application tile, laid on the capsule.
pub(crate) fn application_icon_filter(
    style: &loof_style::Style,
    theme: &Theme,
) -> Option<IconFilter> {
    IconFilter::from_style(
        style,
        &loof_style::dock::application_icon(),
        tile_ground(theme),
    )
}

/// Color treatment of the icons of the Dock's Tray: `dock.modules.tray.icons.*`, which follow
/// the Dock's treatment until the Tray has its own. The area wears the tile of the items: the
/// adaptive contrast looks at it, laid on the capsule.
pub(crate) fn tray_icon_filter(style: &loof_style::Style, theme: &Theme) -> Option<IconFilter> {
    IconFilter::from_style(style, &loof_style::dock::tray_icon(), tile_ground(theme))
}

/// Core cache icon resampled to `side` × `side` physical pixels, under the `filter` color
/// treatment if given.
pub fn load_icon(
    icons: &Path,
    url: &str,
    side: u32,
    filter: Option<&IconFilter>,
) -> Option<Arc<gpui::Image>> {
    let bytes = std::fs::read(icon_file(icons, url)?).ok()?;
    let (rgba, width, height) = decode_rgba(&bytes)?;
    let mut pixels = resample(&rgba, width, height, side)?;
    if let Some(filter) = filter {
        filter.apply(&mut pixels);
    }
    let png = encode_rgba(&pixels, side, side)?;
    // One handle for the same pixels on every surface: GPUI lets go of them only once none holds
    // them any more.
    Some(crate::image_release::shared(Arc::new(
        gpui::Image::from_bytes(gpui::ImageFormat::Png, png),
    )))
}

/// What the previews of the contrast of an icon are drawn for: the treatment of the surface whose
/// menu is open, and what its icons lie on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PreviewGround {
    pub filter: Option<IconFilter>,
    pub ground: crate::icon_filter::Ground,
}

impl PreviewGround {
    /// The same treatment for an icon that lies on the popup, as the rows of a Flyout do.
    pub(crate) fn on_popup(self) -> Self {
        Self {
            ground: crate::popup_theme::icon_ground(),
            ..self
        }
    }
}

/// The three renderings of one icon, as the tiles of the contrast menu show them.
#[derive(Clone)]
pub(crate) struct ContrastPreviews {
    pub auto: Arc<gpui::Image>,
    pub inverted: Arc<gpui::Image>,
    pub original: Arc<gpui::Image>,
}

impl ContrastPreviews {
    pub(crate) fn of(&self, contrast: IconContrast) -> &Arc<gpui::Image> {
        match contrast {
            IconContrast::Auto => &self.auto,
            IconContrast::Inverted => &self.inverted,
            IconContrast::Original => &self.original,
        }
    }
}

/// The three previews of the icon `url`, `side` physical pixels wide: one decoding, one
/// resampling, then the real filter of each choice and one PNG each. Nothing is kept: the caller
/// holds the images for as long as its menu is open. Meant for a background thread.
pub(crate) fn contrast_previews(
    icons: &Path,
    url: &str,
    side: u32,
    on: PreviewGround,
) -> Option<ContrastPreviews> {
    let bytes = std::fs::read(icon_file(icons, url)?).ok()?;
    let (rgba, width, height) = decode_rgba(&bytes)?;
    let pixels = resample(&rgba, width, height, side)?;
    let render = |contrast: IconContrast| {
        let mut pixels = pixels.clone();
        if let Some(filter) = IconFilter::for_choice(on.filter, contrast, on.ground) {
            filter.apply(&mut pixels);
        }
        let png = encode_rgba(&pixels, side, side)?;
        Some(Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            png,
        )))
    };
    Some(ContrastPreviews {
        auto: render(IconContrast::Auto)?,
        inverted: render(IconContrast::Inverted)?,
        original: render(IconContrast::Original)?,
    })
}

/// [`contrast_previews`] on the background executor, for a menu that opens at once and lets the
/// previews land when they are ready: one picture per choice, `Auto`, `Inverted`, `Original`.
pub(crate) fn spawn_contrast_previews(
    cx: &gpui::App,
    icons: PathBuf,
    url: String,
    side: u32,
    on: PreviewGround,
) -> gpui::Task<Option<Vec<Arc<gpui::Image>>>> {
    cx.background_spawn(async move {
        let previews = contrast_previews(&icons, &url, side, on)?;
        Some(
            [
                IconContrast::Auto,
                IconContrast::Inverted,
                IconContrast::Original,
            ]
            .map(|choice| previews.of(choice).clone())
            .to_vec(),
        )
    })
}

/// The command that gives the application `app_key` the contrast `contrast`, as a menu action
/// carries it.
pub(crate) fn icon_contrast_command(
    app_key: &str,
    contrast: IconContrast,
) -> (&'static str, serde_json::Value) {
    (
        loof_ipc::dock::method::ICON_CONTRAST,
        serde_json::json!({ "app_key": app_key, "contrast": contrast }),
    )
}

/// Cache file designated by a core icon URL; refuses any path outside the cache.
fn icon_file(icons: &Path, url: &str) -> Option<PathBuf> {
    let name = url.strip_prefix("https://loof.icons/")?;
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        && !name.contains("..");
    plain.then(|| icons.join(name))
}

impl Dock {
    pub fn new(
        surface: loof_ipc::SurfaceId,
        icons: PathBuf,
        commands: Sender<Command>,
        candidate: bool,
        options: Options,
    ) -> Self {
        let tray = crate::systray::TrayState::new(commands.clone(), surface.clone(), icons.clone());
        Self {
            material_surface: None,
            glass: crate::materials::default_glass(),
            glass_from: crate::materials::default_glass(),
            fading: None,
            options,
            theme: Theme::default(),
            style: crate::tween::StyleTransition::at_rest(Theme::default()),
            styling: false,
            hide: HideState::default(),
            slide: Transition::at_rest(0.),
            entrance: Default::default(),
            entering: Default::default(),
            handle_state: crate::dock_handle::State::default(),
            handle_covered: false,
            watching: false,
            surface,
            apps: Vec::new(),
            icons,
            loaded: HashMap::new(),
            minis: HashMap::new(),
            group_was_open: false,
            generation: 0,
            icon_filter: None,
            applications: Applications::default(),
            listed: true,
            unlisted: Vec::new(),
            received: Vec::new(),
            modules: (Vec::new(), Vec::new()),
            app_zone: 1,
            sides: Default::default(),
            declared: Declared::default(),
            scale: 1.,
            pending: None,
            commands,
            candidate,
            organic: Organic::default(),
            attention_glow: None,
            unpin_effect: None,
            vanish: None,
            app_response: None,
            launches: Vec::new(),
            lit: crate::icon_idle::Lit::default(),
            lit_wake: false,
            focus_answers: Vec::new(),
            close_answers: Vec::new(),
            ghosts: Vec::new(),
            pin_ghosts: Vec::new(),
            app_rooms: Vec::new(),
            arrived: HashMap::new(),
            populated: false,
            focused_app: None,
            focus_known: false,
            clicks: Default::default(),
            ledger: Default::default(),
            expected: Default::default(),
            leaving: Vec::new(),
            painted_keys: Vec::new(),
            magnification: Magnification::default(),
            pointer: None,
            over_capsule: false,
            over_zone: false,
            over_item: None,
            width: 0.,
            hwnd: None,
            press: None,
            press_across: 0.,
            drag: None,
            pose: None,
            shifts: Vec::new(),
            separator_shift: Transition::at_rest(0.),
            separator_leaving: false,
            group: GroupIntent::Idle,
            merge: Transition::at_rest(0.),
            merge_target: None,
            settle: Transition::at_rest(0.),
            drop_group: None,
            reduced_motion: false,
            external: None,
            arrival: None,
            carry: None,
            flyout_drop: None,
            frame: gpui::Bounds::default(),
            capsule: Rc::default(),
            hover: 0,
            module_waves: Vec::new(),
            presence: Default::default(),
            module_rooms: Default::default(),
            module_ghosts: Vec::new(),
            composed: false,
            over_module: None,
            content: Default::default(),
            module_bounds: Rc::default(),
            slot_centers: Rc::default(),
            icons_sent: None,
            focus_slide: FocusSlide::default(),
            tray,
            menu_owner: None,
            attention: HashMap::new(),
            clock_widths: HashMap::new(),
            figure_width: None,
            clock_fits: HashMap::new(),
            ticking: false,
            clock: 0,
            covered: false,
            #[cfg(test)]
            over_forced: false,
            frame_trace: Default::default(),
            attention_wake: None,
            wind_now: crate::wind_lean::Gust::CALM,
            wind_middle: 0.,
            wind_wake: None,
            traced_until: None,
            liquid: None,
            hill: None,
        }
    }

    /// Surface declaration received from the core: options of the `applications` module. Grouping
    /// overrides the persisted order without erasing it, like `orderGroups` of `dock.html`. Without
    /// an `applications` module, the Dock shows no application and keeps the last state for its
    /// return. Tests: no material (an off-screen capture must not start Custom Blur, which captures
    /// the desktop); the tint is drawn over whatever the window shows behind the Dock.
    #[cfg(test)]
    pub(crate) fn without_material(&mut self) {
        self.theme.material = loof_style::Material::Off;
    }

    /// The window moves to another edge or changes thickness while the shell runs:
    /// what was measured in it is measured again at the next frame, the Dock shows itself retracted
    /// or not from scratch, and what hung from it closes, as for a change of Modules.
    pub fn reseated(&mut self) {
        self.module_bounds.borrow_mut().clear();
        self.capsule.borrow_mut().take();
        self.slot_centers.borrow_mut().clear();
        self.clock_fits.clear();
        self.pointer = None;
        self.over_capsule = false;
        self.over_zone = false;
        self.over_item = None;
        self.over_module = None;
        self.hide = HideState::default();
        self.handle_state = crate::dock_handle::State::Rest;
        self.slide = Transition::at_rest(0.);
        crate::popup::request_close();
        crate::preview::schedule_hide();
    }

    /// A new declaration of the surface. The Modules that come or go take their place over
    /// [`module_presence::PRESENCE_MS`], unless `immediate`, the first one, reduced motion,
    /// or the shell's entrance say otherwise.
    pub fn configure(&mut self, config: &Value, immediate: bool) {
        self.configure_at(config, immediate, Instant::now());
    }

    /// [`Self::configure`] at a given instant.
    fn configure_at(&mut self, config: &Value, immediate: bool, now: Instant) {
        // The clock starts again at the next frame, at the cadence of the new declaration.
        self.clock += 1;
        self.ticking = false;
        let layout = layout_modules(config);
        let was_listed = std::mem::replace(&mut self.listed, layout.applications);
        let modules = (layout.before, layout.after);
        let recomposed = modules != self.modules
            || layout.app_zone != self.app_zone
            || layout.sides != self.sides;
        let previous = std::mem::replace(&mut self.modules, modules);
        self.app_zone = layout.app_zone;
        let previous_sides = std::mem::replace(&mut self.sides, layout.sides);
        self.declared = layout.declared;
        self.configure_content(config);
        if recomposed {
            // Modules came, went or moved without a restart: their waves follow them, their
            // hover and bounds were kept by slot, and a popup may hang from one that left.
            let instant = immediate
                || !self.composed
                || crate::materials::reduced_motion()
                || self.entrance_holds(now);
            self.recompose_modules(previous, previous_sides, instant, now);
            self.over_module = None;
            self.module_bounds.borrow_mut().clear();
            crate::popup::request_close();
        }
        let options = self
            .options
            .with_previews_of(config)
            .with_hiding_of(config)
            .with_edge_of(config);
        if self.options.preview && !options.preview {
            crate::preview::schedule_hide();
        }
        if self.options.auto_hide.is_some() && options.auto_hide.is_none() {
            // Auto-hide turned off: a Dock that was retracted comes back, and the pointer
            // tracking no longer has anything to say about it.
            self.hide = HideState::default();
            self.handle_state = crate::dock_handle::State::Rest;
            self.slide.retarget(
                0.,
                Instant::now(),
                self.theme.hide_ms,
                self.theme.hide_easing,
            );
        }
        self.options = options;
        let applications = Applications::from_config(config);
        if applications != self.applications || was_listed != self.listed {
            // The applications listed change (they come or go): the focus they hold says nothing
            // of what just happened.
            self.focus_known = false;
            self.applications = applications;
            let entries = if !was_listed {
                std::mem::take(&mut self.unlisted)
            } else if !self.received.is_empty() {
                std::mem::take(&mut self.received)
            } else {
                self.apps.iter().map(|app| app.entry.clone()).collect()
            };
            self.sync(entries);
        }
        // A removed capsule no longer reports the pointer leaving.
        if self.bare() {
            self.over_capsule = false;
        }
        self.composed = true;
        if trace::on() {
            self.trace_context("configure");
        }
    }

    fn group_modules(&self, group: Group) -> &Vec<crate::bar::Module> {
        match group {
            Group::Before => &self.modules.0,
            Group::After => &self.modules.1,
            Group::Side(zone) => &self.sides[zone],
        }
    }

    /// The share of its place the Module `index` of `group` takes.
    fn room(&self, group: Group, index: usize) -> f32 {
        self.module_rooms[group.index()]
            .get(index)
            .copied()
            .unwrap_or(1.)
    }

    /// The same, by slot among the Modules around the applications.
    fn flat_room(&self, slot: usize) -> f32 {
        match slot.checked_sub(self.modules.0.len()) {
            Some(after) => self.room(Group::After, after),
            None => self.room(Group::Before, slot),
        }
    }

    fn ghosts_of(&self, group: Group) -> impl Iterator<Item = &ModuleGhost> {
        self.module_ghosts
            .iter()
            .filter(move |ghost| ghost.group == group)
    }

    /// What the Modules that are leaving at `at` in `group` still take of the row.
    fn ghost_length_at(&self, group: Group, at: usize) -> f32 {
        self.ghosts_of(group)
            .filter(|ghost| ghost.at == at)
            .map(|ghost| ghost.room * self.module_width(&ghost.module))
            .sum()
    }

    /// Whether some Module of `group` opens or closes its place.
    fn group_moves(&self, group: Group) -> bool {
        self.module_rooms[group.index()]
            .iter()
            .any(|room| *room < 1.)
            || self.ghosts_of(group).next().is_some()
    }

    /// Brings the Modules displayed to the new declaration. Each group is aligned with what
    /// it displayed, the Modules that were leaving included: a Module that stays keeps its presence
    /// and its wave (and comes back if it was leaving), one whose settings changed takes them
    /// without any animation, a new one opens its place and a missing one closes it. `instant`, and
    /// a capsule that would appear or vanish whole, land at once.
    fn recompose_modules(
        &mut self,
        previous: (Vec<crate::bar::Module>, Vec<crate::bar::Module>),
        previous_sides: [Vec<crate::bar::Module>; 3],
        instant: bool,
        now: Instant,
    ) {
        use module_presence::Edit;
        let waves = std::mem::take(&mut self.module_waves);
        let before_count = previous.0.len();
        let mut leaving = std::mem::take(&mut self.module_ghosts);
        let old_presence = std::mem::take(&mut self.presence);
        let mut olds: [Vec<crate::bar::Module>; 5] = Default::default();
        olds[0] = previous.0;
        olds[1] = previous.1;
        for (zone, modules) in previous_sides.into_iter().enumerate() {
            olds[2 + zone] = modules;
        }
        let mut presence: [Vec<Presence>; 5] = Default::default();
        let mut ghosts = Vec::new();
        let mut new_waves = Vec::new();
        // The Modules that open or close their place splash or hollow the liquid.
        let mut splashes: Vec<(usize, bool)> = Vec::new();
        let before_len = self.modules.0.len();
        let same_kind = |a: &crate::bar::Module, b: &crate::bar::Module| {
            std::mem::discriminant(a) == std::mem::discriminant(b)
        };
        for group in Group::ALL {
            let g = group.index();
            let target = self.group_modules(group).clone();
            let shown = |modules: &[crate::bar::Module]| {
                modules.iter().any(|module| self.module_shown(module))
            };
            let animated = !instant
                && match group {
                    // A capsule that comes or goes whole is not opened: it lands.
                    Group::Side(_) => shown(&olds[g]) && shown(&target),
                    _ => !self.apps.is_empty(),
                };
            let wave_of = |index: Option<usize>| match (index, group) {
                (Some(index), Group::Before) => waves.get(index).copied(),
                (Some(index), Group::After) => waves.get(before_count + index).copied(),
                _ => None,
            };
            if !animated {
                presence[g] = target.iter().map(|_| Presence::at_rest(true)).collect();
                if matches!(group, Group::Before | Group::After) {
                    new_waves.extend(target.iter().map(|_| Transition::at_rest(1.)));
                }
                continue;
            }
            // What the group displayed: its Modules, the leaving ones in their place.
            let (mine, rest): (Vec<_>, Vec<_>) = leaving
                .drain(..)
                .partition(|ghost: &ModuleGhost| ghost.group == group);
            leaving = rest;
            let mut displayed: Vec<(crate::bar::Module, Presence, Option<usize>, usize)> =
                Vec::new();
            let mut mine = mine.into_iter().peekable();
            for index in 0..=olds[g].len() {
                while mine.peek().is_some_and(|ghost| ghost.at <= index) {
                    let ghost = mine.next().expect("peeked");
                    displayed.push((ghost.module, ghost.presence, None, ghost.slot));
                }
                if let Some(module) = olds[g].get(index) {
                    let there = old_presence[g]
                        .get(index)
                        .copied()
                        .unwrap_or(Presence::at_rest(true));
                    displayed.push((module.clone(), there, Some(index), g * 100 + index));
                }
            }
            let modules: Vec<_> = displayed.iter().map(|shown| shown.0.clone()).collect();
            let push_live = |presence: &mut Vec<Presence>,
                             new_waves: &mut Vec<Transition>,
                             value: Presence,
                             wave: Option<Transition>| {
                presence.push(value);
                if matches!(group, Group::Before | Group::After) {
                    new_waves.push(wave.unwrap_or(Transition::at_rest(1.)));
                }
            };
            for edit in module_presence::align(&modules, &target, same_kind) {
                match edit {
                    Edit::Keep { shown, .. } => {
                        let (_, mut value, index, _) = displayed[shown].clone();
                        if index.is_none() {
                            value.retarget(true, now);
                        }
                        push_live(&mut presence[g], &mut new_waves, value, wave_of(index));
                    }
                    // A Module that was leaving is not given new settings: it goes, the other comes.
                    Edit::Modify { shown, .. } if displayed[shown].2.is_none() => {
                        let (module, value, _, slot) = displayed[shown].clone();
                        ghosts.push(ModuleGhost {
                            group,
                            at: presence[g].len(),
                            module,
                            room: value.levels(now).room,
                            presence: value,
                            slot,
                        });
                        push_live(
                            &mut presence[g],
                            &mut new_waves,
                            Presence::entering(now),
                            None,
                        );
                    }
                    Edit::Modify { shown, .. } => {
                        let (_, value, index, _) = displayed[shown].clone();
                        push_live(&mut presence[g], &mut new_waves, value, wave_of(index));
                    }
                    Edit::Enter { .. } => {
                        match group {
                            Group::Before => splashes.push((presence[g].len(), true)),
                            Group::After => splashes.push((before_len + presence[g].len(), true)),
                            Group::Side(_) => {}
                        }
                        push_live(
                            &mut presence[g],
                            &mut new_waves,
                            Presence::entering(now),
                            None,
                        );
                    }
                    Edit::Leave { shown } => {
                        match group {
                            Group::Before => splashes.push((presence[g].len(), false)),
                            Group::After => splashes.push((before_len + presence[g].len(), false)),
                            Group::Side(_) => {}
                        }
                        let (module, mut value, index, slot) = displayed[shown].clone();
                        if index.is_some() {
                            value.retarget(false, now);
                        }
                        ghosts.push(ModuleGhost {
                            group,
                            at: presence[g].len(),
                            module,
                            room: value.levels(now).room,
                            presence: value,
                            slot,
                        });
                    }
                }
            }
        }
        self.presence = presence;
        self.module_ghosts = ghosts;
        self.module_waves = new_waves;
        if let Some(liquid) = &mut self.liquid {
            for (flat, entered) in splashes {
                liquid.mark(flat, entered);
            }
        }
        self.refresh_presence(now);
    }

    /// Brings the presence of the Modules to `now`: the ones that are gone are dropped, and the
    /// room each takes is read once for the whole frame. Whether any still moves.
    fn refresh_presence(&mut self, now: Instant) -> bool {
        self.module_ghosts.retain(|ghost| !ghost.presence.gone(now));
        let mut moving = false;
        for (rooms, presence) in self.module_rooms.iter_mut().zip(&self.presence) {
            rooms.clear();
            for value in presence {
                moving |= value.running(now);
                rooms.push(value.levels(now).room);
            }
        }
        for ghost in &mut self.module_ghosts {
            moving |= ghost.presence.running(now);
            ghost.room = ghost.presence.levels(now).room;
        }
        moving |= self.apps.iter().any(|app| app.presence.running(now))
            || self
                .pin_ghosts
                .iter()
                .any(|ghost| ghost.presence.running(now));
        // What was painted for a Module that is gone no longer answers the pointer.
        self.module_bounds
            .borrow_mut()
            .retain(|slot, _| *slot < GHOST_SLOT);
        moving
    }

    /// The slot of a Module that opens or closes its place: `room × (body + gap)` long with
    /// a margin of minus the gap before it, like the slot of an application that leaves, so that it
    /// weighs exactly that in a row whose length is computed by hand. The element keeps
    /// its own size, around the middle of what the slot has earned, faded and scaled by `pose`.
    fn presence_slot(
        &self,
        element: gpui::AnyElement,
        module: &crate::bar::Module,
        room: f32,
        pose: module_presence::Pose,
        theme: &Theme,
        inert: bool,
    ) -> gpui::AnyElement {
        let across = self.module_across(module);
        self.open_slot(
            element,
            self.module_body(module),
            across,
            room,
            pose,
            theme,
            inert,
        )
    }

    /// The slot of anything of `body` along the edge and `across` away from it that opens or
    /// closes its place.
    #[allow(clippy::too_many_arguments)]
    fn open_slot(
        &self,
        element: gpui::AnyElement,
        body: f32,
        across: f32,
        room: f32,
        pose: module_presence::Pose,
        theme: &Theme,
        inert: bool,
    ) -> gpui::AnyElement {
        let edge = self.options.edge;
        let gap = theme.gap;
        let length = room * (body + gap);
        let middle = length - room * body / 2.;
        let element = crate::entrance::posed(
            element,
            loof_style::entrance::ItemPose {
                opacity: pose.opacity,
                scale: pose.scale,
                rise: 0.,
            },
            true,
        );
        div()
            .relative()
            .flex_none()
            .along(edge, length)
            .across(edge, across)
            .margin_before(edge, -gap)
            .child(
                div()
                    .absolute()
                    .shift_along(edge, middle - body / 2.)
                    .shift_across(edge, 0.)
                    .child(element),
            )
            // A Module that is going cannot be touched: an overlay takes the pointer.
            .when(inert, |slot| {
                slot.child(div().absolute().top_0().left_0().size_full().occlude())
            })
            .into_any_element()
    }

    /// `element`, the Module `index` of `group`, in its slot while its place opens; as it is
    /// at rest.
    #[allow(clippy::too_many_arguments)]
    fn presented(
        &self,
        group: Group,
        index: usize,
        module: &crate::bar::Module,
        element: gpui::AnyElement,
        theme: &Theme,
        now: Instant,
        holds: bool,
    ) -> gpui::AnyElement {
        let room = self.room(group, index);
        let presence = self.presence[group.index()].get(index);
        if room >= 1. && !presence.is_some_and(|presence| presence.running(now)) {
            return element;
        }
        // The shell's entrance owns the pose.
        let pose = match presence {
            Some(presence) if !holds => module_presence::pose(presence.levels(now)),
            _ => module_presence::Pose {
                room,
                scale: 1.,
                opacity: 1.,
            },
        };
        self.presence_slot(element, module, room, pose, theme, false)
    }

    /// The Modules of `group` that are leaving at `at`, drawn where they stood.
    fn ghost_items(
        &mut self,
        group: Group,
        at: usize,
        theme: &Theme,
        now: Instant,
        holds: bool,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let ghosts: Vec<ModuleGhost> = self
            .ghosts_of(group)
            .filter(|ghost| ghost.at == at)
            .cloned()
            .collect();
        let mut items = Vec::new();
        for ghost in ghosts {
            if holds || !self.module_shown(&ghost.module) {
                continue;
            }
            let element =
                self.layout_module(GHOST_SLOT + ghost.slot, &ghost.module, theme, now, cx);
            let pose = module_presence::pose(ghost.presence.levels(now));
            items.push(self.presence_slot(element, &ghost.module, ghost.room, pose, theme, true));
        }
        items
    }

    /// The attention animation this Dock draws: the one the Effect chooses, as it can be drawn here (a
    /// ring needs room around the icon, and with Windows animations off a steady mark tells it,
    /// `loof_style::AttentionAnimation::drawn`); None without the Effect.
    fn attention_animation(&self) -> loof_style::AttentionAnimation {
        self.app_response
            .map_or(loof_style::AttentionAnimation::None, |effect| {
                effect.attention_drawn(self.theme.ring_room(), self.reduced_motion)
            })
    }

    /// An icon displayed by this Dock says attention. An application waiting without an icon here
    /// (other screen, application minimized to the notification area, unlisted window) must neither
    /// animate nor redraw it.
    fn attention_shown(&self) -> bool {
        self.attention_animation() != loof_style::AttentionAnimation::None
            && self.apps.iter().any(|app| self.attends(&app.entry))
    }

    /// An application asks for attention, or one inside this group tile does.
    fn attends(&self, entry: &Entry) -> bool {
        self.attention_since(entry).is_some()
    }

    /// Since when the application of `entry` asks for attention, or the first of those inside this
    /// group tile that did.
    fn attention_since(&self, entry: &Entry) -> Option<Instant> {
        std::iter::once(&entry.key)
            .chain(entry.items.iter().map(|item| &item.key))
            .filter_map(|key| self.attention.get(key))
            .min()
            .copied()
    }

    /// How the icon of `entry` tells that its application asks for attention at `now`: its animation
    /// since the application asked, or, with Windows animations off, a steady mark. At rest for
    /// an icon whose application does not ask, and without the Effect.
    fn attention_pose(&self, entry: &Entry, now: Instant) -> loof_style::motion::AttentionPose {
        let animation = self.attention_animation();
        let (Some(effect), Some(since)) = (self.app_response, self.attention_since(entry)) else {
            return Default::default();
        };
        if animation == loof_style::AttentionAnimation::None {
            return Default::default();
        }
        if self.reduced_motion {
            return loof_style::motion::attention_still(animation);
        }
        let elapsed = now.saturating_duration_since(since).as_secs_f32() * 1_000.;
        effect.motion(self.theme.ring_room()).attention(
            animation,
            elapsed,
            effect.attention_period_ms,
        )
    }

    /// When the Dock next has to be drawn for the attention it shows: at once and again while
    /// something moves, once for the whole of a rest between two beats, never for a steady mark. The
    /// icons ask at their own time: the soonest of them decides.
    fn attention_clock(&self, now: Instant) -> AttentionClock {
        use loof_style::motion::AttentionBeat;
        let animation = self.attention_animation();
        let Some(effect) = self.app_response else {
            return AttentionClock::Still;
        };
        if self.reduced_motion || animation == loof_style::AttentionAnimation::None {
            return AttentionClock::Still;
        }
        let motion = effect.motion(self.theme.ring_room());
        let mut clock = AttentionClock::Still;
        for app in self.apps.iter().filter(|app| self.attends(&app.entry)) {
            let Some(since) = self.attention_since(&app.entry) else {
                continue;
            };
            let elapsed = now.saturating_duration_since(since).as_secs_f32() * 1_000.;
            let next = match motion.attention_beat(animation, elapsed, effect.attention_period_ms) {
                AttentionBeat::Moving if animation.beats() => AttentionClock::Beat,
                AttentionBeat::Moving => AttentionClock::Breath,
                AttentionBeat::Resting(ms) => AttentionClock::Wake(
                    std::time::Duration::from_secs_f32(ms.max(0.) / 1_000.).max(ATTENTION_WAKE_MIN),
                ),
                AttentionBeat::Still => AttentionClock::Still,
            };
            clock = clock.soonest(next);
        }
        clock
    }

    /// Part of the window from which the pointer can reach the Dock: from the screen edge to
    /// the capsule and the modules beside it, widened on every side by how far the magnification
    /// grows an icon. The headroom past it only carries a grabbed item, and a held button keeps the
    /// fast pointer tick anyway. `None` (the window rectangle) while the Dock is hidden: it wakes
    /// from its edge, wherever its capsule last stood.
    fn reach(&self, viewport: gpui::Size<gpui::Pixels>) -> Option<gpui::Bounds<gpui::Pixels>> {
        if self.hide.hidden {
            return None;
        }
        let mut area = (*self.capsule.borrow())?;
        for module in self.module_bounds.borrow().values() {
            area = area.union(module);
        }
        let growth = px(self.theme.size() * (self.magnification.scale - 1.).max(0.));
        let zero = px(0.);
        let (left, top) = (area.left() - growth, area.top() - growth);
        let (right, bottom) = (area.right() + growth, area.bottom() + growth);
        let (left, top, right, bottom) = match self.options.edge {
            Edge::Bottom => (left, top, right, viewport.height),
            Edge::Top => (left, zero, right, bottom),
            Edge::Left => (zero, top, right, bottom),
            Edge::Right => (left, top, viewport.width, bottom),
        };
        Some(gpui::Bounds::from_corners(
            point(left.max(zero), top.max(zero)),
            point(right.min(viewport.width), bottom.min(viewport.height)),
        ))
    }

    /// The next frame of the attention animation, after `delay`: one timer for the whole Dock, kept
    /// at the soonest due time asked for, so that however many icons ask there is a single wake-up.
    fn schedule_attention_wake(&mut self, delay: std::time::Duration, cx: &mut Context<Self>) {
        let now = Instant::now();
        let due = now + delay;
        if self
            .attention_wake
            .as_ref()
            .is_some_and(|(pending, _)| *pending > now && *pending <= due)
        {
            return;
        }
        let timer = cx.spawn(async move |dock, cx| {
            gpui::Timer::after(delay).await;
            let _ = dock.update(cx, |dock, cx| {
                if dock
                    .attention_wake
                    .as_ref()
                    .is_some_and(|(pending, _)| *pending == due)
                {
                    dock.attention_wake = None;
                }
                cx.notify();
            });
        });
        // Replacing the wake-up drops the one it replaces: a timer that is dropped never fires.
        self.attention_wake = Some((due, timer));
    }

    /// Asks for the next frame of the wind, unless one is already asked for.
    fn schedule_wind_wake(&mut self, cx: &mut Context<Self>) {
        if self.wind_wake.is_some() {
            return;
        }
        self.wind_wake = Some(cx.spawn(async move |dock, cx| {
            gpui::Timer::after(WIND_FRAME).await;
            let _ = dock.update(cx, |dock, cx| {
                dock.wind_wake = None;
                cx.notify();
            });
        }));
    }

    /// The wind of the Effect Windy that blows over the Dock at `now`, whatever its
    /// material (its glass ripples or its blur frosts only on a custom one); none under reduced
    /// motion.
    fn wind(&self, now: Instant) -> loof_shell_native::wind::Wind {
        let wind = self.glass_at(now).wind;
        if !wind.is_on() || crate::materials::reduced_motion() {
            return loof_shell_native::wind::Wind::OFF;
        }
        wind
    }

    /// How far the wind of this frame leans the icon of slot `slot`, degrees, in the sense of the
    /// Dock's edge: the free end goes the way the wind across the icon blows, about the middle of
    /// the icon's base. Each icon samples the screen's one wind where it stands, so a gust reaches
    /// it when its front does, as on the glass, and sways on a spring of its own
    /// (`wind::Wind::lean_deg`).
    fn wind_tilt(&self, slot: usize) -> f32 {
        let along = self.slot_centers.borrow().get(slot).copied();
        self.wind_tilt_at(along, slot)
    }

    /// [`Self::wind_tilt`] for the Module of slot `slot`, where its button was last painted.
    fn module_wind_tilt(&self, slot: usize) -> f32 {
        let edge = self.options.edge;
        let along = self
            .module_bounds
            .borrow()
            .get(&slot)
            .map(|bounds| along_of(edge, bounds.center()));
        // A spring of its own, apart from the icon of the same place among the applications.
        self.wind_tilt_at(along, 0x1000 + slot)
    }

    /// The lean of the wind of this frame at `along` logical pixels along the Dock's window (its
    /// start when not painted yet), for the item of slot `slot`, whose spring it is.
    fn wind_tilt_at(&self, along: Option<f32>, slot: usize) -> f32 {
        let gust = self.wind_now;
        if !gust.blows() {
            return 0.;
        }
        let edge = self.options.edge;
        let along = along.unwrap_or(0.);
        let at = if edge.lateral() {
            gust.point(self.wind_middle, along)
        } else {
            gust.point(along, self.wind_middle)
        };
        let sway = loof_shell_native::wind::Sway::of(slot as u32);
        gust.wind
            .lean_deg(gust.time, at, crate::wind_lean::across(edge), sway)
            * crate::wind_lean::sign(edge)
    }

    /// `glyph`, leaning with the wind of this frame where it is painted, about the middle of its
    /// side toward the screen edge, on a spring of its own place: the glyph of an item
    /// that does not turn whole ([`turns_whole`]). Its layout and hit area stay upright.
    fn glyph_in_wind(&self, glyph: impl IntoElement) -> gpui::AnyElement {
        self.wind_now.lean(self.options.edge, glyph)
    }

    /// A full-screen application covers the Dock: nothing must redraw it.
    pub fn covered(&self) -> bool {
        self.covered
    }

    /// Full screen opened or closed on the Dock's screen (tracked by the Surface); when it closes,
    /// the Dock catches up with the state received in the meantime.
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        if self.covered != covered {
            self.covered = covered;
            crate::gloofy::resume(self, false, cx);
            // No state came while the Dock slept: the first one after is a baseline for the focus.
            self.focus_known = false;
            if covered && let Some(surface) = &mut self.material_surface {
                let _ = surface.hide();
            }
            // An auto-hide Dock retracts under the fullscreen, even when every surface is covered
            // and the auto-hide tick sleeps.
            if covered && self.options.auto_hide.is_some() && self.hide.suspend() {
                self.apply_hide(Instant::now(), cx);
            }
            if trace::on() {
                self.trace_context("covered");
            }
            cx.notify();
        }
    }

    /// Width of a layout module in the capsule, gutter included.
    fn module_width(&self, module: &crate::bar::Module) -> f32 {
        if !self.module_shown(module) {
            return 0.;
        }
        self.theme.gap + self.module_body(module)
    }

    /// Own width of a module: line, gap, or system item margins included.
    fn module_body(&self, module: &crate::bar::Module) -> f32 {
        match module {
            _ if !self.module_shown(module) => 0.,
            crate::bar::Module::Separator => self.theme.separator.width,
            crate::bar::Module::Spacer(width) => *width,
            crate::bar::Module::Systray(options) => {
                let cells = self
                    .tray
                    .width(*options, &self.tray_metrics(), Instant::now());
                // Without an icon, nothing is drawn: no empty tile.
                if cells > 0. {
                    self.tray_inset(cells) + cells + self.tray_inset(cells)
                } else {
                    0.
                }
            }
            crate::bar::Module::DateTime { blocks, .. } => {
                self.clock_length(blocks) + 2. * self.theme.margin
            }
            _ => self.theme.size() + self.tile_extra(module) + 2. * self.theme.margin,
        }
    }

    /// From the start of the notification area to its first cell, for `cells` px of them: the margin
    /// and the border of the items, the padding of the modules (the same at both ends, the largest
    /// of the two), and what centers a few cells in a tile never shorter than an item.
    fn tray_inset(&self, cells: f32) -> f32 {
        let theme = &self.theme;
        let padding = theme.common.padding[0].max(theme.common.padding[1]);
        let inside = theme.border.width + padding;
        theme.margin + inside.max((theme.size() - cells) / 2.)
    }

    /// Thickness of the tile of the notification area: an item's, or what its cells need when the
    /// Theme makes them larger.
    fn tray_thickness(&self) -> f32 {
        let theme = &self.theme;
        theme.size().max(theme.tray.0 + 2. * theme.border.width)
    }

    /// Length of the tile of a clock along the edge, its margins outside: the text (its lines, on a
    /// side edge), its icon, the padding of the modules and the border of the items. Never shorter than a tile.
    fn clock_length(&self, blocks: &Vec<String>) -> f32 {
        let text = if self.options.edge.lateral() {
            let fitted = self.clock_fit(blocks);
            fitted.lines.len() as f32 * fitted.size * TEXT_LEADING + self.theme.common.padding_sum()
        } else {
            self.clock_width(blocks)
        };
        let length = text + self.clock_icon_room() + 2. * self.theme.border.width;
        length.max(self.theme.size())
    }

    /// Side of the optional icon of Date & time: as the Bar's 15 px glyph beside its 12 px
    /// text, in proportion to the Dock's text.
    fn clock_icon_side(&self) -> f32 {
        self.theme.text_fit.size * CLOCK_ICON
    }

    /// Room the icon of Date & time takes along the clock, its gap included; none without one.
    fn clock_icon_room(&self) -> f32 {
        if self.theme.icons.free.datetime.is_some() {
            self.clock_icon_side() + self.theme.datetime_icon_gap
        } else {
            0.
        }
    }

    /// Measured width of a clock text, padding included; an estimate before the first measure,
    /// corrected on the next render.
    fn clock_width(&self, blocks: &Vec<String>) -> f32 {
        let text = self.clock_widths.get(blocks).copied();
        text.unwrap_or(blocks.len() as f32 * 6. * self.theme.text_fit.size * 0.6)
            + self.theme.common.padding_sum()
    }

    /// Room a text Module has across a side edge: the inside of an item tile, whose border it wears,
    /// its margins outside like an item's.
    fn across_budget(&self) -> f32 {
        self.theme.size() - 2. * self.theme.border.width
    }

    /// The lines of a clock on a side edge, as measured; an estimate before the first measure,
    /// corrected on the next render.
    fn clock_fit(&self, blocks: &Vec<String>) -> crate::fit_text::Fitted {
        if let Some(fit) = self.clock_fits.get(blocks) {
            return fit.fitted.clone();
        }
        let tokens = crate::datetime::tokens(blocks, &crate::datetime::now());
        crate::fit_text::fit(
            &tokens,
            self.across_budget(),
            self.theme.text_fit,
            |text, size| text.chars().count() as f32 * size * 0.6,
        )
    }

    /// Room a module takes away from the edge, inside the capsule padding.
    fn module_across(&self, module: &crate::bar::Module) -> f32 {
        use crate::bar::Module;
        let theme = &self.theme;
        match module {
            _ if !self.module_shown(module) => 0.,
            _ if shared_modules::shared(module) => theme.size() + 2. * theme.margin,
            Module::Start { .. } | Module::SystemMenu(_) | Module::DateTime { .. } => {
                theme.size() + 2. * theme.margin
            }
            Module::Systray(_) => self.tray_thickness() + 2. * theme.margin,
            Module::Spacer(_) => 0.,
            _ => theme.separator.height,
        }
    }

    /// Drawn width of a module of the applications capsule at instant `now`: an item
    /// (`layout_module`) widens by `span × (wave - 1)` like the applications, a line or a gap
    /// keeps its rest width. The material follows this width, not the rest one.
    fn module_width_at(&self, slot: usize, module: &crate::bar::Module, now: Instant) -> f32 {
        let rest = self.module_body(module);
        let width = match self.wave_span(module) {
            _ if !self.module_shown(module) => 0.,
            // Its cells ride the wave one by one: the area is as long as they are drawn.
            _ if matches!(module, crate::bar::Module::Systray(_)) => {
                rest + self.tray.growth(&self.tray_metrics(), now)
            }
            Some(span) => {
                let wave = self
                    .module_waves
                    .get(slot)
                    .map_or(1., |transition| transition.value(now));
                rest + span * (wave - 1.)
            }
            None => rest,
        };
        // A Module that opens or closes its place takes its share of it.
        width * self.flat_room(slot)
    }

    /// Date and time modules declared in all the capsules.
    fn clocks(&self) -> impl Iterator<Item = &Vec<String>> {
        self.modules
            .0
            .iter()
            .chain(&self.modules.1)
            .chain(self.sides.iter().flatten())
            .filter_map(|module| match module {
                crate::bar::Module::DateTime { blocks, .. } => Some(blocks),
                _ => None,
            })
    }

    /// Measures the current text of each clock in the window's font.
    fn measure_clocks(&mut self, window: &Window) {
        let moment = crate::datetime::now();
        let mut style = window.text_style();
        style.font_weight = FontWeight::SEMIBOLD;
        let measure = |text: &str, size: f32| {
            let run = style.to_run(text.len());
            let line =
                window
                    .text_system()
                    .shape_line(text.to_owned().into(), px(size), &[run], None);
            f32::from(line.width).ceil()
        };
        self.figure_width = Some(
            shared_modules::WIDEST_FIGURES
                .iter()
                .map(|figure| measure(figure, self.figure_size()))
                .fold(0., f32::max),
        );
        let size = self.theme.text_fit.size;
        self.clock_widths = self
            .clocks()
            .map(|blocks| {
                let text = crate::datetime::format(blocks, &moment);
                (blocks.clone(), measure(&text, size))
            })
            .collect();
        if !self.options.edge.lateral() {
            self.clock_fits.clear();
            return;
        }
        let budget = self.across_budget();
        let theme = self.theme.text_fit;
        let mut fits = HashMap::new();
        for blocks in self.clocks() {
            let text = crate::datetime::format(blocks, &moment);
            let fit = match self.clock_fits.get(blocks) {
                Some(fit) if fit.text == text && fit.budget == budget && fit.theme == theme => {
                    fit.clone()
                }
                _ => ClockFit {
                    fitted: crate::fit_text::fit(
                        &crate::datetime::tokens(blocks, &moment),
                        budget,
                        theme,
                        measure,
                    ),
                    text,
                    budget,
                    theme,
                },
            };
            fits.insert(blocks.clone(), fit);
        }
        self.clock_fits = fits;
    }

    /// Wakes the Dock at each change of the finest cadence of its clocks, aligned on the next
    /// second or minute like the Bar.
    fn start_clock(&mut self, cx: &mut Context<Self>) {
        if self.ticking || self.clocks().next().is_none() {
            return;
        }
        self.ticking = true;
        let generation = self.clock;
        cx.spawn(async move |dock, cx| {
            loop {
                let Ok(Some(cadence)) = dock.update(cx, |dock, _| {
                    if dock.clock != generation {
                        return None;
                    }
                    let cadence = dock
                        .clocks()
                        .map(|blocks| crate::datetime::cadence(blocks))
                        .min();
                    if cadence.is_none() {
                        dock.ticking = false;
                    }
                    cadence
                }) else {
                    break;
                };
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                let step = cadence.as_millis().max(1) as u64;
                let delay = step - (now.as_millis() as u64 % step) + 20;
                // Thread-pool timer: one wake-up where `gpui::Timer` costs the async-io thread two.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(delay))
                    .await;
                // Under a full-screen application, the time waits for it to close before redrawing.
                let redraw = |dock: &mut Self, cx: &mut Context<Self>| {
                    if !dock.covered {
                        cx.notify();
                    }
                };
                if dock.update(cx, redraw).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Rest center of each module in the content, before then after the applications;
    /// `None` for a line or a gap, which the wave does not touch.
    fn module_centers(&self) -> Vec<Option<f32>> {
        self.module_rests(true)
    }

    /// Rest center of each module the wave leaves at its size (a line, a text, the Tray): the
    /// liquid carries them like the rest of the row. `None` for the others and for a gap.
    pub(crate) fn passive_centers(&self) -> Vec<Option<f32>> {
        self.module_rests(false)
    }

    /// Rest center of each shown module that the wave enlarges (`enlarged`) or of each one it
    /// does not, gaps apart.
    fn module_rests(&self, enlarged: bool) -> Vec<Option<f32>> {
        let waves = |module: &crate::bar::Module| {
            self.module_shown(module)
                && self.wave_span(module).is_some() == enlarged
                && !matches!(module, crate::bar::Module::Spacer(_))
        };
        let mut centers = Vec::new();
        let mut x = 0.;
        for (index, module) in self.modules.0.iter().enumerate() {
            x += self.ghost_length_at(Group::Before, index);
            let body = self.module_body(module);
            centers.push(waves(module).then_some(x + body / 2.));
            x += self.module_width(module) * self.room(Group::Before, index);
        }
        let (_, trailing) = self.module_widths();
        let mut x = self.content_width() - trailing;
        for (index, module) in self.modules.1.iter().enumerate() {
            x += self.ghost_length_at(Group::After, index);
            let body = self.module_body(module);
            centers.push(waves(module).then_some(x + self.theme.gap + body / 2.));
            x += self.module_width(module) * self.room(Group::After, index);
        }
        centers
    }

    /// The length of a module the wave scales, along the edge; `None` for what the wave only
    /// pushes aside.
    ///
    /// The Effects belong to the Dock, not to its modules: whatever a Dock draws as an item rides
    /// them, a tile and a text alike. So a Module made to live in a Dock rides the wave by
    /// default (the last arm), in the slot `layout_module` gives every item; only the furniture of
    /// the row is left out, by name.
    fn wave_span(&self, module: &crate::bar::Module) -> Option<f32> {
        use crate::bar::Module;
        match module {
            // A line and a gap are not items: the wave moves them, like the separator of the
            // applications.
            Module::Separator | Module::Spacer(_) => None,
            // Its icons are the items, not the block: each one rides the wave at its own place
            // (`Dock::tray_wave_targets`).
            Module::Systray(_) => None,
            // A text is as long as it reads: the whole of its tile scales.
            Module::DateTime { blocks, .. } => Some(self.clock_length(blocks)),
            // A tile, as long as it is drawn: a square, or longer for a face that reads in a row.
            _ => Some(self.theme.size() + self.tile_extra(module)),
        }
    }

    /// Widths occupied by the modules before then after the block of applications.
    fn module_widths(&self) -> (f32, f32) {
        let width = |group: Group| {
            self.group_modules(group)
                .iter()
                .enumerate()
                .map(|(index, module)| self.module_width(module) * self.room(group, index))
                .chain(
                    self.ghosts_of(group)
                        .map(|ghost| ghost.room * self.module_width(&ghost.module)),
                )
                .sum::<f32>()
        };
        (width(Group::Before), width(Group::After))
    }

    /// Width of the capsule content at rest: modules, items and pinned separator.
    fn content_width(&self) -> f32 {
        let (leading, trailing) = self.module_widths();
        let slot = self.theme.size() + 2. * self.theme.margin;
        // An icon that opens its place counts for the share of it that it has.
        let weight = self.rooms_before(self.apps.len());
        let items = match self.apps.len() {
            0 => 0.,
            _ => weight * slot + (weight - 1.).max(0.) * self.theme.gap,
        };
        let separator = self.separator_at().map_or(0., |_| self.separator_stride());
        let leaving: f32 = self.leaving.iter().map(|(_, room)| room).sum();
        leading + items + separator + leaving + trailing
    }

    /// Brings the geometry of the rest layout to `now`: the ghosts whose time is over go, the others
    /// keep their place among the items they were between, and `leaving` holds what their slots
    /// add to the row, so that every position and width derived from the list of icons counts
    /// them as the row does.
    fn refresh_leaving(&mut self, now: Instant) {
        self.ghosts.retain(|ghost| ghost.leave.running(now));
        for ghost in &mut self.ghosts {
            if let Some(next) = &ghost.next
                && let Some(at) = self.apps.iter().position(|app| &app.entry.key == next)
            {
                ghost.leave.at = at;
            }
            ghost.leave.at = ghost.leave.at.min(self.apps.len());
        }
        // The icons that left with no window closing, and those that come.
        self.pin_ghosts.retain(|ghost| !ghost.presence.gone(now));
        for ghost in &mut self.pin_ghosts {
            if let Some(next) = &ghost.next
                && let Some(at) = self.apps.iter().position(|app| &app.entry.key == next)
            {
                ghost.at = at;
            }
            ghost.at = ghost.at.min(self.apps.len());
            ghost.room = ghost.presence.levels(now).room;
        }
        self.app_rooms = self
            .apps
            .iter()
            .map(|app| app.presence.levels(now).room)
            .collect();
        let theme = &self.theme;
        self.leaving = self
            .ghosts
            .iter()
            .map(|ghost| (ghost.leave.at, ghost_length(theme, ghost, now, false)))
            .chain(
                self.pin_ghosts
                    .iter()
                    .map(|ghost| (ghost.at, pin_length(theme, ghost, false))),
            )
            .collect();
    }

    /// The share of its place the item `index` takes.
    fn app_room(&self, index: usize) -> f32 {
        self.app_rooms.get(index).copied().unwrap_or(1.)
    }

    /// How many places the items before `index` take: `index` at rest.
    fn rooms_before(&self, index: usize) -> f32 {
        (0..index).map(|item| self.app_room(item)).sum()
    }

    /// Display order: the received order, then the pinned ones gathered at the head or the tail.
    /// The sort is stable: inside a block, the order given by the drag survives.
    fn group<T>(mode: GroupPinned, items: &mut [T], pinned: impl Fn(&T) -> bool) {
        match mode {
            GroupPinned::Ungrouped => {}
            GroupPinned::Start => items.sort_by_key(|item| !pinned(item)),
            GroupPinned::End => items.sort_by_key(|item| pinned(item)),
        }
    }

    fn arrange(&self, entries: &mut [Entry]) {
        Self::group(self.applications.group_pinned, entries, |entry| {
            entry.pinned
        });
    }

    /// Block reached by the item dropped at `current` when the pinned ones are grouped: true if it
    /// becomes pinned there, `None` without grouping or when a single block is populated — like
    /// `blockAt` of `dock.html`, the boundary belongs to the second block.
    fn block_at(&self, from: usize, current: usize) -> Option<bool> {
        if self.applications.group_pinned == GroupPinned::Ungrouped {
            return None;
        }
        let others: Vec<bool> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != from)
            .map(|(_, app)| app.entry.pinned)
            .collect();
        let pinned = others.iter().filter(|pinned| **pinned).count();
        let free = others.len() - pinned;
        if pinned == 0 || free == 0 {
            return None;
        }
        Some(match self.applications.group_pinned {
            GroupPinned::Start => current < pinned,
            _ => current >= free,
        })
    }

    /// Target place of the `from` item centered at `x` when the pinned ones are grouped: insertion
    /// rank among the other items and block reached. The boundary between the blocks offers two
    /// distinct places, end of the first block and start of the second, told apart by the side of
    /// the separator (or of the middle of the gap) where the icon is: pinning last or unpinning
    /// first takes a single gesture.
    fn grouped_slot(&self, from: usize, x: f32) -> Option<(usize, bool)> {
        let mode = self.applications.group_pinned;
        if mode == GroupPinned::Ungrouped {
            return None;
        }
        let centers = self.centers();
        let others: Vec<(f32, bool)> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != from)
            .map(|(index, app)| (centers[index], app.entry.pinned))
            .collect();
        let pinned = others.iter().filter(|(_, pinned)| *pinned).count();
        let free = others.len() - pinned;
        if pinned == 0 || free == 0 {
            return None;
        }
        // Gap between the blocks at rest: midpoint between the last item of the first block and the
        // first of the second, where the separator stands.
        let first_pinned = mode == GroupPinned::Start;
        let boundary = (1..self.apps.len())
            .find(|index| self.apps[index - 1].entry.pinned != self.apps[*index].entry.pinned)?;
        let gap = (centers[boundary - 1] + centers[boundary]) / 2.;
        let before = others.iter().filter(|(center, _)| *center < x).count();
        let first = if first_pinned { pinned } else { free };
        // A group, a file and a folder are pinned for good: dropped beyond the separator they would
        // be unpinned, which removes them. They stay in the pinned block.
        let in_first = if self.apps[from].entry.is_permanent() {
            first_pinned
        } else {
            x < gap
        };
        let current = if in_first {
            before.min(first)
        } else {
            before.max(first)
        };
        Some((current, in_first == first_pinned))
    }

    /// Block reached by the drop in progress: the one chosen during the gesture, otherwise that of
    /// the rank.
    fn landing(&self, from: usize, current: usize) -> Option<bool> {
        self.drag
            .as_ref()
            .and_then(|drag| drag.block)
            .or_else(|| self.block_at(from, current))
    }

    /// Layout if the `from` item settled now at `current`: center of each item by original rank and
    /// abscissa of the separator. The order, the pinning of the block reached and the grouping are
    /// already applied, so that the neighbors and the separator reach their final place during the
    /// gesture, without a jump at the drop.
    fn projection(&self, from: usize, current: usize) -> (Vec<f32>, Option<f32>) {
        let count = self.apps.len();
        let mut pinned: Vec<bool> = self.apps.iter().map(|app| app.entry.pinned).collect();
        if let Some(block) = self.landing(from, current) {
            pinned[from] = block;
        }
        let mut order: Vec<usize> = (0..count).collect();
        reorder(&mut order, from, current);
        Self::group(self.applications.group_pinned, &mut order, |index| {
            pinned[*index]
        });
        let boundary = self.separator_boundary(order.iter().map(|index| pinned[*index]));
        let (centers, separator) = self.place(count, boundary);
        let mut projected = vec![0.; count];
        for (position, index) in order.iter().enumerate() {
            projected[*index] = centers[position];
        }
        (projected, separator)
    }

    /// Boundary between the two blocks of a run of pinnings, if the separator is displayed.
    fn separator_boundary(&self, pinned: impl Iterator<Item = bool>) -> Option<usize> {
        if !self.applications.separator || self.applications.group_pinned == GroupPinned::Ungrouped
        {
            return None;
        }
        let pinned: Vec<bool> = pinned.collect();
        (1..pinned.len()).find(|index| pinned[index - 1] != pinned[*index])
    }

    /// Centers of `count` items set in the content and abscissa of the separator at `boundary`.
    fn place(&self, count: usize, boundary: Option<usize>) -> (Vec<f32>, Option<f32>) {
        let stride = self.theme.stride();
        let shift = self.separator_stride();
        let (leading, _) = self.module_widths();
        let half = self.theme.size() / 2. + self.theme.margin;
        // The slot of a ghost opens before the item it stands in front of: every item from there on
        // is pushed by it, the separator only by those that stand before it.
        let pushed = |keep: &dyn Fn(usize) -> bool| -> f32 {
            self.leaving
                .iter()
                .filter(|(at, _)| keep(*at))
                .map(|(_, room)| room)
                .sum()
        };
        let centers = (0..count)
            .map(|index| {
                let after = boundary.is_some_and(|at| index >= at);
                leading
                    + half
                    + self.rooms_before(index) * stride
                    + if after { shift } else { 0. }
                    + pushed(&|at| at <= index)
            })
            .collect();
        (
            centers,
            boundary
                .map(|at| leading + self.rooms_before(at) * stride + pushed(&|ghost| ghost < at)),
        )
    }

    /// Rank of the first item of the second block, where the separator is inserted; `None` without
    /// grouping, without a separator, or when a single block is populated.
    fn separator_at(&self) -> Option<usize> {
        self.separator_boundary(self.apps.iter().map(|app| app.entry.pinned))
    }

    /// Width added by the separator to the items that follow it.
    fn separator_stride(&self) -> f32 {
        self.theme.separator.width + self.theme.gap
    }

    /// Duration of the grouping animation; none when Windows animation effects are off. The
    /// gesture itself works the same.
    fn group_ms(&self) -> f32 {
        if self.reduced_motion {
            0.
        } else {
            self.organic.group_ms
        }
    }

    /// Can the dragged item `from` group with another? A group never nests; a list that shows
    /// only running applications offers no pinning; an open menu or Flyout leaves the drag as it
    /// is.
    fn grouping_allowed(&self, from: usize) -> bool {
        self.applications.show != Show::Running
            && !self.menu_open()
            && self.apps.get(from).is_some_and(|app| !app.entry.is_group())
    }

    /// The item whose centre the dragged item `from`, centred on `x`, is over. The zone widens once
    /// the gesture is armed.
    fn group_hit(&self, from: usize, x: f32) -> Option<usize> {
        if !self.grouping_allowed(from) {
            return None;
        }
        let reach = if self.group.armed().is_some() {
            GROUP_LEAVE
        } else {
            GROUP_ENTER
        };
        centre_hit(&self.centers(), from, x, self.theme.size() * reach)
    }

    /// Plays the grouping animation towards the intent: forward on an armed target, back to
    /// reordering when the pointer moved away. The target stays known until it is back at rest.
    fn sync_merge(&mut self, now: Instant) {
        let (ms, easing) = (self.group_ms(), self.organic.group_easing);
        // An icon carried into a group from outside opens its tile like an armed gesture.
        if let Some(target) = self.group.armed().or(self.carry_tile()) {
            if self.merge_target != Some(target) {
                self.merge = Transition::at_rest(0.);
                self.merge_target = Some(target);
            }
            self.merge.retarget(1., now, ms, easing);
        } else {
            self.merge.retarget(0., now, ms, easing);
            if self.merge.to == 0. && !self.merge.running(now) {
                self.merge_target = None;
            }
        }
    }

    /// Forgets the grouping gesture: a drag starts or ends.
    fn reset_group(&mut self) {
        self.group = GroupIntent::Idle;
        self.merge = Transition::at_rest(0.);
        self.merge_target = None;
        self.settle = Transition::at_rest(0.);
        self.drop_group = None;
    }

    // ── Files dragged from the desktop or another window ──

    /// Can the list pin what is dropped? Not without the module, and not when it only shows
    /// running applications.
    fn pinning(&self) -> bool {
        self.listed && self.applications.show != Show::Running
    }

    /// Centre of every item in the window: as painted (wave and neighbours included) when it has
    /// been, else at rest.
    fn window_centers(&self) -> Vec<f32> {
        let painted = self.slot_centers.borrow();
        if !self.apps.is_empty() && painted.len() >= self.apps.len() {
            return painted[..self.apps.len()].to_vec();
        }
        let left = self.content_left();
        self.centers()
            .into_iter()
            .map(|center| center + left)
            .collect()
    }

    /// One look at the paths dragged over the Dock, the pointer at `x` in the window (`None` off the
    /// capsule): what dropping now would do, and the group container reacting like in the grouping
    /// gesture when it is a group.
    fn hover_external(&mut self, paths: &[PathBuf], x: Option<f32>) {
        // An internal drag and a drag from outside never overlap.
        if self.drag.is_some() {
            return;
        }
        use crate::dock_drop::{Hover, Layout, Verdict, decide};
        let centers = self.window_centers();
        let groups: Vec<bool> = self.apps.iter().map(|app| app.entry.is_group()).collect();
        let verdict = decide(
            &Hover {
                paths,
                pinning: self.pinning(),
                x,
                armed: self.group.armed(),
            },
            &Layout {
                centers: &centers,
                groups: &groups,
                size: self.theme.size(),
            },
        );
        let (intent, onto) = match verdict {
            Verdict::Group(target) => (
                GroupIntent::Armed { target },
                self.apps.get(target).map(|app| app.entry.key.clone()),
            ),
            _ => (GroupIntent::Idle, None),
        };
        self.group = intent;
        match &mut self.external {
            Some(external) if external.paths == paths => {
                external.verdict = verdict;
                external.onto = onto;
                external.along = x;
            }
            _ => {
                self.external = Some(External {
                    paths: paths.to_vec(),
                    verdict,
                    onto,
                    along: x,
                });
            }
        }
    }

    /// The paths left the Dock without being dropped: the group container plays back.
    fn leave_external(&mut self) {
        self.external = None;
        if self.drag.is_none() {
            self.group = GroupIntent::Idle;
        }
    }

    /// The paths are dropped: the action `dock.pin_path`, into the group they were over (if it is
    /// still there) or at the end of the pinned items, its icon carried from where they were let
    /// go. Returns whether a drop from outside was in progress.
    fn drop_external(&mut self, now: Instant) -> bool {
        use crate::dock_drop::Verdict;
        let Some(external) = self.external.take() else {
            return false;
        };
        if self.drag.is_none() {
            self.reset_group();
        }
        if external.verdict == Verdict::Refuse {
            return true;
        }
        let onto = external
            .onto
            .filter(|key| self.apps.iter().any(|app| &app.entry.key == key));
        let spot = match (external.along, *self.capsule.borrow()) {
            (Some(along), Some(capsule)) => Spot::Window {
                center: icon_center(self.options.edge, capsule.center(), along, 0.),
                size: self.theme.icon,
            },
            _ => Spot::Rest,
        };
        let action = DockAction::PinPath {
            paths: external.paths,
            onto,
        };
        self.perform(action, spot, now);
        true
    }

    // ── Icon dragged out of the Flyout of a group, onto the Dock ──

    /// The slot an icon dropped at the screen point `at` takes among the items, `None` when the
    /// point is not over the capsule of the applications (or the list cannot hold the icon: it
    /// pins nothing, or is not shown yet).
    fn flyout_slot(&self, at: gpui::Point<gpui::Pixels>) -> Option<usize> {
        if !self.pinning() || self.apps.is_empty() {
            return None;
        }
        let local = at - self.frame.origin;
        let over = (*self.capsule.borrow()).is_some_and(|capsule| capsule.contains(&local));
        if !over {
            return None;
        }
        let pinned: Vec<bool> = self.apps.iter().map(|app| app.entry.pinned).collect();
        Some(crate::dock_group::drop_slot(
            &self.window_centers(),
            &pinned,
            self.applications.group_pinned,
            along_of(self.options.edge, local),
        ))
    }

    /// The icon dragged out of a Flyout is at the screen point `at`: the mark shows where it
    /// would land.
    pub(crate) fn flyout_hover(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let slot = self.flyout_slot(at);
        if slot != self.flyout_drop {
            self.flyout_drop = slot;
            cx.notify();
        }
    }

    /// The icon left the Dock, or the drag is over: no mark.
    pub(crate) fn flyout_leave(&mut self, cx: &mut Context<Self>) {
        if self.flyout_drop.take().is_some() {
            cx.notify();
        }
    }

    /// The icon is released at the screen point `at`: the neighbour it lands next to, if the point
    /// is over the Dock. The core's next snapshot shows the result.
    pub(crate) fn flyout_release(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<crate::dock_group::DropPlace> {
        let slot = self.flyout_slot(at);
        self.flyout_leave(cx);
        self.flyout_place(slot?)
    }

    /// The neighbour an icon dropped in `slot` lands next to.
    fn flyout_place(&self, slot: usize) -> Option<crate::dock_group::DropPlace> {
        let keys: Vec<&str> = self.apps.iter().map(|app| app.entry.key.as_str()).collect();
        let pinned: Vec<bool> = self.apps.iter().map(|app| app.entry.pinned).collect();
        crate::dock_group::drop_place(&keys, &pinned, slot)
    }

    /// The insertion mark of a drop that pins: where the core puts the new item, after the pinned
    /// ones. `hide` is how far the capsule has slid out.
    fn pin_mark(&self, theme: &Theme, hide: f32) -> Option<gpui::Div> {
        use crate::dock_drop::{Verdict, landing_rank};
        self.external
            .as_ref()
            .filter(|external| external.verdict == Verdict::Pin)?;
        let pinned: Vec<bool> = self.apps.iter().map(|app| app.entry.pinned).collect();
        let rank = landing_rank(&pinned, self.applications.group_pinned);
        Some(self.insertion_mark(theme, hide, rank))
    }

    /// The insertion mark of an icon dragged out of a group Flyout: where it would land.
    fn flyout_mark(&self, theme: &Theme, hide: f32) -> Option<gpui::Div> {
        self.flyout_drop
            .map(|slot| self.insertion_mark(theme, hide, slot))
    }

    /// A mark between the items `rank - 1` and `rank`. `hide` is how far the capsule has slid out.
    fn insertion_mark(&self, theme: &Theme, hide: f32, rank: usize) -> gpui::Div {
        use crate::dock_drop::mark_x;
        const WIDTH: f32 = 3.;
        let empty = self.content_left() + self.module_widths().0;
        let x = mark_x(&self.window_centers(), rank, theme.stride(), empty);
        let edge = self.options.edge;
        // The border and the padding that face the screen edge are the Theme's top ones on a top
        // Dock, its bottom ones everywhere else (a side Dock reads the Theme turned a quarter).
        let border = self.border_sides(theme)[if edge == Edge::Top { 0 } else { 2 }];
        // From the edge of the screen to the icons: gap, border, padding and the margin of a slot.
        let inset = theme.edge_margin
            + border
            + theme.margin
            + if edge == Edge::Top {
                theme.pad[0]
            } else {
                theme.pad[2]
            }
            - hide;
        let mark = div()
            .absolute()
            .shift_along(edge, x - WIDTH / 2.)
            .along(edge, WIDTH)
            .across(edge, theme.size())
            .rounded(px(WIDTH / 2.))
            .bg(dock_theme::color(theme.focus.color));
        match edge {
            Edge::Top => mark.top(px(inset)),
            Edge::Bottom => mark.bottom(px(inset)),
            Edge::Left => mark.left(px(inset)),
            Edge::Right => mark.right(px(inset)),
        }
    }

    /// How much the container of the target has grown at `progress`: it opens to receive the
    /// icon, then settles to its final size when the gesture is released.
    fn group_grow(&self, progress: f32, now: Instant) -> f32 {
        1. + (self.organic.group_scale - 1.)
            * progress.clamp(0., 1.)
            * (1. - self.settle.value(now).clamp(0., 1.))
    }

    /// Pose of the dragged icon once it has joined `target`: shrunk into the free cell of its tile.
    fn joined_pose(&self, from: usize, target: usize, grow: f32, now: Instant) -> Pose {
        let grid = crate::dock_group::TileGrid::new(self.theme.icon);
        let ((x, y), side) = crate::dock_group::free_cell(&self.apps[target].entry, &grid);
        let centers = self.centers();
        // The cell, from the centre of the tile in screen axes, as the pose reads it: along the
        // edge, and toward it.
        let (along, toward) = crate::dock_group::cell_axes(self.options.edge, (x * grow, y * grow));
        Pose {
            // The target at rest or, while the neighbours are still returning, where it is drawn.
            dx: centers[target] + self.shifts[target].value(now) - centers[from] + along,
            dy: toward,
            scale: side * grow / self.theme.icon,
            tilt_deg: 0.,
        }
    }

    /// The pose of the dragged icon, drawn towards the free cell of the target as the grouping
    /// animation advances (and back as it reverses).
    fn blend_merge(&self, from: usize, pose: Pose, now: Instant) -> Pose {
        let Some(target) = self
            .merge_target
            .filter(|target| *target != from && *target < self.apps.len())
        else {
            return pose;
        };
        let progress = self.merge.value(now);
        if progress == 0. {
            return pose;
        }
        let joined = self.joined_pose(from, target, self.group_grow(progress, now), now);
        Pose {
            dx: lerp(pose.dx, joined.dx, progress),
            dy: lerp(pose.dy, joined.dy, progress),
            scale: lerp(pose.scale, joined.scale, progress),
            tilt_deg: lerp(pose.tilt_deg, joined.tilt_deg, progress),
        }
    }

    /// Identifier the core gives the next group it forms: one more than the highest it knows.
    fn next_group_id(&self) -> u64 {
        self.apps
            .iter()
            .map(|app| &app.entry)
            .chain(&self.received)
            .chain(&self.unlisted)
            .filter_map(|entry| {
                entry
                    .key
                    .strip_prefix(crate::dock_group::GROUP_PREFIX)?
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .unwrap_or(0)
            + 1
    }

    /// The released gesture groups the dragged item `from` onto `target`: the command goes to the
    /// core, and the list shows the result at once so that the next frame does not jump back
    /// before the core's snapshot settles the rest.
    fn commit_group(&mut self, from: usize, target: usize) {
        let (Some(dragged), Some(onto)) = (self.apps.get(from), self.apps.get(target)) else {
            return;
        };
        let params = serde_json::json!({ "app_key": dragged.entry.key, "onto": onto.entry.key });
        self.send(loof_ipc::dock::method::GROUP, params);
        let mut dragged = self.apps.remove(from).entry;
        // Whatever it was, it is pinned inside the group, as the core does.
        dragged.pinned = true;
        let target = if target > from { target - 1 } else { target };
        let id = self.next_group_id();
        let entry = &mut self.apps[target].entry;
        if entry.is_group() {
            absorb(entry, &dragged);
            entry.items.push(dragged);
        } else {
            let mut first = std::mem::replace(
                entry,
                Entry {
                    contrast: Default::default(),
                    key: format!("{}{id}", crate::dock_group::GROUP_PREFIX),
                    label: String::new(),
                    icon: None,
                    windows: Vec::new(),
                    focused: None,
                    minimized: Vec::new(),
                    pinned: true,
                    items: Vec::new(),
                    kind: EntryKind::Application,
                },
            );
            first.pinned = true;
            absorb(entry, &first);
            absorb(entry, &dragged);
            entry.items = vec![first, dragged];
            self.apps[target].images = None;
        }
        let group = self.apps[target].entry.clone();
        self.apps[target].tile = self.tile_images(&group);
        // The group is a pinned item: it joins the pinned block, like the core lists it.
        Self::group(self.applications.group_pinned, &mut self.apps, |app| {
            app.entry.pinned
        });
        self.shifts = vec![Transition::at_rest(0.); self.apps.len()];
    }

    /// Length of the capsule of the applications along the edge, as the row of the layout draws it
    /// at `now`: padding, border, items magnified by their wave, modules, the separator, the gaps
    /// and the slots of the icons that are leaving (their room, which closes up). The material
    /// follows it, so that the glass stays under the icons instead of narrowing to the state shown
    /// while the row still holds the icon that deflates away.
    fn capsule_width(&self, theme: &Theme, now: Instant) -> f32 {
        // The children the row holds, a Module that opens or closes its place counting for the
        // share of it that it has.
        let module_weight: f32 = [Group::Before, Group::After]
            .into_iter()
            .map(|group| {
                let shown = self
                    .group_modules(group)
                    .iter()
                    .enumerate()
                    .filter(|(_, module)| self.module_shown(module))
                    .map(|(index, _)| self.room(group, index));
                let leaving = self
                    .ghosts_of(group)
                    .filter(|ghost| self.module_shown(&ghost.module))
                    .map(|ghost| ghost.room);
                shown.chain(leaving).sum::<f32>()
            })
            .sum();
        let separator_count = usize::from(self.separator_at().is_some());
        let children = self.rooms_before(self.apps.len()) + separator_count as f32 + module_weight;
        let item_width: f32 = self
            .apps
            .iter()
            .enumerate()
            .map(|(index, app)| {
                (theme.size() * app.wave.value(now) + 2. * theme.margin) * self.app_room(index)
            })
            .sum();
        let modules_width: f32 = self
            .modules
            .0
            .iter()
            .chain(&self.modules.1)
            .enumerate()
            .map(|(slot, module)| self.module_width_at(slot, module, now))
            .sum::<f32>()
            + [Group::Before, Group::After]
                .into_iter()
                .flat_map(|group| self.ghosts_of(group))
                .map(|ghost| ghost.room * self.module_body(&ghost.module))
                .sum::<f32>();
        let [_, border_end, _, border_start] = self.border_sides(theme);
        let leaving: f32 = self
            .ghosts
            .iter()
            .map(|ghost| ghost_length(theme, ghost, now, true))
            .sum::<f32>()
            + self
                .pin_ghosts
                .iter()
                .map(|ghost| pin_length(theme, ghost, true))
                .sum::<f32>();
        theme.pad[1]
            + theme.pad[3]
            + border_start
            + border_end
            + item_width
            + modules_width
            + leaving
            + separator_count as f32 * theme.separator.width
            + (children - 1.).max(0.) * theme.gap
    }

    /// The length the layout is given for the capsule of the applications, `None` where its zone
    /// decides it (the full-width frame). It is the length of [`Dock::capsule_width`], the one the
    /// glass follows, rather than a length Taffy measures from the content: the slot of a ghost
    /// has a negative margin (it cancels the gap before it), and when Taffy measures a row for its
    /// max-content size it multiplies that margin by the size of the item as long as the item cannot
    /// shrink, so the capsule collapsed to its padding for as long as an icon was leaving and
    /// the icons stood half a row too far.
    fn applications_length(&self, theme: &Theme, now: Instant) -> Option<f32> {
        (theme.extent != loof_style::DockExtent::Fill).then(|| self.capsule_width(theme, now))
    }

    /// Is the glass of the capsules drawn over their content? On every Custom Glass
    /// that stays what it is (the cross-fade of two materials keeps the capsule's own colour) and
    /// whose content takes some of the lens: see [`crate::content_bridge::glass_over`].
    fn glass_over(&self, theme: &Theme) -> bool {
        #[cfg(test)]
        if self.over_forced {
            return true;
        }
        crate::content_bridge::glass_over(
            theme.material,
            self.fading.is_none(),
            theme.content_depth,
        )
    }

    /// New typed style: appearance, drag and wave. Images are redone if the icon size or their
    /// maximum magnification change.
    fn sync_material(&mut self, window: &Window, theme: &Theme, now: Instant, hide: f32) {
        let _span = crate::frame_trace::span("· material dock");
        // Material turned off, capture included, as long as nothing shows it: Dock fully retracted
        // (auto-hide) or covered by a full-screen application. It starts again as soon as
        // the Dock begins to reappear.
        let retracted = self.slide.value(now) >= 1.;
        // A cross-fade applies its material from its start.
        let material = self.fading.map_or(theme.material, |fade| fade.applied());
        if material == loof_style::Material::Off || retracted || self.covered {
            if let Some(surface) = &mut self.material_surface {
                let _ = surface.hide();
            }
            return;
        }
        let Some(hwnd) = crate::native::hwnd_of(window) else {
            return;
        };
        let capsule_width = self.capsule_width(theme, now);
        let capsule_height = self.app_capsule_across(theme);
        let size = window.viewport_size();
        let edge = self.options.edge;
        // Window extent along the edge, then away from it.
        let (width, height) = if edge.lateral() {
            (f32::from(size.height), f32::from(size.width))
        } else {
            (f32::from(size.width), f32::from(size.height))
        };
        let scale = window.scale_factor();
        // Full-width frame: a single glass, from one screen edge (minus the gap) to the other; the
        // capsules of the other zones then have no frame of their own.
        let filled = theme.extent == loof_style::DockExtent::Fill;
        let capsule_width = if filled {
            (width - 2. * theme.edge_margin).max(0.)
        } else {
            capsule_width
        };
        // The corners as the window shows them, turned with the edge like the padding.
        let corners = dock_theme::rotated_corners(edge, theme.frame_radius);
        let shape = |zone: usize, capsule_width: f32, capsule_height: f32| {
            let left =
                dock_hill::capsule_left(zone, filled, theme.edge_margin, width, capsule_width);
            let top = if edge.near() {
                theme.edge_margin - hide
            } else {
                height - theme.edge_margin - capsule_height + hide
            };
            let (left, top, capsule_width, capsule_height) = if edge.lateral() {
                (top, left, capsule_height, capsule_width)
            } else {
                (left, top, capsule_width, capsule_height)
            };
            crate::material_geometry::GlassGeometry {
                left: left * scale,
                top: top * scale,
                right: (left + capsule_width) * scale,
                bottom: (top + capsule_height) * scale,
                radius_top_left: corners[0] * scale,
                radius_top_right: corners[1] * scale,
                radius_bottom_right: corners[2] * scale,
                radius_bottom_left: corners[3] * scale,
            }
        };
        let mut regions = Vec::with_capacity(3);
        if filled || !self.bare() {
            regions.push(shape(self.app_zone, capsule_width, capsule_height));
        }
        for (zone, modules) in self.sides.iter().enumerate() {
            if !filled && zone != self.app_zone && self.any_module_shown(modules) {
                let (side_width, side_height) = self.side_capsule(zone, modules);
                regions.push(shape(zone, side_width, side_height));
            }
        }
        if self.material_surface.is_none() {
            match crate::materials::Surface::new(hwnd) {
                Ok(surface) => self.material_surface = Some(surface),
                Err(error) => {
                    eprintln!("[loof-gpui-host] Dock material unavailable ({error})");
                    return;
                }
            }
        }
        // Cloaked with the window, faded with the plate of the entrance; set before the
        // material is placed, so that it never shows ahead of the capsules.
        let (cloaked, plate) = (self.entrance.cloaked, self.entering.0.plate(now));
        let (glass, blur_radius) = (self.glass_at(now), self.theme.blur_radius);
        // Glass over the content: the capsule's colour is the tint the shader lays under the
        // icons, so GPUI stops painting it.
        let over = self.glass_over(theme).then(|| {
            let tint = theme.background;
            crate::material_surface::GlassOver {
                tint: [tint.r, tint.g, tint.b, tint.a],
                content_lens: theme.content_depth,
                content_tone: theme.content_tone,
                content_on_top: false,
            }
        });
        // The hill of the outline, sampled here with the geometry of the same frame: only
        // when the first region is the applications capsule.
        let apps_first =
            !filled && !self.bare() && regions.first().is_some_and(|region| region.is_valid());
        let hill = self
            .hill
            .as_mut()
            .filter(|_| apps_first)
            .and_then(|state| state.for_glass(edge, scale));
        if let Some(surface) = &mut self.material_surface {
            surface.set_cloaked(cloaked);
            surface.set_opacity(plate.opacity);
            surface.set_over(over);
            surface.set_hill(hill);
        }
        if let Some(surface) = &mut self.material_surface
            && let Err(error) = surface.set_regions_fading(
                self.fading,
                material,
                blur_radius,
                theme.veil,
                glass,
                scale,
                &regions,
            )
        {
            eprintln!("[loof-gpui-host] Dock material not synchronized ({error})");
        }
    }

    /// The material cross-fade of `now` (see the Bar's): `None` at rest, for a pair that flips, and
    /// once the colour channel is done.
    fn material_fade(&self, now: Instant) -> Option<crate::material_fade::MaterialFade> {
        if !self.styling {
            return None;
        }
        crate::material_fade::MaterialFade::between(
            crate::materials::available(self.style.from().material),
            crate::materials::available(self.style.target().material),
            self.style.color_progress(now),
        )
    }

    /// The glass settings of `now`: blended from the Glass displayed to the target.
    fn glass_at(&self, now: Instant) -> crate::material_surface::GlassProbeSettings {
        if self.styling {
            self.glass_from
                .blended(self.glass, self.style.color_progress(now))
        } else {
            self.glass
        }
    }

    /// New typed style. It blends from the displayed Theme unless it is `immediate`: a live
    /// edit, the first style, reduced motion, or the shell coming in.
    pub fn set_style(
        &mut self,
        style: &loof_style::Style,
        immediate: bool,
        cx: &mut Context<Self>,
    ) {
        if self.restyle(style, immediate, Instant::now()) {
            self.reload_images(cx);
        }
    }

    /// The Theme the Dock is heading to: the displayed one at rest.
    fn target(&self) -> &Theme {
        if self.styling {
            self.style.target()
        } else {
            &self.theme
        }
    }

    /// Brings `theme` to what `style` shows at `now`; whether the change is still blending. One
    /// last refresh lands exactly on the target.
    fn refresh_style(&mut self, now: Instant) -> bool {
        if !self.styling {
            return false;
        }
        self.theme = self.style.value(now);
        self.styling = self.style.running(now);
        self.styling
    }

    /// The shell's entrance or exit owns the pose: a style change lands at once.
    fn entrance_holds(&self, now: Instant) -> bool {
        self.entrance.cloaked
            || self
                .entrance
                .play(self.entrance_order().count, crate::entrance::DOCK_TRAVEL)
                .running(now)
    }

    /// Everything a style changes. What is derived from it other than the Theme follows the target
    /// at once; the Theme itself blends. Returns whether the images must be redone.
    fn restyle(&mut self, style: &loof_style::Style, immediate: bool, now: Instant) -> bool {
        // A value of the Dock Carve has selected changed: its mark answers.
        crate::carve_focus::answer(self.surface.as_str());
        let theme = Theme::from_style(style);
        let previous = self.target().clone();
        // The glass the change starts from is the one displayed now.
        self.glass_from = self.glass_at(now);
        self.glass = crate::materials::dock_glass_from_style(style);
        // The wind of Windy, where the Effect applies to this Dock.
        self.glass.wind = crate::materials::wind_from_style(style);
        // The rain of Rainy and the flashes of Lightning, where they apply to this Dock.
        self.glass.weather = crate::materials::weather_from_style(style);
        let organic = dock_theme::organic(style);
        let magnification = dock_theme::magnification(style);
        let liquid = dock_theme::liquid(style);
        let icon_filter = application_icon_filter(style, &theme);
        let app_response = dock_theme::app_response(style);
        let reduced_motion = crate::materials::reduced_motion();
        // The silhouettes of the icons are blurred for the halo of a Glow only, or of the steady
        // halo that stands for any other animation when nothing may move.
        let attention_glow =
            app_response.and_then(|effect| effect.glow(theme.ring_room(), reduced_motion));
        self.unpin_effect = dock_theme::unpin(style);
        self.app_response = app_response;
        // An `Inverted` icon is redrawn for its ground: a Theme that changes what the tiles lie on
        // rebuilds them, though nothing else about the treatment moved.
        let regrounded = tile_ground(&theme) != tile_ground(&previous) && self.inverts_an_icon();
        let resample = theme.icon != previous.icon
            || self.lift() != organic.pickup_scale.max(magnification.scale)
            || icon_filter != self.icon_filter
            || regrounded
            || attention_glow != self.attention_glow;
        self.icon_filter = icon_filter;
        self.attention_glow = attention_glow;
        // The cells of the tray have no tile: their icons lie on the capsule itself. The
        // Tray has its own treatment, which follows the Dock's until it is set apart.
        self.tray.set_filter(tray_icon_filter(style, &theme));
        let instant = immediate || reduced_motion || self.entrance_holds(now);
        self.style.retarget(theme, now, instant);
        self.theme = self.style.value(now);
        self.styling = self.style.running(now);
        self.organic = organic;
        self.magnification = magnification;
        self.apply_liquid(liquid);
        self.apply_hill(magnification);
        self.reduced_motion = reduced_motion;
        // What was answering stops with the Effect, or with the animations of Windows.
        if self.app_response.is_none() || self.reduced_motion {
            self.launches.clear();
            self.focus_answers.clear();
            self.close_answers.clear();
            self.ghosts.clear();
            self.leaving.clear();
        }
        if trace::on() {
            self.trace_context("style");
        }
        resample
    }

    /// Does an application of the Dock, or of one of its groups, have its icon inverted?
    fn inverts_an_icon(&self) -> bool {
        self.apps.iter().any(|app| {
            app.entry.contrast == IconContrast::Inverted
                || app
                    .entry
                    .items
                    .iter()
                    .any(|item| item.contrast == IconContrast::Inverted)
        })
    }

    /// Maximum magnification of an icon: pickup or wave.
    fn lift(&self) -> f32 {
        self.organic
            .pickup_scale
            .max(self.magnification.scale)
            .max(1.)
    }

    /// Redoes the images at the current size in the background: the old ones stay displayed (scaled
    /// by the renderer) until the computation ends; only the last requested computation is kept.
    fn reload_images(&mut self, cx: &mut Context<Self>) {
        self.loaded.clear();
        // Tile icons are a handful of small images: rebuilt in place.
        self.minis.clear();
        for index in 0..self.apps.len() {
            let entry = self.apps[index].entry.clone();
            self.apps[index].tile = self.tile_images(&entry);
        }
        self.generation += 1;
        let generation = self.generation;
        let (icon, lift, scale, attention) = (
            self.target().icon,
            self.lift(),
            self.scale,
            self.attention_glow,
        );
        let look = self.icon_look();
        let mut icons: Vec<IconKey> = self
            .apps
            .iter()
            .filter_map(|app| app.entry.icon_key())
            .collect();
        icons.sort();
        icons.dedup();
        let jobs: Vec<(IconKey, PathBuf, Option<IconFilter>)> = icons
            .into_iter()
            .filter_map(|key| {
                icon_file(&self.icons, &key.0).map(|path| {
                    let filter = look.filter_for(key.1);
                    (key, path, filter)
                })
            })
            .collect();
        cx.spawn(async move |dock, cx| {
            let built = cx
                .background_executor()
                .spawn(async move {
                    jobs.into_iter()
                        .filter_map(|(key, path, filter)| {
                            build_images(&path, icon, lift, scale, filter, attention)
                                .map(|images| (key, images))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = dock.update(cx, |dock, cx| {
                if dock.generation != generation {
                    return;
                }
                for (key, images) in built {
                    dock.loaded.entry(key).or_insert(Some(Rc::new(images)));
                }
                for app in &mut dock.apps {
                    if let Some(images) = app
                        .entry
                        .icon_key()
                        .and_then(|key| dock.loaded.get(&key).cloned().flatten())
                    {
                        app.images = Some(images);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// New set of applications asking for attention.
    pub fn set_attention(&mut self, apps: Vec<String>) {
        if crate::frame_trace::FrameTrace::enabled() {
            eprintln!("[loof-gpui-host] dock {}: attention {apps:?}", self.surface);
        }
        // Each icon tells attention from the moment its application asked, and keeps going from
        // there while the others come and go.
        let now = Instant::now();
        let mut asking: HashMap<String, Instant> = HashMap::new();
        for app in apps {
            let since = self.attention.get(&app).copied().unwrap_or(now);
            asking.insert(app, since);
        }
        self.attention = asking;
        // Nobody asks any more: the wake-up planned for the next beat is not needed.
        if self.attention.is_empty() {
            self.attention_wake = None;
        }
    }

    /// Thumbnails of the windows of the hovered item, after the delay of the first hover; leaving
    /// lets the fan's grace period play out.
    fn hovered(&mut self, index: usize, hovered: bool, window: &Window, cx: &mut Context<Self>) {
        self.hover += 1;
        if hovered {
            self.over_item = Some(index);
        } else if self.over_item == Some(index) {
            self.over_item = None;
        }
        cx.notify();
        // A group tile, a file and a folder have a tooltip, not previews.
        let (windows, title, key) = self
            .apps
            .get(index)
            .filter(|app| app.entry.is_application())
            .map(|app| {
                (
                    app.entry.windows.clone(),
                    app.entry.label.clone(),
                    app.entry.key.clone(),
                )
            })
            .unwrap_or_default();
        if !hovered
            || crate::pick::active()
            || !self.options.preview
            || windows.is_empty()
            || self.drag.is_some()
            || self.press.is_some()
        {
            crate::preview::schedule_hide();
            return;
        }
        // Anchoring of `anchorGeom`: center of the hovered icon along the edge, read from the
        // painted layout (wave and neighbors included), and inner edge of the enlarged icon (the
        // capsule sits against the window edge), like the `getBoundingClientRect` of the
        // transformed `.ic`.
        let scale = window.scale_factor();
        let bounds = window.bounds();
        let side = self.options.edge;
        let start = along_of(side, bounds.origin);
        let layout = self.options.preview_layout;
        let thumbnails = self.options.preview_thumbnails;
        let look = self.theme.previews;
        let inset = self.theme.edge_inset(side == Edge::Top);
        let size = self.theme.size();
        // Screen edge of the items, on the axis that runs away from it.
        let edge = match side {
            Edge::Top => f32::from(bounds.origin.y) + inset,
            Edge::Bottom => f32::from(bounds.origin.y + bounds.size.height) - inset,
            Edge::Left => f32::from(bounds.origin.x) + inset,
            Edge::Right => f32::from(bounds.origin.x + bounds.size.width) - inset,
        };
        let generation = self.hover;
        let surface = self.surface.to_string();
        let icon = self.image_of(&key, false);
        // Previews already open: they follow the icon as soon as its wave has settled.
        let delay = if crate::preview::is_shown() {
            std::time::Duration::from_secs_f32(self.magnification.duration_ms / 1000.)
        } else {
            crate::preview::DELAY
        };
        cx.spawn(async move |dock, cx| {
            gpui::Timer::after(delay).await;
            let current = dock
                .update(cx, |dock, _| {
                    (dock.hover == generation && dock.drag.is_none() && crate::preview::may_show())
                        .then(|| {
                            let center = dock.slot_centers.borrow().get(index).copied();
                            (dock.wave_target(index), center)
                        })
                })
                .ok()
                .flatten();
            if let Some((wave, Some(center))) = current {
                let reach = size * wave;
                let icon_edge = if side.near() {
                    edge + reach
                } else {
                    edge - reach
                };
                let request = crate::preview::Request {
                    surface,
                    title,
                    icon,
                    windows,
                    anchor: crate::preview::Anchor {
                        along: ((start + center) * scale).round() as i32,
                        icon_edge: (icon_edge * scale).round() as i32,
                        edge: side,
                    },
                    layout,
                    thumbnails,
                    look,
                };
                let _ = cx.update(|cx| crate::preview::show(cx, request));
            }
        })
        .detach();
    }

    /// What the previews of the contrast menu of a tile of this Dock are drawn for.
    pub(crate) fn preview_ground(&self) -> PreviewGround {
        PreviewGround {
            filter: self.icon_filter,
            ground: tile_ground(&self.theme),
        }
    }

    /// The directory of the icon cache this Dock reads.
    pub(crate) fn icons_dir(&self) -> &Path {
        &self.icons
    }

    /// What the images of this Dock's icons depend on.
    pub(crate) fn icon_look(&self) -> IconLook {
        IconLook {
            icons: self.icons.clone(),
            icon: self.target().icon,
            lift: self.lift(),
            scale: self.scale,
            filter: self.icon_filter,
            ground: tile_ground(self.target()),
            attention: self.attention_glow,
        }
    }

    fn images(&mut self, icon: &IconKey) -> Option<Rc<Images>> {
        if let Some(images) = self.loaded.get(icon) {
            return images.clone();
        }
        // Built in the background for a state, or by another Dock that draws it the same.
        let look = self.icon_look();
        let images = look
            .built(icon)
            .or_else(|| {
                look.build(std::slice::from_ref(icon));
                look.built(icon)
            })
            .map(Rc::new);
        // An icon not yet extracted will be retried at the next published state.
        if images.is_some() {
            self.loaded.insert(icon.clone(), images.clone());
        }
        images
    }

    /// An icon of a group tile, at the size of a cell at rest and enlarged for the wave. Like
    /// `images`, an icon not extracted yet is tried again at the next state. Each application of
    /// the group keeps the contrast chosen for it.
    fn mini(&mut self, icon: &IconKey) -> Option<Rc<crate::dock_group::Mini>> {
        if let Some(mini) = self.minis.get(icon) {
            return mini.clone();
        }
        let side = |factor: f32| {
            let logical = crate::dock_group::TileGrid::new(self.target().icon).image();
            (logical * self.scale * factor).round().max(1.) as u32
        };
        let filter = self.icon_look().filter_for(icon.1);
        let filter = filter.as_ref();
        let mini = load_icon(&self.icons, &icon.0, side(1.), filter)
            .zip(load_icon(&self.icons, &icon.0, side(self.lift()), filter))
            .map(|(rest, lifted)| Rc::new(crate::dock_group::Mini { rest, lifted }));
        if mini.is_some() {
            self.minis.insert(icon.clone(), mini.clone());
        }
        mini
    }

    /// The icons a group tile shows, one per slot of `tile_slots`; none for an application.
    fn tile_images(&mut self, entry: &Entry) -> Vec<Option<Rc<crate::dock_group::Mini>>> {
        if !entry.is_group() {
            return Vec::new();
        }
        crate::dock_group::tile_slots(entry)
            .into_iter()
            .map(|slot| {
                slot.icon
                    .map(|url| (url, slot.contrast))
                    .and_then(|icon| self.mini(&icon))
            })
            .collect()
    }

    /// The scale of the window the Dock is created in: its first icons are built at it.
    pub fn start_at_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0. {
            self.scale = scale;
        }
    }

    /// The screen changed scale: all the images are redone at the new physical size.
    fn rescale(&mut self, scale: f32, cx: &mut Context<Self>) {
        if scale == self.scale || !scale.is_finite() || scale <= 0. {
            return;
        }
        self.scale = scale;
        self.reload_images(cx);
    }

    /// New state published by the core. During a gesture, it waits for the drop; an icon carried
    /// into a group, whether it lands there.
    pub fn sync(&mut self, entries: Vec<Entry>) {
        self.sync_at(entries, Instant::now());
    }

    /// [`Dock::sync`] for a state received at `now`.
    fn sync_at(&mut self, entries: Vec<Entry>, now: Instant) {
        let held = self.drag.is_some() || self.press.is_some() || self.carry.is_some();
        if gesture_trace::on() {
            let keys: Vec<String> = entries
                .iter()
                .map(|entry| format!("{}{}", entry.key, if entry.pinned { "*" } else { "" }))
                .collect();
            gesture_trace::line(format_args!("sync held={held} keys={keys:?}"));
        }
        if trace::on() {
            self.trace_state(&entries, held);
        }
        if held {
            self.pending = Some(entries);
            return;
        }
        match self.arrival.take().filter(|arrival| arrival.waits(now)) {
            Some(arrival) => self.land(arrival, entries, now),
            None => self.show(entries, now),
        }
    }

    /// A state of the core while dropped paths wait for it. The item it brings is carried
    /// from where they were let go: into its slot by the reorder spring, the others making room
    /// from where they were; into a group, into the free cell of its tile, the state waiting for
    /// the icon to land. A state without it (not handled yet, or refused) leaves the drop waiting.
    fn land(&mut self, arrival: crate::dock_drop::Arrival, entries: Vec<Entry>, now: Instant) {
        if let Some(onto) = arrival.onto.as_deref() {
            let newcomer = entries
                .iter()
                .find(|entry| entry.key == onto)
                .and_then(|group| {
                    let key = arrival.newcomer(group.items.iter().map(|item| item.key.as_str()))?;
                    group.items.iter().find(|item| item.key == key)
                });
            let Some(item) = newcomer else {
                self.arrival = Some(arrival);
                self.show_with(entries, now, false);
                return;
            };
            let images = item.icon_key().and_then(|icon| self.images(&icon));
            match images.and_then(|images| self.carry_into(onto, images, arrival.along)) {
                Some(carry) => {
                    self.carry = Some(carry);
                    self.pending = Some(entries);
                }
                None => self.show_with(entries, now, false),
            }
            return;
        }
        let before = self.rest_layout();
        self.show_with(entries, now, false);
        let pinned = self
            .apps
            .iter()
            .filter(|app| app.entry.pinned)
            .map(|app| app.entry.key.as_str());
        let index = arrival
            .newcomer(pinned)
            .and_then(|key| self.apps.iter().position(|app| app.entry.key == key));
        match index {
            Some(index) => self.carry_to_slot(index, arrival.along, &before),
            None => self.arrival = Some(arrival),
        }
    }

    /// Centre of every item at rest along the edge, in the window, by key, and the separator's.
    fn rest_layout(&self) -> (Vec<(String, f32)>, Option<f32>) {
        let left = self.content_left();
        let (centers, separator) = self.place(self.apps.len(), self.separator_at());
        let items = self
            .apps
            .iter()
            .zip(centers)
            .map(|(app, center)| (app.entry.key.clone(), left + center))
            .collect();
        (items, separator.map(|separator| left + separator))
    }

    /// The new item `index` lands like a reordered item released where the paths were let go,
    /// `along` the edge: the spring of the reorder brings it into its slot, which the others open
    /// as they return from where they were (`before`, see [`Dock::rest_layout`]).
    fn carry_to_slot(
        &mut self,
        index: usize,
        along: f32,
        before: &(Vec<(String, f32)>, Option<f32>),
    ) {
        let after = self.rest_layout();
        for (at, opening) in crate::dock_drop::openings(&before.0, &after.0)
            .into_iter()
            .enumerate()
        {
            if at != index {
                self.shifts[at] = Transition::at_rest(opening);
            }
        }
        if let (Some(was), Some(now)) = (before.1, after.1) {
            self.separator_shift = Transition::at_rest(was - now);
        }
        let mut drag = Drag::released(index, along - after.0[index].1, 0.);
        // It stays in its block: the drop neither pins nor unpins it.
        drag.block = Some(self.apps[index].entry.pinned);
        self.drag = Some(drag);
    }

    /// The icon of a drop into group `onto`, carried from where the paths were let go, `along`
    /// the edge, into the free cell of its tile. That cell opens while it comes, as for an icon
    /// dragged onto the group, the container keeping its size.
    fn carry_into(&mut self, onto: &str, images: Rc<Images>, along: f32) -> Option<Carry> {
        let tile = self.apps.iter().position(|app| app.entry.key == onto)?;
        let center = self.window_centers().get(tile).copied()?;
        let grid = crate::dock_group::TileGrid::new(self.theme.icon);
        let cell = crate::dock_group::free_cell(&self.apps[tile].entry, &grid);
        // The cell opens (see `sync_merge`), the container settled at its size.
        self.settle = Transition::at_rest(1.);
        Some(Carry {
            drag: Drag::released(tile, along - center, 0.),
            tile: onto.to_owned(),
            cell,
            images,
            pose: None,
        })
    }

    /// Steps the icon carried into a group: the spring aims at the free cell as the tile is drawn
    /// now. Once it has landed, the state that shows it in the group is shown. Returns whether it
    /// is still on its way.
    fn advance_carry(&mut self, now: Instant) -> bool {
        let (stride, size, icon, edge) = (
            self.theme.stride(),
            self.theme.size(),
            self.theme.icon,
            self.options.edge,
        );
        let tile = self.carry_tile();
        let Some(carry) = &mut self.carry else {
            return false;
        };
        // Its group gone (removed from a menu meanwhile), nothing is left to aim at.
        let settled = match tile {
            Some(tile) => {
                let ((cell, side), wave) = (carry.cell, self.apps[tile].wave.value(now));
                let (along, toward, scale) =
                    crate::dock_drop::cell_target(edge, cell, side, icon, size, wave);
                carry.drag.release_to(along);
                let (pose, settled) = carry.drag.step(&self.organic, stride, &[]);
                let lift = carry.drag.lift(&self.organic, stride);
                carry.pose = Some(crate::dock_drop::into_cell(pose, lift, toward, scale));
                settled
            }
            None => true,
        };
        if !settled {
            return true;
        }
        self.carry = None;
        if self.drag.is_none() {
            self.reset_group();
        }
        if let Some(entries) = self.pending.take() {
            self.sync(entries);
        }
        true
    }

    /// The tile of the group an icon is carried into.
    fn carry_tile(&self) -> Option<usize> {
        let carry = self.carry.as_ref()?;
        self.apps.iter().position(|app| app.entry.key == carry.tile)
    }

    /// The icon carried into a group, over the Dock, where its pose puts it now.
    fn carried(&self) -> Option<gpui::AnyElement> {
        let tile = self.carry_tile()?;
        let carry = self.carry.as_ref()?;
        let pose = carry.pose?;
        let along = self.slot_centers.borrow().get(tile).copied()? + pose.dx;
        let capsule = (*self.capsule.borrow())?;
        let center = icon_center(self.options.edge, capsule.center(), along, pose.dy);
        let image = if pose.scale > 1. {
            carry.images.lifted.clone()
        } else {
            carry.images.rest.clone()
        };
        crate::dock_unpin::picture(
            &Some(image),
            self.theme.icon,
            f32::from(center.x),
            f32::from(center.y),
            pose.scale,
            pose.tilt_deg,
            1.,
        )
    }

    /// Shows a state of the core received at `now`.
    fn show(&mut self, entries: Vec<Entry>, now: Instant) {
        self.show_with(entries, now, true);
    }

    /// [`Dock::show`]; `pins_open`: an icon that comes or goes with no window opens or closes its
    /// place. A drop of paths, which carries its icon into its slot, does not.
    fn show_with(&mut self, mut entries: Vec<Entry>, now: Instant, pins_open: bool) {
        let traced: Option<Vec<String>> =
            trace::on().then(|| self.apps.iter().map(|app| app.entry.key.clone()).collect());
        // The windows alive in this state, before it is narrowed to what the Dock lists: one of the
        // icons shown that has none of its windows left lost them to a close.
        let alive: Option<std::collections::HashSet<loof_ipc::dock::WindowId>> =
            self.watches_closures().then(|| {
                entries
                    .iter()
                    .flat_map(|entry| entry.windows.iter().copied())
                    .collect()
            });
        if !self.listed {
            self.unlisted = std::mem::take(&mut entries);
        }
        let show = self.applications.show;
        if show == Show::All {
            self.received.clear();
        } else {
            self.received = entries.clone();
            entries.retain(|entry| show.lists(entry));
        }
        self.arrange(&mut entries);
        let closures = alive.map(|alive| {
            let before: Vec<&Entry> = self.apps.iter().map(|app| &app.entry).collect();
            crate::dock_response::closures(&before, &alive, &entries)
        });
        let populated = std::mem::replace(&mut self.populated, true);
        let arrivals = (populated && self.tracks_arrivals()).then(|| {
            let before: Vec<&Entry> = self.apps.iter().map(|app| &app.entry).collect();
            crate::dock_response::arrivals(&before, &entries)
        });
        let (intensity, tempo, way_out) = self
            .app_response
            .map_or((1., 1., loof_style::CloseAnimation::Deflate), |effect| {
                (effect.intensity, effect.tempo(), effect.close)
            });
        let leaving: Vec<Ghost> = closures
            .iter()
            .flatten()
            .filter_map(|closure| match closure {
                crate::dock_response::Closure::Leaves { key, index, at } => {
                    let app = self.apps.get(*index)?;
                    let mut leave = crate::dock_response::Leave::new(
                        app.entry.clone(),
                        *at,
                        way_out,
                        intensity,
                        tempo,
                        now,
                    );
                    // Still starting: its window may come back at once (held, drawn as it was), or
                    // another icon already stands for it (its room closes up, unseen).
                    if self.starting(key, now) {
                        leave = if self.handed_over(key, now) {
                            leave.handed_over()
                        } else {
                            leave.held_for(crate::dock_response::HOLD_MS)
                        };
                    }
                    Some(Ghost {
                        next: None,
                        leave,
                        images: app.images.clone(),
                        from: *index,
                        wave: app.wave.value(now),
                    })
                }
                crate::dock_response::Closure::Stays { .. } => None,
            })
            .collect();
        let boundary = self.separator_at();
        // The wave of each application survives a new state, like `reapplyWaveInstantly`.
        let waves: HashMap<String, Transition> = self
            .apps
            .iter()
            .map(|app| (app.entry.key.clone(), app.wave))
            .collect();
        // During a resampling, an icon already displayed keeps its image: the background
        // computation will replace it, without redoing the work on the UI thread.
        let shown: HashMap<IconKey, Rc<Images>> = self
            .apps
            .iter()
            .filter_map(|app| Some((app.entry.icon_key()?, app.images.clone()?)))
            .collect();
        // The item under the pointer, by key: its index in the new list, or nothing when it left.
        // The pointer sends no hover event for an element that is gone, so the index would
        // otherwise name another item (or none) for as long as the pointer stays still, and the
        // wave would go on following a pointer that is over nothing.
        let hovered = self
            .over_item
            .and_then(|index| self.apps.get(index))
            .map(|app| app.entry.key.clone());
        // An application icon that comes or goes with no window opening or closing (a pin or an
        // unpin) opens or closes its place. A window that opens or closes belongs to the
        // launch and close cycle above, which keeps its own durations and its own pose: the
        // icon of an application with a window, or the one of a starting application, is never
        // given this one.
        let moves = pins_open
            && populated
            && self.listed
            && !self.reduced_motion
            && !self.entrance_holds(now);
        let names = |entries: &[&Entry]| -> std::collections::HashSet<String> {
            entries.iter().map(|entry| entry.key.clone()).collect()
        };
        let grouped = |entries: &[&Entry]| -> std::collections::HashSet<String> {
            entries
                .iter()
                .flat_map(|entry| entry.items.iter().map(|item| item.key.clone()))
                .collect()
        };
        let (before, after): (Vec<&Entry>, Vec<&Entry>) = (
            self.apps.iter().map(|app| &app.entry).collect(),
            entries.iter().collect(),
        );
        let (old_keys, new_keys) = (names(&before), names(&after));
        let (old_groups, new_groups) = (grouped(&before), grouped(&after));
        let mut coming: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut departures: Vec<PinGhost> = Vec::new();
        if moves {
            coming = after
                .iter()
                .filter(|entry| {
                    entry.is_application()
                        && entry.windows.is_empty()
                        // A list that was empty is a whole state coming back, not a pin.
                        && !old_keys.is_empty()
                        && !old_keys.contains(&entry.key)
                        && !old_groups.contains(&entry.key)
                        && !self.starting(&entry.key, now)
                })
                .map(|entry| entry.key.clone())
                .collect();
            // The icon unpinned by a drag out of the Dock vanishes where it was drawn instead.
            if self.vanish.is_none() {
                for (index, app) in self.apps.iter().enumerate() {
                    let entry = &app.entry;
                    if !entry.is_application()
                        || !entry.windows.is_empty()
                        || new_keys.contains(&entry.key)
                        || new_groups.contains(&entry.key)
                        || self.starting(&entry.key, now)
                    {
                        continue;
                    }
                    let remains = |other: &DockApp| new_keys.contains(&other.entry.key);
                    let mut presence = app.presence;
                    presence.retarget(false, now);
                    departures.push(PinGhost {
                        entry: entry.clone(),
                        images: app.images.clone(),
                        at: self.apps[..index]
                            .iter()
                            .filter(|other| remains(other))
                            .count(),
                        next: self.apps[index + 1..]
                            .iter()
                            .find(|other| remains(other))
                            .map(|other| other.entry.key.clone()),
                        wave: app.wave.value(now),
                        room: presence.levels(now).room,
                        presence,
                    });
                }
            }
        }
        // An icon pinned again while it closes is one icon: it opens from where it was.
        let mut revived: HashMap<String, Presence> = HashMap::new();
        if moves {
            let (back, still): (Vec<PinGhost>, Vec<PinGhost>) =
                std::mem::take(&mut self.pin_ghosts)
                    .into_iter()
                    .partition(|ghost| new_keys.contains(&ghost.entry.key));
            self.pin_ghosts = still;
            revived = back
                .into_iter()
                .map(|ghost| (ghost.entry.key, ghost.presence))
                .collect();
        } else {
            self.pin_ghosts.clear();
        }
        let presences: HashMap<String, Presence> = self
            .apps
            .iter()
            .map(|app| (app.entry.key.clone(), app.presence))
            .collect();
        self.apps = entries
            .into_iter()
            .map(|entry| {
                let presence = match revived.remove(&entry.key) {
                    Some(mut presence) => {
                        presence.retarget(true, now);
                        presence
                    }
                    None if coming.contains(&entry.key) => Presence::entering(now),
                    None => presences
                        .get(&entry.key)
                        .copied()
                        .unwrap_or(Presence::at_rest(true)),
                };
                let images = entry.icon_key().and_then(|icon| {
                    match (self.loaded.contains_key(&icon), shown.get(&icon)) {
                        (false, Some(images)) => Some(images.clone()),
                        _ => self.images(&icon),
                    }
                });
                let wave = waves
                    .get(&entry.key)
                    .copied()
                    .unwrap_or(Transition::at_rest(1.));
                let tile = self.tile_images(&entry);
                DockApp {
                    entry,
                    images,
                    tile,
                    wave,
                    presence,
                }
            })
            .collect();
        self.pin_ghosts.append(&mut departures);
        self.shifts = vec![Transition::at_rest(0.); self.apps.len()];
        if !self.lit.is_empty() {
            self.settle_lit(Instant::now());
        }
        if self.over_item.is_some() {
            self.over_item =
                hovered.and_then(|key| self.apps.iter().position(|app| app.entry.key == key));
        }
        // An icon that comes back while it deflates away is one icon, not two: its slot and its
        // ghost would both be in the row (an application whose state flaps while it starts).
        if !self.ghosts.is_empty() {
            let apps = &self.apps;
            self.ghosts.retain(|ghost| {
                !apps
                    .iter()
                    .any(|app| app.entry.key == ghost.leave.entry.key)
            });
        }
        if let Some(arrivals) = arrivals {
            // An icon that arrives while another one is held takes its place: a starter handing
            // over to the application proper, under another key, is one icon changing, not one
            // leaving and one coming.
            if arrivals.iter().any(|arrived| arrived.icon) {
                self.ghosts.retain(|ghost| !ghost.leave.waiting(now));
            }
            let keys: Vec<String> = arrivals.into_iter().map(|arrived| arrived.key).collect();
            for key in &keys {
                self.arrived.insert(key.clone(), now);
            }
            self.arrived
                .retain(|_, at| Self::within(*at, now, 2. * crate::dock_response::HANDOVER_MS));
            // The icon of an application the core told us was starting is here: it plays its cycle.
            self.begin_expected(&keys, now);
        } else {
            self.arrived.clear();
            self.expected.prune(now);
        }
        // The ghosts under way keep their place among the items that remain.
        self.refresh_leaving(now);
        if let Some(closures) = closures.filter(|closures| !closures.is_empty()) {
            self.answer_closures(closures, leaving, boundary, now);
        }
        self.refresh_leaving(now);
        // Last: what the state says of the arrivals (`starting`) and of the closes is known.
        self.answer_focus(now);
        if let Some(before) = traced {
            self.trace_shown(&before, now);
        }
    }

    fn centers(&self) -> Vec<f32> {
        self.place(self.apps.len(), self.separator_at()).0
    }

    /// Tests only: the hill of the outline on with the shape of `magnification`, as the
    /// Effect Dock magnification would set it.
    #[cfg(test)]
    pub(crate) fn force_hill(&mut self, magnification: Magnification) {
        self.apply_hill(Magnification {
            follow: true,
            ..magnification
        });
    }

    /// Tests only: what the glass is given of the hill this frame, the edge that rises and the
    /// heights in physical pixels.
    #[cfg(test)]
    pub(crate) fn hill_for_glass(&mut self, scale: f32) -> Option<crate::material_geometry::Hill> {
        let edge = self.options.edge;
        let state = self.hill.as_mut()?;
        state.for_glass(edge, scale).cloned()
    }

    /// Tests only: the pointer over the capsule, `x` px from the left of its content, as a hover
    /// of the row would leave it (the captures of a hidden window get no hover).
    #[cfg(test)]
    pub(crate) fn hover_row_at(&mut self, x: f32, cx: &mut Context<Self>) {
        self.pointer = Some(self.content_left() + x);
        self.over_capsule = true;
        // A hidden window animates nothing: each icon is set at once at the scale the wave aims at.
        let targets: Vec<f32> = (0..self.apps.len())
            .map(|index| self.wave_target(index))
            .collect();
        // The pointer rests on the item the wave lifts most, as a real hover leaves it.
        self.over_item = targets
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(index, _)| index);
        for (app, target) in self.apps.iter_mut().zip(targets) {
            app.wave = Transition::at_rest(target);
        }
        cx.notify();
    }

    /// Scale targeted by the wave for the `index` item: rest centers of the centered capsule,
    /// never the widened centers (no feedback), flat during a gesture or outside the Dock.
    /// An open context menu keeps the wave under its item, like `contextMenuOpen`.
    fn wave_target(&self, index: usize) -> f32 {
        self.wave_at(self.centers().get(index).copied().unwrap_or(0.))
    }

    /// Wave scale for a rest center of the content.
    fn wave_at(&self, center: f32) -> f32 {
        // Pick reads the boxes as laid out: the row holds still under the pointer.
        if crate::pick::active() {
            return 1.;
        }
        let inside = self.on_the_dock() || self.menu_open();
        match self.pointer {
            Some(x) if inside && self.drag.is_none() => {
                let center = self.content_left() + center;
                self.magnification.scale_at(x - center)
            }
            _ => 1.,
        }
    }

    /// Width of the border on each side (top, right, bottom, left) as the layout reads them, in the
    /// frame of a Dock on the bottom edge like the padding: the candidate session forces one pixel
    /// on every side.
    fn border_sides(&self, theme: &Theme) -> [f32; 4] {
        if self.candidate {
            [1.; 4]
        } else {
            theme.frame_widths
        }
    }

    /// Left edge of the content of the applications capsule, in the window: set left, center or
    /// right according to its zone (`grid-template-columns: 1fr auto 1fr`).
    fn content_left(&self) -> f32 {
        let [_, border_end, _, border_start] = self.border_sides(&self.theme);
        if self.theme.extent == loof_style::DockExtent::Fill {
            // Full-width frame, minus the edge gap on each side: the content stays set according to
            // the zone, in the room left by the padding.
            let left = self.theme.edge_margin + border_start + self.theme.pad[3];
            let room = (self.width
                - 2. * self.theme.edge_margin
                - border_start
                - border_end
                - self.theme.pad[1]
                - self.theme.pad[3])
                .max(0.);
            let free = room - self.content_width();
            return match self.app_zone {
                0 => left,
                2 => left + free,
                _ => left + free / 2.,
            };
        }
        match self.app_zone {
            0 => border_start + self.theme.pad[3],
            2 => self.width - border_end - self.theme.pad[1] - self.content_width(),
            _ => self.width / 2. - self.content_width() / 2.,
        }
    }

    /// Where the Dock stands in its entrance: cloaked or not, and the clock of its play.
    pub fn set_entrance(&mut self, scene: crate::entrance::Scene) {
        self.entrance = scene;
    }

    /// The items of the Dock's entrance and exit, along its edge.
    pub(crate) fn entrance_items(&self) -> usize {
        self.entrance_order().count
    }

    /// Its auto-hide has put the Dock away: it has no exit to play.
    pub(crate) fn retracted(&self) -> bool {
        self.slide.value(Instant::now()) >= 1.
    }

    /// The shell is going: the material is cloaked at once, with its window, so that
    /// nothing of it shows until the process ends.
    pub(crate) fn cloak_material(&mut self) {
        if let Some(surface) = &mut self.material_surface {
            surface.set_cloaked(true);
        }
    }

    /// Visual order of the Dock's items for its entrance, along its edge: the capsules of
    /// the zones from the start, and in the applications capsule its leading modules, its
    /// applications, then its trailing modules.
    fn entrance_order(&self) -> EntranceOrder {
        let shown = |modules: &[crate::bar::Module]| {
            modules
                .iter()
                .filter(|module| self.module_shown(module))
                .count()
        };
        let mut order = EntranceOrder::default();
        let mut next = 0;
        for zone in 0..3 {
            if zone == self.app_zone {
                order.leading = next;
                order.apps = order.leading + shown(&self.modules.0);
                order.trailing = order.apps + self.apps.len();
                next = order.trailing + shown(&self.modules.1);
            } else {
                order.sides[zone] = next;
                next += shown(&self.sides[zone]);
            }
        }
        order.count = next;
        order
    }

    /// Applications capsule without content: neither item nor module. Outside a full-width frame,
    /// it is neither drawn nor glazed.
    fn bare(&self) -> bool {
        self.apps.is_empty()
            && !self.any_module_shown(&self.modules.0)
            && !self.any_module_shown(&self.modules.1)
    }

    /// Nothing at all to draw: no applications capsule content, and no module in the capsules of the
    /// other zones either. Such a Dock is invisible, and Pick gives it a footprint to be placed on.
    fn holds_nothing(&self) -> bool {
        self.bare()
            && !self
                .sides
                .iter()
                .any(|modules| self.any_module_shown(modules))
    }

    /// A capsule whose modules are all hidden has nothing to draw.
    fn any_module_shown(&self, modules: &[crate::bar::Module]) -> bool {
        modules.iter().any(|module| self.module_shown(module))
    }

    /// Thickness of the applications capsule at rest across the edge, from what it holds: an item,
    /// the separator, and its modules, one of which may be thicker than an item (a clock on a
    /// lateral edge). The glass is cut to it.
    fn app_capsule_across(&self, theme: &Theme) -> f32 {
        let [border_top, _, border_bottom, _] = self.border_sides(theme);
        let modules = self
            .modules
            .0
            .iter()
            .chain(&self.modules.1)
            .map(|module| self.module_across(module))
            .fold(0_f32, f32::max);
        let content = (if self.apps.is_empty() {
            0.
        } else {
            theme.size() + 2. * theme.margin
        })
        .max(modules)
        .max(if self.separator_at().is_some() {
            theme.separator.height
        } else {
            0.
        });
        theme.pad[0] + theme.pad[2] + content + border_top + border_bottom
    }

    /// Thickness of the Dock at rest across its edge: its thickest capsule, and never less than
    /// the Theme's. The auto-hide travel and the reveal zone follow it, so a capsule a module
    /// thickens retracts whole and shows again from its whole depth: every module is
    /// counted, whatever its type.
    fn rest_across(&self, theme: &Theme) -> f32 {
        self.sides
            .iter()
            .enumerate()
            .filter(|(zone, modules)| *zone != self.app_zone && self.any_module_shown(modules))
            .map(|(zone, modules)| self.side_capsule(zone, modules).1)
            .fold(theme.capsule_height(), f32::max)
            .max(self.app_capsule_across(theme))
    }

    /// Depth of the revealed zone, in logical pixels: edge gap plus the tallest capsule at rest,
    /// that of the applications as those of the other zones.
    fn reveal_extent(&self) -> f32 {
        self.theme.edge_margin + self.rest_across(&self.theme)
    }

    /// How far the capsules travel toward the edge once fully retracted: `.dock-root.auto-hidden`
    /// slid them by 160 % of their own height, so the travel follows the thickest one.
    fn hide_travel(&self, theme: &Theme) -> f32 {
        1.6 * self.rest_across(theme) + theme.edge_margin
    }

    /// Interval the Dock's capsules fill along the edge at rest, in window coordinates: the
    /// applications capsule, or the whole frame in `fill` extent, and the capsules of the other
    /// zones. `None` for a Dock with nothing in it.
    fn rest_span(&self) -> Option<(f32, f32)> {
        let theme = &self.theme;
        if theme.extent == loof_style::DockExtent::Fill {
            return Some((theme.edge_margin, (self.width - theme.edge_margin).max(0.)));
        }
        let [_, border_end, _, border_start] = self.border_sides(theme);
        let applications = (!self.bare()).then(|| {
            let start = self.content_left() - theme.pad[3] - border_start;
            (
                start,
                start
                    + theme.pad[3]
                    + theme.pad[1]
                    + border_start
                    + border_end
                    + self.content_width(),
            )
        });
        let sides = self
            .sides
            .iter()
            .enumerate()
            .filter(|(zone, modules)| *zone != self.app_zone && self.any_module_shown(modules))
            .map(|(zone, modules)| {
                crate::dock_handle::zone_span(zone, self.width, self.side_capsule(zone, modules).0)
            });
        crate::dock_handle::union(applications.into_iter().chain(sides))
    }

    /// The handle left at the screen edge once the Dock has fully retracted, or `None`: the
    /// hint is off, the Dock is out or sliding out (it fades in with the slide), or a fullscreen
    /// application covers the screen. Painted without any input area: the window stays
    /// click-through and the wake zone, which covers the whole edge, is what wakes the Dock.
    fn collapsed_handle(&self, window: (f32, f32), now: Instant) -> Option<gpui::AnyElement> {
        use crate::dock_handle as handle;
        let handle::CollapsedHint::Handle(width) = self.options.collapsed_hint else {
            return None;
        };
        let wake = self.options.auto_hide?.wake_px as f32 / self.scale.max(f32::EPSILON);
        let theme = &self.theme;
        let colors = handle::Colors {
            rest: theme.accent,
            near: theme.accent_hover,
            waking: theme.accent_motion,
        };
        let color = handle::paint(
            &colors,
            self.handle_state,
            self.slide.value(now),
            self.reduced_motion,
        );
        if self.covered || self.handle_covered || color.a <= 0. {
            return None;
        }
        let edge = self.options.edge;
        let along = handle::span(width, self.rest_span(), self.width)?;
        let thickness = handle::thickness(wake);
        let rect = handle::rect(edge, window, along, thickness);
        Some(
            div()
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.width))
                .h(px(rect.height))
                .rounded(px(thickness / 2.))
                .bg(dock_theme::color(color))
                .into_any_element(),
        )
    }

    /// Width and height of the capsule of a zone without applications.
    fn side_capsule(&self, zone: usize, modules: &[crate::bar::Module]) -> (f32, f32) {
        let theme = &self.theme;
        let group = Group::Side(zone);
        let [border_top, border_end, border_bottom, border_start] = self.border_sides(theme);
        // A Module that opens or closes its place weighs the share of it that it has.
        let bodies: f32 = modules
            .iter()
            .enumerate()
            .map(|(index, module)| self.module_body(module) * self.room(group, index))
            .chain(
                self.ghosts_of(group)
                    .map(|ghost| ghost.room * self.module_body(&ghost.module)),
            )
            .sum();
        let weight: f32 = modules
            .iter()
            .enumerate()
            .filter(|(_, module)| self.module_shown(module))
            .map(|(index, _)| self.room(group, index))
            .chain(
                self.ghosts_of(group)
                    .filter(|ghost| self.module_shown(&ghost.module))
                    .map(|ghost| ghost.room),
            )
            .sum();
        let width = bodies + (weight - 1.).max(0.) * theme.gap;
        let height = modules
            .iter()
            .chain(self.ghosts_of(group).map(|ghost| &ghost.module))
            .map(|module| self.module_across(module))
            .fold(0_f32, f32::max);
        (
            theme.pad[1] + theme.pad[3] + border_start + border_end + width,
            theme.pad[0] + theme.pad[2] + border_top + border_bottom + height,
        )
    }

    /// Is the context menu of an item of this Dock open?
    fn menu_open(&self) -> bool {
        self.menu_owner
            .as_deref()
            .is_some_and(crate::popup::is_open_from)
    }

    fn send(&self, method: &'static str, params: serde_json::Value) {
        if gesture_trace::on() {
            gesture_trace::line(format_args!("send {method} {params}"));
        }
        let _ = self.commands.send(Command::notify(method, params));
    }

    /// Click on an item: the commands of [`click_commands`]. A launch among them is an action of
    /// the Dock, performed with its animation.
    #[cfg(test)]
    fn activate(&mut self, index: usize, now: Instant) {
        self.activate_from(index, now, None);
    }

    /// [`Self::activate`] from the tile's icon at `icon` on the screen: the windows fly into it
    /// or out of it.
    fn activate_from(
        &mut self,
        index: usize,
        now: Instant,
        icon: Option<loof_ipc::dock::IconRect>,
    ) {
        if trace::on() {
            self.trace_click(index);
        }
        self.answer_click(index, now);
        for (method, params) in from_icon(click_commands(&self.apps[index].entry), icon) {
            match DockAction::of_command(method, &params) {
                Some(action) => self.perform(action, Spot::Rest, now),
                None => self.send(method, params),
            }
        }
    }

    /// Layout module drawn in the capsule: line, gap, Start button or system menu, at the size of
    /// an item.
    fn layout_module(
        &mut self,
        slot: usize,
        module: &crate::bar::Module,
        theme: &Theme,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        use crate::bar::Module;
        let size = theme.size();
        let scale = self.scale;
        let edge = self.options.edge;
        let wave = self
            .module_waves
            .get(slot)
            .map_or(1., |transition| transition.value(now));
        let hovered = self.over_module == Some(slot);
        // The liquid lifts and tilts a button like the icons beside it, and the wind leans
        // it like them.
        let (float_lift, float_tilt) = self.floating_module(slot);
        let float_tilt = float_tilt + self.module_wind_tilt(slot);
        let float_offset = crate::dock_launch::away_from_edge(edge, float_lift);
        // Glyph rasterized at the maximum magnification: sharp under the wave, without a per-step
        // image.
        let peak = self.magnification.scale_at(0.).max(1.);
        // Before the closures below, which hold the Dock: a Gloofy schedules its next expression.
        let face = self.module_face(slot, module, theme, peak, wave, cx);
        // A face that reads in a row makes its tile longer than a square.
        let length = size + self.tile_extra(module);
        let lights = module.reaction().hovers();
        // `.item.system-item.system-start`: an item of the Dock, enlarged by the wave like the
        // applications but outside the drag. The gloofy tile fills the item, the Windows squares
        // make it 72%, the other glyphs have the size of an icon. Brand colors taken from the
        // Dock's theme, like `Bar::palette`: the gloof design follows the Theme's primary color.
        let palette = crate::glyphs::Palette {
            primary: theme.accent,
            strong: theme.text,
            ..Default::default()
        };
        // The slot of every item of the Dock, a tile or a text (`Dock::wave_span`): the same as
        // `item`, `span × wave` along the edge, extended toward the screen without growing the
        // capsule, its content scaled from the screen edge. What answers the hand is the slot, as
        // large as the wave draws it. A content already laid `laid` times its rest size (a text,
        // which a scale would pixelate) is only scaled by what is left of the wave.
        let item_slot = |content: gpui::AnyElement,
                         span: f32,
                         along_margin: f32,
                         laid: f32,
                         id: gpui::ElementId| {
            let reach = size * (wave - 1.);
            let margin = theme.margin;
            let bounds = self.module_bounds.clone();
            let probe = canvas(
                move |painted, _, _| {
                    bounds.borrow_mut().insert(slot, painted);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .left_0()
            .top_0()
            .size_full();
            div()
                .id(id)
                .relative()
                .flex_none()
                .along(edge, span * wave)
                .across(edge, size + reach)
                .slot_margins(edge, along_margin, margin, margin - reach)
                .flex()
                .flow_across(edge)
                .items_center()
                .pack_edge(edge)
                .child(probe)
                // The liquid lifts the item, and turns it when it is no longer than a tile;
                // a longer one stays upright and its glyphs lean in the wind on their own.
                .child(Transformed {
                    offset: float_offset,
                    tilt_deg: if turns_whole(span, size) {
                        float_tilt
                    } else {
                        0.
                    },
                    ..Transformed::from_edge(content, wave / laid, edge)
                })
                .on_hover(cx.listener(move |dock, hovered: &bool, _, cx| {
                    if *hovered {
                        dock.over_module = Some(slot);
                    } else if dock.over_module == Some(slot) {
                        dock.over_module = None;
                    }
                    dock.module_hover(slot, *hovered);
                    cx.notify();
                }))
        };
        let tile = |content: gpui::AnyElement, corners: Option<f32>, id: gpui::ElementId| {
            // A module button is an item of the Dock: it wears the items' tile (`dock.items.*`
            // background, border, radius and shadow) like the applications beside it. The hover
            // lights it from above, so that it shows over that fill; the Gloofy tile fills the
            // frame, the hover then takes the tile's own corners.
            let hover = dock_theme::color(theme.common.hover);
            let frame = tiled(div(), theme, 1.)
                .relative()
                .flex_none()
                .along(edge, length)
                .across(edge, size)
                .flex()
                .items_center()
                .justify_center()
                .child(content)
                .when(hovered && lights, |frame| {
                    frame.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .rounded(px(corners.unwrap_or(theme.common.radius)))
                            .bg(hover),
                    )
                });
            item_slot(frame.into_any_element(), length, theme.margin, 1., id)
        };
        let button =
            |kind: crate::bar_theme::ChipKind, face: crate::bar_theme::Face, id: &'static str| {
                let side = if face.is_tile() {
                    size
                } else if face.is_mark() {
                    size * 0.72
                } else {
                    theme.icon
                };
                let corners = face.is_tile().then_some(side * 0.2);
                // The colour of the module's icon, if the Theme sets one.
                let (palette, ink) = theme.icon_inks.paint(kind, palette, theme.text);
                tile(
                    img(crate::glyphs::face(face, palette, ink, side * peak, scale))
                        .size(px(side))
                        .when_some(corners, |glyph, radius| glyph.rounded(px(radius)))
                        .into_any_element(),
                    corners,
                    id.into(),
                )
            };
        // A capsule of another zone is raised as a whole ([`RAISED`]): its buttons carry no wave
        // and stay plain, a nested deferred draw would be lost.
        let side = slot >= SIDE_SLOTS;
        let defer = |element: gpui::Stateful<gpui::Div>| {
            if side {
                return element.into_any_element();
            }
            deferred(element)
                .with_priority(if hovered { 2 } else { 1 })
                .into_any_element()
        };
        if let Some(face) = face {
            let id = ("dock-module", slot).into();
            return defer(self.module_gestures(slot, module, tile(face, None, id), cx));
        }
        match module {
            Module::Spacer(width) => centered(div().along(edge, *width)),
            // A text in the tile of the items: its measured width holds the geometry.
            Module::DateTime {
                blocks, calendar, ..
            } => {
                use crate::calendar::Click;
                let span = self.clock_length(blocks);
                let ink = shared_modules::tile_ink(theme);
                let hover = dock_theme::color(theme.common.hover);
                let fitted = edge.lateral().then(|| self.clock_fit(blocks));
                // A text scaled by the wave would be its rest glyphs stretched: it is laid at the
                // size the wave gives it instead, on a grid of half pixels so that the glyphs of a
                // wave are a handful of sizes, and the scale only closes the step (4 % at most,
                // downward). At rest it is the plain text, untouched.
                let text_size = fitted.as_ref().map_or(theme.text_fit.size, |fit| fit.size);
                let laid = laid_scale(text_size, wave);
                let clock = tiled(div(), theme, laid)
                    .relative()
                    .flex_none()
                    .along(edge, span * laid)
                    // As thick as an item tile, its margins outside: the hover lights a shape as
                    // thick as the tiles beside it.
                    .across(edge, theme.size() * laid)
                    .flex()
                    .items_center()
                    .justify_center()
                    .pad_ends(
                        edge,
                        theme.common.padding[1] * laid,
                        theme.common.padding[0] * laid,
                    )
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(dock_theme::color(ink))
                    // A clock that answers lights up under the hand, over the fill of its tile and
                    // under its text.
                    .when(lights && hovered && !crate::pick::active(), |clock| {
                        clock.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .rounded(px(theme.common.radius * laid))
                                .bg(hover),
                        )
                    });
                // The optional icon before the text, above it on a side edge.
                let icon_side = self.clock_icon_side();
                let icon = theme.icons.free.datetime.and_then(|key| {
                    let ink = theme
                        .icon_inks
                        .ink(crate::bar_theme::ChipKind::DateTime, ink);
                    // Rasterized at the maximum magnification, like the glyph of a tile.
                    crate::glyphs::free(key, ink, icon_side * peak, self.scale)
                        .map(|image| img(image).flex_none().size(px(icon_side * laid)))
                });
                let gap = theme.datetime_icon_gap * laid;
                // Longer than a tile, the clock stays upright; its icon leans in the wind where it
                // stands, as on a Bar.
                let turns = turns_whole(span, size);
                let icon = icon.map(|icon| {
                    div().flex_none().child(if turns {
                        icon.into_any_element()
                    } else {
                        self.glyph_in_wind(icon)
                    })
                });
                // On a side edge, the compact lines within the thickness of an item.
                let clock = if let Some(fitted) = fitted {
                    clock
                        .flex_col()
                        .text_size(px(fitted.size * laid))
                        .line_height(px(fitted.size * laid * TEXT_LEADING))
                        .children(icon.map(|icon| icon.mb(px(gap))))
                        .children(fitted.lines.into_iter().map(|line| div().child(line)))
                } else {
                    clock
                        .text_size(px(theme.text_fit.size * laid))
                        .children(icon.map(|icon| icon.mr(px(gap))))
                        .child(crate::datetime::format(blocks, &crate::datetime::now()))
                };
                let options = *calendar;
                let show_time = !crate::datetime::shows_time(blocks);
                // An item of the Dock like the tiles beside it: it rides the wave in their slot.
                let clock = item_slot(
                    clock.into_any_element(),
                    span,
                    theme.margin,
                    laid,
                    ("dock-clock", slot).into(),
                );
                match options.click {
                    Click::Nothing => defer(clock),
                    Click::Tool => defer(clock.on_click(cx.listener(|dock, _, _, _| {
                        dock.send(
                            loof_ipc::system::method::DATETIME_SETTINGS,
                            serde_json::json!({}),
                        )
                    }))),
                    // On the press, like the menus of the Dock: a second press closes.
                    Click::Flyout => defer(clock.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |dock, event: &gpui::MouseDownEvent, window, cx| {
                            let owner = format!("dock-calendar:{}:{slot}", dock.surface);
                            if crate::popup::is_open_from(&owner) {
                                return;
                            }
                            dock.menu_owner = Some(owner.clone());
                            let parts = crate::calendar::Parts {
                                owner,
                                anchor: dock.module_anchor(slot, event.position, window, cx),
                                commands: crate::popup::link(dock.surface.clone()),
                                options,
                                show_time,
                                // The timer's commands are the Bar's.
                                timer: None,
                            };
                            cx.defer(move |cx| crate::calendar::open(cx, parts));
                        }),
                    )),
                }
            }
            Module::Start { click } => {
                let click = *click;
                let start = button(
                    crate::bar_theme::ChipKind::Start,
                    theme.icons.buttons.start_face(),
                    "dock-start",
                );
                match click {
                    crate::bar::StartClick::StartMenu => {
                        defer(start.on_click(cx.listener(move |dock, _, _, _| {
                            dock.send(click.method(), serde_json::json!({}))
                        })))
                    }
                    // On the press, like the menus of the Dock: see `StartClick::sends`.
                    crate::bar::StartClick::Launcher => defer(start.on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |dock, _, _, _| {
                            if click.sends() {
                                dock.send(click.method(), serde_json::json!({}));
                            }
                        }),
                    )),
                }
            }
            Module::Systray(options) => {
                let metrics = crate::systray::Metrics {
                    raised: side,
                    ..self.tray_metrics()
                };
                let scale = self.scale;
                let cells = self.tray.width(*options, &metrics, now);
                if cells <= 0. {
                    return div().into_any_element();
                }
                let inset = self.tray_inset(cells) - theme.margin;
                let length = 2. * inset + cells + self.tray.growth(&metrics, now);
                let thickness = self.tray_thickness();
                let tray = crate::systray::render(
                    self,
                    |dock| &mut dock.tray,
                    *options,
                    metrics,
                    scale,
                    now,
                    cx,
                );
                // One tile around the whole area, chevron included, as long as the waves draw its
                // cells. Its thickness stays: a magnified icon stands out of it, over its border.
                let tray = tiled(div(), theme, 1.)
                    .border_color(gpui::transparent_black())
                    .child(under_border(
                        [theme.border.width; 4],
                        [theme.radius; 4],
                        dock_theme::color(theme.border.color),
                    ))
                    .relative()
                    .flex_none()
                    .along(edge, length)
                    .across(edge, thickness)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(dock_theme::color(shared_modules::tile_ink(theme)))
                    .child(tray);
                // Wider than an item: the liquid lifts it whole, without turning it.
                let tray = self.afloat(tray.into_any_element(), float_lift, 0.);
                centered(div().m(px(theme.margin)).child(tray))
            }
            Module::SystemMenu(options) => {
                let options = options.clone();
                let (buttons, inks) = (theme.icons.buttons, theme.icon_inks);
                defer(
                    button(
                        crate::bar_theme::ChipKind::SystemMenu,
                        buttons.system_menu_face(),
                        "dock-system-menu",
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |dock, event: &gpui::MouseDownEvent, window, cx| {
                            let owner = format!("dock-system-menu:{}", dock.surface);
                            if crate::popup::is_open_from(&owner) {
                                return;
                            }
                            dock.menu_owner = Some(owner.clone());
                            let anchor = dock.module_anchor(slot, event.position, window, cx);
                            let commands = crate::popup::link(dock.surface.clone());
                            let options = options.clone();
                            cx.defer(move |cx| {
                                crate::system_menu::open(
                                    cx, owner, &options, buttons, inks, anchor, commands,
                                )
                            });
                        }),
                    ),
                )
            }
            // Line of the Separator module, like that of the pinned blocks.
            _ => centered(self.afloat(
                rule(&theme.separator, edge.lateral()).into_any_element(),
                float_lift,
                float_tilt,
            )),
        }
    }

    /// Anchor of the popup of the module in `slot` (system menu, calendar), pressed at `position`
    /// in the window: on the button, enlarged by the wave, its inner edge toward the screen, like
    /// `requestPopup`. Before the button's first paint, the pointer stands for it.
    fn module_anchor(
        &self,
        slot: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &gpui::App,
    ) -> crate::popup::Anchor {
        let origin = window.bounds().origin;
        let pointer = origin + position;
        let side = self.options.edge;
        // Along the edge the popup aligns on the button; away from it, it starts at the button's
        // inner edge.
        let (span, inner) = match self.module_bounds.borrow().get(&slot) {
            None if side.lateral() => ((pointer.y, pointer.y), pointer.x),
            None => ((pointer.x, pointer.x), pointer.y),
            Some(button) => match side {
                Edge::Top => (
                    (origin.x + button.left(), origin.x + button.right()),
                    origin.y + button.bottom(),
                ),
                Edge::Bottom => (
                    (origin.x + button.left(), origin.x + button.right()),
                    origin.y + button.top(),
                ),
                Edge::Left => (
                    (origin.y + button.top(), origin.y + button.bottom()),
                    origin.x + button.right(),
                ),
                Edge::Right => (
                    (origin.y + button.top(), origin.y + button.bottom()),
                    origin.x + button.left(),
                ),
            },
        };
        crate::popup::Anchor::in_window(span, inner, window, cx).beside(side)
    }

    /// Groups of this Dock a plain application can join, whatever `show` hides from the list.
    fn group_choices(&self) -> Vec<crate::dock_group::GroupChoice> {
        let entries: Vec<&Entry> = if self.received.is_empty() {
            self.apps.iter().map(|app| &app.entry).collect()
        } else {
            self.received.iter().collect()
        };
        entries
            .into_iter()
            .filter(|entry| entry.is_group())
            .map(|entry| crate::dock_group::GroupChoice {
                key: entry.key.clone(),
                label: crate::dock_group::group_name(entry).to_owned(),
            })
            .collect()
    }

    /// Context menu above the pointer (beside it for a side Dock), once the jump list tasks have
    /// been read (or the delay has passed). A group tile has no jump list: its menu opens
    /// at once.
    fn context_menu(
        &mut self,
        index: usize,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.apps.get(index).map(|app| app.entry.clone()) else {
            return;
        };
        let anchor = window.bounds().origin + position;
        let side = self.options.edge;
        let screen = window
            .display(cx)
            .map(|display| display.bounds())
            .unwrap_or_else(|| window.bounds());
        // Menu actions: reserved to the Popup role, on behalf of this Dock; those that make the
        // user leave the Dock go through `perform`, animated from the icon at rest.
        let commands = self.action_link(Spot::Rest, cx);
        let manage = self.manage_route();
        if entry.is_group() {
            let owner = crate::dock_group::owner(self.surface.as_ref(), &entry.key);
            self.menu_owner = Some(owner.clone());
            let entries = crate::dock_group::group_menu(&entry, manage.as_deref());
            cx.defer(move |cx| {
                crate::popup::open_menu(cx, owner, anchor, side, screen, entries, commands)
            });
            return;
        }
        // A folder shares its owner with its Flyout: the menu replaces it, a click on the tile
        // closes either.
        let owner = entry
            .flyout_owner(self.surface.as_ref())
            .unwrap_or_else(|| format!("dock-item:{}:{}", self.surface, entry.key));
        self.menu_owner = Some(owner.clone());
        let context = MenuContext {
            allow_pin: self.applications.show != Show::Running,
            in_group: false,
            groups: self.group_choices(),
            manage,
            icon: Some(IconMenu {
                icons: self.icons_dir().to_path_buf(),
                ground: self.preview_ground(),
            }),
        };
        open_item_menu(
            cx, owner, anchor, side, screen, entry, context, commands, false,
        );
    }

    /// Settings route that "Manage applications" opens, when the list pins (a list that shows
    /// only running applications has nothing to manage).
    fn manage_route(&self) -> Option<String> {
        (self.applications.show != Show::Running)
            .then(|| manage_route(self.surface.as_ref()))
            .flatten()
    }

    /// Menu of the capsule behind the items, with the key of `customize_modifier` held: `Customize
    /// Bottom dock…`, `Add a module`; a right-click alone opens nothing. Not during a
    /// gesture of an item (a press that may become a drag, or the drag itself).
    fn carve_menu(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        modifiers: &gpui::Modifiers,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        crate::preview::hide();
        self.hover += 1;
        if self.drag.is_some() || self.press.is_some() {
            return;
        }
        crate::carve_menu::open(
            cx,
            crate::carve_menu::Kind::Dock,
            self.surface.as_ref(),
            position,
            modifiers,
            window,
            self.options.edge,
            crate::surface::DOCK_HEADROOM,
            crate::popup::link(self.surface.clone()),
        );
    }

    /// Where a Flyout of the tile `index` opens: against the enlarged icon, as the thumbnails (the
    /// wave is up under the pointer), on the screen side of the tile (above it on a bottom Dock,
    /// beside it on a side Dock).
    fn tile_anchor(
        &self,
        index: usize,
        window: &Window,
        cx: &gpui::App,
    ) -> Option<crate::popup::Anchor> {
        let center = self.slot_centers.borrow().get(index).copied()?;
        let side = self.options.edge;
        let size = self.theme.size();
        let reach = size * self.wave_target(index);
        let bounds = window.bounds();
        let inset = self.theme.edge_inset(side == Edge::Top);
        // Screen edge of the items, on the axis that runs away from it.
        let item_edge = match side {
            Edge::Top => f32::from(bounds.origin.y) + inset,
            Edge::Bottom => f32::from(bounds.origin.y + bounds.size.height) - inset,
            Edge::Left => f32::from(bounds.origin.x) + inset,
            Edge::Right => f32::from(bounds.origin.x + bounds.size.width) - inset,
        };
        let edge = if side.near() {
            item_edge + reach
        } else {
            item_edge - reach
        };
        let along = along_of(side, bounds.origin) + center;
        Some(
            crate::popup::Anchor::in_window(
                (px(along - size / 2.), px(along + size / 2.)),
                px(edge),
                window,
                cx,
            )
            .beside(side),
        )
    }

    /// The icon of the tile `index` on the screen, physical pixels: enlarged by the wave as it is
    /// under the pointer, against the Dock's edge, like [`Self::tile_anchor`]. `None` before the
    /// tile's first paint.
    fn tile_on_screen(&self, index: usize, window: &Window) -> Option<loof_ipc::dock::IconRect> {
        let center = self.slot_centers.borrow().get(index).copied()?;
        let reach = self.theme.size() * self.wave_target(index);
        Some(self.icon_at(center, reach, window))
    }

    /// Tells the core where the icons of its windows rest, when that changed: every
    /// minimize of those windows flies into one, and a restore out of it. At rest: the wave that
    /// enlarges an icon under the pointer is left out, as the pointer is elsewhere when a window
    /// minimizes by its own button or a shortcut.
    fn publish_icons(&mut self, window: &Window) {
        let left = self.content_left();
        let size = self.theme.size();
        let icons = self
            .apps
            .iter()
            .zip(self.centers())
            .filter(|(app, _)| !app.entry.windows.is_empty())
            .map(|(app, center)| loof_ipc::dock::WindowIcons {
                windows: app.entry.windows.clone(),
                icon: self.icon_at(left + center, size, window),
            })
            .collect();
        publish_icons(icons, &mut self.icons_sent, &self.commands);
    }

    /// An icon of `reach` pixels on the screen, physical pixels, its center `center` along the
    /// Dock's window, against its edge.
    fn icon_at(&self, center: f32, reach: f32, window: &Window) -> loof_ipc::dock::IconRect {
        let side = self.options.edge;
        let bounds = window.bounds();
        let inset = self.theme.edge_inset(side == Edge::Top);
        let item_edge = match side {
            Edge::Top => f32::from(bounds.origin.y) + inset,
            Edge::Bottom => f32::from(bounds.origin.y + bounds.size.height) - inset,
            Edge::Left => f32::from(bounds.origin.x) + inset,
            Edge::Right => f32::from(bounds.origin.x + bounds.size.width) - inset,
        };
        let across = if side.near() {
            (item_edge, item_edge + reach)
        } else {
            (item_edge - reach, item_edge)
        };
        let along = along_of(side, bounds.origin) + center;
        let along = (along - reach / 2., along + reach / 2.);
        let (x, y) = if side.lateral() {
            (across, along)
        } else {
            (along, across)
        };
        icon_on_screen((x.0, y.0), (x.1, y.1), window.scale_factor())
    }

    /// Flyout of the folder tile `index`, above the tile, with the content of the folder. The
    /// listing is read by the core when the Flyout opens: its tokens last 30 s and are one-shot.
    fn open_folder(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .apps
            .get(index)
            .map(|app| app.entry.clone())
            .filter(|entry| entry.kind == EntryKind::Folder)
        else {
            return;
        };
        let Some(anchor) = self.tile_anchor(index, window, cx) else {
            return;
        };
        let owner = crate::dock_folder::owner(self.surface.as_ref(), &entry.key);
        self.menu_owner = Some(owner.clone());
        let spec = crate::dock_folder::FolderSpec {
            key: entry.key,
            owner,
            over: false,
        };
        let commands = crate::popup::link(self.surface.clone());
        cx.defer(move |cx| crate::dock_folder::open(cx, anchor, spec, commands));
        cx.notify();
    }

    /// Flyout of the group tile `index`, above the tile, with all its applications.
    fn open_group(&mut self, index: usize, window: &Window, cx: &mut Context<Self>) {
        use crate::dock_group::{FlyoutItem, FlyoutSpec};
        let Some(entry) = self
            .apps
            .get(index)
            .map(|app| app.entry.clone())
            .filter(|entry| entry.is_group() && !entry.items.is_empty())
        else {
            return;
        };
        let Some(anchor) = self.tile_anchor(index, window, cx) else {
            return;
        };
        let owner = crate::dock_group::owner(self.surface.as_ref(), &entry.key);
        self.menu_owner = Some(owner.clone());
        let icon = self.theme.icon;
        let now = Instant::now();
        let side = (icon * self.scale).round().max(1.) as u32;
        // The rows lie on the popup, not on the tile: the images of the tile may not read there.
        // Each application keeps its own choice of contrast, redrawn for the popup's ground.
        let ground = crate::popup_theme::icon_ground();
        let items: Vec<FlyoutItem> = entry
            .items
            .iter()
            .map(|item| {
                let image = item.icon_key().and_then(|icon| {
                    let filter = IconFilter::for_choice(self.icon_filter, icon.1, ground);
                    if filter.as_ref().is_some_and(IconFilter::is_adaptive) {
                        return load_icon(&self.icons, &icon.0, side, filter.as_ref());
                    }
                    match self.loaded.get(&icon).cloned().flatten() {
                        Some(images) => Some(images.rest.clone()),
                        None => load_icon(&self.icons, &icon.0, side, filter.as_ref()),
                    }
                });
                let fade = self.idle_fade_of(item, now);
                FlyoutItem {
                    entry: item.clone(),
                    image,
                    fade,
                }
            })
            .collect();
        let spec = FlyoutSpec {
            key: entry.key.clone(),
            label: crate::dock_group::group_name(&entry).to_owned(),
            icon,
            owner,
            allow_pin: self.applications.show != Show::Running,
            manage: self.manage_route(),
            // The rows of the Flyout lie on the popup: so do the previews of its menus.
            icon_menu: Some(IconMenu {
                icons: self.icons_dir().to_path_buf(),
                ground: self.preview_ground().on_popup(),
            }),
            dock: Some(crate::dock_group::DockLink::new(cx.entity().downgrade())),
            unpin: (self.applications.show != Show::Running
                && self.applications.unpin_distance > 0)
                .then_some(self.applications.unpin_distance as f32),
        };
        let commands = crate::popup::link(self.surface.clone());
        cx.defer(move |cx| crate::dock_group::open_flyout(cx, anchor, spec, items, commands));
        cx.notify();
    }

    /// The hand is on the Dock: on its capsule, an item, a module, or still within the shape the
    /// wave gives it ([`Self::exit_zone`]).
    fn on_the_dock(&self) -> bool {
        self.over_capsule
            || self.over_item.is_some()
            || self.over_module.is_some()
            || self.over_zone
    }

    /// Where the hand can go without the wave falling: the capsule of the applications,
    /// reaching toward the inside of the screen as far as the wave lifts an icon, and
    /// [`EXIT_MARGIN`] beyond it on every side but the screen's. The wave rises when the hand
    /// reaches the capsule or an item; it falls when the hand leaves this shape, whatever it is
    /// over (a cell of the systray lifted by the wave answers no hover of the Dock's own). In the
    /// window's coordinates; `None` while nothing holds the wave up.
    fn exit_zone(&self, theme: &Theme) -> Option<gpui::Bounds<gpui::Pixels>> {
        if !self.on_the_dock() || self.drag.is_some() || self.hide.hidden || crate::pick::active() {
            return None;
        }
        let capsule = (*self.capsule.borrow())?;
        let peak = self.magnification.scale_at(0.).max(1.);
        Some(exit_bounds(
            capsule,
            self.options.edge,
            theme.size() * (peak - 1.) + EXIT_MARGIN,
            EXIT_MARGIN,
        ))
    }

    fn pointer_move(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let edge = self.options.edge;
        let x = along_of(edge, position);
        let out = self.beyond_capsule(position);
        self.pointer = Some(x);
        if self.on_the_dock() {
            cx.notify();
        }
        if let Some(drag) = &mut self.drag {
            drag.target_dx = x - drag.start_x;
            drag.out = out;
            cx.notify();
            return;
        }
        let Some((index, start_x)) = self.press else {
            return;
        };
        // Straight off the Dock as well as along it: the gesture that unpins starts that way.
        let across = (across_of(edge, position) - self.press_across).abs();
        if (x - start_x).abs() < DRAG_THRESHOLD && across < DRAG_THRESHOLD {
            return;
        }
        let mut drag = Drag::new(index, start_x);
        drag.target_dx = x - start_x;
        drag.out = out;
        self.reset_group();
        self.drag = Some(drag);
        cx.notify();
    }

    /// How far `position`, in the window, is beyond the face of the capsule that looks toward the
    /// inside of the screen, in px; 0 over the Dock or on the side of its screen edge.
    fn beyond_capsule(&self, position: gpui::Point<gpui::Pixels>) -> f32 {
        let Some(capsule) = *self.capsule.borrow() else {
            return 0.;
        };
        let (x, y) = (f32::from(position.x), f32::from(position.y));
        let beyond = match self.options.edge {
            Edge::Bottom => f32::from(capsule.top()) - y,
            Edge::Top => y - f32::from(capsule.bottom()),
            Edge::Left => x - f32::from(capsule.right()),
            Edge::Right => f32::from(capsule.left()) - x,
        };
        beyond.max(0.)
    }

    /// Room between the face of the capsule toward the inside of the screen and the window's own
    /// edge on that side: how far a dragged icon can be drawn off the Dock.
    fn room_inside(&self) -> f32 {
        let Some(capsule) = *self.capsule.borrow() else {
            return 0.;
        };
        let size = self.frame.size;
        let room = match self.options.edge {
            Edge::Bottom => f32::from(capsule.top()),
            Edge::Top => f32::from(size.height) - f32::from(capsule.bottom()),
            Edge::Left => f32::from(size.width) - f32::from(capsule.right()),
            Edge::Right => f32::from(capsule.left()),
        };
        room.max(0.)
    }

    /// Item `from` can be dragged off the Dock to be unpinned: a pinned item of a list that pins,
    /// with the gesture on.
    fn unpinnable(&self, from: usize) -> bool {
        self.listed
            && self.applications.unpin_distance > 0
            && self.applications.show != Show::Running
            && self.apps.get(from).is_some_and(|app| app.entry.pinned)
    }

    /// Follows how long the dragged icon has been far enough off the Dock, and returns its item
    /// once it is ready to be unpinned (a group: ungrouped).
    fn track_unpin(&mut self, now: Instant) -> Option<usize> {
        let distance = self.applications.unpin_distance as f32;
        let from = self.drag.as_ref()?.from;
        let allowed = self.unpinnable(from);
        let drag = self.drag.as_mut()?;
        if drag.dropping() || !allowed || drag.out < distance {
            drag.out_since = None;
            return None;
        }
        drag.out_since.get_or_insert(now);
        self.unpin_armed(now)
    }

    /// The dragged item, off the Dock for long enough to be unpinned on release at `now`.
    fn unpin_armed(&self, now: Instant) -> Option<usize> {
        let drag = self.drag.as_ref().filter(|drag| !drag.dropping())?;
        let since = drag.out_since?;
        let dwelt = now.saturating_duration_since(since)
            >= std::time::Duration::from_millis(u64::from(self.applications.unpin_delay));
        (dwelt && drag.out >= self.applications.unpin_distance as f32 && self.unpinnable(drag.from))
            .then_some(drag.from)
    }

    /// Where item `index` goes while item `from`, about to leave the Dock, is off it: the others
    /// close the gap the way the capsule will once it is gone, by the zone it rests in.
    fn gap_shift(&self, index: usize, from: usize) -> f32 {
        let stride = self.theme.stride();
        let (before, after) = match self.app_zone {
            0 => (0., -stride),
            2 => (stride, 0.),
            _ => (stride / 2., -stride / 2.),
        };
        if index < from { before } else { after }
    }

    /// Where the dragged item `from` is drawn now, lifted under the pointer.
    fn dragged_spot(&self, from: usize) -> Spot {
        let pose = self.pose.unwrap_or(Pose {
            dx: 0.,
            dy: 0.,
            scale: 1.,
            tilt_deg: 0.,
        });
        let capsule = *self.capsule.borrow();
        let along = self.slot_centers.borrow().get(from).copied();
        match capsule.zip(along) {
            Some((capsule, along)) => Spot::Window {
                center: icon_center(self.options.edge, capsule.center(), along, pose.dy),
                size: self.theme.icon * pose.scale,
            },
            None => Spot::Rest,
        }
    }

    /// Releases item `from` dragged off the Dock: a group comes apart where it was released and
    /// its items, still pinned, take its place; anything else is unpinned and vanishes there.
    fn drop_out(&mut self, from: usize, now: Instant) {
        let entry = &self.apps[from].entry;
        let action = if entry.is_group() {
            DockAction::Ungroup {
                key: entry.key.clone(),
                items: entry.items.iter().map(|item| item.key.clone()).collect(),
            }
        } else {
            DockAction::Unpin {
                key: entry.key.clone(),
            }
        };
        let spot = self.dragged_spot(from);
        // The gesture ends first: the state it held back is then shown with the action applied.
        self.end_drop_out();
        self.perform(action, spot, now);
    }

    /// Performs `action`, whatever started it: a drag off the Dock, a context menu, the Flyout of
    /// a group. The one place that sends its commands and starts its animation, from where
    /// `spot` says the icon is drawn; its result shows before the core's snapshot. Callers redraw.
    pub(crate) fn perform(&mut self, action: DockAction, spot: Spot, now: Instant) {
        if gesture_trace::on() {
            gesture_trace::line(format_args!("perform {action:?} from {spot:?}"));
        }
        if trace::on() {
            self.trace_perform(&action, spot);
        }
        match &action {
            DockAction::PinPath { onto, .. } => {
                self.arrival = self.arrival_for(onto.as_deref(), spot, now);
            }
            DockAction::Launch { key } | DockAction::JumpTask { key, .. } => {
                if self.theme.icon_idle_opacity < 1. {
                    self.lit.light(key, now);
                }
                self.answer_launch(key, "dock_click", now);
            }
            _ => self.vanish = self.vanish_for(&action, spot, now),
        }
        for (method, params) in action.commands() {
            self.send(method, params);
        }
        self.reflect(&action);
    }

    /// What a drop of paths waits for, from where `spot` says they were let go: the core's
    /// snapshot that shows the new item, at the end of the pinned items or in group `onto`.
    /// Nothing is waited for when Windows animations are off, or without a point to start from.
    fn arrival_for(
        &self,
        onto: Option<&str>,
        spot: Spot,
        now: Instant,
    ) -> Option<crate::dock_drop::Arrival> {
        use crate::dock_drop::{ARRIVAL_WAIT_MS, Arrival};
        if self.reduced_motion {
            return None;
        }
        let center = match spot {
            Spot::Rest => return None,
            Spot::Window { center, .. } => center,
            Spot::Screen { center, .. } => in_window(center, self.frame),
        };
        let known = match onto {
            Some(onto) => self
                .apps
                .iter()
                .find(|app| app.entry.key == onto)?
                .entry
                .items
                .iter()
                .map(|item| item.key.clone())
                .collect(),
            None => self
                .apps
                .iter()
                .filter(|app| app.entry.pinned)
                .map(|app| app.entry.key.clone())
                .collect(),
        };
        Some(Arrival {
            along: along_of(self.options.edge, center),
            onto: onto.map(str::to_owned),
            known,
            until: now + std::time::Duration::from_millis(ARRIVAL_WAIT_MS),
        })
    }

    /// Why the icon of item `key` does not answer a launch started now, if it does not: no Effect,
    /// its launch set to none, Windows animations off, a launch already answered (it keeps its
    /// rhythm), or an item that is not on the Dock.
    fn launch_refusal(&self, key: &str) -> Option<&'static str> {
        self.launch_unplayable(key).or_else(|| {
            self.entry_of(key)
                .is_none()
                .then_some("the item is not on the Dock")
        })
    }

    /// [`Dock::launch_refusal`] without the presence of the item: the reasons that keep an icon
    /// from launching, whether it is on the Dock or not (yet).
    fn launch_unplayable(&self, key: &str) -> Option<&'static str> {
        if self.reduced_motion {
            return Some("animations of Windows are off");
        }
        let Some(effect) = self.app_response else {
            return Some("no Dock app response Effect");
        };
        if effect.launch == loof_style::LaunchAnimation::None {
            return Some("launch is none");
        }
        if self.launches.iter().any(|launch| launch.key == key) {
            return Some("already launching");
        }
        None
    }

    /// Why nothing is drawn on the Dock now, if so: it is retracted, or a fullscreen application
    /// covers it. An answer that no one would see is not started.
    fn unseen(&self) -> Option<&'static str> {
        if self.hide.hidden {
            Some("the Dock is retracted")
        } else if self.covered {
            Some("a fullscreen application covers the Dock")
        } else {
            None
        }
    }

    /// The icon of item `key` answers its launch until its window appears: on the Dock, or on the
    /// tile of the group it is in, wherever the launch came from. Nothing without the Effect, with
    /// its launch set to none, or when Windows animations are off; a launch already answered keeps
    /// its rhythm.
    fn answer_launch(&mut self, key: &str, source: &str, now: Instant) {
        let refusal = self.launch_refusal(key);
        if trace::on() {
            self.trace_answer("launch", key, source, refusal);
        }
        if refusal.is_some() {
            return;
        }
        if let Some(entry) = self.entry_of(key) {
            let launch = crate::dock_launch::PendingLaunch::new(entry, now);
            self.launches.push(launch);
        }
    }

    /// Wakes the Dock up when the first lit icon times out, so that it fades again without
    /// waiting for the next repaint. Asked at each frame: it is a no-op while nothing is lit or a
    /// timer is out already.
    fn wake_lit(&mut self, cx: &mut Context<Self>) {
        if self.lit_wake {
            return;
        }
        let Some(due) = self.lit.next_expiry(Instant::now()) else {
            return;
        };
        self.lit_wake = true;
        cx.spawn(async move |dock, cx| {
            // Thread-pool timer: one wake-up where `gpui::Timer` costs the async-io thread two.
            cx.background_executor().timer(due).await;
            let _ = dock.update(cx, |dock, cx| {
                dock.lit_wake = false;
                dock.settle_lit(Instant::now());
                cx.notify();
            });
        })
        .detach();
    }

    /// Forgets the launches whose window showed, or that waited for too long.
    fn settle_lit(&mut self, now: Instant) {
        let apps = &self.apps;
        self.lit.settle(
            |key| {
                apps.iter()
                    .map(|app| &app.entry)
                    .chain(apps.iter().flat_map(|app| &app.entry.items))
                    .any(|entry| entry.key == key && !entry.windows.is_empty())
            },
            now,
        );
    }

    /// Item `key` as the Dock shows it: an item, or an application in one of its groups.
    fn entry_of(&self, key: &str) -> Option<&Entry> {
        self.apps
            .iter()
            .map(|app| &app.entry)
            .find(|entry| entry.key == key)
            .or_else(|| {
                self.apps
                    .iter()
                    .flat_map(|app| &app.entry.items)
                    .find(|item| item.key == key)
            })
    }

    /// Answers the launches whose window appeared, drops those whose item left the Dock (there is
    /// no icon left to animate) and those whose animation is over (the cycle under way finished,
    /// two at least, then the settling); whether one is still drawn. Nothing animates on a
    /// retracted Dock (the state still ends on time).
    fn advance_launches(&mut self, now: Instant) -> bool {
        let Some(effect) = self
            .app_response
            .filter(|effect| effect.launch != loof_style::LaunchAnimation::None)
        else {
            self.launches.clear();
            return false;
        };
        let mut launches = std::mem::take(&mut self.launches);
        for launch in &mut launches {
            launch.advance(self.entry_of(&launch.key), now);
        }
        launches
            .retain(|launch| self.entry_of(&launch.key).is_some() && launch.running(&effect, now));
        self.launches = launches;
        !self.launches.is_empty() && !self.hide.hidden
    }

    /// How the icon of `entry` answers a launch at `now`: its own, or one of an application in it
    /// (a group tile). `None` when no launch is under way.
    fn launch_pose(&self, entry: &Entry, now: Instant) -> Option<crate::dock_launch::LaunchPose> {
        let effect = self.app_response.as_ref()?;
        let room = self.theme.ring_room();
        self.launches
            .iter()
            .filter(|launch| {
                launch.key == entry.key || entry.items.iter().any(|item| item.key == launch.key)
            })
            .find_map(|launch| launch.pose(effect, room, now))
    }

    /// How an icon answers a click on item `index`: the key of the item and the animation it plays,
    /// or why it does not.
    fn press_plan(
        &self,
        index: usize,
    ) -> Result<(String, loof_style::FocusAnimation), &'static str> {
        self.press_plan_for(self.apps.get(index).map(|app| &app.entry))
    }

    /// [`Dock::press_plan`] for the item itself, `None` when there is none.
    fn press_plan_for(
        &self,
        entry: Option<&Entry>,
    ) -> Result<(String, loof_style::FocusAnimation), &'static str> {
        if self.reduced_motion {
            return Err("animations of Windows are off");
        }
        let Some(effect) = self.app_response else {
            return Err("no Dock app response Effect");
        };
        if effect.focus == loof_style::FocusAnimation::None {
            return Err("focus is none");
        }
        let Some(entry) = entry else {
            return Err("no item at that place");
        };
        if !crate::dock_response::answers_a_click(entry) {
            return Err("not an application with a window: the click launches or opens it");
        }
        Ok((entry.key.clone(), effect.focus))
    }

    /// The icon of item `index` answers a click on an application that is already open, whether the
    /// click brings its window forward or minimizes it, with the animation the Effect chooses for a
    /// focus, whatever indicator the application shows: the open-window indicator stays
    /// where it is, drawn over the icon. Nothing without the Effect, with its focus set to none, or
    /// when Windows animations are off; a click on an item that has no window launches it instead.
    fn answer_click(&mut self, index: usize, now: Instant) {
        let plan = self.press_plan(index);
        if trace::on() {
            let key = self
                .apps
                .get(index)
                .map_or("", |app| app.entry.key.as_str());
            self.trace_answer("press", key, "dock_click", plan.as_ref().err().copied());
        }
        let Ok((key, animation)) = plan else {
            return;
        };
        // The focus this click brings is its echo: the icon has answered already.
        self.clicks.noted(&key, now);
        self.start_press(key, animation, now);
    }

    /// The icon of `key` answers a focus with `animation`.
    fn start_press(&mut self, key: String, animation: loof_style::FocusAnimation, now: Instant) {
        let Some(effect) = self.app_response else {
            return;
        };
        let response = effect.motion(self.theme.ring_room());
        self.focus_answers.retain(|answer| answer.key != key);
        self.focus_answers
            .push(crate::dock_response::FocusAnswer::new(
                key, animation, response, now,
            ));
    }

    /// Is the Dock following the arrival of applications: it lists them, the Effect is on and
    /// answers a launch, a focus or a closed window, and Windows animations are on too. (An Effect
    /// whose only situations are Unpin and Ungroup has no use for it.)
    fn tracks_arrivals(&self) -> bool {
        self.listed
            && !self.reduced_motion
            && self.app_response.is_some_and(|effect| {
                effect.launch != loof_style::LaunchAnimation::None
                    || effect.focus != loof_style::FocusAnimation::None
                    || effect.close != loof_style::CloseAnimation::None
            })
    }

    /// An application takes the focus, whatever made it take it: Alt+Tab, a click on its window,
    /// the taskbar, a thumbnail, the Dock. Its icon answers, as for a click on the Dock.
    ///
    /// Nothing plays at the first state, nor when the focus goes to the desktop, to the Dock itself
    /// or to a window the core does not list (nobody holds it then), nor when a click on the Dock
    /// pressed this very icon, nor for an application that is launching or got its window a moment
    /// ago: its launch answers.
    fn answer_focus(&mut self, now: Instant) {
        use crate::dock_follow::{focused_key, taken};
        let entries = || self.apps.iter().map(|app| &app.entry);
        let key = taken(self.focused_app.as_deref(), entries()).map(str::to_owned);
        self.focused_app = focused_key(entries()).map(str::to_owned);
        let known = std::mem::replace(&mut self.focus_known, true);
        let Some(key) = key else {
            return;
        };
        let refusal = if !known {
            Some("the first state, or the first since the Dock was set aside: no focus to compare")
        } else if self.clicks.echoed(&key, now) {
            Some("a click on the Dock pressed this icon already")
        } else if let Some(why) = self.unseen() {
            Some(why)
        } else if self.launches.iter().any(|launch| launch.key == key) {
            Some("the application is launching: its launch answers")
        } else if self.starting(&key, now) {
            Some("the application got a window less than 1.5 s ago (it is starting)")
        } else {
            None
        };
        let plan = match refusal {
            Some(why) => Err(why),
            None => self.press_plan_for(
                self.apps
                    .iter()
                    .map(|app| &app.entry)
                    .find(|e| e.key == key),
            ),
        };
        if trace::on() {
            self.trace_answer("press", &key, "focus_change", plan.as_ref().err().copied());
        }
        if let Ok((key, animation)) = plan {
            self.start_press(key, animation, now);
        }
    }

    /// The state of the core with the starts it tells, received at the current instant (see
    /// [`Dock::receive_at`]).
    pub fn receive(&mut self, entries: Vec<Entry>, starting: &[loof_ipc::dock::Starting]) {
        self.receive_at(entries, starting, Instant::now());
    }

    /// The state of the core, then the starts it tells that the Dock has not played: the state
    /// first, since the icon a start is about is in it.
    fn receive_at(
        &mut self,
        entries: Vec<Entry>,
        starting: &[loof_ipc::dock::Starting],
        now: Instant,
    ) {
        self.sync_at(entries, now);
        for start in self.ledger.fresh(starting) {
            self.answer_start(&start, now);
        }
    }

    /// The core says an application starts (`windows`, `starting`): the Launcher launched it, or
    /// the first window of a process that has just begun showed up.
    ///
    /// - An item on the Dock launches until its window appears (the cycle under way finished, two
    ///   at least), as for a click.
    /// - An item whose window is already listed (the start reached the core just after the
    ///   window) plays a single cycle.
    /// - An application with no icon yet (not pinned) is expected for a few seconds: its icon
    ///   plays a single cycle when it arrives ([`Dock::begin_expected`]).
    fn answer_start(&mut self, start: &loof_ipc::dock::Starting, now: Instant) {
        use loof_ipc::dock::StartSource;
        let source = match start.source {
            StartSource::Launcher => "launcher",
            StartSource::FirstWindow => "first_window",
        };
        let key = start.app_key.as_str();
        let refusal = self.launch_unplayable(key).or_else(|| self.unseen());
        let entry = self.entry_of(key).cloned();
        match (refusal, entry) {
            (Some(why), _) => {
                if trace::on() {
                    self.trace_answer("launch", key, source, Some(why));
                }
            }
            (None, None) => {
                self.expected.expect(key, now);
                if trace::on() {
                    self.trace_answer(
                        "launch",
                        key,
                        source,
                        Some("no icon on the Dock yet: it plays a cycle when its window shows"),
                    );
                }
            }
            (None, Some(entry)) => {
                let listed = start.source == StartSource::FirstWindow && !entry.windows.is_empty();
                self.begin_cycle(&entry, listed, source, now);
            }
        }
    }

    /// Starts the launch of `entry`: it waits for a window, or, when `listed`, it already has it
    /// and plays a single cycle.
    fn begin_cycle(&mut self, entry: &Entry, listed: bool, source: &str, now: Instant) {
        let launch = if listed {
            crate::dock_launch::PendingLaunch::acknowledging(entry, now)
        } else {
            crate::dock_launch::PendingLaunch::new(entry, now)
        };
        self.launches.push(launch);
        if trace::on() {
            self.trace_answer("launch", &entry.key, source, None);
        }
    }

    /// The icons that just arrived in the row: those of applications the core told were starting
    /// play a single cycle, the window that made the icon being the one they waited for.
    fn begin_expected(&mut self, arrived: &[String], now: Instant) {
        for key in arrived {
            if !self.expected.arrived(key, now) {
                continue;
            }
            let refusal = self.launch_unplayable(key).or_else(|| self.unseen());
            let entry = self.entry_of(key).cloned();
            match (refusal, entry) {
                (None, Some(entry)) => self.begin_cycle(&entry, true, "first_window", now),
                (Some(why), _) if trace::on() => {
                    self.trace_answer("launch", key, "first_window", Some(why));
                }
                _ => {}
            }
        }
    }

    /// How far an answer to a focus under way sinks the icon of item `key` toward the screen edge
    /// at `now`, in logical pixels.
    #[cfg(test)]
    fn sunk(&self, key: &str, now: Instant) -> f32 {
        self.focus_answers
            .iter()
            .filter(|answer| answer.key == key)
            .map(|answer| answer.sunk(now))
            .fold(0., f32::max)
    }

    /// How the answers under way (to a focus, to a closed window) draw the icon of item `key` at
    /// `now`: both, if both are.
    fn answer_pose(&self, key: &str, now: Instant) -> AnswerPose {
        let focus = self
            .focus_answers
            .iter()
            .filter(|answer| answer.key == key)
            .map(|answer| answer.pose(now));
        let close = self
            .close_answers
            .iter()
            .filter(|answer| answer.key == key)
            .map(|answer| answer.pose(now));
        focus.chain(close).fold(AnswerPose::REST, AnswerPose::with)
    }

    /// How a closed window's answer under way draws the icon of item `key` at `now`.
    #[cfg(test)]
    fn deflated(&self, key: &str, now: Instant) -> AnswerPose {
        self.close_answers
            .iter()
            .filter(|answer| answer.key == key)
            .map(|answer| answer.pose(now))
            .fold(AnswerPose::REST, AnswerPose::with)
    }

    /// Is the Dock showing the closed windows of its applications? Not without the Effect or with
    /// its close set to none, not when Windows animations are off, and not while nothing of the
    /// Dock is seen: a retracted Dock, one under a fullscreen application, a module that lists no
    /// application.
    fn watches_closures(&self) -> bool {
        self.closures_unwatched().is_none()
    }

    /// Why the Dock does not show the closed windows of its applications, if it does not.
    fn closures_unwatched(&self) -> Option<&'static str> {
        if !self.listed {
            Some("the Dock lists no application")
        } else if self.reduced_motion {
            Some("animations of Windows are off")
        } else if self.app_response.is_none() {
            Some("no Dock app response Effect")
        } else if !self.answers_closures() {
            Some("close is none")
        } else if self.hide.hidden {
            Some("the Dock is retracted")
        } else if self.covered {
            Some("a fullscreen application covers the Dock")
        } else if self.apps.is_empty() {
            Some("no icon is shown")
        } else {
            None
        }
    }

    /// Does the Dock answer what happens to the windows of its applications: the Effect with a
    /// close other than none, on a list of applications, with Windows animations on.
    fn answers_closures(&self) -> bool {
        self.listed
            && !self.reduced_motion
            && self
                .app_response
                .is_some_and(|effect| effect.close != loof_style::CloseAnimation::None)
    }

    /// Is `at` less than `ms` milliseconds before `now`?
    fn within(at: Instant, now: Instant, ms: f32) -> bool {
        now.saturating_duration_since(at).as_secs_f32() * 1000. < ms
    }

    /// Did application `key` get a window less than [`crate::dock_response::HANDOVER_MS`] ago? Its
    /// windows then come and go as it starts.
    fn starting(&self, key: &str, now: Instant) -> bool {
        self.arrived
            .get(key)
            .is_some_and(|at| Self::within(*at, now, crate::dock_response::HANDOVER_MS))
    }

    /// Did another application get a window while `key` was starting? A starter then gave way to
    /// the application proper, which stands in the row already.
    fn handed_over(&self, key: &str, now: Instant) -> bool {
        self.arrived.iter().any(|(other, at)| {
            other != key && Self::within(*at, now, crate::dock_response::HANDOVER_MS)
        })
    }

    /// Starts the answers to the windows that disappeared in the state just shown (see
    /// `dock_response::closures`). `leaving` holds the icons of the applications that left the
    /// Dock, as they were drawn, and `boundary` where the separator between the pinned items and
    /// the others stood before.
    fn answer_closures(
        &mut self,
        closures: Vec<crate::dock_response::Closure>,
        mut leaving: Vec<Ghost>,
        boundary: Option<usize>,
        now: Instant,
    ) {
        use crate::dock_response::{CloseAnswer, Closure};
        let Some(effect) = self.app_response else {
            return;
        };
        let response = effect.motion(self.theme.ring_room());
        for closure in closures {
            // An application that is launching shows windows come and go (a splash screen).
            let (key, last) = match closure {
                Closure::Stays { key, last } => (key, last),
                Closure::Leaves { key, .. } => {
                    if trace::on() {
                        self.trace_answer("leave", &key, "window_closed", None);
                    }
                    continue;
                }
            };
            let refusal = if self.launches.iter().any(|launch| launch.key == key) {
                Some("the application is launching")
            } else if self.starting(&key, now) {
                Some("the application got a window less than 1.5 s ago (it is starting)")
            } else {
                None
            };
            if trace::on() {
                self.trace_answer("deflate", &key, "window_closed", refusal);
            }
            if refusal.is_some() {
                continue;
            }
            self.close_answers.retain(|answer| answer.key != key);
            self.close_answers
                .push(CloseAnswer::new(key, effect.close, last, response, now));
        }
        // Leaving with it the separator that only stood for the item.
        let separator_left = self.separator_at().is_none();
        for ghost in &mut leaving {
            ghost.leave.separator =
                separator_left && boundary.is_some_and(|boundary| ghost.from >= boundary);
            ghost.next = self
                .apps
                .get(ghost.leave.at)
                .map(|app| app.entry.key.clone());
        }
        // One ghost per application: the one under way gives way to the new one.
        self.ghosts.retain(|ghost| {
            !leaving
                .iter()
                .any(|new| new.leave.entry.key == ghost.leave.entry.key)
        });
        self.ghosts.append(&mut leaving);
    }

    /// Ends the answers whose time is over; whether one is still drawn. Nothing animates on a
    /// retracted Dock (the state still ends on time).
    fn advance_responses(&mut self, now: Instant) -> bool {
        self.focus_answers.retain(|answer| answer.running(now));
        self.close_answers.retain(|answer| answer.running(now));
        self.ghosts.retain(|ghost| ghost.leave.running(now));
        let animating = !(self.focus_answers.is_empty()
            && self.close_answers.is_empty()
            && self.ghosts.is_empty());
        animating && !self.hide.hidden
    }

    /// The animation of `action`, from where `spot` says the icon is drawn: the Effect's preset, a
    /// fade without it, nothing when Windows animations are off.
    fn vanish_for(&self, action: &DockAction, spot: Spot, now: Instant) -> Option<Vanish> {
        if self.reduced_motion {
            return None;
        }
        let (center, size) = match spot {
            Spot::Rest => {
                let index = self.rest_index(action.key())?;
                let capsule = (*self.capsule.borrow())?;
                let along = self.slot_centers.borrow().get(index).copied()?;
                let center = icon_center(self.options.edge, capsule.center(), along, 0.);
                (center, self.theme.icon)
            }
            Spot::Window { center, size } => (center, size),
            Spot::Screen { center, size } => (in_window(center, self.frame), size),
        };
        Some(Vanish {
            center,
            size,
            leaving: self.leaving(action, size > self.theme.icon + 0.5),
            started: now,
            effect: self.unpin_effect,
        })
    }

    /// The item `key` at rest in the Dock: itself, or the tile of the group it is in.
    fn rest_index(&self, key: &str) -> Option<usize> {
        self.apps.iter().position(|app| {
            app.entry.key == key || app.entry.items.iter().any(|item| item.key == key)
        })
    }

    /// What vanishes: a group tile comes apart, an application moved out of its group leaves it
    /// alone, anything else is an icon. `lifted`: the images drawn at the pickup size.
    fn leaving(&self, action: &DockAction, lifted: bool) -> Leaving {
        let tile = self
            .apps
            .iter()
            .find(|app| app.entry.key == action.key() && app.entry.is_group());
        match (action, tile) {
            (DockAction::MoveOut { key, .. }, _) => {
                Leaving::Group(vec![self.image_of(key, lifted)])
            }
            (_, Some(tile)) => Leaving::Group(
                tile.tile
                    .iter()
                    .map(|mini| {
                        mini.as_ref().map(|mini| {
                            if lifted {
                                mini.lifted.clone()
                            } else {
                                mini.rest.clone()
                            }
                        })
                    })
                    .collect(),
            ),
            (_, None) => Leaving::Icon(self.image_of(action.key(), lifted)),
        }
    }

    /// The icon of item `key`, in the Dock or in one of its groups.
    fn image_of(&self, key: &str, lifted: bool) -> Option<Arc<gpui::Image>> {
        let images = match self.apps.iter().find(|app| app.entry.key == key) {
            Some(app) => app.images.clone(),
            None => {
                let item = self
                    .apps
                    .iter()
                    .flat_map(|app| &app.entry.items)
                    .find(|item| item.key == key)?;
                self.loaded.get(&item.icon_key()?).cloned().flatten()
            }
        }?;
        Some(if lifted {
            images.lifted.clone()
        } else {
            images.rest.clone()
        })
    }

    /// Shows the result of `action` at once, as the core will have it, in a state held back during
    /// a gesture too. An application moved out of its group, and a pinned path (which the core
    /// names), wait for the core's snapshot.
    fn reflect(&mut self, action: &DockAction) {
        match action {
            DockAction::Ungroup { key, .. } => {
                let mut entries = self
                    .pending
                    .take()
                    .unwrap_or_else(|| self.apps.iter().map(|app| app.entry.clone()).collect());
                if let Some(at) = entries.iter().position(|group| &group.key == key) {
                    let items = entries[at].items.clone();
                    entries.splice(at..=at, items);
                }
                self.sync(entries);
            }
            DockAction::Unpin { key } => {
                // A running application stays among the open windows.
                if let Some(from) = self.apps.iter().position(|app| &app.entry.key == key) {
                    let entry = &self.apps[from].entry;
                    let stays = entry.is_application()
                        && !entry.windows.is_empty()
                        && self.applications.show == Show::All;
                    if stays {
                        self.apps[from].entry.pinned = false;
                        Self::group(self.applications.group_pinned, &mut self.apps, |app| {
                            app.entry.pinned
                        });
                    } else {
                        self.apps.remove(from);
                    }
                    self.shifts = vec![Transition::at_rest(0.); self.apps.len()];
                }
                if let Some(mut entries) = self.pending.take() {
                    entries.retain_mut(|received| {
                        if &received.key != key {
                            return true;
                        }
                        received.pinned = false;
                        received.is_application() && !received.windows.is_empty()
                    });
                    self.sync(entries);
                }
            }
            DockAction::MoveOut { .. }
            | DockAction::PinPath { .. }
            | DockAction::Launch { .. }
            | DockAction::JumpTask { .. } => {}
        }
    }

    /// The link the menus opened for this Dock send their commands on. An action of the
    /// Dock among them (unpin, move out of a group) goes through [`Dock::perform`], its animation
    /// starting at `spot`; anything else leaves on the popup link, as before. It lasts as long as
    /// the menu holds it.
    pub(crate) fn action_link(&self, spot: Spot, cx: &mut Context<Self>) -> Sender<Command> {
        let forward = crate::popup::link(self.surface.clone());
        let (sender, receiver) = std::sync::mpsc::channel::<Command>();
        // A thread blocks on the channel (no polling on the UI thread) and wakes the task below.
        let relay = Arc::new(std::sync::Mutex::new(Relay::default()));
        let waiting = Arc::clone(&relay);
        std::thread::spawn(move || {
            for command in receiver {
                Relay::push(&waiting, Some(command));
            }
            Relay::push(&waiting, None);
        });
        cx.spawn(async move |dock, cx| {
            while let Some(command) = Relay::next(&relay).await {
                let action = command
                    .reply
                    .is_none()
                    .then(|| DockAction::of_command(command.method, &command.params))
                    .flatten();
                let performed = action.is_some_and(|action| {
                    dock.update(cx, |dock, cx| {
                        dock.perform(action, spot, Instant::now());
                        cx.notify();
                    })
                    .is_ok()
                });
                if !performed {
                    let _ = forward.send(command);
                }
            }
        })
        .detach();
        sender
    }

    /// The gesture is over: nothing dragged, everything back at rest.
    fn end_drop_out(&mut self) {
        self.drag = None;
        self.pose = None;
        self.reset_group();
        self.shifts = vec![Transition::at_rest(0.); self.apps.len()];
        self.separator_shift = Transition::at_rest(0.);
        self.separator_leaving = false;
    }

    /// Releases the dragged item: its spring heads for the place it takes in the projected layout.
    /// Released while the grouping gesture is armed, it joins the target instead. Returns whether a
    /// drag was in progress.
    fn release(&mut self, now: Instant) -> bool {
        if let Some(from) = self.unpin_armed(now) {
            self.drop_out(from, now);
            return true;
        }
        let target = self.drag.as_ref().map(|drag| {
            let (projected, _) = self.projection(drag.from, drag.current);
            projected[drag.from] - self.centers()[drag.from]
        });
        let armed = self
            .drag
            .as_ref()
            .filter(|drag| !drag.dropping())
            .and(self.group.armed());
        let (ms, easing) = (self.group_ms(), self.organic.group_easing);
        let (Some(drag), Some(target)) = (&mut self.drag, target) else {
            return false;
        };
        drag.release_to(target);
        if armed.is_some() {
            self.drop_group = armed;
            self.settle.retarget(1., now, ms, easing);
        }
        true
    }

    fn pointer_up(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Files dropped from outside: the release is theirs, not a click.
        if self.drop_external(Instant::now()) {
            cx.notify();
            return;
        }
        let press = self.press.take();
        // A drag ends with its spring (or the grouping animation); otherwise it was a click.
        if !self.release(Instant::now())
            && let Some((index, _)) = press
        {
            // Threshold not crossed: a click, the item's command; that of a group or a folder opens
            // its Flyout, unless it was open at press time (the click closed it).
            let flyout = self
                .apps
                .get(index)
                .map(|app| (app.entry.is_group(), app.entry.kind == EntryKind::Folder));
            match flyout {
                Some((true, _)) => {
                    if !self.group_was_open {
                        self.open_group(index, window, cx);
                    }
                }
                Some((false, true)) => {
                    if !self.group_was_open {
                        self.open_folder(index, window, cx);
                    }
                }
                _ => {
                    let icon = self.tile_on_screen(index, window);
                    self.activate_from(index, Instant::now(), icon)
                }
            }
            if let Some(entries) = self.pending.take() {
                self.sync(entries);
            }
        }
        self.group_was_open = false;
        cx.notify();
    }

    /// Advances the spring by one frame and, once the drop has settled, reorders without a jump
    /// then persists the order. Measurements of the notification area: `--dock-tray-*` tokens,
    /// radius and item colors.
    fn tray_metrics(&self) -> crate::systray::Metrics {
        let theme = &self.theme;
        // Its marks are drawn on the tile of the items: where the text of the Dock would not read
        // on it, they take what does.
        let ink = shared_modules::tile_ink(theme);
        crate::systray::Metrics {
            size: theme.tray.0,
            icon: theme.tray.1,
            gap: theme.tray.2,
            // The cells are controls of a Module: the common shape and hover, never the
            // application tile's fill, transparent by default.
            radius: theme.common.radius.min(theme.tray.0 / 2.),
            hover: theme.common.hover,
            outline: Some(theme.focus.color),
            chevron_min: theme.tray.0 * 0.55,
            chevron_height: theme.tray.0,
            rule_height: theme.tray.0 * 0.62,
            window_edge: false,
            muted: if ink == theme.text {
                theme.letter
            } else {
                dock_theme::faded(ink, 0.6)
            },
            hairline: crate::dock_theme::ink(ink, loof_style::Rgba::new(1., 1., 1., 1.), 0.14),
            side: self.options.edge,
            raised: false,
            indicator: crate::dock_theme::ink(
                ink,
                loof_style::Rgba::new(0.925, 0.933, 0.949, 1.),
                0.55,
            ),
            motion: theme.drag,
            peak: self.magnification.scale_at(0.).max(1.),
            // The liquid lifts the area whole, without turning it; the wind leans each icon and
            // the chevron where it is painted, as on a Bar. Under reduced motion, or with
            // Windy off for the Dock, it is calm.
            wind: self.wind_now,
        }
    }

    /// Tracks the application that has focus; a change starts the slide from the old painted
    /// position, stretched according to the distance like `moveFocusInd`.
    fn follow_focus(&mut self, now: Instant) {
        let focused = self.apps.iter().position(|app| app.entry.focused.is_some());
        let key = focused.map(|index| self.apps[index].entry.key.clone());
        if key == self.focus_slide.key {
            return;
        }
        // The painted centres belong to the items as the last frame painted them: the two ends of
        // the slide are looked up there, by key. An icon that just appeared has no painted place
        // yet (nothing to slide from), and the list may have changed since.
        let painted = |key: &Option<String>| {
            let key = key.as_ref()?;
            let at = self
                .painted_keys
                .iter()
                .position(|painted| painted == key)?;
            self.slot_centers.borrow().get(at).copied()
        };
        let dx = match (painted(&self.focus_slide.key), painted(&key)) {
            (Some(from), Some(to)) => from - to,
            _ => 0.,
        };
        let focus = &self.theme.focus;
        let distance = dx.abs();
        self.focus_slide = FocusSlide {
            key,
            start: (distance >= 0.5 && focus.slide_ms > 0.).then_some(now),
            dx,
            stretch: (1. + distance * focus.stretch_force).min(focus.stretch_max),
            squash: (1. - distance * focus.squash_force).max(focus.squash_min),
            from_left: dx < 0.,
        };
    }

    fn advance(&mut self, now: Instant) -> bool {
        // The time of this frame, for what is moved by time and not by frames.
        let timed = self.liquid.as_mut().map(|liquid| liquid.begin(now));
        // First, so that geometry, pick, drag and material agree with what is painted.
        let styling = self.refresh_style(now);
        self.refresh_leaving(now);
        let presenting = self.refresh_presence(now);
        let mut waving = styling || presenting || self.advance_wave(now) || self.slide.running(now);
        // An icon unpinned (a group ungrouped) vanishes where it was drawn.
        match &self.vanish {
            Some(vanish) if vanish.running(now) => waving = true,
            Some(_) => self.vanish = None,
            None => {}
        }
        // An icon dropped into a group from outside, on its way to the tile.
        waving |= self.advance_carry(now);
        // A launched icon, until its window appears.
        waving |= self.advance_launches(now);
        // An icon that answers a click or a closed window.
        waving |= self.advance_responses(now);
        if self.drag.is_none() {
            // Paths dragged over a group from outside: its container opens, or closes back once they
            // moved away or were dropped.
            self.sync_merge(now);
            waving |= self.merge.running(now);
        }
        let stride = self.theme.stride();
        let centers = self.centers();
        let Some(drag) = &mut self.drag else {
            self.pose = None;
            // The liquid settles on its own once nothing disturbs it: no frame is asked for then.
            let floating = self.advance_body(now);
            return waving
                || floating
                || self.separator_shift.running(now)
                || self.shifts.iter().any(|shift| shift.running(now));
        };
        let (pose, settled) = drag.step_in(&self.organic, stride, &centers, timed);
        let (from, dropping, x) = (
            drag.from,
            drag.dropping(),
            centers.get(drag.from).copied().unwrap_or(0.) + drag.target_dx,
        );
        // Off the Dock for long enough: releasing unpins the item. Neither a reorder
        // nor a group then, and the others close the gap it leaves.
        let leaving = if dropping {
            None
        } else {
            self.track_unpin(now)
        };
        if leaving.is_some() {
            self.group.update(None, now, self.organic.group_dwell_ms);
            self.sync_merge(now);
            let pinned = self.apps[from].entry.pinned;
            if let Some(drag) = &mut self.drag {
                drag.current = from;
                drag.block = Some(pinned);
            }
        } else if !dropping {
            // Grouping gesture: resting over the centre of another item for the dwell switches
            // from reordering to grouping; moving away switches back.
            let over = self.group_hit(from, x);
            if gesture_trace::on() {
                let painted = self.slot_centers.borrow().clone();
                gesture_trace::line(format_args!(
                    "edge={:?} from={from} target_dx={:.1} pose_dx={:.1} x={x:.1} size={:.1} \
                     stride={:.1} centers={centers:?} painted={painted:?} over={over:?} \
                     allowed={} menu_open={} armed={:?} current={}",
                    self.options.edge,
                    self.drag.as_ref().map_or(0., |drag| drag.target_dx),
                    pose.dx,
                    self.theme.size(),
                    stride,
                    self.grouping_allowed(from),
                    self.menu_open(),
                    self.group.armed(),
                    self.drag.as_ref().map_or(from, |drag| drag.current),
                ));
            }
            self.group.update(over, now, self.organic.group_dwell_ms);
            self.sync_merge(now);
            if self.group.armed().is_some() {
                // Armed: the neighbours stop making room and return to their places, and the
                // drop would neither reorder nor change the block.
                let pinned = self.apps[from].entry.pinned;
                if let Some(drag) = &mut self.drag {
                    drag.current = from;
                    drag.block = Some(pinned);
                }
            } else {
                let slot = self.grouped_slot(from, x);
                // Over the centre of another item, waiting for the dwell: that item stays where
                // it is, under the dragged icon. Making room for the icon would move the target
                // away from the pointer and leave the grouping zone on the slot it left.
                let held = over.map(|target| {
                    let pinned = self.apps[target].entry.pinned;
                    (stay_beside(from, target), pinned)
                });
                if let Some(drag) = &mut self.drag {
                    match (held, slot) {
                        (Some((current, pinned)), slot) => {
                            drag.current = current;
                            drag.block = slot.map(|_| pinned);
                        }
                        (None, Some((current, block))) => {
                            drag.current = current;
                            drag.block = Some(block);
                        }
                        (None, None) => drag.block = None,
                    }
                }
                // An item makes room only once the dragged icon has gone past its whole grouping
                // zone, not at the halfway mark: between the two it would flee from the icon
                // that is trying to reach its centre (measured on a side Dock of small
                // icons: the zone was ±8 px and the switch at 22 px).
                if self.grouping_allowed(from) {
                    let half = self.theme.size() * GROUP_ENTER;
                    let passed = passed_slot(&centers, from, x, half);
                    let forward = x >= centers.get(from).copied().unwrap_or(x);
                    if let Some(drag) = &mut self.drag {
                        drag.current = if forward {
                            drag.current.min(passed)
                        } else {
                            drag.current.max(passed)
                        };
                    }
                }
            }
        }
        let pose = self.blend_merge(from, pose, now);
        // Dragged off the Dock, the icon follows the pointer toward the inside of the screen as far
        // as the window lets it, and eases back once released.
        let room = self.room_inside();
        let size = self.theme.size() * pose.scale;
        let pose = match &mut self.drag {
            Some(drag) => {
                drag.follow = if dropping {
                    // 0.7 per frame of a 60 Hz screen.
                    drag.follow
                        * timed.map_or(0.7, |dt| {
                            0.7f32.powf(dt * crate::dock_liquid::REFERENCE_FPS)
                        })
                } else {
                    follow_out(drag.out, room, size)
                };
                Pose {
                    dy: pose.dy - drag.follow,
                    ..pose
                }
            }
            None => pose,
        };
        // A released grouping gesture is done once its animation has played to the end.
        let settled = match self.drop_group {
            Some(_) => !self.merge.running(now) && !self.settle.running(now),
            None => settled,
        };
        let current = self.drag.as_ref().map_or(from, |drag| drag.current);
        let (projected, separator) = self.projection(from, current);
        let (pop_ms, pop_easing) = (self.organic.pop_ms, self.organic.pop_easing);
        // An item about to be unpinned leaves a gap the others close; a group stays (it is only
        // ungrouped).
        let gap = leaving.filter(|from| !self.apps[*from].entry.is_group());
        let targets: Vec<f32> = (0..self.apps.len())
            .map(|index| match gap {
                Some(from) => self.gap_shift(index, from),
                None => projected[index] - centers[index],
            })
            .collect();
        for (index, shift) in self.shifts.iter_mut().enumerate() {
            if index != from {
                shift.retarget(targets[index], now, pop_ms, pop_easing);
            }
        }
        // The separator slides toward its projected place; it stays in place if a block empties.
        let rest = self.place(self.apps.len(), self.separator_at()).1;
        match (gap, self.separator_at()) {
            (Some(from), Some(at)) => {
                // The last pinned item leaving empties the pinned block: the separator goes.
                let pinned = self.apps.iter().filter(|app| app.entry.pinned).count();
                self.separator_leaving = pinned <= 1;
                let shift = self.gap_shift(at, from);
                self.separator_shift
                    .retarget(shift, now, pop_ms, pop_easing);
            }
            _ => {
                self.separator_leaving = rest.is_some() && separator.is_none();
                if let (Some(rest), Some(separator)) = (rest, separator) {
                    self.separator_shift
                        .retarget(separator - rest, now, pop_ms, pop_easing);
                }
            }
        }
        self.pose = Some(pose);
        if settled && let Some(target) = self.drop_group {
            // Grouping: `dock.group` instead of a reorder, and the result shown at once.
            self.commit_group(from, target);
            self.reset_group();
            self.drag = None;
            self.pose = None;
            self.separator_shift = Transition::at_rest(0.);
            self.separator_leaving = false;
            if let Some(entries) = self.pending.take() {
                self.sync(entries);
            }
        } else if settled {
            // Crossing from one block to the other: the drop pins or unpins, like `blockAt`.
            let crossed = self.landing(from, current).filter(|pinned| {
                *pinned != self.apps[from].entry.pinned && !self.apps[from].entry.is_permanent()
            });
            reorder(&mut self.apps, from, current);
            if let Some(pinned) = crossed {
                let key = self.apps[current].entry.key.clone();
                self.send(
                    loof_ipc::dock::method::PIN,
                    serde_json::json!({ "app_key": key, "pinned": pinned }),
                );
                // Pinning reflected before the core's snapshot: otherwise the next render would
                // send the icon back to its original block.
                self.apps[current].entry.pinned = pinned;
                Self::group(self.applications.group_pinned, &mut self.apps, |app| {
                    app.entry.pinned
                });
            }
            self.drag = None;
            self.pose = None;
            self.reset_group();
            // Same order: the others end their way back, already headed for their places (they
            // open the slot of an item dropped from outside).
            if from != current || crossed.is_some() {
                self.shifts = vec![Transition::at_rest(0.); self.apps.len()];
                self.separator_shift = Transition::at_rest(0.);
            }
            self.separator_leaving = false;
            // Crossing the separator changes the rank even without changing the index: the core
            // keeps the former rank of an unpinned application in its order, and pinning it again
            // without the new order would put it back there.
            if from != current || crossed.is_some() {
                let listed: Vec<&str> =
                    self.apps.iter().map(|app| app.entry.key.as_str()).collect();
                let order = persisted_order(&self.received, &listed);
                self.send(
                    loof_ipc::dock::method::REORDER,
                    serde_json::json!({ "order": order }),
                );
            }
            if let Some(entries) = self.pending.take() {
                self.sync(entries);
            }
        }
        self.advance_body(now);
        true
    }

    /// The pointer along the row, in the frame of the content, while it moves the wave.
    fn wave_pointer(&self) -> Option<f32> {
        if crate::pick::active() {
            return None;
        }
        let inside = self.on_the_dock() || self.menu_open();
        match self.pointer {
            Some(x) if inside && self.drag.is_none() => Some(x - self.content_left()),
            _ => None,
        }
    }

    /// The liquid the Effect Liquid describes, or none: live, the water that moves goes on
    /// moving under the new physics, and a Dock that loses the Effect drops it.
    fn apply_liquid(&mut self, settings: Option<dock_theme::LiquidSettings>) {
        match (settings, self.liquid.as_mut()) {
            (None, _) => self.liquid = None,
            (Some(settings), Some(liquid)) => {
                liquid.retune(
                    settings.character,
                    settings.amount,
                    body_params(settings.physics),
                );
                liquid.set_highlights(settings.highlights);
            }
            (Some(settings), None) => {
                let mut liquid = loof_style::dock_body::DockBody::configured(
                    settings.character,
                    settings.amount,
                    body_params(settings.physics),
                );
                liquid.set_highlights(settings.highlights);
                self.liquid = Some(liquid);
            }
        }
        // The body lives in the state of the hill: there is one while there is a liquid, whether
        // the hill follows the icons or not ([`Self::apply_hill`] then gives it its shape).
        match (&self.liquid, &self.hill) {
            (Some(_), None) => self.hill = Some(dock_hill::State::new(0., 1., false)),
            (None, Some(state)) if !state.follows() => self.hill = None,
            _ => {}
        }
    }

    /// The hill of the outline, or none, as the magnification Effect sets it.
    /// With the Effect Liquid the state stays even when the outline does not follow the icons: the
    /// liquid body lives in it. Applied after [`Self::apply_liquid`].
    fn apply_hill(&mut self, magnification: Magnification) {
        let follow = magnification.follow;
        if !follow && self.liquid.is_none() {
            self.hill = None;
            return;
        }
        match self.hill.as_mut() {
            Some(state) => state.shape(magnification.margin, magnification.smoothness, follow),
            None => {
                self.hill = Some(dock_hill::State::new(
                    magnification.margin,
                    magnification.smoothness,
                    follow,
                ));
            }
        }
    }

    /// What the liquid does to the icon of item `index`: lift away from the screen edge (px) and
    /// tilt (degrees, clockwise on the screen), both nothing at rest, without the liquid and for
    /// the grabbed item. The lift never takes the icon, magnified, out of the window.
    fn floating(&self, index: usize) -> (f32, f32) {
        let Some(liquid) = &self.liquid else {
            return (0., 0.);
        };
        if self.drag.as_ref().is_some_and(|drag| drag.from == index) {
            return (0., 0.);
        }
        let read = liquid.floating(index);
        (read.lift, read.tilt_deg * tilt_sign(self.options.edge))
    }

    /// What the liquid does to the button of the Module in `slot` (its place among the Modules of
    /// the applications capsule): lift and tilt as [`Self::floating`], whether the wave enlarges
    /// it or not.
    fn floating_module(&self, slot: usize) -> (f32, f32) {
        let Some(liquid) = &self.liquid else {
            return (0., 0.);
        };
        let read = liquid.floating(self.apps.len() + slot);
        (read.lift, read.tilt_deg * tilt_sign(self.options.edge))
    }

    /// What the liquid does to the line between the pinned applications and the open ones.
    fn floating_separator(&self) -> (f32, f32) {
        let Some(liquid) = &self.liquid else {
            return (0., 0.);
        };
        let read = liquid.floating(self.apps.len() + self.modules.0.len() + self.modules.1.len());
        (read.lift, read.tilt_deg * tilt_sign(self.options.edge))
    }

    /// `element`, carried by the liquid: lifted away from the screen edge by `lift` and turned by
    /// `tilt` around its centre. Itself at rest.
    fn afloat(&self, element: gpui::AnyElement, lift: f32, tilt: f32) -> gpui::AnyElement {
        afloat(self.options.edge, element, lift, tilt)
    }

    /// Starts the auto-hide pointer watch (~60 Hz, like the tick of the former web host): the
    /// retracted Dock no longer receives GPUI events.
    /// Registers this Dock for auto-hide: it follows the turn of the cursor tracking
    /// instead of a loop of its own.
    fn watch(&mut self, cx: &mut Context<Self>) {
        if self.watching || self.options.auto_hide.is_none() {
            return;
        }
        self.watching = true;
        let dock = cx.entity().downgrade();
        AUTO_HIDE.with_borrow_mut(|docks| docks.push(dock));
    }

    /// The Dock Carve has selected stays out, wherever the pointer is: it comes back if it was
    /// retracted and never retracts while it is selected. True while it holds the Dock, which the
    /// pointer then has nothing to say about.
    fn hold_for_carve(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        if !crate::carve_focus::holds_open(self.surface.as_str()) {
            return false;
        }
        if self.hide.hold() {
            self.apply_hide(now, cx);
        }
        true
    }

    /// One auto-hide tick: pointer read in physical pixels, wake zone bounded to the Dock's screen
    /// and set against its real edge (`rcMonitor`), like the former web host.
    fn tick_hide(&mut self, cx: &mut Context<Self>) {
        let (Some(config), Some((left, top, right, bottom))) = (
            self.options.auto_hide,
            self.hwnd.and_then(crate::native::monitor_rect),
        ) else {
            return;
        };
        let now = Instant::now();
        // Under a fullscreen application on this screen, the edge must not bring the Dock back
        // over it: yielding the Z-order alone does not hold (the Dock was raised over a game).
        // The foreground watch is read directly, ahead of the Surface relaying it to `covered`;
        // another screen's surface keeps this tick running.
        self.handle_covered = self.covered || self.hwnd.is_some_and(crate::foreground::is_covered);
        if self.handle_covered {
            if self.hide.suspend() {
                self.apply_hide(now, cx);
            }
            return;
        }
        if self.hold_for_carve(now, cx) {
            return;
        }
        let mut cursor = windows::Win32::Foundation::POINT::default();
        // SAFETY: reading the cursor position into a local structure.
        if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor) }.is_err() {
            return;
        }
        let (x, y) = (cursor.x as f32, cursor.y as f32);
        let zone = RevealZone {
            monitor: (left as f32, top as f32, right as f32, bottom as f32),
            extent: self.reveal_extent() * self.scale,
            wake: config.wake_px.max(1) as f32,
            edge: self.options.edge,
        };
        let at_edge = zone.at_edge(x, y);
        // The geometry counts as much as the GPUI hover: the window is click-through outside the
        // capsules (no hover arrives there) and the side capsules have no hover of their own.
        let inside = zone.contains(x, y)
            || self.on_the_dock()
            || self.drag.is_some()
            // The poof of an icon just unpinned plays out before the Dock retracts.
            || self.vanish.is_some()
            || self.external.is_some()
            || self.carry.is_some()
            || self.flyout_drop.is_some()
            || self.press.is_some()
            || self.menu_open()
            || crate::preview::is_shown();
        if self.hide.tick(&config, inside, at_edge, now) {
            self.apply_hide(now, cx);
        }
        // The colour of the collapsed handle follows the pointer: a step up inside the revealed
        // zone, the motion shade while the dwell that wakes the Dock runs. Repainted only when it
        // changes.
        let handle_state = if self.hide.hidden {
            crate::dock_handle::state(zone.contains(x, y), self.hide.waking())
        } else {
            crate::dock_handle::State::Rest
        };
        if handle_state != self.handle_state {
            self.handle_state = handle_state;
            cx.notify();
        }
    }

    /// Slides the Dock to the auto-hide state that just flipped.
    fn apply_hide(&mut self, now: Instant, cx: &mut Context<Self>) {
        let target = if self.hide.hidden { 1. } else { 0. };
        self.slide
            .retarget(target, now, self.theme.hide_ms, self.theme.hide_easing);
        if self.hide.hidden {
            self.over_capsule = false;
            self.over_zone = false;
            self.over_item = None;
            self.over_module = None;
            crate::preview::schedule_hide();
        }
        if trace::on() {
            self.trace_context("auto-hide");
        }
        cx.notify();
    }

    /// Retargets the wave of each item: `--wave-duration` transition, or the relaxation of the
    /// pickup during a gesture (`beginDrag`). True as long as a transition is playing.
    fn advance_wave(&mut self, now: Instant) -> bool {
        let (duration, easing) = if self.drag.is_some() {
            (self.organic.relax_ms, self.organic.relax_easing)
        } else {
            (self.magnification.duration_ms, self.magnification.easing)
        };
        let targets: Vec<f32> = (0..self.apps.len())
            .map(|index| self.wave_target(index))
            .collect();
        let module_targets: Vec<f32> = self
            .module_centers()
            .into_iter()
            .map(|center| center.map_or(1., |center| self.wave_at(center)))
            .collect();
        let mut running = false;
        for (app, target) in self.apps.iter_mut().zip(targets) {
            app.wave.retarget(target, now, duration, easing);
            running |= app.wave.running(now);
        }
        for (wave, target) in self.module_waves.iter_mut().zip(module_targets) {
            wave.retarget(target, now, duration, easing);
            running |= wave.running(now);
        }
        let tray_targets = self.tray_wave_targets(now);
        running |= self
            .tray
            .retarget_waves(tray_targets, now, duration, easing);
        running
    }

    /// The wave each cell of the notification area aims at: its icons and its chevron are
    /// items of the Dock, each scaled at its own rest place in the capsule of the applications.
    /// Nothing for an area in a capsule of another zone, which carries no wave.
    fn tray_wave_targets(&self, now: Instant) -> Vec<(String, f32)> {
        use crate::bar::Module;
        let tray = |module: &Module| match module {
            Module::Systray(options) if self.module_shown(module) => Some(*options),
            _ => None,
        };
        // Rest start of the body of each module, as `module_centers` walks them.
        let mut found = None;
        let mut x = 0.;
        for (index, module) in self.modules.0.iter().enumerate() {
            x += self.ghost_length_at(Group::Before, index);
            if found.is_none() {
                found = tray(module).map(|options| (options, x));
            }
            x += self.module_width(module) * self.room(Group::Before, index);
        }
        let (_, trailing) = self.module_widths();
        let mut x = self.content_width() - trailing;
        for (index, module) in self.modules.1.iter().enumerate() {
            x += self.ghost_length_at(Group::After, index);
            if found.is_none() {
                found = tray(module).map(|options| (options, x + self.theme.gap));
            }
            x += self.module_width(module) * self.room(Group::After, index);
        }
        let Some((options, start)) = found else {
            return Vec::new();
        };
        let metrics = self.tray_metrics();
        let start = start + self.tray_inset(self.tray.width(options, &metrics, now));
        self.tray
            .wave_places(options, &metrics, now)
            .into_iter()
            .map(|(key, center, _)| (key, self.wave_at(start + center)))
            .collect()
    }

    /// The icon of an application that left the Dock with its last window, drawn where it stood
    /// while it deflates away, in a slot that closes up as its neighbours take its place. The
    /// slot is `room × (what it replaces + the gap)` long with a margin of minus the gap before it,
    /// so that it adds exactly that much to the row, and the row gets there like a row that lost an
    /// item; the icon (and the separator that went with it) are drawn over it at their own size.
    fn ghost(&self, ghost: &Ghost, theme: &Theme, now: Instant) -> gpui::AnyElement {
        let edge = self.options.edge;
        let (size, margin) = (theme.size(), theme.margin);
        let look = ghost.leave.pose(now);
        let room = ghost.leave.room(now);
        let separator = ghost_separator(theme, ghost);
        let image = || match &ghost.images {
            Some(images) => img(images.rest.clone())
                .size(px(theme.icon))
                .into_any_element(),
            None => icon_placeholder(theme, &ghost.leave.entry),
        };
        let frame = answered_icon(theme, size, &look, &theme.run.color, &|| {
            icon_frame(theme).child(image()).into_any_element()
        });
        // As large as the wave made it when the item left, and shrinking from there.
        let wave = ghost.wave;
        let icon = Transformed {
            // Shrinks about its centre, which stays where it was, and goes toward the edge.
            offset: crate::dock_launch::away_from_edge(
                edge,
                size * wave * (1. - look.scale) / 2. + look.lift,
            ),
            ..Transformed::from_edge(
                div()
                    .relative()
                    .size(px(size))
                    .opacity(look.opacity)
                    .child(frame),
                wave * look.scale,
                edge,
            )
        };
        #[cfg(test)]
        let icon = icon.tagged(format!("ghost:{}", ghost.leave.entry.key), look.opacity);
        // The slot begins where the row ended before the item, a gap earlier than the item did.
        // The magnified icon stands in the middle of the slot its item had, `size × wave` wide.
        let (gap, within) = (
            theme.gap,
            theme.gap + separator + margin + size * (wave - 1.) / 2.,
        );
        let rule = (separator > 0.).then(|| {
            div()
                .absolute()
                .shift_along(edge, gap)
                .shift_across(edge, 0.)
                .along(edge, theme.separator.width)
                .across(edge, size)
                .flex()
                .items_center()
                .justify_center()
                .opacity(room)
                .child(dock_theme::rule(&theme.separator, edge.lateral()))
        });
        let slot = div()
            .relative()
            .flex_none()
            .along(edge, ghost_length(theme, ghost, now, true))
            .across(edge, size)
            .slot_margins(edge, 0., margin, margin)
            .margin_before(edge, -gap)
            .children(rule)
            .child(
                div()
                    .absolute()
                    .shift_along(edge, within)
                    .shift_across(edge, 0.)
                    .child(icon),
            );
        // Painted over the capsule, like the items.
        deferred(slot).with_priority(1).into_any_element()
    }

    /// The item `index` in its slot while its place opens; as it is at rest.
    fn app_presented(
        &self,
        index: usize,
        element: gpui::AnyElement,
        theme: &Theme,
        now: Instant,
        holds: bool,
    ) -> gpui::AnyElement {
        let Some(app) = self.apps.get(index) else {
            return element;
        };
        let room = self.app_room(index);
        if room >= 1. && !app.presence.running(now) {
            return element;
        }
        // The shell's entrance owns the pose.
        let pose = if holds {
            module_presence::Pose {
                room,
                scale: 1.,
                opacity: 1.,
            }
        } else {
            module_presence::pose(app.presence.levels(now))
        };
        let body = theme.size() + 2. * theme.margin;
        self.open_slot(element, body, body, room, pose, theme, false)
    }

    /// The icon of an application unpinned with no window closing, drawn where it stood while its
    /// place closes and the neighbours glide: the slot of a [`Dock::ghost`], on the pose of
    /// the Modules.
    fn pin_ghost(&self, ghost: &PinGhost, theme: &Theme, now: Instant) -> gpui::AnyElement {
        let edge = self.options.edge;
        let (size, margin, gap) = (theme.size(), theme.margin, theme.gap);
        let pose = module_presence::pose(ghost.presence.levels(now));
        let image = match &ghost.images {
            Some(images) => img(images.rest.clone())
                .size(px(theme.icon))
                .into_any_element(),
            None => icon_placeholder(theme, &ghost.entry),
        };
        let wave = ghost.wave;
        let icon = Transformed {
            offset: crate::dock_launch::away_from_edge(edge, size * wave * (1. - pose.scale) / 2.),
            ..Transformed::from_edge(
                div()
                    .relative()
                    .size(px(size))
                    .opacity(pose.opacity)
                    .child(icon_frame(theme).child(image)),
                wave * pose.scale,
                edge,
            )
        };
        let within = gap + margin + size * (wave - 1.) / 2.;
        let slot = div()
            .relative()
            .flex_none()
            .along(edge, pin_length(theme, ghost, true))
            .across(edge, size)
            .slot_margins(edge, 0., margin, margin)
            .margin_before(edge, -gap)
            .child(
                div()
                    .absolute()
                    .shift_along(edge, within)
                    .shift_across(edge, 0.)
                    .child(icon),
            )
            // Cannot be touched: an overlay takes the pointer.
            .child(div().absolute().top_0().left_0().size_full().occlude());
        deferred(slot).with_priority(1).into_any_element()
    }

    /// Pick's box for a mark the applications draw on an icon: the dot of an open window, the focus
    /// indicator, the counter (`dock.modules.applications.indicators.<mark>`). It is tagged with the
    /// slot of the `applications` module in the Dock, not with the application the icon is of: the
    /// marks are the module's, set in its page. Nothing is built while Pick is off.
    fn pick_mark(&self, mark: gpui::AnyElement, name: &'static str) -> gpui::AnyElement {
        crate::pick::marked(mark, self.surface.as_str(), || {
            crate::pick::Spot::new(
                format!("dock.modules.applications.indicators.{name}"),
                self.declared.applications_instance(self.app_zone),
            )
        })
    }

    /// Opacity of the icon of item `index` while its application is idle: a pinned
    /// application with no window fades, unless it was just launched; the pointer does not light it.
    /// Nothing is read while the Theme leaves it at 1.
    fn idle_fade(&self, index: usize, now: Instant) -> f32 {
        self.idle_fade_of(&self.apps[index].entry, now)
    }

    /// The same for any entry as the Dock shows it, an application of a group among them.
    fn idle_fade_of(&self, entry: &Entry, now: Instant) -> f32 {
        let idle = self.theme.icon_idle_opacity;
        if idle >= 1. {
            return 1.;
        }
        crate::icon_idle::opacity(
            idle,
            crate::icon_idle::Presence {
                application: entry.is_application(),
                pinned: entry.pinned,
                window: !entry.windows.is_empty(),
                window_elsewhere: false,
                launching: self.lit.is_lit(&entry.key, now),
            },
        )
    }

    fn item(
        &self,
        index: usize,
        theme: &Theme,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let app = &self.apps[index];
        let edge = self.options.edge;
        let dragged = self.drag.as_ref().is_some_and(|drag| drag.from == index);
        // Off the Dock for long enough: the icon fades a little and a badge says what releasing
        // does (unpin, or ungroup a group).
        let leaving = dragged && self.unpin_armed(now).is_some();
        // `dy` runs toward the screen edge: the grab lifts the item into the screen
        // (`liftDirection`).
        let (dx, dy) = match (dragged, self.pose) {
            (true, Some(pose)) => (pose.dx, pose.dy),
            _ => (self.shifts[index].value(now), 0.),
        };
        let wave = app.wave.value(now);
        let size = theme.size();
        let group = app.entry.is_group();
        let attends = !dragged && self.attends(&app.entry);
        // How the icon tells that its application asks for attention: a halo, a swell, a
        // hop, a ring, a shake, a veil or a dot, from the moment it asked; a steady mark with
        // Windows animations off.
        let attention = if attends {
            self.attention_pose(&app.entry, now)
        } else {
            Default::default()
        };
        // Halo of a group tile: the colour of the call, pulsing like the halo of an icon.
        let attention_glow_blur = self.attention_glow.map_or(0., |glow| glow.blur);
        let group_glow = self
            .attention_glow
            .filter(|_| group && attention.glow > 0.)
            .map(|glow| loof_style::Rgba {
                a: glow.color.a * attention.glow,
                ..glow.color
            });
        // Target of the grouping gesture: its icon shrinks to a cell while a container grows around
        // it (a group's container grows to receive the dragged icon).
        let join = (!dragged && self.merge_target == Some(index))
            .then(|| self.merge.value(now))
            .filter(|progress| *progress > 0.)
            .map(|progress| {
                use crate::dock_group::{JoinCell, joining, slot_of, tile_slots};
                let grow = self.group_grow(progress, now);
                let cells: Vec<JoinCell> = if group {
                    tile_slots(&app.entry)
                        .into_iter()
                        .enumerate()
                        .map(|(slot_index, slot)| JoinCell {
                            slot,
                            image: app.tile.get(slot_index).cloned().flatten().map(|mini| {
                                if grow > 1.02 {
                                    mini.lifted.clone()
                                } else {
                                    mini.rest.clone()
                                }
                            }),
                        })
                        .collect()
                } else {
                    vec![JoinCell {
                        slot: slot_of(&app.entry),
                        image: app.images.as_ref().map(|images| images.rest.clone()),
                    }]
                };
                joining(theme, &cells, !group, progress, grow).into_any_element()
            });
        let frame = icon_frame(theme).child(match &app.images {
            // Target of the grouping gesture.
            _ if join.is_some() => join.expect("checked by the guard"),
            // A group wraps the icons of its applications in a container.
            _ if group => {
                let mut slots = crate::dock_group::tile_slots(&app.entry);
                // A cell lights up as soon as its application is clicked to launch.
                for slot in &mut slots {
                    slot.idle &= !self.lit.is_lit(&slot.key, now);
                }
                crate::dock_group::tile(theme, &slots, &app.tile, dragged || wave > 1.)
                    // The attention halo of a group: its container glows.
                    .when_some(group_glow, |tile, color| {
                        tile.shadow(vec![BoxShadow {
                            color: dock_theme::color(color).into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(attention_glow_blur),
                            spread_radius: px(0.),
                        }])
                    })
                    .into_any_element()
            }
            // Enlarged (pickup or wave), the icon starts from the ×`pickup_scale` image.
            Some(images) => img(if dragged || wave > 1. {
                images.lifted.clone()
            } else {
                images.rest.clone()
            })
            .size(px(theme.icon))
            .into_any_element(),
            // No icon yet: a folder or file glyph, otherwise the initial of the label.
            None => icon_placeholder(theme, &app.entry),
        });
        // Corner of the icon in the `.ic`: border then padding.
        let inner = theme.border.width + theme.padding;
        // `drop-shadow` of `.item.dragging .ic`: the blurred silhouette of the icon.
        let (drag_y, _, _) = DRAG_SHADOW;
        let silhouette = dragged
            .then(|| app.images.as_ref().and_then(|images| images.shadow.clone()))
            .flatten()
            .map(|(image, margin)| {
                img(image)
                    .absolute()
                    .left(px(inner - margin))
                    .top(px(inner - margin + drag_y))
                    .size(px(theme.icon + 2. * margin))
            });
        // `.item.attention .ic`: pulsing halo around the icon, outside a gesture.
        let glow = (attends && !group && attention.glow > 0.)
            .then(|| app.images.as_ref().and_then(|images| images.glow.clone()))
            .flatten()
            .map(|(image, margin)| {
                img(image)
                    .absolute()
                    .left(px(inner - margin))
                    .top(px(inner - margin))
                    .size(px(theme.icon + 2. * margin))
                    .opacity(attention.glow)
            });
        // A launched icon hops away from the screen edge, swells in a halo, rises, or has a ring
        // spread or an arc turn around it, until its window appears and its cycle ends, two at
        // least; then it settles.
        let launch = (!dragged)
            .then(|| self.launch_pose(&app.entry, now))
            .flatten()
            .unwrap_or_default();
        // The focus an application takes, a closed window of its application: the icon answers with
        // the animation the Effect chooses.
        // What the attention moves, swells or lights goes with the answers (a ring has its own
        // colour, the call's: it is drawn apart).
        let answer = if dragged {
            AnswerPose::REST
        } else {
            self.answer_pose(&app.entry.key, now).with(AnswerPose {
                ring: None,
                ..attention.pose
            })
        };
        let halo = self
            .app_response
            .filter(|_| launch.glow > 0.)
            .map(|effect| {
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .size(px(size))
                    .rounded(px(theme.radius))
                    .shadow(vec![BoxShadow {
                        color: dock_theme::color(loof_style::Rgba {
                            a: effect.color.a * launch.glow,
                            ..effect.color
                        })
                        .into(),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(1.5 * effect.launch_height()),
                        spread_radius: px(0.),
                    }])
            });
        // The ring of a Ripple, the arc of an Orbit: around the icon, in the colour of the Effect.
        let stroke = launch.ring.or(answer.ring);
        let ring = stroke
            .zip(self.app_response)
            .map(|(ring, effect)| launch_ring(theme, size, ring, effect.color));
        // The ring that tells attention, in the colour of the call.
        let attention_ring = attention
            .pose
            .ring
            .zip(self.app_response)
            .map(|(ring, effect)| launch_ring(theme, size, ring, effect.attention_color));
        // Tests only: the stroke that was really painted.
        #[cfg(test)]
        let ring_probe = stroke.or(attention.pose.ring).map(|ring| {
            let tag = app.entry.key.clone();
            gpui::canvas(|_, _, _| {}, move |_, (), _, _| probe::ring(&tag, ring))
                .absolute()
                .size_0()
        });
        #[cfg(test)]
        let ring = ring
            .into_iter()
            .chain(ring_probe.map(IntoElement::into_any_element));
        // `.ic` and what it casts, enlarged by the wave from their screen edge.
        let swell = wave * (1. + (launch.grow + answer.grow) / size.max(1.));
        // Deflating shrinks the icon about its centre, not about the screen edge it swells from.
        let recentre = size * swell * (1. - answer.scale) / 2.;
        let opacity = if leaving { 0.5 } else { 1. } * answer.opacity * self.idle_fade(index, now);
        // The dot of a Shrink to dot is the one of the open window; it follows the Effect's colour
        // for the answers that tint (Settings draws the same).
        let frame = if answer.veil > 0. || answer.collapse > 0. || answer.dissolved > 0. {
            answered_icon(theme, size, &answer, &theme.run.color, &|| {
                icon_frame(theme)
                    .child(plain_icon(theme, app))
                    .into_any_element()
            })
        } else {
            frame.into_any_element()
        };
        // The dot that tells attention sits on a corner of the icon and goes with it.
        let dot = (attention.dot > 0.)
            .then(|| {
                self.app_response
                    .map(|effect| attention_dot(edge, size, attention.dot, effect.attention_color))
            })
            .flatten();
        // The liquid under the icon lifts it and tilts it (the Liquid Effect); nothing without.
        let (float_lift, float_tilt) = if dragged {
            (0., 0.)
        } else {
            self.floating(index)
        };
        // The wind leans it too, about the middle of its base.
        let wind_tilt = if dragged { 0. } else { self.wind_tilt(index) };
        let (lift_x, lift_y) = crate::dock_launch::away_from_edge(
            edge,
            launch.lift + answer.lift + recentre + float_lift,
        );
        let (slide_x, slide_y) = crate::dock_launch::along_edge(edge, answer.slide);
        let icon = Transformed {
            offset: (lift_x + slide_x, lift_y + slide_y),
            tilt_deg: float_tilt + wind_tilt,
            ..Transformed::from_edge(
                div()
                    .relative()
                    .size(px(size))
                    .when(opacity < 1., |icon| icon.opacity(opacity))
                    .children(halo)
                    .children(ring)
                    .children(attention_ring)
                    .children(glow)
                    .children(silhouette)
                    .child(frame)
                    .children(dot),
                swell * answer.scale,
                edge,
            )
        };
        #[cfg(test)]
        let icon = icon.tagged(app.entry.key.clone(), opacity);
        // A file or a folder never runs: no indicator, no counter, whatever windows are named.
        let windows = if app.entry.kind == EntryKind::Application {
            app.entry.windows.len()
        } else {
            0
        };
        let (run, counter) = (&theme.run, &theme.counter);
        // Indicators keep their size but follow the magnified icon they are placed on.
        let (run_offset, run_along) = follow_wave(run.offset, run.along, wave);
        let (counter_offset, counter_along) = follow_wave(counter.offset, counter.along, wave);
        // And the liquid: what sits over the icon goes with it.
        let run_offset = follow_lift(run_offset, float_lift);
        let counter_offset = follow_lift(counter_offset, float_lift);
        let applications = self.applications;
        // `show_open_indicator` and `hide_open_indicator_when_focused` of the `applications`
        // module; the focused app's indicator goes when the focus slide has come far enough.
        let indicator = windows >= 1
            && applications.indicator
            && !(applications.hide_indicator_when_focused
                && app.entry.focused.is_some()
                && self
                    .focus_slide
                    .hides_open_indicator(&app.entry.key, &theme.focus, now));
        let body = div()
            .relative()
            .flex_none()
            .size(px(size))
            .child(icon)
            // `.run` then `.badge`: centered on the offset screen edge, placed on
            // the enlarged icon but at their rest size.
            .when(indicator, |item| {
                let dot = div()
                    .along(edge, run.width)
                    .across(edge, run.height)
                    .rounded(px(run.radius))
                    .bg(dock_theme::color(run.color))
                    .when(run.glow.a > 0., |dot| {
                        dot.shadow(vec![BoxShadow {
                            color: dock_theme::color(run.glow).into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(run.glow_blur),
                            spread_radius: px(0.),
                        }])
                    });
                item.child(
                    edge_row(size, run_offset, run.height, run_along, edge)
                        .child(self.pick_mark(dot.into_any_element(), "open-window")),
                )
            })
            .when(
                !group && applications.counts(windows, WindowCounter::Dots),
                |item| {
                    // `.badge.dots`: one dot per window, in a row centered on the anchor and
                    // oriented by the Theme from the Dock's axis.
                    let dots = &theme.dots;
                    let anchor_along = size / 2. + counter_along;
                    let anchor_across = if edge.near() {
                        -counter_offset
                    } else {
                        size + counter_offset
                    };
                    let toward_edge = if edge.near() { -1. } else { 1. };
                    item.children(
                        dot_centres(windows, dot_stride(dots), dots.angle)
                            .into_iter()
                            .map(|(along, out)| {
                                let dot = div()
                                    .absolute()
                                    .shift_along(edge, anchor_along + along - dots.width / 2.)
                                    .shift_across(
                                        edge,
                                        anchor_across + toward_edge * out - dots.height / 2.,
                                    )
                                    .along(edge, dots.width)
                                    .across(edge, dots.height)
                                    .rounded(px(counter.radius))
                                    .bg(dock_theme::color(dots.color));
                                self.pick_mark(dot.into_any_element(), "counter")
                            }),
                    )
                },
            )
            .when(
                !group && applications.counts(windows, WindowCounter::Number),
                |item| {
                    let h = counter.height();
                    let badge = div()
                        .min_w(px(h))
                        .h(px(h))
                        .px(px(counter.padding))
                        .rounded(px(counter.radius))
                        .bg(dock_theme::color(counter.background))
                        .text_color(dock_theme::color(counter.color))
                        .text_size(px(counter.text))
                        .when(counter.glow.a > 0., |badge| {
                            badge.shadow(vec![BoxShadow {
                                color: dock_theme::color(counter.glow).into(),
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(counter.glow_blur),
                                spread_radius: px(0.),
                            }])
                        })
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(windows.to_string());
                    item.child(
                        edge_row(size, counter_offset, h, counter_along, edge)
                            .child(self.pick_mark(badge.into_any_element(), "counter")),
                    )
                },
            )
            // `.focus-ind`: centered on the offset screen edge, above the other marks.
            .when(app.entry.focused.is_some(), |item| {
                let focus = &theme.focus;
                let (shift, scale, from_left) = self.focus_slide.pose(focus, now);
                let (left, y, width) =
                    focus_mark_place(focus, size, wave, edge, shift, scale, from_left);
                let y = if focus.offset < 0. {
                    y + if edge.near() { float_lift } else { -float_lift }
                } else {
                    y
                };
                let mark = div()
                    .absolute()
                    .shift_along(edge, left)
                    .shift_across(edge, y)
                    .along(edge, width)
                    .across(edge, focus.height)
                    .rounded(px(focus.radius))
                    .bg(dock_theme::color(focus.color))
                    .when(focus.glow.a > 0., |shape| {
                        shape.shadow(vec![BoxShadow {
                            color: dock_theme::color(focus.glow).into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(focus.glow_blur),
                            spread_radius: px(0.),
                        }])
                    });
                item.child(self.pick_mark(mark.into_any_element(), "focus"))
            });
        let body = if leaving {
            let scale = self.pose.map_or(1., |pose| pose.scale).max(0.5);
            body.child(leave_badge(theme, edge, size, scale, group, self.scale))
        } else {
            body
        };
        let body = if dragged {
            // Pickup and tilt of `.item.dragging`, around the center of the flat item.
            let pose = self.pose.unwrap_or(Pose {
                dx,
                dy,
                scale: 1.,
                tilt_deg: 0.,
            });
            Transformed::new(body, pose.scale, pose.tilt_deg).into_any_element()
        } else {
            // The entrance of the icon: faded and scaled about its centre, its marks with it.
            let (play, order) = self.entering;
            let pose = play.item(
                now,
                order.apps + index,
                loof_style::entrance::ItemKind::Icon,
            );
            if pose == loof_style::entrance::ItemPose::REST {
                body.into_any_element()
            } else {
                Transformed::new(body.opacity(pose.opacity), pose.scale, 0.).into_any_element()
            }
        };
        // Layout slot: `BASE × s` width of the wave, the neighbors shift. It also extends by
        // `(s - 1) × size` toward the inside of the screen without changing its margin box: its hit
        // area covers the enlarged icon, like the DOM hit-test of the transformed `.ic`, without
        // growing the capsule.
        let reach = size * (wave - 1.);
        let slot = div()
            .id(("dock-item", index))
            .relative()
            .flex_none()
            .along(edge, size * wave)
            .across(edge, size + reach)
            .shift_along(edge, dx)
            .shift_to_edge(edge, dy)
            .flex()
            .flow_across(edge)
            .items_center()
            .pack_edge(edge);
        let margin = theme.margin;
        let slot = slot.slot_margins(edge, margin, margin, margin - reach);
        // Painted center of the slot, read to anchor the fan of thumbnails on the icon.
        let centers = self.slot_centers.clone();
        let probe = canvas(
            move |bounds, _, _| {
                let mut centers = centers.borrow_mut();
                if centers.len() <= index {
                    centers.resize(index + 1, 0.);
                }
                centers[index] = along_of(edge, bounds.center());
            },
            |_, (), _, _| {},
        )
        .absolute()
        .left_0()
        .top_0()
        .size_full();
        let element = slot
            .child(probe)
            .child(body)
            // A group tile, a file and a folder have no thumbnails: their name on hover.
            .when(!app.entry.is_application(), |slot| {
                slot.tooltip(crate::dock_group::label_tooltip(
                    crate::dock_group::tile_name(&app.entry).to_owned(),
                ))
            })
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                this.hovered(index, *hovered, window, cx)
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, _| {
                    crate::preview::hide();
                    this.hover += 1;
                    if this.drag.is_none() {
                        this.press = Some((index, along_of(edge, event.position)));
                        this.press_across = across_of(edge, event.position);
                        // The Flyout of a group or a folder, if this tile has one and it is open.
                        this.group_was_open = this.apps.get(index).is_some_and(|app| {
                            app.entry
                                .flyout_owner(this.surface.as_ref())
                                .is_some_and(|owner| crate::popup::is_open_from(&owner))
                        });
                    }
                }),
            )
            // Middle click: closes every window of the app, like the menu's "Close".
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, _, _| {
                    crate::preview::hide();
                    this.hover += 1;
                    // Not on a group tile: it would close every application it holds.
                    if let Some(app) = this
                        .apps
                        .get(index)
                        .filter(|app| this.drag.is_none() && app.entry.is_application())
                    {
                        for id in &app.entry.windows {
                            this.send(
                                loof_ipc::dock::method::CLOSE,
                                serde_json::json!({ "id": id }),
                            );
                        }
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    // The item has its own menu: the capsule behind it offers Carve.
                    cx.stop_propagation();
                    crate::preview::hide();
                    this.hover += 1;
                    if this.drag.is_none() {
                        this.context_menu(index, event.position, window, cx);
                    }
                }),
            );
        // The items keep their place in the layout, but are painted after the rest of the
        // capsule: an enlarged or moved icon passes over what stands beside it.
        let priority = if dragged {
            3
        } else if self.over_item == Some(index) {
            2
        } else {
            1
        };
        deferred(element).with_priority(priority).into_any_element()
    }
}

/// The width of the separator that went with a leaving icon and the gap before it, `0.` when none
/// did.
fn ghost_separator(theme: &Theme, ghost: &Ghost) -> f32 {
    if ghost.leave.separator {
        theme.separator.width + theme.gap
    } else {
        0.
    }
}

/// What the slot of a leaving icon adds to the row at `now`: its room, which closes up from the
/// whole of what it replaces (the separator that went with it, the item and its margins, and the
/// gap that preceded it) down to nothing. Its margin of minus that gap cancels the gap of the row
/// before it, so the slot adds exactly this length, no more.
///
/// `drawn`: as the row draws it, the icon still as magnified by the wave as it was when it left;
/// otherwise at rest, like the centres of the rest layout (which the wave never widens).
fn ghost_length(theme: &Theme, ghost: &Ghost, now: Instant, drawn: bool) -> f32 {
    let wave = if drawn { ghost.wave } else { 1. };
    let whole = ghost_separator(theme, ghost) + theme.size() * wave + 2. * theme.margin;
    ghost.leave.room(now) * (whole + theme.gap)
}

/// What the slot of an icon that left with no window closing adds to the row: its room, over
/// the item and its margins and the gap before it, like [`ghost_length`].
fn pin_length(theme: &Theme, ghost: &PinGhost, drawn: bool) -> f32 {
    let wave = if drawn { ghost.wave } else { 1. };
    ghost.room * (theme.size() * wave + 2. * theme.margin + theme.gap)
}

/// The frame of an item's icon: its fill, border and shadow, at the size of an item.
/// The ring a launch draws around the icon of `size` (Effect gloof-dock-app-response), in the
/// Effect's `color`: a Ripple's closed ring is one bordered outline, as round as the icon plus how far
/// it has spread; an Orbit's arc is a chain of small round quads along that outline, since a vector
/// path is not reliable in the windows of the shell and quads follow the transform of the
/// icon. Nothing but quads, nothing decoded, nothing blurred.
fn launch_ring(
    theme: &Theme,
    size: f32,
    ring: loof_style::motion::Ring,
    color: loof_style::Rgba,
) -> gpui::AnyElement {
    let tint = |opacity: f32| {
        dock_theme::color(loof_style::Rgba {
            a: color.a * opacity.clamp(0., 1.),
            ..color
        })
    };
    if ring.closed() {
        let outer = size + 2. * ring.outset;
        return div()
            .absolute()
            .left(px(-ring.outset))
            .top(px(-ring.outset))
            .size(px(outer))
            .rounded(px(theme.radius + ring.outset))
            .border(px(ring.thickness.min(outer / 2.)))
            .border_color(tint(ring.opacity))
            .into_any_element();
    }
    let marks: Vec<loof_style::motion::Mark> =
        loof_style::motion::arc_marks(ring, size, theme.radius).collect();
    let diameter = ring.thickness;
    gpui::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            for mark in &marks {
                let tint = dock_theme::color(loof_style::Rgba {
                    a: color.a * mark.alpha,
                    ..color
                });
                window.paint_quad(
                    gpui::fill(
                        gpui::Bounds::new(
                            point(
                                bounds.origin.x + px(mark.x - diameter / 2.),
                                bounds.origin.y + px(mark.y - diameter / 2.),
                            ),
                            gpui::size(px(diameter), px(diameter)),
                        ),
                        tint,
                    )
                    .corner_radii(px(diameter / 2.)),
                );
            }
        },
    )
    .absolute()
    .left_0()
    .top_0()
    .size(px(size))
    .into_any_element()
}

/// The dot that tells attention (a Dot): a small disc of the colour of the call on the corner of
/// an icon `size` px wide, the one away from the screen edge (the top right of an icon of a Dock at
/// the bottom, the top left on a Dock at the right edge), `opacity` as it blinks, with a thin dark
/// outline so that it reads on any icon.
fn attention_dot(edge: Edge, size: f32, opacity: f32, color: loof_style::Rgba) -> gpui::AnyElement {
    let diameter = (loof_style::motion::ATTENTION_DOT_SIZE * size)
        .round()
        .max(4.);
    let outline = 1.;
    let (left, top) = match edge {
        Edge::Bottom | Edge::Left => (size - diameter, 0.),
        Edge::Top => (size - diameter, size - diameter),
        Edge::Right => (0., 0.),
    };
    let opacity = opacity.clamp(0., 1.);
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .size(px(diameter))
        .rounded_full()
        .border(px(outline))
        .border_color(dock_theme::color(loof_style::Rgba::new(
            0.03,
            0.035,
            0.04,
            0.55 * opacity,
        )))
        .bg(dock_theme::color(loof_style::Rgba {
            a: color.a * opacity,
            ..color
        }))
        .into_any_element()
}

/// The image of an application icon at rest, or its placeholder: what an icon frame holds.
fn plain_icon(theme: &Theme, app: &DockApp) -> gpui::AnyElement {
    // A group tile is the frame of its icons (a veil of a Breathe lights it up whole).
    if app.entry.is_group() {
        let slots = crate::dock_group::tile_slots(&app.entry);
        return crate::dock_group::tile(theme, &slots, &app.tile, false).into_any_element();
    }
    match &app.images {
        Some(images) => img(images.rest.clone())
            .size(px(theme.icon))
            .into_any_element(),
        None => icon_placeholder(theme, &app.entry),
    }
}

/// The icon `make` draws, `size` px wide, under the channels of an answer that no transform
/// carries: a white veil (Light up), the tiles of a Dissolve that are gone, a Shrink to dot that
/// turns
/// the icon into the dot of its window (a disc in `dot`, as round as `pose.round` says, taking the
/// place of the icon as `pose.collapse` rises). Opacity, size and move are the caller's.
fn answered_icon(
    theme: &Theme,
    size: f32,
    pose: &AnswerPose,
    dot: &loof_style::Rgba,
    make: &dyn Fn() -> gpui::AnyElement,
) -> gpui::AnyElement {
    let mut layer = div().relative().size(px(size));
    if pose.dissolved > 0. {
        // Sixteen clipped copies of the icon, each fading and drifting in its turn.
        let grid = loof_style::motion::DISSOLVE_GRID;
        let cell = size / grid as f32;
        for index in 0..grid * grid {
            let tile = loof_style::motion::dissolve_tile(pose.dissolved, index, size);
            if tile.alpha <= 0.004 {
                continue;
            }
            let (x, y) = ((index % grid) as f32 * cell, (index / grid) as f32 * cell);
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(x + tile.dx))
                    .top(px(y + tile.dy))
                    .size(px(cell))
                    .overflow_hidden()
                    .opacity(tile.alpha)
                    .child(
                        div()
                            .absolute()
                            .left(px(-x))
                            .top(px(-y))
                            .size(px(size))
                            .child(make()),
                    ),
            );
        }
    } else if pose.collapse > 0. {
        // The icon gives way to the dot as it collapses.
        layer = layer.child(
            div()
                .absolute()
                .size(px(size))
                .opacity((1. - pose.collapse * 1.6).clamp(0., 1.))
                .child(make()),
        );
    } else {
        layer = layer.child(make());
    }
    if pose.collapse > 0. {
        let radius = theme.radius + (size / 2. - theme.radius) * pose.round.clamp(0., 1.);
        layer = layer.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .size(px(size))
                .rounded(px(radius))
                .bg(dock_theme::color(loof_style::Rgba {
                    a: dot.a * pose.collapse.clamp(0., 1.),
                    ..*dot
                })),
        );
    }
    if pose.veil > 0. {
        layer = layer.child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .size(px(size))
                .rounded(px(theme.radius))
                .bg(dock_theme::color(loof_style::Rgba::new(
                    1.,
                    1.,
                    1.,
                    pose.veil.clamp(0., 1.),
                ))),
        );
    }
    layer.into_any_element()
}

/// `frame` in the tile of the items (`dock.items.*`: background, border, radius and shadow), drawn
/// `scale` times its rest size: 1, except for a content laid at the size the wave gives it.
fn tiled(frame: gpui::Div, theme: &Theme, scale: f32) -> gpui::Div {
    frame
        .rounded(px(theme.radius * scale))
        .border(px(theme.border.width * scale))
        .border_color(dock_theme::color(theme.border.color))
        .bg(dock_theme::color(theme.fill))
        // Outside the tile only: a translucent fill is not darkened by its shadow.
        .when(theme.shadow.color.a > 0., |frame| {
            frame.loof_outer_shadow().shadow(vec![BoxShadow {
                color: dock_theme::color(theme.shadow.color).into(),
                offset: point(px(theme.shadow.x * scale), px(theme.shadow.y * scale)),
                blur_radius: px(theme.shadow.blur * scale),
                spread_radius: px(theme.shadow.spread * scale),
            }])
        })
}

/// The border of a frame whose items may stand out of it, as its first child: GPUI paints the
/// border of an element after its children, so the line would cross a magnified icon. The frame
/// keeps the same `widths` (top, right, bottom, left) for its layout, in a transparent colour, and
/// this covers its border box: an inset counts from the inside of the border.
fn under_border(widths: [f32; 4], radii: [f32; 4], color: gpui::Rgba) -> gpui::Div {
    let [top, right, bottom, left] = widths;
    let [top_left, top_right, bottom_right, bottom_left] = radii;
    div()
        .absolute()
        .top(px(-top))
        .right(px(-right))
        .bottom(px(-bottom))
        .left(px(-left))
        .border_t(px(top))
        .border_r(px(right))
        .border_b(px(bottom))
        .border_l(px(left))
        .rounded_tl(px(top_left))
        .rounded_tr(px(top_right))
        .rounded_br(px(bottom_right))
        .rounded_bl(px(bottom_left))
        .border_color(color)
}

fn icon_frame(theme: &Theme) -> gpui::Div {
    tiled(div(), theme, 1.)
        .size(px(theme.size()))
        .p(px(theme.padding))
        .flex()
        .items_center()
        .justify_center()
}

/// What an item shows while it has no icon: a glyph for a folder or a file, otherwise the initial
/// of its label.
fn icon_placeholder(theme: &Theme, entry: &Entry) -> gpui::AnyElement {
    match crate::dock_folder::glyph(entry.kind, theme.icon * 0.7, theme.letter) {
        Some(glyph) => glyph.into_any_element(),
        None => div()
            .text_size(px(theme.icon * 0.43))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(dock_theme::color(theme.letter))
            .child(
                entry
                    .label
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string(),
            )
            .into_any_element(),
    }
}

/// What releasing an icon dragged off the Dock does, as a badge on the side of the icon that faces
/// the inside of the screen: a pushpin crossed out (unpin) or a broken chain (ungroup a group). The
/// icon is drawn `scale` times larger: the badge is drawn that much smaller so it keeps its own size,
/// rasterized at the screen's `pixels` per logical pixel.
fn leave_badge(
    theme: &Theme,
    edge: Edge,
    size: f32,
    scale: f32,
    group: bool,
    pixels: f32,
) -> gpui::Div {
    const SIDE: f32 = 22.;
    let counter = &theme.counter;
    let disc = loof_style::Rgba {
        a: counter.background.a.max(0.92),
        ..counter.background
    };
    let image = crate::glyphs::leave_badge(group, disc, counter.color, SIDE, pixels * scale);
    let (side, gap) = (SIDE / scale, 4. / scale);
    let (left, top) = match edge {
        Edge::Bottom => ((size - side) / 2., -(side + gap)),
        Edge::Top => ((size - side) / 2., size + gap),
        Edge::Left => (size + gap, (size - side) / 2.),
        Edge::Right => (-(side + gap), (size - side) / 2.),
    };
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .size(px(side))
        .child(img(image).size(px(side)))
}

/// Records the bounds of its parent, the capsule of the applications, in the window.
/// How far beyond the Dock the hand can stray before the wave falls, in px: the owner asked
/// for a few pixels, so that leaving an icon is not a cliff.
const EXIT_MARGIN: f32 = 4.;

/// `capsule` reaching `reach` px toward the inside of the screen from `edge`, and `margin` px
/// longer at both ends along it. The side of the screen edge does not move.
fn exit_bounds(
    capsule: gpui::Bounds<gpui::Pixels>,
    edge: Edge,
    reach: f32,
    margin: f32,
) -> gpui::Bounds<gpui::Pixels> {
    let (mut left, mut top) = (f32::from(capsule.left()), f32::from(capsule.top()));
    let (mut right, mut bottom) = (f32::from(capsule.right()), f32::from(capsule.bottom()));
    match edge {
        Edge::Bottom => top -= reach,
        Edge::Top => bottom += reach,
        Edge::Left => right += reach,
        Edge::Right => left -= reach,
    }
    if edge.lateral() {
        top -= margin;
        bottom += margin;
    } else {
        left -= margin;
        right += margin;
    }
    gpui::Bounds::from_corners(
        gpui::point(px(left), px(top)),
        gpui::point(px(right), px(bottom)),
    )
}

fn capsule_probe(bounds: Rc<RefCell<Option<gpui::Bounds<gpui::Pixels>>>>) -> impl IntoElement {
    canvas(
        move |area, _, _| *bounds.borrow_mut() = Some(area),
        |_, (), _, _| {},
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// The physics of the liquid body for the four settings of the Effect Liquid: the same
/// stiffness, wave speed, damping and smoothing, held within the bounds of the body.
fn body_params(physics: loof_style::fluid::SurfaceParams) -> loof_style::body::BodyParams {
    loof_style::body::BodyParams::from_controls(
        physics.stiffness,
        physics.wave_speed(),
        physics.damping,
        physics.smoothing,
    )
}

/// Which way an icon turns on the screen (clockwise is positive, like CSS `rotate()`) when the
/// liquid rises toward the end of the row (right, or down on a side Dock) by a positive tilt: the
/// end of the icon that is further along goes away from the screen edge.
fn tilt_sign(edge: Edge) -> f32 {
    match edge {
        Edge::Bottom | Edge::Left => -1.,
        Edge::Top | Edge::Right => 1.,
    }
}

/// Does an item `span` px along the edge, of tiles `size` px, turn whole with the liquid and the
/// wind, like an icon? A longer one (a clock, a weather in a row) stays upright, and only
/// its glyphs lean in the wind.
pub(crate) fn turns_whole(span: f32, size: f32) -> bool {
    span <= size * 1.5
}

/// `element`, carried by the liquid of a Dock on `edge`: see [`Dock::afloat`].
fn afloat(edge: Edge, element: gpui::AnyElement, lift: f32, tilt: f32) -> gpui::AnyElement {
    if lift == 0. && tilt == 0. {
        return element;
    }
    Transformed {
        offset: crate::dock_launch::away_from_edge(edge, lift),
        ..Transformed::new(element, 1., tilt)
    }
    .into_any_element()
}

/// Edge offset of an indicator of an icon the liquid lifts by `lift`: it goes with the icon,
/// whether it sits over it or in the band between it and the screen edge.
fn follow_lift(offset: f32, lift: f32) -> f32 {
    offset - lift
}

/// Edge and along-edge offsets of an item indicator on an icon magnified `wave` times from the
/// middle of its screen edge. What lies over the icon follows it: the along-edge offset and a
/// negative (into the icon) edge offset grow with it. The band between the icon and the screen edge
/// does not grow, so a positive edge offset stays as it is.
fn follow_wave(offset: f32, along: f32, wave: f32) -> (f32, f32) {
    let offset = if offset < 0. { offset * wave } else { offset };
    (offset, along * wave)
}

/// Place of the focus indicator (`.focus-ind`) in an item of `size` whose icon the wave magnifies
/// `wave` times from its screen edge: `(along, across, width)` from the item's top-left corner.
/// Like the other indicators it keeps its rest size and follows the icon it is placed on;
/// `shift`, `stretch` and `from_left` are the pose of its slide between applications.
fn focus_mark_place(
    focus: &dock_theme::Focus,
    size: f32,
    wave: f32,
    edge: Edge,
    shift: f32,
    stretch: f32,
    from_left: bool,
) -> (f32, f32, f32) {
    let (offset, along) = follow_wave(focus.offset, focus.along, wave);
    let width = focus.width * stretch;
    let left = (size - focus.width) / 2. + along + shift;
    let left = if from_left {
        left
    } else {
        left + focus.width - width
    };
    let across = if edge.near() {
        -offset - focus.height / 2.
    } else {
        size + offset - focus.height / 2.
    };
    (left, across, width)
}

/// Distance between the centres of two neighbouring dots: the gap, and what a dot takes in the
/// direction of the row (its width along the Dock, its height in a column, in between when tilted).
fn dot_stride(dots: &dock_theme::Dots) -> f32 {
    let (sin, cos) = dots.angle.to_radians().sin_cos();
    (dots.width * cos).hypot(dots.height * sin) + dots.gap
}

/// Centres of `count` dots spaced by `stride`, relative to the anchor: `(along, toward_edge)`.
/// The row is centred on the anchor and turned by `angle` degrees from the Dock axis; a positive
/// angle tilts its end (the last dot, toward the end of the axis) toward the screen edge.
fn dot_centres(count: usize, stride: f32, angle: f32) -> Vec<(f32, f32)> {
    let (sin, cos) = angle.to_radians().sin_cos();
    let middle = (count as f32 - 1.) / 2.;
    (0..count)
        .map(|index| {
            let distance = (index as f32 - middle) * stride;
            (distance * cos, distance * sin)
        })
        .collect()
}

/// Absolute row of thickness h whose midline is at offset beyond the item's screen edge,
/// shifted by `along` along it: replaces `left:50%` +
/// `translate(calc(-50% + along), ±50%)`.
fn edge_row(size: f32, offset: f32, h: f32, along: f32, edge: Edge) -> gpui::Div {
    let across = if edge.near() {
        -offset - h / 2.
    } else {
        size + offset - h / 2.
    };
    div()
        .absolute()
        .shift_along(edge, along)
        .along(edge, size)
        .shift_across(edge, across)
        .across(edge, h)
        .flex()
        .flow_along(edge)
        .justify_center()
        .items_center()
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render dock");
        // The Gloofy frames the last frame replaced leave the atlas, and the covers forgotten leave
        // GPUI.
        self.content.gloofy_frames.release(window, cx);
        crate::image_release::drain(window, cx);
        // Its tooltips wear the Flyout's ink.
        crate::popup_theme::draw_on(crate::popup_theme::Kind::Flyout);
        // Before anything reads the Theme: a style change in flight shows its value of this frame.
        self.refresh_style(Instant::now());
        self.fading = self.material_fade(Instant::now());
        self.rescale(window.scale_factor(), cx);
        let edge = self.options.edge;
        let viewport = window.viewport_size();
        self.width = along_of(edge, point(viewport.width, viewport.height));
        self.frame = window.bounds();
        self.hwnd = crate::native::hwnd_of(window);
        if let Some(hwnd) = self.hwnd {
            let reach = self.reach(viewport);
            crate::native::set_reach(hwnd, reach.map(|reach| (reach, window.scale_factor())));
        }
        self.watch(cx);
        self.start_clock(cx);
        self.measure_clocks(window);
        self.wake_lit(cx);
        let now = Instant::now();
        // The wind of this frame, on the clock the glass reads, where the window stands on
        // the screen: a gust leans the icons as its front crosses the glass under them.
        self.wind_now = crate::wind_lean::Gust::over(self.wind(now), window);
        self.wind_middle = 0.5
            * f32::from(if edge.lateral() {
                viewport.width
            } else {
                viewport.height
            });
        // Wave kept under a context menu: tracked until it closes so that it can fall back.
        let menu_wave = self.menu_open()
            && !self.over_capsule
            && self.over_item.is_none()
            && self.apps.iter().any(|app| app.wave.to != 1.);
        self.follow_focus(now);
        let focus_sliding = self.focus_slide.running(&self.theme.focus, now);
        let tray_animating = self.tray.animating(now);
        let transition = self.advance(now);
        self.publish_icons(window);
        // The entrance of this frame: the capsules slide from the edge and fade in, then
        // each item comes in turn along the edge.
        let order = self.entrance_order();
        let play = self
            .entrance
            .play(order.count, crate::entrance::DOCK_TRAVEL);
        self.entering = (play, order);
        let entering = play.running(now);
        let plate = play.plate(now);
        if trace::on() {
            self.trace_frame(now);
        }
        let attention = self.attention_shown();
        if !attention {
            // No icon tells attention (any more): the wake-up planned for its next beat is not needed.
            self.attention_wake = None;
        }
        if crate::frame_trace::FrameTrace::enabled() {
            let label = format!("dock {}", self.surface);
            self.frame_trace.record(
                &label,
                now,
                &[
                    ("transition", transition),
                    ("attention", attention),
                    ("wave under menu", menu_wave),
                    ("focus sliding", focus_sliding),
                    ("systray", tray_animating),
                    ("covered", self.covered),
                ],
            );
        }
        if !self.covered {
            if transition || menu_wave || focus_sliding || tray_animating || entering {
                window.request_animation_frame();
            } else if attention && !self.hide.hidden {
                // Only attention plays: a breathing animation (halo, swelling, veil, dot) does not
                // need the screen's cadence, nor to recompute the Dock 144 times per
                // second: 30 frames per second. A beat (jump, shake, ring) asks for the screen's
                // frames during the half second it lasts, then the rest that follows it asks for
                // nothing until the next beat (a single wake-up); a fixed mark (reduced motion) and
                // a retracted Dock ask for none.
                match self.attention_clock(now) {
                    AttentionClock::Beat => window.request_animation_frame(),
                    AttentionClock::Breath => self.schedule_attention_wake(ATTENTION_FRAME, cx),
                    AttentionClock::Wake(delay) => self.schedule_attention_wake(delay, cx),
                    AttentionClock::Still => {}
                }
            }
            if self.wind_now.blows() && !self.hide.hidden {
                self.schedule_wind_wake(cx);
            }
        }
        let theme = self.theme.clone();
        let this = cx.entity().downgrade();
        // The items this frame paints, for the places `slot_centers` will hold.
        if self
            .painted_keys
            .iter()
            .map(String::as_str)
            .ne(self.apps.iter().map(|app| app.entry.key.as_str()))
        {
            self.painted_keys = self.apps.iter().map(|app| app.entry.key.clone()).collect();
        }
        let mut items = Vec::with_capacity(self.apps.len() + 1);
        let separator = self.separator_at();
        let leading = self.modules.0.len();
        let surface = self.surface.as_str().to_owned();
        // The frames this Dock draws are tracked again below: a frame it no longer draws is gone.
        crate::carve_sweep::begin_frame(&surface);
        // Pick names a module by its zone and its place in the declaration, like the Bar's.
        let declared = crate::pick::tracking().then(|| self.declared.clone());
        let app_zone = self.app_zone;
        let pick_module = |element, slot: usize, module: &crate::bar::Module| {
            crate::pick::marked(element, &surface, || {
                crate::pick::Spot::new(
                    crate::pick::module_node(module, crate::pick::Object::Dock),
                    declared
                        .as_ref()
                        .map(|declared| declared.instance(app_zone, leading, slot)),
                )
            })
        };
        // Each shown module wears its pose of the entrance, at its place in the visual order.
        let posed = |element, at: &mut usize, module: &crate::bar::Module| {
            let pose = play.item(now, *at, module.entrance_kind());
            *at += 1;
            crate::entrance::posed(element, pose, true)
        };
        let holds = self.entrance_holds(now);
        let mut at = order.leading;
        for (slot, module) in self.modules.0.clone().iter().enumerate() {
            items.extend(self.ghost_items(Group::Before, slot, &theme, now, holds, cx));
            if !self.module_shown(module) {
                continue;
            }
            let element = self.layout_module(slot, module, &theme, now, cx);
            let element = posed(element, &mut at, module);
            let element = self.with_module_menu(element, slot, module, cx);
            let element = self.presented(Group::Before, slot, module, element, &theme, now, holds);
            items.push(pick_module(element, slot, module));
        }
        let end = self.modules.0.len();
        items.extend(self.ghost_items(Group::Before, end, &theme, now, holds, cx));
        for index in 0..self.apps.len() {
            // Optional separator between the block of pinned applications and the open ones: a
            // child of the flow, like the Separator module of `dock.html`, so motionless during a
            // drag and pushed aside by the wave.
            if separator == Some(index) {
                let shift = self.separator_shift.value(now);
                let (lift, tilt) = self.floating_separator();
                // The wind leans it with the icon after it.
                let tilt = tilt + self.wind_tilt(index);
                items.push(centered(
                    self.afloat(
                        rule(&theme.separator, edge.lateral())
                            .relative()
                            .shift_along(edge, shift)
                            .when(self.separator_leaving, |rule| rule.opacity(0.))
                            .into_any_element(),
                        lift,
                        tilt,
                    ),
                ));
            }
            // The icons that left the Dock at this place, closing up.
            for ghost in self.ghosts.iter().filter(|ghost| ghost.leave.at == index) {
                items.push(self.ghost(ghost, &theme, now));
            }
            // Those that were unpinned, closing their place.
            for ghost in self
                .pin_ghosts
                .iter()
                .filter(|ghost| !holds && ghost.at == index)
            {
                items.push(self.pin_ghost(ghost, &theme, now));
            }
            let item = self.item(index, &theme, now, cx);
            // The Customize key over an icon opens the menu of the `applications` module.
            let item = self.with_applications_menu(item, cx);
            let item = self.app_presented(index, item, &theme, now, holds);
            let key = &self.apps[index].entry.key;
            items.push(crate::pick::marked(item, &surface, || {
                crate::pick::Spot::new("dock.items", Some(key.clone()))
            }));
        }
        for ghost in self
            .ghosts
            .iter()
            .filter(|ghost| ghost.leave.at >= self.apps.len())
        {
            items.push(self.ghost(ghost, &theme, now));
        }
        for ghost in self
            .pin_ghosts
            .iter()
            .filter(|ghost| !holds && ghost.at >= self.apps.len())
        {
            items.push(self.pin_ghost(ghost, &theme, now));
        }
        let mut at = order.trailing;
        for (slot, module) in self.modules.1.clone().iter().enumerate() {
            items.extend(self.ghost_items(Group::After, slot, &theme, now, holds, cx));
            if !self.module_shown(module) {
                continue;
            }
            let element = self.layout_module(leading + slot, module, &theme, now, cx);
            let element = posed(element, &mut at, module);
            let element = self.with_module_menu(element, leading + slot, module, cx);
            let element = self.presented(Group::After, slot, module, element, &theme, now, holds);
            items.push(pick_module(element, leading + slot, module));
        }
        let end = self.modules.1.len();
        items.extend(self.ghost_items(Group::After, end, &theme, now, holds, cx));
        // `.dock-root.auto-hidden`: `translateY(160 %)` toward the outside of the screen. The hit
        // area follows the capsule: retracted, the window becomes click-through again. The plate of
        // the entrance comes from the same edge, along the same path.
        let hide = self.slide.value(now) * self.hide_travel(&theme) + plate.offset;
        // The hill of the outline of this frame, before the glass and the capsule read it.
        self.update_hill(now);
        // Its shadow eases back in once it goes down, instead of snapping back.
        if self
            .hill
            .as_mut()
            .is_some_and(|state| state.fade_shadow(now))
        {
            window.request_animation_frame();
        }
        self.sync_material(window, &theme, now, hide);
        // Capsules of the other zones: their modules, without wave or applications.
        let mut side_items: [Vec<gpui::AnyElement>; 3] = Default::default();
        for (zone, items) in side_items.iter_mut().enumerate() {
            if zone == self.app_zone {
                continue;
            }
            let mut at = order.sides[zone];
            let group = Group::Side(zone);
            for (index, module) in self.sides[zone].clone().iter().enumerate() {
                items.extend(self.ghost_items(group, index, &theme, now, holds, cx));
                if !self.module_shown(module) {
                    continue;
                }
                let slot = SIDE_SLOTS * (zone + 1) + index;
                let element = self.layout_module(slot, module, &theme, now, cx);
                let element = posed(element, &mut at, module);
                let element = self.with_module_menu(element, slot, module, cx);
                let element = self.presented(group, index, module, element, &theme, now, holds);
                items.push(pick_module(element, slot, module));
            }
            let end = self.sides[zone].len();
            items.extend(self.ghost_items(group, end, &theme, now, holds, cx));
        }
        // A capsule whose Modules open or close their place is as long as the sum says, not as
        // long as Taffy measures their negative margins.
        let side_lengths: [Option<f32>; 3] = std::array::from_fn(|zone| {
            (zone != self.app_zone && self.group_moves(Group::Side(zone)))
                .then(|| self.side_capsule(zone, &self.sides[zone]).0)
        });
        // After the modules: a Gloofy that has just appeared wakes up from this frame.
        if self.gloofy_playing(now) {
            window.request_animation_frame();
        }
        // Candidate session: blue identity border, whatever the Theme.
        let frame_color = if self.candidate {
            rgb(0x2f7cf6)
        } else {
            dock_theme::color(theme.frame_color)
        };
        // With the glass over the content, the glass lays the capsule's colour itself.
        let glass_over = self.glass_over(&theme);
        // Full-width frame (`dock.frame.extent = fill`): the applications capsule takes all the
        // room left by the edge gap, its content set according to its zone; the capsules of the
        // other zones no longer draw a frame there (a single background, a single border).
        let fill = theme.extent == loof_style::DockExtent::Fill;
        // `.dock-zone`: background, border, radius, shadow and glass of the Dock, slid by
        // auto-hide. A Theme reads turned a quarter along a side: the padding that faced the screen
        // edge still faces it.
        let [pad_top, pad_right, pad_bottom, pad_left] = dock_theme::rotated_sides(edge, theme.pad);
        // The border and the corners turn the same way; the candidate session forces one pixel.
        let [border_top, border_right, border_bottom, border_left] =
            dock_theme::rotated_sides(edge, self.border_sides(&theme));
        let [corner_tl, corner_tr, corner_br, corner_bl] =
            dock_theme::rotated_corners(edge, theme.frame_radius);
        let pick_capsule = crate::pick::Spot::new("dock", Some(surface.clone()))
            .framed(
                "dock.frame",
                theme.widest_frame_width().max(3.),
                "dock.background",
            )
            .rounded(theme.widest_frame_radius());
        // The outline follows the hill: the capsule of the applications paints its background
        // and its border along it, in place of the rounded rectangle of the div, and its shadow,
        // whose shape would show inside the raised outline, fades out as the hill rises.
        let hill = self.hill_paint();
        let hill_shadow = self.hill.as_ref().map_or(1., |state| state.shadow_share());
        let capsule = |id: &'static str, framed: bool| {
            let hill = hill.clone().filter(|_| framed && id == "dock-capsule");
            let skinned = hill.is_some();
            div()
                .id(id)
                .children(crate::pick::probe(&surface, pick_capsule.clone()))
                // Each frame the Dock draws is an object for Carve's entry sweep.
                .children(framed.then(|| {
                    crate::carve_sweep::track(
                        &surface,
                        id,
                        crate::carve_sweep::Kind::Dock,
                        [corner_tl, corner_tr, corner_br, corner_bl],
                        dock_theme::color(theme.accent_motion),
                    )
                }))
                // The whole capsule receives the mouse; only the outside is click-through.
                .occlude()
                // What shows between the items offers Carve; an item stops the click before it
                // gets here.
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                        this.carve_menu(event.position, &event.modifiers, window, cx)
                    }),
                )
                .relative()
                .shift_to_edge(edge, hide)
                // The plate of the entrance fades in.
                .when(plate.opacity < 1., |capsule| capsule.opacity(plate.opacity))
                .flex()
                .flow_along(edge)
                .hug_edge(edge)
                .pt(px(pad_top))
                .pr(px(pad_right))
                .pb(px(pad_bottom))
                .pl(px(pad_left))
                .gap(px(theme.gap))
                .rounded_tl(px(corner_tl))
                .rounded_tr(px(corner_tr))
                .rounded_br(px(corner_br))
                .rounded_bl(px(corner_bl))
                .when(framed && !glass_over && !skinned, |capsule| {
                    capsule.bg(dock_theme::color(theme.background))
                })
                .when(
                    framed && theme.frame_shadow.color.a * hill_shadow > 0.,
                    |capsule| {
                        // Outside the capsule only (CSS `box-shadow`): through a translucent
                        // background its inside is not darkened, so the Dock has the same tint at
                        // rest as while the hill or the liquid fade the shadow.
                        capsule.loof_outer_shadow().shadow(vec![BoxShadow {
                            color: {
                                let mut color = dock_theme::color(theme.frame_shadow.color);
                                color.a *= hill_shadow;
                                color.into()
                            },
                            offset: point(px(theme.frame_shadow.x), px(theme.frame_shadow.y)),
                            blur_radius: px(theme.frame_shadow.blur),
                            spread_radius: px(theme.frame_shadow.spread),
                        }])
                    },
                )
                .border_t(px(border_top))
                .border_r(px(border_right))
                .border_b(px(border_bottom))
                .border_l(px(border_left))
                // Width kept for the layout, no line of its own: it is laid under the items below.
                .border_color(gpui::transparent_black())
                .when(framed && !skinned, |capsule| {
                    capsule.child(under_border(
                        [border_top, border_right, border_bottom, border_left],
                        [corner_tl, corner_tr, corner_br, corner_bl],
                        frame_color,
                    ))
                })
                // The outline of the hill, painted under the items: the background and the border.
                .children(hill.map(|paint| {
                    dock_hill::skin(
                        paint,
                        [corner_tl, corner_tr, corner_br, corner_bl],
                        [border_top, border_right, border_bottom, border_left],
                        (!glass_over).then(|| dock_theme::color(theme.background)),
                        frame_color,
                    )
                }))
                .when(framed, |capsule| {
                    capsule.child(crate::glass::decoration(
                        theme.glass.for_material(theme.material),
                        crate::glass::inner_radii(
                            [corner_tl, corner_tr, corner_br, corner_bl],
                            [border_top, border_right, border_bottom, border_left],
                        ),
                    ))
                })
        };
        let applications = capsule("dock-capsule", true)
            .when_some(self.applications_length(&theme, now), |capsule, length| {
                capsule.along(edge, length)
            })
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.over_capsule = *hovered;
                cx.notify();
            }))
            // Files dragged from the desktop or another window. GPUI's drop target turns
            // the OLE drag into an `ExternalPaths` drag and sends a move for every look; the
            // release is read in `pointer_up`, the exit below.
            .on_drag_move::<gpui::ExternalPaths>(cx.listener(
                move |this, event: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                    let position = event.event.position;
                    let over = event.bounds.contains(&position);
                    this.hover_external(
                        event.drag(cx).paths(),
                        over.then(|| along_of(edge, position)),
                    );
                    cx.notify();
                },
            ))
            .children(items)
            .child(capsule_probe(self.capsule.clone()))
            .child(
                // Global tracking during capture: the pointer may leave the item.
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        let moved = this.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                let _ = moved
                                    .update(cx, |dock, cx| dock.pointer_move(event.position, cx));
                            }
                        });
                        // Dragged files left the window without being dropped.
                        let left = this.clone();
                        window.on_mouse_event(move |_: &gpui::FileDropEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                let _ = left.update(cx, |dock, cx| {
                                    dock.leave_external();
                                    cx.notify();
                                });
                            }
                        });
                        let released = this.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                                let _ = released.update(cx, |dock, cx| dock.pointer_up(window, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            );
        let mut slots: [Option<gpui::AnyElement>; 3] = Default::default();
        let mut filled_applications = None;
        if fill {
            let zone = self.app_zone;
            filled_applications = Some(
                applications
                    .flex_1()
                    .shrink_along(edge)
                    .when(zone == 0, |capsule| capsule.justify_start())
                    .when(zone == 1, |capsule| capsule.justify_center())
                    .when(zone == 2, |capsule| capsule.justify_end())
                    .into_any_element(),
            );
        } else if !self.bare() {
            slots[self.app_zone] = Some(applications.into_any_element());
        }
        for (zone, children) in side_items.into_iter().enumerate() {
            if !children.is_empty() {
                let id = [
                    "dock-capsule-start",
                    "dock-capsule-center",
                    "dock-capsule-end",
                ][zone];
                // Above the applications and their icons: a notification area unfolded past its
                // zone covers them instead of sliding under.
                slots[zone] = Some(
                    deferred(
                        capsule(id, !fill)
                            .when_some(side_lengths[zone], |capsule, length| {
                                capsule.along(edge, length)
                            })
                            .children(children),
                    )
                    .with_priority(RAISED)
                    .into_any_element(),
                );
            }
        }
        // `grid-template-columns: minmax(0, 1fr) max-content minmax(0, 1fr)`: each capsule set on
        // its zone, the center in the middle of the screen.
        let [left, center, right] = slots;
        let sides_present = left.is_some() || center.is_some() || right.is_some();
        // Pick: each zone, as the drop target of a placement.
        let slot = |zone: usize, content: Option<gpui::AnyElement>| {
            let target = crate::pick::Spot::new(
                ["dock.start", "dock.center", "dock.end"][zone],
                Some(surface.clone()),
            )
            .target();
            div()
                .relative()
                .flex()
                .flow_along(edge)
                .hug_edge(edge)
                .children(crate::pick::probe(&surface, target))
                .children(content)
        };
        // `bottom: var(--dock-bottom)` (or the Dock's edge): gap to the screen edge; in
        // a full-width frame, the same gap at each end.
        let row = || {
            div()
                .size_full()
                .flex()
                .flow_along(edge)
                .hug_edge(edge)
                .pad_edge(edge, theme.edge_margin)
                .when(fill, |row| row.pad_along(edge, theme.edge_margin))
        };
        let zones = |row: gpui::Div| {
            row.child(slot(0, left).flex_1().shrink_along(edge).justify_start())
                .child(slot(1, center).flex_none())
                .child(slot(2, right).flex_1().shrink_along(edge).justify_end())
        };
        // Files dragged over the Dock to pin them, or an icon dragged out of a group Flyout: a mark
        // where they will appear.
        let mark = self
            .pin_mark(&theme, hide)
            .or_else(|| self.flyout_mark(&theme, hide));
        // The icon just unpinned (the group ungrouped), vanishing where it was drawn.
        let vanish = self
            .vanish
            .as_ref()
            .filter(|vanish| vanish.running(now))
            .map(|vanish| crate::dock_unpin::element(vanish, vanish.progress(now)));
        // The icon dropped into a group from outside, on its way to the tile.
        let carried = self.carried();
        let collapsed =
            self.collapsed_handle((f32::from(viewport.width), f32::from(viewport.height)), now);
        // A Dock with nothing in it draws nothing, so Pick has nothing to tell it by: its footprint, the
        // whole of its window, is its one box, and a module placed on it goes in the Center.
        let bare = (self.holds_nothing() && crate::pick::active()).then(|| {
            crate::pick::probe(
                &surface,
                crate::pick::Spot::new(crate::pick::BARE_DOCK, Some(surface.clone())).target(),
            )
        });
        // The Dock Carve has selected shows the same footprint with Pick off, to be outlined.
        let footprint = (self.holds_nothing() && crate::carve_focus::wants_footprint(&surface))
            .then(|| {
                crate::carve_sweep::track(
                    &surface,
                    crate::carve_focus::FOOTPRINT,
                    crate::carve_sweep::Kind::Dock,
                    dock_theme::rotated_corners(edge, theme.frame_radius),
                    dock_theme::color(theme.accent_motion),
                )
            });
        let root = match filled_applications {
            None => zones(row().children(bare.flatten()).children(footprint)).into_any_element(),
            Some(applications) => {
                // The single frame under the capsules of the other zones: each on its layer, the
                // empty parts do not receive the mouse.
                let sides = sides_present;
                div()
                    .relative()
                    .size_full()
                    .child(row().absolute().top_0().left_0().child(applications))
                    // Pick shows the three zones even when no capsule stands in them.
                    .when(sides || crate::pick::active(), |root| {
                        root.child(zones(row()).absolute().top_0().left_0())
                    })
                    .into_any_element()
            }
        };
        // Over everything, and taking nothing from it: the shape that keeps the wave up.
        let zone = self.exit_zone(&theme).map(|bounds| {
            div()
                .id("dock-exit-zone")
                .absolute()
                .left(bounds.origin.x)
                .top(bounds.origin.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .on_hover(cx.listener(|dock, hovered: &bool, _, cx| {
                    dock.over_zone = *hovered;
                    cx.notify();
                }))
        });
        if zone.is_none() {
            self.over_zone = false;
        }
        if mark.is_none()
            && vanish.is_none()
            && carried.is_none()
            && collapsed.is_none()
            && zone.is_none()
        {
            return root;
        }
        div()
            .relative()
            .size_full()
            .child(root)
            .children(zone)
            .children(collapsed)
            .children(mark)
            .children(vanish)
            .children(carried)
            .into_any_element()
    }
}

/// Hand-off of the commands of a menu from the thread that blocks on their channel to the UI
/// thread: the thread queues and wakes the task, which awaits without polling.
#[derive(Default)]
struct Relay {
    queue: std::collections::VecDeque<Command>,
    waker: Option<std::task::Waker>,
    closed: bool,
}

impl Relay {
    /// Queues a command, or closes the relay on `None`, and wakes the awaiting task.
    fn push(relay: &std::sync::Mutex<Self>, command: Option<Command>) {
        let waker = {
            let mut relay = relay
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match command {
                Some(command) => relay.queue.push_back(command),
                None => relay.closed = true,
            }
            relay.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// The next command, or `None` once the channel is closed and drained.
    async fn next(relay: &std::sync::Mutex<Self>) -> Option<Command> {
        std::future::poll_fn(|task| {
            let mut relay = relay
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(command) = relay.queue.pop_front() {
                std::task::Poll::Ready(Some(command))
            } else if relay.closed {
                std::task::Poll::Ready(None)
            } else {
                relay.waker = Some(task.waker().clone());
                std::task::Poll::Pending
            }
        })
        .await
    }
}

/// Docks the auto-hide tick visits, for the tracer's census.
pub fn auto_hide_count() -> usize {
    AUTO_HIDE.with_borrow(|docks| docks.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wave_falls_beyond_the_lifted_icon_and_a_few_pixels_more() {
        let capsule =
            gpui::Bounds::from_corners(point(px(100.), px(200.)), point(px(500.), px(260.)));
        let rect = |b: gpui::Bounds<gpui::Pixels>| {
            (
                f32::from(b.left()),
                f32::from(b.top()),
                f32::from(b.right()),
                f32::from(b.bottom()),
            )
        };
        // At the bottom of the screen, the shape rises toward the inside by the reach, and is
        // longer by the margin at both ends; the screen side stays.
        assert_eq!(
            rect(exit_bounds(capsule, Edge::Bottom, 30., 4.)),
            (96., 170., 504., 260.)
        );
        assert_eq!(
            rect(exit_bounds(capsule, Edge::Top, 30., 4.)),
            (96., 200., 504., 290.)
        );
        assert_eq!(
            rect(exit_bounds(capsule, Edge::Left, 30., 4.)),
            (100., 196., 530., 264.)
        );
        assert_eq!(
            rect(exit_bounds(capsule, Edge::Right, 30., 4.)),
            (70., 196., 500., 264.)
        );
    }

    #[test]
    fn nothing_but_the_hand_on_the_dock_draws_the_shape_that_keeps_the_wave() {
        let mut dock = test_dock();
        let theme = dock.theme.clone();
        *dock.capsule.borrow_mut() = Some(gpui::Bounds::from_corners(
            point(px(100.), px(200.)),
            point(px(500.), px(260.)),
        ));
        assert!(dock.exit_zone(&theme).is_none(), "the hand is elsewhere");
        dock.over_capsule = true;
        let zone = dock.exit_zone(&theme).expect("the hand is on the capsule");
        // As far as the wave lifts an icon, and the margin.
        let peak = dock.magnification.scale_at(0.).max(1.);
        let reach = theme.size() * (peak - 1.) + EXIT_MARGIN;
        assert_eq!(f32::from(zone.top()), 200. - reach);
        // Off the capsule, still in the shape: the wave holds.
        dock.over_capsule = false;
        dock.over_zone = true;
        assert!(dock.on_the_dock());
        assert!(dock.exit_zone(&theme).is_some());
    }

    /// Dock isolated for tests: no window, no link to the core used.
    pub(super) fn test_dock() -> Dock {
        let (commands, _receiver) = std::sync::mpsc::channel();
        Dock::new(
            loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
            PathBuf::from("."),
            commands,
            false,
            Options::default(),
        )
    }

    /// A style that sets one length and one colour of the Dock.
    fn style_with(icon: f32, border: loof_style::Rgba) -> loof_style::Style {
        use loof_registry::ids;
        let resolved = |value| loof_style::Resolved {
            value,
            origin: loof_style::Origin::Theme,
        };
        let mut style = loof_style::Style::default();
        style.values.insert(
            ids::DOCK_ITEMS_ICON_SIZE.to_owned(),
            resolved(loof_style::Value::Length(icon)),
        );
        style.values.insert(
            ids::DOCK_ITEMS_BORDER_COLOR.to_owned(),
            resolved(loof_style::Value::Color(border)),
        );
        style
    }

    const BLUE: loof_style::Rgba = loof_style::Rgba::new(0., 0., 1., 1.);
    const RED: loof_style::Rgba = loof_style::Rgba::new(1., 0., 0., 1.);

    fn at(start: Instant, ms: u64) -> Instant {
        start + std::time::Duration::from_millis(ms)
    }

    /// A Dock at rest on a first style, and the instant a second one arrives.
    fn dock_with_a_second_style() -> (Dock, Instant, Theme, Theme) {
        let mut dock = test_dock();
        let (first, second) = (style_with(40., BLUE), style_with(60., RED));
        let start = Instant::now();
        dock.restyle(&first, true, start);
        assert!(!dock.styling, "the first style lands at once");
        dock.restyle(&second, false, start);
        (
            dock,
            start,
            Theme::from_style(&first),
            Theme::from_style(&second),
        )
    }

    #[test]
    fn a_dock_blends_a_style_change_then_lands_exactly_on_the_target() {
        let (mut dock, start, from, to) = dock_with_a_second_style();
        assert_eq!(dock.theme, from, "nothing moved at the instant it arrives");
        assert!(dock.advance(at(start, 120)), "frames while it blends");
        assert!(dock.theme.icon > from.icon && dock.theme.icon < to.icon);
        let shown = dock.theme.border.color;
        assert!(shown.r > from.border.color.r && shown.r < to.border.color.r);
        assert!(shown.b < from.border.color.b && shown.b > to.border.color.b);
        // The icons are redone for where it heads, not for what is shown on the way.
        assert_eq!(dock.target().icon, to.icon);
        assert!(!dock.advance(at(start, 340)), "no frame at rest");
        assert_eq!(dock.theme, to);
        assert!(!dock.styling);
        assert!(!dock.refresh_style(at(start, 400)));
    }

    #[test]
    fn an_immediate_style_lands_at_once_on_a_dock_even_in_flight() {
        let (mut dock, start, _, to) = dock_with_a_second_style();
        dock.advance(at(start, 120));
        // The same target again, but immediate: what was in flight toward it is over.
        dock.restyle(&style_with(60., RED), true, at(start, 120));
        assert_eq!(dock.theme, to);
        assert!(!dock.styling);
        dock.restyle(&style_with(30., BLUE), true, at(start, 130));
        assert_eq!(dock.theme.icon, 30.);
    }

    #[test]
    fn a_style_in_flight_on_a_dock_never_jumps_when_another_arrives() {
        let (mut dock, start, _, _) = dock_with_a_second_style();
        dock.advance(at(start, 120));
        let before = dock.theme.clone();
        let green = loof_style::Rgba::new(0., 1., 0., 1.);
        dock.restyle(&style_with(50., green), false, at(start, 120));
        assert_eq!(dock.theme, before);
        assert!(dock.styling);
        dock.advance(at(start, 120 + 340));
        assert_eq!(dock.theme.icon, 50.);
    }

    #[test]
    fn a_style_change_lands_at_once_while_the_dock_is_still_cloaked() {
        let mut dock = test_dock();
        dock.set_entrance(crate::entrance::Scene {
            cloaked: true,
            clock: None,
        });
        dock.restyle(&style_with(40., BLUE), false, Instant::now());
        assert_eq!(dock.theme.icon, 40.);
        assert!(!dock.styling);
    }

    /// A new declaration pushed without a restart changes the previews of the module.
    #[test]
    fn a_new_declaration_changes_the_previews_without_a_restart() {
        let mut dock = test_dock();
        let declaration = |options: Value| serde_json::json!({ "center": [{ "type": "applications", "options": options }] });
        dock.configure(
            &declaration(serde_json::json!({ "preview_layout": "grid" })),
            true,
        );
        assert_eq!(dock.options.preview_layout, crate::preview::Layout::Grid);
        assert!(dock.options.preview, "no `preview` option: shown");

        dock.configure(&declaration(
            serde_json::json!({ "preview": false, "preview_layout": "row", "preview_thumbnails": true }),
        ), true);
        assert!(!dock.options.preview);
        assert_eq!(dock.options.preview_layout, crate::preview::Layout::Row);
        assert!(dock.options.preview_thumbnails);

        // Turned back on, Settings removes the key: the previews show again.
        dock.configure(
            &declaration(serde_json::json!({ "preview_layout": "row" })),
            true,
        );
        assert!(dock.options.preview);

        // A declaration without the module leaves the previews as they are.
        dock.configure(&serde_json::json!({ "center": [] }), true);
        assert_eq!(dock.options.preview_layout, crate::preview::Layout::Row);
    }

    #[test]
    fn indicators_placed_over_the_icon_follow_its_magnification() {
        // At rest nothing moves.
        assert_eq!(follow_wave(-20., 24., 1.), (-20., 24.));
        // Beside a magnified icon: pushed out along the edge and up with it.
        assert_eq!(follow_wave(-20., 24., 1.5), (-30., 36.));
        // Below the icon, toward the screen edge: the band does not grow.
        assert_eq!(follow_wave(2., 0., 1.5), (2., 0.));
    }

    /// The focus indicator placed past the inner side of the icon stays clear of it while the wave
    /// magnifies it, on every edge; placed toward the screen edge it does not move.
    #[test]
    fn the_focus_indicator_follows_the_magnified_icon_on_every_edge() {
        let size = 52.;
        let focus = crate::dock_theme::Focus {
            offset: -(size + 4.),
            along: 10.,
            height: 4.,
            ..crate::dock_theme::Theme::default().focus
        };
        let place = |edge, wave| focus_mark_place(&focus, size, wave, edge, 0., 1., true);
        for wave in [1., 1.5, 2.] {
            let icon = size * wave;
            for edge in [Edge::Top, Edge::Left] {
                // The icon covers `0..icon` from the screen edge: the mark stays past it.
                let (along, across, _) = place(edge, wave);
                assert!(across >= icon, "{edge:?} ×{wave}: {across} over {icon}");
                assert_eq!(across, (size + 4.) * wave - 2.);
                assert_eq!(along, (size - focus.width) / 2. + 10. * wave);
            }
            for edge in [Edge::Bottom, Edge::Right] {
                // The icon covers `size - icon..size`: the mark ends before it.
                let (_, across, _) = place(edge, wave);
                assert!(across + 4. <= size - icon, "{edge:?} ×{wave}: {across}");
                assert_eq!(across, size - (size + 4.) * wave - 2.);
            }
        }
        // Between the icon and the screen edge: the band does not grow with the wave.
        let toward_edge = crate::dock_theme::Focus {
            offset: 2.,
            ..focus.clone()
        };
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let at = |wave| focus_mark_place(&toward_edge, size, wave, edge, 0., 1., true).1;
            assert_eq!(at(1.), at(2.), "{edge:?}");
        }
    }

    #[test]
    fn window_dots_turn_around_their_anchor() {
        let close = |actual: Vec<(f32, f32)>, expected: &[(f32, f32)]| {
            assert_eq!(actual.len(), expected.len());
            for ((a, b), (c, d)) in actual.into_iter().zip(expected) {
                assert!(
                    (a - c).abs() < 1e-4 && (b - d).abs() < 1e-4,
                    "{a},{b} != {c},{d}"
                );
            }
        };
        // 0°: a row along the Dock, centred on the anchor.
        close(dot_centres(3, 6., 0.), &[(-6., 0.), (0., 0.), (6., 0.)]);
        // 90°: a column, its end toward the screen edge.
        close(dot_centres(2, 6., 90.), &[(0., -3.), (0., 3.)]);
        // Any angle keeps the stride between neighbours.
        let tilted = dot_centres(2, 6., 30.);
        let (dx, dy) = (tilted[1].0 - tilted[0].0, tilted[1].1 - tilted[0].1);
        assert!(((dx * dx + dy * dy).sqrt() - 6.).abs() < 1e-4 && dy > 0.);
        close(dot_centres(1, 6., 45.), &[(0., 0.)]);
    }

    #[test]
    fn a_flat_dot_leaves_the_same_gap_in_a_row_and_in_a_column() {
        let stride = |width, height, angle| {
            dot_stride(&dock_theme::Dots {
                width,
                height,
                gap: 3.,
                angle,
                ..dock_theme::Theme::default().dots
            })
        };
        let close = |actual: f32, expected: f32| {
            assert!((actual - expected).abs() < 1e-4, "{actual} != {expected}");
        };
        close(stride(10., 2., 0.), 13.);
        close(stride(10., 2., 90.), 5.);
        // A round dot takes the same place at any angle, as before it had a height.
        for angle in [0., 30., 45., 90., -120.] {
            close(stride(4., 4., angle), 7.);
        }
    }

    #[test]
    fn slots_follow_the_nearest_rest_center() {
        let centers = [0., 44., 88., 132.];
        assert_eq!(slot_at(&centers, 0, 0.), 0);
        assert_eq!(slot_at(&centers, 0, 21.), 0);
        assert_eq!(slot_at(&centers, 0, 23.), 1);
        assert_eq!(slot_at(&centers, 3, -200.), 0);
        assert_eq!(slot_at(&centers, 1, 500.), 3);
    }

    #[test]
    fn neighbours_make_room_on_the_crossed_side_only() {
        let mut dock = test_dock();
        dock.sync((0..4).map(|i| entry(&i.to_string(), false, 1)).collect());
        let rest = dock.centers();
        let stride = dock.theme.stride();
        let shifts = |from, current| {
            let (projected, _) = dock.projection(from, current);
            (0..4).map(|i| projected[i] - rest[i]).collect::<Vec<f32>>()
        };
        // From 1 to 3: 2 and 3 move back one step, 1 takes the place of 3; 0 does not move.
        assert_eq!(shifts(1, 3), [0., 2. * stride, -stride, -stride]);
        // From 3 to 1: 1 and 2 move forward.
        assert_eq!(shifts(3, 1), [0., stride, stride, -2. * stride]);
        assert!(shifts(2, 2).iter().all(|shift| *shift == 0.));
    }

    #[test]
    fn crossing_blocks_moves_the_separator_with_the_neighbours() {
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.applications.separator = true;
        // a b | c d
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", false, 1),
            entry("d", false, 1),
        ]);
        let stride = dock.theme.stride();
        let (_, rest_separator) = dock.place(4, dock.separator_at());
        // "b" slides into the open block, at rank 3: a | c d b.
        let (projected, separator) = dock.projection(1, 3);
        // The separator moves back one step, where "b" left the pinned block.
        assert_eq!(separator.unwrap(), rest_separator.unwrap() - stride);
        // "c" and "d" shift one step toward the start; no item touches the line.
        let rest = dock.centers();
        assert_eq!(projected[2], rest[2] - stride);
        assert_eq!(projected[3], rest[3] - stride);
        let half = dock.theme.size() / 2.;
        let rule = separator.unwrap();
        for center in &projected {
            assert!(
                center + half <= rule + 1e-3
                    || center - half >= rule + dock.theme.separator.width - 1e-3
            );
        }
    }

    pub(super) fn entry(key: &str, pinned: bool, windows: usize) -> Entry {
        Entry {
            contrast: Default::default(),
            key: key.to_owned(),
            label: key.to_owned(),
            icon: None,
            windows: (0..windows as i64).collect(),
            focused: None,
            minimized: Vec::new(),
            pinned,
            items: Vec::new(),
            kind: EntryKind::Application,
        }
    }

    #[test]
    fn applications_options_are_read_from_the_surface_declaration() {
        let config = serde_json::json!({
            "edge": "bottom",
            "start": [],
            "center": [{ "type": "applications", "options": {
                "window_counter": "dots",
                "window_counter_from_one": true,
                "show_open_indicator": false,
                "group_pinned": "end",
                "separator": true,
            }}],
            "end": [{ "type": "clock", "options": {} }],
        });
        let options = Applications::from_config(&config);
        assert_eq!(options.counter, WindowCounter::Dots);
        assert_eq!(options.counter_from(), 1);
        assert!(!options.indicator);
        assert!(
            options.hide_indicator_when_focused,
            "absent: product default"
        );
        assert_eq!(options.group_pinned, GroupPinned::End);
        assert!(options.separator);
        // Without an `applications` module, the product defaults: dots from one window,
        // pinned ones at the head with a separator, no open indicator.
        let bare = Applications::from_config(&serde_json::json!({ "center": [] }));
        assert_eq!(bare, Applications::default());
        assert_eq!(bare.counter, WindowCounter::Dots);
        assert_eq!(bare.counter_from(), 1);
        assert_eq!(bare.group_pinned, GroupPinned::Start);
        assert!(bare.separator && !bare.indicator);
        // The old defaults stay readable when written.
        let explicit = Applications::from_config(&serde_json::json!({
            "center": [{ "type": "applications", "options": {
                "window_counter": "number", "group_pinned": "ungrouped",
            }}],
        }));
        assert_eq!(explicit.counter, WindowCounter::Number);
        assert_eq!(explicit.group_pinned, GroupPinned::Ungrouped);
    }

    #[test]
    fn the_counter_goes_with_its_switch_whatever_its_style() {
        let read = |options: serde_json::Value| {
            Applications::from_config(&serde_json::json!({
                "center": [{ "type": "applications", "options": options }],
            }))
        };
        // A declaration that does not say keeps its counter.
        let shown = read(serde_json::json!({}));
        assert!(shown.counts(1, WindowCounter::Dots));
        assert!(!shown.counts(1, WindowCounter::Number), "not its style");
        for (value, style) in [
            ("dots", WindowCounter::Dots),
            ("number", WindowCounter::Number),
        ] {
            let off = read(serde_json::json!({
                "show_window_counter": false, "window_counter": value,
            }));
            assert_eq!(off.counter, style, "the style is kept for later");
            assert!(!off.counts(1, style) && !off.counts(5, style));
        }
        let from_two = read(serde_json::json!({ "window_counter_from_one": false }));
        assert!(!from_two.counts(1, WindowCounter::Dots));
        assert!(from_two.counts(2, WindowCounter::Dots));
    }

    #[test]
    fn pinned_apps_group_without_losing_the_received_order() {
        let mut entries = vec![
            entry("a", false, 1),
            entry("b", true, 0),
            entry("c", false, 2),
            entry("d", true, 1),
        ];
        let keys = |entries: &[Entry]| entries.iter().map(|e| e.key.clone()).collect::<Vec<_>>();
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.arrange(&mut entries);
        assert_eq!(keys(&entries), ["b", "d", "a", "c"]);
        dock.applications.group_pinned = GroupPinned::End;
        dock.arrange(&mut entries);
        assert_eq!(keys(&entries), ["a", "c", "b", "d"]);
        dock.applications.group_pinned = GroupPinned::Ungrouped;
        dock.arrange(&mut entries);
        assert_eq!(keys(&entries), ["a", "c", "b", "d"]);
    }

    fn showing(show: &str) -> Value {
        serde_json::json!({
            "center": [{ "type": "applications", "options": { "show": show } }],
        })
    }

    #[test]
    fn show_is_read_and_a_running_only_list_has_no_pinned_block() {
        assert_eq!(Applications::from_config(&showing("all")).show, Show::All);
        assert_eq!(
            Applications::from_config(&showing("pinned")).show,
            Show::Pinned
        );
        assert_eq!(
            Applications::from_config(&showing("typo")).show,
            Show::All,
            "unknown: product default"
        );
        let pinned = Applications::from_config(&showing("pinned"));
        assert_eq!(pinned.group_pinned, GroupPinned::Start);
        let running = Applications::from_config(&serde_json::json!({
            "center": [{ "type": "applications", "options": {
                "show": "running", "group_pinned": "left", "separator": true,
            }}],
        }));
        assert_eq!(running.show, Show::Running);
        assert_eq!(running.group_pinned, GroupPinned::Ungrouped);
        assert!(!running.separator);
    }

    #[test]
    fn the_list_keeps_what_show_asks_for_and_gets_the_rest_back() {
        let keys = |dock: &Dock| {
            dock.apps
                .iter()
                .map(|app| app.entry.key.clone())
                .collect::<Vec<_>>()
        };
        let mut dock = test_dock();
        dock.configure(&showing("pinned"), true);
        // « c » runs unpinned, « a » is pinned and closed, « b » is pinned and running.
        dock.sync(vec![
            entry("c", false, 1),
            entry("a", true, 0),
            entry("b", true, 1),
        ]);
        assert_eq!(keys(&dock), ["a", "b"]);
        assert_eq!(dock.separator_at(), None);
        // The hidden application comes back with the option, without a new state from the core.
        dock.configure(&showing("all"), true);
        assert_eq!(keys(&dock), ["a", "b", "c"]);
        assert!(dock.received.is_empty());
        // Running only: no pinned block; the order shown stays until the core's next state.
        dock.configure(&showing("running"), true);
        assert_eq!(keys(&dock), ["b", "c"]);
        assert_eq!(dock.separator_at(), None);
        dock.configure(&showing("pinned"), true);
        assert_eq!(keys(&dock), ["a", "b"]);
    }

    #[test]
    fn a_drag_in_a_filtered_list_keeps_the_hidden_keys_at_their_rank() {
        let received = vec![
            entry("a", true, 0),
            entry("x", false, 1),
            entry("b", true, 0),
            entry("y", false, 1),
            entry("c", true, 0),
        ];
        // Pinned only: « c » dragged to the front of a b c.
        assert_eq!(
            persisted_order(&received, &["c", "a", "b"]),
            ["c", "x", "a", "y", "b"]
        );
        // Everything listed: the order of the list itself.
        assert_eq!(persisted_order(&[], &["b", "a"]), ["b", "a"]);
    }

    #[test]
    fn a_running_only_list_offers_no_pinning() {
        let labels = |allow_pin| {
            menu_entries(
                &entry("a", true, 1),
                None,
                &MenuContext {
                    allow_pin,
                    ..MenuContext::default()
                },
            )
            .into_iter()
            .filter_map(|entry| match entry {
                crate::popup::MenuEntry::Action { label, .. } => Some(label),
                _ => None,
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(labels(true), ["New instance", "Unpin from dock", "Close"]);
        assert_eq!(labels(false), ["New instance", "Close"]);
    }

    #[test]
    fn the_separator_sits_between_the_two_blocks_and_widens_the_capsule() {
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.applications.separator = true;
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", false, 1),
            entry("c", false, 1),
        ]);
        assert_eq!(dock.separator_at(), Some(1));
        let stride = dock.theme.stride();
        let shift = dock.separator_stride();
        // Centers in the capsule content: half an item, then one step per item, shifted by the
        // separator beyond the boundary.
        let half = dock.theme.size() / 2.;
        assert_eq!(
            dock.centers(),
            [half, half + stride + shift, half + 2. * stride + shift]
        );
        assert_eq!(
            dock.content_width(),
            3. * dock.theme.size() + 2. * dock.theme.gap + shift
        );
        // A single populated block: no boundary, hence no separator.
        dock.sync(vec![entry("a", true, 0), entry("b", true, 0)]);
        assert_eq!(dock.separator_at(), None);
        assert_eq!(dock.centers(), [half, half + stride]);
    }

    #[test]
    fn layout_modules_split_around_the_applications_block() {
        let config = serde_json::json!({
            "start": [{ "type": "system_menu", "options": {} }],
            "center": [
                { "type": "separator", "options": {} },
                { "type": "applications", "options": {} },
                { "type": "separator", "options": {} },
                { "type": "start", "options": {} },
            ],
            // `cpu` stays reserved to the Bar; date and time have their place in the Dock.
            "end": [{ "type": "cpu", "options": {} }, { "type": "datetime", "options": {} }],
        });
        let layout = layout_modules(&config);
        assert_eq!(layout.app_zone, 1);
        // Each zone has its own capsule; the right one keeps only the clock.
        assert!(matches!(
            layout.sides[0].as_slice(),
            [crate::bar::Module::SystemMenu(_)]
        ));
        assert!(matches!(
            layout.sides[2].as_slice(),
            [crate::bar::Module::DateTime { .. }]
        ));
        assert!(matches!(
            layout.before.as_slice(),
            [crate::bar::Module::Separator]
        ));
        assert!(matches!(
            layout.after.as_slice(),
            [
                crate::bar::Module::Separator,
                crate::bar::Module::Start { .. }
            ]
        ));
        // The zone's modules shift the items: the capsule widens by as much.
        let mut dock = test_dock();
        dock.configure(&config, true);
        dock.sync(vec![entry("a", false, 1)]);
        let expected = dock.theme.size()
            + (dock.theme.gap + dock.theme.size())
            + 2. * (dock.theme.gap + dock.theme.separator.width);
        assert_eq!(dock.content_width(), expected);
        assert_eq!(
            dock.centers()[0],
            dock.module_widths().0 + dock.theme.size() / 2.
        );
    }

    /// The icon of Date & time widens the clock by its side and the Theme's gap, so that the
    /// capsule holds it; without one, the clock keeps its width.
    #[test]
    fn the_icon_of_the_clock_widens_it_by_its_side_and_its_gap() {
        let mut dock = test_dock();
        dock.configure(
            &serde_json::json!({ "end": [{ "type": "datetime", "options": {} }] }),
            true,
        );
        let clock = dock
            .sides
            .iter()
            .flatten()
            .find(|module| matches!(module, crate::bar::Module::DateTime { .. }))
            .cloned()
            .expect("the clock");
        let bare = dock.module_body(&clock);
        assert_eq!(dock.clock_icon_room(), 0.);
        dock.theme.icons.free.datetime = loof_style::IconKey::parse("lucide:clock");
        dock.theme.datetime_icon_gap = 9.;
        let side = dock.theme.text_fit.size * CLOCK_ICON;
        assert_eq!(dock.module_body(&clock), bare + side + 9.);
    }

    /// A module in standby is not drawn, the next one keeps its rank in the declaration (what
    /// Pick names it by), and the `applications` in standby keep their zone but list nothing.
    #[test]
    fn layout_modules_skip_the_standby_and_keep_the_ranks() {
        let config = serde_json::json!({
            "start": [
                { "type": "system_menu", "options": { "enabled": false } },
                { "type": "datetime", "options": {} },
            ],
            "center": [
                { "type": "separator", "options": {} },
                { "type": "applications", "options": { "enabled": false } },
                { "type": "start", "options": { "enabled": false } },
                { "type": "separator", "options": {} },
            ],
        });
        let layout = layout_modules(&config);
        assert_eq!(layout.app_zone, 1, "the zone of the applications is kept");
        assert!(!layout.applications, "but none is listed");
        assert!(matches!(
            layout.sides[0].as_slice(),
            [crate::bar::Module::DateTime { .. }]
        ));
        assert_eq!(layout.declared.sides[0], [1]);
        // Without a block of applications, the zone's modules stand on one side of it.
        assert!(matches!(
            layout.before.as_slice(),
            [crate::bar::Module::Separator, crate::bar::Module::Separator]
        ));
        assert!(layout.after.is_empty());
        assert_eq!(layout.declared.before, [0, 3]);
    }

    /// A zone whose only module went to standby leaves nothing of itself: no module in the
    /// layout, no capsule to draw or to glaze, no span for the handle of a retracted Dock.
    #[test]
    fn a_zone_whose_module_went_to_standby_keeps_no_footprint() {
        let with = serde_json::json!({
            "start": [{ "type": "system_menu", "options": {} }],
            "center": [{ "type": "applications", "options": {} }],
        });
        let standby = serde_json::json!({
            "start": [{ "type": "system_menu", "options": { "enabled": false } }],
            "center": [{ "type": "applications", "options": {} }],
        });
        let mut dock = test_dock();
        dock.width = 1_000.;
        dock.configure(&with, true);
        dock.sync(vec![entry("a", true, 1)]);
        assert_eq!(dock.sides[0].len(), 1);
        let reach = |dock: &Dock| dock.rest_span().expect("the applications capsule");
        let (with_start, _) = reach(&dock);
        dock.configure(&standby, true);
        assert!(dock.sides[0].is_empty(), "the module is not in the layout");
        assert!(!dock.any_module_shown(&dock.sides[0].clone()));
        let (without_start, _) = reach(&dock);
        assert!(
            without_start > with_start,
            "the span no longer reaches the start edge: {with_start} -> {without_start}"
        );
    }

    /// The applications in standby: the Dock runs without them (nothing listed, nothing
    /// pinned from it), the state the core publishes stays aside, and it all comes back with them.
    #[test]
    fn a_dock_runs_with_its_applications_in_standby_and_gets_them_back() {
        let on = serde_json::json!({ "end": [
            { "type": "applications", "options": {} },
            { "type": "datetime", "options": {} },
        ]});
        let standby = serde_json::json!({ "end": [
            { "type": "applications", "options": { "enabled": false } },
            { "type": "datetime", "options": {} },
        ]});
        let keys = |dock: &Dock| {
            dock.apps
                .iter()
                .map(|app| app.entry.key.clone())
                .collect::<Vec<_>>()
        };
        let mut dock = test_dock();
        dock.configure(&on, true);
        dock.sync(vec![entry("a", true, 0), entry("b", false, 1)]);
        assert_eq!(keys(&dock), ["a", "b"]);
        assert!(dock.pinning());
        dock.configure(&standby, true);
        assert_eq!(dock.app_zone, 2, "the zone stays where the module was");
        assert!(dock.apps.is_empty(), "no application in standby");
        assert!(!dock.pinning(), "nothing is pinned or unpinned from here");
        assert!(!dock.bare(), "the clock keeps its capsule");
        // The core keeps publishing: the pins and the windows stay aside.
        dock.sync(vec![entry("a", true, 1), entry("b", false, 1)]);
        assert!(dock.apps.is_empty());
        dock.configure(&on, true);
        assert_eq!(
            keys(&dock),
            ["a", "b"],
            "the pins come back with the module"
        );
        assert!(dock.apps.iter().any(|app| app.entry.pinned));
    }

    #[test]
    fn a_clock_beside_the_applications_widens_the_capsule_by_its_measured_text() {
        let config = serde_json::json!({
            "center": [
                { "type": "applications", "options": {} },
                { "type": "datetime", "options": { "blocks": ["hour_24", "separator_colon", "minute_2"] } },
            ],
        });
        let mut dock = test_dock();
        dock.configure(&config, true);
        dock.sync(vec![entry("a", false, 1)]);
        // The tile of the items: their border around the text, their margins outside.
        dock.theme.border.width = 2.;
        dock.theme.margin = 3.;
        let blocks = match dock.modules.1.as_slice() {
            [crate::bar::Module::DateTime { blocks, .. }] => blocks.clone(),
            other => panic!("clock expected after the apps: {other:?}"),
        };
        let estimated = dock.content_width();
        dock.clock_widths.insert(blocks, 52.);
        let item = dock.theme.size() + 2. * dock.theme.margin;
        let body = 52. + dock.theme.common.padding_sum() + 2. * 2. + 2. * 3.;
        assert_eq!(dock.content_width(), item + dock.theme.gap + body);
        assert_ne!(estimated, dock.content_width());
        // An item of the Dock like any other: the clock has its center in the wave.
        let center = item + dock.theme.gap + body / 2.;
        match dock.module_centers().as_slice() {
            [Some(at)] => assert!((at - center).abs() < 0.01, "{at} {center}"),
            other => panic!("a center expected for the clock: {other:?}"),
        }
        // A text shorter than a tile is a square, like the applications.
        for text in dock.clock_widths.values_mut() {
            *text = 1.;
        }
        assert_eq!(dock.content_width(), 2. * item + dock.theme.gap);
    }

    #[test]
    fn a_text_under_the_wave_is_laid_at_its_size_on_a_grid_of_half_pixels() {
        // At rest, the plain text.
        assert_eq!(laid_scale(12., 1.), 1.);
        // 12 px × 1.3 = 15.6 px, laid at 16 px: the scale closes the rest, downward.
        let laid = laid_scale(12., 1.3);
        assert!((laid * 12. - 16.).abs() < 1e-4, "{laid}");
        // Already on the grid: no scale left.
        assert!((laid_scale(12., 1.5) - 1.5).abs() < 1e-6);
        for step in 0..=100 {
            let wave = 1. + step as f32 * 0.007;
            let laid = laid_scale(13., wave);
            assert!(laid >= wave && wave / laid > 0.96, "{wave} {laid}");
        }
    }

    #[test]
    fn a_clock_rides_the_wave_by_the_whole_of_its_text_and_a_tray_does_not() {
        let config = serde_json::json!({
            "center": [
                { "type": "applications", "options": {} },
                { "type": "datetime", "options": { "blocks": ["hour_24", "separator_colon", "minute_2"] } },
                { "type": "systray", "options": {} },
            ],
        });
        let mut dock = test_dock();
        dock.configure(&config, true);
        dock.sync(vec![entry("a", false, 1)]);
        dock.width = 1_000.;
        let modules = dock.modules.1.clone();
        let centers = dock.module_centers();
        assert!(centers[0].is_some() && centers[1].is_none(), "{centers:?}");
        // Pointer on the clock: it is at the maximum of the wave, like an application would be.
        let clock = centers[0].unwrap();
        dock.pointer = Some(dock.content_left() + clock);
        dock.over_capsule = true;
        assert_eq!(dock.wave_at(clock), dock.magnification.scale_at(0.));
        // The material follows the tile as the wave draws it: its whole length scales, and its
        // margins do not.
        dock.theme.margin = 3.;
        let now = Instant::now();
        dock.module_waves = vec![Transition::at_rest(1.5); 2];
        let body = dock.module_body(&modules[0]);
        let drawn = (body - 2. * 3.) * 1.5 + 2. * 3.;
        assert!((dock.module_width_at(0, &modules[0], now) - drawn).abs() < 0.01);
        assert_eq!(
            dock.module_width_at(1, &modules[1], now),
            dock.module_body(&modules[1])
        );
    }

    /// On a lateral edge a module thicker than an item (here a separator the Theme makes
    /// longer than an item) thickens its capsule. The auto-hide travel and the reveal zone follow
    /// that thickness, whatever the module and wherever it sits, so the capsule retracts whole
    /// instead of leaving its inner side on the screen.
    #[test]
    fn a_module_thicker_than_an_item_retracts_whole_and_reveals_from_its_depth() {
        for (zone, beside) in [("center", true), ("end", false)] {
            let applications = serde_json::json!({ "type": "applications", "options": {} });
            let separator = serde_json::json!({ "type": "separator", "options": {} });
            let config = if beside {
                serde_json::json!({ zone: [applications, separator] })
            } else {
                serde_json::json!({ "center": [applications], zone: [separator] })
            };
            let mut dock = test_dock();
            dock.options.edge = Edge::Left;
            dock.configure(&config, true);
            dock.sync(vec![entry("a", false, 1)]);
            // At the Theme's thickness, nothing changes.
            let theme = dock.theme.clone();
            assert_eq!(
                dock.hide_travel(&theme),
                1.6 * theme.capsule_height() + theme.edge_margin,
                "{zone}"
            );
            assert_eq!(
                dock.reveal_extent(),
                theme.edge_margin + theme.capsule_height(),
                "{zone}"
            );
            // A separator four items long: the capsule is that thick, and so are the travel and
            // the reveal zone.
            let wide = 4. * theme.capsule_height();
            dock.theme.separator.height = wide;
            let theme = dock.theme.clone();
            let thick = theme.pad[0] + theme.pad[2] + theme.frame_across() + wide;
            assert_eq!(dock.rest_across(&theme), thick, "{zone}");
            assert_eq!(
                dock.hide_travel(&theme),
                1.6 * thick + theme.edge_margin,
                "{zone}"
            );
            assert!(
                dock.hide_travel(&theme) - theme.edge_margin > thick,
                "{zone}"
            );
            assert_eq!(dock.reveal_extent(), theme.edge_margin + thick, "{zone}");
        }
    }

    /// On a side edge a clock keeps within the thickness of an item. Its
    /// lines are fitted to that budget at the Theme's text, and its length along the edge follows
    /// their number; the top and bottom edges keep one line.
    /// The notification area wears one tile of the items around its
    /// cells and its chevron, which the geometry counts: the wave aims at the cells where they are
    /// drawn, and an area without an icon has no tile.
    #[test]
    fn the_tray_wears_one_tile_around_its_cells_and_none_without_an_icon() {
        let config = serde_json::json!({
            "center": [
                { "type": "applications", "options": {} },
                { "type": "systray", "options": {} },
            ],
        });
        let mut dock = test_dock();
        dock.configure(&config, true);
        dock.sync(vec![entry("a", false, 1)]);
        dock.theme.margin = 3.;
        dock.theme.border.width = 2.;
        let module = dock.modules.1[0].clone();
        assert_eq!(dock.module_body(&module), 0.);

        let icon = |id: &str| loof_ipc::systray::SystrayIcon {
            id: id.into(),
            app: format!("{id}.exe"),
            tooltip: id.into(),
            icon: None,
            order_key: String::new(),
            system: false,
        };
        let icons: Vec<_> = ["a", "b", "c", "d"].map(icon).into();
        dock.tray
            .snapshot(icons, vec!["a.exe".into(), "b.exe".into(), "c.exe".into()]);
        let crate::bar::Module::Systray(options) = module else {
            panic!("the tray expected")
        };
        let metrics = dock.tray_metrics();
        let now = Instant::now();
        let cells = dock.tray.width(options, &metrics, now);
        let padding = dock.theme.common.padding[0].max(dock.theme.common.padding[1]);
        assert_eq!(dock.tray_inset(cells), 3. + 2. + padding);
        assert_eq!(
            dock.module_body(&module),
            cells + 2. * dock.tray_inset(cells)
        );
        // A few cells are centered in a tile as long as an item.
        assert_eq!(2. * (dock.tray_inset(1.) - 3.) + 1., dock.theme.size());
        // As thick as an item, or as its cells need.
        assert_eq!(
            dock.tray_thickness(),
            dock.theme.size().max(dock.theme.tray.0 + 4.)
        );

        // The pointer in the middle of a cell, as it is laid in the tile: the top of the wave.
        let (key, center, _) = dock.tray.wave_places(options, &metrics, now).remove(1);
        dock.width = 1_000.;
        let start = dock.content_width() - dock.module_widths().1 + dock.theme.gap;
        dock.pointer = Some(dock.content_left() + start + dock.tray_inset(cells) + center);
        dock.over_capsule = true;
        let targets = dock.tray_wave_targets(now);
        let aimed = targets
            .iter()
            .find(|(own, _)| *own == key)
            .expect("the cell");
        assert!(
            (aimed.1 - dock.magnification.scale_at(0.)).abs() < 1e-4,
            "{aimed:?}"
        );
    }

    #[test]
    fn the_tray_cells_light_up_with_the_common_hover() {
        let mut dock = test_dock();
        let metrics = dock.tray_metrics();
        assert_eq!(metrics.hover, dock.theme.common.hover);
        assert_eq!(metrics.radius, dock.theme.common.radius);
        // A pill radius stops at half a cell.
        dock.theme.common.radius = 999.;
        assert_eq!(dock.tray_metrics().radius, dock.theme.tray.0 / 2.);
    }

    /// The icons and the chevron of the Dock's notification area lean in the wind of the
    /// frame, as the application icons beside them do; calm, they stay upright.
    #[test]
    fn the_tray_icons_lean_in_the_dock_wind() {
        let mut dock = test_dock();
        assert!(!dock.tray_metrics().wind.blows());
        let gust = crate::wind_lean::Gust {
            wind: loof_shell_native::wind::Wind {
                intensity: 1.,
                frequency: 1.,
                variability: 1.,
            },
            time: 1_795_000_000.,
            origin: [0., 1_400.],
            scale: 1.,
        };
        dock.wind_now = gust;
        assert_eq!(dock.tray_metrics().wind, gust);
    }

    /// An item no longer than a tile and a half turns whole, like an icon; a longer
    /// one (a clock, a weather in a row) stays upright and leans its glyphs on their own.
    #[test]
    fn only_an_item_as_short_as_a_tile_turns_whole() {
        assert!(turns_whole(48., 48.));
        assert!(turns_whole(72., 48.));
        assert!(!turns_whole(72.5, 48.));
        assert!(!turns_whole(140., 48.));
    }

    #[test]
    fn a_clock_on_a_side_edge_keeps_within_an_item() {
        let config = serde_json::json!({
            "center": [
                { "type": "applications", "options": {} },
                { "type": "datetime", "options": {} },
            ],
        });
        let mut dock = test_dock();
        dock.options.edge = Edge::Left;
        dock.configure(&config, true);
        dock.sync(vec![entry("a", false, 1)]);
        let module = dock.modules.1[0].clone();
        let blocks = dock.clocks().next().cloned().expect("a clock");
        let across = dock.theme.size() + 2. * dock.theme.margin;
        // The inside of an item tile, margins outside: the capsule keeps the Theme's thickness.
        dock.theme.border.width = 2.;
        assert_eq!(dock.across_budget(), dock.theme.size() - 4.);
        dock.theme.border.width = 0.;
        let budget = dock.across_budget();
        assert_eq!(budget, dock.theme.size());
        assert_eq!(dock.module_across(&module), across);
        assert_eq!(
            dock.rest_across(&dock.theme.clone()),
            dock.theme.capsule_height()
        );
        // Before the first measure, an estimate: `dd/mm/yyyy  hh:mm` takes three lines in 32 px.
        let estimate = dock.clock_fit(&blocks);
        assert_eq!(estimate.lines.len(), 3, "{estimate:?}");
        assert!(estimate.size <= dock.theme.text_fit.size);
        assert!(estimate.size >= dock.theme.text_fit.min_size);
        assert_eq!(
            dock.module_body(&module),
            3. * estimate.size * TEXT_LEADING
                + dock.theme.common.padding_sum()
                + 2. * dock.theme.margin
        );
        // The measure replaces it.
        let fitted = crate::fit_text::Fitted {
            lines: vec!["17:14".to_owned()],
            size: 12.,
        };
        dock.clock_fits.insert(
            blocks.clone(),
            ClockFit {
                text: "17:14".to_owned(),
                budget,
                theme: dock.theme.text_fit,
                fitted,
            },
        );
        assert_eq!(
            dock.module_body(&module),
            (12. * TEXT_LEADING + dock.theme.common.padding_sum()).max(dock.theme.size())
                + 2. * dock.theme.margin
        );
        // A Theme with fewer lines bounds the estimate too.
        dock.clock_fits.clear();
        dock.theme.text_fit.max_lines = 1;
        assert_eq!(dock.clock_fit(&blocks).lines.len(), 1);
        // The bottom edge keeps one line at its measured width.
        dock.options.edge = Edge::Bottom;
        dock.clock_widths.insert(blocks, 90.);
        let padding = dock.theme.common.padding_sum();
        assert_eq!(
            dock.module_body(&module),
            90. + padding + 2. * dock.theme.margin
        );
        assert_eq!(dock.module_across(&module), across);
    }

    #[test]
    fn each_zone_keeps_its_own_capsule_and_edge() {
        let config = serde_json::json!({
            "start": [{ "type": "start", "options": {} }],
            "end": [
                { "type": "applications", "options": {} },
                { "type": "systray", "options": {} },
            ],
        });
        let layout = layout_modules(&config);
        assert_eq!(layout.app_zone, 2);
        assert!(matches!(
            layout.sides[0].as_slice(),
            [crate::bar::Module::Start { .. }]
        ));
        assert!(layout.sides[1].is_empty() && layout.sides[2].is_empty());
        let mut dock = test_dock();
        dock.configure(&config, true);
        dock.sync(vec![entry("a", false, 1)]);
        dock.width = 1_000.;
        // Applications capsule set right: its content ends at the edge, padding included.
        let right = dock.content_left() + dock.content_width();
        assert!((right - (1_000. - dock.theme.frame_widths[1] - dock.theme.pad[1])).abs() < 1e-3);
        // Without an `applications` module, the center carries the main capsule.
        assert_eq!(layout_modules(&serde_json::json!({})).app_zone, 1);
    }

    /// A Dock saved with nothing in it draws nothing: Pick gives it a footprint, which a module can be
    /// placed on. A Dock with a module in any zone, drawn or not as a capsule of the applications, has
    /// none.
    #[test]
    fn a_dock_with_nothing_in_it_is_the_only_one_that_has_a_footprint() {
        let mut dock = test_dock();
        dock.configure(&serde_json::json!({}), true);
        assert!(dock.bare() && dock.holds_nothing());
        // Nothing in the applications capsule, but the Start zone holds a module.
        dock.configure(
            &serde_json::json!({ "start": [{ "type": "datetime", "options": {} }] }),
            true,
        );
        assert!(dock.bare(), "the applications capsule has no content");
        assert!(!dock.holds_nothing(), "the Start capsule has one");
        dock.configure(
            &serde_json::json!({ "center": [{ "type": "datetime", "options": {} }] }),
            true,
        );
        assert!(!dock.holds_nothing());
        dock.configure(&serde_json::json!({ "end": [] }), true);
        assert!(dock.holds_nothing());
    }

    /// A Dock that lists applications, with the icons `keys` (pinned, no window) shown, settled.
    fn dock_with_pins(keys: &[&str]) -> Dock {
        let mut dock = test_dock();
        dock.configure(&modules_config(&[]), true);
        let entries = keys.iter().map(|key| entry(key, true, 0)).collect();
        dock.sync_at(entries, Instant::now());
        dock
    }

    /// The Dock brought to `now`, as a frame does.
    fn frame(dock: &mut Dock, now: Instant) -> bool {
        dock.refresh_leaving(now);
        dock.refresh_presence(now)
    }

    fn pinned(keys: &[&str]) -> Vec<Entry> {
        keys.iter().map(|key| entry(key, true, 0)).collect()
    }

    #[test]
    fn the_first_state_of_the_core_lands_at_once() {
        let dock = dock_with_pins(&["a", "b"]);
        let now = Instant::now();
        assert!(dock.apps.iter().all(|app| !app.presence.running(now)));
        assert!(dock.pin_ghosts.is_empty());
        assert!(dock.app_rooms.iter().all(|room| *room == 1.));
    }

    #[test]
    fn an_icon_that_is_unpinned_closes_its_place_and_is_gone_after_340_ms() {
        let mut dock = dock_with_pins(&["a", "b"]);
        let theme = dock.theme.clone();
        let (with, without) = (
            dock.capsule_width(&theme, Instant::now()),
            dock_with_pins(&["a"]).capsule_width(&theme, Instant::now()),
        );
        let start = Instant::now();
        dock.sync_at(pinned(&["a"]), start);
        assert_eq!(dock.pin_ghosts.len(), 1);
        assert!(
            dock.ghosts.is_empty(),
            "no window closed: not the closing cycle"
        );
        // The first frame: all of it is still there.
        assert!((dock.capsule_width(&theme, start) - with).abs() < 1e-3);
        let mut previous = with;
        for ms in [60, 120, 200, 280] {
            let now = later(start, ms);
            assert!(frame(&mut dock, now));
            let length = dock.capsule_width(&theme, now);
            assert!(
                length <= previous + 1e-3 && length >= without - 1e-3,
                "{ms}: {length}"
            );
            previous = length;
        }
        assert!(previous < with - 1.);
        assert!(!frame(&mut dock, later(start, 400)));
        assert!(dock.pin_ghosts.is_empty() && dock.leaving.is_empty());
        assert!((dock.capsule_width(&theme, later(start, 400)) - without).abs() < 1e-3);
    }

    #[test]
    fn an_icon_that_is_pinned_opens_its_place() {
        let mut dock = dock_with_pins(&["a"]);
        let theme = dock.theme.clone();
        let calm = dock_with_pins(&["a", "b"]);
        let (without, with) = (
            dock.capsule_width(&theme, Instant::now()),
            calm.capsule_width(&theme, Instant::now()),
        );
        let start = Instant::now();
        dock.sync_at(pinned(&["a", "b"]), start);
        assert!(frame(&mut dock, start));
        assert!((dock.capsule_width(&theme, start) - without).abs() < 1e-3);
        assert!((dock.content_width() - dock_with_pins(&["a"]).content_width()).abs() < 1e-3);
        let mut previous = without;
        for ms in [60, 120, 200, 280] {
            let now = later(start, ms);
            frame(&mut dock, now);
            let length = dock.capsule_width(&theme, now);
            assert!(
                length >= previous - 1e-3 && length <= with + 1e-3,
                "{ms}: {length}"
            );
            previous = length;
        }
        assert!(previous > without + 1.);
        let end = later(start, 400);
        assert!(!frame(&mut dock, end));
        assert!((dock.capsule_width(&theme, end) - with).abs() < 1e-3);
        assert!((dock.content_width() - calm.content_width()).abs() < 1e-3);
        assert_eq!(dock.centers(), calm.centers());
    }

    #[test]
    fn the_icons_beside_an_icon_that_opens_its_place_glide() {
        let mut dock = dock_with_pins(&["a", "c"]);
        let calm = dock_with_pins(&["a", "b", "c"]);
        let before = dock.centers();
        let start = Instant::now();
        dock.sync_at(pinned(&["a", "b", "c"]), start);
        frame(&mut dock, later(start, 120));
        let mid = dock.centers();
        assert_eq!(mid[0], before[0]);
        assert!(mid[2] > before[1] && mid[2] < calm.centers()[2], "{mid:?}");
    }

    #[test]
    fn reduced_motion_lands_a_pin_at_once() {
        let mut dock = dock_with_pins(&["a", "b"]);
        dock.reduced_motion = true;
        let start = Instant::now();
        dock.sync_at(pinned(&["a"]), start);
        assert!(dock.pin_ghosts.is_empty());
        dock.sync_at(pinned(&["a", "b"]), start);
        assert!(!frame(&mut dock, start));
        assert!(dock.apps.iter().all(|app| !app.presence.running(start)));
    }

    #[test]
    fn an_icon_with_a_window_is_left_to_the_launch_and_close_cycle() {
        let mut dock = dock_with_pins(&["a"]);
        let start = Instant::now();
        // A window opens: a new icon, which the launch cycle draws, not this pose.
        let mut running = pinned(&["a"]);
        running.push(entry("w", false, 1));
        dock.sync_at(running.clone(), start);
        assert!(dock.apps.iter().all(|app| !app.presence.running(start)));
        // It leaves with its window still alive in the state: not this pose either.
        dock.sync_at(pinned(&["a"]), later(start, 10));
        assert!(dock.pin_ghosts.is_empty());
    }

    #[test]
    fn an_icon_pinned_again_while_it_goes_does_not_jump() {
        let mut dock = dock_with_pins(&["a", "b"]);
        let start = Instant::now();
        dock.sync_at(pinned(&["a"]), start);
        let mid = later(start, 120);
        frame(&mut dock, mid);
        let before = dock.pin_ghosts[0].presence.levels(mid);
        dock.sync_at(pinned(&["a", "b"]), mid);
        assert!(
            dock.pin_ghosts.is_empty(),
            "it is an icon of the Dock again"
        );
        assert_eq!(dock.apps[1].presence.levels(mid), before);
        assert!(!frame(&mut dock, later(mid, 400)));
    }

    /// A Dock with applications and the Modules `declared` after them, settled.
    fn dock_with_modules(modules: &[&str]) -> Dock {
        let mut dock = test_dock();
        dock.configure(&modules_config(modules), true);
        dock.sync(vec![entry("a", true, 0), entry("b", false, 1)]);
        dock
    }

    fn modules_config(modules: &[&str]) -> Value {
        let mut center: Vec<Value> = modules
            .iter()
            .map(|kind| serde_json::json!({ "type": kind, "options": {} }))
            .collect();
        center.insert(
            modules.len().min(1),
            serde_json::json!({ "type": "applications", "options": {} }),
        );
        serde_json::json!({ "center": center })
    }

    fn later(start: Instant, ms: u64) -> Instant {
        start + std::time::Duration::from_millis(ms)
    }

    /// The length of the capsule of the applications when `modules` are all there, at rest.
    fn calm_length(modules: &[&str]) -> f32 {
        let dock = dock_with_modules(modules);
        let theme = dock.theme.clone();
        dock.capsule_width(&theme, Instant::now())
    }

    #[test]
    fn a_module_that_comes_opens_the_capsule_from_nothing_to_its_place() {
        let mut dock = dock_with_modules(&["start"]);
        let theme = dock.theme.clone();
        let (without, with) = (
            calm_length(&["start"]),
            calm_length(&["start", "system_menu"]),
        );
        let start = Instant::now();
        dock.configure_at(&modules_config(&["start", "system_menu"]), false, start);
        assert!(dock.refresh_presence(start), "it moves");
        // The first frame: nothing of it yet, the capsule is what it was.
        assert!((dock.capsule_width(&theme, start) - without).abs() < 1e-3);
        let mut previous = without;
        for ms in [60, 120, 200, 280] {
            dock.refresh_presence(later(start, ms));
            let length = dock.capsule_width(&theme, later(start, ms));
            assert!(
                length >= previous - 1e-3 && length <= with + 1e-3,
                "{ms}: {length}"
            );
            previous = length;
        }
        assert!(previous > without + 1., "it has opened by now");
        assert!(
            !dock.refresh_presence(later(start, 400)),
            "and it comes to rest"
        );
        assert!((dock.capsule_width(&theme, later(start, 400)) - with).abs() < 1e-3);
        assert!(dock.module_ghosts.is_empty());
    }

    #[test]
    fn a_module_that_goes_closes_its_place_and_leaves_no_ghost() {
        let mut dock = dock_with_modules(&["start", "system_menu"]);
        let theme = dock.theme.clone();
        let (with, without) = (
            calm_length(&["start", "system_menu"]),
            calm_length(&["start"]),
        );
        let start = Instant::now();
        dock.configure_at(&modules_config(&["start"]), false, start);
        assert_eq!(dock.module_ghosts.len(), 1);
        // The first frame: all of it is still there.
        assert!((dock.capsule_width(&theme, start) - with).abs() < 1e-3);
        let mut previous = with;
        for ms in [60, 120, 200, 280] {
            dock.refresh_presence(later(start, ms));
            let length = dock.capsule_width(&theme, later(start, ms));
            assert!(
                length <= previous + 1e-3 && length >= without - 1e-3,
                "{ms}: {length}"
            );
            previous = length;
        }
        assert!(previous < with - 1.);
        assert!(!dock.refresh_presence(later(start, 400)));
        assert!(
            dock.module_ghosts.is_empty(),
            "nothing is left after 340 ms"
        );
        assert!((dock.capsule_width(&theme, later(start, 400)) - without).abs() < 1e-3);
    }

    #[test]
    fn what_the_modules_take_of_the_row_follows_their_room() {
        let mut dock = dock_with_modules(&["start"]);
        let calm = dock_with_modules(&["start", "system_menu"]);
        let start = Instant::now();
        dock.configure_at(&modules_config(&["start", "system_menu"]), false, start);
        // The Module is after the applications: its width is the trailing one.
        let alone = dock_with_modules(&["start"]).module_widths().1;
        assert!(calm.module_widths().1 > alone + 1.);
        assert!(
            (dock.module_widths().1 - alone).abs() < 1e-3,
            "not opened yet"
        );
        dock.refresh_presence(later(start, 100));
        let mid = dock.module_widths().1;
        assert!(mid > alone && mid < calm.module_widths().1, "{mid}");
        dock.refresh_presence(later(start, 400));
        assert!((dock.module_widths().1 - calm.module_widths().1).abs() < 1e-3);
        assert!((dock.content_width() - calm.content_width()).abs() < 1e-3);
    }

    #[test]
    fn an_immediate_configuration_leaves_no_ghost_and_nothing_running() {
        let mut dock = dock_with_modules(&["start", "system_menu"]);
        let start = Instant::now();
        dock.configure_at(&modules_config(&["start"]), true, start);
        assert!(dock.module_ghosts.is_empty());
        assert!(!dock.refresh_presence(start));
        dock.configure_at(&modules_config(&["start", "system_menu"]), true, start);
        assert!(!dock.refresh_presence(start));
        assert!(
            dock.presence[0]
                .iter()
                .all(|presence| !presence.running(start))
        );
    }

    #[test]
    fn a_module_that_stays_keeps_its_wave() {
        let mut dock = dock_with_modules(&["start"]);
        dock.module_waves = vec![Transition::at_rest(1.3)];
        let start = Instant::now();
        dock.configure_at(&modules_config(&["start", "system_menu"]), false, start);
        assert_eq!(dock.module_waves.len(), 2);
        assert_eq!(dock.module_waves[0].to, 1.3);
        assert_eq!(dock.module_waves[1].to, 1.);
        dock.configure_at(&modules_config(&["start"]), false, later(start, 10));
        assert_eq!(dock.module_waves[0].to, 1.3);
    }

    #[test]
    fn a_module_that_comes_back_while_it_goes_does_not_jump() {
        let mut dock = dock_with_modules(&["start", "system_menu"]);
        let start = Instant::now();
        dock.configure_at(&modules_config(&["start"]), false, start);
        let mid = later(start, 120);
        let before = dock.module_ghosts[0].presence.levels(mid);
        dock.configure_at(&modules_config(&["start", "system_menu"]), false, mid);
        assert!(
            dock.module_ghosts.is_empty(),
            "it is a Module of the Dock again"
        );
        assert_eq!(dock.presence[1][0].levels(mid), before);
        dock.refresh_presence(later(mid, 400));
        assert!(!dock.presence[1][0].running(later(mid, 400)));
    }

    #[test]
    fn removing_the_applications_module_hides_the_applications_until_it_returns() {
        let with = serde_json::json!({ "center": [
            { "type": "start", "options": {} },
            { "type": "applications", "options": {} },
        ]});
        let without = serde_json::json!({ "center": [{ "type": "start", "options": {} }] });
        let keys = |dock: &Dock| {
            dock.apps
                .iter()
                .map(|app| app.entry.key.clone())
                .collect::<Vec<_>>()
        };
        let mut dock = test_dock();
        dock.configure(&with, true);
        dock.sync(vec![entry("a", true, 0), entry("b", false, 1)]);
        assert_eq!(keys(&dock), ["a", "b"]);
        dock.configure(&without, true);
        assert!(dock.apps.is_empty(), "no application without the module");
        assert_eq!(dock.separator_at(), None, "nor the pinned separator");
        // The core keeps publishing: the state stays aside, without an item.
        dock.sync(vec![
            entry("a", true, 1),
            entry("b", false, 1),
            entry("c", false, 1),
        ]);
        assert!(dock.apps.is_empty());
        assert_eq!(dock.content_width(), dock.module_widths().0);
        assert!(!dock.bare(), "the start button keeps its capsule");
        dock.configure(
            &serde_json::json!({ "end": [{ "type": "datetime", "options": {} }] }),
            true,
        );
        assert!(dock.bare(), "an empty center draws no capsule");
        dock.configure(&with, true);
        assert_eq!(
            keys(&dock),
            ["a", "b", "c"],
            "the last state comes back with the module"
        );
    }

    #[test]
    fn a_full_width_frame_keeps_the_content_aligned_in_its_zone() {
        for (zone, config) in [
            (
                0,
                serde_json::json!({ "start": [{ "type": "applications", "options": {} }] }),
            ),
            (
                1,
                serde_json::json!({ "center": [{ "type": "applications", "options": {} }] }),
            ),
            (
                2,
                serde_json::json!({ "end": [{ "type": "applications", "options": {} }] }),
            ),
        ] {
            let mut dock = test_dock();
            dock.configure(&config, true);
            dock.sync(vec![entry("a", false, 1), entry("b", false, 1)]);
            dock.width = 1_000.;
            dock.theme.edge_margin = 10.;
            dock.theme.pad = [4., 12., 4., 12.];
            let border = dock.theme.frame_widths[3];
            let content = dock.content_width();
            // Frame to the content: the existing one, without the edge gap.
            dock.theme.extent = loof_style::DockExtent::Content;
            let fitted = dock.content_left();
            // Full width: the frame goes from 10 to 990, the content stays set according to its
            // zone.
            dock.theme.extent = loof_style::DockExtent::Fill;
            let left = dock.content_left();
            match zone {
                0 => assert!((left - (10. + border + 12.)).abs() < 1e-3, "{left}"),
                2 => assert!(
                    (left + content - (1_000. - 10. - border - 12.)).abs() < 1e-3,
                    "{left}"
                ),
                _ => {
                    // Centered in the frame's room: same middle as the frame to the content.
                    assert!((left + content / 2. - 500.).abs() < 1e-3, "{left}");
                    assert!((fitted + content / 2. - 500.).abs() < 1e-3, "{fitted}");
                }
            }
            // The rest centers, hence the wave and the drag, stay those of the content.
            let centers = dock.centers();
            let half = dock.theme.size() / 2.;
            assert_eq!(centers[0], half);
            assert_eq!(centers[1], half + dock.theme.stride());
        }
    }

    #[test]
    fn start_and_system_menu_ride_the_wave_but_not_separators() {
        let config = serde_json::json!({
            "center": [
                { "type": "system_menu", "options": {} },
                { "type": "separator", "options": {} },
                { "type": "applications", "options": {} },
                { "type": "start", "options": { "design": "gloofy" } },
            ],
        });
        let mut dock = test_dock();
        dock.configure(&config, true);
        dock.sync(vec![entry("a", false, 1)]);
        dock.width = 1_000.;
        let centers = dock.module_centers();
        assert_eq!(dock.module_waves.len(), 3);
        assert!(centers[0].is_some() && centers[1].is_none() && centers[2].is_some());
        // The last module follows the application's item, one item step further.
        let app = dock.centers()[0];
        let start = centers[2].unwrap();
        assert!(
            (start - app - dock.theme.stride()).abs() < 0.01,
            "{start} {app}"
        );
        // Pointer on Start: Start at its maximum, the neighboring application a little less.
        dock.pointer = Some(dock.content_left() + start);
        dock.over_capsule = true;
        assert_eq!(dock.wave_at(start), dock.magnification.scale_at(0.));
        assert!(dock.wave_target(0) < dock.wave_at(start));
        assert!(dock.wave_target(0) > 1.);
        // The material follows the drawn width: Start widened by its wave, separator fixed.
        let now = Instant::now();
        dock.module_waves = vec![Transition::at_rest(1.5); 3];
        let modules: Vec<_> = dock
            .modules
            .0
            .iter()
            .chain(&dock.modules.1)
            .cloned()
            .collect();
        let size = dock.theme.size();
        assert_eq!(
            dock.module_width_at(2, &modules[2], now),
            dock.module_body(&modules[2]) + size * 0.5
        );
        assert_eq!(
            dock.module_width_at(1, &modules[1], now),
            dock.module_body(&modules[1])
        );
    }

    #[test]
    fn the_separator_moves_during_the_drag_not_after() {
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.applications.separator = true;
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", false, 1),
            entry("d", false, 1),
        ]);
        let stride = dock.theme.stride();
        // "d" dragged toward the start: it enters the pinned block.
        let mut drag = Drag::new(3, 0.);
        drag.target_dx = -3. * stride;
        dock.drag = Some(drag);
        let now = Instant::now();
        for _ in 0..5 {
            dock.advance(now);
        }
        assert!(
            dock.drag.as_ref().unwrap().current < 2,
            "the gap is inside the pinned block"
        );
        assert_eq!(
            dock.separator_shift.to, stride,
            "the separator steps back by one"
        );
    }

    #[test]
    fn an_icon_pins_last_in_one_gesture() {
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.applications.separator = true;
        // a b | c d: "d" dragged just left of the separator, after "b".
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", false, 1),
            entry("d", false, 1),
        ]);
        let centers = dock.centers();
        let (_, separator) = dock.place(4, dock.separator_at());
        let rule = separator.unwrap() + dock.theme.separator.width / 2.;
        let left_of_rule = (centers[1] + rule) / 2.;
        assert_eq!(dock.grouped_slot(3, left_of_rule), Some((2, true)));
        // Just right of the line: first rank of the open block, without pinning.
        let right_of_rule = (rule + centers[2]) / 2.;
        assert_eq!(dock.grouped_slot(3, right_of_rule), Some((2, false)));
        // During the gesture, "b" stays in place: only the separator moves back.
        let mut drag = Drag::new(3, 0.);
        drag.target_dx = left_of_rule - centers[3];
        dock.drag = Some(drag);
        let now = Instant::now();
        for _ in 0..3 {
            dock.advance(now);
        }
        assert_eq!(
            dock.shifts[1].to, 0.,
            "the last pinned item does not follow the separator"
        );
        assert_eq!(dock.separator_shift.to, dock.theme.stride());
    }

    #[test]
    fn a_drop_in_the_other_block_pins_or_unpins() {
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        // Two pinned then two open: the boundary is at rank 2.
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", false, 1),
            entry("d", false, 1),
        ]);
        // The open "c" (rank 2) dropped at rank 0 enters the pinned block.
        assert_eq!(dock.block_at(2, 0), Some(true));
        // Dropped at rank 3, it stays in its own.
        assert_eq!(dock.block_at(2, 3), Some(false));
        // A single populated block: no boundary to cross.
        dock.sync(vec![entry("a", true, 0), entry("b", true, 0)]);
        assert_eq!(dock.block_at(0, 1), None);
        // Without grouping, the drag never changes pinning.
        dock.applications.group_pinned = GroupPinned::Ungrouped;
        dock.sync(vec![entry("a", true, 0), entry("b", false, 1)]);
        assert_eq!(dock.block_at(1, 0), None);
    }

    #[test]
    fn a_small_source_is_upscaled_smoothly_not_in_blocks() {
        // 2×2: opaque black on the left, opaque white on the right.
        let source = [
            0, 0, 0, 255, 255, 255, 255, 255, //
            0, 0, 0, 255, 255, 255, 255, 255,
        ];
        let out = resample(&source, 2, 2, 8).unwrap();
        let row: Vec<u8> = (0..8).map(|x| out[x * 4]).collect();
        // The edges keep their color; the middle goes through intermediate grays.
        assert_eq!((row[0], row[7]), (0, 255));
        assert!(row[3] > 0 && row[3] < 255 && row[4] > row[3]);
        assert!(out.chunks_exact(4).all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn a_small_source_keeps_a_steep_edge_when_it_is_barely_enlarged() {
        // 4×1 rows: two opaque black pixels, two opaque white ones, enlarged by half.
        let source = [
            0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ]
        .repeat(4);
        let out = resample(&source, 4, 4, 6).unwrap();
        let row: Vec<u8> = (0..6).map(|x| out[x * 4]).collect();
        // The edge passes within two pixels, and never leaves what a pixel can hold.
        assert_eq!((row[0], row[1], row[4], row[5]), (0, 0, 255, 255));
        assert!(row[2] < 96 && row[3] > 160, "{row:?}");
        assert!(out.chunks_exact(4).all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn a_source_barely_larger_than_its_target_shares_its_pixels_by_fractions() {
        // 3×3 → 2×2: each target pixel covers one source pixel and a half along both axes.
        let mut source = Vec::new();
        for _ in 0..3 {
            source.extend_from_slice(&[0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255]);
        }
        let out = resample(&source, 3, 3, 2).unwrap();
        // Left: a black pixel and half a black one. Right: half a black one and a white one.
        assert_eq!(out[0], 0);
        assert!((out[4] as i32 - 170).abs() <= 2, "{}", out[4]);
    }

    #[test]
    fn reorder_moves_one_item() {
        let mut order = vec!['a', 'b', 'c', 'd'];
        reorder(&mut order, 0, 2);
        assert_eq!(order, ['b', 'c', 'a', 'd']);
        reorder(&mut order, 3, 0);
        assert_eq!(order, ['d', 'b', 'c', 'a']);
        reorder(&mut order, 9, 0);
        assert_eq!(order, ['d', 'b', 'c', 'a']);
    }

    #[test]
    fn spring_lifts_tilts_and_settles_in_the_hole() {
        let organic = Organic::default();
        let centers = [0., 44., 88., 132.];
        let mut drag = Drag::new(0, 100.);
        drag.target_dx = 90.;
        let mut max_tilt: f32 = 0.;
        let mut pose = None;
        for _ in 0..20 {
            let (p, settled) = drag.step(&organic, 44., &centers);
            assert!(!settled);
            max_tilt = max_tilt.max(p.tilt_deg.abs());
            pose = Some(p);
        }
        let pose = pose.unwrap();
        // Full pickup: ×2 scale and 12 px elevation, bounded tilt.
        assert_eq!(pose.scale, 2.);
        assert_eq!(pose.dy, -12.);
        assert!(max_tilt > 0. && max_tilt <= 20.);
        assert_eq!(drag.current, 2);
        drag.release_to(centers[drag.current] - centers[drag.from]);
        let mut steps = 0;
        let last = loop {
            let (p, settled) = drag.step(&organic, 44., &centers);
            steps += 1;
            assert!(steps < 500, "the spring must settle");
            if settled {
                break p;
            }
        };
        assert!((last.dx - 88.).abs() < 0.4);
        assert!((last.scale - 1.).abs() < 0.02);
    }

    #[test]
    fn without_the_effect_the_item_follows_the_pointer_and_drops_at_once() {
        // Neutral tokens of the starting CSS: `--drag-spring:1`, `--drag-damp:0`.
        let plain = Organic {
            enabled: false,
            pickup_scale: 1.,
            rise: 0.,
            spring: 1.,
            momentum: 0.,
            tilt: 0.,
            tilt_limit: 0.,
            ..Organic::default()
        };
        let centers = [0., 44., 88., 132.];
        let mut drag = Drag::new(0, 100.);
        drag.target_dx = 90.;
        let (pose, settled) = drag.step(&plain, 44., &centers);
        assert!(!settled);
        assert_eq!(
            pose,
            Pose {
                dx: 90.,
                dy: 0.,
                scale: 1.,
                tilt_deg: 0.,
            }
        );
        assert_eq!(drag.current, 2);
        drag.release_to(centers[drag.current] - centers[drag.from]);
        let (pose, settled) = drag.step(&plain, 44., &centers);
        assert!(settled);
        assert_eq!(pose.dx, 88.);
    }

    #[test]
    fn pop_easing_overshoots_and_ends_exactly() {
        let pop = CubicBezier::POP;
        assert!(pop.ease(0.).abs() < 1e-5);
        assert!((pop.ease(1.) - 1.).abs() < 1e-5);
        let peak = (1..100)
            .map(|i| pop.ease(i as f32 / 100.))
            .fold(0., f32::max);
        assert!(peak > 1.05, "the pop overshoots its target: {peak}");
        let linear = CubicBezier(0., 0., 1., 1.);
        for i in 0..=10 {
            let x = i as f32 / 10.;
            assert!((linear.ease(x) - x).abs() < 1e-3);
        }
    }

    #[test]
    fn transitions_restart_from_the_current_value() {
        let start = Instant::now();
        let mut shift = Transition::at_rest(0.);
        shift.retarget(-44., start, 340., CubicBezier::POP);
        let middle = start + std::time::Duration::from_millis(170);
        let value = shift.value(middle);
        assert!(value < 0. && value > -60.);
        // Retargeted with another duration and another easing, it restarts without a jump.
        shift.retarget(0., middle, 160., CubicBezier::EASE);
        assert!((shift.value(middle) - value).abs() < 1e-4);
        let end = middle + std::time::Duration::from_millis(160);
        assert_eq!(shift.value(end), 0.);
        assert!(!shift.running(end));
    }

    /// The auto-hide and the handle follow the declaration the core pushes, without a restart.
    #[test]
    fn the_declaration_sets_the_auto_hide_and_the_handle() {
        use crate::dock_handle::{CollapsedHint, Width};
        let declared = serde_json::json!({
            "auto_hide": true,
            "auto_hide_delay": 1500,
            "auto_hide_wake": 5000,
            "auto_hide_wake_delay": 120,
            "collapsed_hint": "handle",
            "collapsed_hint_width": "fixed",
            "collapsed_hint_fixed_width": 64,
        });
        let options = Options::default().with_hiding_of(&declared);
        assert_eq!(
            options.auto_hide,
            Some(AutoHide {
                delay_ms: 1500,
                wake_px: 1_024,
                wake_delay_ms: 120,
            })
        );
        assert_eq!(
            options.collapsed_hint,
            CollapsedHint::Handle(Width::Fixed(64))
        );
        // Turned off, and the handle gone.
        let off = options.with_hiding_of(&serde_json::json!({
            "auto_hide": false,
            "collapsed_hint": "none",
        }));
        assert_eq!(off.auto_hide, None);
        assert_eq!(off.collapsed_hint, CollapsedHint::None);
        // Another part of the options, and a declaration that says nothing of it, stay as they are.
        let kept = Options {
            preview: false,
            ..options
        };
        assert_eq!(
            kept.with_hiding_of(&serde_json::json!({ "edge": "top" })),
            kept
        );
        assert!(!kept.with_hiding_of(&declared).preview);
    }

    /// The Dock follows the edge the core pushes, without a restart.
    #[test]
    fn the_declaration_moves_the_dock_to_another_edge() {
        let left = Options::default().with_edge_of(&serde_json::json!({ "edge": "left" }));
        assert_eq!(left.edge, Edge::Left);
        assert_eq!(
            left.with_edge_of(&serde_json::json!({ "start": [] })).edge,
            Edge::Left,
            "a declaration that says nothing of it keeps it"
        );
    }

    #[test]
    fn auto_hide_retracts_after_idle_and_wakes_after_a_pause_at_the_edge() {
        let config = AutoHide {
            delay_ms: 800,
            wake_px: 4,
            wake_delay_ms: 50,
        };
        let at = |ms: u64| Instant::now() + std::time::Duration::from_millis(ms);
        let start = at(0);
        let later = |ms: u64| start + std::time::Duration::from_millis(ms);
        let mut state = HideState::default();
        // Pointer inside: never a retraction.
        assert!(!state.tick(&config, true, false, later(0)));
        assert!(!state.tick(&config, true, false, later(5_000)));
        // Outside: countdown, retraction at 800 ms.
        assert!(!state.tick(&config, false, false, later(5_000)));
        assert!(!state.tick(&config, false, false, later(5_799)));
        // A return inside resets the count to zero.
        assert!(!state.tick(&config, true, false, later(5_799)));
        assert!(!state.tick(&config, false, false, later(6_000)));
        assert!(state.tick(&config, false, false, later(6_800)));
        assert!(state.hidden);
        // Retracted: passing by the edge without resting on it does not wake it.
        assert!(!state.tick(&config, false, true, later(7_000)));
        assert!(!state.tick(&config, false, false, later(7_040)));
        assert!(!state.tick(&config, false, true, later(7_100)));
        assert!(state.tick(&config, false, true, later(7_150)));
        assert!(!state.hidden);
    }

    /// The Dock Carve has selected is held out: a retracted one comes back at once, and a
    /// held one never starts its countdown; let go, it retracts after the delay like any other.
    #[test]
    fn a_dock_that_is_held_out_comes_back_and_never_retracts_until_it_is_let_go() {
        let config = AutoHide {
            delay_ms: 800,
            wake_px: 4,
            wake_delay_ms: 50,
        };
        let start = Instant::now();
        let later = |ms: u64| start + std::time::Duration::from_millis(ms);
        let mut state = HideState {
            hidden: true,
            ..HideState::default()
        };
        assert!(state.hold(), "a retracted Dock flips back out");
        assert!(!state.hidden);
        assert!(!state.hold(), "an extended one has nothing to flip");
        // Held every tick, the pointer far away: the count never runs.
        for ms in [0, 800, 5_000, 60_000] {
            assert!(!state.hold());
            assert!(!state.hidden, "{ms} ms");
        }
        // Let go: the countdown starts from there.
        assert!(!state.tick(&config, false, false, later(60_000)));
        assert!(state.tick(&config, false, false, later(60_800)));
        assert!(state.hidden);
    }

    /// The collapsed handle takes its "waking" shade exactly while the dwell at the edge runs: not
    /// when the Dock is out, not before the pointer reaches the wake band.
    #[test]
    fn the_wake_dwell_is_visible_to_the_collapsed_handle() {
        let config = AutoHide {
            delay_ms: 800,
            wake_px: 4,
            wake_delay_ms: 50,
        };
        let start = Instant::now();
        assert!(!HideState::default().waking(), "a shown Dock is not waking");
        let mut state = HideState {
            hidden: true,
            ..HideState::default()
        };
        assert!(!state.waking(), "away from the edge, nothing runs");
        assert!(!state.tick(&config, false, true, start));
        assert!(state.waking(), "the dwell runs on the wake band");
        assert!(!state.tick(&config, false, false, start));
        assert!(!state.waking(), "leaving the band cancels it");
        assert!(!state.tick(&config, false, true, start));
        assert!(state.tick(
            &config,
            false,
            true,
            start + std::time::Duration::from_millis(50)
        ));
        assert!(
            !state.waking(),
            "awake: the Dock is out, the handle is gone"
        );
    }

    /// The handle follows the Dock where it comes back: the applications capsule, and the
    /// capsules of the other zones, whatever the along-edge length of the window.
    #[test]
    fn the_collapsed_handle_spans_the_capsules_of_the_dock_at_rest() {
        let mut dock = test_dock();
        assert_eq!(
            dock.rest_span(),
            None,
            "an empty Dock leaves no length to follow"
        );
        dock.sync((0..4).map(|i| entry(&i.to_string(), false, 1)).collect());
        dock.width = 1000.;
        let theme = &dock.theme;
        let length = theme.pad[1]
            + theme.pad[3]
            + (theme.frame_widths[1] + theme.frame_widths[3])
            + dock.content_width();
        let (start, end) = dock.rest_span().expect("a Dock with applications");
        assert!(
            (end - start - length).abs() < 1e-3,
            "{start}..{end} vs {length}"
        );
        // Centred zone: the capsule sits around the middle of the edge.
        assert!(start > 0. && end < 1000.);
        assert!(
            ((start + end) / 2. - 500.).abs() <= (theme.pad[3] - theme.pad[1]).abs() / 2. + 1e-3
        );
        // At the start of the edge the capsule is flush with it.
        dock.app_zone = 0;
        let (start, _) = dock.rest_span().unwrap();
        assert!(start.abs() < 1e-3);
    }

    /// A fullscreen application on the Dock's screen: the Dock retracts at once and the edge no
    /// longer wakes it; once the fullscreen closes, a pause at the edge brings it back as usual.
    #[test]
    fn a_fullscreen_application_suspends_the_edge_wake_until_it_closes() {
        let config = AutoHide {
            delay_ms: 800,
            wake_px: 4,
            wake_delay_ms: 50,
        };
        let start = Instant::now();
        let later = |ms: u64| start + std::time::Duration::from_millis(ms);
        let mut state = HideState::default();
        // Dock out, pointer on it: the fullscreen retracts it without waiting for the delay.
        assert!(!state.tick(&config, true, false, later(0)));
        assert!(state.suspend());
        assert!(state.hidden);
        // A pause at the edge begun just before the fullscreen…
        let mut state = HideState {
            hidden: true,
            ..HideState::default()
        };
        assert!(!state.tick(&config, false, true, later(1_000)));
        assert!(!state.tick(&config, false, true, later(1_040)));
        // …is dropped by it; covered, the edge is not even consulted (60 Hz ticks for 5 s).
        for tick in 0..300 {
            assert!(!state.suspend(), "tick {tick}");
            assert!(state.hidden);
        }
        // Fullscreen closed with the pointer still at the edge: the pause counts from scratch,
        // then the Dock comes back as usual.
        assert!(!state.tick(&config, false, true, later(6_100)));
        assert!(!state.tick(&config, false, true, later(6_140)));
        assert!(state.tick(&config, false, true, later(6_150)));
        assert!(!state.hidden);
    }

    /// 1920 × 1080 screen at the origin, Dock at the bottom: 60 px capsules plus 8 px edge gap,
    /// 4 px wake zone.
    fn bottom_zone() -> RevealZone {
        RevealZone {
            monitor: (0., 0., 1_920., 1_080.),
            extent: 68.,
            wake: 4.,
            edge: Edge::Bottom,
        }
    }

    #[test]
    fn the_reveal_zone_spans_the_screen_width_from_the_edge_to_the_capsule_top() {
        let zone = bottom_zone();
        // Wake: the last 4 pixels, over the whole width of the screen.
        assert!(zone.at_edge(0., 1_079.));
        assert!(zone.at_edge(1_919., 1_076.));
        assert!(!zone.at_edge(960., 1_075.));
        // Revealed zone: transparency under the capsule, side capsules and edge included.
        assert!(zone.contains(960., 1_079.));
        assert!(zone.contains(960., 1_076.));
        assert!(zone.contains(20., 1_040.));
        assert!(zone.contains(1_900., 1_012.));
        assert!(!zone.contains(960., 1_011.));
        // Outside the Dock's screen (neighboring screen): neither wake nor revealed zone.
        assert!(!zone.contains(-1., 1_079.));
        assert!(!zone.contains(1_920., 1_079.));
        assert!(!zone.at_edge(2_000., 1_079.));
        // At the top edge: the band starts from the top of the screen.
        // Down a side, the wake band is a column and the zone spans the height of the screen.
        let left = RevealZone {
            edge: Edge::Left,
            ..bottom_zone()
        };
        assert!(left.at_edge(3., 0.) && left.at_edge(0., 1_079.) && !left.at_edge(4., 540.));
        assert!(left.contains(67., 540.) && !left.contains(68., 540.));
        let right = RevealZone {
            edge: Edge::Right,
            ..bottom_zone()
        };
        assert!(right.at_edge(1_919., 540.) && !right.at_edge(1_915., 540.));
        assert!(right.contains(1_852., 0.) && !right.contains(1_851., 0.));
        let top = RevealZone {
            edge: Edge::Top,
            ..bottom_zone()
        };
        assert!(top.at_edge(960., 0.) && !top.at_edge(960., 4.));
        assert!(top.contains(960., 67.) && !top.contains(960., 68.));
        // A wake zone deeper than the capsules stays covered.
        let deep = RevealZone {
            wake: 100.,
            ..bottom_zone()
        };
        assert!(deep.contains(960., 985.));
    }

    /// Regression: pointer resting at the edge (or on the transparency, or on a side
    /// capsule) for five seconds, ticks at 60 Hz. The Dock comes out once and does not retract
    /// again; it only retracts after leaving the zone and after the delay.
    #[test]
    fn a_pointer_resting_in_the_reveal_zone_keeps_the_dock_out_without_bouncing() {
        let config = AutoHide {
            delay_ms: 500,
            wake_px: 4,
            wake_delay_ms: 50,
        };
        let zone = bottom_zone();
        let start = Instant::now();
        let later = |ms: u64| start + std::time::Duration::from_millis(ms);
        // Dock retracted at the start.
        let mut state = HideState {
            hidden: true,
            ..HideState::default()
        };
        // Screen edge, transparency under the capsule, then side capsule (Start).
        let path = |ms: u64| -> (f32, f32) {
            match ms {
                0..2_000 => (960., 1_079.),
                2_000..3_500 => (960., 1_070.),
                _ => (30., 1_040.),
            }
        };
        let mut toggles = 0;
        for ms in (0..5_000).step_by(16) {
            let (x, y) = path(ms);
            if state.tick(&config, zone.contains(x, y), zone.at_edge(x, y), later(ms)) {
                toggles += 1;
            }
        }
        assert_eq!(toggles, 1, "a single wake-up, no retraction");
        assert!(!state.hidden);
        // Leaving the zone: retraction only after the delay.
        let (x, y) = (960., 900.);
        assert!(!zone.contains(x, y));
        assert!(!state.tick(&config, false, false, later(5_000)));
        assert!(!state.tick(&config, false, false, later(5_499)));
        assert!(state.tick(&config, false, false, later(5_500)));
        assert!(state.hidden);
        // Retracted: coming back into the zone without touching the edge does not bring it out.
        assert!(!state.tick(&config, zone.contains(960., 1_040.), false, later(5_600)));
        assert!(!state.tick(&config, zone.contains(960., 1_040.), false, later(6_600)));
        assert!(state.hidden);
    }

    #[test]
    fn wave_follows_the_magnification_effect() {
        let wave = Magnification::default();
        // Pointer on the center: ×2; at the reach (100 px) and beyond: exact rest.
        assert_eq!(wave.scale_at(0.), 2.);
        assert_eq!(wave.scale_at(100.), 1.);
        assert_eq!(wave.scale_at(-250.), 1.);
        // Symmetric cosine: at mid-reach, 1 + cos(π/4).
        let half = 1. + std::f32::consts::FRAC_1_SQRT_2;
        assert!((wave.scale_at(50.) - half).abs() < 1e-5);
        assert!((wave.scale_at(-50.) - half).abs() < 1e-5);
        // Continuous at the edge of the reach: no jump when an item enters it.
        assert!(wave.scale_at(99.9) - 1. < 2e-3);
    }

    #[test]
    fn the_focus_indicator_slides_stretches_then_settles() {
        let focus = dock_theme::Focus {
            slide_ms: 400.,
            slide_easing: CubicBezier(0., 0., 1., 1.),
            stretch_inertia: 0.5,
            ..Theme::default().focus
        };
        let start = Instant::now();
        let slide = FocusSlide {
            key: None,
            start: Some(start),
            dx: -80.,
            stretch: 3.,
            squash: 0.5,
            from_left: true,
        };
        let at = |ms: u64| slide.pose(&focus, start + std::time::Duration::from_millis(ms));
        // Start: the whole distance remains, shape at rest.
        assert_eq!(at(0), (-80., 1., true));
        // Stretch peak at `inertia`, halfway along a linear curve.
        let (shift, scale, _) = at(200);
        assert!((shift + 40.).abs() < 1e-3 && (scale - 3.).abs() < 1e-3);
        // Squash at 93%, then rest on arrival.
        assert!((at(372).1 - 0.5).abs() < 1e-3);
        assert_eq!(at(400), (0., 1., true));
        assert!(!slide.running(&focus, start + std::time::Duration::from_millis(401)));
    }

    /// "Hide when focused": the open-window indicator of the app receiving focus goes once the
    /// focus slide has come as far as the Focus follow of Dock app response says.
    #[test]
    fn the_arriving_open_indicator_hides_at_the_slide_percentage() {
        // The threshold alone: 0 at once, 86% when the indicator arrives, 100% at the end.
        assert!(open_indicator_hidden(0., 0.));
        assert!(!open_indicator_hidden(0.85, 0.86) && open_indicator_hidden(0.86, 0.86));
        assert!(!open_indicator_hidden(0.99, 1.) && open_indicator_hidden(1., 1.));
        assert!(open_indicator_hidden(1.5, 1.), "after the slide");

        let start = Instant::now();
        let ms = |ms: u64| start + std::time::Duration::from_millis(ms);
        let slide = FocusSlide {
            key: Some("b".into()),
            start: Some(start),
            dx: -80.,
            ..FocusSlide::default()
        };
        let focus = |slide_ms: f32, percent: f32| dock_theme::Focus {
            slide_ms,
            open_hide_at: percent / 100.,
            ..Theme::default().focus
        };
        let at_86 = focus(400., 86.);
        assert!(!slide.hides_open_indicator("b", &at_86, ms(0)));
        assert!(!slide.hides_open_indicator("b", &at_86, ms(340)));
        assert!(slide.hides_open_indicator("b", &at_86, ms(345)));
        let at_0 = focus(400., 0.);
        assert!(slide.hides_open_indicator("b", &at_0, ms(0)));
        let at_100 = focus(400., 100.);
        assert!(!slide.hides_open_indicator("b", &at_100, ms(399)));
        assert!(slide.hides_open_indicator("b", &at_100, ms(401)));
        // No slide (zero duration, or none started): hidden at once, as without the Effect.
        assert!(slide.hides_open_indicator("b", &focus(0., 100.), ms(0)));
        let still = FocusSlide {
            key: Some("b".into()),
            ..FocusSlide::default()
        };
        assert!(still.hides_open_indicator("b", &at_100, ms(0)));
        // The slide heads elsewhere (focus moved on, interrupting it): not this app's slide.
        assert!(slide.hides_open_indicator("a", &at_100, ms(0)));
        // Interrupted: focus moves on before the end, the new slide starts over for the new app.
        let next = FocusSlide {
            key: Some("a".into()),
            start: Some(ms(200)),
            dx: 80.,
            ..FocusSlide::default()
        };
        assert!(!next.hides_open_indicator("a", &at_86, ms(200 + 340)));
        assert!(next.hides_open_indicator("a", &at_86, ms(200 + 345)));
        // The theme reads the Effect's percentage as a share of the slide, defaulting to the end.
        assert_eq!(Theme::default().focus.open_hide_at, 1.);
    }

    #[test]
    fn wave_grows_the_icon_from_its_bottom_edge() {
        use gpui::{point, px};
        // 32 px `.ic` placed at (100, 40): pivot at the middle of its bottom edge (at the top edge,
        // `from_edge` takes the top edge, same computation around another pivot).
        let m = item_transform((116., 72.), 2., 0.);
        let p = m.apply(point(px(100.), px(40.)));
        assert_eq!((f32::from(p.x), f32::from(p.y)), (84., 8.));
        let bottom = m.apply(point(px(132.), px(72.)));
        assert_eq!((f32::from(bottom.x), f32::from(bottom.y)), (148., 72.));
    }

    #[test]
    fn item_transform_is_exact_unit_at_rest() {
        // Exact unit: the shaders then keep the original path.
        assert_eq!(
            item_transform((120., 40.), 1., 0.),
            gpui::TransformationMatrix::unit()
        );
    }

    #[test]
    fn item_transform_scales_and_tilts_around_the_center() {
        use gpui::{point, px};
        let center = (100., 50.);
        let at = |m: &gpui::TransformationMatrix, x: f32, y: f32| {
            let p = m.apply(point(px(x), px(y)));
            (f32::from(p.x), f32::from(p.y))
        };
        let close = |(x, y): (f32, f32), (ex, ey): (f32, f32)| {
            assert!(
                (x - ex).abs() < 1e-3 && (y - ey).abs() < 1e-3,
                "({x}, {y}) ≠ ({ex}, {ey})"
            );
        };
        // ×2: the center stays fixed, a corner moves away by double.
        let scale = item_transform(center, 2., 0.);
        close(at(&scale, 100., 50.), (100., 50.));
        close(at(&scale, 116., 66.), (132., 82.));
        // CSS 90°, clockwise on screen (y down): right → down.
        let quarter = item_transform(center, 1., 90.);
        close(at(&quarter, 110., 50.), (100., 60.));
        // 20° and ×2 composed: the distance to the center doubles, the angle turns by 20°.
        let both = item_transform(center, 2., 20.);
        let (x, y) = at(&both, 110., 50.);
        close(
            (x, y),
            (
                100. + 20. * 20f32.to_radians().cos(),
                50. + 20. * 20f32.to_radians().sin(),
            ),
        );
    }

    #[test]
    fn transformed_bounds_contain_the_rotated_corners() {
        use gpui::{Bounds, point, px, size};
        let bounds = Bounds::new(point(px(90.), px(40.)), size(px(20.), px(20.))).scale(1.);
        let unit = gpui::TransformationMatrix::unit().loof_bounds(bounds);
        assert_eq!(unit, bounds);
        let value = |v: gpui::ScaledPixels| f64::from(v) as f32;
        let turned = item_transform((100., 50.), 1., 45.).loof_bounds(bounds);
        let half_diagonal = 10. * 2f32.sqrt();
        assert!((value(turned.origin.x) - (100. - half_diagonal)).abs() < 1e-3);
        assert!((value(turned.size.width) - 2. * half_diagonal).abs() < 1e-3);
        let doubled = item_transform((100., 50.), 2., 0.).loof_bounds(bounds);
        assert!((value(doubled.size.height) - 40.).abs() < 1e-3);
    }
    #[test]
    fn silhouette_blurs_the_icon_alpha_with_the_css_shadow() {
        let (width, height) = (64, 64);
        let rgba: Vec<u8> = (0..width * height)
            .flat_map(|_| [200, 10, 10, 255])
            .collect();
        let (pixels, side, margin) = silhouette(&rgba, width, height, 32.).unwrap();
        // σ = 14 / 2 × 2 = 14 px at density 2, 3σ margin = 42 px, that is 21 logical.
        assert_eq!(side, 64 + 2 * 42);
        assert_eq!(margin, 21.);
        let alpha = |x: u32, y: u32| pixels[((y * side + x) * 4 + 3) as usize];
        let center = alpha(side / 2, side / 2);
        // 64 px square, σ = 14: coverage erf(32 / (14√2))² ≈ 0.955 at the center.
        assert!(
            (118..=126).contains(&center),
            "0.5 × 0.955 at the center: {center}"
        );
        assert_eq!(alpha(0, 0), 0);
        assert!(
            alpha(42, side / 2) > 50 && alpha(42, side / 2) < 80,
            "edge at half height"
        );
        assert!(pixels.chunks(4).all(|p| p[..3] == [0, 0, 0]));
        assert!(silhouette(&rgba, 0, 0, 32.).is_none());
    }

    #[test]
    fn resample_averages_premultiplied_areas_without_dark_edges() {
        // 4×4: left half opaque red, right half transparent black.
        let mut rgba = Vec::new();
        for _ in 0..4 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 0, 0, 0]
                });
            }
        }
        // The transparent half carries the red of its neighbour, still transparent.
        assert_eq!(
            resample(&rgba, 4, 4, 2).unwrap(),
            [255, 0, 0, 255, 255, 0, 0, 0].repeat(2)
        );
        // 4 → 1: the color stays pure red despite the transparent black, average alpha 50%.
        assert_eq!(resample(&rgba, 4, 4, 1).unwrap(), [255, 0, 0, 128]);
        assert_eq!(resample(&rgba, 4, 4, 0), None);
        assert_eq!(resample(&rgba[..8], 4, 4, 2), None);
    }

    #[test]
    fn the_core_hears_of_the_icons_only_when_they_change() {
        use loof_ipc::dock::{IconRect, WindowIcons, method};
        let (commands, received) = std::sync::mpsc::channel();
        let mut told = None;
        let icon = |left| WindowIcons {
            windows: vec![7, 8],
            icon: IconRect {
                left,
                top: 1380,
                right: left + 48,
                bottom: 1428,
            },
        };
        publish_icons(vec![icon(100)], &mut told, &commands);
        publish_icons(vec![icon(100)], &mut told, &commands);
        let first = sent(&received);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].0, method::ICONS);
        assert_eq!(
            first[0].1,
            serde_json::json!({ "icons": [{ "windows": [7, 8],
                "icon": { "left": 100, "top": 1380, "right": 148, "bottom": 1428 } }] })
        );
        // The icon moved: told again; then nothing shown any more.
        publish_icons(vec![icon(160)], &mut told, &commands);
        publish_icons(Vec::new(), &mut told, &commands);
        assert_eq!(sent(&received).len(), 2);
        // Bounds in a surface's window, logical pixels, to the screen in physical ones.
        let rect = icon_in_window(
            gpui::Bounds::new(gpui::point(px(10.), px(4.)), gpui::size(px(32.), px(32.))),
            gpui::point(px(100.), px(700.)),
            1.5,
        );
        assert_eq!(
            rect,
            IconRect {
                left: 165,
                top: 1056,
                right: 213,
                bottom: 1104
            }
        );
    }

    #[test]
    fn a_click_from_an_icon_sends_the_icon_with_its_window_commands() {
        use loof_ipc::dock::{IconRect, method};
        use serde_json::json;
        let icon = icon_on_screen((100., 700.), (148., 748.), 1.5);
        assert_eq!(
            icon,
            IconRect {
                left: 150,
                top: 1050,
                right: 222,
                bottom: 1122
            }
        );
        let commands = vec![
            (method::FOCUS, json!({ "id": 7 })),
            (method::MINIMIZE, json!({ "id": 8 })),
            (method::LAUNCH, json!({ "app_key": "app" })),
        ];
        let sent = from_icon(commands.clone(), Some(icon));
        let at = json!({ "left": 150, "top": 1050, "right": 222, "bottom": 1122 });
        assert_eq!(sent[0].1, json!({ "id": 7, "icon": at }));
        assert_eq!(sent[1].1, json!({ "id": 8, "icon": at }));
        // A launch has no window to fly.
        assert_eq!(sent[2].1, json!({ "app_key": "app" }));
        // Without an icon (before the first paint), the commands are unchanged.
        assert_eq!(from_icon(commands.clone(), None), commands);
    }

    #[test]
    fn a_click_launches_focuses_or_minimizes_every_window_like_the_taskbar() {
        use loof_ipc::dock::method;
        use serde_json::json;
        let running = Entry {
            contrast: Default::default(),
            key: "app".into(),
            label: "App".into(),
            icon: None,
            windows: vec![7, 8, 9],
            focused: None,
            minimized: Vec::new(),
            pinned: true,
            items: Vec::new(),
            kind: EntryKind::Application,
        };
        let focus_all = |last: i64| {
            [7, 8, 9]
                .into_iter()
                .filter(|&id| id != last)
                .chain([last])
                .map(|id| (method::FOCUS, json!({ "id": id })))
                .collect::<Vec<_>>()
        };
        // In the background: all come back, the first one last.
        assert_eq!(click_commands(&running), focus_all(7));
        // In the foreground, another minimized: all come back, the focused one last.
        let partly = Entry {
            focused: Some(8),
            minimized: vec![9],
            ..running.clone()
        };
        assert_eq!(click_commands(&partly), focus_all(8));
        // In the foreground, none minimized: all are minimized.
        let foreground = Entry {
            focused: Some(8),
            ..running.clone()
        };
        assert_eq!(
            click_commands(&foreground),
            [7, 8, 9]
                .map(|id| (method::MINIMIZE, json!({ "id": id })))
                .to_vec()
        );
        // All minimized: all come back.
        let hidden = Entry {
            minimized: vec![7, 8, 9],
            ..running.clone()
        };
        assert_eq!(click_commands(&hidden), focus_all(7));
        let idle = Entry {
            windows: Vec::new(),
            ..running
        };
        assert_eq!(
            click_commands(&idle),
            [(method::LAUNCH, json!({ "app_key": "app" }))]
        );
    }

    #[test]
    fn context_menu_lists_jumplist_tasks_then_item_actions() {
        use crate::popup::MenuEntry;
        let entry = Entry {
            contrast: Default::default(),
            key: "app".into(),
            label: "App".into(),
            icon: None,
            windows: vec![7, 8],
            focused: None,
            minimized: Vec::new(),
            pinned: true,
            items: Vec::new(),
            kind: EntryKind::Application,
        };
        fn labels(entries: &[MenuEntry]) -> Vec<&str> {
            entries
                .iter()
                .map(|entry| match entry {
                    MenuEntry::Action { label, .. } => label.as_str(),
                    MenuEntry::Separator => "—",
                    MenuEntry::Note(text) => text.as_str(),
                    MenuEntry::Submenu { label, .. } => label.as_str(),
                    MenuEntry::Tiles(tiles) => tiles.title.as_str(),
                })
                .collect()
        }
        let jumplist = serde_json::json!({ "tasks": [
            { "label": "New tab", "action_id": "a1" },
            { "separator": true },
            { "label": "No target" }
        ] });
        let pinning = MenuContext {
            allow_pin: true,
            ..MenuContext::default()
        };
        let entries = menu_entries(&entry, Some(&jumplist), &pinning);
        assert_eq!(
            labels(&entries),
            [
                "New tab",
                "—",
                "—",
                "New instance",
                "Unpin from dock",
                "Close all windows"
            ]
        );
        let MenuEntry::Action { commands, .. } = &entries[5] else {
            panic!()
        };
        assert_eq!(commands.len(), 2);
        let idle = Entry {
            windows: Vec::new(),
            pinned: false,
            ..entry
        };
        assert_eq!(
            labels(&menu_entries(&idle, None, &pinning)),
            ["Pin to dock"]
        );
    }

    /// The Dock with Dock app response on, telling attention with `animation`.
    fn attentive_dock(animation: loof_style::AttentionAnimation) -> Dock {
        let mut dock = test_dock();
        dock.app_response = Some(dock_theme::AppResponse {
            attention: animation,
            ..dock_theme::AppResponse::default()
        });
        dock
    }

    /// An instant `ms` milliseconds ago.
    fn ago(ms: u64) -> Instant {
        Instant::now() - std::time::Duration::from_millis(ms)
    }

    #[test]
    fn only_an_app_shown_by_this_dock_tells_attention() {
        use loof_style::AttentionAnimation;
        let mut dock = test_dock();
        dock.sync(vec![entry("a", false, 1)]);
        dock.set_attention(vec!["elsewhere".into()]);
        assert!(!dock.attention_shown());
        dock.set_attention(vec!["elsewhere".into(), "a".into()]);
        // Without the Effect Dock app response, nothing tells attention.
        assert!(!dock.attention_shown());
        dock.app_response = Some(dock_theme::AppResponse::default());
        assert!(dock.attention_shown());
        // Its Attention set to none: the icon does not tell it.
        dock.app_response = Some(dock_theme::AppResponse {
            attention: AttentionAnimation::None,
            ..dock_theme::AppResponse::default()
        });
        assert!(!dock.attention_shown());
        assert!(
            dock.attention_pose(&dock.apps[0].entry, Instant::now())
                .at_rest()
        );
        dock.app_response = Some(dock_theme::AppResponse::default());
        dock.set_attention(Vec::new());
        assert!(!dock.attention_shown());
    }

    /// An icon tells attention from the moment its application asked, and keeps its own clock while
    /// the others come and go.
    #[test]
    fn each_icon_tells_attention_from_the_moment_its_application_asked() {
        let mut dock = attentive_dock(loof_style::AttentionAnimation::Glow);
        dock.sync(vec![entry("a", false, 1), entry("b", false, 1)]);
        dock.set_attention(vec!["a".into()]);
        let first = dock.attention["a"];
        assert!(dock.attention_since(&dock.apps[1].entry).is_none());
        // `b` asks later: `a` keeps its own start, `b` has one of its own.
        std::thread::sleep(std::time::Duration::from_millis(5));
        dock.set_attention(vec!["a".into(), "b".into()]);
        assert_eq!(
            dock.attention["a"], first,
            "the clock of a does not restart"
        );
        assert!(dock.attention["b"] > first);
        // `a` stops asking and asks again: its clock starts over.
        dock.set_attention(vec!["b".into()]);
        assert!(!dock.attends(&dock.apps[0].entry));
        std::thread::sleep(std::time::Duration::from_millis(5));
        dock.set_attention(vec!["a".into(), "b".into()]);
        assert!(dock.attention["a"] > first);
    }

    #[test]
    fn a_glow_pulses_from_rest_to_full_and_back_as_the_former_attention_effect_did() {
        use loof_style::AttentionAnimation;
        let mut dock = attentive_dock(AttentionAnimation::Glow);
        dock.sync(vec![entry("a", false, 1)]);
        dock.attention = HashMap::from([("a".to_owned(), ago(550))]);
        let at = |dock: &Dock, ms: u64| {
            let now = dock.attention["a"] + std::time::Duration::from_millis(ms);
            dock.attention_pose(&dock.apps[0].entry, now).glow
        };
        assert!(at(&dock, 0).abs() < 1e-6);
        assert!((at(&dock, 550) - 1.).abs() < 1e-5);
        assert!(at(&dock, 1_100).abs() < 1e-4);
        // The halo is the silhouette of the icon in the colour of the call, with the alpha of its
        // shadow reinforced.
        let color = loof_style::Rgba::new(
            0xda as f32 / 255.,
            0xb9 as f32 / 255.,
            0xdf as f32 / 255.,
            1.,
        );
        assert_eq!(
            glow_pixels(&[0, 0, 0, 40, 0, 0, 0, 200], color),
            [0xda, 0xb9, 0xdf, 120, 0xda, 0xb9, 0xdf, 255]
        );
    }

    /// The pose follows the animation chosen: a hop lifts the icon, a shake slides it, a dot blinks, and a
    /// group tile does as an icon does.
    #[test]
    fn the_icon_tells_attention_with_the_animation_the_effect_chooses() {
        use loof_style::AttentionAnimation::{Bounce, Dot, Glow, Wiggle};
        let pose = |animation, ms: u64| {
            let mut dock = attentive_dock(animation);
            dock.sync(vec![entry("a", false, 1)]);
            dock.attention = HashMap::from([("a".to_owned(), ago(0))]);
            let now = dock.attention["a"] + std::time::Duration::from_millis(ms);
            dock.attention_pose(&dock.apps[0].entry, now)
        };
        assert!(pose(Bounce, 160).pose.lift > 5.);
        assert_eq!(pose(Bounce, 160).glow, 0.);
        assert!(pose(Wiggle, 40).pose.slide.abs() > 0.5);
        assert!(pose(Dot, 550).dot > 0.9 && pose(Dot, 550).glow == 0.);
        assert!(pose(Glow, 550).glow > 0.99 && pose(Glow, 550).pose.at_rest());
        // A group tile tells the attention of an application it holds, the same way.
        let mut dock = attentive_dock(Bounce);
        dock.sync(vec![group_entry(
            "1",
            vec![entry("a", true, 1), entry("b", true, 0)],
        )]);
        dock.attention = HashMap::from([("b".to_owned(), ago(0))]);
        let now = dock.attention["b"] + std::time::Duration::from_millis(160);
        assert!(dock.attention_pose(&dock.apps[0].entry, now).pose.lift > 5.);
    }

    /// With Windows animations off attention is still told, by a steady mark: nothing moves, nothing
    /// is asked of the clock.
    #[test]
    fn with_animations_off_attention_is_a_steady_mark_and_asks_for_no_frame() {
        use loof_style::AttentionAnimation::{Bounce, Dot, Glow, Ring};
        for (animation, expected_glow, expected_dot) in [
            (Glow, loof_style::motion::ATTENTION_STILL_GLOW, 0.),
            (Bounce, loof_style::motion::ATTENTION_STILL_GLOW, 0.),
            (Ring, loof_style::motion::ATTENTION_STILL_GLOW, 0.),
            (Dot, 0., 1.),
        ] {
            let mut dock = attentive_dock(animation);
            dock.reduced_motion = true;
            dock.sync(vec![entry("a", false, 1)]);
            dock.attention = HashMap::from([("a".to_owned(), ago(300))]);
            assert!(dock.attention_shown(), "{animation:?}: it is told");
            let early = dock.attention_pose(&dock.apps[0].entry, ago(0));
            let late = dock.attention_pose(
                &dock.apps[0].entry,
                Instant::now() + std::time::Duration::from_millis(700),
            );
            assert_eq!(early, late, "{animation:?}: nothing moves");
            assert_eq!((early.glow, early.dot), (expected_glow, expected_dot));
            assert!(early.pose.at_rest());
            assert_eq!(
                dock.attention_clock(Instant::now()),
                AttentionClock::Still,
                "{animation:?}: no frame is asked"
            );
        }
        // The halo is what the silhouettes of the icons are blurred for, but for the dot.
        let glowing = |animation, reduced| {
            dock_theme::AppResponse {
                attention: animation,
                ..dock_theme::AppResponse::default()
            }
            .glow(6., reduced)
            .is_some()
        };
        assert!(glowing(Glow, false) && glowing(Glow, true));
        assert!(!glowing(Bounce, false) && glowing(Bounce, true));
        assert!(!glowing(Dot, false) && !glowing(Dot, true));
        assert!(!glowing(loof_style::AttentionAnimation::None, true));
    }

    /// The Dock is drawn for attention only when something changes: a beat at 60 frames a second,
    /// then one wake-up for the whole rest, a breath at 30, nothing for a steady mark or an Effect
    /// that is off; the soonest icon decides.
    #[test]
    fn the_clock_of_attention_wakes_the_dock_for_a_beat_and_sleeps_through_the_rest() {
        use loof_style::AttentionAnimation::{Bounce, Glow, None as Nothing};
        let clock = |animation, started: &[(&str, u64)]| {
            let mut dock = attentive_dock(animation);
            dock.sync(vec![entry("a", false, 1), entry("b", false, 1)]);
            dock.attention = started
                .iter()
                .map(|(key, ms)| ((*key).to_owned(), ago(*ms)))
                .collect();
            dock.attention_clock(Instant::now())
        };
        // A hop is under way: frames. At rest for the rest of the cycle: one wake-up, for the next hop.
        assert_eq!(clock(Bounce, &[("a", 100)]), AttentionClock::Beat);
        match clock(Bounce, &[("a", 700)]) {
            AttentionClock::Wake(left) => {
                assert!(left > std::time::Duration::from_millis(300), "{left:?}");
                assert!(left <= std::time::Duration::from_millis(400), "{left:?}");
            }
            other => panic!("{other:?}"),
        }
        // Two icons: the one that hops decides, else the one that rests the least.
        assert_eq!(
            clock(Bounce, &[("a", 700), ("b", 100)]),
            AttentionClock::Beat
        );
        match clock(Bounce, &[("a", 700), ("b", 900)]) {
            AttentionClock::Wake(left) => {
                assert!(left <= std::time::Duration::from_millis(200), "{left:?}");
            }
            other => panic!("{other:?}"),
        }
        // A breath never pauses; no icon asks, or none to tell it: nothing.
        assert_eq!(clock(Glow, &[("a", 700)]), AttentionClock::Breath);
        assert_eq!(clock(Glow, &[]), AttentionClock::Still);
        assert_eq!(clock(Nothing, &[("a", 100)]), AttentionClock::Still);
        let mut off = test_dock();
        off.sync(vec![entry("a", false, 1)]);
        off.attention = HashMap::from([("a".to_owned(), ago(100))]);
        assert_eq!(off.attention_clock(Instant::now()), AttentionClock::Still);
        // The soonest of two clocks: a beat, a breath, the nearest wake-up, nothing.
        let wake = |ms| AttentionClock::Wake(std::time::Duration::from_millis(ms));
        assert_eq!(wake(30).soonest(wake(10)), wake(10));
        assert_eq!(AttentionClock::Still.soonest(wake(30)), wake(30));
        assert_eq!(
            wake(30).soonest(AttentionClock::Breath),
            AttentionClock::Breath
        );
        assert_eq!(
            AttentionClock::Breath.soonest(AttentionClock::Beat),
            AttentionClock::Beat
        );
        assert_eq!(
            AttentionClock::Still.soonest(AttentionClock::Still),
            AttentionClock::Still
        );
    }

    #[test]
    fn icon_urls_resolve_only_inside_the_cache() {
        let icons = Path::new("C:/cache/icons");
        assert_eq!(
            icon_file(icons, "https://loof.icons/abc-12_x.png"),
            Some(icons.join("abc-12_x.png"))
        );
        for url in [
            "https://loof.icons/../gloof.toml",
            "https://loof.icons/a/b.png",
            r"https://loof.icons/a\b.png",
            "https://loof.icons/",
            "https://evil/a.png",
            "C:/a.png",
        ] {
            assert_eq!(icon_file(icons, url), None, "{url}");
        }
    }

    /// The Dock reads `dock.modules.applications.icons.*` and `dock.modules.tray.icons.*`,
    /// which follow the Dock's treatment (`dock.app-icons.*`, "Dock › Icon treatment"). A Theme that
    /// sets only the Dock's gives both an active treatment; a module key in the Theme wins over it
    /// (a value set on the module's page), for that module alone.
    #[test]
    fn the_dock_icon_treatment_reaches_its_modules_unless_one_has_its_own() {
        use loof_style::{Declaration, Layer, Origin};
        let registry = loof_registry::Registry;
        let theme = |pairs: &[(&str, &str)]| Layer {
            origin: Origin::Theme,
            declarations: pairs
                .iter()
                .map(|(id, raw)| Declaration {
                    name: registry.param(id).expect("registry id").aliases[0].to_owned(),
                    raw: (*raw).to_owned(),
                })
                .collect(),
        };
        let filter = |pairs: &[(&str, &str)]| {
            let tokens = loof_style::dock::tokens();
            let style = loof_style::resolve(
                tokens,
                &[loof_style::derive::registry_layer(tokens), theme(pairs)],
            );
            assert!(style.issues.is_empty(), "{:#?}", style.issues);
            (
                application_icon_filter(&style, &Theme::from_style(&style)),
                tray_icon_filter(&style, &Theme::from_style(&style)),
            )
        };
        let filter_of = |pairs: &[(&str, &str)]| filter(pairs).0;
        let mut untouched = vec![255, 255, 255, 255];
        filter_of(&[])
            .expect("the adaptive contrast is on by default")
            .apply(&mut untouched);
        assert_eq!(
            untouched,
            vec![255, 255, 255, 255],
            "no treatment by default"
        );
        assert_eq!(
            filter(&[("dock.adaptive-icon-contrast.enabled", "0")]),
            (None, None),
            "no filter at all with both switches of the Dock off"
        );
        let dock = [
            ("dock.app-icons.enabled", "1"),
            ("dock.app-icons.tint", "100"),
            ("dock.app-icons.tint-color", "#ff0000"),
        ];
        let (applications, tray) = filter(&dock);
        let inherited = applications.expect("the Dock's treatment reaches Applications");
        assert_eq!(tray, Some(inherited), "and the Tray, the same");
        let mut red = vec![255, 255, 255, 255];
        inherited.apply(&mut red);
        assert_eq!(
            red,
            vec![255, 0, 0, 255],
            "recolorized with the Dock's tint color"
        );
        // The Tray has its own: it wins over the Dock's, for the Tray alone.
        let mut overridden = dock.to_vec();
        overridden.push(("dock.modules.tray.icons.tint", "0"));
        let (applications, tray) = filter(&overridden);
        assert_eq!(applications, Some(inherited));
        let own = tray.expect("still enabled through the Dock's switch");
        assert_ne!(own, inherited);
    }

    /// The idle opacity is 1 by default, follows the common key and yields to the Dock's own.
    #[test]
    fn the_idle_opacity_of_the_dock_follows_the_common_key_unless_the_theme_overrides_it() {
        use loof_style::{Declaration, Layer, Origin};
        let registry = loof_registry::Registry;
        let read = |pairs: &[(&str, &str)]| {
            let layer = Layer {
                origin: Origin::Theme,
                declarations: pairs
                    .iter()
                    .map(|(id, raw)| Declaration {
                        name: registry.param(id).expect("registry id").aliases[0].to_owned(),
                        raw: (*raw).to_owned(),
                    })
                    .collect(),
            };
            let tokens = loof_style::dock::tokens();
            let style =
                loof_style::resolve(tokens, &[loof_style::derive::registry_layer(tokens), layer]);
            assert!(style.issues.is_empty(), "{:#?}", style.issues);
            Theme::from_style(&style).icon_idle_opacity
        };
        assert_eq!(read(&[]), 1., "the default leaves the icons as they are");
        let common = ("modules.applications.icons.idle-opacity", "0.4");
        assert_eq!(read(&[common]), 0.4, "the common key reaches the Dock");
        assert_eq!(
            read(&[
                common,
                ("dock.modules.applications.icons.idle-opacity", "0.7")
            ]),
            0.7,
            "a Dock key wins over the common one"
        );
    }

    #[test]
    fn a_pinned_application_without_a_window_is_faded_until_launched() {
        let mut dock = test_dock();
        dock.theme.icon_idle_opacity = 0.4;
        let mut folder = entry("docs", true, 0);
        folder.kind = EntryKind::Folder;
        dock.sync(vec![entry("code", true, 0), entry("calc", true, 1), folder]);
        let now = Instant::now();
        assert_eq!(dock.idle_fade(0, now), 0.4);
        assert_eq!(dock.idle_fade(1, now), 1., "it has a window");
        assert_eq!(dock.idle_fade(2, now), 1., "a folder never runs");
        dock.over_item = Some(0);
        assert_eq!(dock.idle_fade(0, now), 0.4, "the pointer keeps the fade");
        dock.over_item = None;
        dock.lit.light("code", now);
        assert_eq!(dock.idle_fade(0, now), 1., "a launch lights it up");
        // Its window shows: the launch is forgotten, and the application is open.
        dock.sync(vec![entry("code", true, 1), entry("calc", true, 1)]);
        assert!(dock.lit.is_empty());
        dock.sync(vec![entry("code", true, 0), entry("calc", true, 1)]);
        assert_eq!(dock.idle_fade(0, now), 0.4, "closed again, it fades again");
        dock.theme.icon_idle_opacity = 1.;
        assert_eq!(dock.idle_fade(0, now), 1., "the default changes nothing");
    }

    /// A group tile holding `items`; its windows gather those of its applications.
    pub(super) fn group_entry(id: &str, items: Vec<Entry>) -> Entry {
        Entry {
            contrast: Default::default(),
            key: format!("group:{id}"),
            label: format!("Group {id}"),
            icon: None,
            windows: items.iter().flat_map(|item| item.windows.clone()).collect(),
            focused: items.iter().find_map(|item| item.focused),
            minimized: Vec::new(),
            pinned: true,
            items,
            kind: EntryKind::Application,
        }
    }

    fn action_labels(entries: &[crate::popup::MenuEntry]) -> Vec<&str> {
        entries
            .iter()
            .filter_map(|entry| match entry {
                crate::popup::MenuEntry::Action { label, .. } => Some(label.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_group_is_a_pinned_item_for_show_and_a_running_one_while_an_application_runs() {
        let keys = |dock: &Dock| {
            dock.apps
                .iter()
                .map(|app| app.entry.key.clone())
                .collect::<Vec<_>>()
        };
        let idle = group_entry("1", vec![entry("a", true, 0), entry("b", true, 0)]);
        let busy = group_entry("2", vec![entry("c", true, 0), entry("d", true, 2)]);
        let state = vec![idle, busy, entry("e", false, 1), entry("f", true, 0)];
        let mut dock = test_dock();
        dock.configure(&showing("all"), true);
        dock.sync(state.clone());
        assert_eq!(keys(&dock), ["group:1", "group:2", "f", "e"]);
        dock.configure(&showing("pinned"), true);
        assert_eq!(keys(&dock), ["group:1", "group:2", "f"]);
        dock.configure(&showing("running"), true);
        assert_eq!(
            keys(&dock),
            ["group:2", "e"],
            "a group is listed while one of its applications has a window"
        );
        // The group set aside comes back with the option, children included.
        dock.configure(&showing("all"), true);
        assert_eq!(dock.apps[0].entry.items.len(), 2);
    }

    #[test]
    fn a_group_tile_builds_one_image_slot_per_icon_it_shows() {
        let items: Vec<Entry> = ["a", "b", "c", "d", "e"]
            .into_iter()
            .map(|key| entry(key, true, 0))
            .collect();
        let mut dock = test_dock();
        dock.sync(vec![group_entry("1", items), entry("x", false, 1)]);
        // No icon is cached in this test: four slots, none with an image, none for a plain app.
        assert_eq!(dock.apps[0].tile.len(), crate::dock_group::TILE_MAX);
        assert!(dock.apps[0].tile.iter().all(Option::is_none));
        assert!(dock.apps[1].tile.is_empty());
    }

    #[test]
    fn an_application_of_a_group_asks_for_the_attention_of_its_tile() {
        let mut dock = test_dock();
        dock.sync(vec![
            group_entry("1", vec![entry("a", true, 1), entry("b", true, 0)]),
            entry("c", false, 1),
        ]);
        dock.app_response = Some(dock_theme::AppResponse::default());
        dock.set_attention(vec!["b".into()]);
        assert!(dock.attends(&dock.apps[0].entry));
        assert!(!dock.attends(&dock.apps[1].entry));
        assert!(dock.attention_shown());
        dock.set_attention(vec!["c".into()]);
        assert!(!dock.attends(&dock.apps[0].entry));
        assert!(dock.attends(&dock.apps[1].entry));
    }

    #[test]
    fn clicking_an_application_of_a_group_acts_like_clicking_a_dock_item() {
        use loof_ipc::dock::method;
        let idle = entry("a", true, 0);
        assert_eq!(
            click_commands(&idle),
            [(method::LAUNCH, serde_json::json!({ "app_key": "a" }))]
        );
        let running = Entry {
            focused: Some(0),
            ..entry("b", true, 1)
        };
        assert_eq!(
            click_commands(&running),
            [(method::MINIMIZE, serde_json::json!({ "id": 0 }))]
        );
    }

    #[test]
    fn the_menu_of_an_application_inside_a_group_moves_it_out_or_unpins_it() {
        let inside = MenuContext {
            allow_pin: true,
            in_group: true,
            groups: vec![crate::dock_group::GroupChoice {
                key: "group:1".into(),
                label: "Work".into(),
            }],
            manage: None,
            icon: None,
        };
        let entries = menu_entries(&entry("a", true, 2), None, &inside);
        assert_eq!(
            action_labels(&entries),
            [
                "New instance",
                "Move out of group",
                "Unpin from dock",
                "Close all windows"
            ],
            "no \"Add to\" inside a group"
        );
        let crate::popup::MenuEntry::Action { commands, .. } = &entries[1] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[("dock.ungroup", serde_json::json!({ "app_key": "a" }))]
        );
        let crate::popup::MenuEntry::Action { commands, .. } = &entries[2] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[(
                "dock.pin",
                serde_json::json!({ "app_key": "a", "pinned": false })
            )]
        );
    }

    #[test]
    fn a_plain_item_offers_to_join_each_group() {
        let groups = vec![
            crate::dock_group::GroupChoice {
                key: "group:1".into(),
                label: "Work".into(),
            },
            crate::dock_group::GroupChoice {
                key: "group:2".into(),
                label: "Games".into(),
            },
        ];
        let plain = MenuContext {
            allow_pin: true,
            in_group: false,
            groups: groups.clone(),
            manage: None,
            icon: None,
        };
        let entries = menu_entries(&entry("a", false, 1), None, &plain);
        assert_eq!(
            action_labels(&entries),
            ["Add to Work", "Add to Games", "Pin to dock", "Close"]
        );
        let crate::popup::MenuEntry::Action { commands, .. } = &entries[0] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[(
                "dock.group",
                serde_json::json!({ "app_key": "a", "onto": "group:1" })
            )]
        );
        // A running-only list offers no pinning, hence no grouping (it pins).
        let running_only = MenuContext {
            allow_pin: false,
            in_group: false,
            groups,
            manage: None,
            icon: None,
        };
        assert_eq!(
            action_labels(&menu_entries(&entry("a", false, 1), None, &running_only)),
            ["Close"]
        );
        // No group yet: nothing to add to.
        assert_eq!(
            action_labels(&menu_entries(
                &entry("a", false, 1),
                None,
                &MenuContext {
                    allow_pin: true,
                    ..MenuContext::default()
                }
            )),
            ["Pin to dock", "Close"]
        );
    }

    #[test]
    fn the_groups_a_plain_item_can_join_include_those_show_hides() {
        let mut dock = test_dock();
        dock.configure(&showing("running"), true);
        dock.sync(vec![
            group_entry("1", vec![entry("a", true, 0)]),
            group_entry("2", vec![entry("b", true, 1)]),
            entry("c", false, 1),
        ]);
        let keys: Vec<String> = dock
            .group_choices()
            .into_iter()
            .map(|choice| choice.key)
            .collect();
        assert_eq!(
            keys,
            ["group:1", "group:2"],
            "the idle group is not listed but exists"
        );
        let mut dock = test_dock();
        dock.sync(vec![
            group_entry("7", vec![entry("a", true, 0)]),
            entry("c", false, 1),
        ]);
        let labels: Vec<String> = dock
            .group_choices()
            .into_iter()
            .map(|choice| choice.label)
            .collect();
        assert_eq!(labels, ["Group 7"]);
    }

    #[test]
    fn a_group_tile_stays_in_the_pinned_block_when_dragged() {
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.applications.separator = true;
        // [group, b | c, d]: the group is dragged past the separator.
        dock.sync(vec![
            group_entry("1", vec![entry("a", true, 0)]),
            entry("b", true, 0),
            entry("c", false, 1),
            entry("d", false, 1),
        ]);
        let centers = dock.centers();
        let far = centers[3] + 10.;
        let (current, block) = dock.grouped_slot(0, far).expect("two blocks");
        assert!(block, "still the pinned block");
        assert_eq!(current, 1, "after b, the last place of the block");
        // An application pinned alone crosses the separator and unpins.
        let (_, block) = dock.grouped_slot(1, far).expect("two blocks");
        assert!(!block);
    }

    // ── Grouping gesture ──

    fn after(start: Instant, ms: u64) -> Instant {
        start + std::time::Duration::from_millis(ms)
    }

    /// A Dock whose commands can be read back.
    pub(super) fn dock_with_commands() -> (Dock, std::sync::mpsc::Receiver<Command>) {
        let (commands, receiver) = std::sync::mpsc::channel();
        let dock = Dock::new(
            loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
            PathBuf::from("."),
            commands,
            false,
            Options::default(),
        );
        (dock, receiver)
    }

    /// Item `from` is being dragged, its centre exactly over the rest centre of item `over`.
    fn drag_over(dock: &mut Dock, from: usize, over: usize) {
        let centers = dock.centers();
        let mut drag = Drag::new(from, 0.);
        drag.target_dx = centers[over] - centers[from];
        dock.drag = Some(drag);
    }

    fn four_apps(dock: &mut Dock) {
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", true, 0),
            entry("d", true, 0),
        ]);
    }

    fn keys_of(dock: &Dock) -> Vec<&str> {
        dock.apps.iter().map(|app| app.entry.key.as_str()).collect()
    }

    #[test]
    fn a_dragged_icon_is_over_the_centre_of_an_item_only_in_its_middle() {
        let centers = [0., 48., 96., 144.];
        assert_eq!(centre_hit(&centers, 0, 96., 10.), Some(2));
        assert_eq!(centre_hit(&centers, 0, 106., 10.), Some(2));
        assert_eq!(centre_hit(&centers, 0, 107., 10.), None);
        // Halfway between two items: over neither, this is reordering.
        assert_eq!(centre_hit(&centers, 0, 72., 10.), None);
        // Never over itself.
        assert_eq!(centre_hit(&centers, 0, 0., 10.), None);
        // Where two zones overlap, the nearest centre wins.
        assert_eq!(centre_hit(&centers, 0, 70., 30.), Some(1));
    }

    #[test]
    fn the_dwell_arms_the_group_intent_only_after_the_delay() {
        let start = Instant::now();
        let mut intent = GroupIntent::default();
        assert_eq!(intent.armed(), None);
        intent.update(Some(2), start, 350.);
        assert_eq!(
            intent,
            GroupIntent::Hovering {
                target: 2,
                since: start
            }
        );
        intent.update(Some(2), after(start, 349), 350.);
        assert_eq!(intent.armed(), None, "not before the delay");
        intent.update(Some(2), after(start, 350), 350.);
        assert_eq!(intent.armed(), Some(2));
        intent.update(Some(2), after(start, 2_000), 350.);
        assert_eq!(intent.armed(), Some(2), "armed while it rests there");
    }

    #[test]
    fn moving_away_disarms_and_another_item_restarts_the_dwell() {
        let start = Instant::now();
        let mut intent = GroupIntent::default();
        intent.update(Some(2), start, 350.);
        intent.update(Some(2), after(start, 400), 350.);
        assert_eq!(intent.armed(), Some(2));
        intent.update(None, after(start, 410), 350.);
        assert_eq!(intent, GroupIntent::Idle, "moving away reverses at once");
        // Back over the same item: the dwell starts again.
        intent.update(Some(2), after(start, 420), 350.);
        intent.update(Some(2), after(start, 700), 350.);
        assert_eq!(intent.armed(), None);
        // Over another item before the delay: its own dwell starts from there.
        intent.update(Some(3), after(start, 710), 350.);
        intent.update(Some(3), after(start, 1_000), 350.);
        assert_eq!(intent.armed(), None);
        intent.update(Some(3), after(start, 1_060), 350.);
        assert_eq!(intent.armed(), Some(3));
        // Armed on 3, over 1 now: not armed on 3 any more.
        intent.update(Some(1), after(start, 1_070), 350.);
        assert_eq!(intent.armed(), None);
        // Without a delay the gesture arms at once.
        intent.update(Some(1), after(start, 1_080), 0.);
        assert_eq!(intent.armed(), Some(1));
    }

    #[test]
    fn resting_over_the_centre_of_another_item_puts_the_neighbours_back_at_rest() {
        let mut dock = test_dock();
        four_apps(&mut dock);
        let stride = dock.theme.stride();
        drag_over(&mut dock, 0, 2);
        let start = Instant::now();
        dock.advance(start);
        // Dwelling: « b » makes room for « a », « c » stays under it.
        assert_eq!(dock.group.armed(), None);
        assert_eq!(dock.shifts[1].to, -stride);
        assert_eq!(dock.shifts[2].to, 0.);
        assert_eq!(dock.drag.as_ref().unwrap().current, 1);
        dock.advance(after(start, 340));
        assert_eq!(dock.group.armed(), None, "the dwell is not over");
        assert_eq!(dock.shifts[1].to, -stride);
        // The dwell is over: grouping replaces reordering and everything returns.
        dock.advance(after(start, 400));
        assert_eq!(dock.group.armed(), Some(2));
        let current = dock.drag.as_ref().unwrap().current;
        assert_eq!(current, 0);
        assert!(dock.shifts.iter().all(|shift| shift.to == 0.));
        let (projected, separator) = dock.projection(0, current);
        assert_eq!(projected, dock.centers());
        assert_eq!(separator, dock.place(4, dock.separator_at()).1);
        assert_eq!((dock.merge_target, dock.merge.to), (Some(2), 1.));
    }

    #[test]
    fn moving_away_reverses_the_animation_and_reorders_again() {
        let mut dock = test_dock();
        four_apps(&mut dock);
        drag_over(&mut dock, 0, 2);
        let start = Instant::now();
        dock.advance(start);
        dock.advance(after(start, 400));
        assert_eq!(dock.group.armed(), Some(2));
        // Away, between two items: the animation plays back and the neighbours make room again.
        let centers = dock.centers();
        dock.drag.as_mut().unwrap().target_dx = (centers[2] + centers[3]) / 2. - centers[0];
        dock.advance(after(start, 420));
        assert_eq!(dock.group.armed(), None);
        assert_eq!(dock.merge.to, 0.);
        assert_ne!(dock.drag.as_ref().unwrap().current, 0);
        assert!(dock.shifts.iter().any(|shift| shift.to != 0.));
        // Once played back, the target is forgotten.
        dock.advance(after(start, 420 + 300));
        assert_eq!(dock.merge_target, None);
    }

    #[test]
    fn a_group_is_never_dragged_into_another_item() {
        let mut dock = test_dock();
        dock.sync(vec![
            group_entry("1", vec![entry("a", true, 0), entry("b", true, 0)]),
            entry("c", true, 0),
            entry("d", true, 0),
        ]);
        drag_over(&mut dock, 0, 1);
        let start = Instant::now();
        dock.advance(start);
        dock.advance(after(start, 2_000));
        assert_eq!(dock.group, GroupIntent::Idle);
        assert_eq!(dock.merge_target, None);
    }

    #[test]
    fn an_application_can_be_dragged_onto_a_group_and_onto_a_running_one() {
        let mut dock = test_dock();
        dock.sync(vec![
            entry("c", true, 0),
            group_entry("1", vec![entry("a", true, 0), entry("b", true, 0)]),
            entry("d", false, 1),
            entry("e", false, 1),
        ]);
        let start = Instant::now();
        drag_over(&mut dock, 0, 1);
        dock.advance(start);
        dock.advance(after(start, 400));
        assert_eq!(dock.group.armed(), Some(1), "onto a group");
        // An application that only runs, onto another that only runs.
        dock.drag = None;
        dock.reset_group();
        drag_over(&mut dock, 2, 3);
        dock.advance(start);
        dock.advance(after(start, 400));
        assert_eq!(dock.group.armed(), Some(3));
    }

    #[test]
    fn nothing_groups_in_a_list_that_only_shows_running_applications() {
        let mut dock = test_dock();
        four_apps(&mut dock);
        dock.applications.show = Show::Running;
        drag_over(&mut dock, 0, 2);
        let start = Instant::now();
        dock.advance(start);
        dock.advance(after(start, 2_000));
        assert_eq!(dock.group, GroupIntent::Idle);
    }

    #[test]
    fn the_zone_is_wider_once_armed_so_a_trembling_hand_does_not_disarm() {
        let mut dock = test_dock();
        four_apps(&mut dock);
        let centers = dock.centers();
        let size = dock.theme.size();
        let x = centers[2] + size * 0.4;
        assert_eq!(dock.group_hit(0, x), None, "too far to start");
        dock.group = GroupIntent::Armed { target: 2 };
        assert_eq!(dock.group_hit(0, x), Some(2), "near enough to stay");
        assert_eq!(dock.group_hit(0, centers[2] + size * 0.7), None);
    }

    #[test]
    fn releasing_an_armed_gesture_sends_dock_group_and_no_reorder() {
        let (mut dock, commands) = dock_with_commands();
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", false, 1),
            entry("c", false, 2),
        ]);
        drag_over(&mut dock, 2, 1);
        let start = Instant::now();
        dock.advance(start);
        dock.advance(after(start, 400));
        assert_eq!(dock.group.armed(), Some(1));
        assert!(dock.release(after(start, 400)));
        assert_eq!(dock.drop_group, Some(1));
        assert!(
            dock.drag.is_some(),
            "the gesture plays out before it commits"
        );
        for ms in (416..1_500).step_by(16) {
            dock.advance(after(start, ms));
            if dock.drag.is_none() {
                break;
            }
        }
        assert!(dock.drag.is_none(), "the gesture is over");
        let sent: Vec<_> = commands
            .try_iter()
            .map(|command| (command.method, command.params))
            .collect();
        assert_eq!(
            sent,
            [(
                "dock.group",
                serde_json::json!({ "app_key": "c", "onto": "b" })
            )],
            "one dock.group, no dock.reorder and no dock.pin"
        );
        // The list shows the result at once: « b » and « c » in a group of their own, pinned.
        assert_eq!(keys_of(&dock), ["a", "group:1"]);
        let group = &dock.apps[1].entry;
        assert!(group.pinned);
        let held: Vec<(&str, bool)> = group
            .items
            .iter()
            .map(|item| (item.key.as_str(), item.pinned))
            .collect();
        assert_eq!(held, [("b", true), ("c", true)]);
        assert_eq!(group.windows.len(), 3, "it gathers their windows");
        assert_eq!(dock.apps[1].tile.len(), 2);
        assert_eq!(dock.shifts.len(), 2);
        assert_eq!(
            (dock.group, dock.merge_target, dock.drop_group),
            (GroupIntent::Idle, None, None)
        );
    }

    #[test]
    fn dropping_onto_a_group_joins_it_and_a_reorder_still_reorders() {
        let (mut dock, commands) = dock_with_commands();
        dock.sync(vec![
            group_entry("4", vec![entry("a", true, 0), entry("b", true, 0)]),
            entry("c", true, 0),
            entry("d", true, 0),
        ]);
        let start = Instant::now();
        // « c » rests on the group: it joins it.
        drag_over(&mut dock, 1, 0);
        dock.advance(start);
        dock.advance(after(start, 400));
        assert!(dock.release(after(start, 400)));
        for ms in (416..1_500).step_by(16) {
            dock.advance(after(start, ms));
        }
        assert!(dock.drag.is_none());
        assert_eq!(keys_of(&dock), ["group:4", "d"]);
        let held: Vec<&str> = dock.apps[0]
            .entry
            .items
            .iter()
            .map(|item| item.key.as_str())
            .collect();
        assert_eq!(held, ["a", "b", "c"]);
        let sent: Vec<_> = commands
            .try_iter()
            .map(|command| (command.method, command.params))
            .collect();
        assert_eq!(
            sent,
            [(
                "dock.group",
                serde_json::json!({ "app_key": "c", "onto": "group:4" })
            )]
        );
        // Released past the centre of the group, before any dwell, the drag is an ordinary reorder;
        // released on its centre, the group would stay where it is.
        drag_over(&mut dock, 1, 0);
        if let Some(drag) = &mut dock.drag {
            drag.target_dx -= dock.theme.size() * 0.4;
        }
        dock.advance(start);
        assert!(dock.release(after(start, 100)));
        assert_eq!(dock.drop_group, None);
        for ms in (116..3_000).step_by(16) {
            dock.advance(after(start, ms));
            if dock.drag.is_none() {
                break;
            }
        }
        assert_eq!(keys_of(&dock), ["d", "group:4"]);
        let sent: Vec<_> = commands.try_iter().map(|command| command.method).collect();
        assert_eq!(sent, ["dock.reorder"]);
    }

    #[test]
    fn grouping_works_without_the_animation() {
        let (mut dock, commands) = dock_with_commands();
        // Windows animation effects are off, and the Effect with them.
        dock.reduced_motion = true;
        dock.organic = Organic {
            enabled: false,
            pickup_scale: 1.,
            rise: 0.,
            spring: 1.,
            momentum: 0.,
            tilt: 0.,
            tilt_limit: 0.,
            group_ms: 0.,
            ..Organic::default()
        };
        four_apps(&mut dock);
        drag_over(&mut dock, 0, 1);
        let start = Instant::now();
        dock.advance(start);
        assert_eq!(dock.group.armed(), None, "the dwell still applies");
        dock.advance(after(start, 400));
        assert_eq!(dock.group.armed(), Some(1));
        assert_eq!(
            dock.merge.value(after(start, 400)),
            1.,
            "no transition to wait for"
        );
        assert!(dock.release(after(start, 401)));
        dock.advance(after(start, 402));
        assert!(dock.drag.is_none(), "it commits at the next frame");
        assert_eq!(keys_of(&dock), ["group:1", "c", "d"]);
        let sent: Vec<_> = commands.try_iter().map(|command| command.method).collect();
        assert_eq!(sent, ["dock.group"]);
    }

    #[test]
    fn the_dragged_icon_shrinks_into_the_free_cell_of_the_target() {
        let mut dock = test_dock();
        four_apps(&mut dock);
        drag_over(&mut dock, 0, 2);
        let start = Instant::now();
        dock.advance(start);
        let before = dock.pose.expect("a pose");
        assert!(before.scale > 1., "picked up");
        // Armed and played to the end: a cell-sized icon, on the free cell next to the target's.
        dock.advance(after(start, 400));
        dock.advance(after(start, 400 + 400));
        let pose = dock.pose.expect("a pose");
        let grid = crate::dock_group::TileGrid::new(dock.theme.icon);
        let grow = dock.organic.group_scale;
        assert!(pose.scale < 0.5, "{}", pose.scale);
        assert!((pose.scale - grid.image() * grow / dock.theme.icon).abs() < 0.02);
        let centers = dock.centers();
        let (free, _) = crate::dock_group::free_cell(&dock.apps[2].entry, &grid);
        assert!((pose.dx - (centers[2] - centers[0] + free.0 * grow)).abs() < 0.5);
        assert!((pose.dy - free.1 * grow).abs() < 0.5);
        assert_eq!(pose.tilt_deg, 0.);
    }

    /// A Dock against a side of the screen, whose commands can be read back.
    fn lateral_dock(edge: Edge) -> (Dock, std::sync::mpsc::Receiver<Command>) {
        let (commands, receiver) = std::sync::mpsc::channel();
        let dock = Dock::new(
            loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
            PathBuf::from("."),
            commands,
            false,
            Options {
                edge,
                preview: false,
                ..Options::default()
            },
        );
        (dock, receiver)
    }

    /// The pinned items of a Dock that pins a tentative application, shortcuts and folders: none
    /// of them runs.
    fn pinned_items() -> Vec<Entry> {
        let mut folder = entry("downloads", true, 0);
        folder.kind = EntryKind::Folder;
        vec![
            entry("aumid:velopack.gloof", true, 0),
            entry("affine.exe", true, 0),
            entry("notion.exe", true, 0),
            folder,
        ]
    }

    #[test]
    fn an_item_gives_up_its_place_only_past_its_grouping_zone() {
        // The side Dock measured: icons of 28 px every 44 px, a zone of ±8.4 px.
        let centers = [14., 58., 102., 146.];
        let half = 28. * GROUP_ENTER;
        // Forward from the third item: past the halfway mark (124) the fourth keeps its place…
        assert_eq!(passed_slot(&centers, 2, 125., half), 2);
        assert_eq!(passed_slot(&centers, 2, 146., half), 2);
        assert_eq!(passed_slot(&centers, 2, 154., half), 2);
        // …and gives it up once its whole zone is behind.
        assert_eq!(passed_slot(&centers, 2, 155., half), 3);
        // Backward, symmetrically.
        assert_eq!(passed_slot(&centers, 2, 64., half), 2);
        assert_eq!(passed_slot(&centers, 2, 49., half), 1);
        assert_eq!(passed_slot(&centers, 2, 0., half), 0);
        // Without a zone it is the plain "past the centre" rule.
        assert_eq!(passed_slot(&centers, 0, 59., 0.), 1);
    }

    #[test]
    fn on_a_side_dock_of_small_icons_the_target_waits_for_the_dragged_icon() {
        let mut dock = test_dock();
        dock.options.edge = Edge::Left;
        four_apps(&mut dock);
        let centers = dock.centers();
        let half = dock.theme.size() * GROUP_ENTER;
        let start = Instant::now();
        // Past the halfway mark towards the fourth item, short of its zone: nobody moves.
        let midway = (centers[2] + centers[3]) / 2. + 1.;
        assert!(
            midway < centers[3] - half,
            "the zone starts beyond the halfway mark"
        );
        drag_over(&mut dock, 2, 3);
        if let Some(drag) = &mut dock.drag {
            drag.target_dx = midway - centers[2];
        }
        dock.advance(start);
        assert_eq!(dock.drag.as_ref().map(|drag| drag.current), Some(2));
        assert_eq!(dock.shifts[3].to, 0.);
    }
    #[test]
    fn the_item_under_a_dwelling_icon_stays_put_and_the_items_passed_make_room() {
        assert_eq!(stay_beside(0, 2), 1);
        assert_eq!(stay_beside(3, 1), 2);
        for edge in [Edge::Bottom, Edge::Left] {
            let mut dock = test_dock();
            dock.options.edge = edge;
            four_apps(&mut dock);
            let start = Instant::now();
            // The first icon dwells on the centre of the third: not armed yet.
            drag_over(&mut dock, 0, 2);
            dock.advance(start);
            assert_eq!(dock.group.armed(), None, "{edge:?}: still dwelling");
            assert_eq!(
                dock.drag.as_ref().map(|drag| drag.current),
                Some(1),
                "{edge:?}: lands just before the target"
            );
            let centers = dock.centers();
            for ms in (16..300).step_by(16) {
                dock.advance(after(start, ms));
            }
            let now = after(start, 300);
            assert_eq!(
                dock.shifts[2].value(now),
                0.,
                "{edge:?}: the target stays under the icon"
            );
            assert!(
                (dock.shifts[1].value(now) - (centers[0] - centers[1])).abs() < 1.,
                "{edge:?}: the item passed makes room"
            );
            assert_eq!(dock.shifts[3].value(now), 0., "{edge:?}");
        }
    }

    #[test]
    fn a_side_dock_groups_an_item_dragged_onto_another_and_into_a_group() {
        let sides = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
        let blocks = [GroupPinned::Start, GroupPinned::End, GroupPinned::Ungrouped];
        for (edge, block) in sides.into_iter().flat_map(|e| blocks.map(|b| (e, b))) {
            let (mut dock, commands) = lateral_dock(edge);
            dock.applications.show = Show::Pinned;
            dock.applications.group_pinned = block;
            dock.sync(pinned_items());
            let start = Instant::now();
            // The second item rests on the centre of the third.
            drag_over(&mut dock, 1, 2);
            dock.advance(start);
            assert_eq!(
                dock.group.armed(),
                None,
                "{edge:?}/{block:?}: the dwell is not over"
            );
            dock.advance(after(start, 400));
            assert_eq!(dock.group.armed(), Some(2), "{edge:?}/{block:?}: armed");
            assert!(dock.release(after(start, 400)));
            assert_eq!(dock.drop_group, Some(2), "{edge:?}/{block:?}");
            for ms in (416..2_000).step_by(16) {
                dock.advance(after(start, ms));
                if dock.drag.is_none() {
                    break;
                }
            }
            assert!(
                dock.drag.is_none(),
                "{edge:?}/{block:?}: the gesture is over"
            );
            assert_eq!(
                sent(&commands),
                [(
                    "dock.group",
                    serde_json::json!({
                        "app_key": "affine.exe",
                        "onto": "notion.exe"
                    })
                )],
                "{edge:?}/{block:?}"
            );
            assert_eq!(dock.apps.len(), 3, "{edge:?}/{block:?}");
            // The folder joins the group the core now lists.
            let group = dock
                .apps
                .iter()
                .position(|app| app.entry.is_group())
                .expect("the group");
            let folder = dock.apps.len() - 1;
            assert_ne!(group, folder);
            drag_over(&mut dock, folder, group);
            dock.advance(start);
            dock.advance(after(start, 400));
            assert_eq!(
                dock.group.armed(),
                Some(group),
                "{edge:?}/{block:?}: onto a group"
            );
            assert!(dock.release(after(start, 400)));
            for ms in (416..2_000).step_by(16) {
                dock.advance(after(start, ms));
                if dock.drag.is_none() {
                    break;
                }
            }
            let methods: Vec<_> = sent(&commands).into_iter().map(|c| c.0).collect();
            assert_eq!(methods, ["dock.group"], "{edge:?}/{block:?}");
            assert_eq!(dock.apps.len(), 2, "{edge:?}/{block:?}");
        }
    }

    #[test]
    fn the_group_id_the_core_will_give_is_predicted() {
        let mut dock = test_dock();
        dock.sync(vec![
            group_entry("2", vec![entry("a", true, 0)]),
            group_entry("7", vec![entry("b", true, 0)]),
            entry("c", true, 0),
        ]);
        assert_eq!(dock.next_group_id(), 8);
        dock.sync(vec![entry("c", true, 0)]);
        assert_eq!(dock.next_group_id(), 1);
    }

    // ── Files dragged from the desktop or another window ──

    use crate::dock_drop::Verdict;

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| PathBuf::from(format!("C:\\Users\\alex\\{name}")))
            .collect()
    }

    fn sent(commands: &std::sync::mpsc::Receiver<Command>) -> Vec<(&'static str, Value)> {
        commands
            .try_iter()
            .map(|command| (command.method, command.params))
            .collect()
    }

    /// « a », a group « group:1 », « b » and « c ».
    fn dock_with_a_group() -> (Dock, std::sync::mpsc::Receiver<Command>) {
        let (mut dock, commands) = dock_with_commands();
        dock.sync(vec![
            entry("a", true, 0),
            group_entry("1", vec![entry("x", true, 0), entry("y", true, 0)]),
            entry("b", true, 1),
            entry("c", false, 1),
        ]);
        (dock, commands)
    }

    /// Window abscissa of the centre of item `index`.
    fn centre(dock: &Dock, index: usize) -> f32 {
        dock.window_centers()[index]
    }

    #[test]
    fn dropping_files_in_free_space_pins_them_in_order() {
        let (mut dock, commands) = dock_with_a_group();
        let paths = files(&["one.exe", "two.lnk", "Projects"]);
        let beyond = centre(&dock, 3) + 200.;
        dock.hover_external(&paths, Some(beyond));
        assert_eq!(
            dock.external.as_ref().map(|e| e.verdict),
            Some(Verdict::Pin)
        );
        assert_eq!(dock.group, GroupIntent::Idle);
        assert!(dock.drop_external(Instant::now()));
        assert_eq!(
            sent(&commands),
            [
                (
                    "dock.pin_path",
                    serde_json::json!({ "path": "C:\\Users\\alex\\one.exe" })
                ),
                (
                    "dock.pin_path",
                    serde_json::json!({ "path": "C:\\Users\\alex\\two.lnk" })
                ),
                (
                    "dock.pin_path",
                    serde_json::json!({ "path": "C:\\Users\\alex\\Projects" })
                ),
            ]
        );
        assert!(dock.external.is_none());
        assert!(
            !dock.drop_external(Instant::now()),
            "the release is only theirs once"
        );
    }

    #[test]
    fn the_centre_of_an_application_pins_and_the_centre_of_a_group_joins_it() {
        let (mut dock, commands) = dock_with_a_group();
        let paths = files(&["notes.txt"]);
        dock.hover_external(&paths, Some(centre(&dock, 2)));
        assert_eq!(
            dock.external.as_ref().map(|e| e.verdict),
            Some(Verdict::Pin)
        );
        assert!(dock.drop_external(Instant::now()));
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin_path",
                serde_json::json!({ "path": "C:\\Users\\alex\\notes.txt" })
            )],
            "no group is formed around an application"
        );
        dock.hover_external(&paths, Some(centre(&dock, 1)));
        assert_eq!(
            dock.external.as_ref().map(|e| e.verdict),
            Some(Verdict::Group(1))
        );
        assert_eq!(dock.group.armed(), Some(1), "the container reacts");
        assert!(dock.drop_external(Instant::now()));
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin_path",
                serde_json::json!({ "path": "C:\\Users\\alex\\notes.txt", "onto": "group:1" })
            )]
        );
        assert_eq!(dock.group, GroupIntent::Idle);
    }

    #[test]
    fn the_container_of_a_group_opens_then_plays_back_when_the_files_leave() {
        let (mut dock, commands) = dock_with_a_group();
        let paths = files(&["notes.txt"]);
        let start = Instant::now();
        dock.hover_external(&paths, Some(centre(&dock, 1)));
        assert!(dock.advance(start), "the animation asks for frames");
        assert_eq!(dock.merge_target, Some(1));
        assert!(dock.advance(after(start, 40)));
        assert!(dock.merge.value(after(start, 40)) > 0.);
        dock.advance(after(start, 2_000));
        assert_eq!(dock.merge.value(after(start, 2_000)), 1.);
        dock.leave_external();
        assert!(dock.external.is_none());
        dock.advance(after(start, 2_010));
        assert!(dock.merge.value(after(start, 2_060)) < 1., "it plays back");
        dock.advance(after(start, 4_000));
        assert_eq!(dock.merge_target, None, "and is at rest");
        assert!(!dock.drop_external(Instant::now()), "nothing left to drop");
        assert!(sent(&commands).is_empty());
    }

    #[test]
    fn a_list_that_cannot_pin_refuses_the_drop() {
        let (mut dock, commands) = dock_with_a_group();
        dock.applications.show = Show::Running;
        let paths = files(&["notes.txt"]);
        dock.hover_external(&paths, Some(centre(&dock, 1)));
        assert_eq!(
            dock.external.as_ref().map(|e| e.verdict),
            Some(Verdict::Refuse)
        );
        assert_eq!(dock.group, GroupIntent::Idle, "the group does not react");
        assert!(dock.pin_mark(&dock.theme.clone(), 0.).is_none());
        assert!(dock.drop_external(Instant::now()));
        assert!(sent(&commands).is_empty());
    }

    #[test]
    fn without_the_applications_module_nothing_is_pinned() {
        let (mut dock, commands) = dock_with_a_group();
        dock.listed = false;
        dock.hover_external(&files(&["notes.txt"]), Some(centre(&dock, 0)));
        assert!(dock.drop_external(Instant::now()));
        assert!(sent(&commands).is_empty());
    }

    #[test]
    fn the_pointer_off_the_capsule_or_a_relative_path_refuses() {
        let (mut dock, commands) = dock_with_a_group();
        dock.hover_external(&files(&["notes.txt"]), None);
        assert_eq!(
            dock.external.as_ref().map(|e| e.verdict),
            Some(Verdict::Refuse)
        );
        dock.hover_external(&[PathBuf::from("notes.txt")], Some(centre(&dock, 0)));
        assert_eq!(
            dock.external.as_ref().map(|e| e.verdict),
            Some(Verdict::Refuse)
        );
        assert!(dock.drop_external(Instant::now()));
        assert!(sent(&commands).is_empty());
    }

    #[test]
    fn a_group_that_vanished_under_the_drag_falls_back_to_a_plain_pin() {
        let (mut dock, commands) = dock_with_a_group();
        dock.hover_external(&files(&["notes.txt"]), Some(centre(&dock, 1)));
        assert_eq!(dock.group.armed(), Some(1));
        // The core removed the group before the release.
        dock.sync(vec![entry("a", true, 0), entry("b", true, 1)]);
        assert!(dock.drop_external(Instant::now()));
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin_path",
                serde_json::json!({ "path": "C:\\Users\\alex\\notes.txt" })
            )]
        );
    }

    #[test]
    fn an_internal_drag_ignores_files_and_a_file_drag_keeps_the_dock_out() {
        let (mut dock, _commands) = dock_with_a_group();
        drag_over(&mut dock, 0, 2);
        dock.hover_external(&files(&["notes.txt"]), Some(centre(&dock, 1)));
        assert!(dock.external.is_none());
        dock.drag = None;
        dock.hover_external(&files(&["notes.txt"]), Some(centre(&dock, 1)));
        assert!(
            dock.external.is_some(),
            "the auto-hide reads it as a pointer on the Dock"
        );
    }

    #[test]
    fn the_mark_of_a_pin_stands_after_the_pinned_block() {
        let (mut dock, _commands) = dock_with_a_group();
        let theme = dock.theme.clone();
        assert!(dock.pin_mark(&theme, 0.).is_none(), "nothing is dragged");
        dock.hover_external(&files(&["notes.txt"]), Some(centre(&dock, 3) + 100.));
        assert!(dock.pin_mark(&theme, 0.).is_some());
        dock.hover_external(&files(&["notes.txt"]), Some(centre(&dock, 1)));
        assert!(
            dock.pin_mark(&theme, 0.).is_none(),
            "the group shows its own reaction"
        );
    }

    // ── An icon dragged out of the Flyout of a group, onto the Dock ──

    /// A Dock on `edge` with « a », a group, « b » and « c », whose window sits at (100, 50) on the
    /// screen and whose capsule covers the first 100 px across it.
    fn dock_under_a_flyout_drag(edge: Edge) -> (Dock, std::sync::mpsc::Receiver<Command>) {
        let (mut dock, commands) = lateral_dock(edge);
        dock.sync(vec![
            entry("a", true, 0),
            group_entry("1", vec![entry("x", true, 0), entry("y", true, 0)]),
            entry("b", true, 1),
            entry("c", false, 1),
        ]);
        dock.applications.group_pinned = GroupPinned::Ungrouped;
        dock.width = 1_000.;
        dock.frame = gpui::Bounds::new(
            gpui::point(px(100.), px(50.)),
            gpui::size(px(1_000.), px(1_000.)),
        );
        let capsule = if edge.lateral() {
            gpui::size(px(100.), px(1_000.))
        } else {
            gpui::size(px(1_000.), px(100.))
        };
        *dock.capsule.borrow_mut() = Some(gpui::Bounds::new(gpui::point(px(0.), px(0.)), capsule));
        (dock, commands)
    }

    /// The screen point `along` px along the Dock's window, `across` px into it.
    fn screen_point(dock: &Dock, along: f32, across: f32) -> gpui::Point<gpui::Pixels> {
        let (x, y) = if dock.options.edge.lateral() {
            (across, along)
        } else {
            (along, across)
        };
        dock.frame.origin + gpui::point(px(x), px(y))
    }

    #[test]
    fn a_screen_point_over_the_dock_gives_the_slot_it_would_land_in_on_every_edge() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let (dock, _commands) = dock_under_a_flyout_drag(edge);
            let centers = dock.window_centers();
            let slot = |along: f32| dock.flyout_slot(screen_point(&dock, along, 40.));
            // Before the first item, between two, after the last.
            assert_eq!(slot(centers[0] - 20.), Some(0), "{edge:?}");
            assert_eq!(
                slot((centers[0] + centers[1]) / 2. + 1.),
                Some(1),
                "{edge:?}"
            );
            assert_eq!(
                slot((centers[2] + centers[3]) / 2. - 1.),
                Some(3),
                "{edge:?}"
            );
            assert_eq!(slot(centers[3] + 20.), Some(4), "{edge:?}");
            assert_eq!(slot(centers[3] + 400.), Some(4), "{edge:?}: past the items");
            // Not over the capsule: across it, or outside the window.
            assert_eq!(
                dock.flyout_slot(screen_point(&dock, centers[1], 400.)),
                None,
                "{edge:?}: beyond the capsule"
            );
            assert_eq!(
                dock.flyout_slot(screen_point(&dock, centers[1], -30.)),
                None,
                "{edge:?}: outside the window"
            );
        }
    }

    #[test]
    fn a_drop_between_two_dock_items_names_the_neighbour_and_asks_the_core_for_that_place() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let (dock, _commands) = dock_under_a_flyout_drag(edge);
            let centers = dock.window_centers();
            let between = |before: usize| {
                let along = (centers[before] + centers[before + 1]) / 2.;
                dock.flyout_slot(screen_point(&dock, along, 40.))
                    .and_then(|slot| dock.flyout_place(slot))
            };
            // Between « a » and the group: before the group.
            let place = between(0);
            assert_eq!(
                place,
                Some(crate::dock_group::DropPlace::Before("group:1".into())),
                "{edge:?}"
            );
            assert_eq!(
                crate::dock_group::ungroup_command("x", place.as_ref()),
                (
                    "dock.ungroup",
                    serde_json::json!({ "app_key": "x", "before": "group:1" })
                ),
                "{edge:?}"
            );
            // Between « b » and « c », which is not pinned: after « b ».
            assert_eq!(
                between(2),
                Some(crate::dock_group::DropPlace::After("b".into())),
                "{edge:?}"
            );
        }
    }

    #[test]
    fn the_drop_stays_in_the_pinned_block_and_a_list_that_cannot_pin_offers_none() {
        let (mut dock, _commands) = dock_under_a_flyout_drag(Edge::Bottom);
        dock.applications.group_pinned = GroupPinned::Start;
        let centers = dock.window_centers();
        // Past « c », the unpinned running application: after « b », the last pinned item.
        assert_eq!(
            dock.flyout_slot(screen_point(&dock, centers[3] + 40., 40.)),
            Some(3)
        );
        dock.applications.show = Show::Running;
        assert_eq!(
            dock.flyout_slot(screen_point(&dock, centers[1], 40.)),
            None,
            "a list of running applications pins nothing"
        );
        dock.applications.show = Show::All;
        dock.listed = false;
        assert_eq!(dock.flyout_slot(screen_point(&dock, centers[1], 40.)), None);
    }

    #[test]
    fn the_mark_shows_while_the_icon_is_over_the_dock_and_asks_the_auto_hide_to_wait() {
        for edge in [Edge::Bottom, Edge::Left] {
            let (mut dock, _commands) = dock_under_a_flyout_drag(edge);
            let theme = dock.theme.clone();
            assert!(dock.flyout_mark(&theme, 0.).is_none(), "{edge:?}: no drag");
            dock.flyout_drop = dock.flyout_slot(screen_point(&dock, dock.window_centers()[1], 40.));
            assert!(dock.flyout_mark(&theme, 0.).is_some(), "{edge:?}");
            assert!(
                dock.pin_mark(&theme, 0.).is_none(),
                "{edge:?}: nothing pins"
            );
        }
    }

    // ── Pinned files and folders ──

    pub(super) fn path_entry(key: &str, kind: EntryKind) -> Entry {
        Entry {
            label: key.rsplit('\\').next().unwrap_or(key).to_owned(),
            kind,
            ..entry(key, true, 0)
        }
    }

    pub(super) fn menu_with(manage: Option<&str>, in_group: bool) -> MenuContext {
        MenuContext {
            allow_pin: true,
            in_group,
            groups: Vec::new(),
            manage: manage.map(str::to_owned),
            icon: None,
        }
    }

    pub(super) const ROUTE: &str = "objects/docks/dock/modules";

    fn manage_command() -> (&'static str, serde_json::Value) {
        (
            "system.open_settings",
            serde_json::json!({ "route": ROUTE, "action": "manage-applications" }),
        )
    }

    #[test]
    fn the_kind_of_a_snapshot_entry_is_an_application_unless_it_says_otherwise() {
        assert_eq!(EntryKind::from_wire(None), EntryKind::Application);
        assert_eq!(EntryKind::from_wire(Some("folder")), EntryKind::Folder);
        assert_eq!(EntryKind::from_wire(Some("file")), EntryKind::File);
        assert_eq!(
            EntryKind::from_wire(Some("something-new")),
            EntryKind::Application,
            "an unknown kind behaves as it always did"
        );
    }

    #[test]
    fn only_an_application_runs_a_group_a_file_and_a_folder_stay_pinned_for_good() {
        let app = entry("a", true, 1);
        assert!(app.is_application() && !app.is_permanent());
        let group = group_entry("1", vec![entry("b", true, 0)]);
        assert!(!group.is_application() && group.is_permanent());
        for kind in [EntryKind::File, EntryKind::Folder] {
            let item = path_entry("C:\\Docs", kind);
            assert!(!item.is_application() && item.is_permanent());
        }
    }

    #[test]
    fn only_a_group_and_a_folder_have_a_flyout_to_toggle() {
        let group = group_entry("1", vec![entry("b", true, 0)]);
        assert_eq!(
            group.flyout_owner("dock").as_deref(),
            Some("dock-group:dock:group:1")
        );
        let folder = path_entry("C:\\Docs", EntryKind::Folder);
        assert_eq!(
            folder.flyout_owner("dock").as_deref(),
            Some("dock-folder:dock:C:\\Docs")
        );
        let file = path_entry("C:\\a.txt", EntryKind::File);
        assert_eq!(file.flyout_owner("dock"), None);
        assert_eq!(entry("a", true, 1).flyout_owner("dock"), None);
    }

    #[test]
    fn clicking_a_file_launches_it_whatever_windows_are_named() {
        use loof_ipc::dock::method;
        let file = path_entry("C:\\notes.txt", EntryKind::File);
        assert_eq!(
            click_commands(&file),
            [(
                method::LAUNCH,
                serde_json::json!({ "app_key": "C:\\notes.txt" })
            )]
        );
    }

    #[test]
    fn the_menu_of_a_file_opens_or_unpins_it_and_asks_for_no_jump_list_or_close() {
        let file = path_entry("C:\\notes.txt", EntryKind::File);
        let entries = menu_entries(&file, None, &menu_with(Some(ROUTE), false));
        assert_eq!(
            action_labels(&entries),
            ["Open", "Unpin from dock", MANAGE_APPLICATIONS]
        );
        let crate::popup::MenuEntry::Action { commands, .. } = &entries[0] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[(
                "app.launch",
                serde_json::json!({ "app_key": "C:\\notes.txt" })
            )]
        );
        // Even a stale jump list changes nothing.
        let jumplist = serde_json::json!({ "tasks": [{ "label": "T", "action_id": "x" }] });
        assert_eq!(
            menu_entries(&file, Some(&jumplist), &menu_with(Some(ROUTE), false)),
            entries
        );
    }

    #[test]
    fn the_menu_of_a_folder_opens_it_in_the_explorer_or_unpins_it() {
        let folder = path_entry("C:\\Docs", EntryKind::Folder);
        let entries = menu_entries(&folder, None, &menu_with(Some(ROUTE), false));
        assert_eq!(
            action_labels(&entries),
            ["Open in Explorer", "Unpin from dock", MANAGE_APPLICATIONS]
        );
        let crate::popup::MenuEntry::Action { commands, .. } = &entries[0] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[("app.launch", serde_json::json!({ "app_key": "C:\\Docs" }))]
        );
        let crate::popup::MenuEntry::Action { commands, .. } = &entries[1] else {
            panic!("an action");
        };
        assert_eq!(
            commands,
            &[(
                "dock.pin",
                serde_json::json!({ "app_key": "C:\\Docs", "pinned": false })
            )]
        );
    }

    #[test]
    fn a_file_or_folder_inside_a_group_can_move_out() {
        let file = path_entry("C:\\notes.txt", EntryKind::File);
        let entries = menu_entries(&file, None, &menu_with(None, true));
        assert_eq!(
            action_labels(&entries),
            ["Open", "Move out of group", "Unpin from dock"]
        );
    }

    #[test]
    fn every_menu_of_the_dock_ends_with_manage_applications_after_a_separator() {
        let ends_with_manage = |entries: &[crate::popup::MenuEntry]| {
            let [.., crate::popup::MenuEntry::Separator, last] = entries else {
                return false;
            };
            matches!(last, crate::popup::MenuEntry::Action { label, commands, .. }
                if label == "Manage applications" && commands == &[manage_command()])
        };
        let with = menu_with(Some(ROUTE), false);
        assert!(ends_with_manage(&menu_entries(
            &entry("a", true, 2),
            None,
            &with
        )));
        assert!(ends_with_manage(&menu_entries(
            &entry("a", false, 0),
            None,
            &with
        )));
        for (key, kind) in [
            ("C:\\Docs", EntryKind::Folder),
            ("C:\\notes.txt", EntryKind::File),
        ] {
            assert!(ends_with_manage(&menu_entries(
                &path_entry(key, kind),
                None,
                &with
            )));
        }
        let group = group_entry("1", vec![entry("a", true, 0)]);
        let tile = crate::dock_group::group_menu(&group, Some(ROUTE));
        assert!(ends_with_manage(&tile));
        assert_eq!(
            action_labels(&tile),
            ["Remove group", "Manage applications"]
        );
        // Without a route (a list that shows only running applications), no entry.
        assert!(!ends_with_manage(&menu_entries(
            &entry("a", true, 2),
            None,
            &menu_with(None, false)
        )));
        assert_eq!(
            action_labels(&crate::dock_group::group_menu(&group, None)),
            ["Remove group"]
        );
    }

    #[test]
    fn the_settings_route_of_a_dock_names_its_modules_page() {
        assert_eq!(manage_route("dock").as_deref(), Some(ROUTE));
        assert_eq!(
            manage_route("main-dock_2").as_deref(),
            Some("objects/docks/main-dock_2/modules")
        );
        // Not a surface name: never a route.
        assert_eq!(manage_route("a b"), None);
        assert_eq!(manage_route("x\n"), None);
        let mut dock = test_dock();
        assert_eq!(
            dock.manage_route().as_deref(),
            Some("objects/docks/dock/modules")
        );
        dock.configure(&showing("running"), true);
        assert_eq!(
            dock.manage_route(),
            None,
            "nothing to manage in a running-only list"
        );
    }

    /// The background menu of a Dock: the route sits next to the one of "Manage applications",
    /// from the same surface name, so a name that makes one makes the other.
    #[test]
    fn the_background_menu_of_a_dock_carves_the_dock_of_its_surface() {
        use crate::carve_menu::{Kind, entries, route};
        let dock = test_dock();
        assert_eq!(
            route(Kind::Dock, dock.surface.as_ref()).as_deref(),
            Some("objects/docks/dock/appearance")
        );
        // A name the route alphabet refuses gives neither route.
        for name in ["a b", "x\n"] {
            assert_eq!(route(Kind::Dock, name), None);
            assert_eq!(manage_route(name), None);
        }
        let menu = entries(
            Kind::Dock,
            dock.surface.as_ref(),
            (960, 1040),
            [0, 1000, 1920, 1080],
        );
        let [
            crate::popup::MenuEntry::Action {
                label, commands, ..
            },
            crate::popup::MenuEntry::Action {
                label: add,
                commands: add_commands,
                ..
            },
        ] = menu.as_slice()
        else {
            panic!("two actions");
        };
        // The name the core gave it, as Settings calls it.
        assert_eq!(label, "Customize Dock");
        assert_eq!(commands[0].0, "system.open_settings");
        assert_eq!(commands[0].1["presentation"], "carve");
        // It is not the item menu: no "Manage applications" in it.
        assert!(commands[0].1.get("action").is_none());
        assert_eq!(add, "Add a module");
        assert_eq!(add_commands[0].1["action"], "add-module");
    }

    /// Pick names the modules of a Dock like those of a Bar: their zone and their place in the
    /// declaration of that zone, which also lists the `applications` module and the modules the Dock
    /// does not draw.
    #[test]
    fn pick_names_the_modules_of_a_dock_by_zone_and_declared_index() {
        let config = serde_json::json!({
            "start": [
                { "type": "cpu" },
                { "type": "system_menu", "options": {} },
                { "type": "datetime", "options": {} },
            ],
            "center": [
                { "type": "separator", "options": {} },
                { "type": "applications", "options": {} },
                { "type": "separator", "options": {} },
                { "type": "start", "options": {} },
            ],
            "end": [{ "type": "ram" }, { "type": "datetime", "options": {} }],
        });
        let layout = layout_modules(&config);
        let name = |slot: usize| {
            layout
                .declared
                .instance(layout.app_zone, layout.before.len(), slot)
        };
        // The leading module of the applications capsule: zone 1, declared first.
        assert_eq!(name(0), "1:0");
        // The two after it: declared at 2 and 3, past the applications module at 1.
        assert_eq!(name(1), "1:2");
        assert_eq!(name(2), "1:3");
        // The other zones: the reserved `cpu` and `ram` keep their places, so the Dock's modules
        // are 1 and 2 at the start, 1 at the end.
        assert_eq!(name(SIDE_SLOTS + 1), "0:2");
        assert_eq!(name(SIDE_SLOTS), "0:1");
        assert_eq!(name(3 * SIDE_SLOTS), "2:1");
        // What Pick tells Settings is a slot of the model, so that the module can be found there.
        for slot in [0, 1, 2, SIDE_SLOTS, SIDE_SLOTS + 1, 3 * SIDE_SLOTS] {
            assert!(
                loof_settings_slot(&name(slot)),
                "{} is not a zone:index",
                name(slot)
            );
        }
        // A layout built by hand (no declaration) counts the modules of the zone instead.
        let bare = Declared::default();
        assert_eq!(bare.instance(1, 2, 0), "1:0");
        assert_eq!(bare.instance(1, 2, 3), "1:1");
        assert_eq!(bare.instance(1, 2, 2 * SIDE_SLOTS + 4), "1:4");
    }

    /// The marks on the icons of the applications (the dot, the focus indicator, the counter) are named
    /// by the slot of the `applications` module: its zone, and its place in the declaration of that
    /// zone, like any module.
    #[test]
    fn pick_names_the_marks_of_the_applications_by_the_slot_of_their_module() {
        let config = serde_json::json!({
            "start": [{ "type": "cpu" }],
            "center": [
                { "type": "separator", "options": {} },
                { "type": "applications", "options": {} },
                { "type": "start", "options": {} },
            ],
            "end": [{ "type": "ram" }],
        });
        let layout = layout_modules(&config);
        assert_eq!(
            layout
                .declared
                .applications_instance(layout.app_zone)
                .as_deref(),
            Some("1:1")
        );
        assert!(loof_settings_slot("1:1"));
        // In standby, the module keeps its rank, and so the marks (there are none) their slot.
        let standby = serde_json::json!({
            "end": [{ "type": "applications", "options": { "enabled": false } }],
        });
        let layout = layout_modules(&standby);
        assert_eq!(
            layout
                .declared
                .applications_instance(layout.app_zone)
                .as_deref(),
            Some("2:0")
        );
        // No module, or a layout built by hand: no slot to name.
        assert_eq!(
            layout_modules(&serde_json::json!({})).declared.applications,
            None
        );
        assert_eq!(Declared::default().applications_instance(1), None);
    }

    /// `zone:index` with the zone 0, 1 or 2, the form `loof_settings_model::carve_pick::parse_slot`
    /// reads.
    fn loof_settings_slot(name: &str) -> bool {
        name.split_once(':').is_some_and(|(zone, index)| {
            matches!(zone, "0" | "1" | "2") && index.parse::<usize>().is_ok()
        })
    }

    #[test]
    fn the_wave_holds_still_while_pick_is_on() {
        let mut dock = test_dock();
        dock.sync(vec![entry("a", true, 1), entry("b", true, 0)]);
        dock.width = 1_000.;
        let start = dock.centers()[0];
        dock.over_capsule = true;
        dock.pointer = Some(dock.content_left() + start);
        let swollen = dock.wave_at(start);
        assert!(swollen > 1., "under the pointer the wave lifts the icon");
        crate::pick::apply(loof_ipc::pick::PickEvent::Start { accent: None });
        assert_eq!(dock.wave_at(start), 1., "Pick measures a row at rest");
        assert_eq!(dock.wave_target(0), 1.);
        crate::pick::apply(loof_ipc::pick::PickEvent::End);
        assert_eq!(dock.wave_at(start), swollen, "and gives the wave back");
    }

    #[test]
    fn a_file_and_a_folder_stay_in_the_pinned_block_when_dragged() {
        let mut dock = test_dock();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.applications.separator = true;
        // [file, folder, b | c, d]: each is dragged past the separator.
        dock.sync(vec![
            path_entry("C:\\notes.txt", EntryKind::File),
            path_entry("C:\\Docs", EntryKind::Folder),
            entry("b", true, 0),
            entry("c", false, 1),
            entry("d", false, 1),
        ]);
        let centers = dock.centers();
        let far = centers[4] + 10.;
        for from in [0, 1] {
            let (current, block) = dock.grouped_slot(from, far).expect("two blocks");
            assert!(block, "still the pinned block");
            assert_eq!(current, 2, "the last place of the pinned block");
        }
        // An application pinned alone crosses the separator and unpins.
        let (_, block) = dock.grouped_slot(2, far).expect("two blocks");
        assert!(!block);
    }

    #[test]
    fn a_folder_released_beyond_the_separator_is_not_unpinned() {
        let (mut dock, commands) = dock_with_commands();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.applications.separator = true;
        dock.sync(vec![
            path_entry("C:\\Docs", EntryKind::Folder),
            entry("b", true, 0),
            entry("c", false, 1),
        ]);
        let centers = dock.centers();
        // Well past « c », so the grouping gesture is not involved.
        let mut drag = Drag::new(0, 0.);
        drag.target_dx = centers[2] + 2. * dock.theme.stride() - centers[0];
        dock.drag = Some(drag);
        let start = Instant::now();
        dock.advance(start);
        assert!(dock.release(start));
        for ms in (16..2_000).step_by(16) {
            dock.advance(after(start, ms));
        }
        assert!(dock.drag.is_none());
        assert_eq!(keys_of(&dock), ["b", "C:\\Docs", "c"]);
        let methods: Vec<&str> = sent(&commands).iter().map(|(method, _)| *method).collect();
        assert_eq!(methods, ["dock.reorder"], "reordered, never unpinned");
        assert!(dock.apps[1].entry.pinned);
    }

    /// A bottom Dock whose capsule spans the window from y = 100 to y = 160: anything above
    /// y = 100 is off the Dock, toward the inside of the screen.
    fn dock_off_the_edge(entries: Vec<Entry>) -> (Dock, std::sync::mpsc::Receiver<Command>) {
        let (mut dock, commands) = dock_with_commands();
        dock.sync(entries);
        *dock.capsule.borrow_mut() = Some(gpui::Bounds::new(
            point(px(0.), px(100.)),
            gpui::size(px(800.), px(60.)),
        ));
        dock.frame = gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(800.), px(160.)));
        (dock, commands)
    }

    /// The product default of `unpin_delay`.
    const DELAY: u64 = 60;

    /// Item `from` is dragged `out` px off the Dock, straight above its place.
    fn drag_off(dock: &mut Dock, from: usize, out: f32) {
        let mut drag = Drag::new(from, 0.);
        drag.out = out;
        dock.drag = Some(drag);
    }

    #[test]
    fn the_unpin_distance_is_read_from_the_applications_module() {
        let with = |options: Value| {
            Applications::from_config(&serde_json::json!({
                "center": [{ "type": "applications", "options": options }]
            }))
        };
        assert_eq!(
            Applications::default().unpin_distance,
            64,
            "product default"
        );
        assert_eq!(with(serde_json::json!({})).unpin_distance, 64);
        assert_eq!(
            with(serde_json::json!({ "unpin_distance": 120 })).unpin_distance,
            120
        );
        assert_eq!(
            with(serde_json::json!({ "unpin_distance": 0 })).unpin_distance,
            0
        );
        assert_eq!(
            with(serde_json::json!({ "unpin_distance": 9000 })).unpin_distance,
            400
        );
        // The delay, in milliseconds.
        assert_eq!(Applications::default().unpin_delay, DELAY as u32);
        assert_eq!(with(serde_json::json!({ "unpin_delay": 0 })).unpin_delay, 0);
        assert_eq!(
            with(serde_json::json!({ "unpin_delay": 5000 })).unpin_delay,
            1_000
        );
    }

    #[test]
    fn with_no_delay_the_icon_is_ready_as_soon_as_it_is_far_enough() {
        let (mut dock, _) = dock_off_the_edge(vec![entry("a", true, 0), entry("b", true, 0)]);
        dock.applications.unpin_delay = 0;
        drag_off(&mut dock, 1, 80.);
        let start = Instant::now();
        dock.advance(start);
        assert_eq!(dock.unpin_armed(start), Some(1));
    }

    #[test]
    fn the_distance_off_the_dock_is_measured_from_the_face_of_the_capsule() {
        let (mut dock, _) = dock_off_the_edge(vec![entry("a", true, 0)]);
        let at = |x: f32, y: f32| point(px(x), px(y));
        assert_eq!(dock.beyond_capsule(at(10., 130.)), 0., "over the Dock");
        assert_eq!(dock.beyond_capsule(at(10., 40.)), 60.);
        assert_eq!(dock.room_inside(), 100.);
        for (edge, beyond) in [
            (Edge::Top, at(10., 220.)),
            (Edge::Left, at(860., 10.)),
            (Edge::Right, at(-60., 10.)),
        ] {
            dock.options.edge = edge;
            assert_eq!(dock.beyond_capsule(beyond), 60., "{edge:?}");
        }
        // The icon follows the pointer as far as the window lets it.
        assert_eq!(follow_out(30., 100., 48.), 30.);
        assert_eq!(follow_out(90., 100., 48.), 52.);
        assert_eq!(follow_out(90., 20., 48.), 0.);
    }

    #[test]
    fn across_the_edge_is_y_for_a_horizontal_dock_and_x_for_a_side_dock() {
        let at = point(px(20.), px(40.));
        assert_eq!(across_of(Edge::Bottom, at), 40.);
        assert_eq!(across_of(Edge::Top, at), 40.);
        assert_eq!(across_of(Edge::Left, at), 20.);
        assert_eq!(across_of(Edge::Right, at), 20.);
    }

    #[test]
    fn an_icon_dragged_off_the_dock_is_unpinned_after_the_dwell() {
        let (mut dock, commands) = dock_off_the_edge(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", true, 0),
        ]);
        drag_off(&mut dock, 1, 80.);
        let start = Instant::now();
        dock.advance(start);
        assert_eq!(dock.unpin_armed(start), None, "not before the dwell");
        dock.advance(after(start, DELAY + 10));
        let ready = after(start, DELAY + 10);
        assert_eq!(dock.unpin_armed(ready), Some(1));
        // The others close the gap it leaves: a centred capsule shrinks from both ends.
        let stride = dock.theme.stride();
        assert_eq!(dock.shifts[0].to, stride / 2.);
        assert_eq!(dock.shifts[2].to, -stride / 2.);
        assert!(dock.release(ready));
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin",
                serde_json::json!({ "app_key": "b", "pinned": false })
            )],
            "one dock.pin, no dock.reorder"
        );
        assert_eq!(keys_of(&dock), ["a", "c"]);
        assert!(dock.drag.is_none());
        assert_eq!(dock.shifts.len(), 2);
    }

    #[test]
    fn a_running_application_dragged_off_stays_among_the_open_windows() {
        let (mut dock, commands) = dock_off_the_edge(vec![
            entry("a", true, 0),
            entry("b", true, 2),
            entry("c", false, 1),
        ]);
        drag_off(&mut dock, 1, 120.);
        let start = Instant::now();
        dock.advance(start);
        let ready = after(start, DELAY);
        dock.advance(ready);
        assert!(dock.release(ready));
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin",
                serde_json::json!({ "app_key": "b", "pinned": false })
            )]
        );
        assert_eq!(keys_of(&dock), ["a", "b", "c"]);
        assert!(
            !dock.apps[1].entry.pinned,
            "unpinned, still listed while it runs"
        );
    }

    #[test]
    fn a_short_or_brief_trip_off_the_dock_unpins_nothing() {
        let (mut dock, commands) =
            dock_off_the_edge(vec![entry("a", true, 0), entry("b", true, 0)]);
        let start = Instant::now();
        // Not far enough.
        drag_off(&mut dock, 1, 40.);
        dock.advance(start);
        dock.advance(after(start, 1_000));
        assert_eq!(dock.unpin_armed(after(start, 1_000)), None);
        // Far enough, but back on the Dock before the dwell: the wait starts again.
        drag_off(&mut dock, 1, 80.);
        dock.advance(start);
        if let Some(drag) = &mut dock.drag {
            drag.out = 0.;
        }
        dock.advance(after(start, 40));
        if let Some(drag) = &mut dock.drag {
            drag.out = 80.;
        }
        dock.advance(after(start, 50));
        let soon = after(start, 50 + DELAY - 20);
        assert_eq!(dock.unpin_armed(soon), None, "the wait started over");
        assert!(dock.release(soon), "an ordinary drop");
        assert!(sent(&commands).is_empty());
        assert_eq!(keys_of(&dock), ["a", "b"]);
    }

    #[test]
    fn the_gesture_is_off_at_zero_for_an_unpinned_item_and_in_a_running_only_list() {
        let start = Instant::now();
        let ready = after(start, DELAY);
        let armed = |dock: &mut Dock, from: usize| {
            drag_off(dock, from, 200.);
            dock.advance(start);
            dock.advance(ready);
            dock.unpin_armed(ready)
        };
        let (mut dock, _) = dock_off_the_edge(vec![entry("a", true, 0), entry("b", false, 1)]);
        assert_eq!(armed(&mut dock, 0), Some(0));
        assert_eq!(armed(&mut dock, 1), None, "nothing to unpin");
        dock.applications.unpin_distance = 0;
        assert_eq!(armed(&mut dock, 0), None, "turned off");
        dock.applications.unpin_distance = 64;
        dock.applications.show = Show::Running;
        assert_eq!(
            armed(&mut dock, 0),
            None,
            "a running-only list does not pin"
        );
    }

    #[test]
    fn a_group_dragged_off_is_ungrouped_and_its_applications_stay_pinned() {
        let (mut dock, commands) = dock_with_a_group();
        *dock.capsule.borrow_mut() = Some(gpui::Bounds::new(
            point(px(0.), px(100.)),
            gpui::size(px(800.), px(60.)),
        ));
        drag_off(&mut dock, 1, 90.);
        let start = Instant::now();
        dock.advance(start);
        let ready = after(start, DELAY);
        dock.advance(ready);
        assert_eq!(dock.unpin_armed(ready), Some(1));
        // A group stays in its place: nothing closes a gap.
        assert_eq!(dock.shifts[2].to, 0.);
        assert!(dock.release(ready));
        assert_eq!(
            sent(&commands),
            [("dock.ungroup", serde_json::json!({ "app_key": "y" }))],
            "all but the first, last first: the core dissolves the group of one"
        );
        // Its items take its place at once, still pinned, and it comes apart where it was released.
        assert!(dock.drag.is_none());
        assert_eq!(keys_of(&dock), ["a", "x", "y", "b", "c"]);
        assert!(dock.apps[1].entry.pinned && dock.apps[2].entry.pinned);
        assert_eq!(dock.shifts.len(), 5);
    }

    #[test]
    fn an_application_unpinned_then_dragged_back_first_is_pinned_first() {
        let (mut dock, commands) = dock_off_the_edge(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", true, 0),
            entry("x", true, 1),
            entry("y", false, 1),
        ]);
        // « x », 4th of the pinned and running, dragged off the Dock: unpinned, among the windows.
        drag_off(&mut dock, 3, 120.);
        let start = Instant::now();
        dock.advance(start);
        let ready = after(start, DELAY);
        dock.advance(ready);
        assert!(dock.release(ready));
        assert_eq!(keys_of(&dock), ["a", "b", "c", "x", "y"]);
        assert!(!dock.apps[3].entry.pinned);
        let _ = sent(&commands);
        // Dragged back to the first place of the pinned block.
        let centers = dock.centers();
        let mut drag = Drag::new(3, 0.);
        drag.target_dx = centers[0] - centers[3] - dock.theme.stride() * 0.6;
        dock.drag = Some(drag);
        let start = after(ready, 1_000);
        dock.advance(start);
        assert!(dock.release(start));
        for ms in (16..2_000).step_by(16) {
            dock.advance(after(start, ms));
            if dock.drag.is_none() {
                break;
            }
        }
        assert_eq!(keys_of(&dock), ["x", "a", "b", "c", "y"]);
        assert_eq!(
            sent(&commands),
            [
                (
                    "dock.pin",
                    serde_json::json!({ "app_key": "x", "pinned": true })
                ),
                (
                    "dock.reorder",
                    serde_json::json!({ "order": ["x", "a", "b", "c", "y"] })
                ),
            ]
        );
    }

    #[test]
    fn pinning_last_across_the_separator_sends_the_new_order_too() {
        // The case traced by the owner: « x », unpinned among the windows right after the pinned
        // block, dragged just left of the separator. It pins last without changing its index, and
        // the core, which kept its former rank, must still get the order that puts it last.
        let (mut dock, commands) = dock_with_commands();
        dock.applications.group_pinned = GroupPinned::Start;
        dock.sync(vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", true, 0),
            entry("x", false, 1),
            entry("y", false, 1),
        ]);
        let centers = dock.centers();
        let (_, separator) = dock.place(5, dock.separator_at());
        let rule = separator.unwrap() + dock.theme.separator.width / 2.;
        let left_of_rule = (centers[2] + rule) / 2.;
        let mut drag = Drag::new(3, 0.);
        drag.target_dx = left_of_rule - centers[3];
        dock.drag = Some(drag);
        let start = Instant::now();
        dock.advance(start);
        assert!(dock.release(start));
        for ms in (16..2_000).step_by(16) {
            dock.advance(after(start, ms));
            if dock.drag.is_none() {
                break;
            }
        }
        assert_eq!(keys_of(&dock), ["a", "b", "c", "x", "y"]);
        assert!(dock.apps[3].entry.pinned);
        assert_eq!(
            sent(&commands),
            [
                (
                    "dock.pin",
                    serde_json::json!({ "app_key": "x", "pinned": true })
                ),
                (
                    "dock.reorder",
                    serde_json::json!({ "order": ["a", "b", "c", "x", "y"] })
                ),
            ]
        );
    }

    // ── Animations follow the action, whatever its origin ──

    /// The commands of the menu entry `label`.
    fn menu_commands(
        entries: &[crate::popup::MenuEntry],
        label: &str,
    ) -> Vec<(&'static str, Value)> {
        entries
            .iter()
            .find_map(|entry| match entry {
                crate::popup::MenuEntry::Action {
                    label: name,
                    commands,
                    ..
                } if name == label => Some(commands.clone()),
                _ => None,
            })
            .expect("the menu entry")
    }

    /// The Dock action of the menu entry `label`, as the link of the Dock's menus reads it.
    fn menu_action(entries: &[crate::popup::MenuEntry], label: &str) -> DockAction {
        let [(method, params)]: [(&'static str, Value); 1] = menu_commands(entries, label)
            .try_into()
            .expect("one command");
        DockAction::of_command(method, &params).expect("an action of the Dock")
    }

    /// The slots as the last paint left them: each icon rests on its centre.
    fn painted(dock: &Dock) {
        *dock.slot_centers.borrow_mut() = dock.window_centers();
    }

    fn three_pinned() -> Vec<Entry> {
        vec![
            entry("a", true, 0),
            entry("b", true, 0),
            entry("c", true, 0),
        ]
    }

    #[test]
    fn every_origin_of_an_unpin_sends_it_once_and_starts_its_animation() {
        let unpin = || {
            (
                "dock.pin",
                serde_json::json!({ "app_key": "b", "pinned": false }),
            )
        };
        // The context menu: the icon vanishes where it rests.
        let (mut dock, commands) = dock_off_the_edge(three_pinned());
        painted(&dock);
        let rest = dock.slot_centers.borrow()[1];
        let context = MenuContext {
            allow_pin: true,
            ..MenuContext::default()
        };
        let menu = menu_entries(&dock.apps[1].entry, None, &context);
        let action = menu_action(&menu, "Unpin from dock");
        assert_eq!(action, DockAction::Unpin { key: "b".into() });
        dock.perform(action, Spot::Rest, Instant::now());
        assert_eq!(sent(&commands), [unpin()]);
        assert_eq!(
            keys_of(&dock),
            ["a", "c"],
            "shown before the core's snapshot"
        );
        let vanish = dock.vanish.clone().expect("animated");
        assert_eq!(vanish.center, point(px(rest), px(130.)));
        assert_eq!(vanish.size, dock.theme.icon);
        assert!(matches!(vanish.leaving, Leaving::Icon(_)));
        // Without the Effect, the sober fade.
        assert_eq!(vanish.unpin(), loof_style::UnpinAnimation::Fade);

        // The drag off the Dock: the same call, where the icon is drawn under the pointer.
        let (mut dock, commands) = dock_off_the_edge(three_pinned());
        painted(&dock);
        drag_off(&mut dock, 1, 80.);
        let start = Instant::now();
        dock.advance(start);
        let ready = after(start, DELAY);
        dock.advance(ready);
        assert!(dock.release(ready));
        assert_eq!(sent(&commands), [unpin()]);
        assert_eq!(keys_of(&dock), ["a", "c"]);
        let vanish = dock.vanish.clone().expect("animated");
        assert_eq!(vanish.center.x, px(rest));

        // An icon of a Flyout: where it is on the screen, in the Dock's window.
        let (mut dock, commands) = dock_off_the_edge(three_pinned());
        dock.frame.origin = point(px(0.), px(900.));
        let icon = point(px(300.), px(960.));
        let spot = Spot::Screen {
            center: icon,
            size: 48.,
        };
        dock.perform(DockAction::Unpin { key: "b".into() }, spot, Instant::now());
        assert_eq!(sent(&commands), [unpin()]);
        let vanish = dock.vanish.clone().expect("animated");
        assert_eq!(vanish.center, point(px(300.), px(60.)));
        assert_eq!(vanish.size, 48.);
    }

    #[test]
    fn the_menus_of_a_group_reach_the_same_actions() {
        let group_dock = || {
            let (mut dock, commands) = dock_with_a_group();
            *dock.capsule.borrow_mut() = Some(gpui::Bounds::new(
                point(px(0.), px(100.)),
                gpui::size(px(800.), px(60.)),
            ));
            dock.frame = gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(800.), px(160.)));
            painted(&dock);
            (dock, commands)
        };
        // "Remove group" on the tile: the group leaves, its tile comes apart where it rests.
        let (mut dock, commands) = group_dock();
        let tile = dock.slot_centers.borrow()[1];
        let menu = crate::dock_group::group_menu(&dock.apps[1].entry, None);
        dock.perform(
            menu_action(&menu, "Remove group"),
            Spot::Rest,
            Instant::now(),
        );
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin",
                serde_json::json!({ "app_key": "group:1", "pinned": false })
            )]
        );
        assert_eq!(keys_of(&dock), ["a", "b", "c"]);
        let vanish = dock.vanish.clone().expect("animated");
        assert_eq!(vanish.center, point(px(tile), px(130.)));
        assert!(matches!(&vanish.leaving, Leaving::Group(_)));

        // "Move out of group", from the menu of an icon of the Flyout: from that icon, alone.
        let (mut dock, commands) = group_dock();
        let menu = [crate::dock_group::move_out_entry("y")];
        let action = menu_action(&menu, "Move out of group");
        let icon = point(px(250.), px(40.));
        let spot = Spot::Screen {
            center: icon,
            size: 48.,
        };
        dock.perform(action, spot, Instant::now());
        assert_eq!(
            sent(&commands),
            [("dock.ungroup", serde_json::json!({ "app_key": "y" }))]
        );
        assert_eq!(
            keys_of(&dock),
            ["a", "group:1", "b", "c"],
            "the core's snapshot shows where it lands"
        );
        let vanish = dock.vanish.clone().expect("animated");
        assert_eq!(vanish.center, icon);
        assert!(matches!(&vanish.leaving, Leaving::Group(minis) if minis.len() == 1));
        // At rest, an application of a group is drawn on its tile.
        assert_eq!(dock.rest_index("y"), Some(1));
        assert_eq!(dock.rest_index("nowhere"), None);
    }

    #[test]
    fn with_windows_animations_off_the_action_is_plain() {
        let (mut dock, commands) = dock_off_the_edge(three_pinned());
        painted(&dock);
        dock.reduced_motion = true;
        dock.perform(
            DockAction::Unpin { key: "b".into() },
            Spot::Rest,
            Instant::now(),
        );
        assert_eq!(sent(&commands).len(), 1);
        assert_eq!(keys_of(&dock), ["a", "c"]);
        assert!(dock.vanish.is_none());
    }

    // ── A drop from outside lands with the reorder spring ──

    /// Frames 16 ms apart until the Dock is still, at most `frames`. Returns the last instant.
    fn play(dock: &mut Dock, start: Instant, frames: u32) -> Instant {
        let mut now = start;
        for _ in 0..frames {
            now += std::time::Duration::from_millis(16);
            if !dock.advance(now) {
                break;
            }
        }
        now
    }

    /// The core's state once it pinned `notes.txt` at the end of a, b and c.
    fn with_notes() -> Vec<Entry> {
        let mut state = three_pinned();
        state.push(entry("notes", true, 0));
        state
    }

    /// The Dock off the edge with a, b and c pinned, `notes.txt` dropped over the first item.
    fn notes_dropped() -> (Dock, std::sync::mpsc::Receiver<Command>, f32, Instant) {
        let (mut dock, commands) = dock_off_the_edge(three_pinned());
        painted(&dock);
        let at = centre(&dock, 0);
        dock.hover_external(&files(&["notes.txt"]), Some(at));
        let start = Instant::now();
        assert!(dock.drop_external(start));
        (dock, commands, at, start)
    }

    #[test]
    fn a_released_spring_brings_the_icon_home_lifted_while_it_is_far() {
        let organic = Organic::default();
        let mut drag = Drag::released(2, -150., 0.);
        let (first, settled) = drag.step(&organic, 48., &[]);
        assert!(!settled);
        assert!(
            first.dx < 0. && first.dx > -150.,
            "on its way: {}",
            first.dx
        );
        assert_eq!(first.scale, organic.pickup_scale, "lifted");
        assert_eq!(first.dy, -organic.rise);
        let mut last = first;
        for _ in 0..200 {
            let (pose, settled) = drag.step(&organic, 48., &[]);
            last = pose;
            if settled {
                break;
            }
        }
        assert!(last.dx.abs() < 0.4 && last.scale < 1.01, "home: {last:?}");
        // Without the Effect: there at once, flat, like the plain reorder.
        let plain = Organic {
            enabled: false,
            ..Organic::default()
        };
        let mut drag = Drag::released(2, -150., 0.);
        let (pose, settled) = drag.step(&plain, 48., &[]);
        assert!(settled);
        assert_eq!((pose.dx, pose.scale), (0., 1.));
    }

    #[test]
    fn a_dropped_path_is_carried_from_where_it_was_let_go_once_the_core_shows_it() {
        let (mut dock, commands, at, start) = notes_dropped();
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin_path",
                serde_json::json!({ "path": "C:\\Users\\alex\\notes.txt" })
            )]
        );
        // The core names the item: nothing is drawn before its state, so nothing flashes in the
        // slot before the spring.
        assert_eq!(keys_of(&dock), ["a", "b", "c"]);
        assert!(dock.drag.is_none() && dock.arrival.is_some());
        let before = dock.rest_layout().0;
        dock.sync(with_notes());
        assert_eq!(keys_of(&dock), ["a", "b", "c", "notes"]);
        let landed = dock.rest_layout().0;
        let drag = dock.drag.as_ref().expect("carried by the reorder spring");
        assert_eq!(drag.from, 3);
        assert!(drag.dropping());
        assert!(dock.arrival.is_none());
        // The others start where they were and open its slot.
        for index in 0..3 {
            assert_eq!(
                dock.shifts[index].value(start),
                before[index].1 - landed[index].1
            );
        }
        // The first frame: from the drop point toward the slot, lifted.
        let first = after(start, 16);
        dock.advance(first);
        let pose = dock.pose.expect("a pose");
        let slot = landed[3].1;
        assert!(
            pose.dx < 0. && slot + pose.dx > at,
            "between the drop point {at} and the slot {slot}: {}",
            pose.dx
        );
        assert!(pose.scale > 1. && pose.dy < 0., "lifted: {pose:?}");
        // Home: nothing else is sent, no reorder, the item in its slot.
        play(&mut dock, first, 300);
        assert!(dock.drag.is_none() && dock.pose.is_none());
        assert!(sent(&commands).is_empty());
        assert_eq!(keys_of(&dock), ["a", "b", "c", "notes"]);
    }

    #[test]
    fn a_path_the_core_does_not_show_is_never_carried() {
        let (mut dock, _commands, _, start) = notes_dropped();
        // A state without it: refused, or not handled yet. The drop still waits.
        dock.sync(three_pinned());
        assert!(dock.drag.is_none());
        assert!(dock.arrival.is_some());
        // Past the wait, an item pinned later (from Settings, say) appears plainly.
        dock.arrival.as_mut().expect("waiting").until = start;
        dock.sync(with_notes());
        assert_eq!(keys_of(&dock), ["a", "b", "c", "notes"]);
        assert!(dock.drag.is_none() && dock.arrival.is_none());
    }

    #[test]
    fn with_windows_animations_off_a_dropped_path_just_appears() {
        let (mut dock, commands) = dock_off_the_edge(three_pinned());
        painted(&dock);
        dock.reduced_motion = true;
        dock.hover_external(&files(&["notes.txt"]), Some(centre(&dock, 0)));
        assert!(dock.drop_external(Instant::now()));
        assert_eq!(sent(&commands).len(), 1, "the action itself");
        assert!(dock.arrival.is_none());
        dock.sync(with_notes());
        assert_eq!(keys_of(&dock), ["a", "b", "c", "notes"]);
        assert!(dock.drag.is_none());
    }

    #[test]
    fn without_the_organic_effect_a_dropped_path_lands_at_once() {
        let (mut dock, _commands, _, start) = notes_dropped();
        dock.organic.enabled = false;
        dock.sync(with_notes());
        assert!(dock.drag.is_some());
        dock.advance(after(start, 16));
        assert!(
            dock.drag.is_none() && dock.pose.is_none(),
            "landed on the first frame"
        );
    }

    /// A style edited live builds the images of each look it passes through; past
    /// [`MAX_BUILT`], the looks asked for least recently go, and the one in use stays.
    #[test]
    fn the_built_images_keep_the_looks_in_use_within_their_bound() {
        let image = || Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, Vec::new()));
        let images = || Images {
            rest: image(),
            lifted: image(),
            shadow: None,
            glow: None,
        };
        let mut built = Built::default();
        built.insert("in use".into(), images());
        for size in 0..4 * MAX_BUILT {
            built.insert(format!("look {size}"), images());
            assert!(built.get("in use").is_some(), "size {size}");
            assert!(built.images.len() <= MAX_BUILT, "size {size}");
        }
        assert!(!built.contains("look 0"));
        assert!(built.contains(&format!("look {}", 4 * MAX_BUILT - 1)));
    }

    /// The images of a look the bound evicts are queued to leave GPUI, which they do once no
    /// Dock draws them any more ([`crate::image_release`]).
    #[test]
    fn an_evicted_look_is_queued_to_leave_gpui() {
        let look = |n: usize| {
            let image = |kind: u8| {
                let bytes = [kind].into_iter().chain(n.to_le_bytes()).collect();
                Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes))
            };
            Images {
                rest: image(0),
                lifted: image(1),
                shadow: Some((image(2), 0.)),
                glow: None,
            }
        };
        let mut built = Built::default();
        let drawn = look(0);
        built.insert("look 0".into(), drawn.clone());
        for n in 1..=MAX_BUILT {
            built.insert(format!("look {n}"), look(n));
        }
        assert!(!built.contains("look 0"));
        let mut queued = crate::image_release::queued();
        queued.sort_unstable();
        let mut expected: Vec<u64> = drawn.clone().all().iter().map(|image| image.id()).collect();
        expected.sort_unstable();
        assert_eq!(queued, expected, "its three images, nothing else");
    }

    #[test]
    fn a_path_dropped_into_a_group_is_carried_into_its_tile() {
        let (mut dock, commands) = dock_with_a_group();
        *dock.capsule.borrow_mut() = Some(gpui::Bounds::new(
            point(px(0.), px(100.)),
            gpui::size(px(800.), px(60.)),
        ));
        dock.frame = gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(800.), px(160.)));
        painted(&dock);
        let icon = "https://loof.icons/notes.png".to_string();
        let image = || Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, Vec::new()));
        dock.loaded.insert(
            (icon.clone(), IconContrast::Auto),
            Some(Rc::new(Images {
                rest: image(),
                lifted: image(),
                shadow: None,
                glow: None,
            })),
        );
        let tile = centre(&dock, 1);
        dock.hover_external(&files(&["notes.txt"]), Some(tile + 4.));
        let start = Instant::now();
        assert!(dock.drop_external(start));
        assert_eq!(
            sent(&commands),
            [(
                "dock.pin_path",
                serde_json::json!({ "path": "C:\\Users\\alex\\notes.txt", "onto": "group:1" })
            )]
        );
        let notes = Entry {
            icon: Some(icon),
            ..entry("notes", true, 0)
        };
        let state = vec![
            entry("a", true, 0),
            group_entry("1", vec![entry("x", true, 0), entry("y", true, 0), notes]),
            entry("b", true, 1),
            entry("c", false, 1),
        ];
        dock.sync(state);
        // The state waits for the icon to land: the tile does not show it yet.
        let carry = dock.carry.as_ref().expect("carried into the tile");
        assert_eq!(carry.tile, "group:1");
        assert_eq!(dock.apps[1].entry.items.len(), 2);
        assert!(dock.pending.is_some());
        let first = after(start, 16);
        dock.advance(first);
        assert_eq!(dock.merge_target, Some(1), "its free cell opens");
        assert!(dock.carried().is_some(), "drawn over the Dock");
        play(&mut dock, first, 300);
        assert!(dock.carry.is_none());
        assert_eq!(
            dock.apps[1].entry.items.len(),
            3,
            "in the group once landed"
        );
        assert_eq!(dock.merge_target, None);
        assert!(sent(&commands).is_empty());
    }

    fn app_response() -> dock_theme::AppResponse {
        dock_theme::AppResponse {
            color: loof_style::Rgba::new(0.78, 0.53, 0.83, 1.),
            duration_ms: 500.,
            ..dock_theme::AppResponse::default()
        }
    }

    /// The Effect at its default duration of 600 ms, the reference of a Press and a Deflate (the
    /// fixture above hops in 500 ms).
    fn reference_response() -> dock_theme::AppResponse {
        dock_theme::AppResponse {
            duration_ms: loof_style::motion::REFERENCE_MS,
            ..app_response()
        }
    }

    /// A click on an idle pin, "New instance" in a menu and a launch from a group's Flyout all go
    /// through `perform`: the command leaves once, and the icon (or the tile of the group)
    /// answers until a window of the application appears; the hop under way then ends (two at
    /// least) and the icon lands.
    #[test]
    fn every_origin_of_a_launch_sends_it_once_and_animates_until_the_window_appears() {
        let launch = |key: &str| ("app.launch", serde_json::json!({ "app_key": key }));
        let (mut dock, commands) = dock_with_a_group();
        dock.app_response = Some(app_response());
        let start = Instant::now();

        // A click on an idle pin.
        dock.activate(0, start);
        assert_eq!(sent(&commands), [launch("a")]);
        let pose = dock.launch_pose(&dock.apps[0].entry, after(start, 250));
        assert!(pose.is_some_and(|pose| pose.lift > 9.), "{pose:?}");
        // Clicked again while it waits: the command leaves, the rhythm is kept.
        dock.activate(0, after(start, 100));
        assert_eq!(sent(&commands), [launch("a")]);
        assert_eq!(dock.launches.len(), 1);

        // An application of a group, launched from its Flyout: the tile answers.
        dock.perform(DockAction::Launch { key: "x".into() }, Spot::Rest, start);
        assert_eq!(sent(&commands), [launch("x")]);
        assert!(
            dock.launch_pose(&dock.apps[1].entry, after(start, 250))
                .is_some()
        );
        assert!(dock.advance(after(start, 600)), "still waiting");

        // The window of « a » appears during its second hop (500–1000 ms): the hop ends at 1 000 ms,
        // the icon settles in the next 120 ms.
        let mut entries: Vec<Entry> = dock.apps.iter().map(|app| app.entry.clone()).collect();
        entries[0].windows = vec![42];
        dock.sync(entries);
        dock.advance(after(start, 600));
        assert_eq!(dock.launches.len(), 2, "the hop goes on");
        dock.advance(after(start, 1_000));
        assert_eq!(dock.launches.len(), 2, "the icon is settling");
        dock.advance(after(start, 1_120));
        assert_eq!(
            dock.launches
                .iter()
                .map(|launch| launch.key.as_str())
                .collect::<Vec<_>>(),
            ["x"],
            "« x » still waits for its window"
        );
        // Unanswered, « x » ends its hop at the timeout (10 s is the end of the twentieth), then
        // settles, like for a window.
        assert!(dock.advance(after(start, 10_000)), "settling");
        assert!(!dock.advance(after(start, 10_120)));
        assert!(dock.launches.is_empty());

        // "New instance" of a running application: its open windows do not answer it.
        let (mut dock, commands) = dock_with_commands();
        dock.sync(vec![entry("a", true, 0), entry("b", true, 2)]);
        dock.app_response = Some(app_response());
        let menu = menu_entries(&dock.apps[1].entry, None, &MenuContext::default());
        let action = menu_action(&menu, "New instance");
        assert_eq!(action, DockAction::Launch { key: "b".into() });
        dock.perform(action, Spot::Rest, start);
        assert_eq!(sent(&commands), [launch("b")]);
        dock.advance(after(start, 2_000));
        assert_eq!(dock.launches.len(), 1, "two known windows, still waiting");
    }

    /// A task of the jump list, opened from an item's menu, leaves as `dock.jumplist.exec` (the
    /// core's one-shot action) carrying the key of that item: the icon bounces until the window
    /// the task opens appears, and stops when the item leaves the Dock.
    #[test]
    fn a_jump_list_task_animates_the_icon_of_the_item_that_opened_the_menu() {
        let (mut dock, commands) = dock_with_commands();
        dock.sync(vec![entry("a", true, 1), entry("b", true, 0)]);
        dock.app_response = Some(app_response());
        let start = Instant::now();

        let jumplist = serde_json::json!({ "tasks": [{ "label": "New tab", "action_id": "t1" }] });
        let menu = menu_entries(
            &dock.apps[0].entry,
            Some(&jumplist),
            &MenuContext::default(),
        );
        let action = menu_action(&menu, "New tab");
        assert_eq!(
            action,
            DockAction::JumpTask {
                key: "a".into(),
                action_id: "t1".into()
            }
        );
        dock.perform(action, Spot::Rest, start);
        assert_eq!(
            sent(&commands),
            [(
                "dock.jumplist.exec",
                serde_json::json!({ "action_id": "t1", "app_key": "a" })
            )],
            "the core still gets its one-shot action"
        );
        assert!(
            dock.launch_pose(&dock.apps[0].entry, after(start, 250))
                .is_some_and(|pose| pose.lift > 9.)
        );
        assert!(
            dock.launch_pose(&dock.apps[1].entry, after(start, 250))
                .is_none(),
            "only the item of the menu"
        );

        // The task opened a window of « a »: the icon goes on to the end of its second hop
        // (1 000 ms), then settles.
        let mut entries: Vec<Entry> = dock.apps.iter().map(|app| app.entry.clone()).collect();
        entries[0].windows = vec![1, 2];
        dock.sync(entries);
        assert!(dock.advance(after(start, 100)));
        assert!(dock.advance(after(start, 500)));
        assert!(dock.advance(after(start, 1_000)), "settling");
        assert!(!dock.advance(after(start, 1_120)));
        assert!(dock.launches.is_empty());

        // The item left the Dock while the task waited: nothing keeps bouncing to the timeout.
        dock.perform(
            DockAction::JumpTask {
                key: "b".into(),
                action_id: "t2".into(),
            },
            Spot::Rest,
            after(start, 1_200),
        );
        assert_eq!(dock.launches.len(), 1);
        dock.sync(vec![entry("a", true, 2)]);
        assert!(
            !dock.advance(after(start, 1_300)),
            "no icon left to animate"
        );
        assert!(dock.launches.is_empty());
    }

    /// A Ripple or an Orbit draws a ring around the icon of the launch, never farther than the Dock
    /// leaves room for, whatever the intensity; a Rise or a Bounce draw none.
    #[test]
    fn a_launch_ring_stays_within_the_room_of_the_dock_and_only_ripple_and_orbit_draw_one() {
        use loof_style::LaunchAnimation::{Bounce, Orbit, Ripple, Rise};
        let start = Instant::now();
        for (launch, ring) in [
            (Ripple, true),
            (Orbit, true),
            (Rise, false),
            (Bounce, false),
        ] {
            for intensity in [0.5, 1., 2.] {
                let (mut dock, _commands) = dock_with_commands();
                dock.sync(vec![entry("a", true, 0), entry("b", true, 0)]);
                dock.app_response = Some(dock_theme::AppResponse {
                    launch,
                    intensity,
                    ..app_response()
                });
                dock.activate(0, start);
                let room = dock.theme.ring_room();
                assert!(room > 0., "the default Dock leaves room");
                let mut seen = false;
                for step in 0..200 {
                    let pose = dock.launch_pose(&dock.apps[0].entry, after(start, step * 25));
                    let pose = pose.expect("it waits");
                    assert_eq!(pose.ring.is_some(), ring, "{launch:?}");
                    if let Some(ring) = pose.ring {
                        assert!(
                            ring.outset <= room + 1e-4,
                            "{launch:?} {intensity}: {ring:?}"
                        );
                        seen = true;
                    }
                }
                assert_eq!(seen, ring);
                // The neighbour does not move.
                assert!(
                    dock.launch_pose(&dock.apps[1].entry, after(start, 300))
                        .is_none()
                );
            }
        }
    }

    /// Every reason an answer of the Effect does not play is told by name, for the trace of an
    /// acceptance run (`LOOF_DOCK_TRACE`): none of them is a silent `return`.
    #[test]
    fn an_answer_that_does_not_play_says_why() {
        let (mut dock, _commands) = dock_with_commands();
        dock.sync(vec![entry("a", true, 1), entry("b", true, 0)]);
        let start = Instant::now();

        // Without the Effect nothing plays.
        let none = Some("no Dock app response Effect");
        assert_eq!(dock.press_plan(0), Err("no Dock app response Effect"));
        assert_eq!(dock.launch_refusal("b"), none);
        assert_eq!(dock.closures_unwatched(), none);

        // With it: an open application presses, an idle pin launches, a window that closes is seen.
        dock.app_response = Some(app_response());
        assert_eq!(
            dock.press_plan(0),
            Ok(("a".to_owned(), loof_style::FocusAnimation::Press))
        );
        assert!(
            dock.press_plan(1)
                .is_err_and(|why| why.starts_with("not an application"))
        );
        assert_eq!(dock.press_plan(9), Err("no item at that place"));
        assert_eq!(dock.launch_refusal("b"), None);
        assert_eq!(
            dock.launch_refusal("x"),
            Some("the item is not on the Dock")
        );
        assert_eq!(dock.closures_unwatched(), None);
        dock.activate(1, start);
        assert_eq!(dock.launch_refusal("b"), Some("already launching"));

        // Each choice set to none says which one.
        let answer = |change: &dyn Fn(&mut dock_theme::AppResponse)| {
            let mut effect = app_response();
            change(&mut effect);
            effect
        };
        dock.app_response = Some(answer(&|effect| {
            effect.launch = loof_style::LaunchAnimation::None
        }));
        assert_eq!(dock.launch_refusal("a"), Some("launch is none"));
        dock.app_response = Some(answer(&|effect| {
            effect.focus = loof_style::FocusAnimation::None
        }));
        assert_eq!(dock.press_plan(0), Err("focus is none"));
        dock.app_response = Some(answer(&|effect| {
            effect.close = loof_style::CloseAnimation::None
        }));
        assert_eq!(dock.closures_unwatched(), Some("close is none"));

        // The state of the Dock and of the system.
        dock.app_response = Some(app_response());
        dock.hide.hidden = true;
        assert_eq!(dock.closures_unwatched(), Some("the Dock is retracted"));
        dock.hide.hidden = false;
        dock.covered = true;
        assert_eq!(
            dock.closures_unwatched(),
            Some("a fullscreen application covers the Dock")
        );
        dock.covered = false;
        dock.reduced_motion = true;
        assert_eq!(dock.press_plan(0), Err("animations of Windows are off"));
        assert_eq!(
            dock.launch_refusal("a"),
            Some("animations of Windows are off")
        );
        assert_eq!(
            dock.closures_unwatched(),
            Some("animations of Windows are off")
        );
        dock.reduced_motion = false;
        dock.listed = false;
        assert_eq!(
            dock.closures_unwatched(),
            Some("the Dock lists no application")
        );
    }

    /// Windows animations off, or the Effect off: the launch leaves, nothing moves.
    #[test]
    fn a_launch_moves_nothing_without_the_effect_or_with_animations_off() {
        let (mut dock, commands) = dock_with_commands();
        dock.sync(vec![entry("a", true, 0)]);
        dock.activate(0, Instant::now());
        assert_eq!(sent(&commands).len(), 1);
        assert!(dock.launches.is_empty(), "no Effect");

        dock.app_response = Some(app_response());
        dock.reduced_motion = true;
        dock.activate(0, Instant::now());
        assert_eq!(sent(&commands).len(), 1);
        assert!(dock.launches.is_empty(), "animations off");
    }

    /// An item with windows `ids`.
    fn open_entry(key: &str, pinned: bool, ids: &[i64]) -> Entry {
        Entry {
            windows: ids.to_vec(),
            ..entry(key, pinned, 0)
        }
    }

    /// The state the Dock shows, as entries.
    fn shown(dock: &Dock) -> Vec<Entry> {
        dock.apps.iter().map(|app| app.entry.clone()).collect()
    }

    /// The state the core publishes after `change` was applied to the entries shown.
    fn publish(dock: &mut Dock, change: impl FnOnce(&mut Vec<Entry>)) {
        let mut entries = shown(dock);
        change(&mut entries);
        dock.sync(entries);
    }

    fn close_to(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 1e-3
    }

    /// A click on an application that is already open presses its icon, whether the click brings
    /// its window forward or minimizes it, and only then: an idle pin launches instead.
    #[test]
    fn a_click_on_an_open_application_presses_its_icon_and_a_click_on_an_idle_pin_launches() {
        let (mut dock, commands) = dock_with_commands();
        dock.sync(vec![open_entry("a", true, &[1]), entry("b", true, 0)]);
        dock.app_response = Some(reference_response());
        let start = Instant::now();

        // Its window is behind: the click brings it forward.
        dock.activate(0, start);
        assert_eq!(
            sent(&commands),
            [("window.focus", serde_json::json!({ "id": 1 }))]
        );
        assert_eq!(dock.focus_answers.len(), 1);
        assert_eq!(dock.sunk("b", after(start, 75)), 0.);
        assert!(
            close_to(dock.sunk("a", after(start, 75)), 3.),
            "3 px halfway"
        );
        assert!(close_to(dock.sunk("a", after(start, 150)), 0.));
        assert!(dock.launches.is_empty(), "nothing launched");
        assert!(dock.advance(after(start, 100)), "it is under way");
        assert!(!dock.advance(after(start, 150)), "and over");
        assert!(dock.focus_answers.is_empty());

        // In front: the click minimizes it, and the icon answers the same.
        dock.apps[0].entry.focused = Some(1);
        dock.activate(0, after(start, 500));
        assert_eq!(
            sent(&commands),
            [("window.minimize", serde_json::json!({ "id": 1 }))]
        );
        assert!(dock.sunk("a", after(start, 575)) > 2.9);

        // An idle pin launches: the launch answers, not the press.
        dock.activate(1, after(start, 500));
        assert_eq!(dock.launches.len(), 1);
        assert_eq!(dock.focus_answers.len(), 1, "only « a »");
        assert_eq!(dock.sunk("b", after(start, 575)), 0.);
    }

    /// The press follows the Effect: its intensity scales it, its focus set to none, no Effect and
    /// Windows animations off leave the icon alone.
    #[test]
    fn a_press_scales_with_the_intensity_and_stays_away_without_the_effect_or_animations() {
        let start = Instant::now();
        let mut dock = test_dock();
        dock.sync(vec![open_entry("a", true, &[1])]);

        dock.activate(0, start);
        assert!(dock.focus_answers.is_empty(), "no Effect");

        let mut effect = reference_response();
        effect.intensity = 2.;
        dock.app_response = Some(effect);
        dock.activate(0, start);
        assert!(
            close_to(dock.sunk("a", after(start, 75)), 6.),
            "intensity 2"
        );

        dock.focus_answers.clear();
        effect.focus = loof_style::FocusAnimation::None;
        dock.app_response = Some(effect);
        dock.activate(0, start);
        assert!(dock.focus_answers.is_empty(), "focus set to none");

        dock.app_response = Some(reference_response());
        dock.reduced_motion = true;
        dock.activate(0, start);
        assert!(dock.focus_answers.is_empty(), "animations off");
    }

    /// The open-window indicator stays where it is and is drawn over the icon: whatever it shows
    /// (or hides), a click presses the icon the whole way. Bounded by the free band between the two,
    /// the Press was nil with the default dot, which touches the icon: it never played.
    #[test]
    fn a_press_plays_whatever_the_open_window_indicator_shows() {
        let start = Instant::now();
        let mut dock = test_dock();
        dock.app_response = Some(reference_response());
        dock.sync(vec![open_entry("a", true, &[1])]);
        let depth = |dock: &mut Dock| {
            dock.focus_answers.clear();
            dock.activate(0, start);
            dock.sunk("a", after(start, 75))
        };

        // The defaults: the dot is shown, centred 2 px out and 4 px thick, it touches the icon.
        dock.applications.indicator = true;
        dock.applications.hide_indicator_when_focused = false;
        assert_eq!((dock.theme.run.offset, dock.theme.run.height), (2., 4.));
        assert!(close_to(depth(&mut dock), 3.), "the default dot");

        // Any other place of the dot, in the icon or far from it.
        for offset in [-3., 0., 3.5, 6.] {
            dock.theme.run.offset = offset;
            assert!(close_to(depth(&mut dock), 3.), "dot at {offset}");
        }

        // No dot, or the dot hidden on the application in front.
        dock.applications.indicator = false;
        assert!(close_to(depth(&mut dock), 3.));
        dock.applications.indicator = true;
        dock.applications.hide_indicator_when_focused = true;
        dock.apps[0].entry.focused = Some(1);
        assert!(close_to(depth(&mut dock), 3.));
    }

    /// `intensity` and `duration` are common to the three answers: the first scales every travel
    /// and size, the second their durations, all against the launch cycle of 600 ms by default.
    #[test]
    fn the_duration_stretches_a_press_a_deflate_and_a_leave_like_a_launch_cycle() {
        let start = Instant::now();
        let ms = |value: u64| std::time::Duration::from_millis(value);
        let mut effect = app_response();
        effect.duration_ms = 1_200.;

        // A click presses for 300 ms instead of 150.
        let mut dock = test_dock();
        dock.app_response = Some(effect);
        dock.sync(vec![
            open_entry("a", true, &[1]),
            open_entry("c", false, &[5]),
        ]);
        dock.activate(0, start);
        assert!(
            close_to(dock.sunk("a", after(start, 150)), 3.),
            "bottom at half"
        );
        assert!(dock.advance(start + ms(299)));
        assert!(!dock.advance(start + ms(300)), "over after 300 ms");

        // A window closed among several deflates for 720 ms instead of 360, an application that
        // leaves is gone in 760 ms instead of 380 and its neighbours close up that much later. The
        // second window of « a » opened long ago: a window that closes soon after another one
        // opened is a hand-over, not a close.
        dock.sync_at(
            vec![open_entry("a", true, &[1, 2]), open_entry("c", false, &[5])],
            start - ms(2_000),
        );
        publish(&mut dock, |entries| {
            entries[0].windows = vec![2];
            entries.remove(1);
        });
        let (deflate, ghost) = (dock.close_answers[0].clone(), dock.ghosts[0].leave.clone());
        let now = Instant::now();
        assert!(deflate.running(now + ms(700)));
        assert!(!deflate.running(now + ms(740)));
        assert!(ghost.running(now + ms(740)));
        assert!(!ghost.running(now + ms(780)));
        assert_eq!(ghost.room(now + ms(300)), 1., "the room is kept at first");

        // The default duration is the reference: nothing changes.
        let mut dock = test_dock();
        dock.app_response = Some(reference_response());
        dock.sync(vec![open_entry("a", true, &[1])]);
        dock.activate(0, start);
        assert!(dock.advance(start + ms(149)));
        assert!(!dock.advance(start + ms(150)));

        // The launch hop is a cycle of the duration itself.
        let launch = crate::dock_launch::PendingLaunch::new(&entry("b", true, 0), start);
        assert!(
            launch
                .pose(&effect, 9., start + ms(600))
                .is_some_and(|pose| pose.lift > 9.9),
            "halfway through a 1 200 ms cycle"
        );
    }

    /// A splash screen replaced by the main window of the same application is not a close: the
    /// icon neither deflates nor leaves; the stub of a starter that gives way to the application
    /// proper, under another key, does not leave either.
    #[test]
    fn a_window_replaced_while_an_application_starts_answers_nothing() {
        let mut dock = test_dock();
        dock.app_response = Some(app_response());
        dock.sync(vec![open_entry("a", true, &[1])]);
        let answers = |dock: &Dock| dock.close_answers.len() + dock.ghosts.len();

        // An unpinned application appears with a splash screen, then the main window replaces it.
        publish(&mut dock, |entries| {
            entries.push(open_entry("x", false, &[10]));
        });
        assert_eq!(answers(&dock), 0, "an application that appears");
        publish(&mut dock, |entries| entries[1].windows = vec![11]);
        assert_eq!(answers(&dock), 0, "the splash screen replaced");
        // Closed for good: the icon leaves.
        publish(&mut dock, |entries| {
            entries.pop();
        });
        assert_eq!((dock.close_answers.len(), dock.ghosts.len()), (0, 1));
        dock.ghosts.clear();

        // The same with a starter that is replaced by the application under another key.
        publish(&mut dock, |entries| {
            entries.push(open_entry("stub", false, &[20]));
        });
        publish(&mut dock, |entries| {
            entries.pop();
            entries.push(open_entry("main", false, &[21]));
        });
        assert_eq!(answers(&dock), 0, "the stub gave way");
        assert_eq!(dock.apps.len(), 2);
    }

    /// Everything that derives a width or a position from the list of icons while a ghost closes
    /// up: the content, the capsule the material follows, the handle's span, the centres of
    /// the rest layout (which the wave reads) and the separator agree with each other and with the
    /// row, which holds the slot of the ghost. At the first instant nothing has moved; as the room
    /// closes, the items behind it come forward, one by one, to the places of the state shown.
    #[test]
    fn the_rest_geometry_counts_the_room_of_a_ghost_the_way_the_row_does() {
        for margin in [0., 4.] {
            let build = |entries: Vec<Entry>| {
                let mut dock = test_dock();
                dock.app_response = Some(reference_response());
                dock.theme.margin = margin;
                dock.width = 1_000.;
                dock.sync(entries);
                dock
            };
            let before = vec![
                open_entry("a", true, &[1]),
                open_entry("b", true, &[2]),
                open_entry("c", false, &[3]),
                open_entry("d", false, &[4]),
            ];
            let now = Instant::now();
            let pads = |dock: &Dock| {
                let theme = &dock.theme;
                theme.pad[1] + theme.pad[3] + (theme.frame_widths[1] + theme.frame_widths[3])
            };
            let mut dock = build(before.clone());
            let theme = dock.theme.clone();
            let rest = (
                dock.content_width(),
                dock.centers(),
                dock.content_left(),
                dock.rest_span().unwrap(),
                dock.place(4, dock.separator_at()).1,
            );
            // The row is what the geometry says it is: padding, border and content.
            assert!(close_to(
                dock.capsule_width(&theme, now),
                pads(&dock) + rest.0
            ));
            assert!(close_to(rest.3.1 - rest.3.0, pads(&dock) + rest.0));

            // « c » leaves, between « b » and « d »: the separator stays (« d » is unpinned).
            publish(&mut dock, |entries| {
                entries.remove(2);
            });
            assert_eq!(dock.ghosts.len(), 1);
            let calm = build(vec![
                open_entry("a", true, &[1]),
                open_entry("b", true, &[2]),
                open_entry("d", false, &[4]),
            ]);
            let started = Instant::now();
            // At the first instant nothing has moved.
            dock.refresh_leaving(started);
            assert!(close_to(dock.content_width(), rest.0));
            assert!(close_to(dock.centers()[2], rest.1[3]));
            assert!(close_to(dock.content_left(), rest.2));
            for ms in (0..=400u64).step_by(10) {
                let when = started + std::time::Duration::from_millis(ms);
                dock.refresh_leaving(when);
                let content = dock.content_width();
                // The material, the content and the handle's span are one length.
                assert!(
                    close_to(dock.capsule_width(&theme, when), pads(&dock) + content),
                    "{margin}/{ms} ms: material {} vs content {content}",
                    dock.capsule_width(&theme, when)
                );
                let span = dock.rest_span().unwrap();
                assert!(close_to(span.1 - span.0, pads(&dock) + content));
                // Centred: the capsule's middle does not move (zone 1).
                assert!(close_to((span.0 + span.1) / 2., (rest.3.0 + rest.3.1) / 2.));
                // « a » and « b » stand before the ghost, relative to the content they do not move;
                // « d » comes forward from where it stood to where the state shown puts it.
                let centers = dock.centers();
                assert!(close_to(centers[0], rest.1[0]));
                assert!(close_to(centers[1], rest.1[1]));
                let (from, to) = (rest.1[3], calm.centers()[2]);
                let room = (centers[2] - to) / (from - to);
                assert!(
                    (-1e-3..=1. + 1e-3).contains(&room),
                    "{margin}/{ms} ms: « d » at {} between {to} and {from}",
                    centers[2]
                );
                // The separator stands before the ghost: where it was.
                assert!(close_to(
                    dock.place(3, dock.separator_at()).1.unwrap(),
                    rest.4.unwrap()
                ));
            }
            // Over: exactly the state shown.
            dock.refresh_leaving(started + std::time::Duration::from_millis(500));
            assert!(dock.ghosts.is_empty() && dock.leaving.is_empty());
            assert!(close_to(dock.content_width(), calm.content_width()));
            assert!(close_to(dock.content_left(), calm.content_left()));
            assert_eq!(dock.centers(), calm.centers());
        }
    }

    /// A ghost that stood at the end, and one whose separator went with it: the content is as long
    /// as before when the ghost begins and as the state shown when it is over.
    #[test]
    fn the_rest_geometry_holds_a_ghost_at_the_end_and_the_separator_that_left_with_it() {
        let build = |entries: Vec<Entry>| {
            let mut dock = test_dock();
            dock.app_response = Some(reference_response());
            dock.width = 1_000.;
            dock.sync(entries);
            dock
        };
        let mut dock = build(vec![
            open_entry("a", true, &[1]),
            open_entry("x", false, &[10]),
        ]);
        let before = (dock.content_width(), dock.content_left());
        assert!(dock.separator_at().is_some());
        publish(&mut dock, |entries| {
            entries.pop();
        });
        assert!(dock.ghosts[0].leave.separator, "the separator left with it");
        assert_eq!(dock.separator_at(), None);
        let started = Instant::now();
        dock.refresh_leaving(started);
        assert!(close_to(dock.content_width(), before.0), "{before:?}");
        assert!(close_to(dock.content_left(), before.1));
        let theme = dock.theme.clone();
        let pads = theme.pad[1] + theme.pad[3] + (theme.frame_widths[1] + theme.frame_widths[3]);
        let mut previous = before.0;
        for ms in (0..=400u64).step_by(20) {
            let when = started + std::time::Duration::from_millis(ms);
            dock.refresh_leaving(when);
            assert!(close_to(
                dock.capsule_width(&theme, when),
                pads + dock.content_width()
            ));
            assert!(dock.content_width() <= previous + 1e-3);
            previous = dock.content_width();
        }
        let calm = build(vec![open_entry("a", true, &[1])]);
        assert!(close_to(dock.content_width(), calm.content_width()));
    }

    /// An icon that appears (an application that starts) moves nothing that exists: the geometry is
    /// the one of the state shown at once, there is no room being closed, and the slide of the focus
    /// indicator, which starts from where the previous icon was painted, does not start from a place
    /// the new icon has not been painted at, nor from the place its index had in the old list.
    #[test]
    fn an_icon_that_appears_starts_no_slide_from_a_place_it_never_had() {
        let mut dock = test_dock();
        dock.app_response = Some(reference_response());
        dock.width = 1_000.;
        let focused = |key: &str, id: i64| Entry {
            focused: Some(id),
            ..open_entry(key, true, &[id])
        };
        dock.sync(vec![
            focused("a", 1),
            open_entry("b", true, &[2]),
            open_entry("c", true, &[3]),
        ]);
        let now = Instant::now();
        dock.follow_focus(now);
        // The last frame painted these three.
        dock.painted_keys = vec!["a".into(), "b".into(), "c".into()];
        *dock.slot_centers.borrow_mut() = vec![100., 160., 220.];
        assert!(dock.leaving.is_empty() && dock.ghosts.is_empty());

        // « n » appears in front of the others and takes the focus: nothing to slide from.
        publish(&mut dock, |entries| {
            entries[0].focused = None;
            entries.insert(0, focused("n", 9));
        });
        assert!(dock.ghosts.is_empty() && dock.leaving.is_empty());
        assert_eq!(dock.content_width(), {
            let calm = {
                let mut other = test_dock();
                other.width = 1_000.;
                other.sync(vec![
                    open_entry("n", true, &[9]),
                    open_entry("a", true, &[1]),
                    open_entry("b", true, &[2]),
                    open_entry("c", true, &[3]),
                ]);
                other
            };
            calm.content_width()
        });
        dock.follow_focus(now);
        assert_eq!(dock.focus_slide.dx, 0.);
        assert!(dock.focus_slide.start.is_none());

        // The focus goes on to « c » after « a » had it, with the list changed since the last
        // frame: the slide runs between the places the two were painted at (100 and 220), not
        // between the places their indices have in the new list.
        let mut dock = test_dock();
        dock.width = 1_000.;
        dock.theme.focus.slide_ms = 300.;
        dock.sync(vec![
            focused("a", 1),
            open_entry("b", true, &[2]),
            open_entry("c", true, &[3]),
        ]);
        dock.follow_focus(now);
        dock.painted_keys = vec!["a".into(), "b".into(), "c".into()];
        *dock.slot_centers.borrow_mut() = vec![100., 160., 220.];
        publish(&mut dock, |entries| {
            entries[0].focused = None;
            entries[2].focused = Some(3);
            entries.insert(0, open_entry("n", true, &[9]));
        });
        dock.follow_focus(now);
        assert!(close_to(dock.focus_slide.dx, 100. - 220.));
        assert!(dock.focus_slide.start.is_some());
    }

    /// An application whose state flaps while it starts leaves one ghost at most, and none once it
    /// is back: the icon is never in the row twice.
    #[test]
    fn an_application_that_comes_back_cancels_its_ghost_and_never_leaves_two() {
        let mut dock = test_dock();
        dock.app_response = Some(app_response());
        dock.sync(vec![
            open_entry("a", true, &[1]),
            open_entry("x", false, &[10]),
        ]);

        for round in 0..5 {
            publish(&mut dock, |entries| {
                entries.pop();
            });
            assert_eq!(dock.ghosts.len(), 1, "round {round}: it left");
            publish(&mut dock, |entries| {
                entries.push(open_entry("x", false, &[20 + round]));
            });
            assert!(dock.ghosts.is_empty(), "round {round}: it came back");
        }
        assert_eq!(dock.apps.len(), 2);

        // Two applications leaving one after the other each keep their own ghost, once.
        publish(&mut dock, |entries| {
            entries.pop();
        });
        publish(&mut dock, |entries| {
            entries.pop();
        });
        let keys: Vec<&str> = dock
            .ghosts
            .iter()
            .map(|ghost| ghost.leave.entry.key.as_str())
            .collect();
        assert_eq!(keys, ["x", "a"]);
    }

    /// The row of the capsule holds the slot of an icon that leaves until its neighbours have closed
    /// up, and the material follows it: the capsule is as long as before the close when the ghost
    /// begins, closes up to the length of the state shown, and never jumps.
    #[test]
    fn the_capsule_keeps_the_room_of_a_leaving_icon_and_closes_up_with_it() {
        let mut dock = test_dock();
        dock.app_response = Some(app_response());
        dock.sync(vec![
            open_entry("a", true, &[1]),
            open_entry("b", true, &[2]),
            open_entry("x", true, &[10]),
        ]);
        let theme = dock.theme.clone();
        let now = Instant::now();
        let before = dock.capsule_width(&theme, now);

        publish(&mut dock, |entries| {
            entries.pop();
        });
        assert_eq!(dock.ghosts.len(), 1);
        let started = dock.ghosts[0].leave.clone();
        let at = |ms: u64| now + std::time::Duration::from_millis(ms);
        // The ghost began a moment after `now`: nothing has closed up yet.
        assert!(
            close_to(dock.capsule_width(&theme, at(0)), before),
            "no jump when it starts"
        );
        let settled = {
            let mut calm = test_dock();
            calm.sync(vec![
                open_entry("a", true, &[1]),
                open_entry("b", true, &[2]),
            ]);
            calm.capsule_width(&theme, now)
        };
        assert!(settled < before, "one item less once closed up");
        // Closing up, it only gets shorter, and ends where the state shown puts it.
        let mut previous = before;
        for ms in (0..=500).step_by(20) {
            let width = dock.capsule_width(&theme, at(ms));
            assert!(width <= previous + 1e-3, "{ms} ms: {width} > {previous}");
            previous = width;
        }
        assert!(started.running(at(300)));
        assert!(!started.running(at(500)));
        assert!(close_to(dock.capsule_width(&theme, at(500)), settled));
        // What the slot adds to the row is the room of the item it replaces, the gap included.
        let whole = theme.size() + 2. * theme.margin + theme.gap;
        assert!(close_to(before - settled, whole));
    }

    /// A window that disappears from the state the core publishes deflates the icon that stays: the
    /// whole Deflate for the last window of an application, half of it for one among several.
    #[test]
    fn a_closed_window_deflates_the_icon_that_stays_and_one_among_several_only_halfway() {
        let mut dock = test_dock();
        dock.app_response = Some(reference_response());
        dock.sync(vec![
            open_entry("a", true, &[1, 2]),
            open_entry("b", true, &[3]),
        ]);

        // Nothing closed: the state is shown again, nothing answers.
        publish(&mut dock, |_| {});
        assert!(dock.close_answers.is_empty());

        // One window of « a » closed, another remains: half the Deflate, at its bottom.
        publish(&mut dock, |entries| entries[0].windows = vec![2]);
        assert_eq!(dock.close_answers.len(), 1);
        assert!(dock.ghosts.is_empty(), "the icon stays");
        let bottom = Instant::now() + std::time::Duration::from_millis(180);
        let look = dock.deflated("a", bottom);
        assert!(look.scale > 0.919 && look.scale < 0.93, "{look:?}");
        assert!(look.opacity > 0.75 && look.opacity < 0.78, "{look:?}");
        assert_eq!(
            dock.deflated("b", bottom),
            loof_style::motion::Look::REST.into(),
            "only « a »"
        );

        // The last window of « b » closed: the pinned icon stays and plays the whole Deflate.
        publish(&mut dock, |entries| entries[1].windows = Vec::new());
        assert_eq!(dock.close_answers.len(), 2);
        let look = dock.deflated("b", bottom);
        assert!(look.scale > 0.83 && look.scale < 0.85, "{look:?}");
        assert!(look.opacity > 0.51 && look.opacity < 0.54, "{look:?}");
        assert!(dock.ghosts.is_empty(), "pinned: it stays on the Dock");

        // It is over after 360 ms, and the Dock asks for no more frames.
        assert!(dock.advance(Instant::now()));
        assert!(!dock.advance(Instant::now() + std::time::Duration::from_millis(400)));
        assert!(dock.close_answers.is_empty());
    }

    /// An application that is not pinned leaves the Dock with its last window: its icon stays
    /// drawn where it was while it deflates away, and the room it took closes up.
    #[test]
    fn an_application_that_leaves_with_its_last_window_deflates_away_where_it_stood() {
        let mut dock = test_dock();
        dock.app_response = Some(app_response());
        dock.sync(vec![
            open_entry("a", true, &[1]),
            open_entry("c", false, &[5]),
            open_entry("d", false, &[6]),
        ]);
        assert_eq!(dock.separator_at(), Some(1));

        publish(&mut dock, |entries| {
            entries.remove(1);
        });
        assert_eq!(dock.apps.len(), 2, "the Dock shows the new state at once");
        assert_eq!(dock.ghosts.len(), 1);
        assert!(dock.close_answers.is_empty());
        let ghost = &dock.ghosts[0];
        assert_eq!(ghost.leave.entry.key, "c");
        assert_eq!(
            (ghost.leave.at, ghost.from),
            (1, 1),
            "between « a » and « d »"
        );
        assert!(!ghost.leave.separator, "« d » is still after the separator");
        assert!(dock.advance(Instant::now()), "frames while it closes up");
        let later = Instant::now() + std::time::Duration::from_millis(400);
        assert!(!dock.advance(later));
        assert!(dock.ghosts.is_empty());

        // The last unpinned application: the separator that stood for it goes with it.
        publish(&mut dock, |entries| {
            entries.remove(1);
        });
        assert_eq!(dock.separator_at(), None);
        assert_eq!(dock.ghosts.len(), 1);
        assert_eq!(dock.ghosts[0].leave.entry.key, "d");
        assert!(dock.ghosts[0].leave.separator);
        assert_eq!(dock.ghosts[0].leave.at, 1, "at the end");
    }

    /// Nothing answers a window that closes without the Effect, with its close set to none, with
    /// Windows animations off, on a retracted Dock, while the application is launching, or when the
    /// windows are still alive in a group.
    #[test]
    fn a_closed_window_is_not_answered_when_nothing_would_show_it() {
        let setup = || {
            let mut dock = test_dock();
            dock.app_response = Some(app_response());
            dock.sync(vec![
                open_entry("a", true, &[1, 2]),
                open_entry("c", false, &[5]),
            ]);
            dock
        };
        let closing = |dock: &mut Dock| {
            publish(dock, |entries| {
                entries[0].windows = vec![2];
                entries.remove(1);
            });
            dock.close_answers.len() + dock.ghosts.len()
        };

        assert_eq!(closing(&mut setup()), 2, "the reference");

        let mut dock = setup();
        dock.app_response = None;
        assert_eq!(closing(&mut dock), 0, "no Effect");

        let mut dock = setup();
        let mut effect = app_response();
        effect.close = loof_style::CloseAnimation::None;
        dock.app_response = Some(effect);
        assert_eq!(closing(&mut dock), 0, "close set to none");

        let mut dock = setup();
        dock.reduced_motion = true;
        assert_eq!(closing(&mut dock), 0, "animations off");

        let mut dock = setup();
        dock.hide.hidden = true;
        assert_eq!(closing(&mut dock), 0, "retracted");

        // « a » is launching a second instance: a splash screen comes and goes.
        let mut dock = setup();
        dock.perform(
            DockAction::Launch { key: "a".into() },
            Spot::Rest,
            Instant::now(),
        );
        assert_eq!(closing(&mut dock), 1, "only « c »");
        assert!(dock.close_answers.is_empty());

        // « c » goes into a group, windows alive: it left, nothing closed.
        let mut dock = setup();
        publish(&mut dock, |entries| {
            let c = entries.remove(1);
            let mut tile = group_entry("1", vec![c.clone()]);
            tile.windows.clone_from(&c.windows);
            entries.push(tile);
        });
        assert!(dock.close_answers.is_empty() && dock.ghosts.is_empty());
    }

    /// Every answer to a focus the Effect offers plays on the icon of the application, from the click
    /// to the end of the animation, never beyond 360 ms; the neighbour is left alone, and nothing
    /// plays with the animations of Windows off.
    #[test]
    fn every_focus_animation_answers_the_icon_that_takes_the_focus_and_only_it() {
        use loof_style::FocusAnimation::{Lift, LightUp, Press, Pulse, Ripple};
        for animation in [Press, Pulse, LightUp, Lift, Ripple] {
            let start = Instant::now();
            let mut dock = test_dock();
            dock.sync(vec![
                open_entry("a", true, &[1]),
                open_entry("b", true, &[2]),
            ]);
            dock.app_response = Some(dock_theme::AppResponse {
                focus: animation,
                ..reference_response()
            });
            dock.activate(0, start);
            assert_eq!(dock.focus_answers.len(), 1, "{animation:?}");
            assert_eq!(dock.focus_answers[0].animation, animation);
            let mid = dock.answer_pose("a", after(start, 100));
            assert!(!mid.at_rest(), "{animation:?} is under way");
            assert!(
                dock.answer_pose("b", after(start, 100)).at_rest(),
                "{animation:?}"
            );
            match animation {
                Press => assert!(mid.lift < 0., "sinks toward the edge"),
                Pulse => assert!(mid.grow > 0. && mid.ring.is_none()),
                LightUp => assert!(mid.veil > 0. && mid.lift == 0. && mid.grow == 0.),
                Lift => assert!(mid.lift > 0., "taps up"),
                Ripple => assert!(
                    mid.ring
                        .is_some_and(|ring| ring.outset <= dock.theme.ring_room() + 1e-4)
                ),
                loof_style::FocusAnimation::None => unreachable!(),
            }
            assert!(dock.advance(after(start, 100)), "frames while it plays");
            assert!(
                !dock.advance(after(start, 360)),
                "over within 360 ms: {animation:?}"
            );
            assert!(dock.focus_answers.is_empty());
            assert!(dock.answer_pose("a", after(start, 360)).at_rest());

            dock.reduced_motion = true;
            dock.activate(0, start);
            assert!(
                dock.focus_answers.is_empty(),
                "{animation:?}: animations off"
            );
        }
    }

    /// Every answer to a closed window the Effect offers plays on the icon that stays, whole for the
    /// last window and halfway for one among several, and the application that leaves goes on its
    /// own leg and takes its room away in its own time.
    #[test]
    fn every_close_animation_answers_the_icon_that_stays_and_the_one_that_leaves() {
        use loof_style::CloseAnimation::{Deflate, Dissolve, Fade, ShrinkToDot, Sink};
        for (animation, leg) in [
            (Deflate, 180),
            (Fade, 180),
            (ShrinkToDot, 260),
            (Sink, 220),
            (Dissolve, 300),
        ] {
            let mut dock = test_dock();
            dock.app_response = Some(dock_theme::AppResponse {
                close: animation,
                ..reference_response()
            });
            dock.sync(vec![
                open_entry("a", true, &[1, 2]),
                open_entry("b", true, &[3]),
                open_entry("c", false, &[5]),
            ]);
            publish(&mut dock, |entries| {
                entries[0].windows = vec![2];
                entries[1].windows = Vec::new();
                entries.remove(2);
            });
            assert_eq!(dock.close_answers.len(), 2, "{animation:?}");
            assert!(
                dock.close_answers
                    .iter()
                    .all(|answer| answer.animation == animation)
            );
            assert_eq!(dock.ghosts.len(), 1, "{animation:?}: « c » leaves");
            let ghost = &dock.ghosts[0];
            assert_eq!(ghost.leave.animation, animation);
            let now = Instant::now();
            let pose = |ms: u64| ghost.leave.pose(now + std::time::Duration::from_millis(ms));
            let gone = pose(leg + 20);
            assert!(
                gone.gone(),
                "{animation:?}: gone at the end of its leg ({leg} ms)"
            );
            // The half answer of « a » is milder than the whole one of « b ».
            let bottom = |key: &str| {
                (0..=42)
                    .map(|step| {
                        dock.answer_pose(key, now + std::time::Duration::from_millis(step * 10))
                    })
                    .map(|pose| {
                        (1. - pose.scale)
                            + (1. - pose.opacity)
                            + pose.lift.abs() / 10.
                            + pose.dissolved
                    })
                    .fold(0., f32::max)
            };
            assert!(bottom("b") > bottom("a") * 1.3, "{animation:?}");
            assert!(dock.advance(now));
            assert!(!dock.advance(now + std::time::Duration::from_millis(600)));
            assert!(dock.close_answers.is_empty() && dock.ghosts.is_empty());
        }
    }

    /// An Effect whose launch, focus and close are all none answers none of them, and follows no
    /// arrival of applications; one that answers any of the three does.
    #[test]
    fn an_effect_that_only_unpins_follows_no_arrival_and_answers_nothing_else() {
        let none = dock_theme::AppResponse {
            launch: loof_style::LaunchAnimation::None,
            focus: loof_style::FocusAnimation::None,
            close: loof_style::CloseAnimation::None,
            ..reference_response()
        };
        let mut dock = test_dock();
        dock.sync(vec![open_entry("a", true, &[1])]);
        dock.listed = true;
        dock.app_response = Some(none);
        assert!(!dock.tracks_arrivals());
        assert_eq!(dock.press_plan(0), Err("focus is none"));
        assert_eq!(dock.launch_refusal("a"), Some("launch is none"));
        assert_eq!(dock.closures_unwatched(), Some("close is none"));
        for change in [
            dock_theme::AppResponse {
                launch: loof_style::LaunchAnimation::Bounce,
                ..none
            },
            dock_theme::AppResponse {
                focus: loof_style::FocusAnimation::Lift,
                ..none
            },
            dock_theme::AppResponse {
                close: loof_style::CloseAnimation::Fade,
                ..none
            },
        ] {
            dock.app_response = Some(change);
            assert!(dock.tracks_arrivals(), "{change:?}");
        }
        dock.reduced_motion = true;
        assert!(!dock.tracks_arrivals());
    }
}

/// Replays of the states the core publishes while applications start and close.
#[cfg(test)]
#[path = "dock_sequences.rs"]
mod sequences;

/// The liquid the items float on (the Effect Liquid), replayed with the time supplied.
#[cfg(test)]
#[path = "dock_liquid_tests.rs"]
mod liquid_tests;

/// The hill of the outline as the Effect Dock organic motion sets it.
#[cfg(test)]
#[path = "dock_hill_tests.rs"]
mod hill_tests;

/// The row as GPUI lays it out and paints it, while an icon leaves.
#[cfg(test)]
#[path = "dock_render.rs"]
mod render_tests;

/// The sweep that welcomes Carve and its quiet outline, on a real Dock and Status bar.
#[cfg(test)]
#[path = "carve_sweep_harness.rs"]
mod carve_sweep_harness;

/// Pick on a real Dock: latency of the outline, clicks taken or let through.
#[cfg(test)]
#[path = "pick_latency.rs"]
mod pick_latency;

/// The object Carve has selected, brought out on a real Dock and Status bar.
#[cfg(test)]
#[path = "carve_focus_harness.rs"]
mod carve_focus_harness;

/// The trace of what the Dock receives and draws (`LOOF_DOCK_TRACE`).
#[path = "dock_trace.rs"]
mod trace;

/// The contrast chosen for an icon reaches its images, and two applications that share a file keep
/// their own.
#[cfg(test)]
mod icon_contrast_tests {
    use super::tests::{ROUTE, entry, group_entry, menu_with, path_entry};
    use super::*;
    use loof_style::Rgba;

    /// A Dock whose tiles are light, over the icons of the captures, with the Theme's adaptive
    /// contrast on or off.
    fn light_dock(adaptive: bool) -> Dock {
        let mut dock = tests::test_dock();
        dock.icons = crate::theme_captures::icons();
        dock.theme.fill = Rgba::new(0.91, 0.86, 0.82, 1.);
        dock.theme.background = Rgba::new(0.91, 0.86, 0.82, 1.);
        dock.theme.text = Rgba::new(0.25, 0.21, 0.19, 1.);
        dock.icon_filter = adaptive
            .then(|| application_icon_filter(&loof_style::dock::defaults(), &dock.theme))
            .flatten();
        assert_eq!(dock.icon_filter.is_some(), adaptive, "the defaults are on");
        dock
    }

    fn rest(images: &Option<Rc<Images>>) -> Vec<u8> {
        images.as_ref().expect("built").rest.bytes().to_vec()
    }

    #[test]
    fn two_applications_sharing_a_file_get_one_image_each_for_their_choice() {
        let mut dock = light_dock(false);
        let url = crate::theme_captures::icon("white");
        let key = |contrast| (url.clone(), contrast);
        let auto = dock.images(&key(IconContrast::Auto));
        let inverted = dock.images(&key(IconContrast::Inverted));
        let original = dock.images(&key(IconContrast::Original));
        // The switch is off: Auto and Original leave the white icon white on the light tile, and
        // Inverted redraws it in the ink, even so.
        assert_eq!(rest(&auto), rest(&original));
        assert_ne!(rest(&auto), rest(&inverted));
        assert_eq!(dock.loaded.len(), 3, "one entry for each (file, choice)");
        // The same file, each its own entry: a second look finds each where it was left.
        assert_eq!(
            rest(&dock.images(&key(IconContrast::Inverted))),
            rest(&inverted)
        );
    }

    #[test]
    fn original_wins_over_a_switch_that_is_on_and_auto_follows_it() {
        let mut dock = light_dock(true);
        let url = crate::theme_captures::icon("white");
        let key = |contrast| (url.clone(), contrast);
        let auto = dock.images(&key(IconContrast::Auto));
        let original = dock.images(&key(IconContrast::Original));
        let inverted = dock.images(&key(IconContrast::Inverted));
        assert_ne!(rest(&auto), rest(&original), "Auto redraws, Original never");
        assert_eq!(
            rest(&auto),
            rest(&inverted),
            "the white icon fades: both redraw it"
        );
        let untouched =
            load_icon(&dock.icons, &url, rest_side(&dock), None).expect("the file itself");
        assert_eq!(rest(&original), untouched.bytes().to_vec());
    }

    fn rest_side(dock: &Dock) -> u32 {
        (dock.theme.icon * dock.scale).round().max(1.) as u32
    }

    #[test]
    fn the_look_asks_for_one_build_per_file_and_choice() {
        let dock = light_dock(false);
        let look = dock.icon_look();
        let url = crate::theme_captures::icon("black");
        let mut entry = tests::entry("a", true, 0);
        entry.icon = Some(url.clone());
        let mut other = entry.clone();
        other.key = "b".into();
        other.contrast = IconContrast::Inverted;
        let missing = look.missing(&[entry.clone(), other.clone()]);
        // A black icon: Auto gives the file as it is, Inverted a redrawn one.
        assert!(missing.contains(&(url.clone(), IconContrast::Inverted)));
        look.build(&missing);
        assert!(look.missing(&[entry, other]).is_empty());
    }

    #[test]
    fn a_group_tile_draws_each_application_with_its_own_choice() {
        let mut dock = light_dock(false);
        let url = crate::theme_captures::icon("white");
        let auto = dock.mini(&(url.clone(), IconContrast::Auto)).expect("mini");
        let inverted = dock.mini(&(url, IconContrast::Inverted)).expect("mini");
        assert_ne!(auto.rest.bytes(), inverted.rest.bytes());
        assert_ne!(auto.lifted.bytes(), inverted.lifted.bytes());
        assert_eq!(dock.minis.len(), 2);
    }

    #[test]
    fn the_previews_are_the_real_renderings_of_the_three_choices() {
        let dock = light_dock(false);
        let url = crate::theme_captures::icon("white");
        let previews = contrast_previews(dock.icons_dir(), &url, 32, dock.preview_ground())
            .expect("the file is there");
        // The switch is off: Auto shows what the Dock shows, Original the file, Inverted the redraw.
        assert_eq!(previews.auto.bytes(), previews.original.bytes());
        assert_ne!(previews.auto.bytes(), previews.inverted.bytes());
        let on_the_tile = load_icon(
            dock.icons_dir(),
            &url,
            32,
            IconFilter::for_choice(None, IconContrast::Inverted, tile_ground(&dock.theme)).as_ref(),
        )
        .unwrap();
        assert_eq!(
            previews.of(IconContrast::Inverted).bytes(),
            on_the_tile.bytes()
        );
        // A file that is not in the cache gives nothing.
        let none = "https://loof.icons/none.png";
        assert!(contrast_previews(dock.icons_dir(), none, 32, dock.preview_ground()).is_none());
    }

    #[test]
    fn the_command_for_a_choice_is_the_one_the_core_reads() {
        let (method, params) = icon_contrast_command("c:\\a.exe", IconContrast::Original);
        assert_eq!(method, "dock.icon_contrast");
        assert_eq!(
            params,
            serde_json::json!({ "app_key": "c:\\a.exe", "contrast": "original" })
        );
        let (_, params) = icon_contrast_command("k", IconContrast::Auto);
        assert_eq!(params["contrast"], "auto");
    }

    // ── The `Icon` line of the menu ──

    fn icon_menu() -> IconMenu {
        IconMenu {
            icons: PathBuf::from("icons"),
            ground: PreviewGround {
                filter: None,
                ground: crate::icon_filter::Ground {
                    background: loof_style::Rgba::new(0.1, 0.1, 0.1, 1.),
                    text: loof_style::Rgba::new(0.9, 0.9, 0.9, 1.),
                },
            },
        }
    }

    fn with_icon(mut context: MenuContext) -> MenuContext {
        context.icon = Some(icon_menu());
        context
    }

    /// The item as the Dock holds it when its icon is there: an icon URL, and the choice made.
    fn with_icon_of(mut entry: Entry, contrast: IconContrast) -> Entry {
        entry.icon = Some("https://loof.icons/a.png".to_owned());
        entry.contrast = contrast;
        entry
    }

    /// The `Icon` submenu of `entries`, if any: the choice it says, and its row of tiles.
    fn icon_line(
        entries: &[crate::popup::MenuEntry],
    ) -> Option<(Option<&str>, &crate::popup::Tiles)> {
        entries.iter().find_map(|entry| match entry {
            crate::popup::MenuEntry::Submenu {
                label,
                value,
                entries,
            } if label == ICON => match entries.as_slice() {
                [crate::popup::MenuEntry::Tiles(tiles)] => Some((value.as_deref(), tiles)),
                other => panic!("the submenu holds one row of tiles, not {other:?}"),
            },
            _ => None,
        })
    }

    #[test]
    fn the_icon_line_sits_above_manage_applications_and_holds_the_three_contrast_tiles() {
        let app = with_icon_of(entry("c:\\a.exe", true, 1), IconContrast::Auto);
        let context = with_icon(menu_with(Some(ROUTE), false));
        let entries = menu_entries(&app, None, &context);
        // Separator, Icon, Manage applications…: the line is the last of the application's own.
        let [
            ..,
            crate::popup::MenuEntry::Separator,
            icon,
            crate::popup::MenuEntry::Action { label, .. },
        ] = entries.as_slice()
        else {
            panic!("a separator, the Icon line, then Manage: {entries:?}");
        };
        assert_eq!(label, MANAGE_APPLICATIONS);
        assert!(matches!(icon, crate::popup::MenuEntry::Submenu { label, .. } if label == ICON));
        // In Auto the line says no choice; the tiles are Auto, Inverted, Original, Auto chosen.
        let (value, tiles) = icon_line(&entries).expect("the line");
        assert_eq!(value, None);
        assert_eq!(tiles.title, "Contrast");
        assert_eq!(
            tiles
                .tiles
                .iter()
                .map(|tile| tile.label.as_str())
                .collect::<Vec<_>>(),
            ["Auto", "Inverted", "Original"]
        );
        assert_eq!(tiles.chosen, 0);
        // A click on a tile gives the application, by its key, that choice (Auto removes it).
        for (tile, choice) in tiles.tiles.iter().zip(["auto", "inverted", "original"]) {
            assert_eq!(
                tile.commands,
                [(
                    "dock.icon_contrast",
                    serde_json::json!({ "app_key": "c:\\a.exe", "contrast": choice })
                )]
            );
        }
        // The tiles lie on the ground of the surface that opened the menu.
        assert_eq!(tiles.ground, icon_menu().ground.ground.background);
        assert!(tiles.pictures.is_some());
    }

    #[test]
    fn outside_auto_the_line_says_the_choice_and_the_tile_is_marked() {
        let context = with_icon(menu_with(Some(ROUTE), false));
        for (contrast, value, chosen) in [
            (IconContrast::Inverted, "Inverted", 1),
            (IconContrast::Original, "Original", 2),
        ] {
            let app = with_icon_of(entry("a", true, 1), contrast);
            let entries = menu_entries(&app, None, &context);
            let (shown, tiles) = icon_line(&entries).expect("the line");
            assert_eq!(shown, Some(value));
            assert_eq!(tiles.chosen, chosen);
        }
    }

    #[test]
    fn the_icon_line_is_there_for_every_item_with_an_icon_of_its_own() {
        let with = with_icon(menu_with(Some(ROUTE), false));
        // A pinned application, a window that is not pinned, a pinned one with no window.
        for app in [
            entry("a", true, 1),
            entry("b", false, 1),
            entry("c", true, 0),
        ] {
            let app = with_icon_of(app, IconContrast::Auto);
            assert!(icon_line(&menu_entries(&app, None, &with)).is_some());
        }
        // In a group's Flyout.
        let in_group = with_icon(menu_with(Some(ROUTE), true));
        let app = with_icon_of(entry("a", true, 1), IconContrast::Auto);
        assert!(icon_line(&menu_entries(&app, None, &in_group)).is_some());
        // A pinned file or folder: its key is its path.
        for (key, kind) in [
            ("C:\\Docs", EntryKind::Folder),
            ("C:\\notes.txt", EntryKind::File),
        ] {
            let item = with_icon_of(path_entry(key, kind), IconContrast::Original);
            let entries = menu_entries(&item, None, &with);
            let (value, tiles) = icon_line(&entries).expect("the line");
            assert_eq!(value, Some("Original"));
            assert_eq!(tiles.tiles[1].commands[0].1["app_key"], key);
            let [.., crate::popup::MenuEntry::Separator, _, last] = entries.as_slice() else {
                panic!("{entries:?}");
            };
            assert!(
                matches!(last, crate::popup::MenuEntry::Action { label, .. } if label == MANAGE_APPLICATIONS)
            );
        }
        // A list of the running applications only (no pinning, no route to manage): the line
        // stays, after a separator.
        let running = with_icon(MenuContext {
            allow_pin: false,
            ..menu_with(None, false)
        });
        let app = with_icon_of(entry("a", false, 1), IconContrast::Auto);
        let entries = menu_entries(&app, None, &running);
        assert!(icon_line(&entries).is_some());
        let [
            ..,
            crate::popup::MenuEntry::Separator,
            crate::popup::MenuEntry::Submenu { .. },
        ] = entries.as_slice()
        else {
            panic!("{entries:?}");
        };
        // The Bar builds its menus through the same function.
        let entries = menu_entries_on(PinHome::StatusBar, &app, None, &running);
        assert!(icon_line(&entries).is_some());
    }

    #[test]
    fn there_is_no_icon_line_where_there_is_nothing_to_choose() {
        let with = with_icon(menu_with(Some(ROUTE), false));
        // No icon of its own: the letter that stands for the application has no contrast.
        let letter = entry("a", true, 1);
        assert!(icon_line(&menu_entries(&letter, None, &with)).is_none());
        // Windows of unidentified applications share a key: they share no choice.
        let unknown = with_icon_of(entry(UNKNOWN_APP_KEY, false, 1), IconContrast::Auto);
        assert!(icon_line(&menu_entries(&unknown, None, &with)).is_none());
        // A group has no icon of its own: its tile menu is its own, and the entry itself says no.
        let group = with_icon_of(
            group_entry("1", vec![entry("a", true, 0)]),
            IconContrast::Auto,
        );
        assert!(icon_line(&crate::dock_group::group_menu(&group, Some(ROUTE))).is_none());
        assert!(icon_line(&menu_entries(&group, None, &with)).is_none());
        // A surface that does not say what its icons lie on offers no line, and its menu is what it
        // was: Manage applications… still ends it.
        let app = with_icon_of(entry("a", true, 1), IconContrast::Auto);
        let plain = menu_entries(&app, None, &menu_with(Some(ROUTE), false));
        assert!(icon_line(&plain).is_none());
        assert!(matches!(
            plain.as_slice(),
            [
                ..,
                crate::popup::MenuEntry::Separator,
                crate::popup::MenuEntry::Action { .. }
            ]
        ));
    }
}

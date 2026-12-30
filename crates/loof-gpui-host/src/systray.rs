//! Notification area shared by the Bar and the Dock (`renderDockSystray`): pinned ones always
//! visible, the rest behind a chevron, unfolded inline (animated width and opacity) or opened in a
//! Flyout. The notification area is a global Windows state: the two surfaces share the
//! snapshot, the order, the pins and the commands; only the layout differs.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, mpsc::Sender},
    time::Instant,
};

use gpui::{
    AnyElement, Bounds, Context, MouseButton, Pixels, SharedString, Window, canvas, div, img,
    point, prelude::*, px,
};
use loof_ipc::systray::SystrayIcon;
use loof_style::{Rgba, Style};
use serde_json::{Value, json};

use crate::args::Edge;
use crate::bar::{TRAY_CELL, TRAY_ICON};
use crate::core_link::Command;
use crate::dock::{CubicBezier, EdgeLayout, Transformed, Transition};
use crate::icon_filter::IconFilter;

/// Options of the `systray` module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Chevron after the icons (`chevron_position = "end"`); before by default (`"start"`).
    pub chevron_end: bool,
    /// The rest stays unfolded in the surface (`overflow_mode = "inline"`, default), otherwise in a
    /// Flyout.
    pub inline: bool,
    /// Stays folded at opening (`collapsed`, default true).
    pub collapsed: bool,
    /// Arrangement of the hidden icons in the Flyout (`flyout_layout`).
    pub layout: Layout,
    /// Alignment of the Flyout on the chevron (`alignment`, end by default).
    pub align: crate::popup::Align,
}

impl Options {
    pub fn parse(options: &Value) -> Self {
        Self {
            chevron_end: options.get("chevron_position").and_then(Value::as_str) == Some("end"),
            inline: options.get("overflow_mode").and_then(Value::as_str) != Some("flyout"),
            collapsed: options.get("collapsed").and_then(Value::as_bool) != Some(false),
            layout: Layout::parse(options),
            align: crate::popup::Align::from_options(options, crate::popup::Align::End),
        }
    }
}

/// Icons per row of the Flyout grid by default (`flyout_columns`), and its bounds.
const FLYOUT_COLUMNS: usize = 6;
const FLYOUT_COLUMNS_RANGE: (usize, usize) = (2, 8);
/// Width of a row of the Flyout list: icon, tooltip and pin button.
const LIST_ROW: f32 = 246.;
/// Rows of the Flyout list before it takes a second column.
const LIST_CAP_ROWS: usize = 12;
/// Tray images kept before those of the icons no longer shown are let go. A notification
/// area of twenty icons, each on the surface, in the Flyout and at the size of its menu, holds
/// sixty; the rest is room for the pictures an animated icon cycles through.
const MAX_TRAY_IMAGES: usize = 128;

/// What the Flyout list does with more icons than fit (`list_overflow`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overflow {
    /// A row more per icon, up to the screen edge.
    #[default]
    Grow,
    /// One column, two beyond [`LIST_CAP_ROWS`] icons.
    Columns,
}

/// Arrangement of the hidden icons in the Flyout. Every layout is a grid of places read row
/// by row: the strip is a grid of one row or one column, the list a column of wide places.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    /// Icons only, `columns` per row at most (`flyout_columns`).
    Grid { columns: usize },
    /// One row per icon: the icon, the first line of its tooltip and a pin button.
    List { overflow: Overflow },
    /// A single row, or a single column (`strip_orientation = "vertical"`).
    Strip { vertical: bool },
}

impl Default for Layout {
    fn default() -> Self {
        Self::Grid {
            columns: FLYOUT_COLUMNS,
        }
    }
}

/// The places of a Flyout cut for some icons: its columns and its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    columns: usize,
    rows: usize,
}

impl Layout {
    fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        match text("flyout_layout") {
            Some("list") => Self::List {
                overflow: match text("list_overflow") {
                    Some("columns") => Overflow::Columns,
                    _ => Overflow::Grow,
                },
            },
            Some("strip") => Self::Strip {
                vertical: text("strip_orientation") == Some("vertical"),
            },
            _ => Self::Grid {
                columns: options
                    .get("flyout_columns")
                    .and_then(Value::as_u64)
                    .map_or(FLYOUT_COLUMNS, |columns| {
                        (columns as usize).clamp(FLYOUT_COLUMNS_RANGE.0, FLYOUT_COLUMNS_RANGE.1)
                    }),
            },
        }
    }

    /// Places for `count` icons when `fit` rows of them fit the screen. Only the list in two
    /// columns depends on it: it takes its second column past the smaller of [`LIST_CAP_ROWS`] and
    /// what fits. The window always has all the rows; it never scrolls.
    fn plan(self, count: usize, fit: usize) -> Plan {
        let count = count.max(1);
        let flat = |columns: usize| Plan {
            columns,
            rows: count.div_ceil(columns),
        };
        match self {
            Self::Grid { columns } => flat(count.min(columns.max(1))),
            Self::Strip { vertical: true }
            | Self::List {
                overflow: Overflow::Grow,
            } => flat(1),
            Self::Strip { vertical: false } => flat(count),
            Self::List {
                overflow: Overflow::Columns,
            } => flat(if count > LIST_CAP_ROWS.min(fit.max(1)) {
                2
            } else {
                1
            }),
        }
    }

    /// Width and height of a place: a row of the list, else a square cell.
    fn cell(self) -> (f32, f32) {
        match self {
            Self::List { .. } => (LIST_ROW, TRAY_CELL),
            _ => (TRAY_CELL, TRAY_CELL),
        }
    }

    /// The places run down a single column: a gesture reads them along y.
    fn vertical(self, plan: Plan) -> bool {
        match self {
            Self::List { .. } => plan.columns == 1,
            Self::Strip { vertical } => vertical,
            Self::Grid { .. } => false,
        }
    }

    fn is_list(self) -> bool {
        matches!(self, Self::List { .. })
    }
}

/// Rows of `row` px that fit `room` px of height, around a frame whose top and bottom insets take
/// `inset` px together.
fn rows_fitting(room: f32, inset: f32, row: f32) -> usize {
    (((room - inset) / row).floor().max(1.)) as usize
}

/// Dimensions and colors of the host surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// Side of an icon cell.
    pub size: f32,
    pub icon: f32,
    pub gap: f32,
    pub radius: f32,
    /// Background and optional outline on hover.
    pub hover: Rgba,
    pub outline: Option<Rgba>,
    /// Chevron: minimum width and height; line: height.
    pub chevron_min: f32,
    pub chevron_height: f32,
    pub rule_height: f32,
    /// Popups anchored to the window's edge (Bar) rather than to the button's (Dock).
    pub window_edge: bool,
    /// Chevron.
    pub muted: Rgba,
    /// Line between the pinned ones and the unfolded rest.
    pub hairline: Rgba,
    /// Screen edge of the host surface: popups open away from it, and down a side the area
    /// stacks its icons in a column.
    pub side: Edge,
    /// Insertion bar without Effect (`.drag-ins`: `currentColor` at .55).
    pub indicator: Rgba,
    /// Effect gloof-systray-organic-drag, if it is active on the surface.
    pub motion: Option<DragMotion>,
    /// The area is already painted above its surface (a deferred capsule): its ghost and its
    /// insertion bar are plain children painted last, a nested deferred draw would be lost.
    pub raised: bool,
    /// The most a wave of the surface magnifies a cell: the icons are rasterized for it.
    /// One on a surface without a wave.
    pub peak: f32,
    /// The wind of this frame over the surface (Windy): the icons and the chevron lean with
    /// it, each where it stands. Calm on a surface that does not lean them.
    pub wind: crate::wind_lean::Gust,
}

/// Parameters of the gloof-systray-organic-drag Effect (`module.systray.drag`): pickup, neighbors,
/// insertion bar, drop path and landing bounce.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragMotion {
    pub pickup_scale: f32,
    pub ghost_background: Rgba,
    pub ghost_radius: f32,
    pub lift_ms: f32,
    pub drop_ms: f32,
    pub drop_arc: f32,
    pub neighbor_ms: f32,
    pub landing_ms: f32,
    pub bounce_scale: f32,
    pub glow_color: Rgba,
    pub glow: f32,
    pub indicator_color: Rgba,
    pub indicator_glow: f32,
    pub insertion_ms: f32,
}

impl DragMotion {
    /// The Effect declares all its parameters when it is active; otherwise there is no movement.
    pub fn from_style(style: &Style) -> Option<Self> {
        use loof_registry::ids::{
            EFFECTS_SYSTRAY_DRAG_DROP_ARC as DROP_ARC,
            EFFECTS_SYSTRAY_DRAG_DROP_DURATION_MS as DROP_DURATION_MS,
            EFFECTS_SYSTRAY_DRAG_GHOST_BACKGROUND as GHOST_BACKGROUND,
            EFFECTS_SYSTRAY_DRAG_GHOST_RADIUS as GHOST_RADIUS,
            EFFECTS_SYSTRAY_DRAG_INDICATOR_COLOR as INDICATOR_COLOR,
            EFFECTS_SYSTRAY_DRAG_INDICATOR_GLOW as INDICATOR_GLOW,
            EFFECTS_SYSTRAY_DRAG_INSERTION_DURATION_MS as INSERTION_DURATION_MS,
            EFFECTS_SYSTRAY_DRAG_LANDING_BOUNCE_SCALE as LANDING_BOUNCE_SCALE,
            EFFECTS_SYSTRAY_DRAG_LANDING_DURATION_MS as LANDING_DURATION_MS,
            EFFECTS_SYSTRAY_DRAG_LANDING_GLOW as LANDING_GLOW,
            EFFECTS_SYSTRAY_DRAG_LANDING_GLOW_COLOR as LANDING_GLOW_COLOR,
            EFFECTS_SYSTRAY_DRAG_LIFT_DURATION_MS as LIFT_DURATION_MS,
            EFFECTS_SYSTRAY_DRAG_NEIGHBOR_DURATION_MS as NEIGHBOR_DURATION_MS,
            EFFECTS_SYSTRAY_DRAG_PICKUP_SCALE as PICKUP_SCALE,
        };
        let number = |id: &str| match style.get(id) {
            Some(loof_style::Value::Number(value)) | Some(loof_style::Value::Length(value)) => {
                Some(value.max(0.))
            }
            _ => None,
        };
        let color = |id: &str| match style.get(id) {
            Some(loof_style::Value::Color(value)) => Some(value),
            _ => None,
        };
        Some(Self {
            pickup_scale: number(PICKUP_SCALE)?,
            ghost_background: color(GHOST_BACKGROUND)?,
            ghost_radius: number(GHOST_RADIUS)?,
            lift_ms: number(LIFT_DURATION_MS)?,
            drop_ms: number(DROP_DURATION_MS)?,
            drop_arc: number(DROP_ARC)?,
            neighbor_ms: number(NEIGHBOR_DURATION_MS)?,
            landing_ms: number(LANDING_DURATION_MS)?,
            bounce_scale: number(LANDING_BOUNCE_SCALE)?,
            glow_color: color(LANDING_GLOW_COLOR)?,
            glow: number(LANDING_GLOW)?,
            indicator_color: color(INDICATOR_COLOR)?,
            indicator_glow: number(INDICATOR_GLOW)?,
            insertion_ms: number(INSERTION_DURATION_MS)?,
        })
    }

    /// Pickup (`gloof-systray-drag-lift`): scale and opacity of the ghost at `elapsed` ms.
    fn lift(&self, elapsed: f32) -> (f32, f32) {
        let progress = if self.lift_ms > 0. {
            EMPHASIS.ease(elapsed / self.lift_ms)
        } else {
            1.
        };
        (
            lerp(0.92, self.pickup_scale, progress),
            lerp(0.5, 1., progress),
        )
    }

    /// Landing (`gloof-systray-drag-land`): scale, opacity and halo intensity at `elapsed` ms;
    /// the easing applies to each keyframe interval, as in CSS.
    fn landing(&self, elapsed: f32) -> (f32, f32, f32) {
        let t = if self.landing_ms > 0. {
            (elapsed / self.landing_ms).clamp(0., 1.)
        } else {
            1.
        };
        if t < LAND_PEAK {
            let p = LAND.ease(t / LAND_PEAK);
            (lerp(self.pickup_scale, self.bounce_scale, p), 1., p)
        } else {
            let p = LAND.ease((t - LAND_PEAK) / (1. - LAND_PEAK));
            (lerp(self.bounce_scale, 1., p), 1. - p, 1. - p)
        }
    }
}

fn lerp(from: f32, to: f32, progress: f32) -> f32 {
    from + (to - from) * progress
}

/// Pickup and insertion bar: `cubic-bezier(.2,.8,.3,1)`.
const EMPHASIS: CubicBezier = CubicBezier(0.2, 0.8, 0.3, 1.);
/// Neighbors: `cubic-bezier(.2,.85,.25,1)`.
const NEIGHBOR: CubicBezier = CubicBezier(0.2, 0.85, 0.25, 1.);
/// Drop path: `cubic-bezier(.2,.8,.25,1)`.
const FLIGHT: CubicBezier = CubicBezier(0.2, 0.8, 0.25, 1.);
/// Landing: `cubic-bezier(.16,.9,.3,1)`, bounce peak at 55%.
const LAND: CubicBezier = CubicBezier(0.16, 0.9, 0.3, 1.);
const LAND_PEAK: f32 = 0.55;

fn elapsed_ms(since: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(since).as_secs_f32() * 1000.
}

/// Unfolding of the rest: `max-width .28s cubic-bezier(.2,.8,.3,1)`.
const REVEAL_MS: f32 = 280.;
const REVEAL: CubicBezier = CubicBezier(0.2, 0.8, 0.3, 1.);
/// Chevron: `min-width: calc(size * .55)`, 12 px glyph and 3 px on each side.
const CHEVRON: f32 = 12.;
/// Line: 1 px and 3 px on each side.
const HAIRLINE: f32 = 7.;

/// Pinned applications in their order, without duplicates (`systrayPinnedApps`). The product's
/// control icon appears there like the others: the core pins it once, the user then folds or
/// moves it.
pub fn pinned_apps(pinned: &[String]) -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    for app in pinned {
        if !app.is_empty() && !apps.contains(app) {
            apps.push(app.clone());
        }
    }
    apps
}

/// Pinned icons, in pin order, then those of the rest (`systrayPinnedIcons`).
pub fn split(icons: &[SystrayIcon], pinned: &[String]) -> (Vec<SystrayIcon>, Vec<SystrayIcon>) {
    let apps = pinned_apps(pinned);
    let mut shown: Vec<SystrayIcon> = Vec::new();
    for app in &apps {
        shown.extend(icons.iter().filter(|icon| &icon.app == app).cloned());
    }
    let hidden = icons
        .iter()
        .filter(|icon| !apps.contains(&icon.app))
        .cloned()
        .collect();
    (shown, hidden)
}

/// Order key of an icon: its own, otherwise that of its application.
fn order_key(icon: &SystrayIcon) -> &str {
    if icon.order_key.is_empty() {
        &icon.app
    } else {
        &icon.order_key
    }
}

/// Persisted order after dropping `source` in front of `before` (`systrayIconOrderAfterDrop`).
pub fn order_after_drop(icons: &[SystrayIcon], source: &str, before: Option<&str>) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for icon in icons {
        let key = order_key(icon);
        if !key.is_empty() && key != source && !keys.iter().any(|k| k == key) {
            keys.push(key.to_owned());
        }
    }
    let at = before
        .and_then(|before| keys.iter().position(|key| key == before))
        .unwrap_or(keys.len());
    keys.insert(at, source.to_owned());
    keys
}

/// Gesture on an icon: pressed, then moved beyond the threshold.
#[derive(Clone, Debug)]
struct Drag {
    id: String,
    app: String,
    key: String,
    start: (f32, f32),
    pointer: (f32, f32),
    /// Offset of the pointer from the corner of the grabbed icon, and side of its cell.
    grab: (f32, f32),
    size: f32,
    live: bool,
    /// Targeted group (pinned or rest) and icon in front of which to drop.
    pins: bool,
    before: Option<String>,
    /// Start of the gesture: the pickup animates from this instant.
    lifted: Instant,
    /// Released: start of the path and corner of the ghost at release.
    settle: Option<(Instant, (f32, f32))>,
}

/// Movement threshold that turns a press into a gesture (`grabSort`, 5 px).
const DRAG_THRESHOLD: f32 = 5.;
/// Gap between the surface and its Flyout, like `systray_overflow_request`.
const FLYOUT_GAP: f32 = 6.;

/// Grid of the Flyout open on the area, in the frame of reference of the surface window: a gesture
/// there targets a cell as in a row, from one window to the other.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    /// Popup that carries it: the grid only holds as long as it is open.
    popup: u64,
    /// Corner and size of the Flyout window.
    frame: (f32, f32, f32, f32),
    /// Margin of the frame around the cells: top, right, bottom, left.
    inset: [f32; 4],
    columns: usize,
    rows: usize,
    /// Width and height of a place, and whether the places run down a single column.
    cell: (f32, f32),
    vertical: bool,
    /// Places the window is cut for: the hidden icons at its opening, plus the one a gesture from
    /// the surface carries in.
    fits: usize,
}

impl Grid {
    fn origin(&self) -> (f32, f32) {
        (self.frame.0 + self.inset[3], self.frame.1 + self.inset[0])
    }

    /// Length of a place along the unrolled row.
    fn step(&self) -> f32 {
        if self.vertical {
            self.cell.1
        } else {
            self.cell.0
        }
    }

    /// Does the pointer target the Flyout: its window, and the gap that separates it from the
    /// surface?
    fn contains(&self, x: f32, y: f32) -> bool {
        let (left, top, width, height) = self.frame;
        (left - FLYOUT_GAP..left + width + FLYOUT_GAP).contains(&x)
            && (top - FLYOUT_GAP..top + height + FLYOUT_GAP).contains(&y)
    }

    /// Corner of the cell of rank `index`, in the grid.
    fn cell(&self, index: usize) -> (f32, f32) {
        let columns = self.columns.max(1);
        (
            (index % columns) as f32 * self.cell.0,
            (index / columns) as f32 * self.cell.1,
        )
    }

    /// Abscissa of the pointer on the grid unrolled into a single row: the targeted slot is read
    /// there as in a row of the surface (`resting_before`), each slot counting `step`. Down a
    /// single column, the row is the column itself, read along y.
    fn unrolled(&self, x: f32, y: f32) -> f32 {
        let (left, top) = self.origin();
        let (width, height) = self.cell;
        let rows = self.rows.max(1) as f32;
        if self.vertical {
            return (y - top).clamp(0., rows * height - 0.5);
        }
        let length = self.columns.max(1) as f32 * width;
        let row = ((y - top) / height).floor().clamp(0., rows - 1.);
        row * length + (x - left).clamp(0., length - 0.5)
    }

    /// Corner of the icon of rank `index` among those at rest: the drop slot at `slot` shifts
    /// the following ones, which slide (`opened` from 0 to 1) from the layout of the vacated slot
    /// `left`.
    fn resting(
        &self,
        index: usize,
        slot: Option<usize>,
        left: Option<Option<usize>>,
        opened: f32,
    ) -> (f32, f32) {
        let at = |slot: Option<usize>| {
            self.cell(index + usize::from(slot.is_some_and(|slot| slot <= index)))
        };
        let (from, to) = (at(left.unwrap_or(slot)), at(slot));
        (lerp(from.0, to.0, opened), lerp(from.1, to.1, opened))
    }
}

/// Rank of the slot in front of `before` among `items`: the end, by default.
fn slot_index(items: &[&SystrayIcon], before: Option<&str>) -> usize {
    before
        .and_then(|id| items.iter().position(|icon| icon.id == id))
        .unwrap_or(items.len())
}

/// Snapshot and local state of a notification area.
pub struct TrayState {
    pub icons: Vec<SystrayIcon>,
    pub pinned: Vec<String>,
    commands: Sender<Command>,
    surface: loof_ipc::SurfaceId,
    /// The rest unfolded (inline mode), and its animation from 0 to 1.
    expanded: Option<bool>,
    /// The folding the declaration asked for (`inline`, `collapsed`) when `expanded` was set.
    declared: Option<(bool, bool)>,
    reveal: Transition,
    /// Color treatment of the surface's application icons.
    filter: Option<IconFilter>,
    /// The same treatment for the Flyout, which lies on the popup: `None` when it needs no
    /// images of its own.
    flyout_filter: Option<IconFilter>,
    /// By URL, physical size, and whether the image is the Flyout's.
    images: HashMap<(String, u32, bool), Option<Arc<gpui::Image>>>,
    icons_dir: std::path::PathBuf,
    /// Painted bounds of the buttons, in logical window pixels: anchor of the popups.
    bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    drag: Option<Drag>,
    /// Effect of the gesture, read at render.
    motion: Option<DragMotion>,
    /// Slot vacated by the drop slot, which closes while the new one opens
    /// (sliding of the neighbors), and sliding of the insertion bar.
    previous: Option<(bool, Option<String>)>,
    shift: Transition,
    insertion: Transition,
    /// Side of a cell and gap, read at render: resting layout of the rows.
    cell: (f32, f32),
    /// Grid of the last Flyout opened on the area.
    grid: Option<Grid>,
    /// The host surface runs down a side of the screen: rows are columns, read top to bottom.
    lateral: bool,
    /// The hidden icons changed from the Flyout itself (its pin button): the surface cuts the
    /// Flyout to them again at its next frame, instead of letting it close.
    reflow: bool,
    /// The wave of a Dock on each cell of the area, by the key of its bounds: the icons
    /// and the chevron are items of the Dock, each one scaled at its own place. Empty on a Bar.
    waves: HashMap<String, Transition>,
}

impl TrayState {
    pub fn new(
        commands: Sender<Command>,
        surface: loof_ipc::SurfaceId,
        icons_dir: std::path::PathBuf,
    ) -> Self {
        Self {
            icons: Vec::new(),
            pinned: Vec::new(),
            commands,
            surface,
            expanded: None,
            declared: None,
            reveal: Transition::at_rest(0.),
            filter: None,
            flyout_filter: None,
            images: HashMap::new(),
            icons_dir,
            bounds: Rc::default(),
            drag: None,
            motion: None,
            previous: None,
            shift: Transition::at_rest(1.),
            insertion: Transition::at_rest(1.),
            cell: (0., 0.),
            grid: None,
            lateral: false,
            reflow: false,
            waves: HashMap::new(),
        }
    }

    /// Length of the chevron along the edge, at rest.
    fn chevron_length(metrics: &Metrics) -> f32 {
        metrics.chevron_min.max(CHEVRON + 6.)
    }

    /// What a wave scales in the area, at rest: the key of each cell, its centre from the start
    /// of the area along the edge, and its length. The row as [`TrayState::width`] and `render`
    /// lay it; nothing during a gesture, which reads the row at rest, and the folded rest only
    /// once it is fully unfolded.
    pub fn wave_places(
        &self,
        options: Options,
        metrics: &Metrics,
        now: Instant,
    ) -> Vec<(String, f32, f32)> {
        if self.icons.is_empty() || self.drag.as_ref().is_some_and(|drag| drag.live) {
            return Vec::new();
        }
        let (shown, hidden) = split(&self.icons, &self.pinned);
        let step = metrics.size + metrics.gap;
        let row = |count: usize| (count as f32 * step - metrics.gap).max(0.);
        let cells = |places: &mut Vec<(String, f32, f32)>, icons: &[SystrayIcon], start: f32| {
            for (index, icon) in icons.iter().enumerate() {
                let center = start + index as f32 * step + metrics.size / 2.;
                places.push((format!("tray-{}", icon.id), center, metrics.size));
            }
        };
        let mut places = Vec::new();
        if hidden.is_empty() {
            cells(&mut places, &shown, 0.);
            return places;
        }
        let chevron = Self::chevron_length(metrics);
        let reveal = self.reveal_value(options, now);
        // The unfolded rest, with its rule: its length, and whether its icons are in the row.
        let rest = options
            .inline
            .then(|| (HAIRLINE + metrics.gap + row(hidden.len())) * reveal + metrics.gap);
        let unfolded = options.inline && reveal >= 1.;
        if options.chevron_end {
            cells(&mut places, &shown, 0.);
            let mut at = row(shown.len()) + metrics.gap;
            if unfolded {
                cells(&mut places, &hidden, at + HAIRLINE + metrics.gap);
            }
            at += rest.unwrap_or(0.);
            places.push(("tray-chevron".to_owned(), at + chevron / 2., chevron));
        } else {
            places.push(("tray-chevron".to_owned(), chevron / 2., chevron));
            let mut at = chevron + metrics.gap;
            if unfolded {
                cells(&mut places, &hidden, at);
            }
            at += rest.unwrap_or(0.);
            cells(&mut places, &shown, at);
        }
        places
    }

    /// Sends the wave of each cell toward its target; a cell that is no longer aimed at comes
    /// back to rest. True as long as one is moving.
    pub fn retarget_waves(
        &mut self,
        targets: Vec<(String, f32)>,
        now: Instant,
        duration_ms: f32,
        easing: CubicBezier,
    ) -> bool {
        for (key, wave) in &mut self.waves {
            if !targets.iter().any(|(aimed, _)| aimed == key) {
                wave.retarget(1., now, duration_ms, easing);
            }
        }
        for (key, target) in targets {
            self.waves
                .entry(key)
                .or_insert_with(|| Transition::at_rest(1.))
                .retarget(target, now, duration_ms, easing);
        }
        self.waves
            .retain(|_, wave| wave.running(now) || wave.value(now) != 1.);
        self.waves.values().any(|wave| wave.running(now))
    }

    /// The wave on the cell of `key` at `now`; one without a wave.
    pub fn wave(&self, key: &str, now: Instant) -> f32 {
        self.waves.get(key).map_or(1., |wave| wave.value(now))
    }

    /// How much longer than [`TrayState::width`] the waves draw the area at `now`.
    pub fn growth(&self, metrics: &Metrics, now: Instant) -> f32 {
        self.waves
            .iter()
            .map(|(key, wave)| {
                let length = if key == "tray-chevron" {
                    Self::chevron_length(metrics)
                } else {
                    metrics.size
                };
                length * (wave.value(now) - 1.)
            })
            .sum()
    }

    /// How much longer the waves draw the cells of `icons` at `now`.
    fn growth_of(&self, icons: &[SystrayIcon], size: f32, now: Instant) -> f32 {
        icons
            .iter()
            .map(|icon| size * (self.wave(&format!("tray-{}", icon.id), now) - 1.))
            .sum()
    }

    /// Grid of the Flyout, as long as it is open.
    fn grid(&self) -> Option<Grid> {
        self.grid
            .filter(|grid| crate::popup::is_open_id(grid.popup))
    }

    /// Press on `icon`, whose cell of side `size` has its corner at `corner`: the gesture is
    /// armed, and a release without a gesture will make the click.
    fn press(&mut self, icon: &SystrayIcon, pointer: (f32, f32), corner: (f32, f32), size: f32) {
        self.finish_settle();
        self.drag = Some(Drag {
            id: icon.id.clone(),
            app: icon.app.clone(),
            key: order_key(icon).to_owned(),
            start: pointer,
            pointer,
            grab: (pointer.0 - corner.0, pointer.1 - corner.1),
            size,
            live: false,
            pins: true,
            before: None,
            lifted: Instant::now(),
            settle: None,
        });
    }

    /// Alt + click: the app is pinned, or sent back behind the chevron (`togglePin`).
    fn toggle_pin(&mut self, app: &str) {
        self.pinned = crate::bar::toggle_pin(&self.pinned, app);
        self.send(
            loof_ipc::systray::method::PINS,
            json!({ "pinned": self.pinned }),
        );
    }

    /// The pointer moved during a press: the gesture starts beyond the threshold, then targets a
    /// group and a slot.
    fn drag_to(&mut self, x: f32, y: f32, options: Options) -> bool {
        let grid = self.grid();
        self.aim(x, y, options, grid)
    }

    /// `drag_to` with the grid of the open Flyout: it receives the rest, the surface the pinned
    /// ones.
    fn aim(&mut self, x: f32, y: f32, options: Options, grid: Option<Grid>) -> bool {
        let Some(drag) = &mut self.drag else {
            return false;
        };
        if drag.settle.is_some() {
            return false;
        }
        drag.pointer = (x, y);
        let starting = !drag.live;
        if starting {
            let moved = (x - drag.start.0).hypot(y - drag.start.1);
            if drag.app.is_empty() || moved < DRAG_THRESHOLD {
                return false;
            }
            drag.live = true;
            drag.lifted = Instant::now();
        }
        let place = (drag.pins, drag.before.clone());
        let (shown, hidden) = split(&self.icons, &self.pinned);
        let bounds = self.bounds.borrow();
        let expanded = options.inline && self.expanded == Some(true);
        // Position along the rows: down the screen in a lateral surface.
        let lateral = self.lateral;
        let along = |point: gpui::Point<Pixels>| f32::from(if lateral { point.y } else { point.x });
        let at = if lateral { y } else { x };
        let drag = self.drag.as_mut().expect("drag in progress");
        // `systrayDropTargetsPins`: the line tells the two groups apart; folded, everything goes to
        // the pinned ones. Flyout open, its window receives the rest.
        drag.pins = match (grid, bounds.get("tray-sep").filter(|_| expanded)) {
            (Some(grid), _) => !grid.contains(x, y),
            (None, Some(rule)) => {
                let middle = along(rule.center());
                if options.chevron_end {
                    at < middle
                } else {
                    at > middle
                }
            }
            (None, None) => true,
        };
        let group = if drag.pins { &shown } else { &hidden };
        let items: Vec<&SystrayIcon> = group.iter().filter(|icon| icon.id != drag.id).collect();
        // The targeted slot is read on the final layout of the row, not on the painted
        // icons: those slide during the animation and would send the slot elsewhere.
        // At the start, the slot occupies the cell of the grabbed icon.
        let slot = if starting {
            group.iter().position(|icon| icon.id == drag.id)
        } else {
            (place.0 == drag.pins).then(|| slot_index(&items, place.1.as_deref()))
        };
        match grid.filter(|_| !drag.pins) {
            Some(grid) => {
                let at = grid.unrolled(x, y);
                drag.before = resting_before(&items, false, 0., (grid.step(), 0.), slot, at);
            }
            None => {
                let row = bounds.get(if drag.pins {
                    "tray-row-pins"
                } else {
                    "tray-row-rest"
                });
                if let Some(row) = row {
                    let start = along(row.origin);
                    drag.before = resting_before(&items, drag.pins, start, self.cell, slot, at);
                }
            }
        }
        let moved_to = (drag.pins, drag.before.clone());
        drop(bounds);
        let now = Instant::now();
        if starting {
            // The slot opens where the icon was: nothing moves yet.
            self.previous = None;
            self.shift = Transition::at_rest(1.);
            self.insertion = Transition::at_rest(1.);
            let mut bounds = self.bounds.borrow_mut();
            bounds.remove("tray-slot");
            bounds.remove("tray-slot-old");
        } else if moved_to != place {
            // The vacated slot closes while the new one opens: the neighbors slide.
            let motion = self.motion;
            self.previous = Some(place);
            self.shift = Transition::at_rest(0.);
            self.shift.retarget(
                1.,
                now,
                motion.map_or(0., |motion| motion.neighbor_ms),
                NEIGHBOR,
            );
            self.insertion = Transition::at_rest(0.);
            self.insertion.retarget(
                1.,
                now,
                motion.map_or(0., |motion| motion.insertion_ms),
                EMPHASIS,
            );
        }
        true
    }

    /// End of the press: a click without gesture (true), otherwise the drop (`dockTrayDropAt`).
    fn release(&mut self, click_count: usize) -> bool {
        if self.drag.as_ref().is_none_or(|drag| drag.settle.is_some()) {
            return false;
        }
        let drag = self.drag.take().expect("drag in progress");
        if !drag.live {
            let button = if click_count >= 2 { "double" } else { "left" };
            self.send(
                loof_ipc::systray::method::ACTIVATE,
                json!({ "id": drag.id, "button": button }),
            );
            return true;
        }
        // With the Effect, the ghost flies to its slot and settles there before the drop.
        if self
            .motion
            .is_some_and(|motion| motion.drop_ms > 0. || motion.landing_ms > 0.)
        {
            let corner = (drag.pointer.0 - drag.grab.0, drag.pointer.1 - drag.grab.1);
            self.drag = Some(Drag {
                settle: Some((Instant::now(), corner)),
                ..drag
            });
            return false;
        }
        self.commit(drag);
        false
    }

    /// End of the path and landing: the drop is applied.
    fn settled(&mut self, now: Instant) {
        let done = self
            .drag
            .as_ref()
            .and_then(|drag| drag.settle)
            .is_some_and(|(start, _)| {
                self.motion.is_none_or(|motion| {
                    elapsed_ms(start, now) >= motion.drop_ms + motion.landing_ms
                })
            });
        if done {
            let drag = self.drag.take().expect("drag in progress");
            self.commit(drag);
        }
    }

    /// A gesture still in flight is dropped at once (new press).
    fn finish_settle(&mut self) {
        if self.drag.as_ref().is_some_and(|drag| drag.settle.is_some()) {
            let drag = self.drag.take().expect("drag in progress");
            self.commit(drag);
        }
    }

    /// Drop of a gesture (`onDrop`): pinning or order of the rest.
    fn commit(&mut self, drag: Drag) {
        self.previous = None;
        let before = drag
            .before
            .as_ref()
            .and_then(|id| self.icons.iter().find(|icon| &icon.id == id))
            .cloned();
        if drag.pins {
            // `dockTrayPinDrop`: the app takes its place among the pinned ones.
            let mut pins: Vec<String> = pinned_apps(&self.pinned)
                .into_iter()
                .filter(|app| app != &drag.app)
                .collect();
            let at = before
                .as_ref()
                .and_then(|icon| pins.iter().position(|app| app == &icon.app))
                .unwrap_or(pins.len());
            pins.insert(at, drag.app);
            self.pinned = pins;
            self.send(
                loof_ipc::systray::method::PINS,
                json!({ "pinned": self.pinned }),
            );
            return;
        }
        // `dockTrayRestDrop`: unpinned if needed, then reordered within the rest.
        if self.pinned.contains(&drag.app) {
            self.pinned.retain(|app| app != &drag.app);
            self.send(
                loof_ipc::systray::method::PINS,
                json!({ "pinned": self.pinned }),
            );
        }
        let before_key = before.as_ref().map(|icon| order_key(icon).to_owned());
        if before_key.as_deref() != Some(drag.key.as_str()) {
            let order = order_after_drop(&self.icons, &drag.key, before_key.as_deref());
            let rank = |icon: &SystrayIcon| {
                order
                    .iter()
                    .position(|key| key == order_key(icon))
                    .unwrap_or(usize::MAX)
            };
            self.icons.sort_by_key(rank);
            self.send(
                loof_ipc::systray::method::REORDER,
                json!({ "order": order }),
            );
        }
    }

    /// New snapshot of the `systray` topic.
    /// The core's icons and pins; `false` when they are the ones already shown. The core publishes
    /// the notification area about once a second even when nothing changed, and each publication
    /// redrew the whole Bar.
    pub fn snapshot(&mut self, icons: Vec<SystrayIcon>, pinned: Vec<String>) -> bool {
        if icons == self.icons && pinned == self.pinned {
            return false;
        }
        self.icons = icons;
        self.pinned = pinned;
        self.forget_departed();
        true
    }

    /// Lets go of what belongs to icons the notification area no longer shows. A tray icon's
    /// URL names its pixels, so an application that redraws its icon (a counter, a meter, a sync
    /// animation) hands a new URL at each change, and its owner window, part of the icon's id,
    /// changes at each restart of the application: kept by URL and by id, the images and the
    /// painted bounds grew for as long as the host ran. The images of the icons shown stay, and
    /// up to [`MAX_TRAY_IMAGES`] in all, so an icon that cycles through a few pictures does not
    /// read and treat them again at each turn.
    fn forget_departed(&mut self) {
        if self.images.len() > MAX_TRAY_IMAGES {
            let shown: std::collections::HashSet<String> = self
                .icons
                .iter()
                .filter_map(|icon| icon.icon.clone())
                .collect();
            self.forget_images(|(url, _, _)| shown.contains(url));
        }
        let listed = |id: &str| self.icons.iter().any(|icon| icon.id == id);
        // Only the bounds of an icon (`tray-{owner}:{uid}`) go; those of the area itself stay.
        self.bounds.borrow_mut().retain(|key, _| {
            key.strip_prefix("tray-")
                .filter(|id| id.contains(':'))
                .is_none_or(listed)
        });
    }

    /// Keeps the images `keep` accepts; the others leave GPUI too, once no surface draws them.
    fn forget_images(&mut self, keep: impl Fn(&(String, u32, bool)) -> bool) {
        let mut forgotten = Vec::new();
        self.images.retain(|key, image| {
            let kept = keep(key);
            if !kept {
                forgotten.extend(image.clone());
            }
            kept
        });
        crate::image_release::release(forgotten, self.images.values().flatten());
    }

    /// New color treatment of the icons: the images are redone.
    pub fn set_filter(&mut self, filter: Option<IconFilter>) {
        if filter != self.filter {
            self.filter = filter;
            self.forget_images(|_| false);
        }
    }

    /// Is the unfolding still animating?
    pub fn animating(&self, now: Instant) -> bool {
        self.reveal.running(now)
            || (self.motion.is_some() && self.drag.as_ref().is_some_and(|drag| drag.live))
    }

    fn expanded(&mut self, options: Options, now: Instant) -> bool {
        // A declaration that changes the folding, applied without a restart, starts from
        // it again; the user's own unfolding holds while it stays.
        let declared = (options.inline, options.collapsed);
        if self
            .declared
            .replace(declared)
            .is_some_and(|before| before != declared)
        {
            self.expanded = None;
        }
        *self.expanded.get_or_insert_with(|| {
            let open = options.inline && !options.collapsed;
            self.reveal = Transition::at_rest(if open { 1. } else { 0. });
            let _ = now;
            open
        })
    }

    /// Cells displayed in each group: during a gesture, the grabbed icon leaves its own and a
    /// slot opens in the targeted one.
    /// The vacated slot closes while the new one opens: the counts are fractional.
    fn counts(&self, shown: &[SystrayIcon], hidden: &[SystrayIcon], now: Instant) -> (f32, f32) {
        let (mut pins, mut rest) = (shown.len() as f32, hidden.len() as f32);
        if let Some(drag) = self.drag.as_ref().filter(|drag| drag.live) {
            if shown.iter().any(|icon| icon.id == drag.id) {
                pins -= 1.;
            } else if hidden.iter().any(|icon| icon.id == drag.id) {
                rest -= 1.;
            }
            let opened = self.shift.value(now);
            let mut add = |in_pins: bool, amount: f32| {
                if in_pins {
                    pins += amount;
                } else {
                    rest += amount;
                }
            };
            add(drag.pins, opened);
            if let Some((in_pins, _)) = &self.previous {
                add(*in_pins, 1. - opened);
            }
        }
        (pins, rest)
    }

    /// Unfolding of the rest at `now`, even before the first render (initial state of `collapsed`).
    fn reveal_value(&self, options: Options, now: Instant) -> f32 {
        match self.expanded {
            Some(_) => self.reveal.value(now),
            None if options.inline && !options.collapsed => 1.,
            None => 0.,
        }
    }

    fn send(&self, method: &'static str, params: Value) {
        let _ = self.commands.send(Command::notify(method, params));
    }

    fn image(&mut self, url: &str, side: u32) -> Option<Arc<gpui::Image>> {
        let filter = self.filter;
        self.cached_image(url, side, false, filter)
    }

    /// Image of `icon` on the surface: its bitmap, gloof's own included, through the treatment of
    /// the surface.
    fn icon_image(&mut self, icon: &SystrayIcon, side: u32) -> Option<Arc<gpui::Image>> {
        icon.icon.as_deref().and_then(|url| self.image(url, side))
    }

    /// The same for the Flyout, which lies on the popup.
    fn flyout_icon_image(&mut self, icon: &SystrayIcon, side: u32) -> Option<Arc<gpui::Image>> {
        icon.icon
            .as_deref()
            .and_then(|url| self.flyout_image(url, side))
    }

    /// Image of an icon of the Flyout. A new popup style only reaches the images through here.
    fn flyout_image(&mut self, url: &str, side: u32) -> Option<Arc<gpui::Image>> {
        let filter = self
            .filter
            .filter(IconFilter::is_adaptive)
            .map(|filter| filter.on_ground(crate::popup_theme::icon_ground()));
        if filter != self.flyout_filter {
            self.flyout_filter = filter;
            self.forget_images(|(_, _, flyout)| !flyout);
        }
        match filter {
            Some(filter) => self.cached_image(url, side, true, Some(filter)),
            None => self.image(url, side),
        }
    }

    fn cached_image(
        &mut self,
        url: &str,
        side: u32,
        flyout: bool,
        filter: Option<IconFilter>,
    ) -> Option<Arc<gpui::Image>> {
        let key = (url.to_owned(), side, flyout);
        if let Some(image) = self.images.get(&key) {
            return image.clone();
        }
        let image = crate::dock::load_icon(&self.icons_dir, url, side, filter.as_ref());
        if image.is_some() {
            self.images.insert(key, image.clone());
        }
        image
    }

    /// Width of the area at `now`, inner gutters included: the Dock adds it to its capsule.
    pub fn width(&self, options: Options, metrics: &Metrics, now: Instant) -> f32 {
        let (shown, hidden) = split(&self.icons, &self.pinned);
        if self.icons.is_empty() {
            return 0.;
        }
        let row = |count: f32| (count * (metrics.size + metrics.gap) - metrics.gap).max(0.);
        let (pins_count, rest_count) = self.counts(&shown, &hidden, now);
        let pins = row(pins_count);
        if hidden.is_empty() {
            return pins;
        }
        let chevron = Self::chevron_length(metrics);
        let rest = if options.inline {
            (HAIRLINE + metrics.gap + row(rest_count)) * self.reveal_value(options, now)
                + metrics.gap
        } else {
            0.
        };
        pins + metrics.gap + rest + chevron
    }

    /// Anchoring ring of a popup opened from the `key` button.
    fn anchor(
        &self,
        key: &str,
        metrics: &Metrics,
        window: &Window,
        cx: &gpui::App,
    ) -> crate::popup::Anchor {
        let frame = window.bounds();
        let button = self.bounds.borrow().get(key).copied().unwrap_or_default();
        let side = metrics.side;
        if side.lateral() {
            // Beside the button, aligned on its height.
            let span = (
                frame.origin.y + button.top(),
                frame.origin.y + button.bottom(),
            );
            let edge = if side == Edge::Left {
                frame.origin.x + button.right()
            } else {
                frame.origin.x + button.left()
            };
            return crate::popup::Anchor::in_window(span, edge, window, cx).beside(side);
        }
        let span = (
            frame.origin.x + button.left(),
            frame.origin.x + button.right(),
        );
        let edge = match (metrics.window_edge, side == Edge::Top) {
            (true, true) => frame.origin.y + frame.size.height,
            (true, false) => frame.origin.y,
            (false, true) => frame.origin.y + button.bottom(),
            (false, false) => frame.origin.y + button.top(),
        };
        crate::popup::Anchor::in_window(span, edge, window, cx)
    }

    /// Corner where a cell lands on the side of the grabbed one, centered on the drop slot: in the
    /// Flyout grid, otherwise in the surface's row.
    fn target(&self, drag: &Drag) -> Option<(f32, f32)> {
        let (corner, side) = match self.grid().filter(|_| !drag.pins) {
            Some(grid) => {
                let (_, hidden) = split(&self.icons, &self.pinned);
                let items: Vec<&SystrayIcon> =
                    hidden.iter().filter(|icon| icon.id != drag.id).collect();
                let (x, y) = grid.cell(slot_index(&items, drag.before.as_deref()));
                let (left, top) = grid.origin();
                ((left + x, top + y), TRAY_CELL)
            }
            None => {
                let slot = *self.bounds.borrow().get("tray-slot")?;
                let corner = (f32::from(slot.origin.x), f32::from(slot.origin.y));
                (corner, self.cell.0)
            }
        };
        let inset = (side - drag.size) / 2.;
        Some((corner.0 + inset, corner.1 + inset))
    }

    /// In Flyout mode, a gesture started from the surface opens the Flyout to drop the icon there:
    /// it needs a chevron to anchor it on.
    fn wants_flyout(&self, options: Options) -> bool {
        !options.inline
            && self.grid().is_none()
            && self
                .drag
                .as_ref()
                .is_some_and(|drag| drag.live && drag.settle.is_none())
            && !split(&self.icons, &self.pinned).1.is_empty()
    }

    /// Image of the Flyout at `now`, for a window of scale `scale`.
    fn grid_frame(&mut self, scale: f32, now: Instant) -> Option<GridFrame> {
        let grid = self.grid?;
        let (_, hidden) = split(&self.icons, &self.pinned);
        let drag = self.drag.clone().filter(|drag| drag.live);
        let items: Vec<&SystrayIcon> = hidden
            .iter()
            .filter(|icon| drag.as_ref().is_none_or(|drag| drag.id != icon.id))
            .collect();
        let slot_of =
            |pins: bool, before: Option<&str>| (!pins).then(|| slot_index(&items, before));
        let opened = self.shift.value(now);
        let slot = drag
            .as_ref()
            .and_then(|drag| slot_of(drag.pins, drag.before.as_deref()));
        let left = self
            .previous
            .as_ref()
            .filter(|_| drag.is_some() && opened < 1.)
            .map(|(pins, before)| slot_of(*pins, before.as_deref()));
        let indicator = drag
            .as_ref()
            .filter(|drag| drag.settle.is_none())
            .and(slot)
            .map(|slot| {
                let to = grid.cell(slot);
                let from = left.flatten().map_or(to, |slot| grid.cell(slot));
                let progress = self.insertion.value(now);
                (lerp(from.0, to.0, progress), lerp(from.1, to.1, progress))
            });
        let side = (TRAY_ICON * scale).round().max(1.) as u32;
        let cells = items
            .iter()
            .enumerate()
            .map(|(index, icon)| GridCell {
                icon: (*icon).clone(),
                image: self.flyout_icon_image(icon, side),
                at: grid.resting(index, slot, left, opened),
            })
            .collect();
        let ghost = drag.as_ref().map(|drag| {
            let pointer = (drag.pointer.0 - drag.grab.0, drag.pointer.1 - drag.grab.1);
            let frame = ghost_frame(drag, self.motion, pointer, self.target(drag), now);
            let (left, top) = grid.origin();
            let half = drag.size / 2.;
            let center = (frame.corner.0 + half - left, frame.corner.1 + half - top);
            let big = (TRAY_ICON * frame.scale * scale).round().max(1.) as u32;
            let image = self
                .icons
                .iter()
                .find(|icon| icon.id == drag.id)
                .cloned()
                .and_then(|icon| self.flyout_icon_image(&icon, big.max(side)));
            GridGhost {
                frame,
                center,
                image,
            }
        });
        Some(GridFrame {
            window: (grid.frame.0, grid.frame.1),
            inset: grid.inset,
            cells,
            indicator,
            ghost,
            motion: self.motion,
            hidden: hidden.len(),
            fits: grid.fits,
            columns: grid.columns,
            cell: grid.cell,
            vertical: grid.vertical,
            reflowing: self.reflow,
            busy: self.drag.is_some(),
            armed: self.drag.as_ref().is_some_and(|drag| drag.settle.is_none()),
        })
    }
}

/// Ghost of the gesture in the Flyout: center of its cell in the grid, and icon.
struct GridGhost {
    frame: GhostFrame,
    center: (f32, f32),
    image: Option<Arc<gpui::Image>>,
}

/// Resting icon of the Flyout: its image and its corner in the grid.
struct GridCell {
    icon: SystrayIcon,
    image: Option<Arc<gpui::Image>>,
    at: (f32, f32),
}

/// A frame of the Flyout, in the frame of reference of its grid: resting icons in place, insertion
/// bar and ghost of the gesture.
struct GridFrame {
    /// Corner of the Flyout window in the surface's frame of reference, and margin of its frame.
    window: (f32, f32),
    inset: [f32; 4],
    cells: Vec<GridCell>,
    indicator: Option<(f32, f32)>,
    ghost: Option<GridGhost>,
    motion: Option<DragMotion>,
    /// Folded icons, the grabbed one included.
    hidden: usize,
    /// Places of the window, its columns, the size of a place and its reading direction.
    fits: usize,
    columns: usize,
    cell: (f32, f32),
    vertical: bool,
    /// The surface is about to cut the window to the hidden icons again.
    reflowing: bool,
    /// A gesture is in progress, until its drop; `armed` as long as it is not released.
    busy: bool,
    armed: bool,
}

/// Icon in front of which to drop at `x` (`systrayDropBeforeInBox`), position along the row
/// (downward in a side surface), from the resting layout of the row that
/// starts at `left`: cells of `cell.0` separated by `cell.1`, the drop slot
/// occupying cell `slot` if it is already in this row. Icons that share
/// their key (application among the pinned, order in the rest) form an indivisible block.
fn resting_before(
    items: &[&SystrayIcon],
    pins: bool,
    left: f32,
    cell: (f32, f32),
    slot: Option<usize>,
    x: f32,
) -> Option<String> {
    let (size, gap) = cell;
    let key = |icon: &SystrayIcon| {
        if pins {
            icon.app.clone()
        } else {
            order_key(icon).to_owned()
        }
    };
    let start = |index: usize| {
        let shifted = slot.is_some_and(|slot| slot <= index);
        left + (index + usize::from(shifted)) as f32 * (size + gap)
    };
    let mut first = 0;
    while first < items.len() {
        let mut last = first;
        let block = key(items[first]);
        while !block.is_empty() && last + 1 < items.len() && key(items[last + 1]) == block {
            last += 1;
        }
        if x < (start(first) + start(last) + size) / 2. {
            return Some(items[first].id.clone());
        }
        first = last + 1;
    }
    None
}

/// Rotation of the chevron glyph, in degrees clockwise from pointing right
/// (`updateTrayChevron`). Inline it points along the row, toward the folded rest; in Flyout mode
/// toward the screen when closed and back to the surface when open.
fn chevron_rotation(side: Edge, inline: bool, expanded: bool, flyout_open: bool) -> f32 {
    if inline {
        return match (side.lateral(), expanded) {
            (false, true) => 0.,
            (false, false) => 180.,
            (true, true) => 90.,
            (true, false) => -90.,
        };
    }
    // Toward the screen when closed, back to the surface when open.
    match (side, flyout_open) {
        (Edge::Top, false) | (Edge::Bottom, true) => 90.,
        (Edge::Top, true) | (Edge::Bottom, false) => -90.,
        (Edge::Left, false) | (Edge::Right, true) => 0.,
        (Edge::Left, true) | (Edge::Right, false) => 180.,
    }
}

/// Hover on a cell or the chevron: background, and outline in the Dock (`outline: 1px solid`).
fn hovered(style: gpui::StyleRefinement, metrics: &Metrics) -> gpui::StyleRefinement {
    let color = crate::dock_theme::color;
    let style = style.bg(color(metrics.hover));
    match metrics.outline {
        Some(outline) => style.border_1().border_color(color(outline)),
        None => style,
    }
}

/// The place of a cell under the wave of a Dock, `place` holding `face`, whose rest size is
/// `(along, across)`. The place is as long as the wave draws the cell and reaches toward the
/// screen without thickening its row, like the slot of an item of the Dock; the face is scaled
/// from the screen edge inside it. What answers the hand is the place: a scale leaves the input
/// areas where they were laid. At rest, the place is the cell.
fn waved(
    place: gpui::Stateful<gpui::Div>,
    face: gpui::Div,
    (along, across): (f32, f32),
    wave: f32,
    side: Edge,
) -> gpui::Stateful<gpui::Div> {
    let place = place.flex().items_center();
    if wave == 1. {
        return place.justify_center().child(face);
    }
    let reach = across * (wave - 1.);
    place
        .along(side, along * wave)
        .across(side, across + reach)
        .slot_margins(side, 0., 0., -reach)
        .flow_across(side)
        .pack_edge(side)
        .child(Transformed::from_edge(face, wave, side))
}

/// Reads the painted bounds of the element under `key`.
fn probe(bounds: &Rc<RefCell<HashMap<String, Bounds<Pixels>>>>, key: String) -> impl IntoElement {
    let bounds = bounds.clone();
    canvas(
        move |area, _, _| {
            bounds.borrow_mut().insert(key.clone(), area);
        },
        |_, (), _, _| {},
    )
    .absolute()
    .left_0()
    .top_0()
    .size_full()
}

/// Ghost at an instant: corner (not enlarged), scale, opacity and halo intensity.
struct GhostFrame {
    corner: (f32, f32),
    scale: f32,
    opacity: f32,
    glow: f32,
}

/// Pickup during the gesture; released, arc path (`drop_arc`) to the slot then landing.
fn ghost_frame(
    drag: &Drag,
    motion: Option<DragMotion>,
    pointer: (f32, f32),
    target: Option<(f32, f32)>,
    now: Instant,
) -> GhostFrame {
    let Some(motion) = motion else {
        return GhostFrame {
            corner: pointer,
            scale: 1.,
            opacity: 1.,
            glow: 0.,
        };
    };
    let Some((start, from)) = drag.settle else {
        let (scale, opacity) = motion.lift(elapsed_ms(drag.lifted, now));
        return GhostFrame {
            corner: pointer,
            scale,
            opacity,
            glow: 0.,
        };
    };
    let to = target.unwrap_or(from);
    let elapsed = elapsed_ms(start, now);
    if elapsed < motion.drop_ms {
        let progress = FLIGHT.ease(elapsed / motion.drop_ms);
        let middle = ((from.0 + to.0) / 2., (from.1 + to.1) / 2. - motion.drop_arc);
        let (a, b, t) = if progress < 0.5 {
            (from, middle, progress / 0.5)
        } else {
            (middle, to, (progress - 0.5) / 0.5)
        };
        return GhostFrame {
            corner: (lerp(a.0, b.0, t), lerp(a.1, b.1, t)),
            scale: motion.pickup_scale,
            opacity: 1.,
            glow: 0.,
        };
    }
    let (scale, opacity, glow) = motion.landing(elapsed - motion.drop_ms);
    GhostFrame {
        corner: to,
        scale,
        opacity,
        glow,
    }
}

/// Ghost at frame `frame` of the gesture: a cell of side `cell` centered at `center`, icon of
/// side `icon`. Each window makes it pass above the rest in its own way.
fn ghost_element(
    frame: &GhostFrame,
    center: (f32, f32),
    (cell, icon): (f32, f32),
    motion: Option<DragMotion>,
    image: Option<Arc<gpui::Image>>,
) -> gpui::Div {
    let color = crate::dock_theme::color;
    let (scale, glow) = (frame.scale, frame.glow);
    let size = cell * scale;
    div()
        .absolute()
        .left(px(center.0 - size / 2.))
        .top(px(center.1 - size / 2.))
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .opacity(frame.opacity)
        .when_some(motion, |ghost, motion| {
            let mut shadows = vec![gpui::BoxShadow {
                color: color(Rgba::new(0., 0., 0., 0.55)).into(),
                offset: gpui::point(px(0.), px(8.)),
                blur_radius: px(22.),
                spread_radius: px(0.),
            }];
            if glow > 0. {
                let tint = motion.glow_color;
                shadows.push(gpui::BoxShadow {
                    color: color(Rgba::new(tint.r, tint.g, tint.b, tint.a * glow)).into(),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(motion.glow),
                    spread_radius: px(0.),
                });
            }
            ghost
                .rounded(px(motion.ghost_radius * scale))
                .bg(color(motion.ghost_background))
                .shadow(shadows)
        })
        .children(image.map(|image| img(image).size(px(icon * scale))))
}

/// Insertion bar on the leading edge of the slot at `at`, across the row over
/// `length` (laid down in a side surface); `plain` without Effect.
fn insertion_bar(
    at: (f32, f32),
    length: f32,
    lateral: bool,
    motion: Option<DragMotion>,
    plain: Rgba,
) -> gpui::Div {
    let color = crate::dock_theme::color;
    let (width, line) = match motion {
        Some(motion) => (2., motion.indicator_color),
        None => (1., plain),
    };
    let (left, top, wide, high) = if lateral {
        (at.0, at.1 - 1., length, width)
    } else {
        (at.0 - 1., at.1, width, length)
    };
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(wide))
        .h(px(high))
        .rounded(px(width))
        .bg(color(line))
        .when_some(motion, |bar, motion| {
            bar.shadow(vec![gpui::BoxShadow {
                color: color(motion.indicator_color).into(),
                offset: gpui::point(px(0.), px(0.)),
                blur_radius: px(motion.indicator_glow),
                spread_radius: px(0.),
            }])
        })
}

/// Flyout access to the notification area of its surface, which keeps the snapshot and the gesture:
/// both windows draw the same state.
#[derive(Clone)]
struct TrayLink(Rc<TrayAccess>);

/// Applies a function to the area; the boolean redraws its surface.
type TrayAccess = dyn Fn(&mut gpui::App, bool, &mut dyn FnMut(&mut TrayState));

impl TrayLink {
    fn new<V: 'static>(view: gpui::WeakEntity<V>, access: fn(&mut V) -> &mut TrayState) -> Self {
        Self(Rc::new(move |cx, notify, run| {
            let _ = view.update(cx, |view, cx| {
                run(access(view));
                if notify {
                    cx.notify();
                }
            });
        }))
    }

    fn with<R>(
        &self,
        cx: &mut gpui::App,
        notify: bool,
        run: impl FnOnce(&mut TrayState) -> R,
    ) -> Option<R> {
        let (mut run, mut result) = (Some(run), None);
        (self.0)(cx, notify, &mut |tray| {
            if let Some(run) = run.take() {
                result = Some(run(tray));
            }
        });
        result
    }

    /// Reads the area without redrawing its surface.
    fn read<R>(&self, cx: &mut gpui::App, run: impl FnOnce(&mut TrayState) -> R) -> Option<R> {
        self.with(cx, false, run)
    }

    /// Modifies the area: its surface redraws.
    fn update<R>(&self, cx: &mut gpui::App, run: impl FnOnce(&mut TrayState) -> R) -> Option<R> {
        self.with(cx, true, run)
    }
}

/// Flyout of the rest (`overflow_mode = "flyout"`): the folded icons in a grid, a list or a
/// ribbon (`flyout_layout`), reordered and pinned by the same gesture as in the surface.
struct Flyout {
    id: u64,
    link: TrayLink,
    options: Options,
    /// Columns of the grid, for the keyboard arrows.
    columns: usize,
    focus: gpui::FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    /// Keyboard focus: an index into the folded icons, in the order of the grid.
    nav: crate::popup::nav::Nav,
    /// Tooltip of the pin button of a list row, with its shortcut.
    pin_hint: SharedString,
    /// Screen edge of the host surface, where the inspection card of an icon opens from.
    side: Edge,
}

/// Wording of the tooltip of the pin button: the surface that takes the icon, and the key.
fn pin_hint(metrics: &Metrics) -> SharedString {
    let home = if metrics.window_edge { "Bar" } else { "Dock" };
    format!("Pin to the {home} (Alt+Enter)").into()
}

/// Alt+Enter: pins the focused row, like Alt + click on it.
fn is_pin_chord(stroke: &gpui::Keystroke) -> bool {
    let modifiers = &stroke.modifiers;
    stroke.key == "enter"
        && modifiers.alt
        && !(modifiers.control || modifiers.platform || modifiers.shift)
}

impl Flyout {
    /// Keys over the grid of icons: arrows move the focus, Enter and Space click the icon (the
    /// release of a click without gesture), then the Flyout closes. Alt+Enter pins the icon
    /// instead; the Flyout stays open, cut to what is left, and the focus stays at its place.
    fn key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        use crate::popup::nav::{Key, Press};
        let pin = is_pin_chord(&event.keystroke);
        let Some(key) = pin
            .then_some(Key::Activate)
            .or_else(|| Key::from_stroke(&event.keystroke))
        else {
            return;
        };
        let state = self.link.read(cx, |tray| {
            (split(&tray.icons, &tray.pinned).1, tray.drag.is_some())
        });
        // A gesture in progress is the pointer's.
        let Some((hidden, false)) = state else {
            return;
        };
        let focusable = vec![true; hidden.len()];
        match self
            .nav
            .press_grid(key, &focusable, self.columns, event.is_held)
        {
            Press::Ignored => return,
            Press::Moved => {}
            Press::Activate(at) if pin => {
                let app = hidden.get(at).map(|icon| icon.app.clone());
                if let Some(app) = app.filter(|app| !app.is_empty()) {
                    self.link.update(cx, |tray| {
                        tray.toggle_pin(&app);
                        tray.reflow = true;
                    });
                    // The icons of the application leave the Flyout: the focus stays at the same
                    // place, or on the last one left.
                    let left = hidden.iter().filter(|icon| icon.app != app).count();
                    self.nav.rows_changed(&vec![true; left]);
                }
            }
            Press::Activate(at) => {
                if let Some(icon) = hidden.get(at) {
                    let id = icon.id.clone();
                    // As after a click: the application may come forward.
                    crate::native::allow_core_foreground();
                    self.link.read(cx, |tray| {
                        tray.send(
                            loof_ipc::systray::method::ACTIVATE,
                            json!({ "id": id, "button": "left" }),
                        )
                    });
                    crate::popup::close_later(self.id);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn release(&mut self, click_count: usize, cx: &mut Context<Self>) {
        // A click relayed to the icon closes the Flyout; a drop leaves it open.
        if self.link.update(cx, |tray| tray.release(click_count)) == Some(true) {
            crate::popup::close_later(self.id);
        }
        cx.notify();
    }
}

/// Side of the pin button of a list row, and of its glyph.
const PIN_BUTTON: f32 = 24.;
const PIN_GLYPH: f32 = 13.;

/// What a list row reads: the first line of the icon's tooltip, else the application's name,
/// muted (the second value).
fn row_label(icon: &SystrayIcon) -> (String, bool) {
    match icon
        .tooltip
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        Some(line) => (line.to_owned(), false),
        None => (icon.app.clone(), true),
    }
}

impl Render for Flyout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render systray flyout");
        let now = Instant::now();
        let scale = window.scale_factor();
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        let shell = crate::popup::shell()
            .id("tray-flyout")
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|flyout, event: &gpui::KeyDownEvent, _, cx| flyout.key_down(event, cx)),
            )
            // The pointer takes the highlight back from the keyboard.
            .on_mouse_move(cx.listener(|flyout, _: &gpui::MouseMoveEvent, _, cx| {
                if flyout.nav.current().is_some() {
                    flyout.nav.clear();
                    cx.notify();
                }
            }));
        let frame = self.link.read(cx, |tray| tray.grid_frame(scale, now));
        let Some(frame) = frame.flatten() else {
            return shell;
        };
        self.columns = frame.columns;
        if frame.busy || frame.reflowing {
            // The gesture may come from the other window: the Flyout follows it frame by frame.
            // Pinned from the list, the window waits for the surface to cut it again.
            window.request_animation_frame();
        } else if frame.hidden != frame.fits {
            // The rest no longer has the window's size (icon pinned or folded, gesture finished
            // without a drop in the Flyout it had opened): the Flyout fades away.
            crate::popup::close_later(self.id);
        }
        let list = self.options.layout.is_list();
        let theme = crate::popup_theme::current();
        // The hover and the corners of the Theme's menus, like the grids of the Dock group and of
        // the Bar overflow.
        let (fill, radius) = (crate::popup::row_hover(), theme.radius);
        let pin = list.then(|| crate::glyphs::pin(theme.muted, PIN_GLYPH, scale));
        let shift = frame.window;
        let frame_inset = frame.inset;
        let origin = (shift.0 + frame_inset[3], shift.1 + frame_inset[0]);
        let cell = frame.cell;
        let pin_hint = self.pin_hint.clone();
        let cells: Vec<_> = frame
            .cells
            .into_iter()
            .enumerate()
            .map(|(index, GridCell { icon, image, at })| {
                let look = self.nav.look(index);
                let pinnable = (!icon.app.is_empty()).then(|| icon.app.clone());
                let corner = (origin.0 + at.0, origin.1 + at.1);
                let (right, tooltip) = (icon.id.clone(), icon.tooltip.clone());
                let inspected = crate::tray_info::Icon {
                    id: icon.id.clone(),
                    app: icon.app.clone(),
                    tooltip: icon.tooltip.clone(),
                };
                let glyph = div()
                    .flex_none()
                    .size(px(TRAY_CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match image {
                        Some(image) => img(image).size(px(TRAY_ICON)).into_any_element(),
                        None => div()
                            .text_size(px(10.))
                            .child(tooltip.chars().next().unwrap_or('•').to_string())
                            .into_any_element(),
                    });
                // A list row: the icon on the axis of the grid, its tooltip, and the pin button
                // shown under the hand or the keyboard focus.
                let row = list.then(|| {
                    let (label, muted) = row_label(&icon);
                    let pin_button = pin.clone().zip(pinnable.clone()).map(|(glyph, app)| {
                        div()
                            .id(SharedString::from(format!("flyout-pin-{}", icon.id)))
                            .tooltip(crate::dock_group::label_tooltip(pin_hint.to_string()))
                            .flex_none()
                            .size(px(PIN_BUTTON))
                            .mr(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(radius))
                            .opacity(if look == crate::popup::nav::Look::Focused {
                                1.
                            } else {
                                0.
                            })
                            .group_hover("tray-row", |style| style.opacity(1.))
                            .when(!crate::pick::active(), |element| {
                                element.hover(move |style| style.bg(fill))
                            })
                            .child(img(glyph).size(px(PIN_GLYPH)))
                            .on_mouse_down(
                                MouseButton::Left,
                                // The icon joins the pinned ones; the Flyout stays open, cut again
                                // by the surface to what is left.
                                cx.listener(move |flyout, _: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    flyout.link.update(cx, |tray| {
                                        tray.toggle_pin(&app);
                                        tray.reflow = true;
                                    });
                                    cx.notify();
                                }),
                            )
                    });
                    let label = div()
                        .flex_1()
                        .min_w_0()
                        .pr(px(6.))
                        .text_size(px(12.))
                        .truncate()
                        .when(muted, |text| {
                            text.text_color(crate::dock_theme::color(theme.muted))
                        })
                        .child(label);
                    (label, pin_button)
                });
                let face = crate::popup::highlight(
                    div()
                        .id(SharedString::from(format!("flyout-face-{}", icon.id)))
                        .group("tray-row")
                        .size_full()
                        .flex()
                        .items_center()
                        .when(!list, |face| face.justify_center())
                        .rounded(px(radius)),
                    look,
                    fill,
                    radius,
                )
                .child(glyph);
                let face = match row {
                    Some((label, pin_button)) => face.child(label).children(pin_button),
                    None => face,
                };
                div()
                    .id(SharedString::from(format!("flyout-{}", icon.id)))
                    .absolute()
                    .left(px(at.0))
                    .top(px(at.1))
                    .w(px(cell.0))
                    .h(px(cell.1))
                    .rounded(px(radius))
                    // Hover and keyboard focus share one highlight and one ring.
                    .child(face)
                    .on_mouse_down(
                        MouseButton::Left,
                        // Alt + click: the folded icon joins the pinned ones and the Flyout stays
                        // open, resized to what remains, like Alt+Enter; it is the Flyout's
                        // exit that closes it. Otherwise the press arms the gesture, and the
                        // release without gesture makes the click.
                        cx.listener(move |flyout, event: &gpui::MouseDownEvent, _, cx| {
                            if event.modifiers.alt
                                && let Some(app) = &pinnable
                            {
                                flyout.link.update(cx, |tray| {
                                    tray.toggle_pin(app);
                                    tray.reflow = true;
                                });
                                cx.notify();
                                return;
                            }
                            let pointer = (
                                f32::from(event.position.x) + shift.0,
                                f32::from(event.position.y) + shift.1,
                            );
                            // The icon alone follows the pointer: across a list row, its cell is
                            // centred under the hand.
                            let corner = if list {
                                (pointer.0 - TRAY_CELL / 2., corner.1)
                            } else {
                                corner
                            };
                            flyout
                                .link
                                .update(cx, |tray| tray.press(&icon, pointer, corner, TRAY_CELL));
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|flyout, event: &gpui::MouseUpEvent, _, cx| {
                            flyout.release(event.click_count, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        // Alt + right click inspects the icon, as on the surface (`showTrayInfo`).
                        // Otherwise the click is relayed to the application and the Flyout stays
                        // open while its context menu is displayed, like the Windows notification
                        // area. The menu takes the activation, which `expect_external_menu`
                        // lets through; the Flyout then closes as always: a click outside it
                        // (including the one that picks a menu entry or dismisses it), Escape once
                        // the keyboard is back.
                        cx.listener(move |flyout, event: &gpui::MouseDownEvent, window, cx| {
                            // An icon has its own menu: nothing behind it reacts.
                            cx.stop_propagation();
                            if event.modifiers.alt {
                                let side = flyout.side;
                                let local = window.bounds().origin;
                                let area = Bounds::new(
                                    point(
                                        local.x + px(frame_inset[3] + at.0),
                                        local.y + px(frame_inset[0] + at.1),
                                    ),
                                    gpui::size(px(cell.0), px(cell.1)),
                                );
                                let anchor = info_anchor(side, window, area, cx);
                                let Some(commands) = flyout
                                    .link
                                    .read(cx, |tray| crate::popup::link(tray.surface.clone()))
                                else {
                                    return;
                                };
                                let icon = inspected.clone();
                                // The card stacks over the Flyout, which stays open like for the
                                // application menu: a click in the Flyout or Escape closes
                                // the card alone, a click elsewhere closes both.
                                cx.defer(move |cx| {
                                    crate::tray_info::open(
                                        cx,
                                        anchor,
                                        icon,
                                        commands,
                                        crate::tray_info::Origin::Flyout,
                                    )
                                });
                                return;
                            }
                            flyout.link.update(cx, |tray| {
                                tray.send(
                                    loof_ipc::systray::method::ACTIVATE,
                                    json!({ "id": right, "button": "right" }),
                                )
                            });
                            crate::popup::expect_external_menu(flyout.id);
                        }),
                    )
            })
            .collect();
        // Tracking of the gesture outside the window: GPUI captures the mouse for the duration of
        // the press, so movements arrive here even above the surface.
        let armed = frame.armed && crate::popup::is_open_id(self.id);
        let this = cx.entity().downgrade();
        let options = self.options;
        let tracker = armed.then(|| {
            canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    let moved = this.clone();
                    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            let x = f32::from(event.position.x) + shift.0;
                            let y = f32::from(event.position.y) + shift.1;
                            let _ = moved.update(cx, |flyout, cx| {
                                let aimed =
                                    flyout.link.update(cx, |tray| tray.drag_to(x, y, options));
                                if aimed == Some(true) {
                                    cx.notify();
                                }
                            });
                        }
                    });
                    let released = this.clone();
                    window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Bubble && event.button == MouseButton::Left
                        {
                            let count = event.click_count;
                            let _ = released.update(cx, |flyout, cx| flyout.release(count, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
        });
        // Without Effect, the insertion bar takes the popup's text at .55 (`.drag-ins`). Down a
        // single column it lies across the place, the width of a row.
        let text = theme.text;
        let plain = Rgba::new(text.r, text.g, text.b, text.a * 0.55);
        let motion = frame.motion;
        let vertical = frame.vertical;
        let length = if vertical { cell.0 } else { cell.1 };
        let indicator = frame.indicator.map(|at| {
            gpui::deferred(insertion_bar(at, length, vertical, motion, plain)).with_priority(2)
        });
        let ghost = frame.ghost.map(|ghost| {
            let cell = (TRAY_CELL, TRAY_ICON);
            let element = ghost_element(&ghost.frame, ghost.center, cell, motion, ghost.image);
            gpui::deferred(element).with_priority(3)
        });
        shell.child(
            div()
                .relative()
                .flex_1()
                .children(tracker)
                .children(cells)
                .children(indicator)
                .children(ghost),
        )
    }
}

/// Flyout window for `fits` slots, against the chevron and aligned on its end, its grid in
/// the surface's frame of reference (popup still unknown), and the point that triggered it.
fn flyout_geometry(
    tray: &TrayState,
    options: Options,
    metrics: &Metrics,
    fits: usize,
    window: &Window,
    cx: &gpui::App,
) -> (Bounds<Pixels>, Grid, gpui::Point<Pixels>) {
    let layout = options.layout;
    let cell = layout.cell();
    let inset = crate::popup::shell_insets();
    let anchor = tray.anchor("tray-chevron", metrics, window, cx);
    let margin = crate::popup_theme::current().flyout_screen_margin;
    let plan = layout.plan(
        fits,
        rows_fitting(
            anchor.room(FLYOUT_GAP + margin),
            inset[0] + inset[2],
            cell.1,
        ),
    );
    let mut grid = Grid {
        popup: 0,
        frame: (0., 0., 0., 0.),
        inset,
        columns: plan.columns,
        rows: plan.rows,
        cell,
        vertical: layout.vertical(plan),
        fits,
    };
    let size = (
        plan.columns as f32 * cell.0 + inset[1] + inset[3],
        plan.rows as f32 * cell.1 + inset[0] + inset[2],
    );
    let bounds = anchor.place(
        options.align,
        gpui::size(px(size.0), px(size.1)),
        FLYOUT_GAP,
        margin,
    );
    let surface = window.bounds().origin;
    grid.frame = (
        f32::from(bounds.origin.x - surface.x),
        f32::from(bounds.origin.y - surface.y),
        size.0,
        size.1,
    );
    (bounds, grid, anchor.trigger())
}

/// Where the inspection card of an icon of the Flyout opens from (Alt + right click, as on the
/// surface): span and edge against the icon's `area` and the Flyout's `window`, both in logical
/// screen coordinates. The card opens beyond the Flyout, away from the surface: over its top
/// against a Bar or Dock at the bottom, beside it against one down a side.
fn info_span(
    side: Edge,
    window: Bounds<Pixels>,
    area: Bounds<Pixels>,
) -> ((Pixels, Pixels), Pixels) {
    if side.lateral() {
        let edge = if side == Edge::Left {
            window.right()
        } else {
            window.left()
        };
        return ((area.top(), area.bottom()), edge);
    }
    let edge = if side == Edge::Top {
        window.bottom()
    } else {
        window.top()
    };
    ((area.left(), area.right()), edge)
}

fn info_anchor(
    side: Edge,
    window: &Window,
    area: Bounds<Pixels>,
    cx: &gpui::App,
) -> crate::popup::Anchor {
    let (span, edge) = info_span(side, window.bounds(), area);
    let anchor = crate::popup::Anchor::in_window(span, edge, window, cx);
    if side.lateral() {
        anchor.beside(side)
    } else {
        anchor
    }
}

/// Opens the Flyout of the rest against the chevron, aligned on its end. `transient`: during a
/// gesture started from the surface, with one more cell for the grabbed icon and without taking the
/// keyboard.
fn open_flyout<V: 'static>(
    view: &mut V,
    access: fn(&mut V) -> &mut TrayState,
    options: Options,
    metrics: &Metrics,
    transient: bool,
    window: &Window,
    cx: &mut Context<V>,
) {
    let link = TrayLink::new(cx.entity().downgrade(), access);
    let tray = access(view);
    tray.reflow = false;
    let pin_hint = pin_hint(metrics);
    let side = metrics.side;
    let fits = split(&tray.icons, &tray.pinned).1.len() + usize::from(transient);
    let (bounds, grid, trigger) = flyout_geometry(tray, options, metrics, fits, window, cx);
    cx.defer(move |cx| {
        crate::popup::open_popup_with(
            cx,
            "tray-flyout".into(),
            crate::popup_theme::Kind::Flyout,
            bounds,
            Some(trigger),
            !transient,
            move |id, cx| {
                link.read(cx, |tray| tray.grid = Some(Grid { popup: id, ..grid }));
                Flyout {
                    id,
                    link,
                    options,
                    columns: grid.columns,
                    focus: cx.focus_handle(),
                    claimed: false,
                    nav: crate::popup::nav::Nav::default(),
                    pin_hint,
                    side,
                }
            },
        );
    });
}

/// The pin button of the list changed the hidden icons: the open Flyout is cut to them again,
/// against the chevron where it now stands. With nothing left hidden it closes; a window not
/// shown yet closes too, its places no longer matching the hidden icons.
fn reflow_flyout<V: 'static>(
    view: &mut V,
    access: fn(&mut V) -> &mut TrayState,
    options: Options,
    metrics: &Metrics,
    window: &Window,
    cx: &mut Context<V>,
) {
    let tray = access(view);
    if !std::mem::take(&mut tray.reflow) {
        return;
    }
    let Some(open) = tray.grid() else {
        return;
    };
    let fits = split(&tray.icons, &tray.pinned).1.len();
    if fits == 0 {
        crate::popup::close_later(open.popup);
        return;
    }
    let (bounds, grid, _) = flyout_geometry(tray, options, metrics, fits, window, cx);
    if crate::popup::resize(open.popup, crate::popup_theme::Kind::Flyout, bounds) {
        tray.grid = Some(Grid {
            popup: open.popup,
            ..grid
        });
    }
}

/// Notification area of the `V` view, whose state `access` returns.
pub fn render<V: 'static>(
    view: &mut V,
    access: fn(&mut V) -> &mut TrayState,
    options: Options,
    metrics: Metrics,
    scale: f32,
    now: Instant,
    cx: &mut Context<V>,
) -> AnyElement {
    let tray = access(view);
    tray.motion = metrics.motion;
    tray.cell = (metrics.size, metrics.gap);
    // Down a side of the screen the area is a column: lengths run down, thicknesses across.
    let lateral = metrics.side.lateral();
    tray.lateral = lateral;
    let along = |element: gpui::Div, length: f32| {
        if lateral {
            element.h(px(length))
        } else {
            element.w(px(length))
        }
    };
    let across = |element: gpui::Div, length: f32| {
        if lateral {
            element.w(px(length))
        } else {
            element.h(px(length))
        }
    };
    tray.settled(now);
    if tray.icons.is_empty() {
        return div().into_any_element();
    }
    let (shown, hidden) = split(&tray.icons, &tray.pinned);
    let expanded = tray.expanded(options, now);
    let color = crate::dock_theme::color;
    // Rasterized for the most a wave magnifies them: sharp under it, without an image per step.
    let side = (metrics.icon * metrics.peak * scale).round().max(1.) as u32;
    let drag = tray.drag.clone().filter(|drag| drag.live);

    let icon = |tray: &mut TrayState, icon: &SystrayIcon| -> AnyElement {
        let image = tray.icon_image(icon, side);
        let id = icon.id.clone();
        let key = format!("tray-{id}");
        let pinnable = (!icon.app.is_empty()).then(|| icon.app.clone());
        let inspected = crate::tray_info::Icon {
            id: id.clone(),
            app: icon.app.clone(),
            tooltip: icon.tooltip.clone(),
        };
        let (right, info_key) = (id.clone(), key.clone());
        let pressed = icon.clone();
        let bounds = tray.bounds.clone();
        let own = key.clone();
        let wave = tray.wave(&key, now);
        let name = SharedString::from(key.clone());
        // What is seen of the cell: its shape, lit while the hand is on its place.
        let face = div()
            .flex_none()
            .size(px(metrics.size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(metrics.radius))
            .when(!crate::pick::active(), |element| {
                element.group_hover(name.clone(), move |style| hovered(style, &metrics))
            })
            .child(match image {
                // The icon leans with the wind where it stands, its cell stays upright.
                Some(image) => metrics
                    .wind
                    .lean(metrics.side, img(image).size(px(metrics.icon))),
                None => div()
                    .text_size(px(10.))
                    .child(icon.tooltip.chars().next().unwrap_or('•').to_string())
                    .into_any_element(),
            });
        // Its place answers the hand, as large as the wave draws it.
        waved(
            div()
                .id(name.clone())
                .group(name)
                .relative()
                .flex_none()
                .child(probe(&tray.bounds, key)),
            face,
            (metrics.size, metrics.size),
            wave,
            metrics.side,
        )
        .on_mouse_down(
            MouseButton::Left,
            // Alt + click pins or sends the icon back behind the chevron (`togglePin`);
            // otherwise the press arms the gesture, and the release without gesture makes the
            // click.
            cx.listener(move |view, event: &gpui::MouseDownEvent, _, cx| {
                let tray = access(view);
                tray.finish_settle();
                if event.modifiers.alt
                    && let Some(app) = &pinnable
                {
                    tray.toggle_pin(app);
                    cx.notify();
                    return;
                }
                let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                let corner = bounds.borrow().get(&own).map_or((x, y), |area| {
                    (f32::from(area.origin.x), f32::from(area.origin.y))
                });
                tray.press(&pressed, (x, y), corner, metrics.size);
                cx.notify();
            }),
        )
        // Release on the icon: a quick click finishes before the global tracking is set.
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseUpEvent, _, cx| {
                access(view).release(event.click_count);
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            // Alt + right click inspects the icon instead of relaying the click
            // (`showTrayInfo`).
            cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                // An icon has its own menu: the surface behind it offers Carve only between
                // the items.
                cx.stop_propagation();
                let tray = access(view);
                if event.modifiers.alt {
                    let anchor = tray.anchor(&info_key, &metrics, window, cx);
                    let commands = crate::popup::link(tray.surface.clone());
                    let icon = inspected.clone();
                    cx.defer(move |cx| {
                        crate::tray_info::open(
                            cx,
                            anchor,
                            icon,
                            commands,
                            crate::tray_info::Origin::Surface,
                        )
                    });
                    return;
                }
                tray.send(
                    loof_ipc::systray::method::ACTIVATE,
                    json!({ "id": right, "button": "right" }),
                );
            }),
        )
        .into_any_element()
    };
    // Room reserved for the drop: a whole cell, or a fraction while the neighbors
    // slide (the negative margin absorbs the row's gap).
    // The ghost and the insertion bar float above the surface, or above the area alone when it
    // is already raised.
    let raised = metrics.raised;
    let over = move |element: gpui::Div, priority: usize| {
        if raised {
            element.into_any_element()
        } else {
            gpui::deferred(element)
                .with_priority(priority)
                .into_any_element()
        }
    };
    let opened = tray.shift.value(now);
    let previous = tray
        .previous
        .clone()
        .filter(|_| drag.is_some() && opened < 1.);
    let slot_bounds = tray.bounds.clone();
    let slot = |key: &str, amount: f32| {
        let place = across(div().relative().flex_none(), metrics.size)
            .child(probe(&slot_bounds, key.to_owned()));
        if amount >= 1. {
            along(place, metrics.size).into_any_element()
        } else {
            let place = along(place, amount * (metrics.size + metrics.gap));
            if lateral {
                place.mt(px(-metrics.gap)).into_any_element()
            } else {
                place.ml(px(-metrics.gap)).into_any_element()
            }
        }
    };
    // A group: its icons without the grabbed one, the drop slot if it is targeted, and the one it
    // has just left as long as it is closing.
    let group = |view: &mut V, icons: &[SystrayIcon], pins: bool| -> Vec<AnyElement> {
        let mut children = Vec::new();
        let target = drag.as_ref().filter(|drag| drag.pins == pins);
        let left = previous.as_ref().filter(|(in_pins, _)| *in_pins == pins);
        let places = |children: &mut Vec<AnyElement>, before: Option<&str>| {
            if left.is_some_and(|(_, at)| at.as_deref() == before) {
                children.push(slot("tray-slot-old", 1. - opened));
            }
            if target.is_some_and(|drag| drag.before.as_deref() == before) {
                children.push(slot("tray-slot", opened));
            }
        };
        for entry in icons {
            if drag.as_ref().is_some_and(|drag| drag.id == entry.id) {
                continue;
            }
            places(&mut children, Some(entry.id.as_str()));
            children.push(icon(&mut *access(view), entry));
        }
        places(&mut children, None);
        children
    };

    let row = || {
        div()
            .flex()
            .when(lateral, |row| row.flex_col())
            .flex_none()
            .items_center()
            .gap(px(metrics.gap))
    };
    let span = |count: f32| (count * (metrics.size + metrics.gap) - metrics.gap).max(0.);
    let (pins_count, _) = access(view).counts(&shown, &hidden, now);
    // What the waves of a Dock add to each row.
    let pins_growth = access(view).growth_of(&shown, metrics.size, now);
    let rest_growth = access(view).growth_of(&hidden, metrics.size, now);
    // Explicit width: the slots that open and close do not make the row move.
    let pins_bounds = access(view).bounds.clone();
    let pins = along(row().relative(), span(pins_count) + pins_growth)
        .child(probe(&pins_bounds, "tray-row-pins".into()))
        .children(group(view, &shown, true));
    let rest: Vec<AnyElement> = if options.inline && !hidden.is_empty() {
        group(view, &hidden, false)
    } else {
        Vec::new()
    };

    // Tracking of the gesture outside the icon: movements and release, wherever they happen.
    let tray = access(view);
    let armed = tray.drag.as_ref().is_some_and(|drag| drag.settle.is_none());
    let this = cx.entity().downgrade();
    let tracker = armed.then(|| {
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moved = this.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                        let _ = moved.update(cx, |view, cx| {
                            if access(view).drag_to(x, y, options) {
                                if access(view).wants_flyout(options) {
                                    open_flyout(view, access, options, &metrics, true, window, cx);
                                }
                                cx.notify();
                            }
                        });
                    }
                });
                let released = this.clone();
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && event.button == MouseButton::Left {
                        let count = event.click_count;
                        let _ = released.update(cx, |view, cx| {
                            access(view).release(count);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    });
    // Pinned from the Flyout list: once this frame has placed the chevron, the Flyout is cut again.
    let reflow = tray.reflow.then(|| {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_next_frame(move |window, cx| {
                    let _ = this.update(cx, |view, cx| {
                        reflow_flyout(view, access, options, &metrics, window, cx);
                    });
                });
            },
        )
        .absolute()
        .size_0()
    });
    let root = tray
        .bounds
        .borrow()
        .get("tray-root")
        .map_or((0., 0.), |area| {
            (f32::from(area.origin.x), f32::from(area.origin.y))
        });
    let motion = metrics.motion;
    // Ghost: the grabbed icon follows the pointer, above the rest of the surface; released, it
    // flies to its slot and settles there.
    let ghost = drag.as_ref().map(|drag| {
        let pointer = (drag.pointer.0 - drag.grab.0, drag.pointer.1 - drag.grab.1);
        let frame = ghost_frame(drag, motion, pointer, tray.target(drag), now);
        let big = (metrics.icon * frame.scale * scale).round().max(1.) as u32;
        let image = tray
            .icons
            .iter()
            .find(|icon| icon.id == drag.id)
            .cloned()
            .and_then(|icon| tray.icon_image(&icon, big.max(side)));
        let half = drag.size / 2.;
        let center = (
            frame.corner.0 + half - root.0,
            frame.corner.1 + half - root.1,
        );
        let cell = (metrics.size, metrics.icon);
        over(ghost_element(&frame, center, cell, motion, image), 3)
    });
    // Insertion bar: at the edge of the drop slot, sliding from the vacated slot. In Flyout
    // mode, the rest has its slots in the Flyout grid, not in the surface.
    let here = |pins: bool| pins || options.inline;
    let indicator = drag
        .as_ref()
        .filter(|drag| drag.settle.is_none() && here(drag.pins))
        .and_then(|_| {
            let bounds = tray.bounds.borrow();
            let to = *bounds.get("tray-slot")?;
            let from = previous
                .as_ref()
                .filter(|(pins, _)| here(*pins))
                .and_then(|_| bounds.get("tray-slot-old").copied())
                .unwrap_or(to);
            let progress = tray.insertion.value(now);
            let x = lerp(f32::from(from.origin.x), f32::from(to.origin.x), progress);
            let y = lerp(f32::from(from.origin.y), f32::from(to.origin.y), progress);
            let at = (x - root.0, y - root.1);
            let bar = insertion_bar(at, metrics.size, lateral, motion, metrics.indicator);
            Some(over(bar, 2))
        });

    let mut root = row()
        .relative()
        .child(probe(&tray.bounds, "tray-root".into()))
        .children(tracker)
        .children(reflow);
    if hidden.is_empty() {
        return root
            .child(pins)
            .children(indicator)
            .children(ghost)
            .into_any_element();
    }

    let reveal = tray.reveal.value(now);
    let (_, rest_count) = tray.counts(&shown, &hidden, now);
    // `updateTrayChevron`: inline, toward the folded rest; in Flyout, toward the screen when closed
    // and toward the surface when open.
    let rotation = chevron_rotation(
        metrics.side,
        options.inline,
        expanded,
        crate::popup::is_open_from("tray-flyout"),
    );
    let chevron_length = TrayState::chevron_length(&metrics);
    let chevron_face = across(
        along(div().flex_none(), chevron_length),
        metrics.chevron_height,
    )
    .flex()
    .items_center()
    .justify_center()
    .rounded(px(metrics.radius))
    .when(!crate::pick::active(), |element| {
        element.group_hover("tray-chevron", move |style| hovered(style, &metrics))
    })
    .child(
        metrics.wind.lean(
            metrics.side,
            img(crate::glyphs::chevron(
                rotation,
                metrics.muted,
                CHEVRON,
                scale * metrics.peak,
            ))
            .size(px(CHEVRON)),
        ),
    );
    let toggle = waved(
        div()
            .id("tray-chevron")
            .group("tray-chevron")
            .relative()
            .flex_none()
            .child(probe(&tray.bounds, "tray-chevron".into())),
        chevron_face,
        (chevron_length, metrics.chevron_height),
        tray.wave("tray-chevron", now),
        metrics.side,
    )
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |view, _: &gpui::MouseDownEvent, window, cx| {
            if options.inline {
                let tray = access(view);
                let open = !tray.expanded.unwrap_or(false);
                tray.expanded = Some(open);
                let now = Instant::now();
                tray.reveal
                    .retarget(if open { 1. } else { 0. }, now, REVEAL_MS, REVEAL);
                cx.notify();
                return;
            }
            if !crate::popup::is_open_from("tray-flyout") {
                open_flyout(view, access, options, &metrics, false, window, cx);
            }
        }),
    );

    let wrap = options.inline.then(|| {
        let rule = across(along(div().relative().flex_none(), 1.), metrics.rule_height)
            .map(|rule| {
                if lateral {
                    rule.my(px(3.))
                } else {
                    rule.mx(px(3.))
                }
            })
            .bg(color(metrics.hairline))
            .child(probe(&tray.bounds, "tray-sep".into()));
        let content = HAIRLINE
            + metrics.gap
            + (rest_count * (metrics.size + metrics.gap) - metrics.gap).max(0.)
            + rest_growth;
        let rest = along(
            row().relative(),
            (rest_count * (metrics.size + metrics.gap) - metrics.gap).max(0.) + rest_growth,
        )
        .child(probe(&tray.bounds, "tray-row-rest".into()))
        .children(rest);
        let inner = if options.chevron_end {
            row().child(rule).child(rest)
        } else {
            row().child(rest).child(rule)
        };
        // `.tray-rest-wrap`: width and opacity follow the unfolding, the content is clipped.
        along(div().flex_none(), content * reveal)
            .overflow_hidden()
            .opacity(reveal)
            .child(inner)
    });
    if options.chevron_end {
        root = root.child(pins).children(wrap).child(toggle);
    } else {
        root = root.child(toggle).children(wrap).child(pins);
    }
    root.children(indicator).children(ghost).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(id: &str, app: &str, system: bool) -> SystrayIcon {
        SystrayIcon {
            id: id.into(),
            app: app.into(),
            order_key: String::new(),
            system,
            tooltip: String::new(),
            icon: None,
        }
    }

    #[test]
    fn the_product_icon_is_pinned_and_folded_like_any_other() {
        let icons = [
            icon("1", "discord.exe", false),
            icon("2", "loof-core", true),
            icon("3", "steam.exe", false),
        ];
        let ids = |icons: &[SystrayIcon]| icons.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        // Pinned by the core, it follows the pin order.
        let (shown, hidden) = split(&icons, &["steam.exe".into(), "loof-core".into()]);
        assert_eq!(ids(&shown), ["3", "2"]);
        assert_eq!(ids(&hidden), ["1"]);
        // Unpinned by the user, it joins the rest.
        let (shown, hidden) = split(&icons, &["steam.exe".into()]);
        assert_eq!(ids(&shown), ["3"]);
        assert_eq!(ids(&hidden), ["1", "2"]);
        assert_eq!(
            pinned_apps(&["a".into(), "b".into(), "a".into()]),
            ["a", "b"]
        );
    }

    #[test]
    fn the_inspection_card_of_a_flyout_icon_opens_beyond_the_flyout_away_from_the_surface() {
        let window = Bounds::new(point(px(400.), px(300.)), gpui::size(px(200.), px(100.)));
        let area = Bounds::new(point(px(420.), px(320.)), gpui::size(px(40.), px(40.)));
        let span_x = (px(420.), px(460.));
        let span_y = (px(320.), px(360.));
        // Surface at the bottom: over the top of the Flyout; at the top: from its bottom.
        assert_eq!(info_span(Edge::Bottom, window, area), (span_x, px(300.)));
        assert_eq!(info_span(Edge::Top, window, area), (span_x, px(400.)));
        // Down a side: beside the Flyout, on the icon's height.
        assert_eq!(info_span(Edge::Left, window, area), (span_y, px(600.)));
        assert_eq!(info_span(Edge::Right, window, area), (span_y, px(400.)));
    }

    #[test]
    fn a_drop_inserts_the_source_before_its_target() {
        let icons = [
            icon("1", "a", false),
            icon("2", "b", false),
            icon("3", "gloof", true),
            icon("4", "c", false),
        ];
        assert_eq!(
            order_after_drop(&icons, "c", Some("a")),
            ["c", "a", "b", "gloof"]
        );
        assert_eq!(
            order_after_drop(&icons, "a", None),
            ["b", "gloof", "c", "a"]
        );
    }

    fn motion() -> DragMotion {
        let tint = Rgba::new(0.78, 0.53, 0.83, 1.);
        DragMotion {
            pickup_scale: 1.22,
            ghost_background: Rgba::new(1., 1., 1., 0.055),
            ghost_radius: 6.,
            lift_ms: 140.,
            drop_ms: 160.,
            drop_arc: 6.,
            neighbor_ms: 150.,
            landing_ms: 220.,
            bounce_scale: 1.16,
            glow_color: tint,
            glow: 10.,
            indicator_color: tint,
            indicator_glow: 6.,
            insertion_ms: 120.,
        }
    }

    #[test]
    fn the_ghost_flies_in_an_arc_then_bounces_and_fades_on_its_place() {
        let now = Instant::now();
        let at = |ms: u64| now + std::time::Duration::from_millis(ms);
        let motion = motion();
        let mut drag = Drag {
            id: "1".into(),
            app: "a".into(),
            key: "a".into(),
            start: (0., 0.),
            pointer: (0., 0.),
            grab: (0., 0.),
            size: 20.,
            live: true,
            pins: true,
            before: None,
            lifted: now,
            settle: None,
        };
        // Pickup: from .92 to the pickup scale.
        let lifting = ghost_frame(&drag, Some(motion), (5., 5.), None, now);
        assert_eq!((lifting.scale, lifting.opacity), (0.92, 0.5));
        let lifted = ghost_frame(&drag, Some(motion), (5., 5.), None, at(140));
        assert!((lifted.scale - 1.22).abs() < 1e-4);
        // Released at (0, 0), landed at (40, 0): the arc passes above the middle.
        drag.settle = Some((now, (0., 0.)));
        let target = Some((40., 0.));
        let flight: Vec<f32> = (1..16)
            .map(|step| {
                ghost_frame(&drag, Some(motion), (0., 0.), target, at(step * 10))
                    .corner
                    .1
            })
            .collect();
        assert!(flight.iter().any(|y| *y < -5.), "{flight:?}");
        let peak = ghost_frame(&drag, Some(motion), (0., 0.), target, at(160 + 121));
        assert_eq!(peak.corner, (40., 0.));
        assert!(
            peak.scale > 1.15 && peak.glow > 0.95,
            "{:?}",
            (peak.scale, peak.glow)
        );
        let landed = ghost_frame(&drag, Some(motion), (0., 0.), target, at(160 + 220));
        assert_eq!((landed.scale, landed.opacity, landed.glow), (1., 0., 0.));
        // Without the Effect, the ghost follows the pointer as is.
        let plain = ghost_frame(&drag, None, (7., 3.), target, now);
        assert_eq!((plain.corner, plain.scale), ((7., 3.), 1.));
    }

    /// The Flyout lies on the popup, not on the surface: a white icon redrawn for a light tile stays
    /// white on a dark popup, and a new popup style reaches the images already built.
    #[test]
    fn the_flyout_draws_its_icons_for_the_popup_and_follows_its_style() {
        use crate::icon_filter::Ground;
        use loof_style::Rgba;
        let popup = |color: &str| {
            let values = [("surfaces.flyout.background.color", color)]
                .map(|(id, value)| (id.to_owned(), value.to_owned()));
            crate::theme_captures::style(loof_style::popup::tokens(), &values.into())
        };
        let (commands, _) = std::sync::mpsc::channel();
        let surface = loof_ipc::SurfaceId::new_public("dock").unwrap();
        let dir = crate::theme_captures::icons();
        let mut tray = TrayState::new(commands, surface, dir.clone());
        tray.set_filter(IconFilter::from_style(
            &loof_style::dock::defaults(),
            &loof_style::dock::application_icon(),
            Ground {
                background: Rgba::new(0.93, 0.88, 0.83, 1.),
                text: Rgba::new(0.25, 0.22, 0.2, 1.),
            },
        ));
        let url = crate::theme_captures::icon("white");
        let original = crate::dock::load_icon(&dir, &url, 32, None).unwrap();

        crate::popup_theme::set_style(&popup("#101014"));
        let on_the_tile = tray.image(&url, 32).unwrap();
        assert_ne!(on_the_tile.bytes(), original.bytes(), "the tile is light");
        let on_a_dark_popup = tray.flyout_image(&url, 32).unwrap();
        assert_eq!(on_a_dark_popup.bytes(), original.bytes());

        crate::popup_theme::set_style(&popup("#f4f0ea"));
        let on_a_light_popup = tray.flyout_image(&url, 32).unwrap();
        assert_ne!(on_a_light_popup.bytes(), original.bytes());
    }

    /// The icon of gloof is a bitmap like any other, and `Icon treatment` recolors it as it
    /// recolors the others, on the surface and in the Flyout; `Icon color` has no hold on it.
    #[test]
    fn the_icon_of_gloof_takes_the_treatment_of_every_icon() {
        use crate::icon_filter::Ground;
        let (commands, _) = std::sync::mpsc::channel();
        let surface = loof_ipc::SurfaceId::new_public("dock").unwrap();
        let dir = crate::theme_captures::icons();
        let mut tray = TrayState::new(commands, surface, dir.clone());
        let url = crate::theme_captures::icon("white");
        let with_bitmap = |system: bool| SystrayIcon {
            icon: Some(url.clone()),
            ..icon("1", "loof-core", system)
        };
        let (own, other) = (with_bitmap(true), with_bitmap(false));
        let bitmap = crate::dock::load_icon(&dir, &url, 32, None).unwrap();
        let bytes = |image: Option<Arc<gpui::Image>>| image.unwrap().bytes().to_vec();
        assert_eq!(bytes(tray.icon_image(&own, 32)), bitmap.bytes());

        // A light tile: the white icons are redrawn, gloof's exactly as the other application's.
        tray.set_filter(IconFilter::from_style(
            &loof_style::dock::defaults(),
            &loof_style::dock::application_icon(),
            Ground {
                background: Rgba::new(0.93, 0.88, 0.83, 1.),
                text: Rgba::new(0.25, 0.22, 0.2, 1.),
            },
        ));
        let treated = bytes(tray.icon_image(&other, 32));
        assert_ne!(treated, bitmap.bytes());
        assert_eq!(bytes(tray.icon_image(&own, 32)), treated);
        assert_eq!(
            bytes(tray.flyout_icon_image(&own, 32)),
            bytes(tray.flyout_icon_image(&other, 32))
        );
    }

    /// An icon that redraws itself hands a new URL at each change, and an application that
    /// restarts gives its icon a new id. The images and the bounds of what the area no longer shows
    /// go; those of the icons shown, and of the area itself, stay.
    #[test]
    fn the_images_and_bounds_of_departed_icons_are_let_go() {
        let (commands, _) = std::sync::mpsc::channel();
        let surface = loof_ipc::SurfaceId::new_public("bar").unwrap();
        let mut tray = TrayState::new(commands, surface, std::path::PathBuf::new());
        let shown = |url: &str, id: &str| SystrayIcon {
            icon: Some(url.to_owned()),
            ..icon(id, "meter.exe", false)
        };
        let bounds = Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(20.), px(20.)));
        tray.bounds.borrow_mut().insert("tray-root".into(), bounds);
        for frame in 0..10 * MAX_TRAY_IMAGES {
            let url = format!("https://loof.icons/{frame}.png");
            let id = format!("{frame:x}:1");
            tray.images.insert((url.clone(), 32, false), None);
            tray.bounds
                .borrow_mut()
                .insert(format!("tray-{id}"), bounds);
            tray.snapshot(vec![shown(&url, &id)], Vec::new());
            assert!(tray.images.len() <= MAX_TRAY_IMAGES + 1, "frame {frame}");
            assert!(tray.images.contains_key(&(url, 32, false)), "frame {frame}");
            let painted = tray.bounds.borrow();
            assert_eq!(painted.len(), 2, "frame {frame}");
            assert!(
                painted.contains_key("tray-root") && painted.contains_key(&format!("tray-{id}"))
            );
        }
    }

    /// The images the area forgets are queued to leave GPUI; those it keeps are not.
    #[test]
    fn the_images_the_area_forgets_leave_gpui_too() {
        let (commands, _) = std::sync::mpsc::channel();
        let surface = loof_ipc::SurfaceId::new_public("bar").unwrap();
        let mut tray = TrayState::new(commands, surface, std::path::PathBuf::new());
        let image =
            |byte: u8| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![byte]));
        let (bar, flyout) = (image(1), image(2));
        tray.images
            .insert(("bar".into(), 32, false), Some(bar.clone()));
        tray.images
            .insert(("flyout".into(), 32, true), Some(flyout.clone()));
        tray.forget_images(|(_, _, flyout)| !flyout);
        assert_eq!(crate::image_release::queued(), vec![flyout.id()]);
        // A new treatment: every image is redone.
        tray.forget_images(|_| false);
        assert_eq!(crate::image_release::queued(), vec![flyout.id(), bar.id()]);
        assert!(tray.images.is_empty());
    }

    #[test]
    fn a_new_folding_declared_without_a_restart_applies() {
        let (commands, _) = std::sync::mpsc::channel();
        let surface = loof_ipc::SurfaceId::new_public("bar").unwrap();
        let mut tray = TrayState::new(commands, surface, std::path::PathBuf::new());
        let now = Instant::now();
        let folded = Options::parse(&serde_json::json!({}));
        assert!(!tray.expanded(folded, now));
        // The user's own unfolding holds while the declaration stays.
        tray.expanded = Some(true);
        assert!(tray.expanded(folded, now));
        // `collapsed = false` saved live: unfolded, then folded again by `collapsed = true`.
        let unfolded = Options::parse(&serde_json::json!({ "collapsed": false }));
        assert!(tray.expanded(unfolded, now));
        tray.expanded = Some(false);
        assert!(!tray.expanded(unfolded, now));
        assert!(!tray.expanded(folded, now));
    }

    #[test]
    fn the_left_place_closes_while_the_new_one_opens() {
        let (commands, _) = std::sync::mpsc::channel();
        let surface = loof_ipc::SurfaceId::new_public("bar").unwrap();
        let mut tray = TrayState::new(commands, surface, std::path::PathBuf::new());
        let icons = vec![
            icon("1", "a", false),
            icon("2", "b", false),
            icon("3", "c", false),
        ];
        tray.snapshot(icons.clone(), vec!["a".into(), "b".into(), "c".into()]);
        tray.motion = Some(motion());
        let now = Instant::now();
        tray.drag = Some(Drag {
            id: "1".into(),
            app: "a".into(),
            key: "a".into(),
            start: (0., 0.),
            pointer: (0., 0.),
            grab: (0., 0.),
            size: 20.,
            live: true,
            pins: true,
            before: Some("2".into()),
            lifted: now,
            settle: None,
        });
        tray.cell = (20., 6.);
        tray.bounds.borrow_mut().insert(
            "tray-row-pins".into(),
            Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(66.), px(20.))),
        );
        // The pointer goes past the last icon: the slot leaves the start of the row.
        let options = Options {
            chevron_end: true,
            inline: true,
            collapsed: true,
            layout: Layout::default(),
            align: crate::popup::Align::End,
        };
        assert!(tray.drag_to(200., 0., options));
        assert_eq!(tray.previous, Some((true, Some("2".into()))));
        let (shown, hidden) = split(&tray.icons, &tray.pinned);
        let (pins, _) = tray.counts(&shown, &hidden, Instant::now());
        // Two icons, one slot opening and one closing: always three cells in all.
        assert!((pins - 3.).abs() < 1e-4, "{pins}");
        assert!(tray.shift.running(Instant::now()));
    }

    /// 3-column Flyout on 2 rows, above a surface whose top edge is at y = 0.
    fn grid() -> Grid {
        Grid {
            popup: 0,
            frame: (100., -80., 3. * TRAY_CELL + 14., 2. * TRAY_CELL + 14.),
            inset: [7.; 4],
            columns: 3,
            rows: 2,
            cell: (TRAY_CELL, TRAY_CELL),
            vertical: false,
            fits: 3,
        }
    }

    const LIST: Layout = Layout::List {
        overflow: Overflow::Grow,
    };

    /// List of 3 rows in the same place: a column of wide slots.
    fn list() -> Grid {
        Grid {
            frame: (100., -110., LIST_ROW + 14., 3. * TRAY_CELL + 14.),
            columns: 1,
            rows: 3,
            cell: LIST.cell(),
            vertical: true,
            ..grid()
        }
    }

    const FLYOUT: Options = Options {
        chevron_end: true,
        inline: false,
        collapsed: true,
        layout: Layout::Grid {
            columns: FLYOUT_COLUMNS,
        },
        align: crate::popup::Align::End,
    };

    #[test]
    fn the_flyout_layouts_parse_and_shape_their_places() {
        let parse = |options: Value| Options::parse(&options).layout;
        assert_eq!(parse(json!({})), Layout::Grid { columns: 6 });
        assert_eq!(
            parse(json!({ "flyout_columns": 3 })),
            Layout::Grid { columns: 3 }
        );
        // Out of range, the count is brought back to 2–8.
        assert_eq!(
            parse(json!({ "flyout_columns": 1 })),
            Layout::Grid { columns: 2 }
        );
        assert_eq!(
            parse(json!({ "flyout_columns": 40 })),
            Layout::Grid { columns: 8 }
        );
        assert_eq!(parse(json!({ "flyout_layout": "list" })), LIST);
        assert_eq!(
            parse(json!({ "flyout_layout": "strip" })),
            Layout::Strip { vertical: false }
        );
        assert_eq!(
            parse(json!({ "flyout_layout": "strip", "strip_orientation": "vertical" })),
            Layout::Strip { vertical: true }
        );
        // The grid wraps after its columns; the strip and the list never wrap.
        let grid = Layout::Grid { columns: 6 };
        let places = |layout: Layout, count| {
            let plan = layout.plan(count, 40);
            (plan.columns, plan.rows)
        };
        assert_eq!(places(grid, 0), (1, 1));
        assert_eq!(places(grid, 4), (4, 1));
        assert_eq!(places(grid, 7), (6, 2));
        assert_eq!(places(Layout::Grid { columns: 3 }, 9), (3, 3));
        assert_eq!(places(Layout::Strip { vertical: false }, 9), (9, 1));
        assert_eq!(places(Layout::Strip { vertical: true }, 9), (1, 9));
        assert_eq!(places(LIST, 9), (1, 9));
        assert!(LIST.vertical(LIST.plan(9, 40)) && !grid.vertical(grid.plan(9, 40)));
        assert_eq!(LIST.cell(), (LIST_ROW, TRAY_CELL));
    }

    /// The list with the overflow `value`, as the registry spells it.
    fn overflow(value: &str) -> Layout {
        Options::parse(&json!({ "flyout_layout": "list", "list_overflow": value })).layout
    }

    #[test]
    fn the_list_overflow_is_read_from_the_config_and_only_applies_to_the_list() {
        let list = |overflow| Layout::List { overflow };
        assert_eq!(overflow("grow"), list(Overflow::Grow));
        assert_eq!(overflow("columns"), list(Overflow::Columns));
        // Unknown, missing, or the retired "scroll" of a stored config: the default, Grow.
        assert_eq!(overflow("scroll"), list(Overflow::Grow));
        assert_eq!(overflow("bogus"), list(Overflow::Grow));
        assert_eq!(
            Options::parse(&json!({ "flyout_layout": "list" })).layout,
            list(Overflow::Grow)
        );
        // The grid ignores it.
        let grid = Options::parse(&json!({ "list_overflow": "columns" })).layout;
        assert_eq!(grid, Layout::default());
        assert_eq!(grid.plan(30, 40).rows, 5);
    }

    #[test]
    fn grow_adds_a_row_per_icon_whatever_the_screen() {
        let grow = overflow("grow");
        for (count, fit) in [(4, 40), (12, 40), (13, 40), (30, 9)] {
            let plan = grow.plan(count, fit);
            assert_eq!((plan.columns, plan.rows), (1, count));
        }
    }

    #[test]
    fn two_columns_start_beyond_twelve_icons_and_the_rows_read_left_to_right() {
        let columns = overflow("columns");
        let twelve = columns.plan(12, 40);
        assert_eq!((twelve.columns, twelve.rows), (1, 12));
        // The thirteenth icon makes two columns of seven rows (the last place empty).
        let thirteen = columns.plan(13, 40);
        assert_eq!((thirteen.columns, thirteen.rows), (2, 7));
        assert!(!columns.vertical(thirteen) && columns.vertical(twelve));
        let forty = columns.plan(40, 40);
        assert_eq!((forty.columns, forty.rows), (2, 20));
        // A short screen lowers the threshold; once two columns do not fit either, the window
        // simply grows with its rows, it never scrolls.
        let short = columns.plan(11, 8);
        assert_eq!((short.columns, short.rows), (2, 6));
        assert_eq!(columns.plan(8, 8).columns, 1);
        let long = columns.plan(40, 8);
        assert_eq!((long.columns, long.rows), (2, 20));
        assert_eq!(columns.plan(40, 0).columns, 2);
    }

    #[test]
    fn the_rows_a_screen_fits_are_counted_around_the_frame_of_the_window() {
        assert_eq!(rows_fitting(14. + 12. * TRAY_CELL, 14., TRAY_CELL), 12);
        assert_eq!(rows_fitting(14. + 12. * TRAY_CELL - 1., 14., TRAY_CELL), 11);
        assert_eq!(rows_fitting(5., 14., TRAY_CELL), 1);
    }

    #[test]
    fn a_gesture_aims_at_the_places_of_a_list_in_two_columns() {
        let two = Grid {
            frame: (100., -400., 2. * LIST_ROW + 14., 8. * TRAY_CELL + 14.),
            columns: 2,
            rows: 8,
            vertical: false,
            fits: 15,
            ..list()
        };
        let (left, top) = two.origin();
        // A row of places is read left to right, then down.
        let at = two.unrolled(left + LIST_ROW + 20., top + 2.5 * TRAY_CELL);
        assert_eq!(at, 2. * 2. * LIST_ROW + LIST_ROW + 20.);
        // Beyond the window the pointer is held at its edge.
        assert_eq!(two.unrolled(left - 40., top - 40.), 0.);
        assert!(two.unrolled(left + 900., top + 900.) < 8. * 2. * LIST_ROW);
    }

    #[test]
    fn alt_enter_is_the_pin_chord_and_nothing_else_is() {
        let stroke = |text: &str| gpui::Keystroke::parse(text).expect("a keystroke");
        assert!(is_pin_chord(&stroke("alt-enter")));
        assert!(!is_pin_chord(&stroke("enter")));
        assert!(!is_pin_chord(&stroke("alt-space")));
        assert!(!is_pin_chord(&stroke("ctrl-alt-enter")));
        assert!(!is_pin_chord(&stroke("alt-shift-enter")));
    }

    #[test]
    fn the_wave_of_a_dock_takes_each_cell_at_its_place_and_lengthens_the_area() {
        // One pinned icon on the surface, three behind the chevron.
        let (mut tray, _sent) = flyout_tray();
        let metrics = metrics();
        let options = Options::parse(&json!({}));
        let now = Instant::now();
        let places = tray.wave_places(options, &metrics, now);
        let rest = tray.width(options, &metrics, now);
        let keys: Vec<&str> = places.iter().map(|(key, ..)| key.as_str()).collect();
        assert!(
            keys.contains(&"tray-1") && keys.contains(&"tray-chevron"),
            "{keys:?}"
        );
        for (key, center, length) in &places {
            assert!(
                center - length / 2. > -0.01 && center + length / 2. < rest + 0.01,
                "{key} at {center} in {rest}"
            );
        }
        // Each cell under a wave of 1.5 is half its length longer, and so is the area.
        let lengths: f32 = places.iter().map(|(.., length)| length).sum();
        let targets = places.iter().map(|(key, ..)| (key.clone(), 1.5)).collect();
        tray.retarget_waves(targets, now, 0., EMPHASIS);
        let later = now + std::time::Duration::from_secs(1);
        assert!((tray.growth(&metrics, later) - lengths * 0.5).abs() < 0.01);
        // Out of the wave, the cells come back to rest and are forgotten.
        tray.retarget_waves(Vec::new(), later, 0., EMPHASIS);
        let rested = later + std::time::Duration::from_secs(1);
        assert_eq!(tray.growth(&metrics, rested), 0.);
        assert!(!tray.retarget_waves(Vec::new(), rested, 0., EMPHASIS));
        assert!(tray.waves.is_empty());
    }

    fn metrics() -> Metrics {
        Metrics {
            size: 30.,
            icon: 16.,
            gap: 4.,
            radius: 6.,
            hover: Rgba::new(1., 1., 1., 0.1),
            outline: None,
            chevron_min: 20.,
            chevron_height: 20.,
            rule_height: 14.,
            window_edge: true,
            muted: Rgba::new(1., 1., 1., 0.5),
            hairline: Rgba::new(1., 1., 1., 0.1),
            side: Edge::Bottom,
            indicator: Rgba::new(1., 1., 1., 0.5),
            motion: None,
            raised: false,
            peak: 1.,
            wind: crate::wind_lean::Gust::CALM,
        }
    }

    #[test]
    fn the_pin_tooltip_names_the_surface_and_the_key() {
        let mut metrics = metrics();
        assert_eq!(pin_hint(&metrics), "Pin to the Bar (Alt+Enter)");
        metrics.window_edge = false;
        assert_eq!(pin_hint(&metrics), "Pin to the Dock (Alt+Enter)");
    }

    #[test]
    fn the_flyout_list_reads_down_its_column() {
        let list = list();
        let (left, top) = list.origin();
        // Second row, lower half: one place and a half down, wherever the pointer is across.
        assert_eq!(
            list.unrolled(left + 200., top + 1.5 * TRAY_CELL),
            1.5 * TRAY_CELL
        );
        assert_eq!(list.unrolled(left, top - 40.), 0.);
        assert!(list.unrolled(left, top + 500.) < 3. * TRAY_CELL);
        assert_eq!(list.step(), TRAY_CELL);
        // Places stack down the column, a whole row apart.
        assert_eq!(list.cell(2), (0., 2. * TRAY_CELL));
        assert_eq!(list.resting(1, Some(1), None, 1.), (0., 2. * TRAY_CELL));
    }

    #[test]
    fn a_gesture_reorders_the_flyout_list() {
        let (mut tray, _sent) = flyout_tray();
        let list = list();
        let (left, top) = list.origin();
        // b, c, d down the list: c is pressed across its row, then carried below d.
        let hidden = tray.icons[2].clone();
        let pointer = (left + 150., top + 1.5 * TRAY_CELL);
        tray.press(
            &hidden,
            pointer,
            (pointer.0 - TRAY_CELL / 2., top + TRAY_CELL),
            TRAY_CELL,
        );
        assert!(tray.aim(pointer.0, pointer.1 + 8., FLYOUT, Some(list)));
        assert!(tray.aim(left + 20., top + 2.8 * TRAY_CELL, FLYOUT, Some(list)));
        let drag = tray.drag.as_ref().unwrap();
        assert_eq!((drag.pins, drag.before.as_deref()), (false, None));
        assert!(!tray.release(1));
        assert_eq!(ids(&tray), ["1", "2", "4", "3"]);
    }

    #[test]
    fn a_list_row_reads_its_tooltip_or_its_application() {
        let mut row = icon("1", "inputhost", false);
        row.tooltip = "\n  Headset — Battery 80%\nConnected".into();
        assert_eq!(row_label(&row), ("Headset — Battery 80%".into(), false));
        row.tooltip = " ".into();
        assert_eq!(row_label(&row), ("inputhost".into(), true));
    }

    /// Area with four icons, `a` pinned: `b`, `c` and `d` are in the Flyout.
    /// The notification area published again as it was asks for no redraw.
    #[test]
    fn a_snapshot_that_changes_nothing_asks_for_no_redraw() {
        let (mut tray, _) = flyout_tray();
        let (icons, pinned) = (tray.icons.clone(), tray.pinned.clone());
        assert!(!tray.snapshot(icons.clone(), pinned.clone()));
        assert!(tray.snapshot(icons.clone(), vec!["b".into()]));
        assert!(tray.snapshot(icons[..1].to_vec(), vec!["b".into()]));
        assert!(!tray.snapshot(icons[..1].to_vec(), vec!["b".into()]));
    }

    fn flyout_tray() -> (TrayState, std::sync::mpsc::Receiver<Command>) {
        let (commands, sent) = std::sync::mpsc::channel();
        let surface = loof_ipc::SurfaceId::new_public("bar").unwrap();
        let mut tray = TrayState::new(commands, surface, std::path::PathBuf::new());
        let icons = vec![
            icon("1", "a", false),
            icon("2", "b", false),
            icon("3", "c", false),
            icon("4", "d", false),
        ];
        tray.snapshot(icons, vec!["a".into()]);
        tray.cell = (20., 6.);
        tray.bounds.borrow_mut().insert(
            "tray-row-pins".into(),
            Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(20.), px(20.))),
        );
        (tray, sent)
    }

    fn ids(tray: &TrayState) -> Vec<&str> {
        tray.icons.iter().map(|icon| icon.id.as_str()).collect()
    }

    #[test]
    fn the_flyout_grid_reads_as_one_unrolled_row() {
        let grid = grid();
        let (left, top) = grid.origin();
        // Second row, second cell: four and a half cells from the start.
        assert_eq!(
            grid.unrolled(left + 1.5 * TRAY_CELL, top + 1.5 * TRAY_CELL),
            4.5 * TRAY_CELL
        );
        // Outside the grid, the pointer is brought back to the nearest row and column.
        assert_eq!(grid.unrolled(left - 50., top - 50.), 0.);
        assert!(grid.unrolled(left + 500., top + 500.) < 6. * TRAY_CELL);
        // The gap between the Flyout and the surface goes to the Flyout, not to the surface itself.
        assert!(grid.contains(150., -1.));
        assert!(!grid.contains(150., 0.));
        // The slot at rank 2 sends the icon of that rank back to the row; it slides diagonally
        // there from a grid without a slot.
        assert_eq!(grid.resting(1, Some(2), None, 1.), (TRAY_CELL, 0.));
        assert_eq!(grid.resting(2, Some(2), None, 1.), (0., TRAY_CELL));
        assert_eq!(
            grid.resting(2, Some(2), Some(None), 0.5),
            (TRAY_CELL, TRAY_CELL / 2.)
        );
    }

    #[test]
    fn a_gesture_carries_a_pinned_icon_into_the_flyout() {
        let (mut tray, sent) = flyout_tray();
        let pinned = tray.icons[0].clone();
        tray.press(&pinned, (5., 5.), (0., 0.), 20.);
        // Beyond the threshold, on the surface: the gesture starts and claims the Flyout.
        assert!(tray.aim(15., 5., FLYOUT, None));
        assert!(tray.wants_flyout(FLYOUT));
        let grid = grid();
        let (left, top) = grid.origin();
        // On the second cell of the Flyout: in front of c, and the slot stays there while sliding
        // toward d.
        assert!(tray.aim(left + 1.2 * TRAY_CELL, top + 10., FLYOUT, Some(grid)));
        let aimed = |tray: &TrayState| {
            let drag = tray.drag.as_ref().unwrap();
            (drag.pins, drag.before.clone())
        };
        assert_eq!(aimed(&tray), (false, Some("3".into())));
        assert_eq!(tray.previous, Some((true, None)));
        tray.aim(left + 2.2 * TRAY_CELL, top + 10., FLYOUT, Some(grid));
        assert_eq!(aimed(&tray), (false, Some("3".into())));
        // The Flyout draws b, the slot, then c and d shifted by one cell.
        tray.grid = Some(grid);
        let later = Instant::now() + std::time::Duration::from_secs(1);
        let frame = tray.grid_frame(1., later).unwrap();
        let at: Vec<(f32, f32)> = frame.cells.iter().map(|cell| cell.at).collect();
        assert_eq!(at, [(0., 0.), (2. * TRAY_CELL, 0.), (0., TRAY_CELL)]);
        assert_eq!(frame.indicator, Some((TRAY_CELL, 0.)));
        assert!(frame.ghost.is_some() && frame.armed);
        // Drop: unpinned, then placed in front of c.
        assert!(!tray.release(1));
        assert!(tray.pinned.is_empty());
        assert_eq!(ids(&tray), ["2", "1", "3", "4"]);
        assert_eq!(sent.try_iter().count(), 2);
    }

    #[test]
    fn a_gesture_carries_a_flyout_icon_onto_the_surface() {
        let (mut tray, _sent) = flyout_tray();
        let grid = grid();
        let (left, top) = grid.origin();
        let hidden = tray.icons[2].clone();
        let pointer = (left + 1.5 * TRAY_CELL, top + 15.);
        tray.press(&hidden, pointer, (left + TRAY_CELL, top), TRAY_CELL);
        // The gesture starts in the Flyout: the slot opens where c was, in front of d.
        assert!(tray.aim(pointer.0 + 8., pointer.1, FLYOUT, Some(grid)));
        let drag = tray.drag.as_ref().unwrap();
        assert_eq!((drag.pins, drag.before.as_deref()), (false, Some("4")));
        // On the surface, in front of a: pinned at the head.
        assert!(tray.aim(3., 5., FLYOUT, Some(grid)));
        let drag = tray.drag.as_ref().unwrap();
        assert_eq!((drag.pins, drag.before.as_deref()), (true, Some("1")));
        assert!(!tray.release(1));
        assert_eq!(tray.pinned, ["c", "a"]);
    }

    #[test]
    fn a_press_without_a_gesture_is_a_click() {
        let (mut tray, sent) = flyout_tray();
        let hidden = tray.icons[2].clone();
        tray.press(&hidden, (200., -50.), (190., -60.), TRAY_CELL);
        assert!(!tray.aim(202., -50., FLYOUT, Some(grid())));
        assert!(tray.release(1));
        assert_eq!(sent.try_iter().count(), 1);
    }

    #[test]
    fn the_chevron_points_along_the_row_or_toward_the_screen() {
        // Inline: along the row, a quarter turn down a side of the screen.
        assert_eq!(chevron_rotation(Edge::Bottom, true, true, false), 0.);
        assert_eq!(chevron_rotation(Edge::Top, true, false, false), 180.);
        assert_eq!(chevron_rotation(Edge::Left, true, true, false), 90.);
        assert_eq!(chevron_rotation(Edge::Right, true, false, false), -90.);
        // Flyout: toward the screen when closed, back to the surface when open.
        assert_eq!(chevron_rotation(Edge::Top, false, false, false), 90.);
        assert_eq!(chevron_rotation(Edge::Bottom, false, false, false), -90.);
        assert_eq!(chevron_rotation(Edge::Bottom, false, false, true), 90.);
        assert_eq!(chevron_rotation(Edge::Left, false, false, false), 0.);
        assert_eq!(chevron_rotation(Edge::Left, false, false, true), 180.);
        assert_eq!(chevron_rotation(Edge::Right, false, false, false), 180.);
    }

    #[test]
    fn the_target_place_reads_the_resting_row_not_the_sliding_icons() {
        let icons = [
            icon("1", "a", false),
            icon("2", "b", false),
            icon("3", "b", false),
        ];
        let items: Vec<&SystrayIcon> = icons.iter().collect();
        // 20 px cells spaced by 6: drop slot at the head, then a, and the block b.
        let before = |x: f32| resting_before(&items, true, 100., (20., 6.), Some(0), x);
        assert_eq!(before(130.).as_deref(), Some("1"));
        // Block b (two icons) is told apart at its middle, not on its first icon.
        assert_eq!(before(170.).as_deref(), Some("2"));
        assert_eq!(before(190.), None);
        // Without a slot in the row, the icons keep their cell.
        assert_eq!(
            resting_before(&items, true, 100., (20., 6.), None, 105.).as_deref(),
            Some("1")
        );
    }
}

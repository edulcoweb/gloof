//! Module Flyouts of the Bar (mockup):
//! a click on CPU, RAM, NET, Disk or Volume opens a 320 px Flyout under the chip, with what the
//! chip cannot show, and the Windows tool as its single bottom action. A module option
//! (`click = "tool"`) keeps the direct tool on click instead.
//!
//! Common grammar: a 34 px header (the module name, then the value the chip does not show), two or
//! three facts, an optional "Top apps" list, a rule and one action. The CPU, Memory and NET
//! Flyouts draw the 90 s history, kept here by the Bar from the values its chips already
//! receive: no collection of its own. What the chip does not receive comes from
//! `system.module_detail`, asked at opening and then at the module's cadence while the Flyout is
//! open, never after.
//!
//! The Flyout opens without keyboard focus; the first arrow or Tab shows it (`popup::nav`, ring
//! `primary-400`). Nothing moves inside it: values change at once, the curve is redrawn without
//! scrolling, the slider follows the hand. The entry itself honours reduced motion in `popup.rs`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, Context, DispatchPhase, FontWeight, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, SharedString, Timer, Window, div, img, prelude::*, px, relative,
};
use loof_ipc::module_detail::{
    AppUsage, AudioDetail, DetailModule, DiskDetail, MemoryDetail, NetworkDetail, ProcessorDetail,
    link_label,
};
use loof_ipc::system::method;
use loof_style::Rgba;
use serde_json::{Value, json};

use crate::bar_net::Condition;
use crate::dock::Command;
use crate::popup::nav::{Key, Look, Nav, Press};

// The Flyouts of the Bar Modules, one file each: a child of this module, so that each
// one builds its lines with the private vocabulary below.
#[path = "bar_modules/flyouts/mod.rs"]
mod extra;

/// Width of every module Flyout (between the 248 of menus and the 360 of notifications).
pub const WIDTH: f32 = 320.;
/// History drawn by the curves.
pub const HISTORY: Duration = Duration::from_secs(90);
/// Samples kept per series at most (90 s at the 1.5 s cadence is 60).
const HISTORY_LIMIT: usize = 240;

const INSET: f32 = 6.;
const HEADER: f32 = 34.;
const ROW: f32 = 28.;
const CAPTION: f32 = 24.;
/// A 4 px meter and its 8 px bottom margin.
const METER: f32 = 12.;
/// A 40 px curve with 2 px above and 4 below.
const SPARK: f32 = 46.;
const SPARK_HEIGHT: f32 = 40.;
/// A hairline and its 6 px margins.
const RULE: f32 = 13.;
const ACTION: f32 = 30.;
const MESSAGE: f32 = 36.;
const VOLUME: f32 = 36.;
/// The conditions now of the Weather Flyout: 8 px above, a 28 px glyph, 6 px below.
const NOW: f32 = 42.;
/// The credit line of the Weather Flyout.
const ATTRIBUTION: f32 = 24.;
/// What an hour of the Weather strip holds: its time, its glyph and its temperature, and the gaps.
const HOUR_CONTENT: f32 = 14. + 4. + 16. + 4. + 15.;
const OUTPUT: f32 = 30.;
const THUMB: f32 = 14.;
/// The Media Flyout's track: space above the cover, and the title and artist under it.
const NOW_TOP: f32 = 8.;
const NOW_TEXT: f32 = 52.;
const PROGRESS: f32 = 24.;
const TRANSPORT: f32 = 52.;
/// The Windows Update Flyout's button row: 6 px above, the 30 px button, 4 px below.
const BUTTONS: f32 = 40.;
/// Its inline confirmation: 4 px above, the padded block (the question, the message, the two
/// buttons) and 6 px below.
const CONFIRM: f32 = 104.;
/// The slider row: its side padding, the mute button, the gap between its cells and the box of the
/// value after the rail.
const INSET_ROW: f32 = 4.;
const MUTE_BUTTON: f32 = 28.;
const ROW_GAP: f32 = 8.;
const VALUE_BOX: f32 = 30.;
/// Rows of a "Top apps" list, reserved before the first answer.
const TOP: usize = 3;
/// How long "Copied" replaces the IPv4 address.
const COPIED: Duration = Duration::from_millis(1500);
/// At most one volume command per this interval while the thumb is dragged.
const DRAG_SEND: Duration = Duration::from_millis(40);
/// How long a reply to `system.module_detail` is awaited.
const REPLY_WAIT: Duration = Duration::from_secs(2);
/// How long the opening waits for the first details, so the Flyout opens at its height.
const OPEN_WAIT: Duration = Duration::from_millis(600);

/// The module of a chip that has a Flyout.
pub fn module_of(topic: &str) -> Option<DetailModule> {
    DetailModule::from_slug(topic)
}

/// Whether the Flyout of `module` has content to show: a Bar Module says so in its
/// own file, and opens nothing until then.
pub fn has_flyout(module: DetailModule) -> bool {
    !module.is_bar_module() || extra::has_flyout(module)
}

/// Module ids (`bar-{zone}-{index}`) whose click opens the Windows tool directly
/// (`click = "tool"`); every other resource or volume chip opens its Flyout.
pub fn direct_tools(surface: &Value) -> HashSet<String> {
    let mut direct = HashSet::new();
    for (zone, name) in ["start", "center", "end"].iter().enumerate() {
        let Some(modules) = surface.get(*name).and_then(Value::as_array) else {
            continue;
        };
        for (index, module) in modules.iter().enumerate() {
            let kind = module
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let click = module
                .get("options")
                .and_then(|options| options.get("click"))
                .and_then(Value::as_str);
            if module_of(kind).is_some() && click == Some("tool") {
                direct.insert(format!("bar-{zone}-{index}"));
            }
        }
    }
    direct
}

// ── History ────────────────────────────────────────────────────────────────────────────

/// The last 90 s of the values the Bar received for CPU, RAM and NET: percentages, and the sum of
/// both directions in bytes per second for NET. Kept from the chips' own topics.
#[derive(Default)]
pub struct History {
    series: HashMap<&'static str, VecDeque<(Instant, f32)>>,
}

impl History {
    /// Records the value of a `topic` payload received at `at`; other topics are ignored.
    pub fn record(&mut self, topic: &str, payload: &Value, at: Instant) {
        let (key, value) = match topic {
            "cpu" | "ram" => {
                let Some(pct) = payload.get("pct").and_then(Value::as_f64) else {
                    return;
                };
                (
                    if topic == "cpu" { "cpu" } else { "ram" },
                    pct.clamp(0., 100.) as f32,
                )
            }
            "net" => {
                let rate = |key: &str| payload.get(key).and_then(Value::as_f64).unwrap_or(0.);
                ("net", (rate("down") + rate("up")).max(0.) as f32)
            }
            _ => return,
        };
        self.push(key, value, at);
    }

    /// Adds a sample of `key` taken at `at`: the value a Module derives itself from its payload
    /// (the GPU chip follows the card and the metric its options name).
    pub fn push(&mut self, key: &'static str, value: f32, at: Instant) {
        let series = self.series.entry(key).or_default();
        series.push_back((at, value));
        // One sample older than the window stays, so the curve starts at its left edge.
        while series.len() > HISTORY_LIMIT
            || series
                .get(1)
                .is_some_and(|(second, _)| at.saturating_duration_since(*second) > HISTORY)
        {
            series.pop_front();
        }
    }

    pub fn samples(&self, topic: &str) -> Vec<(Instant, f32)> {
        self.series
            .get(topic)
            .map(|series| series.iter().copied().collect())
            .unwrap_or_default()
    }
}

/// Top of the curve: 100 for a percentage; for NET the largest rate of the window with 15 %
/// headroom, never below 64 KB/s so an idle link stays flat.
pub fn ceiling(module: DetailModule, samples: &[(Instant, f32)]) -> f32 {
    match module {
        DetailModule::Net => {
            let peak = samples.iter().map(|(_, value)| *value).fold(0., f32::max);
            (peak * 1.15).max(64. * 1024.)
        }
        _ => 100.,
    }
}

/// Shortest run of the curve: a single sample taken right now still draws a visible stub.
const MIN_RUN: f32 = 2.;

/// Points of the curve in a `width × height` box: x by age (now on the right edge, 90 s ago on the
/// left), y by value over `ceiling`. The last value holds until now; nothing is drawn before the
/// first sample, so a Bar that just woke shows a short curve on the right. A non-empty history
/// always gives at least two points, so the line is never a lone dot.
pub fn spark_points(
    samples: &[(Instant, f32)],
    now: Instant,
    ceiling: f32,
    width: f32,
    height: f32,
) -> Vec<(f32, f32)> {
    let span = HISTORY.as_secs_f32();
    let x = |at: Instant| {
        let age = now.saturating_duration_since(at).as_secs_f32();
        ((1. - age / span) * width).clamp(0., width)
    };
    let y = |value: f32| {
        let fraction = if ceiling > 0. {
            (value / ceiling).clamp(0., 1.)
        } else {
            0.
        };
        // A 1 px margin keeps the 1.5 px stroke inside the box at 0 and at the top.
        1. + (1. - fraction) * (height - 2.)
    };
    let mut points: Vec<(f32, f32)> = samples
        .iter()
        .map(|(at, value)| (x(*at), y(*value)))
        .collect();
    if let Some(&(last_x, last_y)) = points.last()
        && last_x < width
    {
        points.push((width, last_y));
    }
    match points[..] {
        [(x, y)] => points.insert(0, ((x - MIN_RUN).max(0.), y)),
        // One sample held until now, a few seconds after the Bar woke: the sliver between it and
        // the right edge is a fraction of a pixel, so the run starts `MIN_RUN` before the edge.
        [(start, _), (end, _)] if end - start < MIN_RUN => points[0].0 = (end - MIN_RUN).max(0.),
        _ => {}
    }
    points
}

/// Stroke width of the curve, in logical pixels.
const STROKE: f32 = 1.5;

/// One filled rectangle of the curve, in physical pixels of its box: `x`, `width`, `y` and `height`
/// count columns and rows; `coverage` is the share of the colour it keeps (a row the line only
/// covers in part).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub coverage: f32,
}

/// The curve as rectangles: the area under it, and its line.
#[derive(Debug, Default, PartialEq)]
pub struct Rects {
    pub area: Vec<Rect>,
    pub line: Vec<Rect>,
}

/// The lowest and highest `y` of the polyline over the columns `x0..x1`.
fn extent(points: &[(f32, f32)], x0: f32, x1: f32) -> Option<(f32, f32)> {
    let mut found: Option<(f32, f32)> = None;
    let mut take = |y: f32| {
        found = Some(found.map_or((y, y), |(low, high)| (low.min(y), high.max(y))));
    };
    for pair in points.windows(2) {
        let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
        if bx > ax {
            let (start, end) = (ax.max(x0), bx.min(x1));
            if end <= start {
                continue;
            }
            let at = |x: f32| ay + (by - ay) * (x - ax) / (bx - ax);
            take(at(start));
            take(at(end));
        } else if ax >= x0 && ax < x1 {
            // A vertical step (samples clamped to the same column).
            take(ay);
            take(by);
        }
    }
    found
}

/// The rows a vertical span `top..bottom` fills, as `(row, height, coverage)`: whole rows at full
/// coverage, and the rows at its ends that it covers in part.
fn rows(top: f32, bottom: f32) -> Vec<(f32, f32, f32)> {
    let mut rows = Vec::new();
    if bottom <= top {
        return rows;
    }
    let (first, last) = (top.ceil(), bottom.floor());
    if first > last {
        rows.push((top.floor(), 1., bottom - top));
        return rows;
    }
    if first > top {
        rows.push((first - 1., 1., first - top));
    }
    if last > first {
        rows.push((first, last - first, 1.));
    }
    if bottom > last {
        rows.push((last, 1., bottom - last));
    }
    rows
}

/// Adds the rows of one column to `cells`, joining each to the cell of the previous column that
/// has the same rows, so a flat stretch is a single rectangle.
fn push_column(cells: &mut Vec<Rect>, column: f32, span: Vec<(f32, f32, f32)>) {
    for (y, height, coverage) in span {
        let same = cells.iter_mut().rev().take(4).find(|cell| {
            cell.x + cell.width == column
                && cell.y == y
                && cell.height == height
                && cell.coverage == coverage
        });
        match same {
            Some(cell) => cell.width += 1.,
            None => cells.push(Rect {
                x: column,
                y,
                width: 1.,
                height,
                coverage,
            }),
        }
    }
}

/// The curve of `points` (see [`spark_points`], in a `width x height` box of logical pixels) as
/// rectangles one physical pixel wide, for a screen at `scale`.
///
/// Each column of the line spans the lowest to the highest point the polyline reaches in it, plus
/// half the stroke on both sides, so a spike stays whole and a slope has no gap; the rows it covers
/// in part keep their share of the colour, which anti-aliases the line vertically. The area runs
/// from the middle of the line down to the bottom of the box.
pub fn spark_cells(points: &[(f32, f32)], scale: f32, width: f32, height: f32) -> Rects {
    let mut cells = Rects::default();
    let columns = (width * scale).round();
    let box_height = (height * scale).round();
    if points.len() < 2 || columns < 1. || box_height < 1. {
        return cells;
    }
    let physical: Vec<(f32, f32)> = points.iter().map(|(x, y)| (x * scale, y * scale)).collect();
    let half = STROKE * scale / 2.;
    let mut column = 0.;
    while column < columns {
        if let Some((low, high)) = extent(&physical, column, column + 1.) {
            let middle = (low + high) / 2.;
            push_column(
                &mut cells.area,
                column,
                rows(middle.clamp(0., box_height), box_height),
            );
            push_column(
                &mut cells.line,
                column,
                rows(
                    (low - half).clamp(0., box_height),
                    (high + half).clamp(0., box_height),
                ),
            );
        }
        column += 1.;
    }
    cells
}

// ── Formatting ───────────────────────────────────────────────────────────────────────────────

const KIB: f64 = 1024.;

/// `used` and `total` bytes in the unit of the total, with three significant digits for the
/// total: (`6.4`, `of 15.7 GB`), (`1.68`, `of 1.82 TB`).
pub fn pair(used: u64, total: u64) -> (String, String) {
    let (divisor, unit) = unit_of(total);
    let total_value = total as f64 / divisor;
    let decimals = if total_value < 10. {
        2
    } else if total_value < 100. {
        1
    } else {
        0
    };
    (
        format!("{:.*}", decimals, used as f64 / divisor),
        format!("of {:.*} {unit}", decimals, total_value),
    )
}

fn unit_of(bytes: u64) -> (f64, &'static str) {
    let bytes = bytes as f64;
    if bytes >= KIB.powi(4) * 0.9995 {
        (KIB.powi(4), "TB")
    } else if bytes >= KIB.powi(3) * 0.9995 {
        (KIB.powi(3), "GB")
    } else if bytes >= KIB.powi(2) {
        (KIB.powi(2), "MB")
    } else {
        (KIB, "KB")
    }
}

/// Memory of one application: `310 MB`, `1.9 GB`, `12 GB`.
pub fn size(bytes: u64) -> String {
    let value = bytes as f64;
    if value < KIB.powi(3) * 0.9995 {
        format!("{:.0} MB", (value / KIB.powi(2)).max(0.))
    } else if value < KIB.powi(3) * 9.995 {
        format!("{:.1} GB", value / KIB.powi(3))
    } else {
        format!("{:.0} GB", value / KIB.powi(3))
    }
}

/// Processor share of one application: `8.1%`.
pub fn share(percent: f64) -> String {
    format!("{:.1}%", percent.clamp(0., 100.))
}

/// A rate split into its figure and its unit, the figure drawn strong: (`2.4`, `MB/s`).
pub fn rate_parts(bytes_per_second: u64) -> (String, String) {
    let label = loof_ipc::net::rate_label(bytes_per_second);
    match label.rsplit_once(' ') {
        Some((figure, unit)) => (figure.to_owned(), unit.to_owned()),
        None => (label, String::new()),
    }
}

// ── Opening ──────────────────────────────────────────────────────────────────────────────────

/// Where a Flyout reads what its chip shows, at every frame.
#[derive(Clone)]
pub enum Source {
    Bar(gpui::WeakEntity<crate::bar::Bar>),
    /// The Modules of a Dock, which keep no history and no state of the network.
    Dock(gpui::WeakEntity<crate::dock::ModuleFeed>),
}

impl Source {
    /// The last value of `topic` and its 90 s history.
    fn feed(&self, topic: &str, cx: &App) -> (Option<Value>, Vec<(Instant, f32)>) {
        match self {
            Self::Bar(bar) => bar
                .upgrade()
                .map(|bar| bar.read(cx).flyout_feed(topic))
                .unwrap_or_default(),
            Self::Dock(feed) => (
                feed.upgrade().and_then(|feed| feed.read(cx).value(topic)),
                Vec::new(),
            ),
        }
    }

    /// The picture of an icon-cache URL at `side` physical pixels, for the Flyout of Media.
    fn media_image(&self, url: &str, side: u32, cx: &mut App) -> Option<Arc<gpui::Image>> {
        match self {
            Self::Bar(bar) => bar
                .upgrade()?
                .update(cx, |bar, _| bar.media_image(url, side)),
            Self::Dock(feed) => feed
                .upgrade()?
                .update(cx, |feed, _| feed.media_image(url, side)),
        }
    }

    /// The connection has been held without internet for the delay of the Bar's dot.
    fn net_warned(&self, cx: &App) -> bool {
        match self {
            Self::Bar(bar) => bar.upgrade().is_some_and(|bar| bar.read(cx).net_warned()),
            Self::Dock(_) => false,
        }
    }
}

/// What a Flyout needs from the chip that opens it.
#[derive(Clone)]
pub struct Parts {
    pub module: DetailModule,
    /// Popup owner: a second press on the chip closes rather than reopens.
    pub owner: String,
    pub anchor: crate::popup::Anchor,
    /// Whose chip values and history the Flyout reads at every frame.
    pub source: Source,
    /// The link to the core of the Bar or the Dock.
    pub commands: Sender<Command>,
    /// `manager = "resource_monitor"` of CPU and RAM.
    pub resource_monitor: bool,
    /// `--warn` of the Theme: a nearly full volume, a connection without internet.
    pub warn: Rgba,
    /// The icon packs of the Bar or the Dock the module sits in: its glyphs in the
    /// Flyout follow the module's pack, where the pack has the role.
    pub icons: crate::bar_theme::IconPacks,
    /// The options of the Module's declaration (`Value::Null` without any), which a Bar Module
    /// reads.
    // Read by the Flyout files of `bar_modules/flyouts/`, empty until each Module is written.
    #[allow(dead_code)]
    pub options: Value,
}

/// The details of one module, as the core answered them.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    Cpu(ProcessorDetail),
    Ram(MemoryDetail),
    Net(NetworkDetail),
    Disk(DiskDetail),
    Vol(AudioDetail),
    /// A Bar Module, read raw: its Flyout file reads the shape its core file sends.
    Extra(DetailModule, Value),
}

impl Detail {
    pub fn read(module: DetailModule, value: Value) -> Option<Self> {
        Some(match module {
            DetailModule::Cpu => Self::Cpu(serde_json::from_value(value).ok()?),
            DetailModule::Ram => Self::Ram(serde_json::from_value(value).ok()?),
            DetailModule::Net => Self::Net(serde_json::from_value(value).ok()?),
            DetailModule::Disk => Self::Disk(serde_json::from_value(value).ok()?),
            DetailModule::Vol => Self::Vol(serde_json::from_value(value).ok()?),
            DetailModule::Media
            | DetailModule::WindowsUpdate
            | DetailModule::Privacy
            | DetailModule::Language
            | DetailModule::Mic
            | DetailModule::Gpu
            | DetailModule::Bluetooth
            | DetailModule::Brightness
            | DetailModule::Weather
            | DetailModule::Datetime => Self::Extra(module, value),
        })
    }

    /// The raw detail of a Bar Module.
    fn extra(detail: Option<&Self>) -> Option<&Value> {
        match detail {
            Some(Self::Extra(_, value)) => Some(value),
            _ => None,
        }
    }
}

/// How often an open Flyout asks again: processes at the chips' cadence, volumes at the Disk
/// provider's, the rest once (and the Volume Flyout after a switch). A Bar Module
/// says in its own file.
fn cadence(module: DetailModule) -> Option<Duration> {
    match module {
        DetailModule::Cpu | DetailModule::Ram => Some(Duration::from_millis(1500)),
        DetailModule::Disk => Some(Duration::from_secs(15)),
        DetailModule::Net | DetailModule::Vol => None,
        DetailModule::Media
        | DetailModule::WindowsUpdate
        | DetailModule::Privacy
        | DetailModule::Language
        | DetailModule::Mic
        | DetailModule::Gpu
        | DetailModule::Bluetooth
        | DetailModule::Brightness
        | DetailModule::Weather
        | DetailModule::Datetime => extra::cadence(module),
    }
}

/// Asks the core for the details of `module`, waiting at most `wait`.
async fn ask(commands: &Sender<Command>, module: DetailModule, wait: Duration) -> Option<Detail> {
    let (command, reply) =
        Command::request(method::MODULE_DETAIL, json!({ "module": module.slug() }));
    commands.send(command).ok()?;
    let deadline = Instant::now() + wait;
    loop {
        match reply.try_recv() {
            Ok(result) => return result.ok().and_then(|value| Detail::read(module, value)),
            Err(std::sync::mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                Timer::after(Duration::from_millis(16)).await;
            }
            Err(_) => return None,
        }
    }
}

/// Opens the Flyout of `parts`: its first details are awaited briefly, so it opens at its height.
pub fn open(cx: &mut App, parts: Parts) {
    cx.spawn(async move |cx| {
        let detail = ask(&parts.commands, parts.module, OPEN_WAIT).await;
        let _ = cx.update(|cx| show(cx, parts, detail, Kept::default()));
    })
    .detach();
}

/// What a Flyout that reopens at another height keeps of itself: what the view changed on its own
/// (the confirmation of a restart) and where the keyboard was.
#[derive(Default)]
struct Kept {
    state: State,
    nav: Nav,
}

/// Opens (or reopens in place) the Flyout with `detail`.
fn show(cx: &mut App, parts: Parts, detail: Option<Detail>, kept: Kept) {
    let feed = Feed::read(&parts, cx);
    let content = Content::of(&parts, detail.as_ref(), &feed, &kept.state);
    let height = content.height();
    let theme = crate::popup_theme::current();
    let bounds = parts.anchor.place(
        crate::popup::Align::from_options(&parts.options, crate::popup::Align::End),
        gpui::size(px(WIDTH), px(height)),
        theme.flyout_anchor_gap,
        theme.flyout_screen_margin,
    );
    let trigger = Some(parts.anchor.trigger());
    let owner = parts.owner.clone();
    crate::popup::open_popup(
        cx,
        owner,
        crate::popup_theme::Kind::Flyout,
        bounds,
        trigger,
        move |id, cx| {
            let mut flyout = ModuleFlyout::new(id, parts, detail, height, cx);
            flyout.state = kept.state;
            flyout.nav = kept.nav;
            flyout
        },
    );
}

// ── Content ──────────────────────────────────────────────────────────────────────────────────

/// What the Bar knows of the module at this frame.
#[derive(Default)]
struct Feed {
    value: Option<Value>,
    samples: Vec<(Instant, f32)>,
    /// The connection has been held without internet for the delay of the Bar's dot (NET only):
    /// until then its words stay neutral.
    net_warned: bool,
}

impl Feed {
    fn read(parts: &Parts, cx: &App) -> Self {
        let (value, samples) = parts.source.feed(parts.module.slug(), cx);
        Self {
            value,
            samples,
            net_warned: parts.module == DetailModule::Net && parts.source.net_warned(cx),
        }
    }

    fn percent(&self) -> Option<f32> {
        self.value
            .as_ref()
            .and_then(|value| value.get("pct"))
            .and_then(Value::as_f64)
            .map(|pct| pct.clamp(0., 100.) as f32)
    }
}

/// What the view changes on its own between two answers of the core.
#[derive(Default)]
struct State {
    /// Volume shown while the thumb is dragged, and after release until the `vol` topic agrees.
    volume: Option<(f32, Instant)>,
    /// Mute toggled, until the `vol` topic agrees.
    muted: Option<(bool, Instant)>,
    /// The IPv4 address was copied at this instant.
    copied: Option<Instant>,
    /// A switch of output failed: the list is read-only and the action leads to Sound settings.
    switch_failed: bool,
    /// Restart now asked for its confirmation: the block replaces the button until it is
    /// answered.
    confirming: bool,
    /// The Bluetooth radio was switched to this state, until the `bluetooth` topic agrees.
    radio: Option<(bool, Instant)>,
    /// The brightness the hand asked of a screen (its device and the percent), until the
    /// `brightness` topic agrees.
    brightness: Option<(String, f32, Instant)>,
}

/// A value in two parts: a figure, then a muted rest (`9.8` `of 18.1 GB`); or, `bold`, a strong
/// figure and its unit in text colour (`2.4` `MB/s`), as the mockup's rates.
#[derive(Clone, Debug, PartialEq)]
struct Figure {
    strong: String,
    rest: String,
    bold: bool,
    /// Arcs lit of a Wi-Fi glyph drawn before the figure (the SSID of the Connection row).
    wifi: Option<u8>,
}

impl Figure {
    fn split((strong, rest): (String, String)) -> Self {
        Self {
            strong,
            rest,
            bold: false,
            wifi: None,
        }
    }

    fn rate(bytes_per_second: u64) -> Self {
        Self {
            bold: true,
            ..Self::split(rate_parts(bytes_per_second))
        }
    }

    fn plain(text: impl Into<String>) -> Self {
        Self {
            strong: text.into(),
            rest: String::new(),
            bold: false,
            wifi: None,
        }
    }

    /// The Wi-Fi glyph with `arcs` lit before the figure.
    fn with_wifi(self, arcs: u8) -> Self {
        Self {
            wifi: Some(arcs),
            ..self
        }
    }

    fn dash() -> Self {
        Self::plain("—")
    }
}

/// What the keyboard can reach, in Tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Mute,
    Slider,
    Output(usize),
    Ipv4,
    Drive(usize),
    Action,
    /// The transport buttons of the Media Flyout.
    Previous,
    PlayPause,
    Next,
    /// A session of its list: 0 is Automatic, then Windows' sessions in order.
    Session(usize),
    /// Restart now, and the two answers of its confirmation.
    Restart,
    Cancel,
    Confirm,
    /// One of the several links of a Flyout that has more than the one bottom action.
    Link(usize),
    /// A keyboard layout of the Keyboard language Flyout's list.
    Layout(usize),
    /// The switch of the Bluetooth Flyout's header, and a paired device's row.
    Switch,
    Device(usize),
    /// The slider of the screen at this place in the Brightness Flyout.
    Brightness(usize),
}

/// One line of a Flyout, top to bottom. The height of the Flyout is the sum of its lines, so the
/// window opened at that height always fits them.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    Header {
        title: &'static str,
        value: Option<String>,
        muted: bool,
        warn: bool,
    },
    Fact {
        label: String,
        value: Figure,
        app: bool,
    },
    Caption(&'static str),
    Meter {
        fraction: f32,
        warn: bool,
    },
    Spark,
    Ipv4(String),
    Drive {
        index: usize,
        title: String,
        value: Option<Figure>,
        fraction: Option<f32>,
        warn: bool,
    },
    Volume {
        percent: f32,
        muted: bool,
    },
    Output {
        index: usize,
        name: String,
        selected: bool,
        switchable: bool,
    },
    Message(&'static str),
    Rule,
    Action {
        label: &'static str,
        method: &'static str,
        params: Value,
    },
    /// The live input meter of the Microphone Flyout: `fraction` of the track, nothing while
    /// the input is `off` (muted). Aligned with the slider's rail above it.
    Level {
        fraction: f32,
        off: bool,
    },
    /// The track of the Media Flyout: its large cover (`cover`, an icon-cache URL; the
    /// application's `icon` stands in without one), its title and its artist and album.
    Now {
        cover: Option<String>,
        icon: Option<String>,
        title: String,
        subtitle: String,
    },
    /// The progress of the track: read-only, interpolated by the host while it plays.
    Progress {
        fraction: f32,
        position: String,
        duration: String,
    },
    /// Previous, play or pause, next. A button the application does not allow is dimmed.
    Transport {
        previous: bool,
        playing: bool,
        play_pause: bool,
        next: bool,
    },
    /// A session of the Media Flyout's list; `icon` is an icon-cache URL, `detail` what it does.
    Session {
        index: usize,
        name: String,
        detail: String,
        selected: bool,
        icon: Option<String>,
    },
    /// A button on a row of its own, the one primary control of the Flyout; `target` is what
    /// it activates.
    Button {
        label: &'static str,
        target: Target,
    },
    /// The inline confirmation of an action that closes the user's work: a question, its
    /// consequence and the two answers, with the focus on `cancel`.
    Confirm {
        title: &'static str,
        message: &'static str,
        cancel: &'static str,
        accept: &'static str,
    },
    /// A link to a Windows tool among several, under the Flyout's own rule: numbered, so
    /// that the keyboard and the pointer reach each one.
    Link {
        index: usize,
        label: &'static str,
        method: &'static str,
        params: Value,
    },
    /// The line that names a graphics card when the machine has several (GPU Module): the
    /// name and its load, whose padding and colours the Theme sets (`modules.gpu.flyout.adapter`).
    Adapter {
        name: String,
        load: String,
    },
    /// The header of a Flyout with a switch (Bluetooth Module): its title and the switch,
    /// the whole row being the control. `enabled = false`: the switch is shown and does nothing.
    Switch {
        title: &'static str,
        on: bool,
        enabled: bool,
    },
    /// A paired device (Bluetooth Module): its icon (the key of its kind), its name and its state,
    /// `connected` leading it with the dot of the Theme. A click leads to the Windows settings.
    Device {
        index: usize,
        icon: &'static str,
        name: String,
        connected: bool,
        state: String,
    },
    /// The slider of a screen in the Brightness Flyout: its place, the device it acts on,
    /// its name above it when there are several, and its percent (`None`: not read yet, a dash
    /// and no thumb).
    Brightness {
        index: usize,
        device: String,
        name: Option<String>,
        percent: Option<f32>,
    },
    /// A message whose words are not known at compile time (the Brightness Flyout counts the
    /// screens it leaves out).
    Notice(String),
    /// The title of the Weather Flyout: the name of the place, which is not known at compile
    /// time, and a note after it (when the forecast was fetched).
    Heading {
        title: String,
        value: Option<String>,
    },
    /// The conditions now (Weather Flyout): glyph key, temperature, the condition in words and
    /// the day's extremes.
    Conditions {
        icon: String,
        temperature: String,
        condition: String,
        extremes: String,
    },
    /// The wind of the Weather Flyout: an arrow turned by `degrees` (where the wind comes from)
    /// and its speed and point of the compass.
    Wind {
        degrees: f32,
        text: String,
    },
    /// The strip of the next hours (Weather Flyout): for each, its label, glyph key and
    /// temperature.
    Hours(Vec<(String, String, String)>),
    /// A day of the week (Weather Flyout): its name, glyph key, low and high as text, and where
    /// its bar starts and ends on the scale of the week, from 0 to 1.
    Day {
        name: String,
        icon: String,
        low: String,
        high: String,
        from: f32,
        to: f32,
    },
    /// The line that credits the source of the Weather Flyout.
    Attribution(&'static str),
    /// A bottom action that stays in gloof (a chevron where `Action` has the arrow out), like the
    /// Weather Flyout's way to its options in Settings.
    InternalAction {
        label: &'static str,
        method: &'static str,
        params: Value,
    },
    /// An installed keyboard layout of the Keyboard language Flyout: the badge with its
    /// `code`, the language's `name`, what the layout itself adds (`detail`), and whether a click
    /// switches to it (`switchable`: more than the one layout).
    Layout {
        index: usize,
        code: String,
        name: String,
        detail: String,
        selected: bool,
        switchable: bool,
    },
}

impl Line {
    fn height(&self) -> f32 {
        match self {
            Self::Header { .. } => HEADER,
            Self::Fact { .. } | Self::Ipv4(_) => ROW,
            Self::Caption(_) => CAPTION,
            Self::Meter { .. } => METER,
            Self::Spark => SPARK,
            Self::Drive { fraction, .. } => ROW + if fraction.is_some() { METER } else { 0. },
            Self::Volume { .. } => VOLUME,
            Self::Output { .. } => OUTPUT,
            Self::Message(_) => MESSAGE,
            Self::Rule => RULE,
            Self::Action { .. } => ACTION,
            Self::Level { .. } => METER,
            Self::Now { .. } => {
                let cover = crate::popup_theme::current().media_cover.size;
                NOW_TOP + cover + NOW_TEXT
            }
            Self::Progress { .. } => PROGRESS,
            Self::Transport { .. } => TRANSPORT,
            Self::Session { .. } => OUTPUT,
            Self::Button { .. } => BUTTONS,
            Self::Confirm { .. } => CONFIRM,
            Self::Link { .. } => ACTION,
            Self::Layout { .. } => OUTPUT,
            Self::Adapter { .. } => ROW,
            Self::Switch { .. } => HEADER,
            Self::Device { .. } => ROW,
            Self::Brightness { name, .. } => VOLUME + if name.is_some() { CAPTION } else { 0. },
            Self::Notice(_) => MESSAGE,
            Self::Heading { .. } => HEADER,
            Self::Conditions { .. } => NOW,
            Self::Wind { .. } => ROW,
            Self::Hours(_) => hours_height(),
            Self::Day { .. } => ROW,
            Self::Attribution(_) => ATTRIBUTION,
            Self::InternalAction { .. } => ACTION,
        }
    }

    fn target(&self) -> Option<Target> {
        match self {
            Self::Ipv4(_) => Some(Target::Ipv4),
            Self::Drive {
                index,
                fraction: Some(_),
                ..
            } => Some(Target::Drive(*index)),
            Self::Output {
                index,
                switchable: true,
                ..
            } => Some(Target::Output(*index)),
            Self::Action { .. } => Some(Target::Action),
            Self::Session { index, .. } => Some(Target::Session(*index)),
            Self::Button { target, .. } => Some(*target),
            Self::Link { index, .. } => Some(Target::Link(*index)),
            Self::Layout {
                index,
                switchable: true,
                ..
            } => Some(Target::Layout(*index)),
            Self::Switch { enabled: true, .. } => Some(Target::Switch),
            Self::InternalAction { .. } => Some(Target::Action),
            Self::Device { index, .. } => Some(Target::Device(*index)),
            Self::Brightness {
                index,
                percent: Some(_),
                ..
            } => Some(Target::Brightness(*index)),
            _ => None,
        }
    }
}

/// The lines of a Flyout.
struct Content {
    lines: Vec<Line>,
}

impl Content {
    fn height(&self) -> f32 {
        let border = crate::popup_theme::current().flyout.border_vertical();
        2. * INSET + border + self.lines.iter().map(Line::height).sum::<f32>()
    }

    fn targets(&self) -> Vec<Target> {
        let mut targets = Vec::new();
        for line in &self.lines {
            if let Line::Volume { .. } = line {
                targets.extend([Target::Mute, Target::Slider]);
            }
            if let Line::Transport { .. } = line {
                targets.extend([Target::Previous, Target::PlayPause, Target::Next]);
            }
            if let Line::Confirm { .. } = line {
                targets.extend([Target::Cancel, Target::Confirm]);
            }
            targets.extend(line.target());
        }
        targets
    }

    fn of(parts: &Parts, detail: Option<&Detail>, feed: &Feed, state: &State) -> Self {
        let mut lines = match parts.module {
            DetailModule::Cpu => cpu_lines(detail, feed),
            DetailModule::Ram => ram_lines(detail, feed),
            DetailModule::Net => net_lines(detail, feed),
            DetailModule::Disk => disk_lines(detail),
            DetailModule::Vol => vol_lines(detail, feed, state),
            DetailModule::Media
            | DetailModule::WindowsUpdate
            | DetailModule::Privacy
            | DetailModule::Language
            | DetailModule::Mic
            | DetailModule::Gpu
            | DetailModule::Bluetooth
            | DetailModule::Brightness
            | DetailModule::Weather
            | DetailModule::Datetime => extra::lines(parts, Detail::extra(detail), feed, state),
        };
        if let Some(action) = action(parts, detail, feed, state) {
            lines.push(Line::Rule);
            lines.push(action);
        }
        Self { lines }
    }
}

fn header(title: &'static str, value: Option<String>) -> Line {
    Line::Header {
        title,
        value,
        muted: false,
        warn: false,
    }
}

/// The header of a Flyout: its title, and a value after it.
fn header_row(
    ink: &Ink,
    title: SharedString,
    value: Option<String>,
    muted: bool,
    warn: bool,
) -> gpui::AnyElement {
    div()
        .flex_none()
        .h(px(HEADER))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::BOLD)
                .text_color(ink.strong)
                .child(title),
        )
        .children(value.map(|value| {
            div()
                .flex_none()
                .text_size(px(13.))
                .font_weight(if muted {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(if warn {
                    ink.warn
                } else if muted {
                    ink.muted
                } else {
                    ink.strong
                })
                .child(value)
        }))
        .into_any_element()
}

/// The height of the strip of hours of the Weather Flyout, from the Theme's padding of an hour.
fn hours_height() -> f32 {
    let hour = crate::popup_theme::current().weather;
    // 2 px above the strip and 4 below, as the mockup.
    6. + hour.hour_padding[0] + hour.hour_padding[1] + HOUR_CONTENT
}

/// Three "Top apps" rows, reserved with dashes until the list arrives.
fn apps(lines: &mut Vec<Line>, top: Option<&[AppUsage]>, format: impl Fn(f64) -> String) {
    lines.push(Line::Caption("Top apps"));
    for index in 0..TOP {
        let row = top.and_then(|top| top.get(index));
        lines.push(Line::Fact {
            label: row.map_or_else(|| "—".to_owned(), |row| row.name.clone()),
            value: row.map_or_else(Figure::dash, |row| Figure::plain(format(row.value))),
            app: row.is_some(),
        });
    }
}

fn cpu_lines(detail: Option<&Detail>, feed: &Feed) -> Vec<Line> {
    let top = match detail {
        Some(Detail::Cpu(cpu)) if cpu.ready => Some(cpu.top.as_slice()),
        _ => None,
    };
    let mut lines = vec![
        header(
            "CPU",
            Some(
                feed.percent()
                    .map_or("—%".to_owned(), |pct| format!("{pct:.0}%")),
            ),
        ),
        Line::Spark,
    ];
    apps(&mut lines, top, share);
    lines
}

fn ram_lines(detail: Option<&Detail>, feed: &Feed) -> Vec<Line> {
    let memory = match detail {
        Some(Detail::Ram(memory)) if memory.total > 0 => Some(memory),
        _ => None,
    };
    let value = memory.map(|memory| {
        let (used, of) = pair(memory.used, memory.total);
        format!("{used} {of}")
    });
    let fraction = memory
        .map(MemoryDetail::used_fraction)
        .or_else(|| feed.percent().map(|pct| pct / 100.))
        .unwrap_or(0.);
    let committed = memory
        .filter(|memory| memory.commit_limit > 0)
        .map_or_else(Figure::dash, |memory| {
            Figure::split(pair(memory.committed, memory.commit_limit))
        });
    let mut lines = vec![
        header("Memory", Some(value.unwrap_or_else(|| "—".to_owned()))),
        Line::Meter {
            fraction,
            warn: false,
        },
        Line::Fact {
            label: "Committed".into(),
            value: committed,
            app: false,
        },
        Line::Spark,
    ];
    let top = memory.map(|memory| memory.top.as_slice());
    apps(&mut lines, top, |bytes| size(bytes.max(0.) as u64));
    lines
}

/// The `net` topic (older cores: rates and `online` only).
fn net_status(feed: &Feed) -> Option<loof_ipc::net::NetStatus> {
    feed.value
        .as_ref()
        .and_then(loof_ipc::net::NetStatus::from_payload)
}

/// The NET Flyout shows the message state: no connection at all.
fn net_offline(feed: &Feed) -> bool {
    matches!(
        Condition::of(net_status(feed).as_ref()),
        Condition::Offline | Condition::Airplane
    )
}

fn net_lines(detail: Option<&Detail>, feed: &Feed) -> Vec<Line> {
    let status = net_status(feed);
    let condition = Condition::of(status.as_ref());
    // The words of the chip and its tooltip; before the fields of the connection, `online` alone.
    let (words, warn) = crate::bar_net::headline(condition, feed.net_warned).unwrap_or(
        match status.as_ref().map(|status| status.online) {
            Some(false) => ("Offline", false),
            _ => ("Connected", false),
        },
    );
    let mut lines = vec![Line::Header {
        title: "Network",
        value: Some(words.to_owned()),
        muted: !warn,
        warn,
    }];
    if net_offline(feed) {
        lines.push(Line::Message(if condition == Condition::Airplane {
            "Wireless connections are off."
        } else {
            "No network connection."
        }));
        return lines;
    }
    let rate = |bytes: Option<u64>| bytes.map_or_else(Figure::dash, Figure::rate);
    lines.push(Line::Fact {
        label: "Download".into(),
        value: rate(status.as_ref().map(|status| status.down)),
        app: false,
    });
    lines.push(Line::Fact {
        label: "Upload".into(),
        value: rate(status.as_ref().map(|status| status.up)),
        app: false,
    });
    lines.push(Line::Spark);
    let connection = match detail {
        Some(Detail::Net(network)) => network.connection.as_ref(),
        _ => None,
    };
    if let Some(connection) = connection {
        lines.push(Line::Caption("Connection"));
        // The link and its name when the core reads them (the Wi-Fi profile, never through a
        // location prompt), else the adapter of the default route.
        let link = status
            .as_ref()
            .and_then(|status| status.link)
            .filter(|link| *link != loof_ipc::net::Link::None)
            .unwrap_or(connection.kind);
        let kind = link_label(link);
        let name = status
            .as_ref()
            .and_then(|status| status.name.clone())
            .filter(|name| !name.trim().is_empty() && !name.eq_ignore_ascii_case(kind))
            .unwrap_or_else(|| connection.name().to_owned());
        let value = Figure::plain(name);
        // The mockup draws the Wi-Fi glyph, with the signal Windows shows, before the SSID.
        let value = match link {
            loof_ipc::net::Link::Wifi => value.with_wifi(
                status
                    .as_ref()
                    .and_then(|status| status.bars)
                    .map_or(3, crate::bar_net::arcs),
            ),
            _ => value,
        };
        lines.push(Line::Fact {
            label: kind.into(),
            value,
            app: false,
        });
        if let Some(ipv4) = &connection.ipv4 {
            lines.push(Line::Ipv4(ipv4.clone()));
        }
    }
    if let Some(status) = &status {
        // "In the tooltip and the Flyout only".
        for (shown, label) in [(status.vpn, "VPN"), (status.metered, "Metered")] {
            if shown {
                lines.push(Line::Fact {
                    label: label.into(),
                    value: Figure::plain("On"),
                    app: false,
                });
            }
        }
    }
    lines
}

fn disk_lines(detail: Option<&Detail>) -> Vec<Line> {
    let mut lines = vec![header("Disk", None)];
    let volumes = match detail {
        Some(Detail::Disk(disk)) => disk.volumes.as_slice(),
        _ => &[],
    };
    if volumes.is_empty() {
        lines.push(Line::Message(if detail.is_some() {
            "No drive found."
        } else {
            "Drives unavailable."
        }));
    }
    for (index, volume) in volumes.iter().enumerate() {
        lines.push(Line::Drive {
            index,
            title: volume.title(),
            value: volume
                .readable
                .then(|| Figure::split(pair(volume.used(), volume.total))),
            fraction: volume.readable.then(|| volume.used_fraction()),
            warn: volume.warns(),
        });
    }
    lines
}

/// Volume and mute as shown: the view's own change first, until the topic agrees or a second has
/// passed.
fn volume_shown(feed: &Feed, state: &State) -> (f32, bool) {
    let topic_pct = feed.percent();
    let topic_muted = feed
        .value
        .as_ref()
        .and_then(|value| value.get("muted"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let fresh = |at: Instant| at.elapsed() < Duration::from_secs(1);
    let percent = match state.volume {
        Some((pct, at)) if fresh(at) && topic_pct.map(f32::round) != Some(pct.round()) => pct,
        _ => topic_pct.unwrap_or(0.),
    };
    let muted = match state.muted {
        Some((muted, at)) if fresh(at) && muted != topic_muted => muted,
        _ => topic_muted,
    };
    (percent, muted)
}

fn vol_lines(detail: Option<&Detail>, feed: &Feed, state: &State) -> Vec<Line> {
    let mut lines = vec![header("Volume", None)];
    let outputs = match detail {
        Some(Detail::Vol(audio)) => Some(audio),
        _ => None,
    };
    let Some(audio) = outputs.filter(|audio| !audio.outputs.is_empty()) else {
        lines.push(Line::Message("No output device."));
        return lines;
    };
    let (percent, muted) = volume_shown(feed, state);
    lines.push(Line::Volume { percent, muted });
    // A single output: the section disappears.
    if audio.outputs.len() > 1 {
        lines.push(Line::Caption("Output"));
        let switchable = audio.switchable && !state.switch_failed;
        for (index, output) in audio.outputs.iter().enumerate() {
            lines.push(Line::Output {
                index,
                name: output.name.clone(),
                selected: output.default,
                switchable,
            });
        }
    }
    lines
}

/// The single bottom action: the Windows tool of the module. A Bar Module may have
/// none.
fn action(parts: &Parts, detail: Option<&Detail>, feed: &Feed, state: &State) -> Option<Line> {
    let (label, method, params) = match parts.module {
        DetailModule::Cpu | DetailModule::Ram if parts.resource_monitor => (
            "Open Resource Monitor",
            method::TASK_MANAGER,
            json!({ "manager": "resource_monitor" }),
        ),
        DetailModule::Cpu | DetailModule::Ram => (
            "Open Task Manager",
            method::TASK_MANAGER,
            json!({ "manager": "task_manager" }),
        ),
        // Offline or in airplane mode, the networks to join.
        DetailModule::Net if net_offline(feed) => {
            ("Available networks", method::AVAILABLE_NETWORKS, json!({}))
        }
        DetailModule::Net => ("Network settings", method::NETWORK_SETTINGS, json!({})),
        DetailModule::Disk => ("Storage settings", method::STORAGE_SETTINGS, json!({})),
        DetailModule::Vol => {
            let read_only = match detail {
                Some(Detail::Vol(audio)) => {
                    audio.outputs.is_empty()
                        || (audio.outputs.len() > 1 && (!audio.switchable || state.switch_failed))
                }
                _ => true,
            };
            if read_only {
                ("Sound settings", method::SOUND_SETTINGS, json!({}))
            } else {
                ("Volume mixer", method::VOLUME_MIXER, json!({}))
            }
        }
        DetailModule::Media
        | DetailModule::WindowsUpdate
        | DetailModule::Privacy
        | DetailModule::Language
        | DetailModule::Mic
        | DetailModule::Gpu
        | DetailModule::Bluetooth
        | DetailModule::Brightness
        | DetailModule::Weather
        | DetailModule::Datetime => return extra::action(parts, Detail::extra(detail), feed),
    };
    Some(Line::Action {
        label,
        method,
        params,
    })
}

// ── View ─────────────────────────────────────────────────────────────────────────────────────

pub struct ModuleFlyout {
    id: u64,
    parts: Parts,
    detail: Option<Detail>,
    /// Height the window was opened at: lines that no longer fit reopen it.
    height: f32,
    state: State,
    focus: gpui::FocusHandle,
    claimed: bool,
    nav: Nav,
    /// The slider's track, measured at paint, and whether the thumb is held.
    track: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    /// The tracks of the Brightness sliders, measured at paint, by their place; and the one the
    /// thumb that is held belongs to (`None`: the volume slider).
    screen_tracks: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    drag_screen: Option<usize>,
    sent: Option<Instant>,
    reopening: bool,
    /// The `rev` of the topic the detail was asked for: a Bar Module whose payload carries one gets
    /// its detail again when it moves, instead of at a cadence.
    seen_rev: Option<u64>,
    _bar: Option<gpui::Subscription>,
}

/// The `rev` of the topic of a Flyout, for a Module whose payload carries one.
fn topic_rev(parts: &Parts, cx: &App) -> Option<u64> {
    parts
        .source
        .feed(parts.module.slug(), cx)
        .0
        .and_then(|value| value.get("rev").and_then(Value::as_u64))
}

impl ModuleFlyout {
    /// A new value of the chip arrived.
    fn fed(&mut self, cx: &mut Context<Self>) {
        let rev = topic_rev(&self.parts, cx);
        if rev.is_some() && rev != self.seen_rev {
            self.seen_rev = rev;
            self.refresh(cx);
        }
        cx.notify()
    }

    fn new(
        id: u64,
        parts: Parts,
        detail: Option<Detail>,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        let seen_rev = topic_rev(&parts, cx);
        // Every new chip value redraws the Flyout: the Bar and the feed of a Dock notify once per
        // event. A Module that counts its changes (`rev`) has its detail asked again when the
        // count moves.
        let observed = match &parts.source {
            Source::Bar(bar) => bar
                .upgrade()
                .map(|bar| cx.observe(&bar, |flyout, _, cx| flyout.fed(cx))),
            Source::Dock(feed) => feed
                .upgrade()
                .map(|feed| cx.observe(&feed, |flyout, _, cx| flyout.fed(cx))),
        };
        // The progress of a playing track moves once a second, and only then.
        if extra::ticks_module(parts.module) {
            cx.spawn(async move |flyout, cx| {
                loop {
                    Timer::after(Duration::from_secs(1)).await;
                    if !crate::popup::is_open_id(id) {
                        return;
                    }
                    let alive = flyout.update(cx, |flyout, cx| {
                        if extra::ticks(flyout.parts.module, Detail::extra(flyout.detail.as_ref()))
                        {
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
        if let Some(every) = cadence(parts.module) {
            let commands = parts.commands.clone();
            let module = parts.module;
            cx.spawn(async move |flyout, cx| {
                loop {
                    Timer::after(every).await;
                    if !crate::popup::is_open_id(id) {
                        return;
                    }
                    let detail = ask(&commands, module, REPLY_WAIT).await;
                    let alive = flyout.update(cx, |flyout, cx| {
                        if detail.is_some() {
                            flyout.detail = detail;
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
        Self {
            id,
            parts,
            detail,
            height,
            state: State::default(),
            focus: cx.focus_handle(),
            claimed: false,
            nav: Nav::default(),
            track: Rc::new(Cell::new(Bounds::default())),
            dragging: false,
            screen_tracks: Rc::default(),
            drag_screen: None,
            sent: None,
            reopening: false,
            seen_rev,
            _bar: observed,
        }
    }

    fn send(&self, method: &'static str, params: Value) {
        let _ = self.parts.commands.send(Command::notify(method, params));
    }

    fn content(&self, cx: &App) -> (Content, Feed) {
        let feed = Feed::read(&self.parts, cx);
        let content = Content::of(&self.parts, self.detail.as_ref(), &feed, &self.state);
        (content, feed)
    }

    /// Asks again (after a switch of output) and redraws with the answer.
    fn refresh(&self, cx: &mut Context<Self>) {
        let commands = self.parts.commands.clone();
        let module = self.parts.module;
        cx.spawn(async move |flyout, cx| {
            let detail = ask(&commands, module, REPLY_WAIT).await;
            let _ = flyout.update(cx, |flyout, cx| {
                if detail.is_some() {
                    flyout.detail = detail;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn activate(&mut self, target: Target, cx: &mut Context<Self>) {
        let (content, feed) = self.content(cx);
        match target {
            Target::Action => {
                if let Some(
                    Line::Action { method, params, .. }
                    | Line::InternalAction { method, params, .. },
                ) = content.lines.last()
                {
                    self.send(method, params.clone());
                }
                crate::popup::close_later(self.id);
            }
            Target::Mute => {
                let (_, muted) = volume_shown(&feed, &self.state);
                self.state.muted = Some((!muted, Instant::now()));
                let command = if self.parts.module == DetailModule::Mic {
                    loof_ipc::mic::method::SET_MUTE
                } else {
                    method::SET_MUTE
                };
                self.send(command, json!({ "muted": !muted }));
            }
            Target::Slider => {}
            Target::Previous => self.send(loof_ipc::media::method::PREVIOUS, json!({})),
            Target::PlayPause => self.send(loof_ipc::media::method::PLAY_PAUSE, json!({})),
            Target::Next => self.send(loof_ipc::media::method::NEXT, json!({})),
            Target::Session(index) => self.select_session(index, cx),
            Target::Restart => {
                self.state.confirming = true;
                self.focus_after_confirmation(Target::Cancel, cx);
            }
            Target::Cancel => {
                self.state.confirming = false;
                self.focus_after_confirmation(Target::Restart, cx);
            }
            Target::Confirm => {
                self.send(loof_ipc::windows_update::method::RESTART_NOW, json!({}));
                crate::popup::close_later(self.id);
            }
            Target::Link(index) => {
                let link = content.lines.iter().find_map(|line| match line {
                    Line::Link {
                        index: at,
                        method,
                        params,
                        ..
                    } if *at == index => Some((*method, params.clone())),
                    _ => None,
                });
                if let Some((method, params)) = link {
                    self.send(method, params);
                    crate::popup::close_later(self.id);
                }
            }
            Target::Layout(index) => self.select_layout(index, cx),
            Target::Brightness(_) => {}
            Target::Switch => {
                if let Some(&Line::Switch { on, .. }) = content
                    .lines
                    .iter()
                    .find(|line| matches!(line, Line::Switch { .. }))
                {
                    self.state.radio = Some((!on, Instant::now()));
                    self.send(loof_ipc::bluetooth::SET_POWER, json!({ "on": !on }));
                }
            }
            Target::Device(_) => {
                // No public API connects a device: the row leads to where Windows does.
                self.send(loof_ipc::bluetooth::OPEN_SETTINGS, json!({}));
                crate::popup::close_later(self.id);
            }
            Target::Output(index) if self.parts.module == DetailModule::Mic => {
                self.switch_input(index, cx)
            }
            Target::Output(index) => self.switch_output(index, cx),
            Target::Ipv4 => {
                if let Some(Line::Ipv4(address)) = content
                    .lines
                    .iter()
                    .find(|line| matches!(line, Line::Ipv4(_)))
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                    let at = Instant::now();
                    self.state.copied = Some(at);
                    cx.spawn(async move |flyout, cx| {
                        Timer::after(COPIED).await;
                        let _ = flyout.update(cx, |flyout, cx| {
                            if flyout.state.copied == Some(at) {
                                flyout.state.copied = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }
            Target::Drive(index) => {
                if let Some(Detail::Disk(disk)) = &self.detail
                    && let Some(volume) = disk.volumes.get(index)
                {
                    self.send(method::OPEN_DRIVE, json!({ "root": volume.root }));
                    crate::popup::close_later(self.id);
                }
            }
        }
        cx.notify();
    }

    /// The keyboard goes to `target` of the lines the new state draws, if the keyboard was in use:
    /// the confirmation opens on Cancel and closes on the button it replaced.
    fn focus_after_confirmation(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.nav.current().is_none() {
            return;
        }
        let (content, _) = self.content(cx);
        if let Some(at) = content.targets().iter().position(|at| *at == target) {
            self.nav = Nav::on(at);
        }
    }

    /// Makes output `index` the default one; a refusal turns the list read-only.
    fn switch_output(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Detail::Vol(audio)) = &mut self.detail else {
            return;
        };
        let Some(id) = audio.outputs.get(index).map(|output| output.id.clone()) else {
            return;
        };
        if audio.outputs[index].default {
            return;
        }
        for (at, output) in audio.outputs.iter_mut().enumerate() {
            output.default = at == index;
        }
        self.request_switch(method::SET_OUTPUT, json!({ "id": id }), cx);
    }

    /// Makes input `index` of the Microphone Flyout the default one, the same way.
    fn switch_input(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Detail::Extra(_, value)) = &mut self.detail else {
            return;
        };
        let Ok(mut mic) = serde_json::from_value::<loof_ipc::mic::MicDetail>(value.clone()) else {
            return;
        };
        let Some(id) = mic.inputs.get(index).map(|input| input.id.clone()) else {
            return;
        };
        if mic.inputs[index].default {
            return;
        }
        for (at, input) in mic.inputs.iter_mut().enumerate() {
            input.default = at == index;
        }
        if let Ok(next) = serde_json::to_value(&mic) {
            *value = next;
        }
        self.request_switch(loof_ipc::mic::method::SET_INPUT, json!({ "id": id }), cx);
    }

    /// Switches to layout `index` of the Keyboard language Flyout's list, shown at once; the
    /// core's view comes back with the reply and again when the topic's `rev` moves.
    fn select_layout(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Detail::Extra(_, value)) = &mut self.detail else {
            return;
        };
        let Ok(mut language) =
            serde_json::from_value::<loof_ipc::language::LanguageDetail>(value.clone())
        else {
            return;
        };
        let Some(id) = language.layouts.get(index).map(|layout| layout.id.clone()) else {
            return;
        };
        if language.layouts[index].active {
            return;
        }
        for (at, layout) in language.layouts.iter_mut().enumerate() {
            layout.active = at == index;
        }
        if let Ok(next) = serde_json::to_value(&language) {
            *value = next;
        }
        self.request_switch(loof_ipc::language::method::SELECT, json!({ "id": id }), cx);
    }

    /// Follows session `index` of the Media Flyout's list: 0 is Automatic, which follows Windows,
    /// then Windows' sessions in order; the choice stays until that session closes.
    fn select_session(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(Detail::Extra(_, value)) = &self.detail else {
            return;
        };
        let Ok(media) = serde_json::from_value::<loof_ipc::media::MediaDetail>(value.clone())
        else {
            return;
        };
        let id = match index {
            0 => Value::Null,
            at => match media.sessions.get(at - 1) {
                Some(session) => json!(session.id),
                None => return,
            },
        };
        self.request_switch(
            loof_ipc::media::method::SELECT_SESSION,
            json!({ "id": id }),
            cx,
        );
    }

    /// Sends the switch of the default device, shown at once; a refusal of Windows turns the list
    /// read-only, and the core's view of the devices comes back either way.
    fn request_switch(&mut self, method: &'static str, params: Value, cx: &mut Context<Self>) {
        let (command, reply) = Command::request(method, params);
        if self.parts.commands.send(command).is_err() {
            return;
        }
        cx.spawn(async move |flyout, cx| {
            let deadline = Instant::now() + REPLY_WAIT;
            // Only a refusal of Windows is a failure. A reply that is late or never comes says
            // nothing: the switch may well have happened, and the refresh below shows the truth.
            let refused = loop {
                match reply.try_recv() {
                    Ok(result) => break result.is_err(),
                    Err(std::sync::mpsc::TryRecvError::Empty) if Instant::now() < deadline => {
                        Timer::after(Duration::from_millis(16)).await;
                    }
                    Err(_) => break false,
                }
            };
            let _ = flyout.update(cx, |flyout, cx| {
                if refused {
                    flyout.state.switch_failed = true;
                }
                // The core's view of the devices, whichever way it went.
                flyout.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The thumb moved to `percent`: shown at once, sent at most every 40 ms while dragged, and
    /// always on release.
    fn set_volume(&mut self, percent: f32, release: bool, cx: &mut Context<Self>) {
        let percent = percent.clamp(0., 100.).round();
        self.state.volume = Some((percent, Instant::now()));
        let due = self.sent.is_none_or(|at| at.elapsed() >= DRAG_SEND);
        if due || release {
            self.sent = Some(Instant::now());
            let command = if self.parts.module == DetailModule::Mic {
                loof_ipc::mic::method::SET_LEVEL
            } else {
                method::SET_VOLUME
            };
            self.send(command, json!({ "pct": percent }));
        }
        cx.notify();
    }

    fn percent_at(&self, x: Pixels) -> f32 {
        percent_in(self.track.get(), x)
    }

    /// The thumb that is held moved to the pointer at `x`: the volume's, or a screen's.
    fn drag_to(&mut self, x: Pixels, release: bool, cx: &mut Context<Self>) {
        match self.drag_screen {
            Some(index) => {
                let track = self
                    .screen_tracks
                    .borrow()
                    .get(&index)
                    .copied()
                    .unwrap_or_default();
                self.set_brightness(index, percent_in(track, x), release, cx);
            }
            None => {
                let percent = self.percent_at(x);
                self.set_volume(percent, release, cx);
            }
        }
    }

    /// The slider of the screen at `index` moved to `percent`: shown at once, sent at most
    /// every 40 ms while dragged, and always on release. The core writes it after its own wait.
    fn set_brightness(
        &mut self,
        index: usize,
        percent: f32,
        release: bool,
        cx: &mut Context<Self>,
    ) {
        let (content, _) = self.content(cx);
        let Some(device) = content.lines.iter().find_map(|line| match line {
            Line::Brightness {
                index: at, device, ..
            } if *at == index => Some(device.clone()),
            _ => None,
        }) else {
            return;
        };
        let percent = percent.clamp(0., 100.).round();
        self.state.brightness = Some((device.clone(), percent, Instant::now()));
        let due = self.sent.is_none_or(|at| at.elapsed() >= DRAG_SEND);
        if due || release {
            self.sent = Some(Instant::now());
            self.send(
                loof_ipc::brightness::SET,
                json!({ "device": device, "pct": percent }),
            );
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let (content, feed) = self.content(cx);
        let targets = content.targets();
        let stroke = &event.keystroke;
        // The focused slider takes the horizontal keys: ← → by 2, Page by 10, Home and End.
        if self.nav.current().and_then(|at| targets.get(at)) == Some(&Target::Slider)
            && !(stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform)
        {
            let (now, _) = volume_shown(&feed, &self.state);
            let next = match stroke.key.as_str() {
                "left" => Some(now - 2.),
                "right" => Some(now + 2.),
                "pagedown" => Some(now - 10.),
                "pageup" => Some(now + 10.),
                "home" => Some(0.),
                "end" => Some(100.),
                _ => None,
            };
            if let Some(next) = next {
                self.set_volume(next, true, cx);
                cx.stop_propagation();
                return;
            }
        }
        let Some(key) = Key::from_stroke(stroke) else {
            return;
        };
        // A focused Brightness slider takes the horizontal keys too.
        if let Some(&Target::Brightness(index)) = self.nav.current().and_then(|at| targets.get(at))
            && !(stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform)
            && let Some(now) = content.lines.iter().find_map(|line| match line {
                Line::Brightness {
                    index: at,
                    percent: Some(percent),
                    ..
                } if *at == index => Some(*percent),
                _ => None,
            })
            && let Some(next) = brightness_key(
                stroke.key.as_str(),
                now,
                brightness_step(&self.parts.options),
            )
        {
            self.set_brightness(index, next, true, cx);
            cx.stop_propagation();
            return;
        }
        let focusable = vec![true; targets.len()];
        match self.nav.press(key, &focusable, event.is_held) {
            Press::Ignored => return,
            Press::Moved => {}
            Press::Activate(at) => {
                if let Some(&target) = targets.get(at) {
                    self.activate(target, cx);
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// The 90 s curve, painted as rectangles in the frame that lays it out.
///
/// It was an SVG rasterized into a new `gpui::Image` at every render: such an image is
/// decoded asynchronously, so nothing is drawn until it is ready, and its arrival redraws the view,
/// whose curve has moved by then (x is an age), hence a new image, still pending. Then it was
/// vector paths (`paint_path`), which the owner still did not see in the Flyouts. Rectangles are
/// what every other element of the Flyout is made of: they go through the same pass, follow the
/// popup's entry and exit transform (a path ignores it), and need neither decoding nor the
/// multisampled path texture.
///
/// The curve fills the box its caller sizes: the Flyout's, or the value of a chip with
/// `value_display = "graph"`; `top` is its [`ceiling`].
pub fn curve(
    samples: Vec<(Instant, f32)>,
    top: f32,
    fill: gpui::Rgba,
    stroke: gpui::Rgba,
) -> gpui::Canvas<()> {
    let now = Instant::now();
    gpui::canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let scale = window.scale_factor();
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let points = spark_points(&samples, now, top, width, height);
            let cells = spark_cells(&points, scale, width, height);
            // The box starts on a physical pixel, so every rectangle does.
            let origin = (
                (f32::from(bounds.origin.x) * scale).round(),
                (f32::from(bounds.origin.y) * scale).round(),
            );
            let mut paint = |cells: &[Rect], color: gpui::Rgba| {
                for cell in cells {
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(
                                px((origin.0 + cell.x) / scale),
                                px((origin.1 + cell.y) / scale),
                            ),
                            gpui::size(px(cell.width / scale), px(cell.height / scale)),
                        ),
                        gpui::Rgba {
                            a: color.a * cell.coverage,
                            ..color
                        },
                    ));
                }
            };
            paint(&cells.area, fill);
            paint(&cells.line, stroke);
        },
    )
}

/// The curve of a Flyout: the width of its content, `text` at 8 % under a `muted` line.
fn flyout_curve(samples: Vec<(Instant, f32)>, module: DetailModule) -> impl IntoElement {
    let theme = crate::popup_theme::current();
    let fill = crate::dock_theme::color(crate::dock_theme::faded(theme.text, 0.08));
    let stroke = crate::dock_theme::color(theme.muted);
    let top = ceiling(module, &samples);
    curve(samples, top, fill, stroke)
        .w(px(WIDTH - 2. * INSET - 20.))
        .h(px(SPARK_HEIGHT))
}

/// Colours of this frame.
#[derive(Clone, Copy)]
struct Ink {
    strong: gpui::Rgba,
    text: gpui::Rgba,
    /// The colour of `text`, for the glyphs drawn as images.
    glyph: Rgba,
    muted: gpui::Rgba,
    track: gpui::Rgba,
    warn: gpui::Rgba,
    hover: gpui::Rgba,
    rule: gpui::Rgba,
    accent: gpui::Rgba,
    /// `text-faint`: `text-muted` at 72 % over the surface, the tone of the small captions.
    faint: gpui::Rgba,
    selected: gpui::Rgba,
    selected_border: gpui::Rgba,
    thumb_border: gpui::Rgba,
    raised: gpui::Rgba,
    /// The pack of the network module, for its Wi-Fi glyph.
    net: loof_style::IconPack,
}

impl Ink {
    fn new(warn: Rgba) -> Self {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let faded = crate::dock_theme::faded;
        Self {
            strong: color(theme.strong),
            text: color(faded(theme.text, 0.86)),
            glyph: faded(theme.text, 0.86),
            muted: color(theme.muted),
            track: color(faded(theme.text, 0.22)),
            warn: color(warn),
            hover: crate::popup::row_hover(),
            faint: color(faded(theme.muted, 0.72)),
            rule: color(faded(theme.text, 0.1)),
            accent: color(theme.primary),
            // `control_bg_selected` and its border: the primary over the surface.
            selected: color(faded(theme.primary, 0.16)),
            selected_border: color(faded(theme.primary, 0.5)),
            thumb_border: color(theme.primary_hover),
            raised: color(theme.raised),
            net: loof_style::IconPack::Gloof,
        }
    }
}

impl Render for ModuleFlyout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = crate::frame_trace::span("render module flyout");
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        let (content, feed) = self.content(cx);
        // Lines that no longer fit the window (a drive plugged in, the connection lost): the
        // Flyout reopens at its new height, once.
        if (content.height() - self.height).abs() > 0.5 && !self.reopening {
            self.reopening = true;
            let parts = self.parts.clone();
            let detail = self.detail.clone();
            let kept = Kept {
                state: std::mem::take(&mut self.state),
                nav: self.nav,
            };
            cx.defer(move |cx| show(cx, parts, detail, kept));
        }
        let ink = Ink {
            net: self.parts.icons.net,
            ..Ink::new(self.parts.warn)
        };
        // The packs of the module that opened it, in a Bar or a Dock.
        let icons = self.parts.icons;
        let mut samples = Some(feed.samples);
        let targets = content.targets();
        let look = |target: Target| match targets.iter().position(|at| *at == target) {
            Some(at) => self.nav.look(at),
            None => Look::Hoverable,
        };
        // The rows take the corners of the Theme's menus.
        let radius = crate::popup_theme::current().radius;
        let scale = window.scale_factor();
        let mut children: Vec<gpui::AnyElement> = Vec::new();
        for line in content.lines.iter().cloned() {
            let element = match line {
                Line::Header {
                    title,
                    value,
                    muted,
                    warn,
                } => header_row(&ink, title.into(), value, muted, warn),
                Line::Fact { label, value, app } => {
                    fact_row(&ink, label, value, app, scale).into_any_element()
                }
                Line::Caption(text) => div()
                    .flex_none()
                    .h(px(CAPTION))
                    .px(px(10.))
                    .pt(px(10.))
                    .text_size(px(10.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(ink.faint)
                    .child(text.to_uppercase())
                    .into_any_element(),
                Line::Meter { fraction, warn } => meter(&ink, fraction, warn).into_any_element(),
                Line::Spark => div()
                    .flex_none()
                    .h(px(SPARK))
                    .px(px(10.))
                    .pt(px(2.))
                    .children(
                        samples
                            .take()
                            .map(|samples| flyout_curve(samples, self.parts.module)),
                    )
                    .into_any_element(),
                Line::Ipv4(address) => {
                    let copied = self.state.copied.is_some();
                    let row = div()
                        .id("module-flyout-ipv4")
                        .flex_none()
                        .h(px(ROW))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .rounded(px(radius))
                        .cursor_pointer()
                        .child(div().text_color(ink.muted).child("IPv4"))
                        .child(
                            div()
                                .text_color(if copied { ink.strong } else { ink.text })
                                .child(if copied { "Copied".to_owned() } else { address }),
                        );
                    crate::popup::highlight(row, look(Target::Ipv4), ink.hover, radius)
                        .on_click(cx.listener(|flyout, _, _, cx| flyout.activate(Target::Ipv4, cx)))
                        .into_any_element()
                }
                Line::Drive {
                    index,
                    title,
                    value,
                    fraction,
                    warn,
                } => {
                    let block = div()
                        .id(("module-flyout-drive", index))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .rounded(px(radius))
                        .child(fact_row(
                            &ink,
                            title,
                            value.unwrap_or_else(|| Figure::plain("Unavailable")),
                            true,
                            scale,
                        ))
                        .children(fraction.map(|fraction| meter(&ink, fraction, warn)));
                    if fraction.is_some() {
                        crate::popup::highlight(
                            block.cursor_pointer(),
                            look(Target::Drive(index)),
                            ink.hover,
                            radius,
                        )
                        .on_click(cx.listener(move |flyout, _, _, cx| {
                            flyout.activate(Target::Drive(index), cx)
                        }))
                        .into_any_element()
                    } else {
                        block.into_any_element()
                    }
                }
                Line::Volume { percent, muted } => {
                    self.volume_row(&ink, percent, muted, &look, scale, cx)
                }
                Line::Output {
                    index,
                    name,
                    selected,
                    switchable,
                } => {
                    let row = div()
                        .id(("module-flyout-output", index))
                        .flex_none()
                        .h(px(OUTPUT))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(radius))
                        .border_1()
                        .border_color(if selected {
                            ink.selected_border
                        } else {
                            crate::dock_theme::color(Rgba::TRANSPARENT)
                        })
                        .when(selected, |row| row.bg(ink.selected))
                        .text_color(if selected { ink.strong } else { ink.text })
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .children(selected.then(|| {
                            img(check_glyph(ink.strong, scale))
                                .flex_none()
                                .size(px(12.))
                        }));
                    if switchable {
                        crate::popup::highlight(
                            row.cursor_pointer(),
                            look(Target::Output(index)),
                            ink.hover,
                            radius,
                        )
                        .on_click(cx.listener(move |flyout, _, _, cx| {
                            flyout.activate(Target::Output(index), cx)
                        }))
                        .into_any_element()
                    } else {
                        row.into_any_element()
                    }
                }
                Line::Message(text) => div()
                    .flex_none()
                    .h(px(MESSAGE))
                    .px(px(10.))
                    .pt(px(6.))
                    .text_color(ink.muted)
                    .child(text)
                    .into_any_element(),
                Line::Rule => div()
                    .flex_none()
                    .h(px(RULE))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .child(div().w_full().h(px(1.)).bg(ink.rule))
                    .into_any_element(),
                Line::Action { label, .. } => {
                    let row = div()
                        .id("module-flyout-action")
                        .flex_none()
                        .h(px(ACTION))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(radius))
                        .cursor_pointer()
                        .text_color(ink.text)
                        .child(label)
                        .child(img(external_glyph(ink.muted, scale)).size(px(12.)));
                    crate::popup::highlight(row, look(Target::Action), ink.hover, radius)
                        .on_click(
                            cx.listener(|flyout, _, _, cx| flyout.activate(Target::Action, cx)),
                        )
                        .into_any_element()
                }
                Line::Level { fraction, off } => level_meter(fraction, off).into_any_element(),
                Line::Now {
                    cover,
                    icon,
                    title,
                    subtitle,
                } => self.media_now(&ink, cover, icon, title, subtitle, scale, cx),
                Line::Progress {
                    fraction,
                    position,
                    duration,
                } => extra::progress_row(&ink, fraction, position, duration).into_any_element(),
                Line::Transport {
                    previous,
                    playing,
                    play_pause,
                    next,
                } => self.media_transport(
                    &ink,
                    (previous, playing, play_pause, next),
                    &look,
                    scale,
                    cx,
                ),
                Line::Session {
                    index,
                    name,
                    detail,
                    selected,
                    icon,
                } => {
                    self.media_session(&ink, index, name, detail, selected, icon, &look, scale, cx)
                }
                Line::Button { label, target } => {
                    self.primary_button(&ink, label, target, &look, cx)
                }
                Line::Confirm {
                    title,
                    message,
                    cancel,
                    accept,
                } => self.confirmation(&ink, (title, message), (cancel, accept), &look, cx),
                Line::Layout {
                    index,
                    code,
                    name,
                    detail,
                    selected,
                    switchable,
                } => self.language_layout(
                    &ink,
                    (index, code, name, detail),
                    (selected, switchable),
                    &look,
                    scale,
                    cx,
                ),
                Line::Link { index, label, .. } => {
                    let row = div()
                        .id(("module-flyout-link", index))
                        .flex_none()
                        .h(px(ACTION))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(radius))
                        .cursor_pointer()
                        .text_color(ink.text)
                        .child(label)
                        .child(img(external_glyph(ink.muted, scale)).size(px(12.)));
                    crate::popup::highlight(row, look(Target::Link(index)), ink.hover, radius)
                        .on_click(cx.listener(move |flyout, _, _, cx| {
                            flyout.activate(Target::Link(index), cx)
                        }))
                        .into_any_element()
                }
                Line::Switch { title, on, enabled } => {
                    let switch = div()
                        .flex_none()
                        .relative()
                        .w(px(34.))
                        .h(px(20.))
                        .rounded_full()
                        .border_1()
                        .border_color(if on { ink.accent } else { ink.rule })
                        .bg(if on { ink.accent } else { ink.raised })
                        .child(
                            div()
                                .absolute()
                                .top(px(3.))
                                .left(px(if on { 16. } else { 2. }))
                                .size(px(12.))
                                .rounded_full()
                                .bg(if on { ink.strong } else { ink.muted }),
                        );
                    let row = div()
                        .id("module-flyout-switch")
                        .flex_none()
                        .h(px(HEADER))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .rounded(px(radius))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(ink.strong)
                                .child(title),
                        )
                        .child(switch);
                    if enabled {
                        crate::popup::highlight(
                            row.cursor_pointer(),
                            look(Target::Switch),
                            ink.hover,
                            radius,
                        )
                        .on_click(
                            cx.listener(|flyout, _, _, cx| flyout.activate(Target::Switch, cx)),
                        )
                        .into_any_element()
                    } else {
                        row.into_any_element()
                    }
                }
                Line::Device {
                    index,
                    icon,
                    name,
                    connected,
                    state,
                } => {
                    let dot = crate::popup_theme::current().bluetooth_dot;
                    let row = div()
                        .id(("module-flyout-device", index))
                        .flex_none()
                        .h(px(ROW))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(radius))
                        .cursor_pointer()
                        .child(
                            img(crate::glyphs::bluetooth_device(
                                icon,
                                crate::popup_theme::current().muted,
                                15.,
                                scale,
                            ))
                            .flex_none()
                            .size(px(15.)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(ink.text)
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .whitespace_nowrap()
                                .text_color(if connected { ink.text } else { ink.muted })
                                .children(connected.then(|| {
                                    div()
                                        .flex_none()
                                        .size(px(dot.size))
                                        .rounded_full()
                                        .bg(crate::dock_theme::color(dot.color))
                                }))
                                .child(state),
                        );
                    crate::popup::highlight(row, look(Target::Device(index)), ink.hover, radius)
                        .on_click(cx.listener(move |flyout, _, _, cx| {
                            flyout.activate(Target::Device(index), cx)
                        }))
                        .into_any_element()
                }
                Line::Adapter { name, load } => {
                    let line = crate::popup_theme::current().gpu_adapter;
                    div()
                        .flex_none()
                        .h(px(ROW))
                        .pl(px(line.padding[0]))
                        .pr(px(line.padding[1]))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(crate::dock_theme::color(line.label))
                                .child(SharedString::from(name)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(crate::dock_theme::color(line.value))
                                .child(load),
                        )
                        .into_any_element()
                }
                Line::Brightness {
                    index,
                    name,
                    percent,
                    ..
                } => self.brightness_row(&ink, index, name, percent, &look, scale, cx),
                Line::Notice(text) => div()
                    .flex_none()
                    .h(px(MESSAGE))
                    .px(px(10.))
                    .pt(px(6.))
                    .text_color(ink.muted)
                    .child(text)
                    .into_any_element(),
                Line::Heading { title, value } => {
                    header_row(&ink, title.into(), value, true, false)
                }
                Line::Conditions {
                    icon,
                    temperature,
                    condition,
                    extremes,
                } => div()
                    .flex_none()
                    .h(px(NOW))
                    .px(px(10.))
                    .pt(px(8.))
                    .pb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        img(crate::glyphs::weather(
                            &icon,
                            icons.weather,
                            crate::popup_theme::current().strong,
                            28.,
                            scale,
                        ))
                        .flex_none()
                        .size(px(28.)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(28.))
                            .font_weight(FontWeight(550.))
                            .text_color(ink.strong)
                            .child(temperature),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .text_color(ink.muted)
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ink.text)
                                    .child(condition),
                            )
                            .child(div().truncate().child(extremes)),
                    )
                    .into_any_element(),
                Line::Wind { degrees, text } => div()
                    .flex_none()
                    .h(px(ROW))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(div().flex_none().text_color(ink.muted).child("Wind"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .whitespace_nowrap()
                            .text_color(ink.text)
                            .child(
                                img(crate::glyphs::wind(
                                    degrees,
                                    crate::popup_theme::current().text,
                                    12.,
                                    scale,
                                ))
                                .flex_none()
                                .size(px(12.)),
                            )
                            .child(text),
                    )
                    .into_any_element(),
                Line::Hours(hours) => {
                    let cell = crate::popup_theme::current().weather;
                    div()
                        .flex_none()
                        .h(px(hours_height()))
                        .px(px(6.))
                        .pt(px(2.))
                        .pb(px(4.))
                        .flex()
                        .children(hours.into_iter().enumerate().map(
                            |(index, (label, icon, temperature))| {
                                div()
                                    .id(("module-flyout-hour", index))
                                    // A width the seven hours do not fit in shrinks them all alike.
                                    .flex_shrink()
                                    .w(px(cell.hour_width))
                                    .pt(px(cell.hour_padding[0]))
                                    .pb(px(cell.hour_padding[1]))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(4.))
                                    .rounded(px(cell.hour_radius))
                                    .hover(|hour| hour.bg(ink.hover))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(ink.muted)
                                            .whitespace_nowrap()
                                            .child(label),
                                    )
                                    .child(
                                        img(crate::glyphs::weather(
                                            &icon,
                                            icons.weather,
                                            crate::popup_theme::current().text,
                                            16.,
                                            scale,
                                        ))
                                        .flex_none()
                                        .size(px(16.)),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(ink.text)
                                            .child(temperature),
                                    )
                            },
                        ))
                        .into_any_element()
                }
                Line::Day {
                    name,
                    icon,
                    low,
                    high,
                    from,
                    to,
                } => {
                    let range = crate::popup_theme::current().weather;
                    div()
                        .flex_none()
                        .h(px(ROW))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(46.))
                                .truncate()
                                .text_color(ink.text)
                                .child(name),
                        )
                        .child(
                            img(crate::glyphs::weather(
                                &icon,
                                icons.weather,
                                crate::popup_theme::current().text,
                                15.,
                                scale,
                            ))
                            .flex_none()
                            .size(px(15.)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(26.))
                                .flex()
                                .justify_end()
                                .text_color(ink.muted)
                                .child(low),
                        )
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w(px(96.))
                                .h(px(range.range_height))
                                .rounded(px(range.range_radius))
                                .bg(crate::dock_theme::color(range.range_track))
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(relative(from))
                                        .w(relative((to - from).max(0.)))
                                        .rounded(px(range.range_radius))
                                        .bg(crate::dock_theme::color(range.range_fill)),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(26.))
                                .flex()
                                .justify_end()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ink.text)
                                .child(high),
                        )
                        .into_any_element()
                }
                Line::Attribution(text) => div()
                    .flex_none()
                    .h(px(ATTRIBUTION))
                    .px(px(10.))
                    .pt(px(6.))
                    .text_size(px(11.))
                    .text_color(ink.faint)
                    .whitespace_nowrap()
                    .child(text)
                    .into_any_element(),
                Line::InternalAction { label, .. } => {
                    let row = div()
                        .id("module-flyout-action")
                        .flex_none()
                        .h(px(ACTION))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .rounded(px(radius))
                        .cursor_pointer()
                        .text_color(ink.text)
                        .child(label)
                        .child(
                            img(crate::glyphs::chevron(
                                0.,
                                crate::popup_theme::current().muted,
                                12.,
                                scale,
                            ))
                            .size(px(12.)),
                        );
                    crate::popup::highlight(row, look(Target::Action), ink.hover, radius)
                        .on_click(
                            cx.listener(|flyout, _, _, cx| flyout.activate(Target::Action, cx)),
                        )
                        .into_any_element()
                }
            };
            children.push(element);
        }
        crate::popup::frame(crate::popup_theme::Kind::Flyout)
            .id("module-flyout")
            .p(px(INSET))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|flyout, event: &gpui::KeyDownEvent, _, cx| flyout.key_down(event, cx)),
            )
            // The pointer takes the highlight back from the keyboard.
            .on_mouse_move(cx.listener(|flyout, _: &MouseMoveEvent, _, cx| {
                if flyout.nav.current().is_some() && !flyout.dragging {
                    flyout.nav.clear();
                    cx.notify();
                }
            }))
            .children(children)
            .child(drag_watch(cx.entity().downgrade(), self.dragging))
    }
}

impl ModuleFlyout {
    /// The slider of a screen: the sun, the rail and the value, the name of the screen
    /// above it when there are several. A value not read yet is a dash and has no thumb.
    #[allow(clippy::too_many_arguments)]
    fn brightness_row(
        &self,
        ink: &Ink,
        index: usize,
        name: Option<String>,
        percent: Option<f32>,
        look: &dyn Fn(Target) -> Look,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let focused = look(Target::Brightness(index)) == Look::Focused;
        let fraction = percent.map_or(0., |percent| (percent / 100.).clamp(0., 1.));
        let line = crate::popup_theme::current().brightness_screen;
        let tracks = self.screen_tracks.clone();
        let mut slider = div()
            .id(("module-flyout-screen", index))
            .relative()
            .flex_1()
            .h(px(20.))
            .child(
                gpui::canvas(
                    move |bounds, _, _| {
                        tracks.borrow_mut().insert(index, bounds);
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(slider_inner(
                ink,
                fraction,
                focused,
                ink.accent,
                percent.is_some(),
            ));
        if percent.is_some() {
            slider = slider.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                cx.listener(move |flyout, event: &gpui::MouseDownEvent, _, cx| {
                    flyout.dragging = true;
                    flyout.drag_screen = Some(index);
                    flyout.drag_to(event.position.x, false, cx);
                }),
            );
        }
        let sun = img(crate::glyphs::sun(
            percent.is_some_and(|percent| percent < 50.),
            crate::popup_theme::current().muted,
            15.,
            scale,
        ))
        .size(px(15.));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .children(name.map(|name| {
                div()
                    .flex_none()
                    .h(px(CAPTION))
                    .pl(px(line.padding[0]))
                    .pr(px(line.padding[1]))
                    .pt(px(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::dock_theme::color(line.color))
                    .truncate()
                    .child(SharedString::from(name))
            }))
            .child(
                div()
                    .flex_none()
                    .h(px(VOLUME))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(sun),
                    )
                    .child(slider)
                    .child(
                        div()
                            .flex_none()
                            .w(px(30.))
                            .flex()
                            .justify_end()
                            .text_color(if percent.is_some() {
                                ink.strong
                            } else {
                                ink.muted
                            })
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(percent.map_or_else(|| "—".to_owned(), |p| format!("{p:.0}"))),
                    ),
            )
            .into_any_element()
    }

    /// Mute button, the Settings slider and the value (`volrow` of the mockup).
    fn volume_row(
        &self,
        ink: &Ink,
        percent: f32,
        muted: bool,
        look: &dyn Fn(Target) -> Look,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let fraction = (percent / 100.).clamp(0., 1.);
        let slider_focused = look(Target::Slider) == Look::Focused;
        let radius = crate::popup_theme::current().radius;
        let mute = crate::popup::highlight(
            div()
                .id("module-flyout-mute")
                .flex_none()
                .size(px(MUTE_BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius))
                .cursor_pointer()
                .child(
                    img(if self.parts.module == DetailModule::Mic {
                        crate::glyphs::mic(muted, crate::popup_theme::current().text, 15., scale)
                    } else {
                        crate::glyphs::volume(
                            crate::glyphs::Speaker::of(muted, None),
                            // The pack of the module, in a Bar or a Dock.
                            self.parts.icons.vol,
                            crate::popup_theme::current().text,
                            15.,
                            scale,
                        )
                    })
                    .size(px(15.)),
                ),
            look(Target::Mute),
            ink.hover,
            radius,
        )
        .on_click(cx.listener(|flyout, _, _, cx| flyout.activate(Target::Mute, cx)));
        let track = self.track.clone();
        let inner = slider_inner(
            ink,
            fraction,
            slider_focused,
            if muted { ink.muted } else { ink.accent },
            true,
        );
        let slider = div()
            .id("module-flyout-slider")
            .relative()
            .flex_1()
            .h(px(20.))
            .cursor_pointer()
            .child(
                gpui::canvas(move |bounds, _, _| track.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(inner)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|flyout, event: &gpui::MouseDownEvent, _, cx| {
                    flyout.dragging = true;
                    flyout.drag_screen = None;
                    let percent = flyout.percent_at(event.position.x);
                    flyout.set_volume(percent, false, cx);
                }),
            );
        div()
            .flex_none()
            .h(px(VOLUME))
            .px(px(INSET_ROW))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .child(mute)
            .child(slider)
            .child(
                div()
                    .flex_none()
                    .w(px(VALUE_BOX))
                    .flex()
                    .justify_end()
                    .text_color(ink.strong)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{percent:.0}")),
            )
            .into_any_element()
    }
}

/// The rail, the fill and the thumb of a slider, laid in its track (the thumb's half width in from
/// each end). `fill` is the colour of the filled part; without `thumb` (a value not read yet) the
/// rail is empty and there is nothing to hold.
fn slider_inner(
    ink: &Ink,
    fraction: f32,
    focused: bool,
    fill: gpui::Rgba,
    thumb: bool,
) -> gpui::Div {
    let thumb_border = if focused {
        crate::dock_theme::color(crate::popup_theme::current().primary_attention)
    } else {
        ink.thumb_border
    };
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(THUMB / 2.))
        .right(px(THUMB / 2.))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(8.))
                .h(px(4.))
                .rounded_full()
                .border_1()
                .border_color(ink.track)
                .bg(ink.raised),
        )
        .when(thumb, |inner| {
            inner
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(8.))
                        .h(px(4.))
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(fill),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(fraction))
                        .ml(px(-THUMB / 2.))
                        .top(px(3.))
                        .size(px(THUMB))
                        .rounded_full()
                        .border_1()
                        .border_color(thumb_border)
                        .bg(ink.strong)
                        .when(focused, |thumb| {
                            thumb.shadow(vec![gpui::BoxShadow {
                                color: gpui::Hsla::from(gpui::Rgba {
                                    a: ink.thumb_border.a * 0.45,
                                    ..ink.thumb_border
                                }),
                                offset: gpui::point(px(0.), px(0.)),
                                blur_radius: px(0.),
                                spread_radius: px(3.),
                            }])
                        }),
                )
        })
}

/// Percent a key of the Brightness Flyout moves a slider by: the Module's `step`, 5 by default.
fn brightness_step(options: &Value) -> f32 {
    options
        .get("step")
        .and_then(Value::as_i64)
        .map_or(5., |step| step.clamp(1, 20) as f32)
}

/// Where a key takes a Brightness slider that is at `now`: the arrows by `step`, the page keys by
/// 10, Home and End to the ends. `None` for any other key (the vertical ones move the focus).
fn brightness_key(key: &str, now: f32, step: f32) -> Option<f32> {
    match key {
        "left" => Some(now - step),
        "right" => Some(now + step),
        "pagedown" => Some(now - 10.),
        "pageup" => Some(now + 10.),
        "home" => Some(0.),
        "end" => Some(100.),
        _ => None,
    }
}

/// The percent of a slider whose track is `track` for a pointer at `x`: the thumb's centre follows it.
fn percent_in(track: Bounds<Pixels>, x: Pixels) -> f32 {
    let usable = (f32::from(track.size.width) - THUMB).max(1.);
    (f32::from(x) - f32::from(track.origin.x) - THUMB / 2.) / usable * 100.
}

/// While the thumb is held, the pointer drives it even outside the track, and the release sends
/// the last value (as the Settings slider).
fn drag_watch(flyout: gpui::WeakEntity<ModuleFlyout>, dragging: bool) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            if !dragging {
                return;
            }
            let moved = flyout.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = moved.update(cx, |flyout, cx| {
                    if !flyout.dragging {
                        return;
                    }
                    if event.pressed_button != Some(MouseButton::Left) {
                        flyout.dragging = false;
                        cx.notify();
                        return;
                    }
                    flyout.drag_to(event.position.x, false, cx);
                });
            });
            let released = flyout.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                let _ = released.update(cx, |flyout, cx| {
                    if flyout.dragging {
                        flyout.dragging = false;
                        flyout.drag_to(event.position.x, true, cx);
                    }
                });
            });
        },
    )
    .absolute()
    .size_0()
}

/// A 28 px fact: muted label (or an application name in text color) and its value.
/// Gap between the Wi-Fi glyph of a Connection row and its name.
const WIFI_GAP: f32 = 6.;
/// Side of that glyph.
const WIFI_SIDE: f32 = 13.;

fn fact_row(ink: &Ink, label: String, value: Figure, app: bool, scale: f32) -> gpui::Div {
    div()
        .flex_none()
        .h(px(ROW))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        // What may be long gives way: an application or volume name, else the value (an adapter
        // description, a network name) beside its short label.
        .child(
            div()
                .when(app, |label| label.min_w_0().truncate())
                .when(!app, |label| label.flex_none())
                .text_color(if app && label != "—" {
                    ink.text
                } else {
                    ink.muted
                })
                .child(SharedString::from(label)),
        )
        .child(
            div()
                .when(app, |value| value.flex_none())
                .when(!app, |value| value.min_w_0().overflow_hidden())
                .flex()
                .items_center()
                .justify_end()
                .gap(px(4.))
                .whitespace_nowrap()
                .children(value.wifi.map(|arcs| {
                    img(crate::glyphs::network(
                        crate::glyphs::NetGlyph::Wifi { arcs },
                        ink.net,
                        ink.glyph,
                        None,
                        WIFI_SIDE,
                        scale,
                    ))
                    .flex_none()
                    .size(px(WIFI_SIDE))
                    .mr(px(WIFI_GAP - 4.))
                }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(if value.bold { ink.strong } else { ink.text })
                        .when(value.bold, |figure| {
                            figure.font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(value.strong),
                )
                .when(!value.rest.is_empty(), |value_row| {
                    value_row.child(
                        div()
                            .flex_none()
                            .text_color(if value.bold { ink.text } else { ink.muted })
                            .child(value.rest),
                    )
                }),
        )
}

/// A 4 px meter in text color, `--warn` from 90 % (Disk).
fn meter(ink: &Ink, fraction: f32, warn: bool) -> gpui::Div {
    div().flex_none().h(px(METER)).px(px(10.)).child(
        div().h(px(4.)).w_full().rounded_full().bg(ink.track).child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0., 1.)))
                .rounded_full()
                .bg(if warn { ink.warn } else { ink.text }),
        ),
    )
}

/// The live input meter under the slider of the Microphone Flyout, from the rail's left edge
/// to its right one: the row's 4 px, the 28 px button, 8 px, and the thumb's half width on the left;
/// the 30 px value, 8 px and the same half width on the right. Its look is the Theme's
/// (`modules.mic.flyout.level`).
fn level_meter(fraction: f32, off: bool) -> gpui::Div {
    let meter = crate::popup_theme::current().mic_level;
    let color = crate::dock_theme::color;
    let rail = INSET_ROW + MUTE_BUTTON + ROW_GAP + THUMB / 2.;
    let value = INSET_ROW + VALUE_BOX + ROW_GAP + THUMB / 2.;
    div()
        .flex_none()
        .h(px(METER))
        .pl(px(rail))
        .pr(px(value))
        .child(
            div()
                .h(px(meter.height))
                .w_full()
                .rounded(px(meter.radius))
                .overflow_hidden()
                .bg(color(meter.track))
                .child(
                    div()
                        .h_full()
                        .w(relative(if off { 0. } else { fraction.clamp(0., 1.) }))
                        .rounded(px(meter.radius))
                        .bg(color(meter.fill)),
                ),
        )
}

/// SVG colour `#rrggbb` and its separate opacity.
pub(crate) fn svg_paint(color: gpui::Rgba) -> (String, f32) {
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    (
        format!(
            "#{:02x}{:02x}{:02x}",
            channel(color.r),
            channel(color.g),
            channel(color.b)
        ),
        color.a.clamp(0., 1.),
    )
}

/// The arrow that says the action leaves gloof (`i-out` of the mockup), 12 px.
pub(crate) fn external_glyph(color: gpui::Rgba, scale: f32) -> Arc<gpui::Image> {
    let (c, a) = svg_paint(color);
    crate::glyphs::image(crate::glyphs::svg_document(
        &format!(
            r#"<path d="M5 2.5H2.5v7h7V7M7 2h3v3M10 2L5.5 6.5" fill="none" stroke="{c}" stroke-opacity="{a:.3}" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/>"#
        ),
        "0 0 12 12",
        12.,
        12.,
        scale,
    ))
}

/// The check of the selected output (`i-chk` of the mockup), 12 px.
fn check_glyph(color: gpui::Rgba, scale: f32) -> Arc<gpui::Image> {
    let (c, a) = svg_paint(color);
    crate::glyphs::image(crate::glyphs::svg_document(
        &format!(
            r#"<path d="M2.5 6.2l2.3 2.3 4.7-5" fill="none" stroke="{c}" stroke-opacity="{a:.3}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#
        ),
        "0 0 12 12",
        12.,
        12.,
        scale,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_ipc::module_detail::{AudioOutput, Connection, DiskVolume};
    use loof_ipc::net::Link;

    #[test]
    fn only_click_tool_keeps_the_direct_tool() {
        let surface = json!({
            "start": [{ "type": "cpu", "options": { "click": "tool" } }],
            "end": [
                { "type": "ram", "options": {} },
                { "type": "vol", "options": { "click": "flyout" } },
                { "type": "label", "options": { "click": "tool" } },
                { "type": "disk", "options": { "click": "tool" } }
            ]
        });
        let direct = direct_tools(&surface);
        assert_eq!(
            direct,
            HashSet::from(["bar-0-0".to_owned(), "bar-2-3".to_owned()])
        );
        assert!(direct_tools(&json!({})).is_empty());
        for topic in ["cpu", "ram", "net", "disk", "vol"] {
            assert!(module_of(topic).is_some());
        }
        assert_eq!(module_of("bat"), None);
    }

    #[test]
    fn the_history_keeps_ninety_seconds_and_one_sample_before() {
        let start = Instant::now();
        let mut history = History::default();
        for second in 0..=120 {
            history.record(
                "cpu",
                &json!({ "pct": second }),
                start + Duration::from_secs(second),
            );
        }
        history.record("bat", &json!({ "pct": 3 }), start);
        history.record("net", &json!({ "down": 100, "up": 28 }), start);
        let cpu = history.samples("cpu");
        // 30 s through 120 s, plus the one at 29 s that starts the curve on the left edge.
        assert_eq!(cpu.first().map(|(_, value)| *value), Some(29.));
        assert_eq!(cpu.len(), 92);
        assert_eq!(history.samples("net"), vec![(start, 128.)]);
        assert!(history.samples("bat").is_empty());
        // A payload without a value records nothing.
        history.record("ram", &json!({}), start);
        assert!(history.samples("ram").is_empty());
    }

    #[test]
    fn the_curve_runs_by_age_to_the_right_edge_and_holds_the_last_value() {
        let now = Instant::now();
        let samples = [
            (now - Duration::from_secs(90), 0.),
            (now - Duration::from_secs(45), 100.),
        ];
        let points = spark_points(&samples, now, 100., 280., 40.);
        assert_eq!(points, vec![(0., 39.), (140., 1.), (280., 1.)]);
        // Older than the window: pinned to the left edge.
        let old = spark_points(
            &[(now - Duration::from_secs(200), 50.)],
            now,
            100.,
            280.,
            40.,
        );
        assert_eq!(old, vec![(0., 20.), (280., 20.)]);
        assert!(spark_points(&[], now, 100., 280., 40.).is_empty());
    }

    /// The curve must draw a line whatever the history holds.
    #[test]
    fn the_curve_always_has_a_line_once_a_sample_exists() {
        let now = Instant::now();
        // A single sample taken right now: a short stub on the right edge, not a lone dot.
        let single = spark_points(&[(now, 50.)], now, 100., 280., 40.);
        assert_eq!(single, vec![(278., 20.), (280., 20.)]);
        // The same sample taken a moment ago (under a pixel from the edge): still a visible run.
        let seconds_ago = spark_points(
            &[(now - Duration::from_millis(300), 50.)],
            now,
            100.,
            280.,
            40.,
        );
        assert_eq!(seconds_ago, vec![(278., 20.), (280., 20.)]);
        let cells = spark_cells(&seconds_ago, 1., 280., 40.);
        assert!(cells.line.iter().map(|cell| cell.width).sum::<f32>() >= 2.);
        // A sample a little in the future (recorded after `now` was read) stays on the edge.
        let ahead = spark_points(
            &[(now + Duration::from_millis(5), 50.)],
            now,
            100.,
            280.,
            40.,
        );
        assert_eq!(ahead, vec![(278., 20.), (280., 20.)]);
        // Flat values: a horizontal line inside the box, never a zero-height range.
        let flat: Vec<_> = (0..60)
            .map(|second| (now - Duration::from_millis(1500 * second), 0.))
            .collect();
        let mut flat = flat;
        flat.reverse();
        let points = spark_points(&flat, now, ceiling(DetailModule::Net, &flat), 280., 40.);
        assert!(points.len() >= 2);
        assert!(points.iter().all(|&(_, y)| y == 39.));
        assert!(points.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        // A zero ceiling (never produced, but guarded) keeps the line on the floor.
        assert!(
            spark_points(&flat, now, 0., 280., 40.)
                .iter()
                .all(|&(x, y)| y == 39. && (0. ..=280.).contains(&x))
        );
        // A box without width gives nothing to fill and no panic.
        let none = spark_points(&[(now, 50.)], now, 100., 0., 40.);
        assert_eq!(spark_cells(&none, 1., 0., 40.), Rects::default());
    }

    /// The rectangles whose coverage adds up in one column of `cells`.
    fn covered(cells: &[Rect], column: f32) -> f32 {
        cells
            .iter()
            .filter(|cell| cell.x <= column && column < cell.x + cell.width)
            .map(|cell| cell.height * cell.coverage)
            .sum()
    }

    /// The curve is rectangles, one physical pixel wide, whose coverage is the stroke.
    #[test]
    fn the_curve_is_rectangles_that_cover_the_stroke_and_the_area() {
        for scale in [1., 1.25, 1.5, 2.] {
            let points = [(0., 20.3), (140., 20.3), (280., 20.3)];
            let cells = spark_cells(&points, scale, 280., 40.);
            let columns = (280. * scale).round();
            // A flat stretch is one rectangle per row, not one per column.
            assert!(cells.line.len() <= 3, "{:?}", cells.line);
            assert!(cells.area.len() <= 2, "{:?}", cells.area);
            for column in [0., 1., columns / 2., columns - 1.] {
                // Every column carries the stroke (1.5 logical px), whatever the scale.
                let stroke = covered(&cells.line, column);
                assert!((stroke - 1.5 * scale).abs() < 1e-3, "{scale}: {stroke}");
                // The area runs from the line's middle to the bottom of the box.
                let area = covered(&cells.area, column);
                let expected = (40. * scale).round() - 20.3 * scale;
                assert!(
                    (area - expected).abs() < 1e-2,
                    "{scale}: {area} vs {expected}"
                );
            }
            // Nothing leaves the box.
            for cell in cells.area.iter().chain(&cells.line) {
                assert!(cell.x >= 0. && cell.x + cell.width <= columns);
                assert!(cell.y >= 0. && cell.y + cell.height <= (40. * scale).round());
                assert!(cell.coverage > 0. && cell.coverage <= 1.);
            }
        }
    }

    #[test]
    fn a_spike_and_a_slope_leave_no_gap_in_the_line() {
        // A spike inside one column: the line spans all of it.
        let spike = [(0., 30.), (49.9, 30.), (50., 4.), (50.1, 30.), (100., 30.)];
        let cells = spark_cells(&spike, 1., 100., 40.);
        assert!(
            covered(&cells.line, 50.) >= 26.,
            "{}",
            covered(&cells.line, 50.)
        );
        // A steep slope: neighbouring columns overlap or touch, from the top to the bottom.
        let slope = [(0., 38.), (40., 2.), (80., 2.)];
        let cells = spark_cells(&slope, 1., 80., 40.);
        let spans: Vec<(f32, f32)> = (0..40)
            .map(|column| {
                let rows: Vec<&Rect> = cells
                    .line
                    .iter()
                    .filter(|cell| cell.x <= column as f32 && (column as f32) < cell.x + cell.width)
                    .collect();
                let top = rows.iter().map(|cell| cell.y).fold(f32::MAX, f32::min);
                let bottom = rows
                    .iter()
                    .map(|cell| cell.y + cell.height)
                    .fold(0., f32::max);
                (top, bottom)
            })
            .collect();
        for pair in spans.windows(2) {
            assert!(
                pair[1].1 >= pair[0].0 - 1. && pair[0].1 >= pair[1].0 - 1.,
                "gap between {:?} and {:?}",
                pair[0],
                pair[1]
            );
        }
        // Nothing before the first point nor after the last.
        let late = spark_cells(&[(40., 10.), (80., 10.)], 1., 100., 40.);
        assert!(late.line.iter().all(|cell| cell.x >= 39.));
        assert!(late.line.iter().all(|cell| cell.x + cell.width <= 81.));
        assert_eq!(spark_cells(&[(5., 5.)], 1., 100., 40.), Rects::default());
        assert_eq!(spark_cells(&spike, 1., 100., 0.), Rects::default());
    }

    /// The history belongs to the Bar, so closing and reopening a Flyout keeps it.
    #[test]
    fn the_history_is_bounded_and_survives_reading() {
        let start = Instant::now();
        let mut history = History::default();
        for tick in 0..1000u64 {
            history.record(
                "net",
                &json!({ "down": tick, "up": 0 }),
                start + Duration::from_millis(10 * tick),
            );
        }
        assert_eq!(history.samples("net").len(), HISTORY_LIMIT);
        assert_eq!(history.samples("net"), history.samples("net"));
        assert_eq!(
            history.samples("net").last().map(|(_, value)| *value),
            Some(999.)
        );
    }

    #[test]
    fn the_net_ceiling_follows_the_peak_with_a_floor() {
        let now = Instant::now();
        assert_eq!(ceiling(DetailModule::Cpu, &[(now, 3.)]), 100.);
        assert_eq!(ceiling(DetailModule::Net, &[(now, 10.)]), 65_536.);
        assert_eq!(ceiling(DetailModule::Net, &[(now, 1_000_000.)]), 1_150_000.);
    }

    #[test]
    fn sizes_read_like_the_mockup() {
        const GB: u64 = 1024 * 1024 * 1024;
        assert_eq!(
            pair(64 * GB / 10, 157 * GB / 10),
            ("6.4".into(), "of 15.7 GB".into())
        );
        assert_eq!(pair(312 * GB, 476 * GB), ("312".into(), "of 476 GB".into()));
        assert_eq!(
            pair(1720 * GB, 1863 * GB),
            ("1.68".into(), "of 1.82 TB".into())
        );
        assert_eq!(pair(0, 0), ("0.00".into(), "of 0.00 KB".into()));
        assert_eq!(size(310 * 1024 * 1024), "310 MB");
        assert_eq!(size(19 * GB / 10), "1.9 GB");
        assert_eq!(size(12 * GB), "12 GB");
        assert_eq!(share(8.06), "8.1%");
        assert_eq!(share(-3.), "0.0%");
        assert_eq!(rate_parts(2_516_582), ("2.4".into(), "MB/s".into()));
        assert_eq!(rate_parts(180 * 1024), ("180".into(), "KB/s".into()));
    }

    fn parts(module: DetailModule) -> Parts {
        let (commands, _) = std::sync::mpsc::channel();
        Parts {
            module,
            owner: "test".into(),
            anchor: crate::popup::Anchor {
                span: (px(0.), px(10.)),
                edge: px(0.),
                side: crate::args::Edge::Top,
                screen: Bounds::default(),
                work: Bounds::default(),
            },
            source: crate::module_flyout::Source::Bar(gpui::WeakEntity::new_invalid()),
            commands,
            resource_monitor: false,
            icons: Default::default(),
            warn: Rgba::new(1., 0.7, 0.3, 1.),
            options: Value::Null,
        }
    }

    fn feed(value: Value) -> Feed {
        Feed {
            value: Some(value),
            samples: Vec::new(),
            net_warned: true,
        }
    }

    fn content(module: DetailModule, detail: Option<Detail>, feed: &Feed) -> Content {
        Content::of(&parts(module), detail.as_ref(), feed, &State::default())
    }

    #[test]
    fn the_cpu_flyout_reserves_its_three_rows_until_the_first_share() {
        let loading = content(DetailModule::Cpu, None, &feed(json!({ "pct": 23 })));
        let ready = content(
            DetailModule::Cpu,
            Some(Detail::Cpu(ProcessorDetail {
                ready: true,
                top: vec![AppUsage {
                    name: "Microsoft Edge".into(),
                    value: 8.1,
                }],
            })),
            &feed(json!({ "pct": 23 })),
        );
        assert_eq!(loading.height(), ready.height(), "no height jumps");
        assert_eq!(
            loading.lines[0],
            header("CPU", Some("23%".into())),
            "the header carries the exact figure"
        );
        assert!(loading.lines.contains(&Line::Spark));
        let dashes = loading
            .lines
            .iter()
            .filter(|line| matches!(line, Line::Fact { label, .. } if label == "—"))
            .count();
        assert_eq!(dashes, TOP);
        assert!(ready.lines.contains(&Line::Fact {
            label: "Microsoft Edge".into(),
            value: Figure::plain("8.1%"),
            app: true,
        }));
        assert_eq!(
            loading.lines.last(),
            Some(&Line::Action {
                label: "Open Task Manager",
                method: method::TASK_MANAGER,
                params: json!({ "manager": "task_manager" }),
            })
        );
        assert_eq!(loading.targets(), vec![Target::Action]);
    }

    #[test]
    fn the_memory_flyout_says_used_of_total_with_its_bar_and_committed() {
        const GB: u64 = 1024 * 1024 * 1024;
        let memory = content(
            DetailModule::Ram,
            Some(Detail::Ram(MemoryDetail {
                used: 64 * GB / 10,
                total: 157 * GB / 10,
                committed: 98 * GB / 10,
                commit_limit: 181 * GB / 10,
                top: Vec::new(),
            })),
            &feed(json!({ "pct": 41 })),
        );
        assert_eq!(
            memory.lines[0],
            header("Memory", Some("6.4 of 15.7 GB".into()))
        );
        assert!(
            matches!(memory.lines[1], Line::Meter { fraction, .. } if (fraction - 0.4076).abs() < 0.001)
        );
        assert_eq!(
            memory.lines[2],
            Line::Fact {
                label: "Committed".into(),
                value: Figure::split(("9.8".into(), "of 18.1 GB".into())),
                app: false,
            }
        );
        // Before the details: the chip's percentage fills the bar.
        let early = content(DetailModule::Ram, None, &feed(json!({ "pct": 41 })));
        assert!(
            matches!(early.lines[1], Line::Meter { fraction, .. } if (fraction - 0.41).abs() < 0.001)
        );
        assert_eq!(early.height(), memory.height());
    }

    fn network() -> Detail {
        Detail::Net(NetworkDetail {
            connection: Some(Connection {
                kind: Link::Wifi,
                alias: "Wi-Fi".into(),
                description: "Intel(R) Wi-Fi 6 AX201".into(),
                ipv4: Some("192.168.1.24".into()),
            }),
        })
    }

    #[test]
    fn the_net_flyout_shows_rates_connection_and_a_copyable_ipv4() {
        let online = feed(json!({
            "down": 2_516_582, "up": 184_320, "pct": 3, "online": true,
            "link": "wifi", "access": "internet", "name": "Home-5G"
        }));
        let lines = content(DetailModule::Net, Some(network()), &online).lines;
        assert_eq!(
            lines[0],
            Line::Header {
                title: "Network",
                value: Some("Connected".into()),
                muted: true,
                warn: false,
            }
        );
        assert!(lines.contains(&Line::Fact {
            label: "Download".into(),
            value: Figure::rate(2_516_582),
            app: false,
        }));
        assert!(lines.contains(&Line::Fact {
            label: "Wi-Fi".into(),
            value: Figure::plain("Home-5G").with_wifi(3),
            app: false,
        }));
        assert!(lines.contains(&Line::Ipv4("192.168.1.24".into())));
        // An older core: no name, the adapter's description beside its kind.
        let older = feed(json!({ "down": 0, "up": 0, "pct": 0, "online": true }));
        let lines = content(DetailModule::Net, Some(network()), &older).lines;
        assert!(lines.contains(&Line::Fact {
            label: "Wi-Fi".into(),
            value: Figure::plain("Intel(R) Wi-Fi 6 AX201").with_wifi(3),
            app: false,
        }));
        assert_eq!(
            content(DetailModule::Net, Some(network()), &older).targets(),
            vec![Target::Ipv4, Target::Action]
        );
    }

    #[test]
    fn the_net_flyout_offline_says_so_and_leads_to_the_networks() {
        let offline = feed(json!({ "online": false, "link": "none", "access": "none" }));
        let lines = content(DetailModule::Net, Some(network()), &offline).lines;
        assert_eq!(lines[1], Line::Message("No network connection."));
        assert!(matches!(
            lines.last(),
            Some(Line::Action { method, .. }) if *method == method::AVAILABLE_NETWORKS
        ));
        let local = feed(json!({ "online": true, "link": "wifi", "access": "local" }));
        let lines = content(DetailModule::Net, Some(network()), &local).lines;
        assert!(matches!(
            &lines[0],
            Line::Header { value: Some(value), warn: true, .. } if value == "No internet"
        ));
        // During the delay of the Bar's dot the words are the same and stay neutral.
        let waiting = Feed {
            net_warned: false,
            ..feed(json!({ "online": true, "link": "wifi", "access": "local" }))
        };
        let lines = content(DetailModule::Net, Some(network()), &waiting).lines;
        assert!(matches!(
            &lines[0],
            Line::Header { value: Some(value), warn: false, muted: true, .. }
                if value == "No internet"
        ));
        let airplane =
            feed(json!({ "online": false, "link": "none", "access": "none", "airplane": true }));
        let lines = content(DetailModule::Net, Some(network()), &airplane).lines;
        assert_eq!(lines[1], Line::Message("Wireless connections are off."));
    }

    #[test]
    fn the_disk_flyout_lists_every_volume_and_warns_from_ninety_percent() {
        let volume = |root: &str, label: &str, total: u64, free: u64, readable: bool| DiskVolume {
            root: root.into(),
            label: label.into(),
            total,
            free,
            readable,
        };
        let detail = Detail::Disk(DiskDetail {
            volumes: vec![
                volume("C:\\", "Windows", 100, 34, true),
                volume("D:\\", "Data", 100, 8, true),
                volume("E:\\", "Local Disk", 0, 0, false),
            ],
        });
        let disk = content(DetailModule::Disk, Some(detail), &Feed::default());
        assert_eq!(disk.lines[0], header("Disk", None));
        let warns: Vec<bool> = disk
            .lines
            .iter()
            .filter_map(|line| match line {
                Line::Drive { warn, .. } => Some(*warn),
                _ => None,
            })
            .collect();
        assert_eq!(warns, [false, true, false]);
        // The unreadable volume keeps its row, without a bar, and cannot be opened.
        assert_eq!(
            disk.targets(),
            vec![Target::Drive(0), Target::Drive(1), Target::Action]
        );
        assert!(disk.lines.contains(&Line::Drive {
            index: 2,
            title: "Local Disk (E:)".into(),
            value: None,
            fraction: None,
            warn: false,
        }));
        let none = content(DetailModule::Disk, None, &Feed::default());
        assert_eq!(none.lines[1], Line::Message("Drives unavailable."));
    }

    fn audio(switchable: bool, count: usize) -> Detail {
        Detail::Vol(AudioDetail {
            outputs: (0..count)
                .map(|index| AudioOutput {
                    id: format!("id-{index}"),
                    name: format!("Output {index}"),
                    default: index == 0,
                })
                .collect(),
            switchable,
        })
    }

    #[test]
    fn the_volume_flyout_switches_outputs_or_falls_back_to_sound_settings() {
        let vol = feed(json!({ "pct": 40, "muted": false }));
        let switchable = content(DetailModule::Vol, Some(audio(true, 3)), &vol);
        assert_eq!(
            switchable.targets(),
            vec![
                Target::Mute,
                Target::Slider,
                Target::Output(0),
                Target::Output(1),
                Target::Output(2),
                Target::Action
            ]
        );
        assert!(matches!(
            switchable.lines.last(),
            Some(Line::Action {
                label: "Volume mixer",
                ..
            })
        ));
        let read_only = content(DetailModule::Vol, Some(audio(false, 3)), &vol);
        assert_eq!(
            read_only.targets(),
            vec![Target::Mute, Target::Slider, Target::Action]
        );
        assert!(matches!(
            read_only.lines.last(),
            Some(Line::Action {
                label: "Sound settings",
                ..
            })
        ));
        // A single output: no list, the mixer stays the action.
        let single = content(DetailModule::Vol, Some(audio(false, 1)), &vol);
        assert!(!single.lines.contains(&Line::Caption("Output")));
        assert!(matches!(
            single.lines.last(),
            Some(Line::Action {
                label: "Volume mixer",
                ..
            })
        ));
        let none = content(DetailModule::Vol, None, &vol);
        assert_eq!(none.lines[1], Line::Message("No output device."));
        assert!(matches!(
            none.lines.last(),
            Some(Line::Action {
                label: "Sound settings",
                ..
            })
        ));
    }

    #[test]
    fn the_view_shows_its_own_volume_until_the_topic_agrees() {
        let vol = feed(json!({ "pct": 40, "muted": false }));
        let mut state = State::default();
        assert_eq!(volume_shown(&vol, &state), (40., false));
        state.volume = Some((70., Instant::now()));
        state.muted = Some((true, Instant::now()));
        assert_eq!(volume_shown(&vol, &state), (70., true));
        let agreed = feed(json!({ "pct": 70, "muted": true }));
        assert_eq!(volume_shown(&agreed, &state), (70., true));
        state.volume = Some((10., Instant::now() - Duration::from_secs(2)));
        assert_eq!(
            volume_shown(&vol, &state).0,
            40.,
            "a stale drag yields to the topic"
        );
    }

    #[test]
    fn the_brightness_flyout_has_one_slider_per_screen_and_each_is_reachable() {
        let feed = feed(json!({ "displays": [
            { "device": "A", "primary": true, "name": "Built-in display",
              "internal": true, "adjustable": true, "percent": 70 },
            { "device": "B", "name": "LG HDR 4K", "adjustable": true, "percent": 45 },
            { "device": "C", "name": "Not yet", "adjustable": true },
            { "device": "D", "name": "Old TV" }
        ] }));
        let mut parts = parts(DetailModule::Brightness);
        parts.options = json!({ "screen": "primary" });
        let content = Content::of(&parts, None, &feed, &State::default());
        // The sliders with a value can be held and reached by the keyboard, the one still being
        // read cannot; the action closes the list.
        assert_eq!(
            content.targets(),
            vec![Target::Brightness(0), Target::Brightness(1), Target::Action]
        );
        assert!(matches!(
            content.lines.last(),
            Some(Line::Action {
                label: "Night light settings",
                ..
            })
        ));
        // A name above each slider adds a caption's height to its line.
        let named = Line::Brightness {
            index: 0,
            device: "A".into(),
            name: Some("A".into()),
            percent: Some(1.),
        };
        let alone = Line::Brightness {
            index: 0,
            device: "A".into(),
            name: None,
            percent: Some(1.),
        };
        assert_eq!(named.height(), alone.height() + CAPTION);
        assert_eq!(alone.height(), VOLUME);
        assert_eq!(Line::Notice("x".into()).height(), MESSAGE);
    }

    #[test]
    fn the_keys_move_a_brightness_slider_by_the_step_or_to_its_ends() {
        assert_eq!(brightness_key("left", 50., 5.), Some(45.));
        assert_eq!(brightness_key("right", 50., 5.), Some(55.));
        assert_eq!(brightness_key("pageup", 50., 5.), Some(60.));
        assert_eq!(brightness_key("pagedown", 50., 5.), Some(40.));
        assert_eq!(brightness_key("home", 50., 5.), Some(0.));
        assert_eq!(brightness_key("end", 50., 5.), Some(100.));
        // The vertical keys move the focus.
        assert_eq!(brightness_key("down", 50., 5.), None);
        assert_eq!(brightness_step(&json!({ "step": 10 })), 10.);
        assert_eq!(brightness_step(&json!({ "step": 99 })), 20.);
        assert_eq!(brightness_step(&Value::Null), 5.);
    }

    #[test]
    fn a_slider_follows_the_pointer_over_its_track() {
        let track = Bounds::new(
            gpui::point(px(100.), px(0.)),
            gpui::size(px(THUMB + 200.), px(20.)),
        );
        assert_eq!(percent_in(track, px(100. + THUMB / 2.)), 0.);
        assert_eq!(percent_in(track, px(100. + THUMB / 2. + 100.)), 50.);
        assert_eq!(percent_in(track, px(100. + THUMB / 2. + 200.)), 100.);
        // Outside the track the pointer still drives it; the caller clamps.
        assert!(percent_in(track, px(0.)) < 0.);
    }
}

/// The curve must produce pixels in a real GPUI window, read back in-process.
///
/// The Flyout is the real `ModuleFlyout`, fed by a real `Bar` and drawn in a transparent popup
/// window under the `Stage`'s transform and opacity; the window sits outside every screen and the
/// capture reads its own swap chain (`loof_gpui_kit::capture`), never the screen. It opens a window
/// for about two seconds, so it is ignored by default: `cargo test curve -- --ignored`.
#[cfg(test)]
pub(crate) mod capture {
    use super::*;
    use gpui::{Application, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
        SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    /// What a popup window shows around its content: the `Stage` of `popup.rs`, without its entry.
    pub(crate) struct Hosted(pub(crate) gpui::AnyView);

    impl Render for Hosted {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            crate::popup_theme::draw_on(crate::popup_theme::Kind::Flyout);
            div()
                .size_full()
                .opacity(1.)
                .child(crate::dock::Transformed::around(
                    self.0.clone(),
                    1.,
                    (0.5, 0.5),
                    (0., 0.),
                ))
        }
    }

    /// Puts the hidden window left of the whole virtual desktop, shown without activation.
    pub(crate) fn park(window: &Window, size: (f32, f32)) {
        let Some(hwnd) = crate::native::hwnd_of(window) else {
            return;
        };
        let scale = window.scale_factor();
        let (width, height) = (
            (size.0 * scale).round() as i32,
            (size.1 * scale).round() as i32,
        );
        // SAFETY: the window of this process, on its own thread: styles and position only.
        unsafe {
            let hwnd = HWND(hwnd as *mut _);
            // The shell's popups have no frame (its window procedure removes it); this window
            // keeps the system's, which the outer size makes up for.
            let (mut outer, mut client) = (RECT::default(), RECT::default());
            let _ = GetWindowRect(hwnd, &mut outer);
            let _ = GetClientRect(hwnd, &mut client);
            let (width, height) = (
                width + (outer.right - outer.left) - (client.right - client.left),
                height + (outer.bottom - outer.top) - (client.bottom - client.top),
            );
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let style = (style & !(WS_EX_APPWINDOW.0 as isize))
                | WS_EX_TOOLWINDOW.0 as isize
                | WS_EX_NOACTIVATE.0 as isize;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
            let _ = SetWindowPos(
                hwnd,
                None,
                GetSystemMetrics(SM_XVIRTUALSCREEN) - width - 4_000,
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            );
        }
    }

    /// The RGB pixels of a PNG written by the capture.
    fn decode(path: &std::path::Path) -> (usize, usize, Vec<u8>) {
        let mut reader = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(path).expect("capture file"),
        ))
        .read_info()
        .expect("png header");
        let mut buffer = vec![0; reader.output_buffer_size().expect("png size")];
        let info = reader.next_frame(&mut buffer).expect("png frame");
        assert_eq!(info.color_type, png::ColorType::Rgb);
        (info.width as usize, info.height as usize, buffer)
    }

    /// A captured Flyout: its pixels, and the height of the lines above its curve.
    struct Shot {
        width: usize,
        rgb: Vec<u8>,
        above: f32,
    }

    /// Captures a Flyout of `module` fed with `values` (oldest first, 1.5 s apart, the last one
    /// 0.3 s ago).
    fn flyout_image(module: DetailModule, values: Vec<f64>) -> Shot {
        let out = std::env::temp_dir().join(format!("loof-curve-318-{}.png", module.slug()));
        let _ = std::fs::remove_file(&out);
        let target = out.clone();
        let above = Rc::new(Cell::new(0.));
        let measured = above.clone();
        Application::new().run(move |cx| {
            let above = measured;
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let (commands, _core) = std::sync::mpsc::channel();
            let bar = cx.new(|_| {
                crate::bar::Bar::new(
                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                    std::path::PathBuf::new(),
                    commands.clone(),
                    false,
                )
            });
            let now = Instant::now();
            let count = values.len() as u64;
            bar.update(cx, |bar, _| {
                for (index, value) in values.iter().enumerate() {
                    let payload = match module {
                        DetailModule::Net => json!({ "down": value, "up": 0, "online": true }),
                        _ => json!({ "pct": value }),
                    };
                    let age = 300 + 1500 * (count - 1 - index as u64);
                    bar.feed_at(module.slug(), payload, now - Duration::from_millis(age));
                }
            });
            let parts = Parts {
                module,
                owner: "test".into(),
                anchor: crate::popup::Anchor {
                    span: (px(0.), px(24.)),
                    edge: px(0.),
                    side: crate::args::Edge::Top,
                    screen: Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(1920.), px(1080.)),
                    ),
                    work: Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(1920.), px(1080.)),
                    ),
                },
                source: crate::module_flyout::Source::Bar(bar.downgrade()),
                commands,
                resource_monitor: false,
                icons: Default::default(),
                warn: Rgba::new(0.9, 0.4, 0.4, 1.),
                options: Value::Null,
            };
            // The Bar belongs to its surface in the shell; here the test keeps it alive.
            std::mem::forget(bar);
            let feed = Feed::read(&parts, cx);
            assert_eq!(
                feed.samples.len(),
                values.len(),
                "the Bar holds the history"
            );
            let content = Content::of(&parts, None, &feed, &State::default());
            let height = content.height();
            above.set(
                content
                    .lines
                    .iter()
                    .take_while(|line| **line != Line::Spark)
                    .map(Line::height)
                    .sum(),
            );
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Transparent,
                        ..Default::default()
                    },
                    |_, cx| {
                        let flyout = cx.new(|cx| ModuleFlyout::new(1, parts, None, height, cx));
                        cx.new(|_| Hosted(flyout.into()))
                    },
                )
                .expect("window");
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    let _ = handle.update(cx, |_, window, _| park(window, (WIDTH, height)));
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
                let result = loof_gpui_kit::capture::capture_to(handle, cx, &target).await;
                if let Err(error) = &result {
                    eprintln!("[capture] {error}");
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(out.exists(), "the capture wrote no image");
        let (width, _, rgb) = decode(&out);
        Shot {
            width,
            rgb,
            above: above.get(),
        }
    }

    /// Columns of the curve's box (physical pixels) where a pixel differs from the box's own top
    /// row by more than `margin`, and the box's width.
    fn lit_columns(shot: &Shot, margin: i32) -> (usize, usize) {
        let (width, rgb) = (&shot.width, &shot.rgb);
        let scale = *width as f32 / WIDTH;
        let [top_border, _, _, left_border] = crate::popup_theme::current().flyout.border_width;
        let left = ((left_border.max(0.) + INSET + 10.) * scale).round() as usize;
        let top = ((top_border.max(0.) + INSET + shot.above + 2.) * scale).round() as usize;
        let (box_width, box_height) = ((WIDTH - 2. * INSET - 20.) * scale, SPARK_HEIGHT * scale);
        let at = |x: usize, y: usize| {
            let index = (y * width + x) * 3;
            [rgb[index], rgb[index + 1], rgb[index + 2]]
        };
        let mut lit = 0;
        let columns = box_width.round() as usize;
        for x in left..left + columns {
            let background = at(x, top);
            let differs = (top..top + box_height.round() as usize).any(|y| {
                let pixel = at(x, y);
                (0..3).any(|channel| {
                    (i32::from(pixel[channel]) - i32::from(background[channel])).abs() > margin
                })
            });
            lit += usize::from(differs);
        }
        (lit, columns)
    }

    /// The CPU Flyout under a shipped Theme of `crate::theme_captures`, written to
    /// `target/captures-theme/<theme>/flyout-cpu.png`. GPUI runs one application per process: one
    /// Theme per run, `LOOF_THEME_CAPTURE_ONLY=<id>`.
    #[test]
    #[ignore = "opens a GPUI window outside every screen and reads its own swap chain"]
    fn theme_captures_of_the_cpu_flyout() {
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        for (theme, values) in themes {
            crate::popup_theme::set_style(&crate::theme_captures::style(
                loof_style::popup::tokens(),
                &values,
            ));
            let values = (0..=60)
                .map(|i| 20. + 15. * (f64::from(i) / 5.).sin())
                .collect();
            flyout_image(DetailModule::Cpu, values);
            let shot = std::env::temp_dir().join("loof-curve-318-cpu.png");
            let target = crate::theme_captures::out_dir(theme).join("flyout-cpu.png");
            std::fs::copy(&shot, &target).expect("the capture");
            eprintln!("[capture] {}", target.display());
        }
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen and reads its own swap chain"]
    fn the_curve_paints_pixels_in_the_cpu_flyout() {
        // A wavy CPU history (5 to 35 %): the curve stays in the lower part of its box, the top
        // row of the box is the plain frame.
        let values = (0..=60)
            .map(|i| 20. + 15. * (f64::from(i) / 5.).sin())
            .collect();
        let image = flyout_image(DetailModule::Cpu, values);
        let (lit, columns) = lit_columns(&image, 60);
        assert!(
            lit * 100 >= columns * 98,
            "the line is drawn in {lit} of {columns} columns"
        );
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen and reads its own swap chain"]
    fn the_curve_paints_pixels_in_the_net_flyout() {
        // Rates from idle to a burst, with the ceiling following the peak.
        let values = (0..=60)
            .map(|i| {
                if i % 17 == 0 {
                    3.0e6
                } else {
                    40_000. + f64::from(i) * 1_000.
                }
            })
            .collect();
        let image = flyout_image(DetailModule::Net, values);
        let (lit, columns) = lit_columns(&image, 60);
        assert!(
            lit * 100 >= columns * 98,
            "the line is drawn in {lit} of {columns} columns"
        );
    }

    /// CPU, RAM and NET chips with `value_display = "graph"` draw their curve in the Bar.
    /// The capture is kept at `%TEMP%\loof-graph-chips-376.png` for a look.
    #[test]
    #[ignore = "opens a GPUI window outside every screen and reads its own swap chain"]
    fn the_graph_chips_paint_their_curve() {
        const SIZE: (f32, f32) = (420., 36.);
        let out = std::env::temp_dir().join("loof-graph-chips-376.png");
        let _ = std::fs::remove_file(&out);
        let target = out.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let (commands, _core) = std::sync::mpsc::channel();
            let bar = cx.new(|_| {
                crate::bar::Bar::new(
                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                    std::path::PathBuf::new(),
                    commands,
                    false,
                )
            });
            let now = Instant::now();
            bar.update(cx, |bar, cx| {
                let graph = json!({ "value_display": "graph" });
                bar.configure(
                    &json!({ "end": [
                        { "type": "cpu", "options": graph },
                        { "type": "ram", "options": graph },
                        { "type": "net", "options": graph },
                    ] }),
                    true,
                    cx,
                );
                for i in 0..=60u64 {
                    let wave = (i as f64 / 5.).sin();
                    let at = now - Duration::from_millis(300 + 1500 * (60 - i));
                    bar.feed_at("cpu", json!({ "pct": 30. + 25. * wave }), at);
                    bar.feed_at("ram", json!({ "pct": 55. + i as f64 / 4. }), at);
                    let down = if i % 17 == 0 { 3.0e6 } else { 40_000. };
                    bar.feed_at("net", json!({ "down": down, "up": 0, "online": true }), at);
                }
            });
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1.), px(1.)),
                        ))),
                        titlebar: None,
                        focus: false,
                        show: false,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        window_background: WindowBackgroundAppearance::Opaque,
                        ..Default::default()
                    },
                    |_, _| bar,
                )
                .expect("window");
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    let _ = handle.update(cx, |_, window, _| park(window, SIZE));
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
                let result = loof_gpui_kit::capture::capture_to(handle, cx, &target).await;
                if let Err(error) = &result {
                    eprintln!("[capture] {error}");
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(out.exists(), "the capture wrote no image");
        let (width, height, rgb) = decode(&out);
        let scale = width as f32 / SIZE.0;
        // Columns whose pixels differ from the corner: the three curves, wider than the icons.
        let corner = [rgb[0], rgb[1], rgb[2]];
        let lit = (0..width)
            .filter(|x| {
                (0..height).any(|y| {
                    let index = (y * width + x) * 3;
                    (0..3).any(|c| (i32::from(rgb[index + c]) - i32::from(corner[c])).abs() > 40)
                })
            })
            .count();
        assert!(
            lit as f32 >= 3. * 44. * scale * 0.9,
            "{lit} lit columns of {width}"
        );
    }
}

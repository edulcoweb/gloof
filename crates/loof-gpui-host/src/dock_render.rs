//! The row of the Dock as GPUI lays it out and paints it, while an icon leaves.
//!
//! The Dock's own geometry (`centers`, `content_left`) says where each icon stands; the paint
//! measures where it really did (`slot_centers`, read by the canvas each item carries). The trace
//! of the owner's screen showed the two disagreeing by half the length of the row for as long as the
//! ghost of a closed application stood in it, the model being right: the row of GPUI was at fault.
//!
//! The cause, measured there: the slot of a ghost has a negative margin, and Taffy, which measures
//! the row for its max-content size when the layout is not given a length, turned it into a
//! negative multiple of the size of the slot. The capsule collapsed to its padding and began at the
//! middle of its zone, every icon half a row to the right of where the Dock's geometry puts it, for
//! as long as the ghost stood in the row. The layout is now given the length the Dock counts.
//!
//! The real `Dock` is drawn in a transparent popup window created hidden and parked outside every
//! screen, and reads back its own layout, never the screen. That test opens a window, so it is
//! ignored by default: `cargo test the_icons_stay_where -- --ignored --nocapture`.
//!
//! The same window shows the answers of the Dock app response Effect from the input to the
//! paint, which the unit tests of `Dock` stop short of: the click on an icon, the state the core
//! publishes after it, and what the icon is painted like over time. The answers that need no click
//! on the Dock are shown too: an application that takes the focus from elsewhere, and a start the
//! core tells (the Launcher launched it, or its first window showed up). `probe` (tests only) reports
//! the transformation and the opacity each icon is painted with; the kit's presentation keeps the
//! swap chain of the window, so the pixels it holds can be read back in-process too (a bounce moves
//! the pixels of the icon, a deflate shrinks and fades them, a ripple draws purple around it).
//! `cargo test every_answer_of_the_app_response -- --ignored --nocapture`, and with the host's own
//! presentation, shell-surface styles and click-through: `cargo test the_answers_play_in_a_window
//! -- --ignored --nocapture`. The attention animations of an application that asks for attention are among the scenarios, on the four edges: each one reaches the pixels, the Dock asks for
//! its own frames and none during the rest between two beats, and with Windows animations off a
//! steady mark is drawn once and nothing again; `LOOF_DOCK_RENDER_ONLY=attention` plays them alone.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Application, Bounds, Entity, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::*;

/// The window the Dock is drawn in, logical pixels: as wide as a screen, the height of a Dock.
const WINDOW: (f32, f32) = (1_600., 160.);

/// The window of the scenarios, tall enough for a Dock on any edge.
const STAGE: (f32, f32) = (1_600., 700.);

/// How long the ghost takes to close up. Long enough for the sampling below to see it move by a
/// pixel or two at most between a frame and a reading.
const LEAVE_MS: f32 = 6_000.;

/// How long the scenarios watch an icon settle once its window appeared, in milliseconds. A launch
/// is not cut short by its window: it ends the cycle under way and plays two at least (600 ms
/// hops, 1.1 s Ripple rings, 1.2 s Orbit turns, a 300 ms Rise then 1.2 s breaths), then it settles
/// in 120 ms. The window appears about half a second after the click, so the slowest preset (the
/// Rise, 2.7 s) is at rest a bit over two seconds later.
const SETTLE_SPAN_MS: u64 = 3_200;

/// What the host does around the Dock: a surface that fills the window.
struct Host(Entity<Dock>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// Puts the hidden window left of the whole virtual desktop, shown without activation.
pub(super) fn park(window: &Window, size: (f32, f32)) {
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

/// The Dock of a bottom edge with the Effect that makes closed icons deflate away, and no glass.
fn dock() -> Dock {
    let (commands, _receiver) = std::sync::mpsc::channel();
    let mut dock = Dock::new(
        loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
        PathBuf::from("."),
        commands,
        false,
        Options::default(),
    );
    dock.theme.material = loof_style::Material::Off;
    dock.app_response = Some(dock_theme::AppResponse {
        color: loof_style::Rgba::new(0.78, 0.53, 0.83, 1.),
        duration_ms: LEAVE_MS,
        ..dock_theme::AppResponse::default()
    });
    dock
}

/// Five pinned applications that run, then six that are not pinned (and a separator between).
fn entries() -> Vec<Entry> {
    (0..11)
        .map(|n| Entry {
            contrast: Default::default(),
            key: format!("app-{n:02}"),
            label: format!("app-{n:02}"),
            icon: None,
            windows: vec![n as i64 + 1],
            focused: None,
            minimized: Vec::new(),
            pinned: n < 5,
            items: Vec::new(),
            kind: EntryKind::Application,
        })
        .collect()
}

/// One reading of the row: where the Dock's geometry puts each icon, and where the paint did.
#[derive(Clone, Debug)]
struct Reading {
    /// Which scenario and what step.
    label: String,
    ghosts: usize,
    /// `content_left + centers + shifts`: the icons the Dock shows, in the window.
    model: Vec<f32>,
    /// The centre of each slot as the last paint measured it (the icons the Dock shows).
    painted: Vec<f32>,
    content: f32,
    /// The capsule as the last paint measured it: where it begins and its length.
    capsule: Option<(f32, f32)>,
}

impl Reading {
    /// The largest distance between where an icon is and where the Dock's geometry puts it.
    fn gap(&self) -> f32 {
        self.model
            .iter()
            .zip(&self.painted)
            .map(|(model, painted)| (model - painted).abs())
            .fold(0., f32::max)
    }
}

fn read(dock: &Dock, label: &str) -> Reading {
    let now = Instant::now();
    let left = dock.content_left();
    let shown = dock.apps.len();
    Reading {
        label: label.to_owned(),
        ghosts: dock.ghosts.len(),
        model: dock
            .centers()
            .iter()
            .enumerate()
            .map(|(at, center)| left + center + dock.shifts[at].value(now))
            .collect(),
        painted: dock
            .slot_centers
            .borrow()
            .iter()
            .take(shown)
            .copied()
            .collect(),
        content: dock.content_width(),
        capsule: dock
            .capsule
            .borrow()
            .map(|bounds| (f32::from(bounds.origin.x), f32::from(bounds.size.width))),
    }
}

/// Draws a Dock with the eleven applications, closes the one at each of `closing` in turn, and
/// reads the row three times before and eight times after.
fn readings(closing: &[usize]) -> Vec<Reading> {
    let out = Rc::new(RefCell::new(Vec::new()));
    let sink = out.clone();
    let closing = closing.to_vec();
    Application::new().run(move |cx| {
        let sink = sink;
        // The presentation the window is composed with, as the shell registers it.
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(WINDOW.0), px(WINDOW.1)),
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
                    let dock = cx.new(|_| dock());
                    cx.new(|_| Host(dock))
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let dock = handle
                .read_with(cx, |host, _| host.0.clone())
                .expect("the host");
            for _ in 0..2 {
                let _ = handle.update(cx, |_, window, _| park(window, WINDOW));
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
            }
            // A frame, then a reading of the Dock after it.
            let frame = async |cx: &mut gpui::AsyncApp, label: &str| {
                let _ = handle.update(cx, |_, window, _| window.refresh());
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let reading = dock
                    .read_with(cx, |dock, _| read(dock, label))
                    .expect("dock");
                sink.borrow_mut().push(reading);
            };
            for &closing in &closing {
                let all = entries();
                let _ = dock.update(cx, |dock, cx| {
                    dock.ghosts.clear();
                    dock.sync(all.clone());
                    cx.notify();
                });
                for _ in 0..3 {
                    frame(cx, &format!("{closing}: settled")).await;
                }
                let mut fewer = all;
                fewer.remove(closing);
                let _ = dock.update(cx, |dock, cx| {
                    dock.sync(fewer);
                    cx.notify();
                });
                for step in 0..8 {
                    frame(cx, &format!("{closing}: closing {step}")).await;
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    out.borrow().clone()
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads its own layout"]
fn the_icons_stay_where_the_geometry_puts_them_while_a_ghost_stands_in_the_row() {
    // The last icon leaves, then one of the middle, then the first: the ghost is at the end, among
    // the icons, and at the start.
    let readings = readings(&[10, 7, 0]);
    for reading in &readings {
        eprintln!(
            "{:<18} ghosts={} content={:.1} capsule={:?} gap={:.1}\n  model   {:?}\n  painted {:?}",
            reading.label,
            reading.ghosts,
            reading.content,
            reading.capsule,
            reading.gap(),
            reading.model,
            reading.painted
        );
    }
    assert!(
        readings.iter().any(|reading| reading.ghosts == 1),
        "a ghost stood in the row at some reading"
    );
    for reading in &readings {
        assert!(
            reading.painted.len() == reading.model.len(),
            "{}: every icon was painted",
            reading.label
        );
        // A pixel or two for the animation that runs between a frame and its reading.
        assert!(
            reading.gap() < 4.,
            "{}: the paint is {:.1} px from the geometry",
            reading.label,
            reading.gap()
        );
    }
}

#[test]
fn the_layout_is_given_the_length_the_dock_counts_while_an_icon_leaves() {
    let mut dock = dock();
    dock.width = WINDOW.0;
    let all = entries();
    dock.sync(all.clone());
    let rest = Instant::now();
    let length = dock
        .applications_length(&dock.theme, rest)
        .expect("a capsule that is not the frame");
    assert_eq!(length, dock.capsule_width(&dock.theme, rest));
    let pads = dock.theme.pad[1]
        + dock.theme.pad[3]
        + (dock.theme.frame_widths[1] + dock.theme.frame_widths[3]);
    assert!((length - (pads + dock.content_width())).abs() < 1e-3);

    // The last icon leaves: its ghost holds the room it had, so the row keeps its length.
    let mut fewer = all;
    fewer.pop();
    let started = Instant::now();
    dock.sync_at(fewer, started);
    dock.refresh_leaving(started);
    assert_eq!(dock.ghosts.len(), 1, "a ghost stands in the row");
    let held = dock
        .applications_length(&dock.theme, started)
        .expect("a length");
    assert!((held - length).abs() < 1e-3, "{held} vs {length}");
    // Then it closes up, to the length of the icons that remain.
    let later = started + Duration::from_millis((LEAVE_MS * 0.5) as u64);
    dock.refresh_leaving(later);
    let closing = dock
        .applications_length(&dock.theme, later)
        .expect("a length");
    assert!(closing < held && closing > held - 48., "{closing}");

    // The full-width frame fills what its zone leaves.
    dock.theme.extent = loof_style::DockExtent::Fill;
    assert_eq!(dock.applications_length(&dock.theme, later), None);
}

// ---- The Dock app response Effect, from the click or the state to the paint (the owner's recipe) ----
//
// What the core sends reaches the Dock the way `Surface::receive` hands it over: a style (the
// tokens of the Effect, read by `set_style`), a declaration of the surface (`configure`), and one
// event of the `windows` topic per window event, which `DockApps` turns into the entries the Dock
// shows. The click is the pair of handlers GPUI calls on an item (the press it notes, the window-wide
// release that `pointer_up` reads); GPUI's own dispatch of a platform event is private to its crate.

use gpui::{AsyncApp, WindowHandle};
use loof_ipc::dock::{DockWindow, PinnedEntry, WindowsEvent};
use loof_style::{CloseAnimation, FocusAnimation, LaunchAnimation};

use crate::dock::probe::{self, Painted};
use crate::surface::DockApps;

/// The style the core resolves for a Dock with the Effect at its manifest defaults, except for the
/// animation of the launch, the focus and the close.
fn style_of(
    launch: LaunchAnimation,
    focus: FocusAnimation,
    close: CloseAnimation,
    attention: loof_style::AttentionAnimation,
) -> loof_style::Style {
    use loof_registry::ids::{
        EFFECTS_DOCK_APP_RESPONSE_ATTENTION, EFFECTS_DOCK_APP_RESPONSE_ATTENTION_COLOR,
        EFFECTS_DOCK_APP_RESPONSE_ATTENTION_GLOW, EFFECTS_DOCK_APP_RESPONSE_ATTENTION_PERIOD,
        EFFECTS_DOCK_APP_RESPONSE_CLOSE, EFFECTS_DOCK_APP_RESPONSE_COLOR,
        EFFECTS_DOCK_APP_RESPONSE_DURATION, EFFECTS_DOCK_APP_RESPONSE_FOCUS,
        EFFECTS_DOCK_APP_RESPONSE_FOLLOW, EFFECTS_DOCK_APP_RESPONSE_INTENSITY,
        EFFECTS_DOCK_APP_RESPONSE_LAUNCH, EFFECTS_DOCK_APP_RESPONSE_PARTICLES,
        EFFECTS_DOCK_APP_RESPONSE_SPREAD, EFFECTS_DOCK_APP_RESPONSE_TIMEOUT,
        EFFECTS_DOCK_APP_RESPONSE_UNGROUP, EFFECTS_DOCK_APP_RESPONSE_UNPIN,
    };
    use loof_style::{Origin, Resolved, Value};
    let values = [
        (
            EFFECTS_DOCK_APP_RESPONSE_LAUNCH,
            Value::LaunchAnimation(launch),
        ),
        (
            EFFECTS_DOCK_APP_RESPONSE_FOCUS,
            Value::FocusAnimation(focus),
        ),
        (
            EFFECTS_DOCK_APP_RESPONSE_CLOSE,
            Value::CloseAnimation(close),
        ),
        (
            EFFECTS_DOCK_APP_RESPONSE_FOLLOW,
            Value::FollowAnimation(loof_style::FollowAnimation::None),
        ),
        (EFFECTS_DOCK_APP_RESPONSE_INTENSITY, Value::Number(1.)),
        (
            EFFECTS_DOCK_APP_RESPONSE_COLOR,
            Value::Color(loof_style::Rgba::new(0.78, 0.53, 0.83, 1.)),
        ),
        (EFFECTS_DOCK_APP_RESPONSE_DURATION, Value::Number(600.)),
        (EFFECTS_DOCK_APP_RESPONSE_TIMEOUT, Value::Number(10.)),
        (
            EFFECTS_DOCK_APP_RESPONSE_UNPIN,
            Value::UnpinAnimation(loof_style::UnpinAnimation::Poof),
        ),
        (
            EFFECTS_DOCK_APP_RESPONSE_UNGROUP,
            Value::UngroupAnimation(loof_style::UngroupAnimation::Dislock),
        ),
        (EFFECTS_DOCK_APP_RESPONSE_PARTICLES, Value::Number(7.)),
        (EFFECTS_DOCK_APP_RESPONSE_SPREAD, Value::Length(30.)),
        (
            EFFECTS_DOCK_APP_RESPONSE_ATTENTION,
            Value::AttentionAnimation(attention),
        ),
        // The colour of the call is the one the pixels of a ring are told by (`read_shape`).
        (
            EFFECTS_DOCK_APP_RESPONSE_ATTENTION_COLOR,
            Value::Color(loof_style::Rgba::new(0.78, 0.53, 0.83, 1.)),
        ),
        (
            EFFECTS_DOCK_APP_RESPONSE_ATTENTION_PERIOD,
            Value::Number(1_100.),
        ),
        (EFFECTS_DOCK_APP_RESPONSE_ATTENTION_GLOW, Value::Length(13.)),
    ];
    let style = loof_style::Style {
        values: values
            .into_iter()
            .map(|(id, value)| {
                (
                    id.to_owned(),
                    Resolved {
                        value,
                        origin: Origin::Theme,
                    },
                )
            })
            .collect(),
        issues: Vec::new(),
    };
    // One value missing, and the Effect is off: nothing below would play.
    assert!(super::dock_theme::app_response(&style).is_some());
    style
}

/// The URL of the icon of `app_key` in the cache of the core.
fn icon_url(app_key: &str) -> Option<String> {
    Some(format!("https://loof.icons/{app_key}.png"))
}

/// The colour of every icon the scenarios draw, and what tells its pixels from the rest of the
/// window (the Dock has no glass here, so the rest is dark or grey).
const ICON_RGB: [u8; 3] = [255, 0, 200];

/// A folder holding a solid icon for each application of the scenarios, as the cache of the core
/// would (in the `target` folder of the workspace).
fn icon_folder() -> PathBuf {
    let folder = PathBuf::from("../../target/dock-render-icons");
    std::fs::create_dir_all(&folder).expect("icon folder");
    let side = 64u32;
    let mut rgba = Vec::new();
    for _ in 0..side * side {
        rgba.extend_from_slice(&[ICON_RGB[0], ICON_RGB[1], ICON_RGB[2], 255]);
    }
    let png = loof_gpui_kit::png::encode_rgba(side, side, &rgba);
    for key in ["idle", "open", "two", "temp", "other", "fresh"] {
        std::fs::write(folder.join(format!("{key}.png")), &png).expect("icon file");
    }
    folder
}

fn window(id: i64, app_key: &str, focused: bool) -> DockWindow {
    DockWindow {
        id,
        app_key: app_key.into(),
        title: app_key.into(),
        icon: icon_url(app_key),
        minimized: false,
        maximized: false,
        focused,
        on_monitor: None,
    }
}

fn pin(app_key: &str) -> PinnedEntry {
    PinnedEntry {
        app_key: app_key.into(),
        label: app_key.into(),
        icon: icon_url(app_key),
        items: Vec::new(),
        kind: None,
    }
}

/// The state the scenarios start from: an idle pin, an open pin, a pin with two windows, then two
/// applications that are not pinned, none of them focused.
fn snapshot() -> WindowsEvent {
    WindowsEvent::Snapshot {
        icon_contrast: Default::default(),
        starting: Vec::new(),
        windows: vec![
            window(1, "open", false),
            window(2, "two", false),
            window(3, "two", false),
            window(4, "temp", false),
            window(5, "other", false),
        ],
        order: Vec::new(),
        pinned: vec![pin("idle"), pin("open"), pin("two")],
    }
}

/// The window and its Dock.
#[derive(Clone)]
struct Bench {
    handle: WindowHandle<Host>,
    dock: Entity<Dock>,
    edge: crate::args::Edge,
    /// What the core has told the Dock so far.
    apps: Rc<RefCell<DockApps>>,
    /// The starts the core tells, as its snapshots carry them.
    told: Rc<RefCell<Vec<loof_ipc::dock::Starting>>>,
    /// Where the cache of the core keeps the icons.
    icons: PathBuf,
    /// The swap chain of the window can be read back (the presentation of the kit keeps it).
    pixels: bool,
    /// The pointer rests on the icon before the click, so the wave magnifies it; otherwise the
    /// click comes from elsewhere (a menu, the keyboard) and the icon is at its size at rest.
    hovering: bool,
    /// The attention animation the Effect chooses, and whether Windows animations are off.
    attention: Cell<loof_style::AttentionAnimation>,
    reduced: Cell<bool>,
}

/// One reading of an icon.
#[derive(Clone, Copy, Debug)]
struct Seen {
    icon: Painted,
    /// What the swap chain held around it, when the scenario reads pixels.
    shape: Option<Shape>,
}

/// A rectangle of the window, in logical pixels.
#[derive(Clone, Copy, Debug)]
struct Rect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Rect {
    fn width(&self) -> f32 {
        self.right - self.left
    }

    fn centre(&self) -> (f32, f32) {
        ((self.left + self.right) / 2., (self.top + self.bottom) / 2.)
    }
}

/// What the swap chain of the window held around an icon: pixels, not a layout.
#[derive(Clone, Copy, Debug, Default)]
struct Shape {
    /// Where the pixels of the icon were.
    bounds: Option<Rect>,
    /// The strongest red among them: it fades with the opacity.
    strongest: u8,
    /// How many pixels have the colour of the Effect (a ring around the icon).
    ring: u32,
}

/// Reads `within` of `frame` (a frame of the swap chain, `scale` physical pixels to a logical one).
fn read_shape(frame: &loof_gpui_kit::presentation::Frame, scale: f32, within: Rect) -> Shape {
    let to_px = |value: f32, limit: u32| ((value * scale).round().max(0.) as u32).min(limit);
    let (x0, x1) = (
        to_px(within.left, frame.width),
        to_px(within.right, frame.width),
    );
    let (y0, y1) = (
        to_px(within.top, frame.height),
        to_px(within.bottom, frame.height),
    );
    let mut shape = Shape::default();
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for y in y0..y1 {
        for x in x0..x1 {
            let at = (y as usize * frame.width as usize + x as usize) * 3;
            let [r, g, b] = [frame.rgb[at], frame.rgb[at + 1], frame.rgb[at + 2]];
            let (rr, gg, bb) = (i32::from(r), i32::from(g), i32::from(b));
            // The icon is magenta: little green. The ring is the purple of the Effect, whose
            // green is between half and four fifths of its red, and blue as strong as its red.
            if rr > 60 && bb > 60 && gg * 3 < rr {
                (left, top) = (left.min(x), top.min(y));
                (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
                shape.strongest = shape.strongest.max(r);
            } else if rr > 40 && bb * 100 >= rr * 90 && gg * 100 >= rr * 55 && gg * 100 <= rr * 80 {
                shape.ring += 1;
            }
        }
    }
    if right > left && bottom > top {
        shape.bounds = Some(Rect {
            left: left as f32 / scale,
            top: top as f32 / scale,
            right: right as f32 / scale,
            bottom: bottom as f32 / scale,
        });
    }
    shape
}

/// What the Dock holds of the answers under way, as `LOOF_DOCK_TRACE` reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Answers {
    launches: usize,
    presses: usize,
    deflates: usize,
    ghosts: usize,
}

impl Bench {
    async fn pause(&self, cx: &mut AsyncApp, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    /// A frame the Dock did not ask for, to be sure the window has painted what it holds.
    async fn paint(&self, cx: &mut AsyncApp) {
        let _ = self.handle.update(cx, |_, window, _| window.refresh());
        self.pause(cx, 60).await;
    }

    /// A new Dock, as the host builds one: the style and the declaration of its surface arrive,
    /// then the first state of the windows. Returns the receiver of the commands it sends.
    async fn reset(
        &self,
        cx: &mut AsyncApp,
        launch: LaunchAnimation,
    ) -> std::sync::mpsc::Receiver<Command> {
        self.reset_as(cx, launch, FocusAnimation::Press, CloseAnimation::Deflate)
            .await
    }

    /// [`Bench::reset`] with the animation chosen for a focus and for a closed window.
    async fn reset_as(
        &self,
        cx: &mut AsyncApp,
        launch: LaunchAnimation,
        focus: FocusAnimation,
        close: CloseAnimation,
    ) -> std::sync::mpsc::Receiver<Command> {
        let (commands, receiver) = std::sync::mpsc::channel();
        let (edge, icons) = (self.edge, self.icons.clone());
        let (attention, reduced) = (self.attention.get(), self.reduced.get());
        *self.apps.borrow_mut() = DockApps::default();
        self.told.borrow_mut().clear();
        self.apps.borrow_mut().apply(snapshot());
        let entries = self.apps.borrow().entries();
        let _ = self.dock.update(cx, |dock, cx| {
            let mut fresh = Dock::new(
                loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
                icons,
                commands,
                false,
                Options {
                    edge,
                    ..Options::default()
                },
            );
            fresh.theme.material = loof_style::Material::Off;
            *dock = fresh;
            dock.set_style(&style_of(launch, focus, close, attention), true, cx);
            if reduced {
                // Windows animations are off: a steady mark tells attention, and the silhouettes
                // of the icons are blurred for the halo that stands for any animation.
                dock.reduced_motion = true;
                dock.attention_glow = dock
                    .app_response
                    .and_then(|effect| effect.glow(dock.theme.ring_room(), true));
                dock.reload_images(cx);
            }
            dock.configure(
                &serde_json::json!({
                    "center": [{ "type": "applications", "options": {} }],
                }),
                true,
            );
            dock.receive(entries, &[]);
            cx.notify();
        });
        probe::clear();
        for _ in 0..3 {
            self.paint(cx).await;
        }
        receiver
    }

    /// An event of the `windows` topic reaches the Dock.
    fn event(&self, cx: &mut AsyncApp, event: WindowsEvent) {
        self.apps.borrow_mut().apply(event);
        let entries = self.apps.borrow().entries();
        let told = self.told.borrow().clone();
        let _ = self.dock.update(cx, |dock, cx| {
            dock.receive(entries, &told);
            cx.notify();
        });
    }

    /// The core tells that `key` starts: the snapshot that carries it reaches the Dock.
    fn tell(&self, cx: &mut AsyncApp, key: &str, source: loof_ipc::dock::StartSource) {
        let seq = self
            .told
            .borrow()
            .iter()
            .map(|start| start.seq)
            .max()
            .unwrap_or(0)
            + 1;
        self.told.borrow_mut().push(loof_ipc::dock::Starting {
            app_key: key.to_owned(),
            source,
            seq,
        });
        let entries = self.apps.borrow().entries();
        let told = self.told.borrow().clone();
        let _ = self.dock.update(cx, |dock, cx| {
            dock.receive(entries, &told);
            cx.notify();
        });
    }

    /// The core stops telling the start of `key` (its window is listed): the next snapshot lacks it.
    fn untell(&self, key: &str) {
        self.told.borrow_mut().retain(|start| start.app_key != key);
    }

    /// What the Dock holds of the answers under way.
    fn answers(&self, cx: &mut AsyncApp) -> Answers {
        self.dock
            .read_with(cx, |dock, _| Answers {
                launches: dock.launches.len(),
                presses: dock.focus_answers.len(),
                deflates: dock.close_answers.len(),
                ghosts: dock.ghosts.len(),
            })
            .expect("dock")
    }

    /// Where the icon of `key` is, in the window.
    fn spot(&self, cx: &mut AsyncApp, key: &str) -> gpui::Point<gpui::Pixels> {
        self.dock
            .read_with(cx, |dock, _| {
                let index = dock
                    .apps
                    .iter()
                    .position(|app| app.entry.key == key)
                    .expect("the icon is in the row");
                let along = dock.slot_centers.borrow()[index];
                let capsule = dock.capsule.borrow().expect("the capsule was painted");
                crate::dock_unpin::icon_center(dock.options.edge, capsule.center(), along, 0.)
            })
            .expect("dock")
    }

    /// The pointer comes over the icon of `key` and rests there, as before a click: the Dock
    /// hears what GPUI tells it (the hover of the item, the move of the pointer), and the wave
    /// has time to settle.
    async fn hover(&self, cx: &mut AsyncApp, key: &str) {
        if !self.hovering {
            self.pause(cx, 400).await;
            return;
        }
        let position = self.spot(cx, key);
        let _ = self.handle.update(cx, |host, window, cx| {
            host.0.update(cx, |dock, cx| {
                let index = dock.apps.iter().position(|app| app.entry.key == key);
                dock.over_capsule = true;
                if let Some(index) = index {
                    dock.hovered(index, true, window, cx);
                }
                dock.pointer_move(position, cx);
            })
        });
        self.pause(cx, 400).await;
    }

    /// A click on the icon of `key`, as the Dock hears it from GPUI: the press that the item
    /// notes, then the release that the Dock reads window-wide (`pointer_up`).
    async fn click(&self, cx: &mut AsyncApp, key: &str) {
        let position = self.spot(cx, key);
        let _ = self.dock.update(cx, |dock, _| {
            let index = dock
                .apps
                .iter()
                .position(|app| app.entry.key == key)
                .expect("the icon is in the row");
            let edge = dock.options.edge;
            // What the mouse-down listener of an item does.
            dock.hover += 1;
            if dock.drag.is_none() {
                dock.press = Some((index, along_of(edge, position)));
                dock.press_across = across_of(edge, position);
                dock.group_was_open = false;
            }
        });
        self.pause(cx, 40).await;
        let _ = self.handle.update(cx, |host, window, cx| {
            host.0.update(cx, |dock, cx| dock.pointer_up(window, cx))
        });
    }

    /// What the swap chain of the window holds in `within` right now.
    fn shape(&self, cx: &mut AsyncApp, within: Rect) -> Option<Shape> {
        if !self.pixels {
            return None;
        }
        let (hwnd, scale) = self
            .handle
            .update(cx, |_, window, _| {
                (crate::native::hwnd_of(window), window.scale_factor())
            })
            .ok()?;
        let frame = loof_gpui_kit::presentation::capture_frame(hwnd?).ok()?;
        Some(read_shape(&frame, scale, within))
    }

    /// Where to look for the pixels of an icon that rests at `rest`: around it, far enough for
    /// the hop of a Bounce and the ring of a Ripple, not so far that it reaches a neighbour.
    fn around(&self, rest: Painted) -> Rect {
        use crate::args::Edge;
        let (reach, near) = (16., 4.);
        let (x, y, width, height) = (rest.x, rest.y, rest.width, rest.height);
        match self.edge {
            Edge::Bottom => Rect {
                left: x - near,
                top: y - reach,
                right: x + width + near,
                bottom: y + height + near,
            },
            Edge::Top => Rect {
                left: x - near,
                top: y - near,
                right: x + width + near,
                bottom: y + height + reach,
            },
            Edge::Left => Rect {
                left: x - near,
                top: y - near,
                right: x + width + reach,
                bottom: y + height + near,
            },
            Edge::Right => Rect {
                left: x - reach,
                top: y - near,
                right: x + width + near,
                bottom: y + height + near,
            },
        }
    }

    /// Reads the icon of `tag` every `step` milliseconds until `span` after `origin`, without
    /// asking for a frame: the Dock must ask for the ones it needs. With `pixels` (where to look,
    /// and the milliseconds after `origin` at which to look), the swap chain is read as well: it
    /// takes longer than a frame, so only where an answer is at its farthest.
    async fn watch(
        &self,
        cx: &mut AsyncApp,
        tag: &str,
        origin: Instant,
        (span, step): (u64, u64),
        pixels: Option<(Rect, &[u64])>,
        seen: &mut Vec<Seen>,
    ) {
        let end = origin + Duration::from_millis(span);
        let mut next = 0;
        while Instant::now() < end {
            self.pause(cx, step).await;
            let Some(icon) = probe::painted(tag) else {
                continue;
            };
            let elapsed = origin.elapsed().as_millis() as u64;
            let shape = pixels.and_then(|(within, times)| {
                (times.get(next).is_some_and(|time| elapsed >= *time)).then(|| {
                    next += 1;
                    self.shape(cx, within)
                })?
            });
            seen.push(Seen { icon, shape });
        }
    }
}

/// What the icon did against `rest`, over what was seen.
#[derive(Clone, Debug, Default)]
struct Moved {
    /// The highest the icon went away from the screen edge, in pixels.
    lift: f32,
    /// The deepest it sank toward it.
    sink: f32,
    /// The widest and the narrowest it was, against its width at rest.
    widest: f32,
    narrowest: f32,
    /// The lowest opacity it was given.
    faintest: f32,
    /// How many different poses were painted.
    poses: usize,
    /// How many times it was painted over the span.
    paints: u32,
    /// The same, read in the pixels of the swap chain, when the scenario reads them.
    pixels: Option<Pixels>,
}

/// What the pixels of the window showed of the icon, against the pixels at rest.
#[derive(Clone, Copy, Debug, Default)]
struct Pixels {
    lift: f32,
    sink: f32,
    widest: f32,
    narrowest: f32,
    /// The strongest red against the strongest at rest: the opacity of the icon.
    faintest: f32,
    /// The most pixels of the colour of the Effect, in a ring around the icon.
    ring: u32,
    /// How many readings there were, and how many found no pixel of the icon.
    read: usize,
    missing: usize,
}

fn moved(
    edge: crate::args::Edge,
    rest: Painted,
    rest_shape: Option<Shape>,
    seen: &[Seen],
) -> Moved {
    use crate::args::Edge;
    let mut moved = Moved {
        widest: 1.,
        narrowest: 1.,
        faintest: 1.,
        ..Moved::default()
    };
    let mut poses: Vec<[i32; 4]> = Vec::new();
    for Seen { icon, .. } in seen {
        // How far the centre went away from the screen edge (negative: toward it).
        let (dx, dy) = (
            (icon.x + icon.width / 2.) - (rest.x + rest.width / 2.),
            (icon.y + icon.height / 2.) - (rest.y + rest.height / 2.),
        );
        let drift = match edge {
            Edge::Bottom => -dy,
            Edge::Top => dy,
            Edge::Left => dx,
            Edge::Right => -dx,
        };
        moved.lift = moved.lift.max(drift);
        moved.sink = moved.sink.max(-drift);
        moved.widest = moved.widest.max(icon.width / rest.width);
        moved.narrowest = moved.narrowest.min(icon.width / rest.width);
        moved.faintest = moved.faintest.min(icon.opacity);
        let pose = [
            (icon.x * 10.).round() as i32,
            (icon.y * 10.).round() as i32,
            (icon.width * 10.).round() as i32,
            (icon.opacity * 100.).round() as i32,
        ];
        if !poses.contains(&pose) {
            poses.push(pose);
        }
    }
    moved.poses = poses.len();
    moved.paints = seen
        .last()
        .zip(seen.first())
        .map_or(0, |(last, first)| last.icon.paints - first.icon.paints);
    if let Some(rest_shape) = rest_shape.filter(|shape| shape.bounds.is_some()) {
        let home = rest_shape.bounds.expect("filtered");
        let mut pixels = Pixels {
            widest: 1.,
            narrowest: 1.,
            faintest: 1.,
            ..Pixels::default()
        };
        for shape in seen.iter().filter_map(|seen| seen.shape) {
            pixels.read += 1;
            pixels.ring = pixels.ring.max(shape.ring);
            let Some(bounds) = shape.bounds else {
                pixels.missing += 1;
                pixels.narrowest = 0.;
                pixels.faintest = 0.;
                continue;
            };
            let ((cx, cy), (hx, hy)) = (bounds.centre(), home.centre());
            let drift = match edge {
                Edge::Bottom => hy - cy,
                Edge::Top => cy - hy,
                Edge::Left => cx - hx,
                Edge::Right => hx - cx,
            };
            pixels.lift = pixels.lift.max(drift);
            pixels.sink = pixels.sink.max(-drift);
            pixels.widest = pixels.widest.max(bounds.width() / home.width());
            pixels.narrowest = pixels.narrowest.min(bounds.width() / home.width());
            pixels.faintest = pixels
                .faintest
                .min(f32::from(shape.strongest) / f32::from(rest_shape.strongest.max(1)));
        }
        moved.pixels = Some(pixels);
    }
    moved
}

/// What a scenario found wrong, one line each, and the log of what it measured.
#[derive(Default)]
struct Verdict {
    lines: Vec<String>,
    log: Vec<String>,
    /// The edge the scenarios run on, named in front of each line.
    prefix: String,
    /// The pixels of the window are read: what they show is expected too.
    pixels: bool,
}

impl Verdict {
    fn note(&mut self, scenario: &str, moved: &Moved, extra: &str) {
        self.log.push(format!(
            "{:<7}{scenario:<32} lift {:>5.1} sink {:>4.1} wide {:.2} narrow {:.2} faint {:.2} \
             poses {:>2} paints {:>3} | pixels {} | {extra}",
            self.prefix,
            moved.lift,
            moved.sink,
            moved.widest,
            moved.narrowest,
            moved.faintest,
            moved.poses,
            moved.paints,
            moved.pixels.map_or("none".to_owned(), |p| format!(
                "lift {:>5.1} sink {:>4.1} wide {:.2} narrow {:.2} faint {:.2} ring {} ({}/{})",
                p.lift,
                p.sink,
                p.widest,
                p.narrowest,
                p.faintest,
                p.ring,
                p.read - p.missing,
                p.read
            )),
        ));
    }

    fn expect(&mut self, scenario: &str, ok: bool, what: &str) {
        if !ok {
            self.lines
                .push(format!("{} {scenario}: {what}", self.prefix));
        }
    }

    /// The same, about the pixels of the swap chain: they must have been read.
    fn expect_pixels(
        &mut self,
        scenario: &str,
        moved: &Moved,
        ok: impl Fn(&Pixels) -> bool,
        what: &str,
    ) {
        if !self.pixels {
            return;
        }
        match &moved.pixels {
            Some(pixels) => self.expect(scenario, ok(pixels), what),
            None => self.expect(scenario, false, "the pixels of the window were not read"),
        }
    }
}

fn sent_methods(commands: &std::sync::mpsc::Receiver<Command>) -> Vec<&'static str> {
    // Where the icons are is told as soon as they move, whoever caused it: no order to the core.
    commands
        .try_iter()
        .map(|command| command.method)
        .filter(|method| *method != loof_ipc::dock::method::ICONS)
        .collect()
}

/// Every answer of the Effect on each edge of the screen.
async fn scenarios(
    mut bench: Bench,
    cx: &mut AsyncApp,
    cases: &[(crate::args::Edge, bool)],
) -> Verdict {
    let mut verdict = Verdict {
        pixels: bench.pixels,
        ..Verdict::default()
    };
    for &(edge, hovering) in cases {
        bench.edge = edge;
        bench.hovering = hovering;
        verdict.prefix = format!("{edge:?}{}", if hovering { "" } else { "/noptr" });
        scenarios_on(&bench, cx, &mut verdict).await;
    }
    verdict
}

/// A click on an idle pin (each launch animation), a click on an open application (brought
/// forward, then minimized), a window closed among several, the last window of a pin closed, an
/// application that leaves; and, with no click on the Dock, a focus taken from elsewhere and the
/// starts the core tells: from the input the Dock gets to the icon the paint draws.
async fn scenarios_on(bench: &Bench, cx: &mut AsyncApp, verdict: &mut Verdict) {
    use loof_ipc::dock::method;

    // `LOOF_DOCK_RENDER_ONLY=attention` plays the attention scenarios alone (a few seconds each edge).
    if std::env::var("LOOF_DOCK_RENDER_ONLY").as_deref() == Ok("attention") {
        attention_scenarios(bench, cx, verdict).await;
        return;
    }

    // An icon at rest, the pointer on it: how the paint left it, where to look for its pixels, and
    // what they show.
    async fn rest_of(
        bench: &Bench,
        cx: &mut AsyncApp,
        verdict: &mut Verdict,
        name: &str,
        key: &str,
    ) -> (Painted, Rect, Option<Shape>) {
        // The swap chain holds the last two images: draw twice or more before reading it at rest.
        for _ in 0..3 {
            bench.paint(cx).await;
        }
        let rest = probe::painted(key).expect("the icon at rest");
        let within = bench.around(rest);
        let shape = bench.shape(cx, within);
        // The pixels and the layout agree about where the icon is.
        let agree = shape.and_then(|shape| shape.bounds).is_some_and(|bounds| {
            let (x, y) = bounds.centre();
            (x - (rest.x + rest.width / 2.)).abs() < 5.
                && (y - (rest.y + rest.height / 2.)).abs() < 5.
                && (bounds.width() - rest.width).abs() < 8.
        });
        verdict.expect(
            name,
            agree || !bench.pixels,
            &format!(
                "the pixels at rest are not where the paint put the icon ({shape:?}, {rest:?})"
            ),
        );
        (rest, within, shape)
    }

    // A launch, in each animation: the click leaves as `app.launch`, the icon moves (or a stroke
    // is drawn around it) until the window appears; it then ends its cycle (two at least), settles.
    for launch in [
        LaunchAnimation::Bounce,
        LaunchAnimation::Pulse,
        LaunchAnimation::Rise,
        LaunchAnimation::Ripple,
        LaunchAnimation::Orbit,
    ] {
        let name = format!("launch {launch:?}");
        let commands = bench.reset(cx, launch).await;
        bench.hover(cx, "idle").await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, &name, "idle").await;
        // Where the animation is at its farthest.
        let when = match launch {
            LaunchAnimation::Bounce | LaunchAnimation::Pulse => 280,
            LaunchAnimation::Rise => 320,
            LaunchAnimation::Ripple => 350,
            LaunchAnimation::Orbit | LaunchAnimation::None => 200,
        };
        let origin = Instant::now();
        bench.click(cx, "idle").await;
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "idle",
                origin,
                (450, 16),
                Some((within, &[when])),
                &mut seen,
            )
            .await;
        verdict.expect(
            &name,
            sent_methods(&commands).contains(&method::LAUNCH),
            "the click did not send app.launch",
        );
        verdict.expect(&name, held.launches == 1, "no launch is under way");
        let waiting = moved(bench.edge, rest, rest_shape, &seen);
        let ring = probe::ringed("idle");
        verdict.note(&name, &waiting, &format!("{held:?} ring {ring:?}"));
        match launch {
            LaunchAnimation::Bounce => {
                verdict.expect(
                    &name,
                    waiting.lift > 5.,
                    "the icon did not hop while it waited",
                );
                verdict.expect_pixels(&name, &waiting, |p| p.lift > 5., "no pixel hopped");
            }
            LaunchAnimation::Rise => {
                verdict.expect(
                    &name,
                    waiting.lift > 2.,
                    "the icon did not rise while it waited",
                );
                verdict.expect_pixels(&name, &waiting, |p| p.lift > 2., "no pixel rose");
            }
            LaunchAnimation::Pulse => {
                verdict.expect(
                    &name,
                    waiting.widest > 1.1,
                    "the icon did not swell while it waited",
                );
                verdict.expect_pixels(&name, &waiting, |p| p.widest > 1.1, "no pixel swelled");
            }
            LaunchAnimation::Ripple | LaunchAnimation::Orbit => {
                verdict.expect(
                    &name,
                    ring.is_some(),
                    "no stroke was painted around the icon",
                );
                verdict.expect_pixels(
                    &name,
                    &waiting,
                    // A thin arc of an Orbit around an icon at rest size is a few dozen pixels.
                    |p| p.ring > 10,
                    "no pixel of the colour of the Effect around the icon",
                );
            }
            LaunchAnimation::None => {}
        }
        // The window appears, then takes the focus: the icon settles to rest.
        bench.event(
            cx,
            WindowsEvent::Added {
                window: window(100, "idle", false),
            },
        );
        bench.pause(cx, 30).await;
        bench.event(cx, WindowsEvent::Focused { id: Some(100) });
        let mut after = Vec::new();
        let settle = Instant::now();
        bench
            .watch(cx, "idle", settle, (SETTLE_SPAN_MS, 16), None, &mut after)
            .await;
        let tail = &after[after.len().saturating_sub(3)..];
        let end = moved(bench.edge, rest, None, tail);
        verdict.expect(
            &name,
            end.lift.abs() < 0.6 && end.sink < 0.6 && (end.widest - 1.).abs() < 0.03,
            &format!("the icon did not settle after the window appeared ({end:?})"),
        );
    }

    // A click on an open application brings its window forward: the icon sinks. The core answers
    // with the focus a moment later.
    {
        let name = "press (bring forward)";
        let commands = bench.reset(cx, LaunchAnimation::Bounce).await;
        bench.hover(cx, "open").await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, name, "open").await;
        let origin = Instant::now();
        bench.click(cx, "open").await;
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(cx, "open", origin, (60, 8), None, &mut seen)
            .await;
        bench.event(cx, WindowsEvent::Focused { id: Some(1) });
        bench
            .watch(
                cx,
                "open",
                origin,
                (400, 8),
                Some((within, &[115])),
                &mut seen,
            )
            .await;
        verdict.expect(
            name,
            sent_methods(&commands).contains(&method::FOCUS),
            "the click did not send dock.focus",
        );
        verdict.expect(name, held.presses == 1, "no press is under way");
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(name, &found, &format!("{held:?}"));
        verdict.expect(name, found.sink > 1.5, "the icon did not sink");
        verdict.expect_pixels(name, &found, |p| p.sink > 1., "no pixel sank");
    }
    // A click on the focused application minimizes it: the icon sinks too.
    {
        let name = "press (minimize)";
        let commands = bench.reset(cx, LaunchAnimation::Bounce).await;
        bench.event(cx, WindowsEvent::Focused { id: Some(1) });
        bench.hover(cx, "open").await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, name, "open").await;
        let origin = Instant::now();
        bench.click(cx, "open").await;
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(cx, "open", origin, (60, 8), None, &mut seen)
            .await;
        bench.event(
            cx,
            WindowsEvent::Minimized {
                id: 1,
                minimized: true,
            },
        );
        bench.event(cx, WindowsEvent::Focused { id: None });
        bench
            .watch(
                cx,
                "open",
                origin,
                (400, 8),
                Some((within, &[115])),
                &mut seen,
            )
            .await;
        verdict.expect(
            name,
            sent_methods(&commands).contains(&method::MINIMIZE),
            "the click did not send dock.minimize",
        );
        verdict.expect(name, held.presses == 1, "no press is under way");
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(name, &found, &format!("{held:?}"));
        verdict.expect(name, found.sink > 1.5, "the icon did not sink");
        verdict.expect_pixels(name, &found, |p| p.sink > 1., "no pixel sank");
    }

    // The other answers to a focus: the click brings the window forward, the icon answers with
    // the animation the Effect chooses, and what each draws reaches the paint.
    for focus in [
        FocusAnimation::Pulse,
        FocusAnimation::LightUp,
        FocusAnimation::Lift,
        FocusAnimation::Ripple,
    ]
    .into_iter()
    .filter(|_| bench.edge == crate::args::Edge::Bottom && bench.hovering)
    {
        let name = format!("focus {focus:?}");
        let commands = bench
            .reset_as(cx, LaunchAnimation::Bounce, focus, CloseAnimation::Deflate)
            .await;
        bench.hover(cx, "open").await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, &name, "open").await;
        // Where the answer is at its farthest (the ring a little later).
        let when = match focus {
            FocusAnimation::Pulse => 110,
            FocusAnimation::LightUp => 90,
            FocusAnimation::Lift => 75,
            _ => 150,
        };
        let origin = Instant::now();
        bench.click(cx, "open").await;
        let held = bench.answers(cx);
        let veil_seen = if focus == FocusAnimation::LightUp {
            bench.pause(cx, 60).await;
            bench
                .dock
                .read_with(cx, |dock, _| dock.answer_pose("open", Instant::now()).veil)
                .unwrap_or(0.)
        } else {
            0.
        };
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "open",
                origin,
                (400, 8),
                Some((within, &[when])),
                &mut seen,
            )
            .await;
        verdict.expect(
            &name,
            sent_methods(&commands).contains(&method::FOCUS),
            "the click did not send dock.focus",
        );
        verdict.expect(&name, held.presses == 1, "no answer is under way");
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(&name, &found, &format!("{held:?}"));
        match focus {
            FocusAnimation::Pulse => {
                verdict.expect(&name, found.widest > 1.05, "the icon did not swell");
                verdict.expect(&name, found.sink < 0.5, "a Pulse does not sink");
            }
            FocusAnimation::Lift => {
                verdict.expect(&name, found.lift > 2., "the icon did not rise");
                verdict.expect_pixels(&name, &found, |p| p.lift > 1.5, "no pixel rose");
            }
            FocusAnimation::LightUp => {
                verdict.expect(
                    &name,
                    found.lift.abs() < 0.5 && found.sink < 0.5,
                    "it moved",
                );
                // A white veil over a saturated icon does not change what the pixel reading looks
                // for (the red stays on top): the Dock is asked for the veil it painted instead.
                verdict.expect(&name, veil_seen > 0.05, "no veil was painted");
            }
            _ => {
                verdict.expect(
                    &name,
                    found.lift.abs() < 0.5 && found.sink < 0.5,
                    "it moved",
                );
                verdict.expect_pixels(&name, &found, |p| p.ring > 20, "no ring was drawn");
            }
        }
    }

    // The other answers to a closed window, the last window of a pin: the icon stays, answers
    // and comes back.
    for close in [
        CloseAnimation::Fade,
        CloseAnimation::Sink,
        CloseAnimation::Dissolve,
        CloseAnimation::ShrinkToDot,
    ]
    .into_iter()
    .filter(|_| bench.edge == crate::args::Edge::Bottom && bench.hovering)
    {
        let name = format!("close {close:?} (last window of a pin)");
        bench
            .reset_as(cx, LaunchAnimation::Bounce, FocusAnimation::Press, close)
            .await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, &name, "open").await;
        let when = match close {
            CloseAnimation::Fade => 150,
            CloseAnimation::ShrinkToDot => 210,
            _ => 180,
        };
        let origin = Instant::now();
        bench.event(cx, WindowsEvent::Removed { id: 1 });
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "open",
                origin,
                (600, 8),
                Some((within, &[when])),
                &mut seen,
            )
            .await;
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(&name, &found, &format!("{held:?}"));
        verdict.expect(&name, held.deflates == 1, "no answer is under way");
        match close {
            CloseAnimation::Fade => {
                verdict.expect(&name, found.faintest < 0.8, "the icon did not dim");
                verdict.expect(&name, found.narrowest > 0.97, "a Fade does not shrink");
            }
            CloseAnimation::Sink => {
                verdict.expect(&name, found.sink > 3., "the icon did not sink");
                verdict.expect(&name, found.faintest < 0.8, "the icon did not dim");
            }
            CloseAnimation::Dissolve => {
                // The tiles that are gone are not painted: pixels of the icon are missing.
                verdict.expect_pixels(
                    &name,
                    &found,
                    |p| p.widest > 1.02 || p.narrowest < 0.95 || p.missing > 0,
                    "no tile dissolved or drifted",
                );
            }
            _ => {
                verdict.expect(&name, found.narrowest < 0.4, "the icon did not collapse");
                verdict.expect(&name, found.sink > 5., "the icon did not go to its dot");
                verdict.expect_pixels(
                    &name,
                    &found,
                    |p| p.narrowest < 0.6 || p.missing > 0,
                    "the pixels did not collapse into the dot",
                );
            }
        }
        // It comes back whole.
        let tail = &seen[seen.len().saturating_sub(3)..];
        let end = moved(bench.edge, rest, None, tail);
        verdict.expect(
            &name,
            end.sink < 0.6 && (end.widest - 1.).abs() < 0.03 && end.faintest > 0.97,
            &format!("the icon did not come back ({end:?})"),
        );
    }

    // A window closed among two: the icon deflates by half.
    {
        let name = "deflate (one of two windows)";
        bench.reset(cx, LaunchAnimation::Bounce).await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, name, "two").await;
        let origin = Instant::now();
        bench.event(cx, WindowsEvent::Removed { id: 3 });
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "two",
                origin,
                (500, 8),
                Some((within, &[170])),
                &mut seen,
            )
            .await;
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(name, &found, &format!("{held:?}"));
        verdict.expect(name, held.deflates == 1, "no deflate is under way");
        verdict.expect(
            name,
            found.narrowest < 0.97 && found.faintest < 0.9,
            "the icon did not deflate",
        );
        verdict.expect_pixels(
            name,
            &found,
            |p| p.narrowest < 0.98 && p.faintest < 0.92,
            "no pixel shrank and faded",
        );
    }
    // The last window of a pin closed: the icon stays and deflates by the whole.
    {
        let name = "deflate (last window of a pin)";
        bench.reset(cx, LaunchAnimation::Bounce).await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, name, "open").await;
        let origin = Instant::now();
        bench.event(cx, WindowsEvent::Removed { id: 1 });
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "open",
                origin,
                (500, 8),
                Some((within, &[170])),
                &mut seen,
            )
            .await;
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(name, &found, &format!("{held:?}"));
        verdict.expect(name, held.deflates == 1, "no deflate is under way");
        verdict.expect(
            name,
            found.narrowest < 0.9 && found.faintest < 0.7,
            "the icon did not deflate",
        );
        verdict.expect_pixels(
            name,
            &found,
            |p| p.narrowest < 0.93 && p.faintest < 0.8,
            "no pixel shrank and faded",
        );
    }
    // An application that is not pinned leaves with its window: its icon goes on to nothing.
    {
        let name = "leave (application not pinned)";
        bench.reset(cx, LaunchAnimation::Bounce).await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, name, "temp").await;
        let origin = Instant::now();
        bench.event(cx, WindowsEvent::Removed { id: 4 });
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "ghost:temp",
                origin,
                (400, 8),
                Some((within, &[120])),
                &mut seen,
            )
            .await;
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(name, &found, &format!("{held:?}"));
        verdict.expect(name, held.ghosts == 1, "no icon is leaving");
        verdict.expect(
            name,
            found.narrowest < 0.9 && found.faintest < 0.5,
            "the icon did not shrink and fade",
        );
        verdict.expect_pixels(
            name,
            &found,
            |p| p.narrowest < 0.93 && p.faintest < 0.7,
            "no pixel shrank and faded",
        );
    }

    // An application takes the focus without a click on the Dock (Alt+Tab, a click on its window):
    // the core publishes the focus, and the icon sinks as for a click, with nothing sent to the
    // core.
    {
        let name = "press (focus taken elsewhere)";
        let commands = bench.reset(cx, LaunchAnimation::Bounce).await;
        bench.hover(cx, "open").await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, name, "open").await;
        let origin = Instant::now();
        bench.event(cx, WindowsEvent::Focused { id: Some(1) });
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "open",
                origin,
                (400, 8),
                Some((within, &[115])),
                &mut seen,
            )
            .await;
        verdict.expect(
            name,
            sent_methods(&commands).is_empty(),
            "something left for the core: no click was made",
        );
        verdict.expect(name, held.presses == 1, "no press is under way");
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(name, &found, &format!("{held:?}"));
        verdict.expect(name, found.sink > 1.5, "the icon did not sink");
        verdict.expect_pixels(name, &found, |p| p.sink > 1., "no pixel sank");
    }

    // The Launcher launches an application the Dock holds: the core tells it started, and the icon
    // launches until its window appears, with nothing sent to the core by the Dock.
    {
        let name = "launch (told by the Launcher)";
        let commands = bench.reset(cx, LaunchAnimation::Bounce).await;
        bench.hover(cx, "idle").await;
        let (rest, within, rest_shape) = rest_of(bench, cx, verdict, name, "idle").await;
        let origin = Instant::now();
        bench.tell(cx, "idle", loof_ipc::dock::StartSource::Launcher);
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "idle",
                origin,
                (450, 16),
                Some((within, &[280])),
                &mut seen,
            )
            .await;
        verdict.expect(
            name,
            sent_methods(&commands).is_empty(),
            "the Dock sent something: the core launched it itself",
        );
        verdict.expect(name, held.launches == 1, "no launch is under way");
        let waiting = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(name, &waiting, &format!("{held:?}"));
        verdict.expect(
            name,
            waiting.lift > 5.,
            "the icon did not hop while it waited",
        );
        verdict.expect_pixels(name, &waiting, |p| p.lift > 5., "no pixel hopped");
        // The window is listed, the core stops telling the start, the window takes the focus: the
        // icon settles, and the focus presses nothing.
        bench.untell("idle");
        bench.event(
            cx,
            WindowsEvent::Added {
                window: window(100, "idle", false),
            },
        );
        bench.pause(cx, 30).await;
        bench.event(cx, WindowsEvent::Focused { id: Some(100) });
        verdict.expect(
            name,
            bench.answers(cx).presses == 0,
            "the focus of the window just launched was pressed",
        );
        let mut after = Vec::new();
        let settle = Instant::now();
        bench
            .watch(cx, "idle", settle, (SETTLE_SPAN_MS, 16), None, &mut after)
            .await;
        let tail = &after[after.len().saturating_sub(3)..];
        let end = moved(bench.edge, rest, None, tail);
        verdict.expect(
            name,
            end.lift.abs() < 0.6 && end.sink < 0.6 && (end.widest - 1.).abs() < 0.03,
            &format!("the icon did not settle after the window appeared ({end:?})"),
        );
    }

    // The first window of an application that is not pinned showed up, and the core told it: it has
    // no icon to launch, so its icon plays a single cycle when the window gives it one.
    {
        let name = "launch (first window, no icon yet)";
        bench.reset(cx, LaunchAnimation::Bounce).await;
        bench.tell(cx, "fresh", loof_ipc::dock::StartSource::FirstWindow);
        let before = bench.answers(cx);
        bench.untell("fresh");
        bench.event(
            cx,
            WindowsEvent::Added {
                window: window(200, "fresh", false),
            },
        );
        let origin = Instant::now();
        let held = bench.answers(cx);
        let mut seen = Vec::new();
        bench
            .watch(cx, "fresh", origin, (450, 16), None, &mut seen)
            .await;
        bench.pause(cx, 1_500).await;
        bench.paint(cx).await;
        let rest = probe::painted("fresh").expect("the icon at rest");
        let found = moved(bench.edge, rest, None, &seen);
        verdict.note(name, &found, &format!("{held:?}"));
        verdict.expect(
            name,
            before.launches == 0,
            "an icon that is not there launched",
        );
        verdict.expect(
            name,
            held.launches == 1,
            "the icon that arrived did not play",
        );
        verdict.expect(
            name,
            found.lift > 5.,
            "the icon did not hop when it arrived",
        );
        verdict.expect(
            name,
            bench.answers(cx).launches == 0,
            "the single cycle did not end",
        );
    }

    attention_scenarios(bench, cx, verdict).await;
}

/// An application asks for attention (a flashing taskbar button): its icon tells it with the
/// animation the Effect chooses, from the moment it asked, without the Dock being asked for a
/// frame by anything else; a hop, a shake or a ring is followed by a rest in which the Dock is not
/// drawn at all; with Windows animations off a steady mark tells it, and nothing is drawn again.
async fn attention_scenarios(bench: &Bench, cx: &mut AsyncApp, verdict: &mut Verdict) {
    use loof_style::AttentionAnimation as Attention;

    for animation in [
        Attention::Glow,
        Attention::Pulse,
        Attention::Bounce,
        Attention::Ring,
        Attention::Wiggle,
        Attention::Breathe,
        Attention::Dot,
    ]
    .into_iter()
    .filter(|_| bench.hovering)
    {
        let name = format!("attention {animation:?}");
        bench.attention.set(animation);
        bench.reduced.set(false);
        bench.reset(cx, LaunchAnimation::Bounce).await;
        // The icon of an application with a window, the pointer on it or not.
        for _ in 0..3 {
            bench.paint(cx).await;
        }
        let rest = probe::painted("open").expect("the icon at rest");
        let within = bench.around(rest);
        let rest_shape = bench.shape(cx, within);
        // Where the animation is at its fullest: a halo, a dot and a veil at mid-period, a hop at the
        // top of its first leap, a ring and a swell a little before.
        let when = match animation {
            Attention::Glow | Attention::Breathe | Attention::Dot | Attention::Pulse => 550,
            Attention::Bounce => 160,
            Attention::Wiggle => 45,
            Attention::Ring => 300,
            Attention::None => 0,
        };
        let origin = Instant::now();
        let _ = bench.dock.update(cx, |dock, cx| {
            dock.set_attention(vec!["open".into()]);
            cx.notify();
        });
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "open",
                origin,
                (when + 80, 16),
                Some((within, &[when])),
                &mut seen,
            )
            .await;
        let found = moved(bench.edge, rest, rest_shape, &seen);
        let ringed = probe::ringed("open");
        // How far the icon went along the Dock.
        let along = seen
            .iter()
            .map(|seen| match bench.edge {
                crate::args::Edge::Bottom | crate::args::Edge::Top => (seen.icon.x - rest.x).abs(),
                crate::args::Edge::Left | crate::args::Edge::Right => (seen.icon.y - rest.y).abs(),
            })
            .fold(0., f32::max);
        verdict.note(&name, &found, &format!("along {along:.1} ring {ringed:?}"));
        // The Dock asked for the frames itself: the icon was painted again and again.
        verdict.expect(
            &name,
            found.paints >= 4,
            "the Dock did not ask for the frames of the animation",
        );
        match animation {
            Attention::Pulse => {
                verdict.expect(&name, found.widest > 1.05, "the icon did not swell");
                verdict.expect_pixels(&name, &found, |p| p.widest > 1.05, "no pixel swelled");
            }
            Attention::Bounce => {
                verdict.expect(&name, found.lift > 5., "the icon did not hop");
                verdict.expect_pixels(&name, &found, |p| p.lift > 5., "no pixel hopped");
            }
            Attention::Wiggle => {
                verdict.expect(&name, along > 1.5, "the icon did not shake along the Dock");
            }
            Attention::Ring => {
                verdict.expect(
                    &name,
                    ringed.is_some(),
                    "no ring was painted around the icon",
                );
                verdict.expect_pixels(
                    &name,
                    &found,
                    |p| p.ring > 10,
                    "no pixel of the colour of the call around the icon",
                );
            }
            Attention::Glow | Attention::Dot => {
                verdict.expect_pixels(
                    &name,
                    &found,
                    |p| p.ring > 5,
                    "no pixel of the colour of the call around the icon",
                );
            }
            Attention::Breathe | Attention::None => {}
        }
        // What beats rests, and the Dock is not drawn while it does; what breathes goes on.
        let beats = animation.beats();
        // The rest runs from the end of the beat (and its last frame) to the next beat: 200 ms of it.
        let from = animation.beat_ms() as u64 + 80;
        let into = origin.elapsed().as_millis() as u64;
        bench.pause(cx, from.saturating_sub(into)).await;
        let mut later = Vec::new();
        bench
            .watch(cx, "open", Instant::now(), (200, 16), None, &mut later)
            .await;
        let still = moved(bench.edge, rest, None, &later);
        if beats {
            verdict.expect(
                &name,
                still.paints <= 3,
                &format!(
                    "the Dock was drawn {} times during the rest between two beats",
                    still.paints
                ),
            );
            verdict.expect(
                &name,
                still.lift.abs() < 0.6 && still.sink < 0.6,
                "the icon is not at rest between two beats",
            );
        } else {
            verdict.expect(
                &name,
                still.paints >= 3,
                "the Dock stopped drawing an animation that never pauses",
            );
        }
        // The application is focused: attention stops, and so does the clock.
        let _ = bench.dock.update(cx, |dock, cx| {
            dock.set_attention(Vec::new());
            cx.notify();
        });
        bench.paint(cx).await;
        bench.pause(cx, 300).await;
        let before = probe::painted("open").expect("painted").paints;
        bench.pause(cx, 400).await;
        let after = probe::painted("open").expect("painted").paints;
        verdict.expect(
            &name,
            after == before,
            "the Dock goes on drawing once attention stopped",
        );
    }

    // Windows animations off: a steady mark tells attention, and nothing moves or is drawn again.
    for animation in [Attention::Bounce, Attention::Glow, Attention::Dot]
        .into_iter()
        .filter(|_| bench.hovering)
    {
        let name = format!("attention {animation:?} (animations off)");
        bench.attention.set(animation);
        bench.reduced.set(true);
        bench.reset(cx, LaunchAnimation::Bounce).await;
        for _ in 0..3 {
            bench.paint(cx).await;
        }
        let rest = probe::painted("open").expect("the icon at rest");
        let within = bench.around(rest);
        let rest_shape = bench.shape(cx, within);
        let origin = Instant::now();
        let _ = bench.dock.update(cx, |dock, cx| {
            dock.set_attention(vec!["open".into()]);
            cx.notify();
        });
        bench.pause(cx, 100).await;
        bench.paint(cx).await;
        bench.paint(cx).await;
        let mut seen = Vec::new();
        bench
            .watch(
                cx,
                "open",
                origin,
                (1_400, 16),
                Some((within, &[1_000])),
                &mut seen,
            )
            .await;
        let found = moved(bench.edge, rest, rest_shape, &seen);
        verdict.note(&name, &found, "");
        verdict.expect(
            &name,
            found.lift.abs() < 0.6 && found.sink < 0.6 && found.poses <= 1,
            &format!("the icon moves with animations off ({found:?})"),
        );
        verdict.expect(
            &name,
            found.paints <= 2,
            "the Dock is drawn again and again for a steady mark",
        );
        verdict.expect_pixels(
            &name,
            &found,
            |p| p.ring > 5,
            "no mark of the colour of the call around the icon",
        );
    }
    bench.attention.set(Attention::Glow);
    bench.reduced.set(false);
}

/// Which presentation the window is composed with.
#[derive(Clone, Copy)]
enum Provider {
    /// The kit's, which keeps the swap chain: the pixels can be read back.
    Kit,
    /// The host's own, with the window made a surface of the shell and its click-through installed,
    /// as `surface::open` does: the way the Dock reaches the screen. Its swap chain is not kept.
    Host,
}

/// Drives `scenarios` in a window created hidden and parked outside every screen.
fn run_scenarios(provider: Provider, cases: &'static [(crate::args::Edge, bool)]) -> Verdict {
    let out = Rc::new(RefCell::new(Verdict::default()));
    let sink = out.clone();
    Application::new().run(move |cx| {
        match provider {
            Provider::Kit => {
                std::mem::forget(loof_gpui_kit::presentation::register().expect("presentation"))
            }
            Provider::Host => {
                std::mem::forget(crate::presentation::register().expect("presentation"));
            }
        }
        let handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        gpui::point(px(0.), px(0.)),
                        gpui::size(px(STAGE.0), px(STAGE.1)),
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
                move |window, cx| {
                    if matches!(provider, Provider::Host) {
                        crate::native::make_shell_surface(window);
                        crate::native::install_click_through(window);
                    }
                    let dock = cx.new(|_| dock());
                    cx.new(|_| Host(dock))
                },
            )
            .expect("window");
        cx.spawn(async move |cx| {
            let dock = handle
                .read_with(cx, |host, _| host.0.clone())
                .expect("the host");
            for _ in 0..2 {
                let _ = handle.update(cx, |_, window, _| park(window, STAGE));
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
            }
            let bench = Bench {
                handle,
                dock,
                edge: crate::args::Edge::Bottom,
                apps: Rc::default(),
                told: Rc::default(),
                icons: icon_folder(),
                pixels: matches!(provider, Provider::Kit),
                hovering: true,
                attention: Cell::new(loof_style::AttentionAnimation::Glow),
                reduced: Cell::new(false),
            };
            let verdict = scenarios(bench, cx, cases).await;
            *sink.borrow_mut() = verdict;
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    std::mem::take(&mut *out.borrow_mut())
}

fn report(verdict: &Verdict) {
    for line in &verdict.log {
        eprintln!("{line}");
    }
    assert!(
        verdict.lines.is_empty(),
        "the animations do not reach the paint:\n  {}",
        verdict.lines.join("\n  ")
    );
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads what it paints"]
fn every_answer_of_the_app_response_effect_reaches_the_paint_from_the_real_input() {
    use crate::args::Edge;
    report(&run_scenarios(
        Provider::Kit,
        &[
            (Edge::Bottom, true),
            (Edge::Right, true),
            (Edge::Left, true),
            (Edge::Top, true),
            // The click does not come from the pointer on the icon: the wave does not magnify it.
            (Edge::Bottom, false),
            (Edge::Right, false),
        ],
    ));
}

#[test]
#[ignore = "opens a GPUI window outside every screen and reads what it paints"]
fn the_answers_play_in_a_window_made_a_surface_of_the_shell_with_the_presentation_of_the_host() {
    use crate::args::Edge;
    report(&run_scenarios(
        Provider::Host,
        &[(Edge::Bottom, true), (Edge::Bottom, false)],
    ));
}

// ---- The glass over the content of the Dock ----------------------------------------------
//
// The Dock is drawn in a window parked outside every screen, with the host's own presentation and
// the content bridge on (the capsule paints no colour: it is the glass that lays it). The frame GPUI
// presents is copied into a texture shared with a second Direct3D device, which runs the glass pass
// over a synthetic backdrop. What the pass drew is read back and written as pictures; nothing of the
// screen is read or shown. One test per process, under a profile of its own:
// `LOOF_PROFILE=dock-over LOOF_CONTENT_OVER_OUT=<folder> cargo test the_content_of_the_dock -- --ignored --nocapture`.

mod over {
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use loof_shell_native::SharedContent;
    use loof_shell_native::material_surface::{ContentSink, GlassOver, GlassProbeSettings};
    use loof_shell_native::offscreen_glass::{OffscreenGlass, gpu_micros};

    use super::*;

    const OUT_ENV: &str = "LOOF_CONTENT_OVER_OUT";

    /// An opaque backdrop: a colour gradient with stripes and a grid, so the lens has lines to bend.
    fn backdrop(width: u32, height: u32) -> Vec<u8> {
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
                let mut color = [
                    60.0 + 160.0 * u,
                    90.0 + 100.0 * (1.0 - v),
                    200.0 - 150.0 * u,
                ];
                if (x + y) % 40 < 3 {
                    color = [250.0, 230.0, 60.0];
                }
                if x % 64 == 0 || y % 32 == 0 {
                    color = [255.0, 255.0, 255.0];
                }
                bgra.extend_from_slice(&[color[2] as u8, color[1] as u8, color[0] as u8, 255]);
            }
        }
        bgra
    }

    /// `over` (premultiplied BGRA) laid on `under` (opaque BGRA), as RGBA.
    fn laid(under: &[u8], over: &[u8]) -> Vec<u8> {
        under
            .chunks_exact(4)
            .zip(over.chunks_exact(4))
            .flat_map(|(under, over)| {
                let keep = 255 - u32::from(over[3]);
                let mix = |at: usize| {
                    (u32::from(over[at]) + u32::from(under[at]) * keep / 255).min(255) as u8
                };
                [mix(2), mix(1), mix(0), 255]
            })
            .collect()
    }

    fn write_png(folder: &Path, name: &str, width: u32, height: u32, rgba: &[u8]) {
        let file = std::fs::File::create(folder.join(name)).expect("picture file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(rgba)
            .expect("png data");
    }

    fn mean(values: &[f64]) -> f64 {
        values.iter().sum::<f64>() / values.len().max(1) as f64
    }

    fn median(values: &[f64]) -> f64 {
        let mut sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
        sorted.get(sorted.len() / 2).copied().unwrap_or(f64::NAN)
    }

    /// The largest distance, over the three colour channels, between two pixels of BGRA images.
    fn distance(a: &[u8], b: &[u8], at: usize, channels: usize) -> i32 {
        (0..channels)
            .map(|c| (i32::from(a[at + c]) - i32::from(b[at + c])).abs())
            .max()
            .unwrap_or(0)
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
    fn the_content_of_the_dock_reaches_the_glass_through_the_bridge() {
        let out = std::path::PathBuf::from(
            std::env::var_os(OUT_ENV)
                .unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
        );
        std::fs::create_dir_all(&out).expect("output folder");
        let report = Rc::new(RefCell::new(String::new()));
        let sink_report = report.clone();
        let out_for_run = out.clone();
        Application::new().run(move |cx| {
            let report = sink_report;
            let out = out_for_run;
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(WINDOW.0), px(WINDOW.1)),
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
                        let dock = cx.new(|_| {
                            let mut dock = dock();
                            // The capsule paints no colour: a glass is over it.
                            dock.over_forced = true;
                            dock
                        });
                        cx.new(|_| Host(dock))
                    },
                )
                .expect("window");
            cx.spawn(async move |cx| {
                let dock = handle
                    .read_with(cx, |host, _| host.0.clone())
                    .expect("the host");
                for _ in 0..2 {
                    let _ = handle.update(cx, |_, window, _| park(window, WINDOW));
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
                let (hwnd, scale) = handle
                    .update(cx, |_, window, _| {
                        (
                            crate::native::hwnd_of(window).expect("hwnd") as isize,
                            window.scale_factor(),
                        )
                    })
                    .expect("window");
                // Where the glass takes the images from: the sink a material surface would give.
                let latest: Arc<Mutex<Option<SharedContent>>> = Arc::default();
                let kept = latest.clone();
                crate::content_bridge::register(
                    hwnd,
                    ContentSink::new(move |source| *kept.lock().unwrap() = source),
                );
                let _ = dock.update(cx, |dock, cx| {
                    dock.sync(entries());
                    cx.notify();
                });
                for _ in 0..4 {
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                }
                let first = crate::content_bridge::stats(hwnd);
                let mut text = String::new();
                text.push_str(&format!(
                    "scale {scale}\nbridge after 4 frames: {first:?}\n"
                ));
                assert!(first.copied >= 1, "the bridge copied nothing: {first:?}");
                // Idle: GPUI presents nothing, the bridge copies nothing.
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let idle = crate::content_bridge::stats(hwnd);
                text.push_str(&format!(
                    "after 500 ms without a frame: copied {} -> {}\n",
                    first.copied, idle.copied
                ));
                // A frame each: the bridge follows them.
                for _ in 0..10 {
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;
                }
                let after = crate::content_bridge::stats(hwnd);
                text.push_str(&format!(
                    "after 10 frames asked: copied {} -> {}, busy {}, failed {}\n",
                    idle.copied, after.copied, after.busy, after.failed
                ));
                assert_eq!(
                    idle.copied, first.copied,
                    "the bridge copied while nothing was presented"
                );
                assert_eq!(after.failed, 0, "a copy failed");

                // ---- the glass, on a second device of the same adapter -------------------------
                let (width, height) = after.size;
                text.push_str(&format!(
                    "shared texture {width}x{height}, adapter {:?}\n",
                    after.luid
                ));
                let mut glass =
                    OffscreenGlass::new(after.luid).expect("a device on the adapter of GPUI");
                text.push_str(&format!(
                    "glass device: {} {:?}\n",
                    glass.adapter, glass.luid
                ));
                let screen = backdrop(width, height);
                glass
                    .set_backdrop(&screen, width, height)
                    .expect("backdrop");
                let (capsule, radii, tint) = dock
                    .read_with(cx, |dock, _| {
                        let bounds = dock.capsule.borrow().expect("the capsule was painted");
                        let radii = dock_theme::rotated_corners(
                            dock.options.edge,
                            dock.theme.frame_radius,
                        );
                        (bounds, radii, dock.theme.background)
                    })
                    .expect("dock");
                let s = scale;
                let rect = [
                    f32::from(capsule.origin.x) * s,
                    f32::from(capsule.origin.y) * s,
                    (f32::from(capsule.origin.x) + f32::from(capsule.size.width)) * s,
                    (f32::from(capsule.origin.y) + f32::from(capsule.size.height)) * s,
                ];
                let regions = [(rect, radii.map(|radius| radius * s))];
                text.push_str(&format!(
                    "capsule {rect:?} radii {:?} tint {tint:?}\n",
                    regions[0].1
                ));
                let mut look = GlassProbeSettings::DEFAULT;
                look.blur_radius = 4.0 * s;
                look.refraction *= s;
                look.lens.depth *= s;
                look.lens.rim_width = (look.lens.rim_width * s).clamp(0.5, 6.0);
                // A glass with colour, for the tone to have something to dose.
                look.lens.saturation = 1.6;
                look.lens.light_floor = 0.15;
                let over = |lens: f32, tone: f32| GlassOver {
                    tint: [tint.r, tint.g, tint.b, tint.a],
                    content_lens: lens,
                    content_tone: tone,
                    content_on_top: false,
                };
                let source = latest.lock().unwrap().expect("a content was published");
                let size = (width, height);
                let mut quiet = look;
                quiet.lens.depth = 6.0 * s;
                let mut draw_quiet = |over: GlassOver| {
                    glass
                        .draw(size, (0.0, 0.0), &regions, quiet, Some(over), Some(source), true)
                        .expect("the pass draws")
                };
                // A narrow rim leaves the interior of the capsule to what is read there.
                let (flat_q, lens0_q, lens0_tone1_q) = (
                    draw_quiet(over(1.0, 0.0)),
                    draw_quiet(over(0.0, 0.0)),
                    draw_quiet(over(0.0, 1.0)),
                );
                let mut draw = |over: Option<GlassOver>, coverage: bool| {
                    glass
                        .draw(size, (0.0, 0.0), &regions, look, over, Some(source), coverage)
                        .expect("the pass draws")
                };
                let flat = draw(Some(over(1.0, 0.0)), true);
                let lens0 = draw(Some(over(0.0, 0.0)), true);
                let lens0_tone1 = draw(Some(over(0.0, 1.0)), true);
                let lens1_tone1 = draw(Some(over(1.0, 1.0)), true);
                let old = draw(None, false);
                let content = glass
                    .read_content()
                    .expect("the pass has a content")
                    .expect("readback");
                text.push_str(&format!("pass stats: {:?}\n", glass.shared_stats()));

                // What the pass saw is what GPUI drew.
                let opaque = content.chunks_exact(4).filter(|p| p[3] == 255).count();
                let partial = content
                    .chunks_exact(4)
                    .filter(|p| p[3] > 0 && p[3] < 255)
                    .count();
                text.push_str(&format!(
                    "content: {opaque} opaque pixels, {partial} partial\n"
                ));
                assert!(
                    opaque > 100,
                    "the content shows no icon ({opaque} opaque pixels)"
                );
                // The capsule paints no colour: away from any icon the content is empty.
                let corner = ((rect[1] as u32 + 2) * width + rect[0] as u32 + 40) as usize * 4;
                text.push_str(&format!(
                    "content pixel in the capsule, away from icons: {:?}\n",
                    &content[corner..corner + 4]
                ));

                // The pictures.
                let dark = [40u8, 40, 48, 255].repeat((width * height) as usize);
                let transparent = vec![0; screen.len()];
                write_png(&out, "backdrop.png", width, height, &laid(&screen, &transparent));
                write_png(&out, "content.png", width, height, &laid(&dark, &content));
                write_png(&out, "over-lens1-tone0.png", width, height, &laid(&screen, &flat));
                write_png(&out, "over-lens0-tone0.png", width, height, &laid(&screen, &lens0));
                write_png(
                    &out,
                    "over-lens0-tone1.png",
                    width,
                    height,
                    &laid(&screen, &lens0_tone1),
                );
                write_png(
                    &out,
                    "over-lens1-tone1.png",
                    width,
                    height,
                    &laid(&screen, &lens1_tone1),
                );
                // Today: the glass as it is, the capsule's colour over it, then the content.
                let today = {
                    let mut rgba = laid(&screen, &old);
                    let (x0, y0) = (rect[0] as u32, rect[1] as u32);
                    let (x1, y1) = (rect[2] as u32, rect[3] as u32);
                    for y in y0..y1.min(height) {
                        for x in x0..x1.min(width) {
                            let at = ((y * width + x) * 4) as usize;
                            for (c, tinted) in [tint.r, tint.g, tint.b].into_iter().enumerate() {
                                let mixed = tinted * 255.0 * tint.a
                                    + f32::from(rgba[at + c]) * (1.0 - tint.a);
                                rgba[at + c] = mixed.clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                    let bgra: Vec<u8> = rgba
                        .chunks_exact(4)
                        .flat_map(|p| [p[2], p[1], p[0], 255])
                        .collect();
                    laid(&bgra, &content)
                };
                write_png(&out, "today-glass-then-content.png", width, height, &today);

                // Lens 0 and tone 0: inside the capsule, away from its edge, an opaque pixel of the
                // content comes out as it is.
                let inner = 10.0 * s;
                let inside = |x: u32, y: u32| {
                    (x as f32) > rect[0] + inner
                        && (x as f32) < rect[2] - inner
                        && (y as f32) > rect[1] + inner
                        && (y as f32) < rect[3] - inner
                };
                let (mut checked, mut worst, mut tone_moved) = (0u32, 0i32, 0i32);
                let (mut apart, mut apart_worst) = (0u32, 0i32);
                for y in 0..height {
                    for x in 0..width {
                        let at = ((y * width + x) * 4) as usize;
                        if content[at + 3] == 255 && inside(x, y) {
                            checked += 1;
                            worst = worst.max(distance(&lens0_q, &content, at, 3));
                            tone_moved = tone_moved.max(distance(&lens0_tone1_q, &content, at, 3));
                        }
                        if inside(x, y) {
                            apart += 1;
                            apart_worst = apart_worst.max(distance(&flat_q, &lens0_q, at, 4));
                        }
                    }
                }
                text.push_str(&format!(
                    "lens 0 / tone 0: {checked} opaque interior pixels, worst distance to the content {worst}\n\
                     lens 0 / tone 1: largest move of an interior opaque pixel {tone_moved}\n\
                     lens 1 vs 0 away from the edge: worst difference {apart_worst} over {apart} pixels\n"
                ));
                assert!(checked > 100, "no interior pixel of the content to compare");
                assert!(
                    worst <= 2,
                    "the content is not left alone with lens 0 and tone 0 ({worst})"
                );
                assert!(
                    tone_moved >= 6,
                    "tone 1 changes nothing of the content ({tone_moved})"
                );
                assert!(
                    apart_worst <= 2,
                    "the lens moves the content away from the edge ({apart_worst})"
                );
                // The coverage: nothing outside the outline, the whole of it inside.
                let alpha_at = |x: f32, y: f32| {
                    flat[((y.max(0.0) as u32 * width + x.max(0.0) as u32) * 4 + 3) as usize]
                };
                let (cx0, cy0) = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
                text.push_str(&format!(
                    "coverage alpha: centre {}, above the capsule {}, left of it {}\n",
                    alpha_at(cx0, cy0),
                    alpha_at(cx0, rect[1] - 3.0),
                    alpha_at(rect[0] - 3.0, cy0)
                ));
                assert_eq!(alpha_at(cx0, cy0), 255);
                assert_eq!(alpha_at(cx0, rect[1] - 3.0), 0);
                assert_eq!(alpha_at(rect[0] - 3.0, cy0), 0);

                // ---- what a frame costs ----------------------------------------------------------
                let chain = crate::presentation::chain_of(hwnd).expect("the swap chain");
                let buffer: windows::Win32::Graphics::Direct3D11::ID3D11Texture2D =
                    unsafe { chain.GetBuffer(0) }.expect("buffer");
                let device: windows::Win32::Graphics::Direct3D11::ID3D11Device =
                    unsafe { buffer.GetDevice() }.expect("device");
                let context = unsafe { device.GetImmediateContext() }.expect("context");
                let mut bridge = crate::content_bridge::Bridge::default();
                let (mut cpu, mut gpu) = (Vec::new(), Vec::new());
                for round in 0..220 {
                    let started = Instant::now();
                    let (copied, micros) =
                        gpu_micros(&device, &context, || bridge.copy(&chain)).expect("timing");
                    let elapsed = started.elapsed().as_secs_f64() * 1e6;
                    copied.expect("copy");
                    if round >= 20 {
                        cpu.push(elapsed);
                        gpu.push(micros);
                    }
                }
                text.push_str(&format!(
                    "producer copy of {width}x{height} (AcquireSync, CopyResource, ReleaseSync): CPU median {:.0} us mean {:.0} us; GPU median {:.0} us mean {:.0} us\n",
                    median(&cpu),
                    mean(&cpu),
                    median(&gpu),
                    mean(&gpu)
                ));
                let (glass_device, glass_context) = (glass.device().clone(), glass.context().clone());
                let (mut with, mut without) = (Vec::new(), Vec::new());
                for round in 0..220u64 {
                    let new = SharedContent {
                        frame: source.frame + 1 + round,
                        ..source
                    };
                    let ((), micros) = gpu_micros(&glass_device, &glass_context, || {
                        glass
                            .draw_only(
                                size,
                                (0.0, 0.0),
                                &regions,
                                look,
                                Some(over(1.0, 0.0)),
                                Some(new),
                                false,
                            )
                            .expect("draw");
                    })
                    .expect("timing");
                    let ((), same) = gpu_micros(&glass_device, &glass_context, || {
                        glass
                            .draw_only(
                                size,
                                (0.0, 0.0),
                                &regions,
                                look,
                                Some(over(1.0, 0.0)),
                                Some(new),
                                false,
                            )
                            .expect("draw");
                    })
                    .expect("timing");
                    if round >= 20 {
                        with.push(micros);
                        without.push(same);
                    }
                }
                text.push_str(&format!(
                    "glass draw, GPU: new image to import: median {:.0} us; same image: median {:.0} us; the import is {:.0} us\n",
                    median(&with),
                    median(&without),
                    median(&with) - median(&without)
                ));
                text.push_str(&format!("pass stats at the end: {:?}\n", glass.shared_stats()));
                std::fs::write(out.join("proof.txt"), &text).expect("proof.txt");
                *report.borrow_mut() = text;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let text = report.borrow().clone();
        eprintln!("{text}");
        assert!(!text.is_empty(), "the scenario did not finish");
    }
}

// ---- The hill of the outline ----------------------------------------------------------------
//
// The same hidden window and bridge as above, with the hill forced on and the pointer held over the
// fifth application, whose neighbours the wave enlarges. `over` is the glass over the content, drawn
// by the product's own pass with the profile the Dock computed; `plain` is the capsule with no
// material, whose background and border GPUI paints as a path. One test per process:
// `LOOF_PROFILE=dock-over LOOF_CONTENT_OVER_OUT=<folder> cargo test hill_of_the_outline_over -- --ignored --nocapture`
// (and `..._plain`).

mod hill {
    use crate::material_geometry::{
        Hill, hill_window, polygon_region, region_polygon, rounded_region,
    };
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use windows::Win32::Graphics::Gdi::{DeleteObject, PtInRegion, SetWindowRgn};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
    };
    use windows::core::w;

    use loof_shell_native::SharedContent;
    use loof_shell_native::material_surface::{ContentSink, GlassOver, GlassProbeSettings};
    use loof_shell_native::offscreen_glass::OffscreenGlass;

    use super::*;

    const OUT_ENV: &str = "LOOF_CONTENT_OVER_OUT";

    fn backdrop(width: u32, height: u32) -> Vec<u8> {
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
                let mut color = [
                    60.0 + 160.0 * u,
                    90.0 + 100.0 * (1.0 - v),
                    200.0 - 150.0 * u,
                ];
                if (x + y) % 40 < 3 {
                    color = [250.0, 230.0, 60.0];
                }
                if x % 64 == 0 || y % 32 == 0 {
                    color = [255.0, 255.0, 255.0];
                }
                bgra.extend_from_slice(&[color[2] as u8, color[1] as u8, color[0] as u8, 255]);
            }
        }
        bgra
    }

    /// `over` (premultiplied BGRA) laid on `under` (opaque BGRA), as RGBA.
    fn laid(under: &[u8], over: &[u8]) -> Vec<u8> {
        under
            .chunks_exact(4)
            .zip(over.chunks_exact(4))
            .flat_map(|(under, over)| {
                let keep = 255 - u32::from(over[3]);
                let mix = |at: usize| {
                    (u32::from(over[at]) + u32::from(under[at]) * keep / 255).min(255) as u8
                };
                [mix(2), mix(1), mix(0), 255]
            })
            .collect()
    }

    /// The rows `top..bottom` of an RGBA picture, `width` wide.
    fn crop(rgba: &[u8], width: u32, top: u32, bottom: u32) -> Vec<u8> {
        rgba[(top * width * 4) as usize..(bottom * width * 4) as usize].to_vec()
    }

    fn write_png(folder: &Path, name: &str, width: u32, height: u32, rgba: &[u8]) {
        let file = std::fs::File::create(folder.join(name)).expect("picture file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(rgba)
            .expect("png data");
    }

    /// What a pointer sweep across the row asks of the window of a system material: at each
    /// position the hill of the frame gives the shape the region would have; a region is cut only when
    /// the shape in whole pixels (and the size of the window) differs from the one the window has.
    /// The cost of a cut is timed on a window that is never shown, so it is the cost of GDI and of
    /// the polygon, not DWM's.
    async fn sweep(
        cx: &mut gpui::AsyncApp,
        handle: &gpui::WindowHandle<Host>,
        dock: &Entity<Dock>,
        scale: f32,
        text: &mut String,
    ) {
        use std::time::Instant;
        let step: f32 = std::env::var("LOOF_SWEEP_STEP")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(4.0);
        let (first, last) = dock
            .update(cx, |dock, _| {
                let centers = dock.centers();
                (centers[0], centers[centers.len() - 1])
            })
            .expect("dock");
        // SAFETY: a window of a predefined class, never shown, destroyed below.
        let hidden = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                2_000,
                400,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a hidden window");
        let (mut steps, mut raised, mut cuts, mut resizes, mut vertices) = (0, 0, 0, 0, 0usize);
        // The window and the vertices of the cut the window has.
        type Shape = (Vec<i32>, Vec<(i32, i32)>);
        let mut kept: Option<Shape> = None;
        let mut costs: Vec<Duration> = Vec::new();
        let mut peak_shape: Option<(Hill, [f32; 4], [f32; 4])> = None;
        let mut x = first - 40.0;
        while x <= last + 40.0 {
            let _ = dock.update(cx, |dock, cx| dock.hover_row_at(x, cx));
            let _ = handle.update(cx, |_, window, _| window.refresh());
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let (hill, bounds, radii) = dock
                .update(cx, |dock, _| {
                    (
                        dock.hill_for_glass(scale),
                        dock.capsule.borrow().expect("the capsule was painted"),
                        dock_theme::rotated_corners(dock.options.edge, dock.theme.frame_radius),
                    )
                })
                .expect("dock");
            let rect = [
                f32::from(bounds.origin.x) * scale,
                f32::from(bounds.origin.y) * scale,
                (f32::from(bounds.origin.x) + f32::from(bounds.size.width)) * scale,
                (f32::from(bounds.origin.y) + f32::from(bounds.size.height)) * scale,
            ];
            let radii = radii.map(|radius| radius * scale);
            steps += 1;
            let build = |hill: &Option<Hill>, polygon: &mut Vec<(i32, i32)>| match hill {
                Some(hill) => {
                    let window = hill_window(hill, rect);
                    let mut scratch = Vec::new();
                    region_polygon(hill, rect, radii, window, &mut scratch, polygon);
                    window.to_vec()
                }
                None => {
                    polygon.clear();
                    rect.map(|side| side.round() as i32).to_vec()
                }
            };
            if hill.is_some() {
                raised += 1;
            }
            let mut polygon = Vec::new();
            let window = build(&hill, &mut polygon);
            vertices += polygon.len();
            let shape = (window.clone(), polygon);
            if kept.as_ref() != Some(&shape) {
                if kept.as_ref().is_some_and(|(before, _)| *before != window) {
                    resizes += 1;
                }
                cuts += 1;
                // What a cut costs: the vertices of the shape, the region, the window's SetWindowRgn.
                let started = Instant::now();
                let mut polygon = Vec::new();
                let window = build(&hill, &mut polygon);
                let region = if hill.is_some() {
                    polygon_region(&polygon)
                } else {
                    let (width, height) = (window[2] - window[0], window[3] - window[1]);
                    rounded_region(
                        0,
                        0,
                        width,
                        height,
                        radii.map(|radius| radius.round() as i32),
                    )
                };
                // SAFETY: the region is handed to the window, which owns it from here.
                assert!(unsafe { SetWindowRgn(hidden, Some(region), false) } != 0);
                costs.push(started.elapsed());
                if let Some(hill) = hill.clone()
                    && peak_shape
                        .as_ref()
                        .is_none_or(|(best, _, _)| hill.peak() > best.peak())
                {
                    peak_shape = Some((hill, rect, radii));
                }
            }
            kept = Some(shape);
            x += step;
        }
        // The same cut again and again, on the tallest hill of the sweep: a steadier figure.
        let repeated = peak_shape.map(|(hill, rect, radii)| {
            let window = hill_window(&hill, rect);
            let (mut scratch, mut polygon) = (Vec::new(), Vec::new());
            let started = Instant::now();
            for _ in 0..500 {
                region_polygon(&hill, rect, radii, window, &mut scratch, &mut polygon);
                let region = polygon_region(&polygon);
                // SAFETY: as above.
                assert!(unsafe { SetWindowRgn(hidden, Some(region), false) } != 0);
            }
            (started.elapsed() / 500, polygon.len(), hill.peak())
        });
        unsafe {
            let _ = DestroyWindow(hidden);
        }
        let total: Duration = costs.iter().sum();
        text.push_str(&format!(
            "sweep, pointer every {step} px over the row: {steps} positions, {raised} with a hill, \
             {cuts} region cuts ({resizes} change the size of the window); mean {} vertices\n",
            vertices / steps.max(1) as usize
        ));
        text.push_str(&format!(
            "cut cost on a hidden window, once each: mean {:?}, max {:?}, total {total:?}\n",
            total / costs.len().max(1) as u32,
            costs.iter().max().copied().unwrap_or_default()
        ));
        if let Some((each, vertices, peak)) = repeated {
            text.push_str(&format!(
                "the tallest hill ({peak:.0} px, {vertices} vertices), 500 cuts in a row: {each:?} each\n"
            ));
        }
    }

    /// Every material can follow the hill, whichever the Theme picks.
    #[test]
    fn every_material_follows_the_hill() {
        use loof_style::Material;
        for material in [
            Material::Off,
            Material::Wallpaper,
            Material::Blur,
            Material::CustomGlass,
            Material::Acrylic,
            Material::Thin,
            Material::Mica,
            Material::MicaAlt,
        ] {
            let mut dock = dock();
            dock.theme.material = material;
            assert!(
                dock.hill_material(),
                "{material:?} does not follow the hill"
            );
            // During the cross-fade of two materials the outline stays what it is.
            if let Some(fade) =
                crate::material_fade::MaterialFade::between(Material::Off, material, 0.5)
            {
                dock.fading = Some(fade);
                assert!(
                    !dock.hill_material(),
                    "{material:?}: the cross-fade raises the hill"
                );
            }
        }
    }

    /// `body`: with the Effect Liquid, the outline is the liquid body, shaken by an item
    /// that lands while the pointer stays over the row.
    fn run(over_glass: bool, system: bool, body: bool) {
        let out = std::path::PathBuf::from(
            std::env::var_os(OUT_ENV)
                .unwrap_or_else(|| panic!("{OUT_ENV} names the output folder")),
        );
        std::fs::create_dir_all(&out).expect("output folder");
        let name = match (system, over_glass, body) {
            (true, _, false) => "system",
            (true, _, true) => "body-system",
            (false, true, false) => "over",
            (false, true, true) => "body-over",
            (false, false, false) => "plain",
            (false, false, true) => "body-plain",
        };
        let report = Rc::new(RefCell::new(String::new()));
        let sink_report = report.clone();
        let out_for_run = out.clone();
        Application::new().run(move |cx| {
            let report = sink_report;
            let out = out_for_run;
            std::mem::forget(crate::presentation::register().expect("presentation"));
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(WINDOW.0), px(WINDOW.1)),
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
                        let dock = cx.new(|_| {
                            let mut dock = dock();
                            dock.over_forced = over_glass;
                            if system {
                                // A system material shows through the capsule's colour.
                                dock.theme.background.a = 0.45;
                            }
                            if body {
                                dock.apply_liquid(Some(crate::dock_theme::LiquidSettings {
                                    character: loof_style::DockLiquid::Water,
                                    amount: 1.,
                                    physics: loof_style::fluid::SurfaceParams::WATER,
                                    highlights: loof_style::liquid::HIGHLIGHTS_DEFAULT,
                                    wake_strength: loof_style::liquid::WAKE_DEFAULT,
                                    wake_width: loof_style::liquid::WAKE_DEFAULT,
                                }));
                            }
                            dock.force_hill(crate::dock::Magnification::default());
                            dock
                        });
                        cx.new(|_| Host(dock))
                    },
                )
                .expect("window");
            cx.spawn(async move |cx| {
                let dock = handle.read_with(cx, |host, _| host.0.clone()).expect("the host");
                for _ in 0..2 {
                    let _ = handle.update(cx, |_, window, _| park(window, WINDOW));
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                }
                let (hwnd, scale) = handle
                    .update(cx, |_, window, _| {
                        (crate::native::hwnd_of(window).expect("hwnd") as isize, window.scale_factor())
                    })
                    .expect("window");
                let latest: Arc<Mutex<Option<SharedContent>>> = Arc::default();
                let kept = latest.clone();
                crate::content_bridge::register(
                    hwnd,
                    ContentSink::new(move |source| *kept.lock().unwrap() = source),
                );
                let _ = dock.update(cx, |dock, cx| {
                    dock.sync(entries());
                    cx.notify();
                });
                for _ in 0..3 {
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                }
                let mut text = format!("variant {name}, scale {scale}\n");
                // The first frame at rest: no hill is laid.
                let rest = dock
                    .update(cx, |dock, _| dock.hill_for_glass(scale).map(|hill| hill.heights.len()))
                    .expect("dock");
                text.push_str(&format!("at rest: hill samples {rest:?}\n"));
                assert!(rest.is_none(), "a hill is laid with nothing magnified");
                let rest_content = latest.lock().unwrap().expect("a content at rest");
                // The pointer over the fifth application, or the one `LOOF_HOVER_ITEM` names (0:
                // the first, at the end of the capsule).
                let item = std::env::var("LOOF_HOVER_ITEM")
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(4);
                let _ = dock.update(cx, |dock, cx| {
                    let at = dock.centers()[item];
                    dock.hover_row_at(at, cx);
                });
                for _ in 0..4 {
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                }
                if body {
                    // An item lands on the third application: the body splashes there, and the
                    // frames that follow carry its wave along the outline and through the slab.
                    let _ = dock.update(cx, |dock, _| {
                        let capsule = dock.capsule.borrow().expect("the capsule was painted");
                        let x = dock.content_left() + dock.centers()[2] - f32::from(capsule.origin.x);
                        let stride = dock.theme.stride();
                        dock.liquid.as_mut().expect("the liquid").land(x, stride);
                    });
                    let frames: u32 = std::env::var("LOOF_BODY_FRAMES")
                        .ok()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(8);
                    for _ in 0..frames {
                        let _ = handle.update(cx, |_, window, _| window.refresh());
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                }
                let (hill, capsule, radii, tint, edge) = dock
                    .update(cx, |dock, _| {
                        let hill = dock.hill_for_glass(scale);
                        let bounds = dock.capsule.borrow().expect("the capsule was painted");
                        let radii =
                            dock_theme::rotated_corners(dock.options.edge, dock.theme.frame_radius);
                        (hill, bounds, radii, dock.theme.background, dock.options.edge)
                    })
                    .expect("dock");
                let hill = hill.expect("the magnified row raises the hill");
                let (side, heights) = (hill.edge, hill.heights.clone());
                let peak = heights.iter().copied().fold(0.0f32, f32::max);
                text.push_str(&format!(
                    "magnified: edge {edge:?} -> {side:?}, {} samples, peak {peak:.1} px physical\n",
                    heights.len()
                ));
                if body {
                    let shape = hill.body.as_ref().expect("the body is the outline");
                    let (low, high) = shape
                        .ring
                        .iter()
                        .fold((f32::MAX, f32::MIN), |(low, high), d| (low.min(*d), high.max(*d)));
                    let thick = shape.thickness.iter().fold(0f32, |most, h| most.max(h.abs()));
                    text.push_str(&format!(
                        "body: {} ring nodes from {low:.1} to {high:.1} px, {}x{} cells, thickness up to {thick:.1} px, reach {:?}\n",
                        shape.ring.len(),
                        shape.grid.0,
                        shape.grid.1,
                        shape.reach
                    ));
                }
                assert!(peak > 4.0 * scale, "the hill is not there ({peak})");
                let s = scale;
                let rect = [
                    f32::from(capsule.origin.x) * s,
                    f32::from(capsule.origin.y) * s,
                    (f32::from(capsule.origin.x) + f32::from(capsule.size.width)) * s,
                    (f32::from(capsule.origin.y) + f32::from(capsule.size.height)) * s,
                ];
                text.push_str(&format!("capsule {rect:?}\n"));
                let after = crate::content_bridge::stats(hwnd);
                let (width, height) = after.size;
                assert_eq!(after.failed, 0);
                let content_source = latest.lock().unwrap().expect("a content");
                assert!(content_source.frame > rest_content.frame, "no frame after the hover");
                let mut glass = OffscreenGlass::new(after.luid).expect("a device");
                let screen = backdrop(width, height);
                glass.set_backdrop(&screen, width, height).expect("backdrop");
                let dark = [40u8, 40, 48, 255].repeat((width * height) as usize);
                let size = (width, height);
                let regions = [(rect, radii.map(|radius| radius * s))];
                // The content as GPUI painted it: with a plain background it is the whole Dock.
                let seed = GlassOver {
                    tint: [0.0; 4],
                    content_lens: 0.0,
                    content_tone: 0.0,
                    content_on_top: false,
                };
                let _ = glass
                    .draw(size, (0.0, 0.0), &regions, GlassProbeSettings::DEFAULT, Some(seed), Some(content_source), false)
                    .expect("seed the content");
                let content = glass.read_content().expect("a content").expect("readback");
                let crop_top = (rect[1] - 70.0 * s).max(0.0) as u32;
                let crop_bottom = ((rect[3] + 12.0 * s) as u32).min(height);
                write_png(
                    &out,
                    &format!("{name}-content.png"),
                    width,
                    crop_bottom - crop_top,
                    &crop(&laid(&dark, &content), width, crop_top, crop_bottom),
                );
                write_png(
                    &out,
                    &format!("{name}-content-on-backdrop.png"),
                    width,
                    crop_bottom - crop_top,
                    &crop(&laid(&screen, &content), width, crop_top, crop_bottom),
                );
                if system {
                    // The windows of the system materials are cut along the same hill: the
                    // region the product hands to the window, drawn here as a stand-in backdrop
                    // (Acrylic itself is drawn by DWM and cannot be read in-process), with the
                    // Dock's own content over it: its background and its border painted as a path.
                    let side_hill = hill.clone();
                    let radii_px = radii.map(|radius| radius * s);
                    let window = hill_window(&side_hill, rect);
                    let (mut scratch, mut polygon) = (Vec::new(), Vec::new());
                    region_polygon(&side_hill, rect, radii_px, window, &mut scratch, &mut polygon);
                    let region = polygon_region(&polygon);
                    assert!(!region.is_invalid(), "GDI refused the region");
                    text.push_str(&format!(
                        "window {window:?} (capsule {rect:?}), {} vertices\n",
                        polygon.len()
                    ));
                    let mut stand_in = screen.clone();
                    let mut in_region = 0usize;
                    for y in window[1].max(0)..window[3].min(height as i32) {
                        for x in window[0].max(0)..window[2].min(width as i32) {
                            if unsafe { PtInRegion(region, x - window[0], y - window[1]) }.as_bool() {
                                in_region += 1;
                                let at = ((y as u32 * width + x as u32) * 4) as usize;
                                stand_in[at..at + 4].copy_from_slice(&[120, 200, 40, 255]);
                            }
                        }
                    }
                    unsafe {
                        let _ = DeleteObject(region.into());
                    }
                    text.push_str(&format!("{in_region} pixels in the region\n"));
                    let backdrop_only = crop(&{
                        let rgba: Vec<u8> = stand_in
                            .chunks_exact(4)
                            .flat_map(|p| [p[2], p[1], p[0], 255])
                            .collect();
                        rgba
                    }, width, crop_top, crop_bottom);
                    write_png(&out, &format!("{name}-region-only.png"), width, crop_bottom - crop_top, &backdrop_only);
                    let composed = laid(&stand_in, &content);
                    write_png(
                        &out,
                        &format!("{name}-region-with-content.png"),
                        width,
                        crop_bottom - crop_top,
                        &crop(&composed, width, crop_top, crop_bottom),
                    );
                    // The flank of the hill, at 6x: the staircase of the region against the ring.
                    let peak_x = heights
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .map(|(index, _)| {
                            rect[0] + (rect[2] - rect[0]) * (index as f32 + 0.5) / heights.len() as f32
                        })
                        .expect("a peak") as i32;
                    let (zoom_left, zoom_top, zoom_width, zoom_height, zoom) =
                        ((peak_x - 90).max(0) as u32, (rect[1] - peak - 6.0).max(0.0) as u32, 100u32, 56u32, 6u32);
                    let mut zoomed = Vec::with_capacity((zoom_width * zoom * zoom_height * zoom * 4) as usize);
                    for y in 0..zoom_height * zoom {
                        for x in 0..zoom_width * zoom {
                            let at = (((zoom_top + y / zoom) * width + zoom_left + x / zoom) * 4) as usize;
                            zoomed.extend_from_slice(&composed[at..at + 4]);
                        }
                    }
                    write_png(&out, &format!("{name}-flank-6x.png"), zoom_width * zoom, zoom_height * zoom, &zoomed);
                    sweep(cx, &handle, &dock, s, &mut text).await;
                }
                if over_glass {
                    let mut look = GlassProbeSettings::DEFAULT;
                    look.blur_radius = 4.0 * s;
                    look.refraction *= s;
                    look.lens.depth *= s;
                    look.lens.rim_width = (look.lens.rim_width * s).clamp(0.5, 6.0);
                    look.lens.saturation = 1.6;
                    look.lens.light_floor = 0.15;
                    let over = GlassOver {
                        tint: [tint.r, tint.g, tint.b, tint.a],
                        content_lens: 1.0,
                        content_tone: 0.0,
                        content_on_top: false,
                    };
                    glass.set_hill(None);
                    let flat = glass
                        .draw(size, (0.0, 0.0), &regions, look, Some(over), Some(content_source), true)
                        .expect("flat");
                    match &hill.body {
                        Some(shape) => glass.set_body(Some((shape.clone(), side))),
                        None => glass.set_hill(Some((heights.clone(), side))),
                    }
                    let raised = glass
                        .draw(size, (0.0, 0.0), &regions, look, Some(over), Some(content_source), true)
                        .expect("raised");
                    for (file, picture) in [("without-hill", &flat), ("with-hill", &raised)] {
                        write_png(
                            &out,
                            &format!("{name}-{file}.png"),
                            width,
                            crop_bottom - crop_top,
                            &crop(&laid(&screen, picture), width, crop_top, crop_bottom),
                        );
                    }
                    // The coverage above the resting edge: the hill is cut by the shader's alpha.
                    let alpha = |x: f32, y: f32| raised[((y as u32 * width + x as u32) * 4 + 3) as usize];
                    let xs = heights
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.total_cmp(b.1))
                        .map(|(index, _)| {
                            rect[0] + (rect[2] - rect[0]) * (index as f32 + 0.5) / heights.len() as f32
                        })
                        .expect("a peak");
                    let above = rect[1] - peak * 0.5;
                    text.push_str(&format!(
                        "coverage alpha at the peak ({xs:.0}, {above:.0}): raised {}, flat {}\n",
                        alpha(xs, above),
                        flat[((above as u32 * width + xs as u32) * 4 + 3) as usize]
                    ));
                    assert!(alpha(xs, above) > 200, "the glass does not rise over the icon");
                    assert_eq!(flat[((above as u32 * width + xs as u32) * 4 + 3) as usize], 0);
                }
                std::fs::write(out.join(format!("proof-{name}.txt")), &text).expect("proof");
                *report.borrow_mut() = text;
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        let text = report.borrow().clone();
        eprintln!("{text}");
        assert!(!text.is_empty(), "the scenario did not finish");
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
    fn hill_of_the_outline_over_the_glass() {
        run(true, false, false);
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
    fn hill_of_the_outline_plain_background() {
        run(false, false, false);
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
    fn hill_of_the_outline_system_material_regions() {
        run(false, true, false);
    }

    // The liquid body: the same three, with the Effect Liquid on and an item that lands.
    // `LOOF_PROFILE=dock-over LOOF_CONTENT_OVER_OUT=<folder> cargo test liquid_body_over -- --ignored`

    #[test]
    #[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
    fn liquid_body_over_the_glass() {
        run(true, false, true);
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
    fn liquid_body_plain_background() {
        run(false, false, true);
    }

    #[test]
    #[ignore = "opens a GPUI window outside every screen; needs LOOF_CONTENT_OVER_OUT, one per process"]
    fn liquid_body_system_material_regions() {
        run(false, true, true);
    }
}

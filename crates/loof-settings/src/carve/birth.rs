//! Entering and leaving Carve: the sweep, the birth, the exit, `H`.
//!
//! Calling Carve (`Carve this …`, the tray icon, the Launcher) plays a **sweep** over the desktop, and
//! at the same time the editor is **born** from the call point: the window never waits for the sweep,
//! which goes on around it. The sweep is the shell's (the host draws and times it:
//! [`Shell::send_entry_sweep`] asks for it); the birth is this window's. Leaving returns to the call point in 240 ms; `H` withdraws in place
//! and comes back in place, without a sweep. Under reduced motion nothing moves: the window shows and
//! hides at once, and the sweep is still asked for (the shell draws only the quiet outline then).
//!
//! The technique is the one a spike measured: the window keeps its
//! final rectangle and its content is scaled and faded by the **compositor** ([`presentation::
//! animate_pose`]), about the point of the window nearest to the call point. One commit starts it;
//! nothing runs on the UI thread while it plays, and nothing times at idle: the only timers are the
//! ones of a motion in progress.
//!
//! **Assumed choices (owner, Nov 12), not decided in the mockup:** the scale pivots on the point of
//! the window nearest to the call point and the window does not travel ([`pivot_in`]); the call
//! point of the Launcher is its computed centre (`loof-core`, `control_tray::launcher_centre`: centred
//! across the work area, a share of the way down), not read from a window, because the Launcher is a
//! window of the shell that Settings cannot query.
//!
//! The scaled content has the rounded corners of the window: the compositor clips it to the
//! rectangle it has at each instant, with DWM's radius ([`rounding_of`]), and the clip is taken off
//! once the motion has settled. This was **not seen** (DirectComposition has no readback): the calls
//! succeed and the geometry is tested.
//!
//! The constants are the owner's,
//! one [`Spec`], the names of the
//! mockup's `CarveEntrySpec`. The pure parts (the path of a motion, the pivot, the outline asked of the
//! shell) are tested; the Win32 parts are exercised by `mode_selftest`.

use std::time::{Duration, Instant};

use gpui::{AsyncApp, Context, WindowHandle};
use loof_gpui_kit::pose::Bezier;
use loof_gpui_kit::presentation::{self, Mark, PoseMotion, Rounding};
use loof_gpui_kit::tokens::tokens;
use loof_settings_model::carve::Object;
use loof_settings_model::nav::ObjectKind;
use serde_json::{Value, json};

use crate::app::Shell;
use crate::frame::{Mode, Placement, Show};
use crate::mode::{hide, switch_placed};
use crate::motion::reduced_motion;

/// The durations, curves and sizes of the entry (the mockup's `CarveEntrySpec`). The sweep's own
/// numbers (duration, stroke, order) are the host's.
pub(crate) struct Spec {
    pub birth_ms: f32,
    /// `emphasized` ("Soft landing") of Popup motion.
    pub birth_ease: Bezier,
    /// The scale the editor is born at.
    pub birth_scale_from: f32,
    /// The share of `birth_ms` the opacity takes.
    pub birth_fade_share: f32,
    /// The origin mark, in logical pixels, its halo, and how long it lives.
    pub origin_dot_px: u32,
    pub origin_halo_px: u32,
    pub origin_dot_ms: f32,
    /// `H`: withdrawing, coming back, and the scale it withdraws to.
    pub hide_ms: f32,
    pub show_ms: f32,
    pub hide_scale: f32,
    /// Leaving, shorter than the birth; `accelerate` ("Speed up") of Popup motion.
    pub exit_ms: f32,
    pub exit_ease: Bezier,
}

pub(crate) const SPEC: Spec = Spec {
    birth_ms: 420.,
    birth_ease: Bezier([0.2, 0.8, 0.2, 1.]),
    birth_scale_from: 0.6,
    birth_fade_share: 0.5,
    origin_dot_px: 10,
    origin_halo_px: 1,
    origin_dot_ms: 240.,
    hide_ms: 160.,
    show_ms: 200.,
    hide_scale: 0.97,
    exit_ms: 240.,
    exit_ease: Bezier([0.4, 0., 1., 1.]),
};

/// How long a motion is waited for beyond its own duration before the window is hidden or the flow
/// moves on: the compositor starts at the commit, the timer a moment after.
const SETTLE_MARGIN_MS: u64 = 24;

/// How the window comes to be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entrance {
    /// Not an entry: the window is shown (or stays) as it is.
    None,
    /// A call: the sweep, then the birth from the call point.
    Call,
    /// `H` undone: back in place, no sweep.
    Return,
}

/// One motion of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Birth,
    Exit,
    Withdraw,
    Return,
}

/// How Carve goes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dismissal {
    /// Leaving: back to the call point.
    Exit,
    /// `H`: withdrawn in place, still open.
    Withdraw,
}

impl Dismissal {
    fn shape(self) -> Shape {
        match self {
            Self::Exit => Shape::Exit,
            Self::Withdraw => Shape::Withdraw,
        }
    }
}

impl Shape {
    /// The motion, `pivot` being the fixed point of the scale in pixels of the window.
    pub(crate) fn motion(self, pivot: (f32, f32)) -> PoseMotion {
        let spec = &SPEC;
        match self {
            Self::Birth => PoseMotion {
                pivot,
                duration_ms: spec.birth_ms,
                ease: spec.birth_ease,
                scale: (spec.birth_scale_from, 1.),
                opacity: (0., 1.),
                opacity_share: spec.birth_fade_share,
                rounding: None,
            },
            Self::Exit => PoseMotion {
                pivot,
                duration_ms: spec.exit_ms,
                ease: spec.exit_ease,
                scale: (1., spec.birth_scale_from),
                opacity: (1., 0.),
                opacity_share: 1.,
                rounding: None,
            },
            Self::Withdraw => PoseMotion {
                pivot,
                duration_ms: spec.hide_ms,
                ease: spec.exit_ease,
                scale: (1., spec.hide_scale),
                opacity: (1., 0.),
                opacity_share: 1.,
                rounding: None,
            },
            Self::Return => PoseMotion {
                pivot,
                duration_ms: spec.show_ms,
                ease: spec.birth_ease,
                scale: (spec.hide_scale, 1.),
                opacity: (0., 1.),
                opacity_share: 1.,
                rounding: None,
            },
        }
    }

    /// The pose the window is in before it shows, invisible: where the motion starts.
    pub(crate) fn start_scale(self) -> f32 {
        self.motion((0., 0.)).scale.0
    }

    /// How long the motion lasts, in milliseconds.
    pub(crate) fn duration_ms(self) -> f32 {
        self.motion((0., 0.)).duration_ms
    }
}

/// The scale and the opacity of `motion` `at_ms` after it started, as the compositor shows them:
/// the ease along the duration for the scale, along its share for the opacity, the end value held.
#[cfg(test)]
pub(crate) fn sample(motion: &PoseMotion, at_ms: f32) -> (f32, f32) {
    let along = |from: f32, to: f32, span_ms: f32| {
        let x = if span_ms <= 0. { 1. } else { at_ms / span_ms };
        from + (to - from) * motion.ease.at(x.clamp(0., 1.))
    };
    (
        along(motion.scale.0, motion.scale.1, motion.duration_ms),
        along(
            motion.opacity.0,
            motion.opacity.1,
            motion.duration_ms * motion.opacity_share.clamp(0.01, 1.),
        ),
    )
}

/// The corner radius DWM gives the compact window (`DWMWCP_ROUND`, `frame.rs`) at 96 dpi, in pixels:
/// Windows 11's round preference. It scales with the DPI.
const DWM_ROUND_RADIUS_PX: f32 = 8.;

/// The rounded clip that follows the scaled content: the window's rectangle `window`
/// (`[left, top, right, bottom]`) with the DWM radius at `scale` (the DPI scale of the window), so
/// the scaled content has the corners DWM gives the window itself.
pub(crate) fn rounding_of(window: [i32; 4], scale: f32) -> Rounding {
    Rounding {
        size: (
            (window[2] - window[0]) as f32,
            (window[3] - window[1]) as f32,
        ),
        radius: DWM_ROUND_RADIUS_PX * scale,
    }
}

/// The point of `window` (`[left, top, right, bottom]`) nearest to `point`, in pixels of the window:
/// the fixed point of the scale.
///
/// **Assumed choice (owner, Nov 12):** the window does not travel from the call point to its place,
/// it grows about the point of its rectangle nearest to the call point (only a window move could
/// travel, and a move of an opaque window cannot be smooth). The window clips what the compositor
/// draws, so a pivot inside it
/// keeps the scaled content inside it.
pub(crate) fn pivot_in(window: [i32; 4], point: (i32, i32)) -> (f32, f32) {
    (
        (point.0.clamp(window[0], window[2]) - window[0]) as f32,
        (point.1.clamp(window[1], window[3]) - window[1]) as f32,
    )
}

/// The middle of the window, in its own pixels: the pivot of `H`.
pub(crate) fn middle_of(window: [i32; 4]) -> (f32, f32) {
    (
        (window[2] - window[0]) as f32 / 2.,
        (window[3] - window[1]) as f32 / 2.,
    )
}

/// Where the origin mark (`outer` pixels across, halo included) is centred: on the pivot, kept
/// whole inside a window of `size`.
pub(crate) fn mark_centre(size: (f32, f32), pivot: (f32, f32), outer: f32) -> (f32, f32) {
    let half = outer / 2.;
    (
        pivot.0.clamp(half, (size.0 - half).max(half)),
        pivot.1.clamp(half, (size.1 - half).max(half)),
    )
}

/// How the window is shown, from where it stands: a reveal (the window is hidden) or a leave still
/// playing (`exiting`) is an entry; it is the return of `H` when `H` hid it.
pub(crate) fn entrance_for(
    compact: bool,
    revealing: bool,
    exiting: bool,
    hidden_by_h: bool,
) -> Entrance {
    if !compact || !(revealing || exiting) {
        Entrance::None
    } else if hidden_by_h {
        Entrance::Return
    } else {
        Entrance::Call
    }
}

/// What the shell is asked to outline when Carve opens: the objects it edits, none at Carve's root.
/// `(node, instance)` in the words of `settings.pick.sweep`.
pub(crate) fn outline_of(object: &Object) -> Vec<(&'static str, Option<String>)> {
    let node = |kind: ObjectKind| match kind {
        ObjectKind::StatusBar => "bar",
        ObjectKind::Dock => "dock",
    };
    match object {
        Object::Type { kind } => vec![(node(*kind), None)],
        Object::Instance { kind, name } => vec![(node(*kind), Some(name.clone()))],
        Object::Module { kind, instance, .. } => vec![(node(*kind), Some(instance.clone()))],
        _ => Vec::new(),
    }
}

/// Parameters of `settings.pick.sweep` as the host reads them: `{ accent?, calling?, outline? }`.
/// **At merge, switch to the `loof_ipc::pick` types** (`PickEvent::Sweep` with the extended fields);
/// the JSON is the same.
pub(crate) fn sweep_params(
    accent: &str,
    calling: Option<(i32, i32)>,
    outline: &[(&'static str, Option<String>)],
) -> Value {
    let mut params = json!({ "accent": accent });
    if let Some((x, y)) = calling {
        params["calling"] = json!({ "x": x, "y": y });
    }
    if !outline.is_empty() {
        params["outline"] = Value::Array(
            outline
                .iter()
                .take(32)
                .map(|(node, instance)| match instance {
                    Some(instance) => json!({ "node": node, "instance": instance }),
                    None => json!({ "node": node }),
                })
                .collect(),
        );
    }
    params
}

/// `settings.pick.sweep` and `settings.pick.quiet`, the shell's contract (`loof_ipc::pick`).
const SWEEP_METHOD: &str = loof_ipc::pick::method::SWEEP;
const QUIET_METHOD: &str = loof_ipc::pick::method::QUIET;

/// How long a sweep request may wait for the core link before it is dropped. A cold start (`--carve`
/// from the Dock menu) joins the core in a few hundred milliseconds; the birth lasts 420 ms and the
/// sweep 280 ms, so a link that comes up after 2 s finds the entry long over and a late sweep would
/// outline the desktop for nothing.
pub(crate) const SWEEP_STALE: Duration = Duration::from_secs(2);

/// The sweep request that found no core link (Settings started cold): only the latest one is kept
/// (a newer entry replaces it), replayed once when the link comes up, dropped when too old.
/// Pure: the clock is given, so it is tested without a core.
#[derive(Debug, Default)]
pub(crate) struct PendingSweep {
    held: Option<(Value, Instant)>,
}

impl PendingSweep {
    /// A request at `now`. Returns the params to send now (the link is up), or keeps them.
    pub(crate) fn submit(&mut self, linked: bool, params: Value, now: Instant) -> Option<Value> {
        if linked {
            // Sent at once: nothing older may be replayed after it.
            self.held = None;
            Some(params)
        } else {
            self.held = Some((params, now));
            None
        }
    }

    /// The link came up at `now`: the request still fresh, once; `None` when nothing waits or it is
    /// stale (then it is forgotten, as a replay is).
    pub(crate) fn on_link(&mut self, now: Instant) -> Option<Value> {
        let (params, at) = self.held.take()?;
        (now.saturating_duration_since(at) <= SWEEP_STALE).then_some(params)
    }

    /// Whether a request waits.
    pub(crate) fn is_waiting(&self) -> bool {
        self.held.is_some()
    }
}

/// What Carve remembers of how it came and where it was called from.
#[derive(Debug, Default)]
pub(crate) struct Entry {
    /// The sweep waiting for the core link (cold start).
    pending_sweep: PendingSweep,
    /// `H` hid the window: the next reveal is a return in place, without a sweep.
    pub(crate) hidden_by_h: bool,
    /// The column's `-` minimized the window: its outline comes back when it is shown again.
    pub(crate) minimized: bool,
    /// Leaving is playing: the window is still shown, and going.
    pub(crate) exiting: bool,
    /// Where Carve was called from, in physical pixels: the exit goes back there.
    pub(crate) call: Option<(i32, i32)>,
    /// Each entry and each leave takes a new number; a motion that finds another number has been
    /// replaced by a later request and stops (the last request wins).
    epoch: u64,
    /// What the host was last told about the quiet outline and the tray's dot.
    quiet_sent: Option<bool>,
    /// The host holds the outline of the object edited (a `Sweep` set it up) and the page Carve is
    /// the one shown: the full window asks for it when the page appears
    /// ([`Shell::outline_the_page`]) and takes it back when another page replaces it.
    pub(crate) swept: bool,
    /// The desktop has welcomed this call of Settings with its sweep: coming back to the page Carve
    /// from another page only shows the quiet outline again, without the sweep. A new call
    /// from the desktop, a leave and a lost link forget it.
    pub(crate) welcomed: bool,
    /// The object the host was last told to bring out (`Focus`).
    pub(crate) focus_sent: Option<loof_ipc::pick::PickEvent>,
    /// The page whose eye was turned off (`Hidden as usual`): what hides then hides as usual.
    /// Another page, or the same one opened again, holds it in view again.
    pub(crate) released: Option<loof_settings_model::carve::Object>,
    /// The sample the host was last told to hold open (`Sample`).
    pub(crate) sample_sent: Option<loof_ipc::pick::PickEvent>,
    /// What the host last answered: whether it can show a sample of that kind.
    pub(crate) sampled: Option<(loof_ipc::pick::SampleKind, bool)>,
    dot_sent: bool,
    /// Motions played since the process started, for the self-test.
    pub(crate) played: u32,
}

impl Entry {
    pub(crate) fn next_epoch(&mut self) -> u64 {
        self.epoch += 1;
        self.epoch
    }

    /// The number of the entry or leave in charge now.
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(crate) fn is_current(&self, epoch: u64) -> bool {
        self.epoch == epoch
    }

    /// What the host was last told about the quiet outline: shown, hidden, or nothing yet.
    pub(crate) fn quiet_shown(&self) -> Option<bool> {
        self.quiet_sent
    }
}

/// An entry the shell has decided on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plan {
    pub entrance: Entrance,
    /// The call point, frozen when the request came in.
    pub call: (i32, i32),
}

impl Shell {
    /// Asks the shell for the sweep that welcomes Carve: every Status bar and Dock outlined once, the
    /// calling screen first, in the Theme's `primary-300`; then the quiet outline stays around the
    /// edited object. The one place the sweep is requested: the host times and draws it.
    ///
    /// `calling` is the call point, `outline` the edited object. Not sent on `H`'s return.
    pub(crate) fn send_entry_sweep(&mut self, calling: Option<(i32, i32)>, cx: &mut Context<Self>) {
        let accent = crate::pick::accent_hex(tokens(cx).palette.primary_300);
        let outline = outline_of(self.carve.selection().object());
        let params = sweep_params(&accent, calling, &outline);
        self.carve.entry.quiet_sent = Some(true);
        self.carve.entry.swept = true;
        self.carve.entry.welcomed = true;
        // Offline there is no core to wait for: the call fails as it always did.
        let linked =
            crate::offline::is_offline() || self.conn.link == crate::model::Link::Connected;
        if let Some(params) = self
            .carve
            .entry
            .pending_sweep
            .submit(linked, params, Instant::now())
        {
            self.core_command(SWEEP_METHOD, params, cx);
        }
    }

    /// The core link came up: replays the sweep that was asked for before it (once, and only if it
    /// is still fresh, [`SWEEP_STALE`]).
    pub(crate) fn replay_entry_sweep(&mut self, cx: &mut Context<Self>) {
        let waiting = self.carve.entry.pending_sweep.is_waiting();
        match self.carve.entry.pending_sweep.on_link(Instant::now()) {
            Some(params) => self.core_command(SWEEP_METHOD, params, cx),
            // Too late: the host holds nothing, and the next entry asks again.
            None if waiting => {
                self.carve.entry.quiet_sent = None;
                self.carve.entry.swept = false;
                self.carve.entry.welcomed = false;
            }
            None => {}
        }
    }

    /// The page Carve of the full window has just appeared (the desktop called it in that form, or
    /// the sidebar came back to it): the desktop welcomes it as it welcomes the column, and the
    /// quiet outline stays around the object edited for as long as the page is shown, whatever the
    /// form. Nothing when the host already holds it (the column's sweep, or this one); `Compare`
    /// and the end of the page take it away and give it back ([`Shell::set_quiet_outline`]).
    pub(crate) fn outline_the_page(&mut self, cx: &mut Context<Self>) {
        if self.carve.entry.swept || !self.frame.is_visible() {
            return;
        }
        // The sidebar came back to the page: the outline returns, the sweep does not play again.
        if self.carve.entry.welcomed {
            self.carve.entry.swept = true;
            self.set_quiet_outline(true, cx);
            return;
        }
        self.send_entry_sweep(None, cx);
    }

    /// The quiet outline shows (`true`) or goes (`false`): off while `Compare` is held, while `H`
    /// minimizes the column and when Carve is left. Nothing is sent when the host already knows.
    pub(crate) fn set_quiet_outline(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.carve.entry.quiet_sent == Some(visible) {
            return;
        }
        self.carve.entry.quiet_sent = Some(visible);
        self.core_command(QUIET_METHOD, json!({ "visible": visible }), cx);
    }

    /// The tray icon carries a `warn` dot while the editor is hidden by `H` with a draft pending.
    /// Called whenever one of the three can have changed.
    pub(crate) fn sync_tray_dot(&mut self, cx: &mut Context<Self>) {
        let wanted = self.carve.entry.hidden_by_h && self.settings.has_pending_changes();
        if wanted == self.carve.entry.dot_sent {
            return;
        }
        self.carve.entry.dot_sent = wanted;
        let warn = tokens(cx).palette.warn;
        let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
        let hidden = loof_ipc::carve::Hidden {
            hidden: wanted,
            color: Some([byte(warn.r), byte(warn.g), byte(warn.b)]),
        };
        self.core_command(
            loof_ipc::settings::method::CARVE_HIDDEN,
            hidden.to_params(),
            cx,
        );
    }

    /// A command to the core that nothing waits for: a refusal or a lost connection is logged.
    fn core_command(&mut self, method: &'static str, params: Value, cx: &mut Context<Self>) {
        let call = self.client.call(method, params);
        cx.spawn(async move |_, _| {
            if let Err(error) = call.await {
                eprintln!("[loof-settings] {method}: {error}");
            }
        })
        .detach();
    }

    /// Decides how a request for `mode` shows the window, and records it: the entrance, the call
    /// point (frozen now, so the cursor moving during the sweep changes nothing), and a new epoch.
    /// `placement` gains the frozen call point as its anchor when it had none.
    pub(crate) fn plan_entry(
        &mut self,
        mode: Mode,
        show: Show,
        placement: &mut Option<Placement>,
        cx: &mut Context<Self>,
    ) -> Option<Plan> {
        if mode == Mode::Full {
            // Full Settings is not Carve: nothing of an `H` outlives it, and no object of the
            // desktop is brought out for it.
            self.release_focus(cx);
            self.carve.entry.hidden_by_h = false;
            // A new call from the desktop: its page Carve, when it shows, is welcomed again.
            self.carve.entry.welcomed = false;
            self.sync_tray_dot(cx);
            return None;
        }
        let entry = &self.carve.entry;
        let entrance = entrance_for(true, show == Show::Reveal, entry.exiting, entry.hidden_by_h);
        let call_requested = placement.is_some() || show == Show::Reveal;
        if entrance == Entrance::None && !call_requested {
            return None;
        }
        let call = placement
            .and_then(|placement| placement.anchor.map(|anchor| (anchor.x, anchor.y)))
            .or_else(crate::frame::cursor_position)
            .unwrap_or((0, 0));
        if entrance != Entrance::Return
            && let Some(placement) = placement.as_mut()
            && placement.anchor.is_none()
        {
            placement.anchor = Some(loof_ipc::system::Anchor {
                x: call.0,
                y: call.1,
            });
        }
        // A sweep for every call, shown or hidden; not for the return of `H`.
        if entrance != Entrance::Return {
            self.send_entry_sweep(Some(call), cx);
        }
        let entry = &mut self.carve.entry;
        // A leave still playing finds another number and keeps the window.
        entry.next_epoch();
        entry.exiting = false;
        if entrance == Entrance::Return {
            entry.hidden_by_h = false;
            self.set_quiet_outline(true, cx);
            self.carve.entry.swept = true;
            self.sync_tray_dot(cx);
        } else {
            entry.hidden_by_h = false;
            entry.call = Some(call);
            self.sync_tray_dot(cx);
        }
        (entrance != Entrance::None).then_some(Plan { entrance, call })
    }

    /// Carve goes away: back to the call point (`Exit`), or withdrawn in place (`Withdraw`, `H`). The
    /// window hides when the motion ends; the process stays.
    pub(crate) fn dismiss(&mut self, how: Dismissal, cx: &mut Context<Self>) {
        self.obj_manage_discard(cx);
        self.end_tier_preview(cx);
        let Some(handle) = self.window.downcast::<Shell>() else {
            return;
        };
        let entry = &mut self.carve.entry;
        let epoch = entry.next_epoch();
        match how {
            Dismissal::Exit => entry.exiting = true,
            Dismissal::Withdraw => entry.hidden_by_h = true,
        }
        let call = entry.call;
        // The object brought out goes with the window.
        self.release_focus(cx);
        self.set_quiet_outline(false, cx);
        // Going: the outline is not the page's any more, the next entry asks for it again.
        self.carve.entry.swept = how == Dismissal::Withdraw;
        self.carve.entry.welcomed = how == Dismissal::Withdraw;
        self.sync_tray_dot(cx);
        cx.spawn(async move |_, cx| leave(handle, how, call, epoch, cx).await)
            .detach();
    }
}

/// The reveal of an entry: the window shows invisible at its place and the compositor grows it, at
/// once, while the host plays the sweep. Nothing here runs inside a borrow of the application (`Frame::apply`).
pub(crate) async fn enter(
    handle: WindowHandle<Shell>,
    show: Show,
    raise: bool,
    placement: Option<Placement>,
    plan: Plan,
    cx: &mut AsyncApp,
) {
    let reduced = reduced_motion();
    let (hwnd, epoch) = handle
        .update(cx, |shell, _, _| {
            (shell.frame.hwnd(), shell.carve.entry.epoch())
        })
        .map_or((None, 0), |(hwnd, epoch)| (Some(hwnd), epoch));
    let shape = match plan.entrance {
        Entrance::Return => Shape::Return,
        _ => Shape::Birth,
    };
    // The window's first image must be the invisible pose, so it is set before the window shows.
    let posed = match (hwnd, reduced) {
        (Some(hwnd), false) => {
            match presentation::set_pose(hwnd, (0., 0.), shape.start_scale(), 0.) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!("[loof-settings] birth: no motion ({error})");
                    false
                }
            }
        }
        _ => false,
    };
    // Without the motion (reduced, or refused), the window shows as it is drawn.
    if let (Some(hwnd), false, Show::Reveal) = (hwnd, posed, show) {
        crate::presentation::settle_pose_before_reveal(hwnd);
    }
    switch_placed(handle, Mode::Compact, show, raise, placement, cx);
    let Some(hwnd) = hwnd.filter(|_| posed) else {
        return;
    };
    // Where the window landed decides the pivot; the colours of the mark come from the Theme.
    let Ok((rect, scale, ink, halo)) = handle.update(cx, |shell, _, cx| {
        let palette = &tokens(cx).palette;
        let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
        let rgb = |color: gpui::Rgba| [byte(color.r), byte(color.g), byte(color.b)];
        (
            shell.frame.rect(),
            shell.frame.scale(),
            rgb(palette.primary_300),
            rgb(palette.bg),
        )
    }) else {
        return;
    };
    let Some(rect) = rect else {
        // The window showed in the invisible pose and no motion will grow it: it shows as it is
        // drawn, never its frame alone.
        let reset = presentation::set_pose(hwnd, (0., 0.), 1., 1.);
        presentation::report_incident(
            hwnd,
            "birth_without_rectangle",
            format!(
                "no window rectangle for the birth; put back as drawn: {}",
                match reset {
                    Ok(()) => "ok".to_owned(),
                    Err(error) => format!("failed, {error}"),
                }
            ),
        );
        return;
    };
    let pivot = match shape {
        Shape::Return => middle_of(rect),
        _ => pivot_in(rect, plan.call),
    };
    let mut motion = shape.motion(pivot);
    motion.rounding = Some(rounding_of(rect, scale));
    if let Err(error) = presentation::animate_pose(hwnd, &motion) {
        eprintln!("[loof-settings] birth: no motion ({error})");
        let _ = presentation::set_pose(hwnd, pivot, 1., 1.);
        return;
    }
    // The rounded clip is the window's own rectangle once the motion is over: off, unless another
    // entry or leave has taken over (its motion decides the clip then).
    let settle = Duration::from_millis(shape.duration_ms() as u64 + SETTLE_MARGIN_MS);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(settle).await;
        let current = handle
            .update(cx, |shell, _, _| shell.carve.entry.is_current(epoch))
            .unwrap_or(false);
        if current {
            let _ = presentation::clear_rounding(hwnd);
        }
    })
    .detach();
    let _ = handle.update(cx, |shell, _, _| shell.carve.entry.played += 1);
    if shape == Shape::Birth {
        // The mark sits where the editor grows from, as near the call point as the window allows.
        let diameter = (SPEC.origin_dot_px as f32 * scale).round() as u32;
        let halo_px = (SPEC.origin_halo_px as f32 * scale).round().max(1.) as u32;
        let size = ((rect[2] - rect[0]) as f32, (rect[3] - rect[1]) as f32);
        let outer = (diameter + 2 * halo_px) as f32;
        let _ = presentation::show_mark(
            hwnd,
            &Mark {
                center: mark_centre(size, pivot, outer),
                diameter,
                halo: halo_px,
                color: ink,
                halo_color: halo,
                halo_alpha: 0.85,
                fade_ms: SPEC.origin_dot_ms,
            },
        );
    }
}

/// The leave of Carve: the compositor withdraws the window, then it hides. A request that came in
/// meanwhile has taken another epoch and keeps the window.
pub(crate) async fn leave(
    handle: WindowHandle<Shell>,
    how: Dismissal,
    call: Option<(i32, i32)>,
    epoch: u64,
    cx: &mut AsyncApp,
) {
    let shape = how.shape();
    let reduced = reduced_motion();
    let started = handle
        .update(cx, |shell, _, _| {
            (
                shell.frame.hwnd(),
                shell.frame.rect(),
                shell.frame.is_visible(),
                shell.frame.scale(),
            )
        })
        .ok();
    let animated = match started {
        Some((hwnd, Some(rect), true, scale)) if !reduced => {
            let pivot = match (shape, call) {
                (Shape::Exit, Some(call)) => pivot_in(rect, call),
                _ => middle_of(rect),
            };
            let mut motion = shape.motion(pivot);
            motion.rounding = Some(rounding_of(rect, scale));
            match presentation::animate_pose(hwnd, &motion) {
                Ok(()) => {
                    let _ = handle.update(cx, |shell, _, _| shell.carve.entry.played += 1);
                    true
                }
                Err(error) => {
                    eprintln!("[loof-settings] leave: no motion ({error})");
                    false
                }
            }
        }
        _ => false,
    };
    if animated {
        presentation::hide_mark(started.map_or(0, |(hwnd, ..)| hwnd));
        let wait = Duration::from_millis(shape.duration_ms() as u64 + SETTLE_MARGIN_MS);
        cx.background_executor().timer(wait).await;
        let current = handle
            .update(cx, |shell, _, _| shell.carve.entry.is_current(epoch))
            .unwrap_or(false);
        if !current {
            return;
        }
    }
    hide(handle, cx);
    // A window that is hidden is at rest: whatever shows it next sets its own pose first. Nothing
    // was touched when nothing was played.
    if let Some((hwnd, ..)) = started.filter(|_| animated) {
        let _ = presentation::set_pose(hwnd, (0., 0.), 1., 1.);
    }
    let _ = handle.update(cx, |shell, _, _| shell.carve.entry.exiting = false);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: [i32; 4] = [500, 200, 900, 760];

    #[test]
    fn a_sweep_without_a_link_waits_and_is_replayed_once_on_link() {
        let t0 = Instant::now();
        let mut pending = PendingSweep::default();
        assert_eq!(pending.submit(false, json!({ "n": 1 }), t0), None);
        assert!(pending.is_waiting());
        let at = t0 + Duration::from_millis(300);
        assert_eq!(pending.on_link(at), Some(json!({ "n": 1 })));
        assert!(!pending.is_waiting());
        assert_eq!(pending.on_link(at), None, "never replayed twice");
    }

    #[test]
    fn a_sweep_with_a_link_goes_at_once_and_nothing_waits() {
        let t0 = Instant::now();
        let mut pending = PendingSweep::default();
        assert_eq!(pending.submit(true, json!(1), t0), Some(json!(1)));
        assert!(!pending.is_waiting());
        assert_eq!(pending.on_link(t0), None);
    }

    #[test]
    fn a_newer_sweep_replaces_the_pending_one() {
        let t0 = Instant::now();
        let mut pending = PendingSweep::default();
        pending.submit(false, json!(1), t0);
        pending.submit(false, json!(2), t0 + Duration::from_millis(100));
        assert_eq!(
            pending.on_link(t0 + Duration::from_millis(200)),
            Some(json!(2))
        );
        // A request sent at once also cancels an older one.
        pending.submit(false, json!(3), t0);
        assert_eq!(pending.submit(true, json!(4), t0), Some(json!(4)));
        assert_eq!(pending.on_link(t0), None);
    }

    #[test]
    fn a_stale_sweep_is_dropped() {
        let t0 = Instant::now();
        let mut pending = PendingSweep::default();
        pending.submit(false, json!(1), t0);
        assert_eq!(
            pending.on_link(t0 + SWEEP_STALE + Duration::from_millis(1)),
            None
        );
        assert!(!pending.is_waiting());
        pending.submit(false, json!(2), t0);
        assert_eq!(
            pending.on_link(t0 + SWEEP_STALE),
            Some(json!(2)),
            "the bound is inclusive"
        );
    }

    #[test]
    fn the_rounded_clip_is_the_window_with_dwms_radius_at_the_dpi() {
        let rounding = rounding_of([500, 200, 1400, 960], 1.5);
        assert_eq!(rounding.size, (900., 760.));
        assert_eq!(rounding.radius, 12.);
        assert_eq!(rounding_of([0, 0, 10, 10], 1.).radius, 8.);
    }

    #[test]
    fn the_spec_is_the_owners() {
        assert_eq!(SPEC.birth_ms, 420.);
        assert_eq!(SPEC.birth_scale_from, 0.6);
        assert_eq!((SPEC.origin_dot_px, SPEC.origin_dot_ms), (10, 240.));
        assert_eq!(
            (SPEC.hide_ms, SPEC.show_ms, SPEC.hide_scale),
            (160., 200., 0.97)
        );
        assert_eq!(SPEC.exit_ms, 240.);
        const {
            assert!(
                SPEC.exit_ms < SPEC.birth_ms,
                "leaving is shorter than arriving"
            )
        };
    }

    #[test]
    fn the_birth_grows_from_a_smaller_invisible_editor_to_the_settled_one() {
        let motion = Shape::Birth.motion((200., 560.));
        let (scale, opacity) = sample(&motion, 0.);
        assert!((scale - 0.6).abs() < 1e-3 && opacity.abs() < 1e-3);
        // The opacity is done at half of the birth, the scale only at the end.
        let (scale, opacity) = sample(&motion, 210.);
        assert!((opacity - 1.).abs() < 1e-3);
        assert!(scale < 1. && scale > 0.9);
        let (scale, opacity) = sample(&motion, 420.);
        assert_eq!((scale, opacity), (1., 1.));
        // Held after the end.
        assert_eq!(sample(&motion, 900.), (1., 1.));
        // Never overshoots, never goes back.
        let mut last = 0.;
        for at in 0..=420 {
            let (scale, opacity) = sample(&motion, at as f32);
            assert!((0.6..=1.0001).contains(&scale) && (0.0..=1.0001).contains(&opacity));
            assert!(scale + 1e-4 >= last);
            last = scale;
        }
    }

    #[test]
    fn the_exit_returns_to_the_call_point_in_240_ms_and_ends_invisible() {
        let motion = Shape::Exit.motion((200., 560.));
        assert_eq!(motion.duration_ms, 240.);
        assert_eq!(sample(&motion, 0.), (1., 1.));
        let (scale, opacity) = sample(&motion, 240.);
        assert!((scale - 0.6).abs() < 1e-3 && opacity.abs() < 1e-3);
        // Accelerating: slow to leave, fast to go.
        let (halfway, _) = sample(&motion, 120.);
        assert!(halfway > 0.8, "{halfway}");
    }

    #[test]
    fn h_withdraws_and_returns_in_place_by_the_middle() {
        let away = Shape::Withdraw.motion(middle_of(WINDOW));
        assert_eq!(away.pivot, (200., 280.));
        assert_eq!((away.duration_ms, away.scale), (160., (1., 0.97)));
        let (scale, opacity) = sample(&away, 160.);
        assert!((scale - 0.97).abs() < 1e-3 && opacity.abs() < 1e-3);
        let back = Shape::Return.motion(middle_of(WINDOW));
        assert_eq!((back.duration_ms, back.scale), (200., (0.97, 1.)));
        assert_eq!(sample(&back, 200.), (1., 1.));
        assert_eq!(Shape::Return.start_scale(), 0.97);
        assert_eq!(Shape::Birth.start_scale(), 0.6);
    }

    #[test]
    fn the_pivot_is_the_point_of_the_window_nearest_to_the_call_point() {
        // A Dock below: the call point is under the window, centred: the bottom middle.
        assert_eq!(pivot_in(WINDOW, (700, 800)), (200., 560.));
        // Off to the side and above: the corner.
        assert_eq!(pivot_in(WINDOW, (100, 100)), (0., 0.));
        assert_eq!(pivot_in(WINDOW, (2_000, 100)), (400., 0.));
        // Inside the window: itself.
        assert_eq!(pivot_in(WINDOW, (600, 300)), (100., 100.));
        // A screen with a negative origin.
        let left = [-1_920, 0, -1_520, 560];
        assert_eq!(pivot_in(left, (-1_700, 600)), (220., 560.));
    }

    #[test]
    fn the_mark_is_whole_inside_the_window_whatever_the_pivot() {
        let size = (400., 560.);
        assert_eq!(mark_centre(size, (200., 560.), 12.), (200., 554.));
        assert_eq!(mark_centre(size, (0., 0.), 12.), (6., 6.));
        assert_eq!(mark_centre(size, (400., 300.), 12.), (394., 300.));
        // A window smaller than the mark: its middle, not a panic.
        let centre = mark_centre((8., 8.), (4., 4.), 12.);
        assert_eq!(centre, (6., 6.));
    }

    #[test]
    fn a_reveal_is_a_call_unless_h_hid_the_window_and_a_shown_window_is_no_entry() {
        assert_eq!(entrance_for(true, true, false, false), Entrance::Call);
        assert_eq!(entrance_for(true, true, false, true), Entrance::Return);
        // A leave still playing is replaced by the new call.
        assert_eq!(entrance_for(true, false, true, false), Entrance::Call);
        assert_eq!(entrance_for(true, false, false, false), Entrance::None);
        // Full Settings is not Carve.
        assert_eq!(entrance_for(false, true, false, false), Entrance::None);
    }

    #[test]
    fn only_the_edited_object_is_outlined_and_the_root_asks_for_none() {
        let dock = Object::instance(ObjectKind::Dock, "main-dock");
        assert_eq!(
            outline_of(&dock),
            vec![("dock", Some("main-dock".to_owned()))]
        );
        let bar = Object::instance(ObjectKind::StatusBar, "top");
        assert_eq!(outline_of(&bar), vec![("bar", Some("top".to_owned()))]);
        assert_eq!(
            outline_of(&Object::Type {
                kind: ObjectKind::Dock
            }),
            vec![("dock", None)]
        );
        assert!(outline_of(&Object::Root).is_empty());
        assert!(outline_of(&Object::Launcher).is_empty());
        assert!(outline_of(&Object::Popups).is_empty());
    }

    #[test]
    fn the_sweep_params_follow_the_hosts_contract() {
        let params = sweep_params(
            "#a98bd8",
            Some((1_200, 1_040)),
            &[("dock", Some("main-dock".to_owned()))],
        );
        assert_eq!(
            params,
            json!({
                "accent": "#a98bd8",
                "calling": { "x": 1_200, "y": 1_040 },
                "outline": [{ "node": "dock", "instance": "main-dock" }],
            })
        );
        // At Carve's root: an accent only, and the calling point.
        let root = sweep_params("#a98bd8", None, &[]);
        assert_eq!(root, json!({ "accent": "#a98bd8" }));
        // No more than 32 objects.
        let many: Vec<_> = (0..40).map(|_| ("bar", None)).collect();
        assert_eq!(
            sweep_params("#000000", None, &many)["outline"]
                .as_array()
                .map(Vec::len),
            Some(32)
        );
    }
}

//! The keyboard Launcher: a search field over the applications and the commands of
//! gloof, opened by the shortcut the core registers and by the `start` Module.
//!
//! The core owns the catalog, the ranking, the history and the launching. The host draws what the
//! core answers and relays the keys, with the opaque ids of the last answer and nothing else. The
//! view is a popup of the host, so nothing runs while it is closed: no window, no timer, no poll.
//!
//! The surface is the Theme's. In the Flyout presentation the card is the window itself, on the
//! Flyout surface, at the width of the Launcher (not the 420 px that surface caps its other
//! views at); in the Fullscreen presentation the content sits on the Overlay surface, which
//! covers the screen. Either way it opens on the screen of the pointer. What the Theme sets for the
//! Launcher itself (`launcher.*`: its frame, its field, its items) is read by `popup_theme::launcher`,
//! over the surface it borrows.

mod glyph;
mod layout;
mod model;
mod view;

use std::cell::Cell;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use gpui::{App, Timer};
use loof_ipc::launcher::{
    FullscreenPolicy, Home, LauncherAction, LauncherEvent, Presentation, method,
};
use serde_json::json;

use crate::core_link::{Command, Reply};
use crate::popup_theme::Kind;

/// Owner of the popup, for the toggle.
pub const OWNER: &str = "launcher";
/// Owner of the sample the Launcher's page of the editor holds open: not the Launcher the
/// shortcut toggles, which takes its place.
pub const SAMPLE_OWNER: &str = "sample:launcher";

/// Whether a popup of `owner` is the Launcher, real or a sample: it wears the Launcher's surface.
pub fn is_owner(owner: &str) -> bool {
    owner == OWNER || owner == SAMPLE_OWNER
}
/// How long the window waits for the empty state before it opens at its height: the answer of a
/// healthy core takes a few milliseconds.
const OPEN_WAIT: Duration = Duration::from_millis(150);
const POLL: Duration = Duration::from_millis(4);
/// The card of a sample asked without a width: the registry's default of `launcher.width`, which
/// Settings always sends.
const SAMPLE_WIDTH: u32 = 560;

thread_local! {
    /// The editing keys of the field are bound (once, at the first opening).
    static KEYS_BOUND: Cell<bool> = const { Cell::new(false) };
    /// The window is waiting for the empty state: it is not open yet, and not closed either.
    static OPENING: Cell<bool> = const { Cell::new(false) };
    /// A toggle came while the window was opening: it does not open after all.
    static CANCELLED: Cell<bool> = const { Cell::new(false) };
}

/// What an order of the core comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Open,
    Close,
    Ignore,
}

/// What to do with `event`, given whether the Launcher is `open` and whether an application is
/// fullscreen in front. An application that covers the screen keeps it, unless the
/// setting says the Launcher opens anyway; closing is always allowed.
pub fn decide(event: &LauncherEvent, open: bool, fullscreen_in_front: bool) -> Decision {
    match event.action {
        LauncherAction::Close if open => Decision::Close,
        LauncherAction::Close => Decision::Ignore,
        LauncherAction::Toggle if open => Decision::Close,
        LauncherAction::Toggle
            if fullscreen_in_front && event.fullscreen_policy == FullscreenPolicy::Ignore =>
        {
            Decision::Ignore
        }
        LauncherAction::Toggle => Decision::Open,
    }
}

/// The surface of a presentation.
pub fn surface_of(presentation: Presentation) -> Kind {
    match presentation {
        Presentation::Flyout => Kind::Flyout,
        Presentation::Fullscreen => Kind::Overlay,
    }
}

/// Reads the payload of the event on `LAUNCHER_TOPIC`.
pub fn read_event(payload: &serde_json::Value) -> Option<LauncherEvent> {
    serde_json::from_value(payload.clone()).ok()
}

fn fullscreen_in_front() -> bool {
    matches!(
        crate::fullscreen::foreground_verdict(),
        crate::fullscreen::Foreground::Fullscreen(..)
    )
}

/// Is the Launcher open, or about to be?
pub fn is_open() -> bool {
    OPENING.get() || crate::popup::is_open_from(OWNER)
}

/// The core asks to open, toggle or close the Launcher.
pub fn on_event(cx: &mut App, payload: &serde_json::Value) {
    let Some(event) = read_event(payload) else {
        eprintln!("[loof-gpui-host] launcher: unreadable order {payload}");
        return;
    };
    let opening = OPENING.get();
    match decide(&event, is_open(), fullscreen_in_front()) {
        Decision::Ignore => {}
        Decision::Close if opening => CANCELLED.set(true),
        Decision::Close => crate::popup::request_close(),
        Decision::Open => open_view(cx, event),
    }
}

/// The empty state, asked for before the window opens.
enum First {
    Answered(Home),
    /// Not there yet: the view takes the answer when it comes.
    Late(Receiver<Reply>),
    /// The core cannot be reached: the Launcher opens on the field alone.
    Unreachable,
}

fn open_view(cx: &mut App, event: LauncherEvent) {
    open_with(cx, event, false);
}

/// Opens the Launcher as a sample for its page of the editor: the real card, as a card on the
/// desktop at `width` (the draft's), with its resting content. It takes neither the foreground nor
/// the keyboard, its field is not focused and its clicks do nothing; the real Launcher, opened by the
/// shortcut or `Try it`, takes its place.
pub fn open_sample(cx: &mut App, width: Option<u32>) {
    let event = LauncherEvent {
        action: LauncherAction::Toggle,
        presentation: Presentation::Flyout,
        width: width.unwrap_or(SAMPLE_WIDTH),
        fullscreen_policy: FullscreenPolicy::Ignore,
    };
    open_with(cx, event, true);
}

/// Asks for the empty state, then opens the Launcher with it: the real one, or a `sample`.
fn open_with(cx: &mut App, event: LauncherEvent, sample: bool) {
    let Some(commands) = crate::popup::untargeted_link() else {
        return;
    };
    let (command, reply) = Command::request(method::HOME, json!({}));
    if commands.send(command).is_err() {
        return;
    }
    if !sample {
        OPENING.set(true);
        CANCELLED.set(false);
    }
    cx.spawn(async move |cx| {
        let deadline = Instant::now() + OPEN_WAIT;
        let first = loop {
            match reply.try_recv() {
                Ok(Ok(value)) => match serde_json::from_value::<Home>(value) {
                    Ok(home) => break First::Answered(home),
                    Err(_) => break First::Unreachable,
                },
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => break First::Unreachable,
                Err(TryRecvError::Empty) if Instant::now() >= deadline => {
                    break First::Late(reply);
                }
                Err(TryRecvError::Empty) => {
                    Timer::after(POLL).await;
                }
            }
        };
        let _ = cx.update(|cx| {
            let departing = crate::entrance::departing();
            if sample {
                // The popups refuse a sample no longer wanted, or one the real Launcher replaced.
                if shows_after_wait(false, departing) {
                    show(cx, event, commands, first, true);
                }
                return;
            }
            OPENING.set(false);
            if shows_after_wait(CANCELLED.replace(false), departing) {
                show(cx, event, commands, first, false);
            } else if departing {
                eprintln!("[loof-gpui-host] launcher: opening cancelled, the shell is going");
            }
        });
    })
    .detach();
}

/// Whether the Launcher opens once its wait for the empty state is over: not when a toggle
/// `cancelled` it meanwhile, nor when the shell started `departing`: the exit closes the
/// popups at its start, and a Launcher shown after it would stay over the leaving shell.
fn shows_after_wait(cancelled: bool, departing: bool) -> bool {
    !cancelled && !departing
}

/// Opens the window with the empty state in the model.
fn show(
    cx: &mut App,
    event: LauncherEvent,
    commands: std::sync::mpsc::Sender<Command>,
    first: First,
    sample: bool,
) {
    // The keys of the field only: its editing keys have a context of their own, and the kit's
    // global ones (Tab, Enter, Escape) stay unbound, so no other popup is caught by them.
    if !KEYS_BOUND.replace(true) {
        loof_gpui_kit::text_input::bind_keys(cx);
    }
    let kind = surface_of(event.presentation);
    let mut model = model::Model::new();
    let token = model.begin_home();
    let late_home = match first {
        First::Answered(home) => {
            model.accept_home(token, home);
            None
        }
        First::Late(reply) => Some((token, reply)),
        First::Unreachable => None,
    };
    let theme = crate::popup_theme::current();
    let (screen, work) = crate::native::monitor_area(&crate::native::MonitorTarget::Cursor)
        .or_else(|| {
            cx.primary_display()
                .map(|display| (display.bounds(), display.bounds()))
        })
        .unwrap_or_default();
    let requested = event.width as f32;
    let (bounds, width, card) = match kind {
        Kind::Overlay => (screen, requested, None),
        _ => {
            let look = theme.launcher;
            let border = theme.launcher_surface(kind).border_vertical();
            let width = layout::flyout_width(requested, f32::from(work.size.width));
            let origin =
                layout::flyout_origin(work, width, layout::flyout_max_height(&look, border));
            let height = layout::flyout_height(&model, &look, border);
            (
                layout::card_bounds(origin, width, height),
                width,
                Some(view::Card { origin, height }),
            )
        }
    };
    let setup = view::Setup {
        kind,
        width,
        card,
        model,
        commands,
        late_home,
        sample,
    };
    let owner = if sample { SAMPLE_OWNER } else { OWNER };
    crate::popup::open_popup_with(
        cx,
        owner.into(),
        kind,
        bounds,
        None,
        !sample,
        move |id, cx| view::Launcher::new(id, setup, cx),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(action: LauncherAction, policy: FullscreenPolicy) -> LauncherEvent {
        LauncherEvent {
            action,
            presentation: Presentation::Flyout,
            width: 560,
            fullscreen_policy: policy,
        }
    }

    #[test]
    fn the_event_of_the_core_is_read_as_it_is_sent() {
        let read = read_event(&json!({
            "action": "toggle",
            "presentation": "fullscreen",
            "width": 640,
            "fullscreen_policy": "open",
        }))
        .expect("an event");
        assert_eq!(read.action, LauncherAction::Toggle);
        assert_eq!(read.presentation, Presentation::Fullscreen);
        assert_eq!(read.width, 640);
        assert_eq!(read.fullscreen_policy, FullscreenPolicy::Open);
        let closing = read_event(&json!({
            "action": "close",
            "presentation": "flyout",
            "width": 560,
            "fullscreen_policy": "ignore",
        }))
        .expect("an event");
        assert_eq!(closing.action, LauncherAction::Close);
        // Anything else is not an order.
        assert_eq!(read_event(&json!({ "action": "toggle" })), None);
        assert_eq!(read_event(&json!({ "action": "explode" })), None);
        assert_eq!(read_event(&json!(null)), None);
    }

    #[test]
    fn a_toggle_opens_a_closed_launcher_and_closes_an_open_one() {
        let toggle = event(LauncherAction::Toggle, FullscreenPolicy::Ignore);
        assert_eq!(decide(&toggle, false, false), Decision::Open);
        assert_eq!(decide(&toggle, true, false), Decision::Close);
    }

    #[test]
    fn close_closes_only_what_is_open() {
        let close = event(LauncherAction::Close, FullscreenPolicy::Ignore);
        assert_eq!(decide(&close, true, false), Decision::Close);
        assert_eq!(decide(&close, false, false), Decision::Ignore);
    }

    #[test]
    fn a_fullscreen_application_keeps_the_screen_unless_the_setting_says_otherwise() {
        let ignore = event(LauncherAction::Toggle, FullscreenPolicy::Ignore);
        let open = event(LauncherAction::Toggle, FullscreenPolicy::Open);
        assert_eq!(decide(&ignore, false, true), Decision::Ignore);
        assert_eq!(decide(&open, false, true), Decision::Open);
        // Closing never depends on what is in front.
        assert_eq!(decide(&ignore, true, true), Decision::Close);
        // No fullscreen application: the policy does not matter.
        assert_eq!(decide(&ignore, false, false), Decision::Open);
    }

    #[test]
    fn an_opening_under_way_when_the_shell_goes_does_not_show() {
        assert!(shows_after_wait(false, false));
        // A second toggle during the wait.
        assert!(!shows_after_wait(true, false));
        // The core stops or relaunches the host during the wait.
        assert!(!shows_after_wait(false, true));
        assert!(!shows_after_wait(true, true));
    }

    #[test]
    fn the_presentations_wear_the_surfaces_of_the_theme() {
        assert_eq!(surface_of(Presentation::Flyout), Kind::Flyout);
        assert_eq!(surface_of(Presentation::Fullscreen), Kind::Overlay);
    }
}

//! Window presentation provider: the kit's (`loof_gpui_kit::presentation`), shared
//! with the gallery. gloof's patched GPUI removes from GPUI its implicit DirectComposition
//! presentation; each window gets one from the application, registered on the UI thread before the
//! first window.
//!
//! The shell host (`loof-gpui-host`) keeps its own, richer version (entry scene,
//! materials, capture): it is not factored out here so as not to touch the shell's rendering.
//!
//! A window seen once as its frame alone, the content not drawn over it, was never
//! reproduced. What can leave it so is guarded here, and each guard that fires leaves a
//! `settings_presentation` line in the profile's `shell-incidents.jsonl` ([`install_incident_log`]):
//!
//! - the device lost (sleep, driver update or reset): the kit makes the window's composition tree
//!   again on the new device (`renderer_lost`);
//! - a pose left invisible by a motion that did not end: the window is put back as it is drawn
//!   before it shows ([`settle_pose_before_reveal`], `pose_reset_on_reveal`; a birth that cannot
//!   play once shown does the same, `birth_without_rectangle`);
//! - no frame presented after the window showed: a repaint is asked ([`watch_reveal`],
//!   `no_frame_after_reveal`, `no_tree_after_reveal`, then `recovered_after_repaint` or
//!   `still_empty_after_repaint`).

use std::io::Write as _;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{AsyncApp, WindowHandle};
use loof_gpui_kit::presentation::{self as kit, Incident};

use crate::app::Shell;

pub use loof_gpui_kit::presentation::{install_logger, register};

/// The journal the core and the host write their incidents to, in the profile's log folder.
const INCIDENT_LOG: &str = "shell-incidents.jsonl";
/// The kind of the lines Settings writes there.
const INCIDENT_EVENT: &str = "settings_presentation";
/// How long a window that has just shown is given to present its first frame. A first frame takes a
/// few tens of milliseconds, a debug build a few hundred: a second is never a normal wait.
pub(crate) const FIRST_FRAME_WAIT: Duration = Duration::from_millis(1_000);

/// How long after a change of form the window's size is compared with GPUI's: past the
/// longest motion of the form (`form_motion::MORPH_MS`) and its settling.
pub(crate) const FORM_CHECK_WAIT: Duration = Duration::from_millis(600);
/// A difference above this, in logical pixels, between the client area and what GPUI lays out is a
/// window GPUI does not fill: content cut off, header buttons where they are not drawn.
const FORM_TOLERANCE: f32 = 2.;

/// How much what GPUI lays out (`viewport`, logical pixels) exceeds the client area `client` (physical
/// pixels of the screen, at `scale`), width then height; `None` when they agree.
pub(crate) fn form_gap(client: [i32; 4], scale: f32, viewport: (f32, f32)) -> Option<(f32, f32)> {
    let scale = scale.max(0.5);
    let width = (client[2] - client[0]) as f32 / scale;
    let height = (client[3] - client[1]) as f32 / scale;
    let gap = (viewport.0 - width, viewport.1 - height);
    (gap.0.abs() > FORM_TOLERANCE || gap.1.abs() > FORM_TOLERANCE).then_some(gap)
}

/// The incident a check of the form leaves, if any: `first` is the check made [`FORM_CHECK_WAIT`]
/// after the change, the other the one made after the repair it asked for.
pub(crate) fn form_incident(first: bool, wrong: bool) -> Option<&'static str> {
    match (first, wrong) {
        (true, false) => None,
        (true, true) => Some("form_size_mismatch"),
        (false, false) => Some("form_size_recovered"),
        (false, true) => Some("form_size_still_wrong"),
    }
}

/// The window `handle` changed form (or attached its column): checks, once the motion is over, that
/// GPUI lays out the size of the client area. A window seen once with its content cut off and its
/// header buttons dead was never reproduced; if it comes back, the window is refitted
/// ([`Frame::refit`](crate::frame::Frame::refit)) and a line says on which form, before and after.
/// Two timers per change at most, nothing at rest.
pub(crate) async fn watch_form(handle: WindowHandle<Shell>, cx: &mut AsyncApp) {
    for first in [true, false] {
        cx.background_executor().timer(FORM_CHECK_WAIT).await;
        let Ok(repair) = handle.update(cx, |shell, window, _| {
            let frame = shell.frame;
            if !frame.is_visible() || frame.is_minimized() {
                return None;
            }
            let client = frame.client_rect()?;
            let size = window.viewport_size();
            let viewport = (f32::from(size.width), f32::from(size.height));
            let gap = form_gap(client, frame.scale(), viewport);
            if let Some(kind) = form_incident(first, gap.is_some()) {
                kit::report_incident(
                    frame.hwnd(),
                    kind,
                    format!(
                        "{} ms after a change of form, in {:?}: client area {}x{} px at {:.2}, \
                         GPUI lays out {:.0}x{:.0}; {}",
                        FORM_CHECK_WAIT.as_millis() * if first { 1 } else { 2 },
                        shell.mode(),
                        client[2] - client[0],
                        client[3] - client[1],
                        frame.scale(),
                        viewport.0,
                        viewport.1,
                        if gap.is_some() && first {
                            "refit asked"
                        } else {
                            "nothing more asked"
                        }
                    ),
                );
            }
            (first && gap.is_some()).then_some(frame)
        }) else {
            return;
        };
        let Some(frame) = repair else {
            return;
        };
        // The resizes reach GPUI at once: outside the update above.
        frame.refit();
        let _ = handle.update(cx, |_, window, _| window.refresh());
    }
}

/// Gives the window's opaque backdrop (what the screen shows where the swap chain presented
/// nothing, during a resize for example) the shell's background color: without it, that hole would
/// let the windows behind show through. Called at every render, does something only if the color
/// changes.
pub fn sync_backdrop(window: &gpui::Window, color: gpui::Hsla) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let rgba = gpui::Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    loof_gpui_kit::presentation::set_backdrop(
        win32.hwnd.get(),
        [channel(rgba.r), channel(rgba.g), channel(rgba.b)],
    );
}

/// Sends the presentation incidents of this thread's windows to `shell-incidents.jsonl` (UI thread,
/// before the first window). Without a log folder they stay on stderr.
pub fn install_incident_log() {
    kit::set_incident_sink(|incident| {
        // Unit tests never write into the owner's incident journal.
        if cfg!(test) {
            return;
        }
        let Some(root) = loof_profile::logs::dir() else {
            return;
        };
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let entry = incident_entry(timestamp, std::process::id(), incident);
        // One write per entry: the core and the host append to the same journal.
        if let (Ok(mut file), Ok(mut line)) = (
            loof_profile::logs::open_bounded(&root.join(INCIDENT_LOG)),
            serde_json::to_vec(&entry),
        ) {
            line.push(b'\n');
            let _ = file.write_all(&line);
        }
    });
}

/// One line of the journal, in the shape of the core's and the host's.
fn incident_entry(timestamp_unix_ms: u128, pid: u32, incident: &Incident) -> serde_json::Value {
    serde_json::json!({
        "timestamp_unix_ms": timestamp_unix_ms,
        "event": INCIDENT_EVENT,
        "pid": pid,
        "details": {
            "kind": incident.kind,
            "hwnd": format!("{:#x}", incident.hwnd),
            "detail": incident.detail,
        },
    })
}

/// A pose that rests at this opacity or below leaves the window less than drawn.
fn pose_needs_reset(resting: f32) -> bool {
    resting < 0.999
}

/// The window `hwnd` is about to show without a motion of its own (no birth sets its pose): its
/// content must show as it is drawn. A hidden window is at rest (`birth::leave` puts the pose back
/// when it hides it); one a motion left invisible would show its frame alone, and is put back here.
pub(crate) fn settle_pose_before_reveal(hwnd: isize) {
    let resting = kit::resting_opacity(hwnd);
    if !pose_needs_reset(resting) {
        return;
    }
    let reset = kit::set_pose(hwnd, (0., 0.), 1., 1.);
    kit::report_incident(
        hwnd,
        "pose_reset_on_reveal",
        format!(
            "the content rested at opacity {resting:.2} as the window was about to show; put back as \
             drawn: {}",
            match reset {
                Ok(()) => "ok".to_owned(),
                Err(error) => format!("failed, {error}"),
            }
        ),
    );
}

/// What a window that was just shown shows, some time after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reveal {
    /// It presented a frame since it was shown.
    Shown,
    /// It is hidden or minimized again: nothing to check.
    Gone,
    /// No frame presented since it was shown.
    NoFrame,
    /// Its composition tree is missing: nothing it draws can show.
    NoTree,
}

impl Reveal {
    /// What a window `visible` shows, that had presented `before` frames when it was shown and
    /// `now` frames at the check, with or without a composition tree.
    pub(crate) fn read(visible: bool, has_tree: bool, before: u64, now: u64) -> Self {
        if !visible {
            Self::Gone
        } else if !has_tree {
            Self::NoTree
        } else if now > before {
            Self::Shown
        } else {
            Self::NoFrame
        }
    }

    fn is_empty(self) -> bool {
        matches!(self, Self::NoFrame | Self::NoTree)
    }
}

/// The incident a check of a reveal leaves, if any: `first` is the check made [`FIRST_FRAME_WAIT`]
/// after the reveal, the other is the one made after the repaint it asked for.
pub(crate) fn reveal_incident(first: bool, reveal: Reveal) -> Option<&'static str> {
    match (first, reveal) {
        (_, Reveal::Gone) => None,
        (true, Reveal::Shown) => None,
        (true, Reveal::NoFrame) => Some("no_frame_after_reveal"),
        (true, Reveal::NoTree) => Some("no_tree_after_reveal"),
        (false, Reveal::Shown) => Some("recovered_after_repaint"),
        (false, Reveal::NoFrame | Reveal::NoTree) => Some("still_empty_after_repaint"),
    }
}

/// The frames the window `handle` has presented: what [`watch_reveal`] counts from.
pub(crate) fn frames_presented(handle: WindowHandle<Shell>, cx: &mut AsyncApp) -> u64 {
    handle
        .update(cx, |shell, _, _| kit::frames_presented(shell.frame.hwnd()))
        .unwrap_or(0)
}

/// The window `handle` was just shown, having presented `before` frames: checks it presents one. If
/// it has not after [`FIRST_FRAME_WAIT`], the whole window is asked again (a missed first frame, a
/// renderer that skipped its draws after a loss) and the incident is written, then whether the
/// repaint was enough. Two timers per reveal, nothing at rest.
pub(crate) async fn watch_reveal(handle: WindowHandle<Shell>, before: u64, cx: &mut AsyncApp) {
    for first in [true, false] {
        cx.background_executor().timer(FIRST_FRAME_WAIT).await;
        let Ok(empty) = handle.update(cx, |shell, window, _| {
            let hwnd = shell.frame.hwnd();
            let now = kit::frames_presented(hwnd);
            let reveal = Reveal::read(
                shell.frame.is_visible() && !shell.frame.is_minimized(),
                kit::backdrop_color(hwnd).is_some(),
                before,
                now,
            );
            if let Some(kind) = reveal_incident(first, reveal) {
                kit::report_incident(
                    hwnd,
                    kind,
                    format!(
                        "{} ms after the window showed, in {:?}: {} frames presented since; {}",
                        FIRST_FRAME_WAIT.as_millis() * if first { 1 } else { 2 },
                        shell.mode(),
                        now.saturating_sub(before),
                        if reveal.is_empty() && first {
                            "repaint asked"
                        } else {
                            "nothing more asked"
                        }
                    ),
                );
            }
            if reveal.is_empty() && first {
                window.refresh();
            }
            reveal.is_empty()
        }) else {
            return;
        };
        if !empty {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_whose_layout_is_not_its_client_area_is_told_and_refitted() {
        // A column of 520 x 1000 logical pixels at 1.5, laid out as such: nothing to say.
        let column = [1140, 0, 1920, 1500];
        assert_eq!(form_gap(column, 1.5, (520., 1000.)), None);
        // Rounding of the scale stays inside the tolerance.
        assert_eq!(form_gap(column, 1.5, (521.5, 999.)), None);
        // Laid out at the size of the whole window it left: the gap is told.
        assert_eq!(form_gap(column, 1.5, (704., 1000.)), Some((184., 0.)));
        assert_eq!(form_incident(true, false), None);
        assert_eq!(form_incident(true, true), Some("form_size_mismatch"));
        assert_eq!(form_incident(false, false), Some("form_size_recovered"));
        assert_eq!(form_incident(false, true), Some("form_size_still_wrong"));
    }

    #[test]
    fn a_pose_left_invisible_is_put_back_and_a_drawn_one_is_left_alone() {
        assert!(pose_needs_reset(0.));
        assert!(pose_needs_reset(0.5));
        assert!(!pose_needs_reset(1.));
    }

    #[test]
    fn a_reveal_is_shown_once_a_frame_is_presented_after_it() {
        assert_eq!(Reveal::read(true, true, 12, 13), Reveal::Shown);
        assert_eq!(Reveal::read(true, true, 12, 12), Reveal::NoFrame);
        // A window that has never presented anything, shown for the first time.
        assert_eq!(Reveal::read(true, true, 0, 0), Reveal::NoFrame);
        // No tree: nothing it draws can show, whatever it presents.
        assert_eq!(Reveal::read(true, false, 12, 40), Reveal::NoTree);
        // Hidden again (Carve left at once): nothing to say.
        assert_eq!(Reveal::read(false, false, 12, 12), Reveal::Gone);
    }

    #[test]
    fn a_reveal_leaves_a_line_only_when_it_shows_nothing_and_says_whether_the_repaint_did() {
        assert_eq!(reveal_incident(true, Reveal::Shown), None);
        assert_eq!(reveal_incident(true, Reveal::Gone), None);
        assert_eq!(
            reveal_incident(true, Reveal::NoFrame),
            Some("no_frame_after_reveal")
        );
        assert_eq!(
            reveal_incident(true, Reveal::NoTree),
            Some("no_tree_after_reveal")
        );
        assert_eq!(
            reveal_incident(false, Reveal::Shown),
            Some("recovered_after_repaint")
        );
        assert_eq!(
            reveal_incident(false, Reveal::NoFrame),
            Some("still_empty_after_repaint")
        );
        assert_eq!(reveal_incident(false, Reveal::Gone), None);
    }

    #[test]
    fn an_incident_line_has_the_shape_of_the_journal() {
        let incident = Incident {
            hwnd: 0x1a2b,
            kind: "renderer_lost",
            detail: "tree dropped".to_owned(),
        };
        assert_eq!(
            incident_entry(1_700_000_000_000, 4_242, &incident),
            serde_json::json!({
                "timestamp_unix_ms": 1_700_000_000_000u64,
                "event": "settings_presentation",
                "pid": 4_242,
                "details": { "kind": "renderer_lost", "hwnd": "0x1a2b", "detail": "tree dropped" },
            })
        );
    }
}

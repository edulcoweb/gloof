//! Replays of what the core publishes to the Dock while applications start and close, frame by
//! frame: the states come through [`DockApps`] as the host receives them (one snapshot
//! per window event), time is the test's, and each frame records what the row draws: the length of
//! its content, the glass under it, where every icon stands and how it is drawn.

use std::time::{Duration, Instant};

use loof_ipc::dock::{DockWindow, PinnedEntry, StartSource, Starting, WindowId, WindowsEvent};

use super::*;
use crate::surface::DockApps;
use loof_style::motion::Pose as AnswerPose;

/// One frame of a replay.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Frame {
    /// Milliseconds since the replay began.
    pub ms: u64,
    /// The keys of the items of the row, in order.
    pub keys: Vec<String>,
    /// Length of the content of the capsule, and of the capsule the glass follows.
    pub content: f32,
    pub glass: f32,
    /// Where the content begins, in the window.
    pub left: f32,
    /// The painted centre of each item along the edge, in the window.
    pub centers: Vec<f32>,
    /// How each item is drawn: size and opacity.
    pub looks: Vec<AnswerPose>,
    /// The icons that leave: key, look, room still taken.
    pub ghosts: Vec<(String, AnswerPose, f32)>,
}

impl Frame {
    /// The painted centre of item `key`.
    pub fn center(&self, key: &str) -> Option<f32> {
        let at = self.keys.iter().position(|shown| shown == key)?;
        Some(self.centers[at])
    }

    /// How item `key` is drawn.
    pub fn look(&self, key: &str) -> Option<AnswerPose> {
        let at = self.keys.iter().position(|shown| shown == key)?;
        Some(self.looks[at])
    }
}

/// The Effects a replay runs with.
#[derive(Clone, Copy, Debug)]
pub(super) struct Setup {
    /// The Dock app response Effect answers the launches, the clicks and the closed windows.
    pub response: bool,
    /// The Unpin and Ungroup situations of the Effect are on.
    pub unpin: bool,
}

impl Setup {
    pub const ALL: [Self; 4] = [
        Self {
            response: true,
            unpin: true,
        },
        Self {
            response: true,
            unpin: false,
        },
        Self {
            response: false,
            unpin: true,
        },
        Self {
            response: false,
            unpin: false,
        },
    ];
}

/// A Dock fed by the events of the core, with a clock of its own.
pub(super) struct Replay {
    pub dock: Dock,
    pub apps: DockApps,
    /// The starts the core tells, as its snapshots carry them.
    told: Vec<Starting>,
    start: Instant,
    clock: u64,
    pub frames: Vec<Frame>,
}

pub(super) fn window(id: WindowId, app_key: &str) -> DockWindow {
    DockWindow {
        id,
        app_key: app_key.to_owned(),
        title: app_key.to_owned(),
        icon: None,
        minimized: false,
        maximized: false,
        focused: false,
        on_monitor: None,
    }
}

pub(super) fn pin(app_key: &str) -> PinnedEntry {
    PinnedEntry {
        app_key: app_key.to_owned(),
        label: app_key.to_owned(),
        icon: None,
        items: Vec::new(),
        kind: None,
    }
}

impl Replay {
    /// A Dock showing `pinned` (none running) and the `windows` open.
    pub fn new(setup: Setup, pinned: &[&str], windows: Vec<DockWindow>) -> Self {
        let (commands, _receiver) = std::sync::mpsc::channel();
        let mut dock = Dock::new(
            loof_ipc::SurfaceId::new_public("dock").expect("test surface"),
            PathBuf::from("."),
            commands,
            false,
            Options::default(),
        );
        dock.width = 1_600.;
        dock.app_response = setup.response.then(|| dock_theme::AppResponse {
            color: loof_style::Rgba::new(0.78, 0.53, 0.83, 1.),
            duration_ms: loof_style::motion::REFERENCE_MS,
            ..dock_theme::AppResponse::default()
        });
        dock.unpin_effect = setup.unpin.then_some(dock_theme::Unpin {
            unpin: loof_style::UnpinAnimation::Poof,
            ungroup: loof_style::UngroupAnimation::Burst,
            color: loof_style::Rgba::new(0.78, 0.53, 0.83, 1.),
            duration_ms: 500.,
            particles: 12,
            spread: 1.,
        });
        let start = Instant::now();
        let mut replay = Self {
            dock,
            apps: DockApps::default(),
            told: Vec::new(),
            start,
            clock: 0,
            frames: Vec::new(),
        };
        replay.event(WindowsEvent::Snapshot {
            icon_contrast: Default::default(),
            windows,
            order: Vec::new(),
            pinned: pinned.iter().map(|key| pin(key)).collect(),
            starting: Vec::new(),
        });
        replay
    }

    /// Forgets the frames before the last one: what follows is the event under study.
    pub fn mark(&mut self) {
        let last = self.frames.pop();
        self.frames.clear();
        self.frames.extend(last);
    }

    /// The instant of the last frame.
    pub fn now(&self) -> Instant {
        self.at(self.clock)
    }

    /// The instant `ms` milliseconds into the replay.
    pub fn at(&self, ms: u64) -> Instant {
        self.start + Duration::from_millis(ms)
    }

    /// The core publishes `event`: the host applies it and shows the state.
    pub fn event(&mut self, event: WindowsEvent) {
        self.apps.apply(event);
        let entries = self.apps.entries();
        let now = self.at(self.clock);
        self.dock.receive_at(entries, &self.told, now);
        self.record();
    }

    /// The core tells that `key` starts: its snapshot carries the start from now on.
    pub fn tell(&mut self, key: &str, source: StartSource) {
        let seq = self.told.iter().map(|start| start.seq).max().unwrap_or(0) + 1;
        self.told.push(Starting {
            app_key: key.to_owned(),
            source,
            seq,
        });
        let entries = self.apps.entries();
        let now = self.at(self.clock);
        self.dock.receive_at(entries, &self.told, now);
        self.record();
    }

    /// The start of `key` is over for the core: its snapshot does not carry it any more (its window
    /// is listed).
    pub fn untell(&mut self, key: &str) {
        self.told.retain(|start| start.app_key != key);
    }

    /// A window opens (or the splash screen of a starting application).
    pub fn open(&mut self, window: DockWindow) {
        self.event(WindowsEvent::Added { window });
    }

    /// A window closes.
    pub fn close(&mut self, id: WindowId) {
        self.event(WindowsEvent::Removed { id });
    }

    /// The window `id` takes the focus.
    pub fn focus(&mut self, id: WindowId) {
        self.event(WindowsEvent::Focused { id: Some(id) });
    }

    /// The focus goes to the desktop, to the Dock itself or to a window the core does not list.
    pub fn blur(&mut self) {
        self.event(WindowsEvent::Focused { id: None });
    }

    /// The window `id` is minimized or restored.
    pub fn minimize(&mut self, id: WindowId, minimized: bool) {
        self.event(WindowsEvent::Minimized { id, minimized });
    }

    /// A click on the icon of `key`, as the Dock reads it: the commands leave (nobody listens
    /// here), the icon answers.
    pub fn click(&mut self, key: &str) {
        let at = self
            .dock
            .apps
            .iter()
            .position(|app| app.entry.key == key)
            .expect("the icon is in the row");
        let now = self.at(self.clock);
        self.dock.activate(at, now);
        self.record();
    }

    /// Time runs for `ms` milliseconds, a frame every 16 ms.
    pub fn run(&mut self, ms: u64) {
        let end = self.clock + ms;
        while self.clock < end {
            self.clock = (self.clock + 16).min(end);
            let now = self.at(self.clock);
            self.dock.follow_focus(now);
            self.dock.advance(now);
            self.record();
        }
    }

    /// What the row draws now.
    fn record(&mut self) {
        let now = self.at(self.clock);
        let dock = &self.dock;
        let left = dock.content_left();
        let centers = dock.centers();
        let frame = Frame {
            ms: self.clock,
            keys: dock.apps.iter().map(|app| app.entry.key.clone()).collect(),
            content: dock.content_width(),
            glass: dock.capsule_width(&dock.theme, now),
            left,
            centers: centers
                .iter()
                .enumerate()
                .map(|(at, center)| left + center + dock.shifts[at].value(now))
                .collect(),
            looks: dock
                .apps
                .iter()
                .map(|app| dock.deflated(&app.entry.key, now))
                .collect(),
            ghosts: dock
                .ghosts
                .iter()
                .map(|ghost| {
                    (
                        ghost.leave.entry.key.clone(),
                        ghost.leave.pose(now),
                        ghost.leave.room(now),
                    )
                })
                .collect(),
        };
        self.frames.push(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock_response::{HANDOVER_MS, HOLD_MS};

    /// Both Effects on, as the owner runs them.
    const BOTH: Setup = Setup {
        response: true,
        unpin: true,
    };

    /// A Dock with « a » and « b » pinned and open, « p » pinned and idle, « y » open and not
    /// pinned: the row of four icons and the separator, long since settled.
    fn settled(setup: Setup) -> Replay {
        let mut replay = Replay::new(
            setup,
            &["a", "b", "p"],
            vec![window(1, "a"), window(2, "b"), window(3, "y")],
        );
        replay.run(2_000);
        replay.mark();
        replay
    }

    fn last(replay: &Replay) -> &Frame {
        replay.frames.last().expect("a frame")
    }

    /// Every frame draws `key` untouched, with no ghost of it but one that waits whole.
    fn untouched(frames: &[Frame], key: &str) -> bool {
        frames.iter().all(|frame| {
            frame.look(key).is_none_or(|look| look == AnswerPose::REST)
                && frame.ghosts.iter().all(|(ghost, look, room)| {
                    ghost != key || (*look == AnswerPose::REST && *room == 1.)
                })
        })
    }

    fn close_to(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    /// The core publishes one state per window event (`publish_for_surfaces` after each), so a
    /// splash screen replaced by the main window reaches the Dock as two states. The splash screen
    /// closing once the main window is there is not a close: the icon neither deflates nor fades.
    /// Before, the second state read as a closure and the icon dipped to 77 % of opacity, at
    /// the very moment the application opened.
    #[test]
    fn a_splash_screen_closed_after_the_main_window_opened_leaves_the_icon_alone() {
        for key in ["x", "p"] {
            let mut replay = settled(BOTH);
            replay.open(window(10, key));
            replay.run(120);
            let calm = last(&replay).clone();
            replay.mark();
            replay.open(window(11, key));
            replay.run(30);
            replay.close(10);
            replay.run(900);
            assert!(untouched(&replay.frames, key), "{key}");
            assert!(replay.dock.ghosts.is_empty() && replay.dock.close_answers.is_empty());
            assert!(close_to(last(&replay).content, calm.content), "{key}");
        }
    }

    /// A splash screen that lasts (an application that takes seconds to start) goes within moments
    /// of the main window opening, however long it was there: what counts is the window that just
    /// arrived, not the first one.
    #[test]
    fn a_splash_screen_that_lasted_still_hands_over_when_the_main_window_opens() {
        for key in ["x", "p"] {
            let mut replay = settled(BOTH);
            replay.open(window(10, key));
            replay.run(8_000);
            let calm = last(&replay).clone();
            replay.mark();
            replay.open(window(11, key));
            replay.run(100);
            replay.close(10);
            replay.run(900);
            assert!(untouched(&replay.frames, key), "{key}");
            assert!(replay.dock.ghosts.is_empty() && replay.dock.close_answers.is_empty());
            assert!(close_to(last(&replay).content, calm.content), "{key}");
        }
    }

    /// The same in the other order: the splash screen goes first, the main window opens a moment
    /// later. A pinned application lost its last window (a whole Deflate played, down to 52 % of
    /// opacity); one that is not pinned left the Dock (deflated for 80 ms, then came back whole).
    /// The icon now waits, drawn as it was, and the row does not move.
    #[test]
    fn a_splash_screen_closed_before_the_main_window_opens_leaves_the_icon_and_the_row_alone() {
        for key in ["x", "p"] {
            let mut replay = settled(BOTH);
            replay.open(window(10, key));
            replay.run(120);
            let calm = last(&replay).clone();
            replay.mark();
            replay.close(10);
            replay.run(80);
            replay.open(window(11, key));
            replay.run(900);
            assert!(untouched(&replay.frames, key), "{key}");
            assert!(replay.dock.ghosts.is_empty() && replay.dock.close_answers.is_empty());
            for frame in &replay.frames {
                assert!(close_to(frame.content, calm.content), "{key} {}", frame.ms);
                for (shown, center) in frame.keys.iter().zip(&frame.centers) {
                    let was = calm.center(shown).expect("an icon of the row");
                    assert!(close_to(*center, was), "{key}: {shown} at {} ms", frame.ms);
                }
            }
        }
    }

    /// A starter that gives way to the application proper under another key, with the application
    /// there first (both stand in the row for a moment): the starter's room closes up with nothing
    /// drawn, instead of an icon deflating beside the one that took over.
    #[test]
    fn a_starter_that_closes_after_the_application_proper_opened_closes_up_unseen() {
        let mut replay = settled(BOTH);
        replay.open(window(10, "stub"));
        replay.run(150);
        let calm = last(&replay).content;
        replay.mark();
        replay.open(window(11, "main"));
        replay.run(20);
        replay.close(10);
        replay.run(900);
        assert!(replay.frames.iter().any(|frame| !frame.ghosts.is_empty()));
        assert!(
            replay
                .frames
                .iter()
                .flat_map(|frame| &frame.ghosts)
                .all(|(key, look, _)| key == "stub" && look.opacity == 0.),
            "no icon deflates beside the one that took over"
        );
        // Two icons for a moment, then one again: the room closes up without a jump.
        let closing: Vec<&Frame> = replay
            .frames
            .iter()
            .skip_while(|frame| frame.ghosts.is_empty())
            .collect();
        assert!(
            closing
                .windows(2)
                .all(|pair| pair[1].content <= pair[0].content + 1e-3)
        );
        assert!(close_to(last(&replay).content, calm));
        assert!(
            replay
                .frames
                .iter()
                .all(|frame| frame.content <= calm + 48. + 1e-3)
        );
    }

    /// And with a gap between the two: the starter's icon is held, drawn as it was; the application
    /// proper takes its place. Before, the starter deflated away for 60 ms and the row widened
    /// by a slot as the application appeared, then closed up again over the next 220 ms.
    #[test]
    fn a_starter_that_gives_way_to_the_application_proper_never_widens_the_row() {
        let mut replay = settled(BOTH);
        replay.open(window(10, "stub"));
        replay.run(150);
        let calm = last(&replay).clone();
        replay.mark();
        replay.close(10);
        replay.run(60);
        replay.open(window(11, "main"));
        replay.run(900);
        assert!(replay.dock.ghosts.is_empty());
        for frame in &replay.frames {
            assert!(close_to(frame.content, calm.content), "{} ms", frame.ms);
            assert!(
                frame
                    .ghosts
                    .iter()
                    .all(|(_, look, _)| *look == AnswerPose::REST)
            );
        }
        // The icons stay where they are, the application proper where the starter stood.
        for frame in &replay.frames {
            for (key, center) in frame.keys.iter().zip(&frame.centers) {
                let stood = if key == "main" { "stub" } else { key };
                let was = calm.center(stood).expect("an icon of the row");
                assert!(close_to(*center, was), "{key} at {} ms", frame.ms);
            }
        }
    }

    /// What is not a hand-over still answers: an application that opened long enough ago deflates
    /// away at once, a pinned one deflates in place.
    #[test]
    fn a_close_after_the_application_has_started_still_answers() {
        let mut replay = settled(BOTH);
        replay.open(window(10, "x"));
        replay.open(window(11, "p"));
        replay.run(HANDOVER_MS as u64 + 100);
        let wide = last(&replay).content;
        replay.mark();
        replay.close(10);
        replay.close(11);
        replay.run(100);
        // No hold: the icon is deflating within 100 ms, the pinned one too.
        let ghost = last(&replay).ghosts.first().expect("x deflates away");
        assert!(ghost.1.opacity < 0.9, "{ghost:?}");
        assert!(
            last(&replay)
                .look("p")
                .is_some_and(|look| look.opacity < 0.9)
        );
        replay.run(700);
        assert!(replay.dock.ghosts.is_empty());
        assert!(last(&replay).content < wide);
        assert_eq!(
            last(&replay).look("p"),
            Some(AnswerPose::REST),
            "back whole"
        );
    }

    /// An application that goes soon after it opened waits first (it may come back), then leaves.
    #[test]
    fn an_application_that_leaves_soon_after_it_opened_waits_then_deflates_away() {
        let mut replay = settled(BOTH);
        replay.open(window(10, "x"));
        replay.run(700);
        let wide = last(&replay).content;
        replay.mark();
        replay.close(10);
        replay.run(HOLD_MS as u64 - 16);
        assert!(untouched(&replay.frames, "x"));
        assert!(
            replay
                .frames
                .iter()
                .all(|frame| close_to(frame.content, wide))
        );
        replay.run(800);
        assert!(replay.dock.ghosts.is_empty());
        assert!(last(&replay).content < wide - 40.);
    }

    /// An application that is closed under the pointer is magnified by the wave. The icon that
    /// deflates away takes the room that magnified icon had, and starts from its size: the row
    /// (and the glass under it) neither narrows by the whole of the wave nor drops the icons toward
    /// the middle in the one frame in which the item is replaced by its ghost.
    #[test]
    fn closing_an_icon_under_the_pointer_does_not_make_the_row_jump() {
        let mut replay = settled(Setup {
            response: true,
            unpin: false,
        });
        replay.open(window(10, "x"));
        replay.run(2_000);
        let at = last(&replay).center("x").expect("x");
        replay.dock.pointer = Some(at);
        replay.dock.over_item = Some(replay.dock.apps.len() - 1);
        replay.dock.over_capsule = true;
        replay.run(400);
        replay.mark();
        let before = last(&replay).glass;
        assert!(
            before > last(&replay).content + 60.,
            "the wave widens the row"
        );
        replay.close(10);
        let after = last(&replay).glass;
        assert!(
            (before - after).abs() < 0.5,
            "the glass went from {before} to {after} in one frame"
        );
        assert!(replay.dock.ghosts[0].wave > 1.5);
    }

    /// The pointer sends no hover event for an element that is gone: the item that closes under
    /// the pointer must not stay "hovered" by its index, which names another item or none, or the
    /// wave goes on following a pointer that is over nothing.
    #[test]
    fn the_item_that_closes_under_the_pointer_is_no_longer_hovered() {
        let mut replay = settled(BOTH);
        replay.open(window(10, "x"));
        replay.run(2_000);
        let position = |replay: &Replay, key: &str| {
            replay.dock.apps.iter().position(|app| app.entry.key == key)
        };
        // Over « x », the last: the item before it closes, and « x » moves up one place.
        replay.dock.over_item = position(&replay, "x");
        let before = replay.dock.over_item;
        replay.close(3);
        assert_eq!(replay.dock.over_item, position(&replay, "x"));
        assert_ne!(replay.dock.over_item, before);
        assert!(replay.dock.over_item.is_some());
        // « x » itself closes: nothing is hovered any more.
        replay.close(10);
        assert_eq!(replay.dock.over_item, None);
        // Nothing was hovered: nothing is.
        replay.open(window(11, "z"));
        assert_eq!(replay.dock.over_item, None);
    }

    /// The Unpin and Ungroup situations have no part in what an application's close does: a close only
    /// goes through the ghost of the Dock app response, and the Effect on or off changes nothing of what
    /// is drawn, frame by frame. The `Vanish` of an unpin never starts.
    #[test]
    fn the_dock_unpin_effect_takes_no_part_in_a_close() {
        let run = |unpin: bool| {
            let mut replay = settled(Setup {
                response: true,
                unpin,
            });
            replay.open(window(10, "x"));
            replay.open(window(11, "p"));
            replay.run(2_000);
            replay.mark();
            replay.close(10);
            replay.focus(2);
            replay.run(300);
            replay.close(11);
            replay.run(900);
            assert!(replay.dock.vanish.is_none());
            replay.frames
        };
        assert_eq!(run(true), run(false));
    }

    /// A plain close, with every Effect on and off: the row only ever gets shorter, from the length
    /// before to the length after, and no icon moves faster than the closing up does.
    #[test]
    fn a_close_closes_the_row_up_from_the_length_before_to_the_length_after() {
        for setup in Setup::ALL {
            let mut replay = settled(setup);
            replay.open(window(10, "x"));
            replay.run(2_000);
            let before = last(&replay).content;
            replay.mark();
            replay.close(10);
            replay.focus(2);
            replay.run(900);
            let after = last(&replay).content;
            assert!(close_to(before - after, 48.), "{setup:?}: one slot");
            for pair in replay.frames.windows(2) {
                assert!(pair[1].content <= pair[0].content + 1e-3, "{setup:?}");
                assert!(pair[1].content >= after - 1e-3 && pair[1].content <= before + 1e-3);
                for (key, center) in pair[1].keys.iter().zip(&pair[1].centers) {
                    let was = pair[0].center(key).expect("an icon of the row");
                    let step = (center - was).abs();
                    // Without the Effect the row shortens at once; with it, a few pixels a frame.
                    assert!(!setup.response || step < 8., "{setup:?} {step}");
                }
            }
        }
    }

    // ---- Answers to what happens without a click on the icon ----------------------------

    /// Is the icon of `key` pressed now?
    fn pressed(replay: &Replay, key: &str) -> bool {
        replay
            .dock
            .focus_answers
            .iter()
            .any(|press| press.key == key)
    }

    /// The launches under way, by key.
    fn launching(replay: &Replay) -> Vec<&str> {
        replay
            .dock
            .launches
            .iter()
            .map(|launch| launch.key.as_str())
            .collect()
    }

    /// An application takes the focus, from wherever: its icon presses as for a click on the Dock.
    /// The same application keeping it, and the focus going to nothing that the Dock lists (the
    /// desktop, the Dock itself), press nothing.
    #[test]
    fn an_application_that_takes_the_focus_from_anywhere_presses_its_icon() {
        let mut replay = settled(BOTH);
        assert!(replay.dock.focus_answers.is_empty());

        // Alt+Tab to « a », a click on the window of « b », then « y », which is not pinned.
        replay.focus(1);
        assert!(pressed(&replay, "a"));
        let now = replay.now();
        assert!(close_to(
            replay.dock.sunk("a", now + Duration::from_millis(75)),
            3.
        ));
        replay.run(200);
        assert!(replay.dock.focus_answers.is_empty(), "150 ms, and over");
        replay.focus(2);
        assert!(pressed(&replay, "b") && !pressed(&replay, "a"));
        replay.run(200);
        replay.focus(3);
        assert!(pressed(&replay, "y"));
        replay.run(200);

        // It keeps the focus: the state is published again, nothing happens.
        replay.focus(3);
        assert!(replay.dock.focus_answers.is_empty());
        // The focus goes to the desktop or to the Dock itself: nobody holds it.
        replay.blur();
        assert!(replay.dock.focus_answers.is_empty());
        // From the desktop to an application: it takes the focus.
        replay.focus(3);
        assert!(pressed(&replay, "y"));
    }

    /// The press follows the Effect, as it does for a click: none of its choices (the focus set to
    /// none, no Effect, Windows animations off) and no sight of the Dock (retracted) press anything.
    #[test]
    fn a_focus_presses_nothing_without_the_effect_or_animations_or_a_dock_that_is_seen() {
        for (response, reduced_motion, hidden, none) in [
            (false, false, false, false),
            (true, true, false, false),
            (true, false, true, false),
            (true, false, false, true),
        ] {
            let mut replay = settled(Setup {
                response,
                unpin: true,
            });
            replay.dock.reduced_motion = reduced_motion;
            replay.dock.hide.hidden = hidden;
            if none && let Some(effect) = replay.dock.app_response.as_mut() {
                effect.focus = loof_style::FocusAnimation::None;
            }
            replay.focus(1);
            replay.focus(2);
            assert!(
                replay.dock.focus_answers.is_empty(),
                "{response} {reduced_motion} {hidden} {none}"
            );
        }

        // A Dock that was retracted compares the next focus with the one it saw meanwhile: it does
        // not press the application that took it while no one could see.
        let mut replay = settled(BOTH);
        replay.dock.hide.hidden = true;
        replay.focus(1);
        replay.dock.hide.hidden = false;
        replay.run(100);
        replay.focus(1);
        assert!(replay.dock.focus_answers.is_empty());
    }

    /// The state a Dock starts with holds a focus already: that is not an application taking it. A
    /// Dock set aside (covered, or its applications unlisted) and brought back compares nothing
    /// with the focus it knew before.
    #[test]
    fn the_first_state_and_the_first_after_the_dock_was_set_aside_press_nothing() {
        let mut windows = vec![window(1, "a"), window(2, "b")];
        windows[1].focused = true;
        let mut replay = Replay::new(BOTH, &["a", "b"], windows);
        assert!(
            replay.dock.focus_answers.is_empty(),
            "the focus the shell began with"
        );
        replay.focus(1);
        assert!(pressed(&replay, "a"), "and the next one does");

        replay.run(300);
        replay.dock.focus_known = false;
        replay.focus(2);
        assert!(
            replay.dock.focus_answers.is_empty(),
            "the baseline after a covered Dock"
        );
        replay.focus(1);
        assert!(pressed(&replay, "a"), "then it compares again");
    }

    /// A click on the Dock presses the icon itself; the focus the core publishes a moment later is
    /// its echo and presses nothing more. A click that nothing followed does not hold back a focus
    /// that comes much later.
    #[test]
    fn the_focus_that_follows_a_click_on_the_dock_is_not_pressed_twice() {
        let mut replay = settled(BOTH);
        replay.click("a");
        let clicked = replay.dock.focus_answers.clone();
        assert_eq!(clicked.len(), 1);
        replay.run(90);
        replay.focus(1);
        assert_eq!(
            replay.dock.focus_answers, clicked,
            "the press of the click, not a second one"
        );

        // The echo answered one focus: « a » taking it again from elsewhere presses.
        replay.run(400);
        replay.focus(2);
        replay.run(400);
        replay.focus(1);
        assert!(pressed(&replay, "a"));

        // A click that is followed 1.5 s later by a focus: too late to be its echo.
        replay.run(400);
        replay.blur();
        replay.click("a");
        replay.run(1_500);
        assert!(replay.dock.focus_answers.is_empty());
        replay.focus(1);
        assert!(pressed(&replay, "a"));

        // A click on « a » that minimizes it, then the next window takes the focus: « b » presses.
        replay.run(400);
        replay.click("a");
        replay.minimize(1, true);
        replay.focus(2);
        assert!(pressed(&replay, "b"));
    }

    /// Restoring a minimized window gives it the focus again: that is a focus taken. Minimizing it
    /// is not.
    #[test]
    fn a_restored_application_presses_and_a_minimized_one_does_not() {
        let mut replay = settled(BOTH);
        replay.focus(1);
        replay.run(300);
        replay.minimize(1, true);
        replay.blur();
        assert!(
            replay.dock.focus_answers.is_empty(),
            "minimizing presses nothing"
        );
        replay.run(300);
        replay.minimize(1, false);
        replay.focus(1);
        assert!(pressed(&replay, "a"), "restored, it takes the focus");
    }

    /// An application that has just been launched is not pressed when its window takes the focus:
    /// its launch answered, whatever started it.
    #[test]
    fn an_application_that_was_just_launched_is_not_pressed_when_its_window_takes_the_focus() {
        // A click on an idle pin.
        let mut replay = settled(BOTH);
        replay.click("p");
        assert_eq!(launching(&replay), ["p"]);
        replay.run(700);
        replay.open(window(10, "p"));
        replay.focus(10);
        assert!(replay.dock.focus_answers.is_empty(), "its launch answers");
        // The hop under way (600 ms hops, two at least) goes on to its end at 1 200 ms.
        replay.run(700);
        assert!(replay.dock.launches.is_empty());

        // An application opened from elsewhere: its window shows up and takes the focus.
        replay.open(window(11, "z"));
        replay.focus(11);
        assert!(
            replay.dock.focus_answers.is_empty(),
            "it just got its window"
        );

        // Much later it is an application like another.
        replay.run(2_000);
        replay.focus(2);
        replay.run(300);
        replay.focus(11);
        assert!(pressed(&replay, "z"));
    }

    /// The Launcher launches an application the Dock holds: its icon launches at once, before any
    /// window, until the window appears; and a state that carries the same start again plays
    /// nothing more.
    #[test]
    fn a_launch_told_by_the_launcher_plays_on_the_icon_until_its_window_appears() {
        let mut replay = settled(BOTH);
        replay.tell("p", StartSource::Launcher);
        assert_eq!(launching(&replay), ["p"]);
        let lifted = |replay: &Replay| {
            let entry = &replay
                .dock
                .apps
                .iter()
                .find(|a| a.entry.key == "p")
                .unwrap()
                .entry;
            replay
                .dock
                .launch_pose(entry, replay.now())
                .map(|pose| pose.lift)
        };
        replay.run(1_250);
        assert_eq!(launching(&replay), ["p"], "it waits for the window");
        assert!(lifted(&replay).is_some_and(|lift| lift > 0.));
        // The neighbours do not move.
        assert!(
            replay
                .dock
                .launch_pose(&replay.dock.apps[0].entry, replay.now())
                .is_none()
        );

        // The window is listed, the core stops telling the start: the hop under way (the third,
        // 1 200–1 800 ms) goes on to its end, then the icon settles in 120 ms.
        replay.untell("p");
        replay.open(window(10, "p"));
        replay.run(200);
        assert_eq!(launching(&replay), ["p"], "the hop goes on");
        assert!(lifted(&replay).is_some_and(|lift| lift > 0.));
        replay.run(800);
        assert!(replay.dock.launches.is_empty());
        assert!(lifted(&replay).is_none());

        // States keep coming with the start told: nothing is played again.
        replay.told.push(Starting {
            app_key: "p".into(),
            source: StartSource::Launcher,
            seq: 1,
        });
        replay.focus(2);
        replay.focus(1);
        assert!(replay.dock.launches.is_empty(), "played once");
    }

    /// The Launcher starts another instance of an application that runs: the icon launches until
    /// a new window appears, as "New instance" in its menu does.
    #[test]
    fn a_launch_told_by_the_launcher_for_a_running_application_waits_for_a_new_window() {
        let mut replay = settled(BOTH);
        replay.tell("a", StartSource::Launcher);
        assert_eq!(launching(&replay), ["a"]);
        replay.run(1_000);
        assert_eq!(launching(&replay), ["a"]);
        replay.open(window(10, "a"));
        // The hop under way (the second, 600–1 200 ms) goes on to its end, then the icon settles.
        replay.run(200);
        assert_eq!(launching(&replay), ["a"]);
        replay.run(200);
        assert!(replay.dock.launches.is_empty());
    }

    /// The first window of a pinned application that is not running shows before the core lists it:
    /// the icon launches from then on, until its window appears.
    #[test]
    fn the_first_window_of_a_pinned_application_launches_its_icon_until_it_is_listed() {
        let mut replay = settled(BOTH);
        replay.tell("p", StartSource::FirstWindow);
        assert_eq!(launching(&replay), ["p"]);
        replay.run(2_000);
        assert_eq!(launching(&replay), ["p"]);
        replay.untell("p");
        replay.open(window(10, "p"));
        // The hop under way (the fourth, 1 800–2 400 ms) goes on to its end, then the icon settles.
        replay.run(200);
        assert_eq!(launching(&replay), ["p"]);
        replay.run(400);
        assert!(replay.dock.launches.is_empty());
    }

    /// The window shows up at once after the start was told: the icon is not cut short whoever
    /// started it, the first window of a process or the Launcher: it plays two cycles (600 ms
    /// each) and settles.
    #[test]
    fn a_window_listed_at_once_after_the_start_still_gets_two_cycles_whoever_told_it() {
        let mut replay = settled(BOTH);
        replay.tell("p", StartSource::FirstWindow);
        replay.run(40);
        replay.untell("p");
        replay.open(window(10, "p"));
        replay.run(300);
        assert_eq!(launching(&replay), ["p"], "300 ms in, the cycle goes on");
        let lifted = replay
            .dock
            .launch_pose(&replay.dock.apps[2].entry, replay.now())
            .map(|pose| pose.lift);
        assert!(lifted.is_some_and(|lift| lift > 1.), "{lifted:?}");
        replay.run(1_200);
        assert!(replay.dock.launches.is_empty(), "two cycles, then settled");

        let mut replay = settled(BOTH);
        replay.tell("p", StartSource::Launcher);
        replay.run(40);
        replay.untell("p");
        replay.open(window(10, "p"));
        replay.run(300);
        assert_eq!(launching(&replay), ["p"], "the second cycle goes on");
        replay.run(1_000);
        assert!(replay.dock.launches.is_empty(), "two cycles, then settled");
    }

    /// The core tells the start just after it listed the window (the shell hook and the window
    /// tracking race): the window is there already, the icon plays a single cycle and settles, and
    /// the focus its window took a moment ago was not pressed.
    #[test]
    fn a_start_told_just_after_the_window_plays_a_single_cycle() {
        let mut replay = settled(BOTH);
        replay.open(window(10, "p"));
        replay.focus(10);
        assert!(
            replay.dock.focus_answers.is_empty(),
            "it just got its window"
        );
        replay.tell("p", StartSource::FirstWindow);
        assert_eq!(launching(&replay), ["p"]);
        assert!(!replay.dock.launches[0].waiting(), "nothing to wait for");
        replay.run(1_500);
        assert!(replay.dock.launches.is_empty(), "one cycle, then settled");
    }

    /// An application that is not pinned has no icon to launch. When its window gives it one, the
    /// icon plays a single cycle, as the core had told it would; it does not wait for ever.
    #[test]
    fn an_application_without_an_icon_plays_one_cycle_when_its_window_gives_it_one() {
        for source in [StartSource::Launcher, StartSource::FirstWindow] {
            let mut replay = settled(BOTH);
            replay.tell("z", source);
            assert!(replay.dock.launches.is_empty(), "no icon to answer");
            assert!(
                !replay.dock.expected.is_empty(),
                "{source:?}: it is expected"
            );
            replay.run(800);
            let wide = last(&replay).content;
            replay.open(window(10, "z"));
            assert_eq!(launching(&replay), ["z"], "{source:?}");
            assert!(!replay.dock.launches[0].waiting());
            // Its first focus is the cycle's, not a press.
            replay.focus(10);
            assert!(replay.dock.focus_answers.is_empty());
            replay.run(1_500);
            assert!(replay.dock.launches.is_empty(), "{source:?}: over");
            assert!(replay.dock.expected.is_empty());
            // The row got its slot, the cycle moved nothing of it.
            assert!(last(&replay).content > wide);
        }

        // Four seconds without a window: nothing is expected any more.
        let mut replay = settled(BOTH);
        replay.tell("z", StartSource::Launcher);
        replay.run(4_100);
        replay.open(window(10, "z"));
        assert!(replay.dock.launches.is_empty(), "it came too late");
        assert!(replay.dock.expected.is_empty());
    }

    /// Nothing is told for an Effect that is off, a launch set to none, Windows animations off or a
    /// Dock that is retracted (no one would see it).
    #[test]
    fn a_start_plays_nothing_without_the_effect_or_animations_or_a_dock_that_is_seen() {
        for (response, reduced_motion, hidden, none) in [
            (false, false, false, false),
            (true, true, false, false),
            (true, false, true, false),
            (true, false, false, true),
        ] {
            let mut replay = settled(Setup {
                response,
                unpin: false,
            });
            replay.dock.reduced_motion = reduced_motion;
            replay.dock.hide.hidden = hidden;
            if none && let Some(effect) = replay.dock.app_response.as_mut() {
                effect.launch = loof_style::LaunchAnimation::None;
            }
            replay.tell("p", StartSource::Launcher);
            replay.tell("z", StartSource::FirstWindow);
            assert!(
                replay.dock.launches.is_empty() && replay.dock.expected.is_empty(),
                "{response} {reduced_motion} {hidden} {none}"
            );
        }
    }

    /// An application that starts and has windows already (the Launcher starts a second instance,
    /// a splash screen) is not deflated when the splash screen goes: the launch that answers it is
    /// a launch like another.
    #[test]
    fn a_launch_told_by_the_core_keeps_the_close_rules_of_a_launch() {
        let mut replay = settled(BOTH);
        replay.tell("p", StartSource::FirstWindow);
        replay.open(window(10, "p"));
        replay.run(30);
        replay.open(window(11, "p"));
        replay.close(10);
        replay.run(900);
        assert!(replay.dock.close_answers.is_empty() && replay.dock.ghosts.is_empty());
        assert_eq!(last(&replay).look("p"), Some(AnswerPose::REST));
    }
}

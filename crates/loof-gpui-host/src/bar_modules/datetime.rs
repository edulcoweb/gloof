//! The timer on the chip of the Date & time Module. The calendar Flyout and its Timer tab
//! are in `calendar/timer.rs`; the clock itself is `bar.rs`'s.
//!
//! While a timer, a Pomodoro or a stopwatch counts, the chip adds a ring and the time left after
//! the clock (`timer_chip`: `remaining`, `ring`, or `none`). The core publishes the state when it
//! changes; the Bar keeps the last one and counts the time itself, from the deadline in it:
//!
//! - One task, alive only while something counts and a chip shows it, wakes the Bar when the
//!   figure changes (once a second, at the pace of the deadline and not of the wall clock, so the
//!   seconds never lag). Nothing runs when nothing counts.
//! - An end calls: the segment gets a halo in the `primary-200` colour that beats once every
//!   1.1 s, for a minute at most and then stays lit, until the notification or the chip is clicked
//!   (a click on a calling chip only acknowledges). Under reduced motion the halo is lit and
//!   still, and the information stays.
//! - A segment is as wide as the widest figure it can show, so the chip widens once, at the start,
//!   never on a tick.

use std::time::{Duration, Instant};

use gpui::{AnyElement, BoxShadow, Context, FontWeight, Timer, div, img, point, prelude::*, px};
use loof_ipc::datetime::{ChipMode, Kind, Phase, Run, Session, TimerStatus};
use serde_json::{Value, json};

use super::Module;
use crate::bar::Bar;
use crate::calendar::TimerOptions;

/// How long the halo beats: a minute, then it stays lit.
const BEATS: Duration = Duration::from_secs(60);
/// One beat of the halo.
const BEAT: f32 = 1.1;
/// The frame step of the halo's beat.
const PULSE_STEP: Duration = Duration::from_millis(60);

/// How lit the halo is, 0-1: `since` is how long the call has gone on. Still under reduced motion,
/// and after [`BEATS`].
fn halo(since: Duration, reduced: bool) -> f32 {
    if reduced || since >= BEATS {
        return 0.7;
    }
    let phase = since.as_secs_f32() / BEAT * std::f32::consts::TAU;
    0.2 + 0.8 * (0.5 - 0.5 * phase.cos())
}

/// The widest figure the segment keeps room for.
fn widest(session: &Session) -> &'static str {
    let hour = 3_600_000;
    let long = match session.kind {
        Kind::Stopwatch => session.elapsed_ms(crate::calendar::now_ms()) >= hour,
        _ => session.total_ms >= hour,
    };
    if long { "0:00:00" } else { "00:00" }
}

impl Bar {
    /// The state of the timer the core last published.
    pub(crate) fn timer_status(&self) -> Option<&TimerStatus> {
        self.timer.as_ref()
    }

    /// Reads a `datetime` event. The tasks that follow it are started by [`Bar::sync_timer`], which
    /// has a context.
    pub(in crate::bar) fn record_timer(&mut self, payload: &Value) {
        let status = TimerStatus::from_payload(payload);
        let calls = status.as_ref().is_some_and(TimerStatus::calls);
        let called = self.timer.as_ref().is_some_and(TimerStatus::calls);
        if calls && !called {
            self.call_since = Some(Instant::now());
        } else if !calls {
            self.call_since = None;
        }
        self.timer = status;
        self.timer_dirty = true;
    }

    /// Whether any Date & time chip of this Bar shows what counts.
    fn timer_on_chip(&self) -> bool {
        self.zones.iter().flatten().any(|module| {
            matches!(module, Module::DateTime { timer, .. } if timer.chip != ChipMode::None)
        })
    }

    /// Starts again the tasks that draw the chip's timer, after the state or the declaration
    /// changed: the older ones end at their next wake-up.
    pub(crate) fn sync_timer(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.timer_dirty) {
            return;
        }
        self.timer_gen += 1;
        let generation = self.timer_gen;
        let Some(status) = self.timer.clone() else {
            return;
        };
        if !self.timer_on_chip() {
            return;
        }
        if status.counts() {
            cx.spawn(async move |bar, cx| {
                loop {
                    let wait = bar.update(cx, |bar, _| {
                        let session = bar.timer.as_ref()?.session.as_ref()?;
                        (bar.timer_gen == generation && session.counts()).then(|| {
                            let now = crate::calendar::now_ms();
                            Duration::from_millis(session.next_change_ms(now, false) + 15)
                        })
                    });
                    let Ok(Some(wait)) = wait else {
                        return;
                    };
                    Timer::after(wait).await;
                    let alive = bar.update(cx, |bar, cx| {
                        if bar.timer_gen != generation {
                            return false;
                        }
                        if !bar.covered {
                            cx.notify();
                        }
                        true
                    });
                    if !alive.unwrap_or(false) {
                        return;
                    }
                }
            })
            .detach();
        }
        if status.calls() && !self.reduced_motion {
            cx.spawn(async move |bar, cx| {
                loop {
                    let beating = bar.update(cx, |bar, cx| {
                        let live = bar.timer_gen == generation
                            && bar.call_since.is_some_and(|since| since.elapsed() < BEATS);
                        if live && !bar.covered {
                            cx.notify();
                        }
                        live
                    });
                    if !beating.unwrap_or(false) {
                        // The last frame: the halo stays lit.
                        let _ = bar.update(cx, |bar, cx| {
                            if bar.timer_gen == generation && !bar.covered {
                                cx.notify();
                            }
                        });
                        return;
                    }
                    Timer::after(PULSE_STEP).await;
                }
            })
            .detach();
        }
    }

    /// Stops the call of an end: the session that ended and the alarm that rings.
    pub(in crate::bar) fn acknowledge_timer(&self) {
        if let Some(status) = &self.timer {
            if status.session.as_ref().is_some_and(Session::calls) {
                self.send(loof_ipc::datetime::method::DISMISS, json!({}));
            }
            if status.ringing.is_some() {
                self.send(loof_ipc::datetime::method::DISMISS_ALARM, json!({}));
            }
        }
    }

    /// The segment the chip adds after the clock while something counts or calls, or `None`.
    pub(in crate::bar) fn timer_segment(
        &self,
        options: &TimerOptions,
        scale: f32,
    ) -> Option<AnyElement> {
        if options.chip == ChipMode::None {
            return None;
        }
        let status = self.timer.as_ref()?;
        let theme = &self.theme.timer_chip;
        let color = crate::dock_theme::color;
        let now = crate::calendar::now_ms();
        let size = theme.size;
        // What the segment shows: the ring (or a glyph) and the figure.
        let (glyph, figure, widest, dim) = if let Some(ringing) = &status.ringing {
            (
                self.windy(
                    img(crate::glyphs::timer("alarm", theme.progress, size, scale)).size(px(size)),
                ),
                ringing.time(),
                "00:00",
                false,
            )
        } else {
            let session = status.session.as_ref()?;
            let ring = match session.kind {
                Kind::Stopwatch => img(crate::glyphs::timer("timer", theme.progress, size, scale)),
                _ => {
                    let progress =
                        if session.kind == Kind::Pomodoro && session.phase == Phase::Break {
                            theme.rest
                        } else {
                            theme.progress
                        };
                    img(crate::glyphs::timer_ring(
                        session.fraction(now),
                        2. / size,
                        theme.track,
                        progress,
                        size,
                        scale,
                    ))
                }
            }
            .size(px(size));
            (
                self.windy(ring),
                crate::calendar::timer_figure(session, now),
                widest(session),
                session.run == Run::Paused,
            )
        };
        let text = (options.chip == ChipMode::Remaining)
            .then(|| super::gpu::fixed(figure, widest, color(theme.remaining)));
        let calling = status.calls();
        let beat = self
            .call_since
            .map_or(0.7, |since| halo(since.elapsed(), self.reduced_motion));
        let attention = crate::popup_theme::current().primary_attention;
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .when(dim, |segment| segment.opacity(0.6))
                .when(calling, |segment| {
                    segment.rounded_full().px(px(5.)).shadow(vec![BoxShadow {
                        color: color(loof_style::Rgba {
                            a: 0.7 * beat,
                            ..attention
                        })
                        .into(),
                        offset: point(px(0.), px(0.)),
                        blur_radius: px(6.),
                        spread_radius: px(2. * beat),
                    }])
                })
                .child(glyph)
                .children(text)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_halo_beats_for_a_minute_and_then_stays_lit_and_still_when_reduced() {
        let at = |seconds: f32| Duration::from_secs_f32(seconds);
        // It starts dim, is brightest half a beat later and dim again after a whole one.
        assert!((halo(at(0.), false) - 0.2).abs() < 1e-3);
        assert!((halo(at(0.55), false) - 1.).abs() < 1e-3);
        assert!((halo(at(1.1), false) - 0.2).abs() < 1e-2);
        // After the minute, and under reduced motion: lit and still.
        assert_eq!(halo(at(61.), false), 0.7);
        assert_eq!(halo(at(0.), true), 0.7);
        assert_eq!(halo(at(0.55), true), 0.7);
    }

    #[test]
    fn the_segment_keeps_room_for_an_hour_when_the_session_is_long() {
        let session = |total_ms: u64| Session {
            total_ms,
            ..Session::default()
        };
        assert_eq!(widest(&session(25 * 60_000)), "00:00");
        assert_eq!(widest(&session(60 * 60_000)), "0:00:00");
        assert_eq!(widest(&session(90 * 60_000)), "0:00:00");
    }

    #[test]
    fn the_chip_adds_a_segment_only_while_something_counts_or_calls_and_a_chip_shows_it() {
        let mut bar = crate::bar::Bar::new(
            loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
            std::path::PathBuf::new(),
            std::sync::mpsc::channel().0,
            false,
        );
        let remaining = TimerOptions::default();
        let ring = TimerOptions {
            chip: ChipMode::Ring,
            ..TimerOptions::default()
        };
        let none = TimerOptions {
            chip: ChipMode::None,
            ..TimerOptions::default()
        };
        // Nothing is known, then nothing counts: the clock stays the clock.
        assert!(bar.timer_segment(&remaining, 1.).is_none());
        bar.record_timer(&json!({ "alarms": [{ "id": 1, "enabled": true }] }));
        assert!(bar.timer_segment(&remaining, 1.).is_none());
        // A session shows, unless the Module asks for nothing.
        bar.record_timer(&json!({ "session": {
            "kind": "timer", "run": "running", "total_ms": 60_000, "deadline": i64::MAX / 2 } }));
        assert!(bar.timer_segment(&remaining, 1.).is_some());
        assert!(bar.timer_segment(&ring, 1.).is_some());
        assert!(bar.timer_segment(&none, 1.).is_none());
        // An alarm that rings calls, even with no session.
        bar.record_timer(&json!({ "ringing": { "hour": 7, "minute": 30 } }));
        assert!(bar.timer_segment(&remaining, 1.).is_some());
        assert!(bar.timer_status().unwrap().calls());
    }

    #[test]
    fn an_event_remembers_the_status_and_when_a_call_began() {
        let mut bar = crate::bar::Bar::new(
            loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
            std::path::PathBuf::new(),
            std::sync::mpsc::channel().0,
            false,
        );
        assert!(bar.timer_status().is_none());
        bar.record_timer(&json!({ "session": { "kind": "timer", "run": "running", "total_ms": 60_000, "deadline": 5 } }));
        assert!(bar.timer_status().unwrap().counts());
        assert!(bar.call_since.is_none());
        assert!(bar.timer_dirty);
        bar.record_timer(
            &json!({ "session": { "kind": "timer", "run": "ended", "total_ms": 60_000 } }),
        );
        let began = bar.call_since.expect("a call began");
        // The same call going on does not begin again.
        bar.record_timer(&json!({ "session": { "kind": "timer", "run": "ended", "total_ms": 60_000 }, "alarms": [] }));
        assert_eq!(bar.call_since, Some(began));
        // The end of the call.
        bar.record_timer(&json!({}));
        assert!(bar.call_since.is_none());
        // Anything but an object is no status.
        bar.record_timer(&json!("nope"));
        assert!(bar.timer_status().is_none());
    }

    /// The chips of the Module in every state, under both shipped Themes and both grounds, written
    /// to `<target>/captures-theme/<theme>/datetime-chips-<ground>.png`, one Bar per state, from
    /// the top: the clock alone, a timer counting (`remaining`), the ring alone, a paused timer, a
    /// Pomodoro break, a stopwatch, a timer that ended (the call), an alarm that rings (the call).
    /// `LOOF_THEME_CAPTURE_ONLY=<id>` keeps one Theme.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_timer_chips() {
        use gpui::{
            AppContext, Application, Bounds, Render, WindowBackgroundAppearance, WindowBounds,
            WindowKind, WindowOptions,
        };

        /// The Bars laid on a plain ground, one under the other.
        struct Stack {
            color: u32,
            rows: Vec<gpui::AnyView>,
        }

        impl Render for Stack {
            fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .bg(gpui::rgb(self.color))
                    .flex()
                    .flex_col()
                    .children(
                        self.rows
                            .iter()
                            .map(|row| div().h(px(36.)).child(row.clone())),
                    )
            }
        }

        const STATES: [(&str, &str, &str); 8] = [
            ("idle", "idle", "remaining"),
            ("running", "running", "remaining"),
            ("ring", "running", "ring"),
            ("paused", "paused", "remaining"),
            ("break", "break", "remaining"),
            ("stopwatch", "stopwatch", "remaining"),
            ("finished", "finished", "remaining"),
            ("alarm", "alarm", "remaining"),
        ];
        const SIZE: (f32, f32) = (330., 36. * STATES.len() as f32);
        let mut shots = Vec::new();
        for (theme, values) in crate::theme_captures::themes() {
            let style = crate::theme_captures::style(
                &[
                    loof_style::bar::tokens(),
                    loof_style::systray::drag(),
                    loof_style::popup::tokens(),
                ]
                .concat(),
                &values,
            );
            for (ground, color) in crate::theme_captures::GROUNDS {
                let target = std::env::var_os("CARGO_TARGET_DIR")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| {
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
                    });
                let dir = target.join("captures-theme").join(theme);
                std::fs::create_dir_all(&dir).expect("output folder");
                shots.push((
                    dir.join(format!("datetime-chips-{ground}.png")),
                    *color,
                    style.clone(),
                ));
            }
        }
        let expected = shots.len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (path, color, style) in shots {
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
                        |_, cx| {
                            let rows = STATES
                                .iter()
                                .map(|(_, status, chip)| {
                                    let (commands, core) = std::sync::mpsc::channel();
                                    std::mem::forget(core);
                                    let bar = cx.new(|cx| {
                                        let mut bar = Bar::new(
                                            loof_ipc::SurfaceId::new_public("bar")
                                                .expect("surface id"),
                                            std::path::PathBuf::new(),
                                            commands,
                                            false,
                                        );
                                        bar.set_style(&style, true);
                                        bar.without_material();
                                        bar.configure(
                                            &json!({ "edge": "top", "end": [
                                                { "type": "datetime", "options": {
                                                    "timer_chip": chip } }
                                            ] }),
                                            true,
                                            cx,
                                        );
                                        bar.feed_at(
                                            "datetime",
                                            crate::calendar::timer_states::status(status),
                                            Instant::now(),
                                        );
                                        bar
                                    });
                                    gpui::AnyView::from(bar)
                                })
                                .collect();
                            cx.new(|_| Stack { color, rows })
                        },
                    )
                    .expect("window");
                windows.push((handle, path));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| {
                            crate::module_flyout::capture::park(window, SIZE)
                        });
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, path) in &windows {
                    match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                        Ok(()) => done.borrow_mut().push(path.clone()),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        for path in written.borrow().iter() {
            eprintln!("[capture] {}", path.display());
        }
        assert_eq!(written.borrow().len(), expected, "a capture failed");
    }
}

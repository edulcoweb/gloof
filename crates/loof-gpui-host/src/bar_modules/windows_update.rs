//! The Windows Update Module of the Bar: its chip. Its Flyout is in `flyouts/windows_update.rs`.
//!
//! The chip is visible only when it has something to say: a circular arrow in the warn colour and
//! "Restart required" (or "Restart 03:00" when Windows plans a time) while Windows waits for a
//! restart; with `show = "pending"`, also a tray arrow and the number of updates ready to install.
//! A click opens Windows Update (`click = "tool"`) or the Flyout (`click = "flyout"`); with the
//! tool, a right click opens the Flyout.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, FontWeight, MouseButton, SharedString, div, img, prelude::*, px};
use loof_ipc::windows_update::{TOPIC, WindowsUpdateState, method};
use serde_json::{Value, json};

use crate::bar::{Bar, RESOURCE_ICON, Reaction};
use crate::bar_theme::ChipKind;

use super::Kind;

/// What a click on the chip does (`click`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Click {
    Tool,
    Flyout,
}

/// The options of the Module, as the config declares them: an absent or unknown value is the
/// product default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    /// Also visible while updates are ready to install (`show = "pending"`).
    pub pending: bool,
    pub click: Click,
    /// The words next to the glyph.
    pub label: bool,
}

/// What the chip draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    /// Windows waits for a restart, at `time` if it plans one.
    Restart { time: Option<String> },
    /// `count` updates are ready to install.
    Pending { count: u32 },
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            pending: text("show") == Some("pending"),
            click: match text("click") {
                Some("flyout") => Click::Flyout,
                _ => Click::Tool,
            },
            label: options
                .get("label")
                .and_then(Value::as_bool)
                .unwrap_or(true),
        }
    }

    /// What the chip draws for `state`; `None`: nothing, and no chip. A restart always wins over
    /// the updates that wait: it is what the user has to do.
    pub(crate) fn content(&self, state: &WindowsUpdateState) -> Option<Content> {
        if state.restart {
            return Some(Content::Restart {
                time: state.scheduled.map(|planned| planned.clock()),
            });
        }
        (self.pending && state.watching && state.pending > 0).then_some(Content::Pending {
            count: state.pending,
        })
    }

    /// Whether the core has to be told to count the pending updates: only a Bar that shows them
    /// asks, and only while the core says it does not count (it forgets with a restart). A Bar
    /// never asks it to stop: another Bar may show them.
    pub(crate) fn must_watch(&self, state: &WindowsUpdateState) -> bool {
        self.pending && !state.watching
    }

    /// A right click opens the Flyout when a left click does not.
    fn right_click_opens(&self) -> bool {
        self.click != Click::Flyout
    }
}

impl Content {
    /// The words of the chip.
    fn words(&self) -> String {
        match self {
            Self::Restart { time: Some(time) } => format!("Restart {time}"),
            Self::Restart { time: None } => "Restart required".to_owned(),
            Self::Pending { count } => count.to_string(),
        }
    }
}

/// How a click answers: always a control, since both clicks do something.
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// The state the `windows_update` topic last carried; nothing known is nothing to say.
fn state_of(value: Option<&Value>) -> WindowsUpdateState {
    value
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// At least this long between two requests to count the pending updates: the core answers with
/// `watching` at once, so a second request only happens for a core that forgot.
const ASK_EVERY: Duration = Duration::from_secs(10);

thread_local! {
    /// When this process last asked the core to count the pending updates.
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Whether a request made now is not a repeat of one made `asked` ago.
fn may_ask(asked: Option<Instant>, now: Instant) -> bool {
    asked.is_none_or(|asked| now.saturating_duration_since(asked) >= ASK_EVERY)
}

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the
    /// `windows_update` topic is `self.values["windows_update"]`.
    pub(super) fn windows_update_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let state = state_of(self.values.get(TOPIC));
        if options.must_watch(&state) && ASKED.with(|asked| may_ask(asked.get(), Instant::now())) {
            ASKED.with(|asked| asked.set(Some(Instant::now())));
            self.send(method::WATCH_PENDING, json!({ "pending": true }));
        }
        let content = options.content(&state)?;
        // The restart is the warn colour; the updates that wait are not an alarm.
        let glyph = match content {
            Content::Restart { .. } => {
                crate::glyphs::windows_update(false, self.theme.badge, RESOURCE_ICON, scale)
            }
            Content::Pending { .. } => {
                crate::glyphs::windows_update(true, self.theme.text, RESOURCE_ICON, scale)
            }
        };
        let words = options.label.then(|| {
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(crate::dock_theme::color(self.theme.text))
                .child(SharedString::from(content.words()))
        });
        let key = id.clone();
        let probe_key = id.clone();
        let chip = div()
            .id(SharedString::from(id))
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .map(|chip| self.control(Some(ChipKind::WindowsUpdate)).apply(chip))
            .child(self.windy(img(glyph).flex_none().size(px(RESOURCE_ICON))))
            .children(words)
            .child(crate::bar::probe(&self.layout, move |layout, bounds| {
                layout.items.insert(probe_key.clone(), bounds);
            }));
        let chip = match options.click {
            // The Flyout opens on the press, like the Bar's other popups: a second press closes it.
            Click::Flyout => chip.on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let key = key.clone();
                    move |bar, event: &gpui::MouseDownEvent, window, cx| {
                        bar.open_module_flyout(
                            Kind::WindowsUpdate,
                            &key,
                            event.position.x,
                            window,
                            cx,
                        )
                    }
                }),
            ),
            Click::Tool => chip.on_click(cx.listener(|bar, _, _, _| {
                bar.send(method::OPEN, json!({}));
            })),
        };
        Some(if options.right_click_opens() {
            chip.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    // Its Flyout is its menu: the Bar behind it offers nothing.
                    cx.stop_propagation();
                    bar.open_module_flyout(Kind::WindowsUpdate, &key, event.position.x, window, cx)
                }),
            )
            .into_any_element()
        } else {
            chip.into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use loof_ipc::windows_update::LocalTime;

    use super::*;

    fn state(restart: bool, pending: u32, watching: bool) -> WindowsUpdateState {
        WindowsUpdateState {
            restart,
            pending,
            watching,
            ..WindowsUpdateState::default()
        }
    }

    #[test]
    fn the_defaults_are_the_registry_ones() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                pending: false,
                click: Click::Tool,
                label: true,
            }
        );
        assert_eq!(Options::parse(&json!({})), options);
        // An unknown value is the default, not an error.
        assert_eq!(
            Options::parse(&json!({ "show": "always", "click": "toaster", "label": "yes" })),
            options
        );
    }

    #[test]
    fn each_option_reads_its_values() {
        let options = Options::parse(&json!({
            "show": "pending",
            "click": "flyout",
            "label": false
        }));
        assert!(options.pending);
        assert_eq!(options.click, Click::Flyout);
        assert!(!options.label);
    }

    #[test]
    fn the_chip_is_hidden_unless_a_restart_is_due_or_updates_wait_and_were_asked_for() {
        let restart_only = Options::parse(&json!({}));
        assert_eq!(restart_only.content(&state(false, 0, false)), None);
        // Updates wait, but nobody asked to see them.
        assert_eq!(restart_only.content(&state(false, 3, true)), None);
        assert_eq!(
            restart_only.content(&state(true, 0, false)),
            Some(Content::Restart { time: None })
        );
        let pending = Options::parse(&json!({ "show": "pending" }));
        assert_eq!(pending.content(&state(false, 0, true)), None);
        assert_eq!(
            pending.content(&state(false, 3, true)),
            Some(Content::Pending { count: 3 })
        );
        // The core does not count (yet): a count it published before is not shown.
        assert_eq!(pending.content(&state(false, 3, false)), None);
        // A restart wins over the updates.
        assert_eq!(
            pending.content(&state(true, 3, true)),
            Some(Content::Restart { time: None })
        );
    }

    #[test]
    fn the_planned_time_is_in_the_words_when_there_is_one() {
        let planned = WindowsUpdateState {
            restart: true,
            scheduled: Some(LocalTime {
                year: 2026,
                month: 10,
                day: 30,
                hour: 3,
                minute: 0,
            }),
            ..WindowsUpdateState::default()
        };
        let options = Options::parse(&json!({}));
        assert_eq!(
            options.content(&planned).map(|content| content.words()),
            Some("Restart 03:00".to_owned())
        );
        assert_eq!(
            options
                .content(&state(true, 0, false))
                .map(|content| content.words()),
            Some("Restart required".to_owned())
        );
        assert_eq!(Content::Pending { count: 12 }.words(), "12");
    }

    #[test]
    fn only_a_bar_that_shows_the_updates_asks_to_count_them_and_only_for_a_forgetful_core() {
        let pending = Options::parse(&json!({ "show": "pending" }));
        assert!(pending.must_watch(&WindowsUpdateState::default()));
        assert!(!pending.must_watch(&state(false, 0, true)));
        let restart_only = Options::parse(&json!({}));
        assert!(!restart_only.must_watch(&WindowsUpdateState::default()));
        assert!(!restart_only.must_watch(&state(false, 0, true)));
    }

    #[test]
    fn a_request_is_not_repeated_within_ten_seconds() {
        let now = Instant::now();
        assert!(may_ask(None, now));
        assert!(!may_ask(Some(now), now + Duration::from_secs(3)));
        assert!(may_ask(Some(now), now + ASK_EVERY));
    }

    #[test]
    fn a_right_click_opens_the_flyout_only_when_the_left_one_does_not() {
        assert!(Options::parse(&json!({ "click": "tool" })).right_click_opens());
        assert!(Options::parse(&json!({})).right_click_opens());
        assert!(!Options::parse(&json!({ "click": "flyout" })).right_click_opens());
    }

    #[test]
    fn no_topic_value_is_nothing_to_say() {
        assert_eq!(state_of(None), WindowsUpdateState::default());
        assert_eq!(
            state_of(Some(&json!("garbage"))),
            WindowsUpdateState::default()
        );
        assert!(state_of(Some(&json!({ "restart": true }))).restart);
    }

    #[test]
    fn the_module_always_answers_the_hand() {
        assert_eq!(reaction(&Value::Null), Reaction::Control);
        assert_eq!(reaction(&json!({ "click": "flyout" })), Reaction::Control);
    }
}

/// The chip under a shipped Theme, drawn off screen and captured in-process, as the Bar of
/// `crate::theme_captures` is: a Bar holding just this Module, fed with a payload for each state.
/// GPUI runs one application per process: one Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_windows_update_chip -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions};

    use super::*;

    /// A surface laid on a plain ground, as the desktop would show behind it.
    struct Ground {
        color: u32,
        child: gpui::AnyView,
    }

    impl gpui::Render for Ground {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgb(self.color))
                .child(self.child.clone())
        }
    }

    /// The states of the chip: file name, the Module's options and the `windows_update` payload.
    fn states() -> Vec<(&'static str, Value, Value)> {
        let planned = json!({
            "restart": true,
            "scheduled": { "year": 2026, "month": 10, "day": 30, "hour": 3, "minute": 0 }
        });
        let ready = json!({ "pending": 3, "watching": true });
        vec![
            ("restart", json!({}), json!({ "restart": true })),
            ("scheduled", json!({}), planned),
            (
                "glyph-only",
                json!({ "label": false }),
                json!({ "restart": true }),
            ),
            ("pending", json!({ "show": "pending" }), ready.clone()),
            // Nothing is drawn: no restart, and the updates that wait are not asked for.
            ("hidden", json!({}), ready),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_windows_update_chip() {
        const SIZE: (f32, f32) = (190., 36.);
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        let style = crate::theme_captures::style(
            &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
            &values,
        );
        // The ground that stands behind the Theme: a dark desktop for a dark Theme.
        let ground = if theme == "daylight" {
            0xf1e4dc
        } else {
            0x1c1c22
        };
        let out = crate::theme_captures::out_dir(theme);
        let expected = states().len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (name, options, payload) in states() {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let style = style.clone();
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
                            let child: gpui::AnyView = cx
                                .new(|cx| {
                                    let mut bar = Bar::new(
                                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                        std::path::PathBuf::new(),
                                        commands,
                                        false,
                                    );
                                    bar.set_style(&style, true);
                                    bar.without_material();
                                    bar.configure(
                                        &json!({
                                            "edge": "top",
                                            "end": [{ "type": "windows_update", "options": options }]
                                        }), true,
                                        cx,
                                    );
                                    bar.feed_at(TOPIC, payload, Instant::now());
                                    bar
                                })
                                .into();
                            cx.new(|_| Ground {
                                color: ground,
                                child,
                            })
                        },
                    )
                    .expect("window");
                windows.push((handle, out.join(format!("windows-update-chip-{name}.png"))));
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

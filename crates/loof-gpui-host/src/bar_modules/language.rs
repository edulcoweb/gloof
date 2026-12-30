//! The Keyboard language Module of the Bar: its chip. Its Flyout is in `flyouts/language.rs`.
//!
//! The chip is the code of the active layout (`FR`), or with `display = "name"` the name of its
//! language, in a box as wide as the widest of the installed layouts, so that it never moves when
//! the layout changes. A text, never a flag: a flag names a country, not a language. With
//! `indicators`, the glyph of each listed lock follows while that lock is on. A click switches to
//! the next layout (`click = "next"`, which does nothing with a single layout) or opens the Flyout
//! (`click = "flyout"`); with `click = "next"` a right click opens the Flyout. The chip draws
//! nothing while Windows tells no layout.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, FontWeight, MouseButton, SharedString, div, img, prelude::*, px};
use loof_ipc::language::{LanguageState, TOPIC, indicators, method};
use loof_style::artwork::Lock;
use serde_json::{Value, json};

use crate::bar::{Bar, RESOURCE_ICON, Reaction};
use crate::bar_theme::ChipKind;

use super::Kind;

/// What a click on the chip does (`click`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Click {
    Next,
    Flyout,
}

/// What the chip writes (`display`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    Code,
    Name,
}

/// The options of the Module, as the config declares them: an absent or unknown value is the
/// product default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub click: Click,
    pub display: Display,
    /// The locks the chip shows while they are on (`indicators`).
    pub caps: bool,
    pub num: bool,
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let (caps, num) = indicators(options);
        Self {
            click: match options.get("click").and_then(Value::as_str) {
                Some("flyout") => Click::Flyout,
                _ => Click::Next,
            },
            display: match options.get("display").and_then(Value::as_str) {
                Some("name") => Display::Name,
                _ => Display::Code,
            },
            caps,
            num,
        }
    }

    /// Whether the chip is drawn for `state`: Windows tells a layout.
    pub(crate) fn shows(&self, state: &LanguageState) -> bool {
        !state.code.is_empty()
    }

    /// What the chip writes and the widest it may write, the box it stands in.
    pub(crate) fn text<'a>(&self, state: &'a LanguageState) -> (&'a str, &'a str) {
        let (shown, widest) = match self.display {
            Display::Code => (&state.code, &state.widest_code),
            Display::Name => (&state.name, &state.widest_name),
        };
        // A core that did not say the widest form leaves the box to the text itself.
        (shown, if widest.is_empty() { shown } else { widest })
    }

    /// Whether the Module follows the locks at all.
    fn wants_locks(&self) -> bool {
        self.caps || self.num
    }

    /// Whether the core must be asked to follow the locks: they are wanted and it does not yet.
    pub(crate) fn must_watch(&self, state: &LanguageState) -> bool {
        self.wants_locks() && !state.locks
    }

    /// The locks listed in `indicators` that are on, Caps Lock first.
    pub(crate) fn locks_on(&self, state: &LanguageState) -> Vec<Lock> {
        let mut on = Vec::new();
        if state.locks && self.caps && state.caps {
            on.push(Lock::Caps);
        }
        if state.locks && self.num && state.num {
            on.push(Lock::Num);
        }
        on
    }

    /// A right click opens the Flyout when a left click does not.
    fn right_click_opens(&self) -> bool {
        self.click != Click::Flyout
    }
}

/// How a click answers: always a control, since the right click opens the Flyout whatever
/// the left one does.
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// The state the `language` topic last carried; nothing known is no layout.
fn state_of(value: Option<&Value>) -> LanguageState {
    value
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// At least this long between two requests to follow the locks: the core answers with `locks` at
/// once, so a second request only happens for a core that forgot.
const ASK_EVERY: Duration = Duration::from_secs(10);

thread_local! {
    /// When this process last asked the core to follow the locks.
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Whether a request made now is not a repeat of one made `asked` ago.
fn may_ask(asked: Option<Instant>, now: Instant) -> bool {
    asked.is_none_or(|asked| now.saturating_duration_since(asked) >= ASK_EVERY)
}

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the `language` topic
    /// is `self.values["language"]`.
    pub(super) fn language_chip(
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
            self.send(method::WATCH_LOCKS, json!({ "on": true }));
        }
        if !options.shows(&state) {
            return None;
        }
        let (shown, widest) = options.text(&state);
        let color = crate::dock_theme::color(self.theme.text);
        // A box as wide as the widest form, the text centred (a code) or at the start (a name) in
        // it: the Bar never shifts when the layout changes.
        let text = div()
            .relative()
            .flex_none()
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .invisible()
                    .child(SharedString::from(widest.to_owned())),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .when(options.display == Display::Code, |text| {
                        text.justify_center()
                    })
                    .text_color(color)
                    .child(SharedString::from(shown.to_owned())),
            );
        let gust = self.wind_now;
        let edge = self.edge();
        let locks = options.locks_on(&state).into_iter().map(|lock| {
            gust.lean(
                edge,
                img(crate::glyphs::lock(
                    lock,
                    self.theme
                        .icon_inks
                        .ink(ChipKind::Language, self.theme.text),
                    RESOURCE_ICON,
                    scale,
                ))
                .flex_none()
                .size(px(RESOURCE_ICON)),
            )
        });
        let key = id.clone();
        let probe_key = id.clone();
        let chip = div()
            .id(SharedString::from(id))
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .map(|chip| self.control(Some(ChipKind::Language)).apply(chip))
            .child(text)
            .children(locks)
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
                        bar.open_module_flyout(Kind::Language, &key, event.position.x, window, cx)
                    }
                }),
            ),
            Click::Next => chip.on_click(cx.listener(|bar, _, _, _| {
                // With a single layout there is nothing to switch to.
                if state_of(bar.values.get(TOPIC)).layouts > 1 {
                    bar.send(method::NEXT, json!({}));
                }
            })),
        };
        Some(if options.right_click_opens() {
            chip.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    // Its Flyout is its menu: the Bar behind it offers nothing.
                    cx.stop_propagation();
                    bar.open_module_flyout(Kind::Language, &key, event.position.x, window, cx)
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
    use super::*;

    fn state(code: &str, name: &str, widest_code: &str, widest_name: &str) -> LanguageState {
        LanguageState {
            code: code.to_owned(),
            name: name.to_owned(),
            layouts: 2,
            widest_code: widest_code.to_owned(),
            widest_name: widest_name.to_owned(),
            ..LanguageState::default()
        }
    }

    fn french() -> LanguageState {
        state("FR", "French (France)", "FR-CH", "English (United States)")
    }

    #[test]
    fn the_defaults_are_the_registry_ones() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                click: Click::Next,
                display: Display::Code,
                caps: false,
                num: false,
            }
        );
        assert_eq!(Options::parse(&json!({})), options);
        // An unknown value is the default, not an error.
        assert_eq!(
            Options::parse(&json!({ "click": "toaster", "display": 3, "indicators": "caps" })),
            options
        );
    }

    #[test]
    fn each_option_reads_its_values() {
        let options = Options::parse(&json!({
            "click": "flyout",
            "display": "name",
            "indicators": ["num", "caps", "x"]
        }));
        assert_eq!(options.click, Click::Flyout);
        assert_eq!(options.display, Display::Name);
        assert!(options.caps && options.num);
        let num = Options::parse(&json!({ "indicators": ["num"] }));
        assert!(!num.caps && num.num);
    }

    #[test]
    fn the_chip_hides_while_windows_tells_no_layout() {
        let options = Options::parse(&json!({}));
        assert!(options.shows(&french()));
        assert!(!options.shows(&LanguageState::default()));
        assert!(!options.shows(&state("", "", "FR", "French")));
    }

    #[test]
    fn the_chip_writes_in_a_box_as_wide_as_the_widest_form() {
        let code = Options::parse(&json!({}));
        assert_eq!(code.text(&french()), ("FR", "FR-CH"));
        let name = Options::parse(&json!({ "display": "name" }));
        assert_eq!(
            name.text(&french()),
            ("French (France)", "English (United States)")
        );
        // A core that did not say the widest form: the text is its own box.
        assert_eq!(code.text(&state("FR", "French", "", "")), ("FR", "FR"));
    }

    #[test]
    fn the_core_is_asked_to_follow_the_locks_only_when_they_are_listed_and_not_yet_followed() {
        let none = Options::parse(&json!({}));
        assert!(!none.must_watch(&french()));
        let caps = Options::parse(&json!({ "indicators": ["caps"] }));
        assert!(caps.must_watch(&french()));
        let followed = LanguageState {
            locks: true,
            ..french()
        };
        assert!(!caps.must_watch(&followed));
    }

    #[test]
    fn a_lock_shows_while_it_is_on_and_listed() {
        let both = Options::parse(&json!({ "indicators": ["caps", "num"] }));
        let on = |caps: bool, num: bool| LanguageState {
            locks: true,
            caps,
            num,
            ..french()
        };
        assert_eq!(both.locks_on(&on(true, true)), [Lock::Caps, Lock::Num]);
        assert_eq!(both.locks_on(&on(false, true)), [Lock::Num]);
        assert!(both.locks_on(&on(false, false)).is_empty());
        // Not followed yet: whatever the flags say, nothing is known.
        let unknown = LanguageState {
            caps: true,
            ..french()
        };
        assert!(both.locks_on(&unknown).is_empty());
        // Listed locks only.
        let caps = Options::parse(&json!({ "indicators": ["caps"] }));
        assert_eq!(caps.locks_on(&on(true, true)), [Lock::Caps]);
        assert!(
            Options::parse(&json!({}))
                .locks_on(&on(true, true))
                .is_empty()
        );
    }

    #[test]
    fn a_right_click_opens_the_flyout_only_when_the_left_one_does_not() {
        assert!(Options::parse(&json!({ "click": "next" })).right_click_opens());
        assert!(Options::parse(&json!({})).right_click_opens());
        assert!(!Options::parse(&json!({ "click": "flyout" })).right_click_opens());
    }

    #[test]
    fn no_topic_value_is_no_layout() {
        assert_eq!(state_of(None), LanguageState::default());
        assert_eq!(state_of(Some(&json!("garbage"))), LanguageState::default());
        assert_eq!(
            state_of(Some(&json!({ "code": "EN", "layouts": 2 }))).code,
            "EN"
        );
    }

    #[test]
    fn a_request_to_follow_the_locks_is_not_repeated_at_once() {
        let now = Instant::now();
        assert!(may_ask(None, now));
        assert!(!may_ask(Some(now), now));
        assert!(may_ask(Some(now), now + ASK_EVERY));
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
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_language_chip -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::Duration;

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

    /// The states of the chip: file name, the Module's options and the `language` payload.
    fn states() -> Vec<(&'static str, Value, Value)> {
        let layout = |code: &str, name: &str| {
            json!({
                "code": code, "name": name, "layouts": 3,
                "widest_code": "FR-CH", "widest_name": "English (United States)",
            })
        };
        let locked = |caps: bool| {
            json!({
                "code": "FR", "name": "French (France)", "layouts": 3,
                "widest_code": "FR-CH", "widest_name": "English (United States)",
                "locks": true, "caps": caps, "num": true,
            })
        };
        vec![
            ("code", json!({}), layout("FR", "French (France)")),
            (
                "code-en",
                json!({}),
                layout("EN", "English (United States)"),
            ),
            (
                "code-region",
                json!({}),
                layout("FR-CH", "French (Switzerland)"),
            ),
            (
                "name",
                json!({ "display": "name" }),
                layout("FR", "French (France)"),
            ),
            (
                "caps",
                json!({ "indicators": ["caps", "num"] }),
                locked(true),
            ),
            (
                "locks-off",
                json!({ "indicators": ["caps", "num"] }),
                locked(false),
            ),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_language_chip() {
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
                                            "end": [{ "type": "language", "options": options }]
                                        }),
                                        true,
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
                windows.push((handle, out.join(format!("language-chip-{name}.png"))));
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

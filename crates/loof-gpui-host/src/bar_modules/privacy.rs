//! The Privacy Module of the Bar: its chip. Its Flyout is in `flyouts/privacy.rs`.
//!
//! The chip is visible only while an app uses a device it watches (`devices`): the glyph of the
//! camera, then the one of the microphone, in the warn colour (a capture in progress is an alert
//! state), and with `label = "app"` the name of the app that started last. It appears and leaves at
//! once. A click opens the Flyout (`click = "flyout"`) or the privacy settings of the device in use
//! (`click = "tool"`, the camera's first); with the tool, a right click opens the Flyout.

use gpui::{AnyElement, Context, FontWeight, MouseButton, SharedString, div, img, prelude::*, px};
use loof_ipc::privacy::{PrivacyState, TOPIC, method, watched};
use serde_json::{Value, json};

use crate::bar::{Bar, RESOURCE_ICON, Reaction};
use crate::bar_theme::ChipKind;

use super::Kind;

/// What a click on the chip does (`click`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Click {
    Flyout,
    Tool,
}

/// The options of the Module, as the config declares them: an absent or unknown value is the
/// product default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub microphone: bool,
    pub camera: bool,
    /// The name of the app next to the glyphs (`label = "app"`).
    pub label: bool,
    pub click: Click,
}

/// What the chip draws: the devices in use that it watches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Content {
    pub camera: bool,
    pub microphone: bool,
    /// The app that started using a device last, the camera's first.
    pub app: String,
}

impl Content {
    /// The settings page a click opens: the camera's when it is in use, else the microphone's.
    fn device(&self) -> &'static str {
        if self.camera { "camera" } else { "microphone" }
    }
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let (microphone, camera) = watched(options);
        Self {
            microphone,
            camera,
            label: options.get("label").and_then(Value::as_str) == Some("app"),
            click: match options.get("click").and_then(Value::as_str) {
                Some("tool") => Click::Tool,
                _ => Click::Flyout,
            },
        }
    }

    /// What the chip draws for `state`; `None`: nothing, and no chip.
    pub(crate) fn content(&self, state: &PrivacyState) -> Option<Content> {
        let camera = self.camera && state.camera;
        let microphone = self.microphone && state.microphone;
        if !camera && !microphone {
            return None;
        }
        let app = if camera {
            &state.camera_app
        } else {
            &state.microphone_app
        };
        Some(Content {
            camera,
            microphone,
            app: app.clone(),
        })
    }

    /// A right click opens the Flyout when a left click does not.
    fn right_click_opens(&self) -> bool {
        self.click != Click::Flyout
    }
}

/// How a click answers: always a control, since a click does something.
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// The state the `privacy` topic last carried; nothing known is nothing in use.
fn state_of(value: Option<&Value>) -> PrivacyState {
    value
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the `privacy` topic
    /// is `self.values["privacy"]`.
    pub(super) fn privacy_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let content = options.content(&state_of(self.values.get(TOPIC)))?;
        let warn = self.theme.badge;
        let text = (options.label && !content.app.is_empty()).then(|| {
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(crate::dock_theme::color(self.theme.text))
                .child(SharedString::from(content.app.clone()))
        });
        let key = id.clone();
        let probe_key = id.clone();
        let device = content.device();
        let gust = self.wind_now;
        let edge = self.edge();
        let chip = div()
            .id(SharedString::from(id))
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .map(|chip| self.control(Some(ChipKind::Privacy)).apply(chip))
            .children(content.camera.then(|| {
                gust.lean(
                    edge,
                    img(crate::glyphs::camera(warn, RESOURCE_ICON, scale))
                        .flex_none()
                        .size(px(RESOURCE_ICON)),
                )
            }))
            .children(content.microphone.then(|| {
                gust.lean(
                    edge,
                    img(crate::glyphs::mic(false, warn, RESOURCE_ICON, scale))
                        .flex_none()
                        .size(px(RESOURCE_ICON)),
                )
            }))
            .children(text)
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
                        bar.open_module_flyout(Kind::Privacy, &key, event.position.x, window, cx)
                    }
                }),
            ),
            Click::Tool => chip.on_click(cx.listener(move |bar, _, _, _| {
                bar.send(method::OPEN, json!({ "device": device }));
            })),
        };
        Some(if options.right_click_opens() {
            chip.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    // Its Flyout is its menu: the Bar behind it offers nothing.
                    cx.stop_propagation();
                    bar.open_module_flyout(Kind::Privacy, &key, event.position.x, window, cx)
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

    fn state(microphone: bool, camera: bool) -> PrivacyState {
        PrivacyState {
            microphone,
            camera,
            microphone_app: "Voice Recorder".to_owned(),
            camera_app: "Microsoft Teams".to_owned(),
            rev: 1,
        }
    }

    #[test]
    fn the_defaults_are_the_registry_ones() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                microphone: true,
                camera: true,
                label: false,
                click: Click::Flyout,
            }
        );
        assert_eq!(Options::parse(&json!({})), options);
        // An unknown value is the default, not an error.
        assert_eq!(
            Options::parse(&json!({ "label": "name", "click": "toaster" })),
            options
        );
    }

    #[test]
    fn each_option_reads_its_values() {
        let options = Options::parse(&json!({
            "devices": ["camera"],
            "label": "app",
            "click": "tool"
        }));
        assert!(!options.microphone && options.camera && options.label);
        assert_eq!(options.click, Click::Tool);
    }

    #[test]
    fn the_chip_is_hidden_while_no_watched_device_is_in_use() {
        let both = Options::parse(&json!({}));
        assert_eq!(both.content(&state(false, false)), None);
        assert_eq!(both.content(&PrivacyState::default()), None);
        let camera_only = Options::parse(&json!({ "devices": ["camera"] }));
        // The microphone is in use, but it is not watched.
        assert_eq!(camera_only.content(&state(true, false)), None);
        let nothing = Options::parse(&json!({ "devices": [] }));
        assert_eq!(nothing.content(&state(true, true)), None);
    }

    #[test]
    fn the_chip_draws_each_device_in_use_and_names_the_camera_app_first() {
        let both = Options::parse(&json!({}));
        let content = both.content(&state(true, true)).expect("a chip");
        assert!(content.camera && content.microphone);
        assert_eq!(content.app, "Microsoft Teams");
        assert_eq!(content.device(), "camera");
        let microphone = both.content(&state(true, false)).expect("a chip");
        assert!(!microphone.camera && microphone.microphone);
        assert_eq!(microphone.app, "Voice Recorder");
        assert_eq!(microphone.device(), "microphone");
        // Only the watched devices are drawn.
        let camera_only = Options::parse(&json!({ "devices": ["camera"] }));
        let content = camera_only.content(&state(true, true)).expect("a chip");
        assert!(content.camera && !content.microphone);
    }

    #[test]
    fn a_right_click_opens_the_flyout_only_when_the_left_one_does_not() {
        assert!(Options::parse(&json!({ "click": "tool" })).right_click_opens());
        assert!(!Options::parse(&json!({})).right_click_opens());
    }

    #[test]
    fn no_topic_value_is_nothing_in_use() {
        assert_eq!(state_of(None), PrivacyState::default());
        assert_eq!(state_of(Some(&json!("garbage"))), PrivacyState::default());
        assert!(state_of(Some(&json!({ "camera": true }))).camera);
    }

    #[test]
    fn the_module_always_answers_the_hand() {
        assert_eq!(reaction(&Value::Null), Reaction::Control);
        assert_eq!(reaction(&json!({ "click": "tool" })), Reaction::Control);
    }
}

/// The chip under a shipped Theme, drawn off screen and captured in-process, as the Bar of
/// `crate::theme_captures` is: a Bar holding just this Module, fed with a payload for each state.
/// GPUI runs one application per process: one Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_privacy_chip -- --ignored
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

    /// The states of the chip: file name, the Module's options and the `privacy` payload.
    fn states() -> Vec<(&'static str, Value, Value)> {
        let microphone = json!({ "microphone": true, "microphone_app": "Microsoft Teams" });
        let camera = json!({ "camera": true, "camera_app": "Microsoft Teams" });
        let both = json!({
            "microphone": true, "microphone_app": "Voice Recorder",
            "camera": true, "camera_app": "Microsoft Teams"
        });
        vec![
            ("microphone", json!({}), microphone.clone()),
            ("camera", json!({}), camera),
            ("both", json!({}), both.clone()),
            ("label-app", json!({ "label": "app" }), microphone),
            // Nothing is drawn: nothing is in use, or the device in use is not watched.
            ("hidden", json!({}), json!({})),
            ("hidden-unwatched", json!({ "devices": ["camera"] }), both),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_privacy_chip() {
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
                                            "end": [{ "type": "privacy", "options": options }]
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
                windows.push((handle, out.join(format!("privacy-chip-{name}.png"))));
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

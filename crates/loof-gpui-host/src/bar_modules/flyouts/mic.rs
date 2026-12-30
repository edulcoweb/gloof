//! The Flyout of the Microphone Module of the Bar. Its chip is in `../mic.rs`.
//!
//! The level slider is the Volume Flyout's own row (`Line::Volume`, whose commands the Flyout
//! sends to `module.mic.*` for this Module), then the live meter, then the other inputs, which a
//! click makes the default one. The meter is the peak the core reads with every detail request:
//! this Flyout asks again every [`CADENCE`] while it is open, and that is all that samples it.

use std::time::Duration;

use loof_ipc::mic::{MicDetail, MicState};
use loof_ipc::system::method;
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Line, Parts, State, header, volume_shown};

/// How often the open Flyout asks for the peak: about fifteen times a second.
const CADENCE: Duration = Duration::from_millis(60);

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// How often the open Flyout asks again for its detail: the meter's sampling.
pub(super) fn cadence() -> Option<Duration> {
    Some(CADENCE)
}

fn read(detail: Option<&Value>) -> Option<MicDetail> {
    detail.and_then(|detail| serde_json::from_value(detail.clone()).ok())
}

/// The lines above the bottom action. `parts.options` are the options of the Module's
/// declaration, `feed.value` the last value of its topic, and `detail` the raw answer of
/// `system.module_detail` for `mic`, `None` before the first one.
pub(super) fn lines(
    _parts: &Parts,
    detail: Option<&Value>,
    feed: &Feed,
    state: &State,
) -> Vec<Line> {
    let detail = read(detail);
    // The topic is the freshest word on the level and the mute; the detail answers while it is
    // still silent.
    let topic = feed
        .value
        .as_ref()
        .and_then(|value| serde_json::from_value::<MicState>(value.clone()).ok())
        .or(detail.as_ref().map(|detail| detail.state));
    let Some(known) = topic.filter(|known| known.present) else {
        return vec![
            header("Microphone", None),
            Line::Message("No input device."),
        ];
    };
    let own;
    let feed = if feed.value.is_some() {
        feed
    } else {
        own = Feed {
            value: Some(json!({ "pct": known.pct, "muted": known.muted })),
            ..Feed::default()
        };
        &own
    };
    let (percent, muted) = volume_shown(feed, state);
    let mut lines = vec![
        Line::Header {
            title: "Microphone",
            value: muted.then(|| "Muted".to_owned()),
            muted: true,
            warn: false,
        },
        Line::Volume { percent, muted },
        Line::Level {
            fraction: detail.as_ref().map_or(0., |detail| detail.peak),
            off: muted,
        },
    ];
    // A single input: the section disappears, as the outputs of the Volume Flyout.
    if let Some(detail) = detail.filter(|detail| detail.inputs.len() > 1) {
        lines.push(Line::Caption("Input"));
        let switchable = detail.switchable && !state.switch_failed;
        for (index, input) in detail.inputs.iter().enumerate() {
            lines.push(Line::Output {
                index,
                name: input.name.clone(),
                selected: input.default,
                switchable,
            });
        }
    }
    lines
}

/// The bottom action (a `Line::Action`), under a rule: Windows' own sound settings, where the input
/// is chosen when gloof cannot.
pub(super) fn action(_parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    Some(Line::Action {
        label: "Sound settings",
        method: method::SOUND_SETTINGS,
        params: json!({}),
    })
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, px};
    use loof_ipc::mic::MicInput;
    use loof_ipc::module_detail::DetailModule;

    use super::*;
    use crate::module_flyout::{Content, Detail, Target};

    fn parts() -> Parts {
        let (commands, _) = std::sync::mpsc::channel();
        Parts {
            module: DetailModule::Mic,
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
            warn: loof_style::Rgba::new(1., 0.7, 0.3, 1.),
            options: Value::Null,
        }
    }

    fn input(id: &str, name: &str, default: bool) -> MicInput {
        MicInput {
            id: id.to_owned(),
            name: name.to_owned(),
            default,
        }
    }

    fn detail(state: MicState, inputs: Vec<MicInput>, switchable: bool, peak: f32) -> Value {
        serde_json::to_value(MicDetail {
            state,
            inputs,
            switchable,
            peak,
        })
        .unwrap()
    }

    fn live(pct: i64, muted: bool) -> MicState {
        MicState {
            present: true,
            pct,
            muted,
        }
    }

    fn feed(state: MicState) -> Feed {
        Feed {
            value: Some(serde_json::to_value(state).unwrap()),
            ..Feed::default()
        }
    }

    #[test]
    fn it_has_a_flyout_that_samples_its_meter() {
        assert!(has_flyout());
        assert_eq!(cadence(), Some(CADENCE));
    }

    #[test]
    fn a_live_input_has_a_slider_a_meter_and_its_inputs() {
        let value = detail(
            live(62, false),
            vec![
                input("a", "Microphone Array (Realtek Audio)", true),
                input("b", "USB Microphone", false),
            ],
            true,
            0.4,
        );
        let lines = lines(
            &parts(),
            Some(&value),
            &feed(live(62, false)),
            &State::default(),
        );
        assert_eq!(
            lines,
            vec![
                Line::Header {
                    title: "Microphone",
                    value: None,
                    muted: true,
                    warn: false,
                },
                Line::Volume {
                    percent: 62.,
                    muted: false,
                },
                Line::Level {
                    fraction: 0.4,
                    off: false,
                },
                Line::Caption("Input"),
                Line::Output {
                    index: 0,
                    name: "Microphone Array (Realtek Audio)".into(),
                    selected: true,
                    switchable: true,
                },
                Line::Output {
                    index: 1,
                    name: "USB Microphone".into(),
                    selected: false,
                    switchable: true,
                },
            ]
        );
    }

    #[test]
    fn muted_the_header_says_so_and_the_meter_stays_still() {
        let value = detail(
            live(62, true),
            vec![input("a", "Array", true), input("b", "USB", false)],
            true,
            0.9,
        );
        let lines = lines(
            &parts(),
            Some(&value),
            &feed(live(62, true)),
            &State::default(),
        );
        assert_eq!(
            lines[0],
            Line::Header {
                title: "Microphone",
                value: Some("Muted".into()),
                muted: true,
                warn: false,
            }
        );
        assert_eq!(
            lines[1],
            Line::Volume {
                percent: 62.,
                muted: true,
            }
        );
        assert_eq!(
            lines[2],
            Line::Level {
                fraction: 0.9,
                off: true,
            }
        );
    }

    #[test]
    fn a_single_input_has_no_list() {
        let value = detail(live(30, false), vec![input("a", "Array", true)], true, 0.);
        let lines = lines(
            &parts(),
            Some(&value),
            &feed(live(30, false)),
            &State::default(),
        );
        assert_eq!(lines.len(), 3);
        assert!(!lines.iter().any(|line| matches!(line, Line::Caption(_))));
    }

    #[test]
    fn the_list_is_read_only_when_windows_refuses_the_switch() {
        let value = detail(
            live(30, false),
            vec![input("a", "Array", true), input("b", "USB", false)],
            false,
            0.,
        );
        let readonly = |state: &State| {
            lines(&parts(), Some(&value), &feed(live(30, false)), state)
                .iter()
                .filter_map(|line| match line {
                    Line::Output { switchable, .. } => Some(*switchable),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(readonly(&State::default()), [false, false]);
        // A refusal after a click turns a switchable list read-only too.
        let switchable = detail(
            live(30, false),
            vec![input("a", "Array", true), input("b", "USB", false)],
            true,
            0.,
        );
        let failed = State {
            switch_failed: true,
            ..State::default()
        };
        let outputs: Vec<bool> =
            lines(&parts(), Some(&switchable), &feed(live(30, false)), &failed)
                .iter()
                .filter_map(|line| match line {
                    Line::Output { switchable, .. } => Some(*switchable),
                    _ => None,
                })
                .collect();
        assert_eq!(outputs, [false, false]);
    }

    #[test]
    fn without_an_input_the_flyout_says_so() {
        let expected = vec![
            header("Microphone", None),
            Line::Message("No input device."),
        ];
        // The device left while the Flyout was open.
        let gone = detail(MicState::default(), Vec::new(), false, 0.);
        assert_eq!(
            lines(
                &parts(),
                Some(&gone),
                &feed(MicState::default()),
                &State::default()
            ),
            expected
        );
        // Nothing known yet.
        assert_eq!(
            lines(&parts(), None, &Feed::default(), &State::default()),
            expected
        );
    }

    #[test]
    fn the_detail_answers_while_the_topic_is_silent() {
        let value = detail(live(70, true), vec![input("a", "Array", true)], true, 0.);
        let lines = lines(&parts(), Some(&value), &Feed::default(), &State::default());
        assert_eq!(
            lines[1],
            Line::Volume {
                percent: 70.,
                muted: true,
            }
        );
    }

    #[test]
    fn the_slider_and_the_inputs_are_what_the_keyboard_reaches() {
        let value = detail(
            live(62, false),
            vec![input("a", "Array", true), input("b", "USB", false)],
            true,
            0.,
        );
        let detail = Detail::Extra(DetailModule::Mic, value);
        let content = Content::of(
            &parts(),
            Some(&detail),
            &feed(live(62, false)),
            &State::default(),
        );
        assert_eq!(
            content.targets(),
            [
                Target::Mute,
                Target::Slider,
                Target::Output(0),
                Target::Output(1),
                Target::Action
            ]
        );
        assert!(matches!(
            content.lines.last(),
            Some(Line::Action {
                label: "Sound settings",
                ..
            })
        ));
    }
}

/// The Flyout under a shipped Theme, drawn off screen and captured in-process (see
/// `crate::theme_captures`): the real `ModuleFlyout`, fed by a real `Bar` and a detail for each
/// state. One Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_mic_flyout -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions, px};
    use loof_ipc::mic::MicInput;
    use loof_ipc::module_detail::DetailModule;

    use super::*;
    use crate::module_flyout::{Content, Detail, ModuleFlyout, WIDTH, capture};

    /// The states of the Flyout: file name, the topic's payload and the detail.
    fn states() -> Vec<(&'static str, MicState, MicDetail)> {
        let inputs = vec![
            MicInput {
                id: "a".into(),
                name: "Microphone Array (Realtek Audio)".into(),
                default: true,
            },
            MicInput {
                id: "b".into(),
                name: "Headset Microphone (WH-1000XM4)".into(),
                default: false,
            },
            MicInput {
                id: "c".into(),
                name: "USB Microphone".into(),
                default: false,
            },
        ];
        let live = MicState {
            present: true,
            pct: 62,
            muted: false,
        };
        let muted = MicState {
            muted: true,
            ..live
        };
        vec![
            (
                "live",
                live,
                MicDetail {
                    state: live,
                    inputs: inputs.clone(),
                    switchable: true,
                    peak: 0.55,
                },
            ),
            (
                "muted",
                muted,
                MicDetail {
                    state: muted,
                    inputs: inputs[..2].to_vec(),
                    switchable: true,
                    peak: 0.55,
                },
            ),
            (
                "read-only",
                live,
                MicDetail {
                    state: live,
                    inputs,
                    switchable: false,
                    peak: 0.2,
                },
            ),
            ("no-input", MicState::default(), MicDetail::default()),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_mic_flyout() {
        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        crate::popup_theme::set_style(&crate::theme_captures::style(
            loof_style::popup::tokens(),
            &values,
        ));
        let out = crate::theme_captures::out_dir(theme);
        let expected = states().len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (index, (name, topic, detail)) in states().into_iter().enumerate() {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let bar = cx.new(|_| {
                    crate::bar::Bar::new(
                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                        std::path::PathBuf::new(),
                        commands.clone(),
                        false,
                    )
                });
                bar.update(cx, |bar, _| {
                    bar.feed_at(
                        loof_ipc::mic::TOPIC,
                        serde_json::to_value(topic).expect("a payload"),
                        Instant::now(),
                    );
                });
                let parts = Parts {
                    module: DetailModule::Mic,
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
                    warn: loof_style::Rgba::new(0.9, 0.4, 0.4, 1.),
                    options: Value::Null,
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let detail = Detail::Extra(
                    DetailModule::Mic,
                    serde_json::to_value(detail).expect("a detail"),
                );
                let feed = Feed::read(&parts, cx);
                let height = Content::of(&parts, Some(&detail), &feed, &State::default()).height();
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
                            let flyout = cx.new(|cx| {
                                ModuleFlyout::new(1 + index as u64, parts, Some(detail), height, cx)
                            });
                            cx.new(|_| capture::Hosted(flyout.into()))
                        },
                    )
                    .expect("window");
                windows.push((handle, height, out.join(format!("mic-flyout-{name}.png"))));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, height, _) in &windows {
                        let _ = handle
                            .update(cx, |_, window, _| capture::park(window, (WIDTH, *height)));
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, _, path) in &windows {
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

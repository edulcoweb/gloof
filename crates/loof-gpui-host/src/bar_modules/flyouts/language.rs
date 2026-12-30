//! The Flyout of the Keyboard language Module of the Bar. Its chip is in `../language.rs`.
//!
//! The installed layouts in the order of Win + Space, the active one marked: a badge with its code,
//! the language's name and what the layout itself adds (`US`, `Microsoft IME`). A click switches to
//! that layout for the window the user works in. With `indicators`, the state of the locks listed
//! there follows. The bottom action leads to Language & region. Nothing ticks while it is open: the
//! Flyout asks for its detail when it opens and again when the topic's `rev` moves, which is when
//! the layout (or a lock) changes.

use std::time::Duration;

use gpui::{Context, FontWeight, SharedString, div, img, prelude::*, px};
use loof_ipc::language::{LanguageDetail, LanguageState, indicators, method};
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Figure, Ink, Line, ModuleFlyout, Parts, State, Target, header};
use crate::popup::nav::Look;

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// The Flyout asks once, on opening, and again when the topic's `rev` moves.
pub(super) fn cadence() -> Option<Duration> {
    None
}

fn read(detail: Option<&Value>) -> Option<LanguageDetail> {
    detail.and_then(|detail| serde_json::from_value(detail.clone()).ok())
}

/// `On` in strong text, `Off` in the plain one.
fn lock_figure(on: bool) -> Figure {
    Figure {
        bold: on,
        ..Figure::plain(if on { "On" } else { "Off" })
    }
}

/// The lines for `detail`; `locks` is the state of (Caps Lock, Num Lock) and `listed` the locks
/// the Module's `indicators` list. `readonly` turns the list into a plain one (a refused switch).
fn build(
    detail: &LanguageDetail,
    locks: (bool, bool),
    listed: (bool, bool),
    readonly: bool,
) -> Vec<Line> {
    if detail.layouts.is_empty() {
        return vec![
            header("Keyboard", None),
            Line::Message("No keyboard layout found."),
        ];
    }
    let several = detail.layouts.len() > 1;
    let mut lines = vec![Line::Header {
        title: "Keyboard",
        value: several.then(|| "Win + Space".to_owned()),
        muted: true,
        warn: false,
    }];
    lines.extend(
        detail
            .layouts
            .iter()
            .enumerate()
            .map(|(index, layout)| Line::Layout {
                index,
                code: layout.code.clone(),
                name: layout.name.clone(),
                detail: layout.detail.clone(),
                selected: layout.active,
                switchable: several && !readonly,
            }),
    );
    if !several {
        lines.push(Line::Message(
            "Add a keyboard in Language & region to switch.",
        ));
    }
    if listed.0 || listed.1 {
        lines.push(Line::Caption("Locks"));
        for (label, shown, on) in [
            ("Caps Lock", listed.0, locks.0),
            ("Num Lock", listed.1, locks.1),
        ] {
            if shown {
                lines.push(Line::Fact {
                    label: label.to_owned(),
                    value: lock_figure(on),
                    app: false,
                });
            }
        }
    }
    lines
}

/// The lines above the bottom action. `parts.options` are the options of the Module's
/// declaration, `feed.value` the last value of its topic, and `detail` the raw answer of
/// `system.module_detail` for `language`, `None` before the first one.
pub(super) fn lines(
    parts: &Parts,
    detail: Option<&Value>,
    feed: &Feed,
    state: &State,
) -> Vec<Line> {
    let detail = read(detail).unwrap_or_default();
    // The topic is the freshest word on the locks, once the core follows them; the detail read
    // them when it was asked.
    let topic = feed
        .value
        .as_ref()
        .and_then(|value| serde_json::from_value::<LanguageState>(value.clone()).ok())
        .filter(|topic| topic.locks);
    let locks = topic.map_or((detail.caps, detail.num), |topic| (topic.caps, topic.num));
    build(
        &detail,
        locks,
        indicators(&parts.options),
        state.switch_failed,
    )
}

/// The bottom action (a `Line::Action`), under a rule: where layouts are added and removed.
pub(super) fn action(_parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    Some(Line::Action {
        label: "Language & region",
        method: method::OPEN,
        params: json!({}),
    })
}

impl ModuleFlyout {
    /// A layout of the list: its badge, its language, what the layout adds and, for the active
    /// one, a check.
    pub(in crate::module_flyout) fn language_layout(
        &self,
        ink: &Ink,
        (index, code, name, detail): (usize, String, String, String),
        (selected, switchable): (bool, bool),
        look: &dyn Fn(Target) -> Look,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let radius = crate::popup_theme::current().radius;
        let badge = crate::popup_theme::current().language_code;
        let color = crate::dock_theme::color;
        let row = div()
            .id(("language-layout", index))
            .flex_none()
            .h(px(crate::module_flyout::OUTPUT))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(radius))
            .border_1()
            .border_color(if selected {
                ink.selected_border
            } else {
                color(loof_style::Rgba::TRANSPARENT)
            })
            .when(selected, |row| row.bg(ink.selected))
            .text_color(if selected { ink.strong } else { ink.text })
            .child(
                div()
                    .flex_none()
                    .min_w(px(badge.width))
                    .h(px(badge.height))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(badge.radius))
                    .bg(color(badge.background))
                    .text_color(ink.strong)
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(code)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(name)),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(ink.muted)
                    .child(SharedString::from(detail)),
            )
            .children(selected.then(|| {
                img(crate::module_flyout::check_glyph(ink.strong, scale))
                    .flex_none()
                    .size(px(12.))
            }));
        if switchable {
            crate::popup::highlight(
                row.cursor_pointer(),
                look(Target::Layout(index)),
                ink.hover,
                radius,
            )
            .on_click(
                cx.listener(move |flyout, _, _, cx| flyout.activate(Target::Layout(index), cx)),
            )
            .into_any_element()
        } else {
            row.into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, px};
    use loof_ipc::language::Layout;
    use loof_ipc::module_detail::DetailModule;

    use super::*;
    use crate::module_flyout::Content;

    fn parts(options: Value) -> Parts {
        let (commands, _) = std::sync::mpsc::channel();
        Parts {
            module: DetailModule::Language,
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
            options,
        }
    }

    fn layout(id: &str, code: &str, name: &str, detail: &str, active: bool) -> Layout {
        Layout {
            id: id.to_owned(),
            code: code.to_owned(),
            name: name.to_owned(),
            detail: detail.to_owned(),
            active,
        }
    }

    /// French active, then English and Japanese.
    fn detail() -> LanguageDetail {
        LanguageDetail {
            layouts: vec![
                layout("40c040c", "FR", "French (France)", "", true),
                layout("4090409", "EN", "English (United States)", "US", false),
                layout("4110411", "JA", "Japanese", "Microsoft IME", false),
            ],
            caps: true,
            ..LanguageDetail::default()
        }
    }

    fn row(index: usize, code: &str, name: &str, detail: &str, selected: bool) -> Line {
        Line::Layout {
            index,
            code: code.to_owned(),
            name: name.to_owned(),
            detail: detail.to_owned(),
            selected,
            switchable: true,
        }
    }

    #[test]
    fn it_has_a_flyout_that_asks_once() {
        assert!(has_flyout());
        assert_eq!(cadence(), None);
    }

    #[test]
    fn the_installed_layouts_are_listed_with_the_active_one_marked() {
        let lines = build(&detail(), (false, false), (false, false), false);
        assert_eq!(
            lines,
            vec![
                Line::Header {
                    title: "Keyboard",
                    value: Some("Win + Space".to_owned()),
                    muted: true,
                    warn: false,
                },
                row(0, "FR", "French (France)", "", true),
                row(1, "EN", "English (United States)", "US", false),
                row(2, "JA", "Japanese", "Microsoft IME", false),
            ]
        );
    }

    #[test]
    fn the_locks_follow_only_when_they_are_listed() {
        let listed = build(&detail(), (true, false), (true, true), false);
        let tail = &listed[listed.len() - 3..];
        assert_eq!(
            tail,
            [
                Line::Caption("Locks"),
                Line::Fact {
                    label: "Caps Lock".to_owned(),
                    value: Figure {
                        bold: true,
                        ..Figure::plain("On")
                    },
                    app: false,
                },
                Line::Fact {
                    label: "Num Lock".to_owned(),
                    value: Figure::plain("Off"),
                    app: false,
                },
            ]
        );
        // A single listed lock has a single row.
        let num = build(&detail(), (true, true), (false, true), false);
        assert!(matches!(&num[num.len() - 1], Line::Fact { label, .. } if label == "Num Lock"));
        assert!(
            !num.iter()
                .any(|line| matches!(line, Line::Fact { label, .. } if label == "Caps Lock"))
        );
        // Nothing listed: neither the caption nor a row.
        let none = build(&detail(), (true, true), (false, false), false);
        assert!(!none.contains(&Line::Caption("Locks")));
    }

    #[test]
    fn a_single_layout_says_how_to_add_one_and_switches_nothing() {
        let mut single = detail();
        single.layouts.truncate(1);
        let lines = build(&single, (false, false), (false, false), false);
        assert_eq!(
            lines[0],
            Line::Header {
                title: "Keyboard",
                value: None,
                muted: true,
                warn: false,
            }
        );
        assert!(matches!(
            &lines[1],
            Line::Layout {
                switchable: false,
                ..
            }
        ));
        assert!(matches!(&lines[2], Line::Message(text) if text.contains("Language & region")));
        let content = Content { lines };
        assert!(content.targets().is_empty());
    }

    #[test]
    fn no_layout_is_said_once() {
        let empty = LanguageDetail {
            caps: true,
            ..LanguageDetail::default()
        };
        assert_eq!(
            build(&empty, (false, false), (true, true), false),
            vec![
                header("Keyboard", None),
                Line::Message("No keyboard layout found."),
            ]
        );
    }

    #[test]
    fn a_refused_switch_turns_the_list_read_only() {
        let lines = build(&detail(), (false, false), (false, false), true);
        assert!(
            lines
                .iter()
                .filter(|line| matches!(line, Line::Layout { .. }))
                .all(|line| matches!(
                    line,
                    Line::Layout {
                        switchable: false,
                        ..
                    }
                ))
        );
        assert!(Content { lines }.targets().is_empty());
    }

    #[test]
    fn the_keyboard_reaches_each_layout_then_the_bottom_action() {
        let mut lines = build(&detail(), (false, false), (false, false), false);
        lines.push(Line::Rule);
        lines.push(action(&parts(Value::Null), None, &Feed::default()).unwrap());
        let content = Content { lines };
        assert_eq!(
            content.targets(),
            [
                Target::Layout(0),
                Target::Layout(1),
                Target::Layout(2),
                Target::Action
            ]
        );
    }

    #[test]
    fn the_bottom_action_leads_to_language_and_region() {
        assert_eq!(
            action(&parts(Value::Null), None, &Feed::default()),
            Some(Line::Action {
                label: "Language & region",
                method: method::OPEN,
                params: json!({}),
            })
        );
    }

    #[test]
    fn the_lines_read_the_options_of_the_declaration_and_the_topic() {
        let raw = serde_json::to_value(detail()).unwrap();
        let fact = |lines: &[Line], label: &str| {
            lines.iter().find_map(|line| match line {
                Line::Fact {
                    label: at, value, ..
                } if at == label => Some(value.strong.clone()),
                _ => None,
            })
        };
        let watching = parts(json!({ "indicators": ["caps", "num"] }));
        // The detail's own locks, while the topic does not follow them.
        let from_detail = lines(&watching, Some(&raw), &Feed::default(), &State::default());
        assert_eq!(fact(&from_detail, "Caps Lock").as_deref(), Some("On"));
        assert_eq!(fact(&from_detail, "Num Lock").as_deref(), Some("Off"));
        // The topic is fresher once it follows them.
        let feed = Feed {
            value: Some(json!({ "locks": true, "caps": false, "num": true })),
            ..Feed::default()
        };
        let from_topic = lines(&watching, Some(&raw), &feed, &State::default());
        assert_eq!(fact(&from_topic, "Caps Lock").as_deref(), Some("Off"));
        assert_eq!(fact(&from_topic, "Num Lock").as_deref(), Some("On"));
        // No option: no lock rows.
        let plain = lines(&parts(Value::Null), Some(&raw), &feed, &State::default());
        assert!(fact(&plain, "Caps Lock").is_none());
        // Before the first answer there is nothing to list.
        let silent = lines(&parts(Value::Null), None, &feed, &State::default());
        assert!(matches!(silent.last(), Some(Line::Message(_))));
        // A refused switch reads from the Flyout's state.
        let failed = State {
            switch_failed: true,
            ..State::default()
        };
        let readonly = lines(&parts(Value::Null), Some(&raw), &feed, &failed);
        assert!(readonly.iter().all(|line| !matches!(
            line,
            Line::Layout {
                switchable: true,
                ..
            }
        )));
    }
}

/// The Flyout under a shipped Theme, drawn off screen and captured in-process (see
/// `crate::theme_captures`): the real `ModuleFlyout`, fed by a real `Bar` and a detail for each
/// state. One Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_language_flyout -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions, px};
    use loof_ipc::language::Layout;
    use loof_ipc::module_detail::DetailModule;

    use super::*;
    use crate::module_flyout::{Content, Detail, ModuleFlyout, WIDTH, capture};

    fn layout(id: &str, code: &str, name: &str, detail: &str, active: bool) -> Layout {
        Layout {
            id: id.to_owned(),
            code: code.to_owned(),
            name: name.to_owned(),
            detail: detail.to_owned(),
            active,
        }
    }

    /// One state of the Flyout: file name, the Module's options and the detail.
    fn scenes() -> Vec<(&'static str, Value, LanguageDetail)> {
        let several = LanguageDetail {
            state: LanguageState {
                code: "FR".to_owned(),
                layouts: 3,
                locks: true,
                caps: true,
                rev: 1,
                ..LanguageState::default()
            },
            layouts: vec![
                layout("40c040c", "FR", "French (France)", "", true),
                layout("4090409", "EN", "English (United States)", "US", false),
                layout("4110411", "JA", "Japanese", "Microsoft IME", false),
            ],
            caps: true,
            num: false,
        };
        let single = LanguageDetail {
            layouts: vec![layout("40c040c", "FR", "French (France)", "", true)],
            ..several.clone()
        };
        vec![
            ("layouts", json!({}), several.clone()),
            ("locks", json!({ "indicators": ["caps", "num"] }), several),
            ("single", json!({}), single),
        ]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_language_flyout() {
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
        let expected = scenes().len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (index, (name, options, scene)) in scenes().into_iter().enumerate() {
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
                        loof_ipc::language::TOPIC,
                        serde_json::to_value(&scene.state).expect("a payload"),
                        Instant::now(),
                    );
                });
                let parts = Parts {
                    module: DetailModule::Language,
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
                    warn: loof_style::Rgba::new(0.91, 0.70, 0.29, 1.),
                    options,
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let detail = Detail::Extra(
                    DetailModule::Language,
                    serde_json::to_value(&scene).expect("a detail"),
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
                windows.push((
                    handle,
                    height,
                    out.join(format!("language-flyout-{name}.png")),
                ));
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

//! The Flyout of the Privacy Module of the Bar. Its chip is in `../privacy.rs`.
//!
//! Per device in use, a caption (the camera first, as in the chip) and the apps that use it with the
//! time each one started, then, under the Flyout's rule, the privacy settings of each device in use.
//! Nothing ticks while it is open: "since 14:02" is the start the consent store recorded, and the
//! Flyout asks for its detail again when the topic's `rev` moves, which is when an app starts or
//! stops. It only reads; no consent is ever changed from here.

use std::time::Duration;

use loof_ipc::privacy::{PrivacyApp, PrivacyDetail, method, watched};
use loof_ipc::windows_update::LocalTime;
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Figure, Line, Parts, State, header};

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// The Flyout asks once, on opening, and again when the topic's `rev` moves.
pub(super) fn cadence() -> Option<Duration> {
    None
}

fn read(detail: Option<&Value>) -> Option<PrivacyDetail> {
    detail.and_then(|detail| serde_json::from_value(detail.clone()).ok())
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// When an app started, as the row says it: `since 14:05` the same day, `since 28 Oct, 14:05`
/// another one, nothing when Windows did not say.
fn since_text(since: Option<&LocalTime>, now: &LocalTime) -> String {
    let Some(since) = since else {
        return String::new();
    };
    if (since.year, since.month, since.day) == (now.year, now.month, now.day) {
        return format!("since {}", since.clock());
    }
    format!(
        "since {} {}, {}",
        since.day,
        MONTHS[usize::from(since.month.clamp(1, 12)) - 1],
        since.clock()
    )
}

/// `2 apps`, `1 app`: the distinct apps of the devices that are listed.
fn count_text(count: usize) -> String {
    format!("{count} app{}", if count == 1 { "" } else { "s" })
}

/// One device of the list: its caption and a row per app.
fn section(lines: &mut Vec<Line>, caption: &'static str, apps: &[PrivacyApp], now: &LocalTime) {
    if apps.is_empty() {
        return;
    }
    lines.push(Line::Caption(caption));
    lines.extend(apps.iter().map(|app| Line::Fact {
        label: app.name.clone(),
        value: Figure::plain(since_text(app.since.as_ref(), now)),
        app: true,
    }));
}

/// The lines for `detail`, the devices the Module watches being `(microphone, camera)`, at the
/// local time `now`.
fn build(detail: &PrivacyDetail, (microphone, camera): (bool, bool), now: &LocalTime) -> Vec<Line> {
    let camera_apps: &[PrivacyApp] = if camera { &detail.camera } else { &[] };
    let microphone_apps: &[PrivacyApp] = if microphone { &detail.microphone } else { &[] };
    let mut names: Vec<&str> = camera_apps
        .iter()
        .chain(microphone_apps)
        .map(|app| app.name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    if names.is_empty() {
        return vec![
            header("Privacy", None),
            Line::Message("No app is using the microphone or the camera."),
        ];
    }
    let mut lines = vec![Line::Header {
        title: "Privacy",
        value: Some(count_text(names.len())),
        muted: true,
        warn: false,
    }];
    section(&mut lines, "Camera", camera_apps, now);
    section(&mut lines, "Microphone", microphone_apps, now);
    // One link per device in use, under the Flyout's own rule.
    lines.push(Line::Rule);
    let mut links: Vec<(&'static str, &'static str)> = Vec::new();
    if !camera_apps.is_empty() {
        links.push(("Camera privacy settings", "camera"));
    }
    if !microphone_apps.is_empty() {
        links.push(("Microphone privacy settings", "microphone"));
    }
    lines.extend(
        links
            .into_iter()
            .enumerate()
            .map(|(index, (label, device))| Line::Link {
                index,
                label,
                method: method::OPEN,
                params: json!({ "device": device }),
            }),
    );
    lines
}

/// The local time, for the words of a start.
fn local_now() -> LocalTime {
    let now = crate::datetime::now();
    LocalTime {
        year: now.year,
        month: now.month as u8,
        day: now.day as u8,
        hour: now.hour as u8,
        minute: now.minute as u8,
    }
}

/// The lines above the bottom action. `parts.options` are the options of the Module's
/// declaration, `feed.value` the last value of its topic, and `detail` the raw answer of
/// `system.module_detail` for `privacy`, `None` before the first one.
pub(super) fn lines(
    parts: &Parts,
    detail: Option<&Value>,
    _feed: &Feed,
    _state: &State,
) -> Vec<Line> {
    // Without an answer yet, nothing is in use as far as the Flyout knows: it opens on the
    // detail, which is asked before it opens.
    let detail = read(detail).unwrap_or_default();
    build(&detail, watched(&parts.options), &local_now())
}

/// No bottom action: the links are among the lines, one per device in use.
pub(super) fn action(_parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    None
}

#[cfg(test)]
mod tests {
    use gpui::{Bounds, px};
    use loof_ipc::module_detail::DetailModule;
    use loof_ipc::privacy::PrivacyState;

    use super::*;
    use crate::module_flyout::{Content, Target};

    fn at(day: u8, hour: u8, minute: u8) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 10,
            day,
            hour,
            minute,
        }
    }

    fn app(name: &str, since: Option<LocalTime>) -> PrivacyApp {
        PrivacyApp {
            name: name.to_owned(),
            since,
        }
    }

    fn parts(options: Value) -> Parts {
        let (commands, _) = std::sync::mpsc::channel();
        Parts {
            module: DetailModule::Privacy,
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

    /// Teams on the camera and the microphone, and a recorder on the microphone.
    fn detail() -> PrivacyDetail {
        PrivacyDetail {
            state: PrivacyState {
                microphone: true,
                camera: true,
                ..PrivacyState::default()
            },
            camera: vec![app("Microsoft Teams", Some(at(29, 14, 5)))],
            microphone: vec![
                app("Microsoft Teams", Some(at(29, 14, 2))),
                app("Voice Recorder", Some(at(29, 14, 20))),
            ],
        }
    }

    fn row(name: &str, since: &str) -> Line {
        Line::Fact {
            label: name.to_owned(),
            value: Figure::plain(since),
            app: true,
        }
    }

    fn link(index: usize, label: &'static str, device: &str) -> Line {
        Line::Link {
            index,
            label,
            method: method::OPEN,
            params: json!({ "device": device }),
        }
    }

    #[test]
    fn it_has_a_flyout_that_asks_once() {
        assert!(has_flyout());
        assert_eq!(cadence(), None);
    }

    #[test]
    fn a_start_is_said_by_the_clock_or_by_the_day_when_it_is_not_today() {
        let now = at(29, 16, 0);
        assert_eq!(since_text(Some(&at(29, 14, 2)), &now), "since 14:02");
        assert_eq!(
            since_text(Some(&at(28, 23, 40)), &now),
            "since 28 Oct, 23:40"
        );
        assert_eq!(since_text(None, &now), "");
        // The same day of another month is another day.
        let last_month = LocalTime {
            month: 9,
            ..at(29, 14, 2)
        };
        assert_eq!(since_text(Some(&last_month), &now), "since 29 Sep, 14:02");
    }

    #[test]
    fn each_device_in_use_has_its_apps_the_camera_first_and_its_link() {
        let lines = build(&detail(), (true, true), &at(29, 16, 0));
        assert_eq!(
            lines,
            vec![
                Line::Header {
                    title: "Privacy",
                    value: Some("2 apps".to_owned()),
                    muted: true,
                    warn: false,
                },
                Line::Caption("Camera"),
                row("Microsoft Teams", "since 14:05"),
                Line::Caption("Microphone"),
                row("Microsoft Teams", "since 14:02"),
                row("Voice Recorder", "since 14:20"),
                Line::Rule,
                link(0, "Camera privacy settings", "camera"),
                link(1, "Microphone privacy settings", "microphone"),
            ]
        );
    }

    #[test]
    fn a_device_nobody_uses_has_neither_caption_nor_link() {
        let mut microphone_only = detail();
        microphone_only.camera.clear();
        let lines = build(&microphone_only, (true, true), &at(29, 16, 0));
        assert!(!lines.contains(&Line::Caption("Camera")));
        assert_eq!(
            lines[0],
            Line::Header {
                title: "Privacy",
                value: Some("2 apps".to_owned()),
                muted: true,
                warn: false,
            }
        );
        assert!(lines.contains(&link(0, "Microphone privacy settings", "microphone")));
        assert!(
            !lines
                .iter()
                .any(|line| matches!(line, Line::Link { index: 1, .. }))
        );
    }

    #[test]
    fn a_device_the_module_does_not_watch_is_not_listed() {
        let lines = build(&detail(), (false, true), &at(29, 16, 0));
        assert!(lines.contains(&Line::Caption("Camera")));
        assert!(!lines.contains(&Line::Caption("Microphone")));
        // One app on the camera.
        assert!(matches!(
            &lines[0],
            Line::Header { value: Some(value), .. } if value == "1 app"
        ));
    }

    #[test]
    fn nothing_in_use_is_said_once() {
        let lines = build(&PrivacyDetail::default(), (true, true), &at(29, 16, 0));
        assert_eq!(
            lines,
            vec![
                header("Privacy", None),
                Line::Message("No app is using the microphone or the camera."),
            ]
        );
        assert_eq!(
            build(&detail(), (false, false), &at(29, 16, 0)),
            lines,
            "no device watched is nothing in use"
        );
    }

    #[test]
    fn the_keyboard_reaches_each_link_and_there_is_no_bottom_action() {
        let content = Content {
            lines: build(&detail(), (true, true), &at(29, 16, 0)),
        };
        assert_eq!(content.targets(), [Target::Link(0), Target::Link(1)]);
        assert_eq!(action(&parts(Value::Null), None, &Feed::default()), None);
    }

    #[test]
    fn the_lines_read_the_options_of_the_declaration() {
        let raw = serde_json::to_value(detail()).unwrap();
        let both = lines(
            &parts(Value::Null),
            Some(&raw),
            &Feed::default(),
            &State::default(),
        );
        assert!(both.contains(&Line::Caption("Microphone")));
        let camera_only = lines(
            &parts(json!({ "devices": ["camera"] })),
            Some(&raw),
            &Feed::default(),
            &State::default(),
        );
        assert!(!camera_only.contains(&Line::Caption("Microphone")));
        // Before the first answer there is nothing to list.
        let silent = lines(
            &parts(Value::Null),
            None,
            &Feed::default(),
            &State::default(),
        );
        assert!(matches!(silent.last(), Some(Line::Message(_))));
    }
}

/// The Flyout under a shipped Theme, drawn off screen and captured in-process (see
/// `crate::theme_captures`): the real `ModuleFlyout`, fed by a real `Bar` and a detail for each
/// state. One Theme per run.
///
/// ```powershell
/// $env:LOOF_THEME_CAPTURE_ONLY = 'gloof'; cargo test theme_captures_of_the_privacy_flyout -- --ignored
/// ```
#[cfg(test)]
mod captures {
    use std::time::{Duration, Instant};

    use gpui::{AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds};
    use gpui::{WindowKind, WindowOptions, px};
    use loof_ipc::module_detail::DetailModule;
    use loof_ipc::privacy::PrivacyState;

    use super::*;
    use crate::module_flyout::{Content, Detail, ModuleFlyout, WIDTH, capture};

    /// A start of today at `hour:minute`, which is how the rows read "since".
    fn today(hour: u8, minute: u8) -> LocalTime {
        LocalTime {
            hour,
            minute,
            ..local_now()
        }
    }

    fn app(name: &str, since: LocalTime) -> PrivacyApp {
        PrivacyApp {
            name: name.to_owned(),
            since: Some(since),
        }
    }

    /// One state of the Flyout: file name and the detail.
    fn scenes() -> Vec<(&'static str, PrivacyDetail)> {
        let both = PrivacyDetail {
            state: PrivacyState {
                microphone: true,
                camera: true,
                rev: 1,
                ..PrivacyState::default()
            },
            camera: vec![app("Microsoft Teams", today(14, 5))],
            microphone: vec![
                app("Microsoft Teams", today(14, 2)),
                app("Voice Recorder", today(14, 20)),
            ],
        };
        let microphone_only = PrivacyDetail {
            state: PrivacyState {
                microphone: true,
                rev: 1,
                ..PrivacyState::default()
            },
            camera: Vec::new(),
            microphone: vec![app("Voice Recorder", today(14, 20))],
        };
        vec![("both", both), ("microphone", microphone_only)]
    }

    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_privacy_flyout() {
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
            for (index, (name, scene)) in scenes().into_iter().enumerate() {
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
                        loof_ipc::privacy::TOPIC,
                        serde_json::to_value(&scene.state).expect("a payload"),
                        Instant::now(),
                    );
                });
                let parts = Parts {
                    module: DetailModule::Privacy,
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
                    options: Value::Null,
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let detail = Detail::Extra(
                    DetailModule::Privacy,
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
                    out.join(format!("privacy-flyout-{name}.png")),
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

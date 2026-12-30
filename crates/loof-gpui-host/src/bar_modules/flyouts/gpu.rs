//! The Flyout of the GPU Module of the Bar. Its chip is in `../gpu.rs`.
//!
//! The header and the 90 s curve follow what the chip follows (its card and its metric). Then each
//! card has its block when the machine has several, a single card needs none: its memory, its
//! temperature when the driver reports one, and the apps that load the card most. The bottom
//! action opens Task Manager.

use std::time::Duration;

use loof_ipc::gpu::{GpuAdapter, GpuDetail, GpuStatus, Metric};
use loof_ipc::module_detail::AppUsage;
use loof_ipc::system::method;
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Figure, Line, Parts, State, apps, header, pair};

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// How often the open Flyout asks again for its detail (the apps): at the chip's cadence.
pub(super) fn cadence() -> Option<Duration> {
    Some(Duration::from_millis(1500))
}

/// The lines above the bottom action. `parts.options` are the options of the Module's
/// declaration, `feed.value` the last value of its topic, and `detail` the raw answer of
/// `system.module_detail` for `gpu`, `None` before the first one.
pub(super) fn lines(
    parts: &Parts,
    detail: Option<&Value>,
    feed: &Feed,
    _state: &State,
) -> Vec<Line> {
    let status = feed
        .value
        .as_ref()
        .and_then(GpuStatus::from_payload)
        .unwrap_or_default();
    let text = |key: &str| parts.options.get(key).and_then(Value::as_str);
    let detail = detail.and_then(|detail| serde_json::from_value::<GpuDetail>(detail.clone()).ok());
    // The list waits for a first delta: three dashes meanwhile.
    let top = detail
        .as_ref()
        .filter(|detail| detail.ready)
        .map(|detail| detail.top.as_slice());
    build(
        &status,
        text("adapter").unwrap_or("auto"),
        Metric::parse(text("metric")),
        top,
    )
}

/// The lines for `status`, the chip following the card named `wanted` and `metric`.
fn build(status: &GpuStatus, wanted: &str, metric: Metric, top: Option<&[AppUsage]>) -> Vec<Line> {
    let followed = status.pick(wanted);
    let value = followed
        .and_then(|adapter| adapter.percent(metric))
        .map_or_else(|| "—".to_owned(), |percent| format!("{}%", percent.round()));
    let mut lines = vec![
        header(
            match metric {
                Metric::Load => "GPU",
                Metric::Vram => "GPU memory",
            },
            Some(value),
        ),
        Line::Spark,
    ];
    // One card needs no name; several each have a block, led by their load.
    let several = status.adapters.len() > 1;
    for adapter in &status.adapters {
        if several {
            lines.push(Line::Adapter {
                name: adapter.name.clone(),
                load: format!("{}%", adapter.load.round()),
            });
            lines.push(Line::Meter {
                fraction: adapter.load.clamp(0., 100.) / 100.,
                warn: false,
            });
        }
        lines.push(memory(adapter));
        if let Some(degrees) = status.degrees(adapter) {
            lines.push(Line::Fact {
                label: "Temperature".into(),
                value: Figure::plain(format!(
                    "{degrees} °{}",
                    if status.fahrenheit { 'F' } else { 'C' }
                )),
                app: false,
            });
        }
    }
    apps(&mut lines, top, app_share);
    lines
}

/// The memory of a card: its own for a discrete one, the system memory it shares otherwise.
fn memory(adapter: &GpuAdapter) -> Line {
    Line::Fact {
        label: if adapter.discrete {
            "Dedicated memory"
        } else {
            "Shared memory"
        }
        .into(),
        value: if adapter.memory_total > 0 {
            Figure::split(pair(adapter.memory_used, adapter.memory_total))
        } else {
            Figure::dash()
        },
        app: false,
    }
}

/// What an app takes of the card: whole percents, and a floor for the faint users.
fn app_share(percent: f64) -> String {
    if percent < 1. {
        "<1%".to_owned()
    } else {
        format!("{:.0}%", percent.clamp(0., 100.))
    }
}

/// The bottom action: Task Manager, which has the per-engine graphs of the card.
pub(super) fn action(_parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    Some(task_manager())
}

fn task_manager() -> Line {
    Line::Action {
        label: "Open Task Manager",
        method: method::TASK_MANAGER,
        params: json!({ "manager": "task_manager" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, discrete: bool, load: f32, used: u64, total: u64) -> GpuAdapter {
        GpuAdapter {
            name: name.into(),
            discrete,
            load,
            memory_used: used,
            memory_total: total,
            ..GpuAdapter::default()
        }
    }

    fn app(name: &str, value: f64) -> AppUsage {
        AppUsage {
            name: name.into(),
            value,
        }
    }

    const GIB: u64 = 1 << 30;

    fn fact(label: &str, strong: &str, rest: &str) -> Line {
        Line::Fact {
            label: label.into(),
            value: Figure::split((strong.into(), rest.into())),
            app: false,
        }
    }

    fn dash() -> Line {
        Line::Fact {
            label: "—".into(),
            value: Figure::dash(),
            app: false,
        }
    }

    #[test]
    fn one_card_has_no_block_of_its_own() {
        let status = GpuStatus {
            adapters: vec![card("Radeon", true, 12.4, GIB + GIB / 5, 4 * GIB)],
            fahrenheit: false,
        };
        let top = [app("Microsoft Edge", 6.2), app("Photos", 0.4)];
        let lines = build(&status, "auto", Metric::Load, Some(&top));
        assert_eq!(lines[0], header("GPU", Some("12%".into())));
        assert_eq!(lines[1], Line::Spark);
        assert_eq!(lines[2], fact("Dedicated memory", "1.20", "of 4.00 GB"));
        // No temperature row when the driver reports none.
        assert_eq!(lines[3], Line::Caption("Top apps"));
        assert_eq!(
            lines[4],
            Line::Fact {
                label: "Microsoft Edge".into(),
                value: Figure::plain("6%"),
                app: true,
            }
        );
        assert_eq!(
            lines[5],
            Line::Fact {
                label: "Photos".into(),
                value: Figure::plain("<1%"),
                app: true,
            }
        );
        // A list shorter than three keeps its place with a dash.
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[6], dash());
    }

    #[test]
    fn the_apps_wait_for_a_first_delta_with_three_dashes() {
        let status = GpuStatus {
            adapters: vec![card("Radeon", true, 37., 3 * GIB, 8 * GIB)],
            fahrenheit: false,
        };
        let lines = build(&status, "auto", Metric::Load, None);
        assert_eq!(
            &lines[3..],
            [Line::Caption("Top apps"), dash(), dash(), dash()]
        );
    }

    #[test]
    fn the_temperature_is_a_row_in_the_unit_of_windows() {
        let mut radeon = card("Radeon", true, 37., 3 * GIB, 8 * GIB);
        radeon.temperature = Some(62.);
        let mut status = GpuStatus {
            adapters: vec![radeon],
            fahrenheit: false,
        };
        assert_eq!(
            build(&status, "auto", Metric::Load, None)[3],
            Line::Fact {
                label: "Temperature".into(),
                value: Figure::plain("62 °C"),
                app: false,
            }
        );
        status.fahrenheit = true;
        assert_eq!(
            build(&status, "auto", Metric::Load, None)[3],
            Line::Fact {
                label: "Temperature".into(),
                value: Figure::plain("144 °F"),
                app: false,
            }
        );
    }

    #[test]
    fn several_cards_each_have_a_block_and_the_header_follows_the_chip() {
        let mut radeon = card("Radeon", true, 37., 3 * GIB, 8 * GIB);
        radeon.temperature = Some(62.);
        let status = GpuStatus {
            adapters: vec![radeon, card("Intel Arc", false, 4., GIB / 2, 8 * GIB)],
            fahrenheit: false,
        };
        let lines = build(&status, "auto", Metric::Load, None);
        assert_eq!(lines[0], header("GPU", Some("37%".into())));
        let block = |name: &str, load: &str, fraction: f32| {
            [
                Line::Adapter {
                    name: name.into(),
                    load: load.into(),
                },
                Line::Meter {
                    fraction,
                    warn: false,
                },
            ]
        };
        assert_eq!(&lines[2..4], block("Radeon", "37%", 0.37));
        assert_eq!(lines[4], fact("Dedicated memory", "3.00", "of 8.00 GB"));
        assert_eq!(&lines[6..8], block("Intel Arc", "4%", 0.04));
        assert_eq!(lines[8], fact("Shared memory", "0.50", "of 8.00 GB"));
        // The chip follows the second card, on its memory.
        let lines = build(&status, "intel arc", Metric::Vram, None);
        assert_eq!(lines[0], header("GPU memory", Some("6%".into())));
    }

    #[test]
    fn a_card_without_a_memory_total_shows_a_dash() {
        let status = GpuStatus {
            adapters: vec![card("Radeon", true, 1., 0, 0)],
            fahrenheit: false,
        };
        let lines = build(&status, "auto", Metric::Vram, None);
        assert_eq!(lines[0], header("GPU memory", Some("—".into())));
        assert_eq!(
            lines[2],
            Line::Fact {
                label: "Dedicated memory".into(),
                value: Figure::dash(),
                app: false,
            }
        );
    }

    #[test]
    fn without_a_payload_the_flyout_keeps_its_header_and_its_reserved_rows() {
        let lines = build(&GpuStatus::default(), "auto", Metric::Load, None);
        assert_eq!(lines[0], header("GPU", Some("—".into())));
        assert_eq!(lines[1], Line::Spark);
        assert_eq!(
            &lines[2..],
            [Line::Caption("Top apps"), dash(), dash(), dash()]
        );
    }

    #[test]
    fn the_apps_are_whole_percents_with_a_floor() {
        assert_eq!(app_share(0.2), "<1%");
        assert_eq!(app_share(1.), "1%");
        assert_eq!(app_share(27.6), "28%");
        assert_eq!(app_share(140.), "100%");
    }

    #[test]
    fn the_action_opens_task_manager() {
        assert_eq!(
            task_manager(),
            Line::Action {
                label: "Open Task Manager",
                method: method::TASK_MANAGER,
                params: json!({ "manager": "task_manager" }),
            }
        );
    }
    /// The `gpu` payload the captures feed: a discrete card at `load` % with its memory and, when
    /// `temperature`, its temperature, and an integrated one beside it when `two`.
    fn payload(load: f64, temperature: bool, two: bool) -> Value {
        let mut adapters = vec![json!({
            "id": "00000000_0000ff17", "name": "AMD Radeon RX 9070", "discrete": true,
            "load": load, "memory_used": 3_328_599_654u64,
            "memory_total": 16_977_985_536u64,
            "temperature": temperature.then_some(62.0)
        })];
        if two {
            adapters.push(json!({
                "id": "00000000_00001111", "name": "AMD Radeon Graphics", "discrete": false,
                "load": 4.0, "memory_used": 629_145_600u64, "memory_total": 8_388_608_000u64
            }));
        }
        json!({ "adapters": adapters, "fahrenheit": false })
    }

    /// The Flyout in three states (two cards with a temperature and its apps, one card without a
    /// temperature, and the first second with the apps still reserved) under a shipped Theme,
    /// written to `<target>/captures-theme/<theme>/gpu-flyout-<state>.png`. GPUI runs one
    /// application per process: one Theme per run, `LOOF_THEME_CAPTURE_ONLY=<id>`.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_gpu_flyout() {
        use crate::module_flyout::capture::{Hosted, park};
        use crate::module_flyout::{Content, Detail, ModuleFlyout, WIDTH};
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions, px,
        };
        use loof_ipc::module_detail::DetailModule;
        use std::time::{Duration, Instant};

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
        let dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
            })
            .join("captures-theme")
            .join(theme);
        std::fs::create_dir_all(&dir).expect("output folder");
        let apps = |names: &[(&str, f64)]| {
            Detail::Extra(
                DetailModule::Gpu,
                serde_json::to_value(GpuDetail {
                    ready: true,
                    top: names
                        .iter()
                        .map(|(name, value)| app(name, *value))
                        .collect(),
                })
                .expect("a detail"),
            )
        };
        // (state, two cards, temperature, detail)
        let states = vec![
            (
                "two",
                true,
                true,
                Some(apps(&[
                    ("Blender", 28.),
                    ("Microsoft Edge", 4.),
                    ("Desktop Window Manager", 2.),
                ])),
            ),
            (
                "one",
                false,
                false,
                Some(apps(&[
                    ("Microsoft Edge", 6.),
                    ("Desktop Window Manager", 3.),
                    ("Photos", 0.4),
                ])),
            ),
            ("loading", false, true, None),
        ];
        let expected = states.len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (state, two, temperature, detail) in states {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let options = json!({});
                let bar = cx.new(|cx| {
                    let mut bar = crate::bar::Bar::new(
                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                        std::path::PathBuf::new(),
                        commands.clone(),
                        false,
                    );
                    bar.configure(
                        &json!({ "edge": "top", "end": [{ "type": "gpu", "options": options }] }),
                        true,
                        cx,
                    );
                    let now = Instant::now();
                    for i in 0..=60u64 {
                        let load = if i == 60 {
                            37.
                        } else {
                            30. + 25. * (i as f64 / 5.).sin()
                        };
                        let at = now - Duration::from_millis(300 + 1500 * (60 - i));
                        bar.feed_at("gpu", payload(load, temperature, two), at);
                    }
                    bar
                });
                let parts = Parts {
                    module: DetailModule::Gpu,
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
                    options: json!({}),
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let feed = Feed::read(&parts, cx);
                let height =
                    Content::of(&parts, detail.as_ref(), &feed, &State::default()).height();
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
                            let flyout =
                                cx.new(|cx| ModuleFlyout::new(1, parts, detail, height, cx));
                            cx.new(|_| Hosted(flyout.into()))
                        },
                    )
                    .expect("window");
                windows.push((handle, height, dir.join(format!("gpu-flyout-{state}.png"))));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, height, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| park(window, (WIDTH, *height)));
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

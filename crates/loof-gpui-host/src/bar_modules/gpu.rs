//! The GPU Module of the Bar: its chip. Its Flyout is in `flyouts/gpu.rs`.
//!
//! The chip is the one of cpu and ram for the graphics card: the same `leading` and
//! `value_display` choices, the same 90 s curve, drawn by `Bar::gauge_chip`. It adds what a
//! graphics card has: the `metric` it follows (its load or its video memory), the card it follows
//! (`adapter`), and the temperature after the value.
//!
//! A value that changes on screen sits in a box as wide as its widest form, measured by the real
//! font (the widest form is laid out invisibly and the value is right-aligned over it), with
//! tabular figures: a tick never moves the neighbours.
//!
//! The chip draws nothing while the core has published no card: before the first sample, and on a
//! machine whose Windows counts none (a virtual machine without a GPU).

use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, Context, FontFeatures, FontWeight, MouseButton, SharedString, div, prelude::*, px,
};
use loof_ipc::gpu::{GpuAdapter, GpuStatus, Metric, TOPIC};
use serde_json::{Value, json};

use super::{Kind, Module};
use crate::bar::{Bar, Gauge, RESOURCE_ICON, Reaction, ValueDisplay};
use crate::bar_theme::ChipKind;

/// The widest percentage and temperature the boxes keep room for. The figures are tabular, so
/// the zeros stand for every digit.
const WIDEST_PERCENT: &str = "100%";
const WIDEST_DEGREES: &str = "100°";

/// The options of a GPU Module, as its declaration gives them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Options {
    /// `click = "tool"`: Task Manager on a click, the Flyout on a right click.
    pub tool: bool,
    /// `leading = "icon"` (the default): the card's icon rather than the word GPU.
    pub icon: bool,
    pub display: ValueDisplay,
    pub metric: Metric,
    /// `temperature = true`: the temperature after the value.
    pub temperature: bool,
    /// `adapter`: `auto` or the name of a card.
    pub adapter: String,
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            tool: text("click") == Some("tool"),
            icon: text("leading") != Some("label"),
            display: match text("value_display") {
                Some("percentage") => ValueDisplay::Percentage,
                Some("vertical_gauge") => ValueDisplay::Vertical,
                Some("graph") => ValueDisplay::Graph,
                _ => ValueDisplay::Radial,
            },
            metric: Metric::parse(text("metric")),
            temperature: options.get("temperature").and_then(Value::as_bool) == Some(true),
            adapter: text("adapter").unwrap_or("auto").trim().to_owned(),
        }
    }

    /// The card the Module follows and the figure it shows, from the last `gpu` payload.
    pub(crate) fn follow<'a>(
        &self,
        status: &'a GpuStatus,
    ) -> Option<(&'a GpuAdapter, Option<f32>)> {
        let adapter = status.pick(&self.adapter)?;
        Some((adapter, adapter.percent(self.metric)))
    }
}

/// A chip answers every click: the Flyout, or Task Manager (and the Flyout on a right click).
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

/// A figure of the chip in a box as wide as `widest`, which is laid out invisibly: the box is
/// measured by the real font, not estimated. The value is right-aligned in it.
pub(super) fn fixed(value: String, widest: &'static str, color: gpui::Rgba) -> gpui::Div {
    tabular(div())
        .relative()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(div().opacity(0.).child(widest))
        .child(div().absolute().top_0().right_0().child(value))
}

/// Tabular figures (`tnum`): every digit as wide as the others, for a value that ticks.
fn tabular<E: Styled>(mut element: E) -> E {
    element
        .text_style()
        .get_or_insert_with(Default::default)
        .font_features = Some(FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
    element
}

/// `37%`, or a dash while the figure is unknown.
fn percent_text(percent: Option<f32>) -> String {
    percent.map_or_else(|| "—".to_owned(), |percent| format!("{}%", percent.round()))
}

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the `gpu` topic
    /// is `self.values["gpu"]`.
    pub(super) fn gpu_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let status = self.values.get(TOPIC).and_then(GpuStatus::from_payload)?;
        let (adapter, percent) = options.follow(&status)?;
        let degrees = options
            .temperature
            .then(|| status.degrees(adapter))
            .flatten();
        let icon = options
            .icon
            .then(|| {
                crate::glyphs::resource(
                    "gpu",
                    loof_style::IconPack::Gloof,
                    self.theme
                        .icon_inks
                        .ink(crate::bar_theme::ChipKind::Gpu, self.theme.muted),
                    RESOURCE_ICON,
                    scale,
                )
            })
            .flatten();
        let gauge = Gauge {
            icon: options.icon,
            display: options.display,
            resource_monitor: false,
            align: crate::popup::Align::End,
        };
        let text = crate::dock_theme::color(self.theme.text);
        let chip = if options.display == ValueDisplay::Percentage {
            let leading = match icon {
                Some(icon) => self.windy(gpui::img(icon).flex_none().size(px(RESOURCE_ICON))),
                None => div()
                    .text_color(crate::dock_theme::color(self.theme.label))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("GPU")
                    .into_any_element(),
            };
            div()
                .id(SharedString::from(id.clone()))
                .flex()
                .items_center()
                .gap(px(6.))
                .map(|chip| self.control(Some(ChipKind::Gpu)).apply(chip))
                .child(leading)
                .child(fixed(percent_text(percent), WIDEST_PERCENT, text))
        } else {
            self.gauge_chip(
                id.clone(),
                TOPIC,
                "GPU",
                icon,
                gauge,
                percent.map(|percent| percent.round() as i64),
                String::new(),
                false,
                scale,
            )
        };
        let chip = chip
            .children(degrees.map(|degrees| fixed(format!("{degrees}°"), WIDEST_DEGREES, text)));
        // The Flyout on a click, or Task Manager directly (`click = "tool"`).
        let direct = (
            loof_ipc::system::method::TASK_MANAGER,
            json!({ "manager": "task_manager" }),
        );
        let chip = self.module_click(chip, &id, TOPIC, false, direct, cx);
        Some(if options.tool {
            self.open_on_right_click(chip, &id, Kind::Gpu, cx)
                .into_any_element()
        } else {
            chip.into_any_element()
        })
    }

    /// With `click = "tool"` the left click opens Task Manager and the right click the Flyout.
    pub(super) fn open_on_right_click(
        &self,
        chip: gpui::Stateful<gpui::Div>,
        id: &str,
        kind: Kind,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let key = id.to_owned();
        let probe_key = key.clone();
        chip.relative()
            .child(crate::bar::probe(&self.layout, move |layout, bounds| {
                layout.items.insert(probe_key.clone(), bounds);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |bar, event: &gpui::MouseDownEvent, window, cx| {
                    // Its Flyout is its menu: the Bar behind it offers nothing.
                    cx.stop_propagation();
                    let owner = format!("module-flyout:{}:{key}", bar.surface);
                    if crate::popup::is_open_from(&owner) {
                        return;
                    }
                    let parts = crate::module_flyout::Parts {
                        module: kind.detail_module(),
                        anchor: bar.button_anchor(&key, event.position.x, window, cx),
                        owner,
                        source: crate::module_flyout::Source::Bar(cx.entity().downgrade()),
                        commands: bar.commands.clone(),
                        resource_monitor: false,
                        icons: bar.theme.icons,
                        warn: bar.theme.badge,
                        options: bar.options_at(&key),
                    };
                    cx.defer(move |cx| crate::module_flyout::open(cx, parts));
                }),
            )
    }

    /// Adds the figure the first GPU Module of the Bar follows to the history its curve and its
    /// Flyout draw. One series serves them all: the Modules of a Bar share the card and the
    /// metric they are first declared with.
    pub(in crate::bar) fn record_gpu(&mut self, payload: &Value, at: Instant) {
        let options = self.zones.iter().flatten().find_map(|module| match module {
            Module::Extra(Kind::Gpu, options) => Some(Options::parse(options)),
            _ => None,
        });
        let Some(options) = options else { return };
        let percent =
            GpuStatus::from_payload(payload).and_then(|status| options.follow(&status)?.1);
        if let Some(percent) = percent {
            self.history.push(TOPIC, percent, at);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_options_default_to_the_gauge_of_the_load_on_the_discrete_card() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                tool: false,
                icon: true,
                display: ValueDisplay::Radial,
                metric: Metric::Load,
                temperature: false,
                adapter: "auto".into(),
            }
        );
        assert_eq!(Options::parse(&json!({})), options);
    }

    #[test]
    fn each_option_is_read_and_a_bad_one_falls_back() {
        let options = Options::parse(&json!({
            "click": "tool",
            "leading": "label",
            "value_display": "graph",
            "metric": "vram",
            "temperature": true,
            "adapter": " Intel Arc "
        }));
        assert!(options.tool);
        assert!(!options.icon);
        assert_eq!(options.display, ValueDisplay::Graph);
        assert_eq!(options.metric, Metric::Vram);
        assert!(options.temperature);
        assert_eq!(options.adapter, "Intel Arc");
        let bad = Options::parse(&json!({
            "click": 3, "leading": "x", "value_display": "rate", "metric": [],
            "temperature": "yes", "adapter": null
        }));
        assert!(!bad.tool && bad.icon && !bad.temperature);
        assert_eq!(bad.display, ValueDisplay::Radial);
        assert_eq!(bad.metric, Metric::Load);
        assert_eq!(bad.adapter, "auto");
        for (name, display) in [
            ("percentage", ValueDisplay::Percentage),
            ("vertical_gauge", ValueDisplay::Vertical),
            ("radial_gauge", ValueDisplay::Radial),
        ] {
            let parsed = Options::parse(&json!({ "value_display": name }));
            assert_eq!(parsed.display, display, "{name}");
        }
    }

    #[test]
    fn the_chip_follows_the_card_and_the_metric_of_its_options() {
        let status = GpuStatus::from_payload(&json!({
            "adapters": [
                { "name": "Radeon", "discrete": true, "load": 37.0,
                  "memory_used": 2147483648u64, "memory_total": 8589934592u64 },
                { "name": "Arc", "load": 4.0 }
            ]
        }))
        .unwrap();
        let follow = |options: Value| {
            let (adapter, percent) = Options::parse(&options).follow(&status).unwrap();
            (adapter.name.clone(), percent)
        };
        assert_eq!(follow(json!({})), ("Radeon".into(), Some(37.)));
        assert_eq!(
            follow(json!({ "metric": "vram" })),
            ("Radeon".into(), Some(25.))
        );
        assert_eq!(
            follow(json!({ "adapter": "arc" })),
            ("Arc".into(), Some(4.))
        );
        // A card without a memory total has no memory share.
        assert_eq!(
            follow(json!({ "adapter": "Arc", "metric": "vram" })),
            ("Arc".into(), None)
        );
        // No card, nothing to follow: the chip draws nothing.
        assert!(
            Options::parse(&json!({}))
                .follow(&GpuStatus::default())
                .is_none()
        );
    }

    #[test]
    fn a_figure_reads_as_a_rounded_percentage_or_a_dash() {
        assert_eq!(percent_text(Some(36.6)), "37%");
        assert_eq!(percent_text(Some(0.)), "0%");
        assert_eq!(percent_text(None), "—");
    }
    /// The `gpu` payload the captures feed: a discrete card at `load` % with its memory and its
    /// temperature, and an integrated one beside it.
    pub(crate) fn sample(load: f64) -> Value {
        json!({
            "adapters": [
                {
                    "id": "00000000_0000ff17", "name": "AMD Radeon RX 9070", "discrete": true,
                    "load": load, "memory_used": 3_328_599_654u64,
                    "memory_total": 16_977_985_536u64, "temperature": 62.0
                },
                {
                    "id": "00000000_00001111", "name": "AMD Radeon Graphics", "discrete": false,
                    "load": 4.0, "memory_used": 629_145_600u64,
                    "memory_total": 8_388_608_000u64
                }
            ],
            "fahrenheit": false
        })
    }

    /// Where the captures of `theme` go: the build's target folder (`CARGO_TARGET_DIR`), else the
    /// worktree's.
    pub(crate) fn captures_dir(theme: &str) -> std::path::PathBuf {
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
            });
        let dir = target.join("captures-theme").join(theme);
        std::fs::create_dir_all(&dir).expect("output folder");
        dir
    }

    /// A surface laid on a plain ground, as the desktop would show behind it.
    struct Ground {
        color: u32,
        child: gpui::AnyView,
    }

    impl Render for Ground {
        fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .bg(gpui::rgb(self.color))
                .child(self.child.clone())
        }
    }

    /// The chips of the Module in every state, under both shipped Themes and both grounds, written
    /// to `<target>/captures-theme/<theme>/gpu-chips-<ground>.png`. In order: the circular gauge
    /// (default), the percentage, the label with a percentage, the vertical gauge, the 90 s curve,
    /// the gauge with the temperature, the percentage with the temperature, the video memory.
    /// `LOOF_THEME_CAPTURE_ONLY=<id>` keeps one Theme.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_gpu_chips() {
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions,
        };
        use std::time::Duration;

        const SIZE: (f32, f32) = (820., 36.);
        let mut shots = Vec::new();
        for (theme, values) in crate::theme_captures::themes() {
            let style = crate::theme_captures::style(
                &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
                &values,
            );
            for (ground, color) in crate::theme_captures::GROUNDS {
                shots.push((
                    captures_dir(theme).join(format!("gpu-chips-{ground}.png")),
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
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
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
                            let bar = cx.new(|cx| {
                                let mut bar = Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    std::path::PathBuf::new(),
                                    commands,
                                    false,
                                );
                                bar.set_style(&style, true);
                                bar.without_material();
                                let percentage = json!({ "value_display": "percentage" });
                                bar.configure(
                                    &json!({ "edge": "top", "end": [
                                        { "type": "gpu" },
                                        { "type": "gpu", "options": percentage },
                                        { "type": "gpu", "options": {
                                            "leading": "label", "value_display": "percentage" } },
                                        { "type": "gpu", "options": {
                                            "value_display": "vertical_gauge" } },
                                        { "type": "gpu", "options": { "value_display": "graph" } },
                                        { "type": "gpu", "options": { "temperature": true } },
                                        { "type": "gpu", "options": {
                                            "value_display": "percentage", "temperature": true } },
                                        { "type": "gpu", "options": { "metric": "vram" } }
                                    ] }),
                                    true,
                                    cx,
                                );
                                let now = Instant::now();
                                for i in 0..=60u64 {
                                    let load = 30. + 25. * (i as f64 / 5.).sin();
                                    let at = now - Duration::from_millis(300 + 1500 * (60 - i));
                                    let load = if i == 60 { 37. } else { load };
                                    bar.feed_at(TOPIC, sample(load), at);
                                }
                                bar
                            });
                            cx.new(|_| Ground {
                                color,
                                child: bar.into(),
                            })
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

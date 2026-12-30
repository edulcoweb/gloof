//! "Gates" page: the demonstrations of the blocking prerequisites, reachable from
//! the diagnostics page. Temporary: the application skeleton replaces it.
//!
//! - text field with IME (prerequisite 1): two fields, a live composition state;
//! - keyboard (prerequisite 2): Tab, Shift+Tab, visible focus, Enter, Space, Esc;
//! - scrolling (prerequisite 3): virtualized list of 400 real registry settings;
//! - measurement (prerequisites 3 and 4): scrolling bench and frame time, see [`frame_stats`].

pub mod frame_stats;
pub mod rows;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    IntoElement, Pixels, Render, SharedString, Stateful, Window, div, prelude::*, px, rgb,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::{self, ACTIVATABLE_CONTEXT, Activate, Cancel, focus_ring};
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::virtual_list::{VirtualList, VirtualListEvent};
use serde_json::Value;

use self::frame_stats::{FrameProbe, SharedStats};
use self::rows::{ROW_COUNT, Row, Source, Widget};

// Provisional palette of the page; the kit's token set will replace it.
const BACKGROUND: u32 = 0x14161b;
const TEXT: u32 = 0xe8eaed;
const MUTED: u32 = 0x8b919c;
const CARD: u32 = 0x1d2027;
const BORDER: u32 = 0x363c48;
const ACCENT: u32 = 0x3b82f6;
const OK: u32 = 0x4ec27a;

const ROW_HEIGHT: f32 = 36.;
/// Speed of the scrolling bench: a vigorous mouse-wheel turn.
const BENCH_SPEED: f32 = 4_000.;
const BENCH_DURATION: Duration = Duration::from_secs(5);
const LOG_LINES: usize = 6;

pub const KEY_TARGETS: [&str; 3] = ["Alpha", "Beta", "Gamma"];

pub enum GatesEvent {
    /// Back to the diagnostics page.
    Back,
}

struct Bench {
    started: Instant,
}

pub struct Gates {
    pub(crate) text_a: Entity<TextInput>,
    pub(crate) text_b: Entity<TextInput>,
    pub(crate) list: Entity<VirtualList>,
    pub(crate) back: FocusHandle,
    pub(crate) targets: [FocusHandle; 3],
    pub(crate) bench_button: FocusHandle,
    rows: Rc<RefCell<Vec<Row>>>,
    source: Source,
    log: VecDeque<String>,
    /// Activations (Enter, Space, click) of each keyboard target.
    pub(crate) activations: [usize; 3],
    /// Esc presses that reached the page (no control took them).
    pub(crate) escapes: usize,
    /// Last row of the list activated (Enter, Space).
    pub(crate) activated_row: Option<usize>,
    stats: SharedStats,
    bench: Option<Bench>,
    pub(crate) bench_result: Option<String>,
}

impl EventEmitter<GatesEvent> for Gates {}

impl Gates {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let rows = Rc::new(RefCell::new(Vec::new()));
        let stats: SharedStats = Rc::default();

        let text_a = cx.new(|cx| {
            TextInput::new(cx)
                .with_value("Hello — こんにちは 🙂")
                .with_placeholder("Type here, compose with an IME, paste…")
        });
        let text_b = cx.new(|cx| {
            TextInput::new(cx)
                .with_placeholder("Second field, 12 characters at most")
                .with_max_chars(12)
        });
        cx.subscribe(&text_a, |this, _, event: &TextInputEvent, cx| {
            this.note(format!("field A: {event:?}"), cx);
        })
        .detach();
        cx.subscribe(&text_b, |this, _, event: &TextInputEvent, cx| {
            this.note(format!("field B: {event:?}"), cx);
        })
        .detach();
        // The fields repaint on their own; the page follows their state (live composition).
        cx.observe(&text_a, |_, _, cx| cx.notify()).detach();

        let list = cx.new(|cx| {
            let rows = rows.clone();
            let stats = stats.clone();
            VirtualList::new(
                0,
                px(ROW_HEIGHT),
                move |index, selected, _, _| render_row(&rows.borrow(), index, selected, &stats),
                cx,
            )
        });
        cx.subscribe(&list, |this, _, event: &VirtualListEvent, cx| {
            if let VirtualListEvent::Activated(index) = event {
                this.activated_row = Some(*index);
                this.note(format!("list: row {index} activated"), cx);
            }
        })
        .detach();

        let mut gates = Self {
            text_a,
            text_b,
            list,
            back: focus::tab_stop_handle(cx),
            targets: std::array::from_fn(|_| focus::tab_stop_handle(cx)),
            bench_button: focus::tab_stop_handle(cx),
            rows,
            source: Source::Compiled,
            log: VecDeque::new(),
            activations: [0; 3],
            escapes: 0,
            activated_row: None,
            stats,
            bench: None,
            bench_result: None,
        };
        // Without a core, the registry compiled into the binary provides the rows.
        gates.set_registry(&rows::compiled_registry(), Source::Compiled, cx);
        gates
    }

    /// Replaces the rows of the list with those of the given registry.
    pub fn set_registry(&mut self, registry: &Value, source: Source, cx: &mut Context<Self>) {
        match rows::rows_from_registry(registry, ROW_COUNT) {
            Ok(rows) => {
                let count = rows.len();
                *self.rows.borrow_mut() = rows;
                self.source = source;
                self.list.update(cx, |list, cx| list.set_count(count, cx));
            }
            Err(error) => self.note(format!("registry unusable: {error}"), cx),
        }
        cx.notify();
    }

    pub fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }

    /// Gives the focus to the first control of the page in Tab order.
    pub fn focus_first(&self, window: &mut Window) {
        window.focus(&self.back);
    }

    /// Frozen state for screenshots (`LOOF_SETTINGS_GPUI_DEMO`): `ime` (composition in
    /// progress in field A), `keys` (focus on Beta), `list` (row 7 selected in the focused
    /// list), `bench` (starts the scrolling bench).
    pub fn apply_demo(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match name {
            "ime" => {
                self.text_a.update(cx, |input, cx| {
                    input.set_value("Hello ", cx);
                    input.compose_for_demo("きょう", cx);
                });
                self.text_a.read(cx).focus(window);
            }
            "keys" => window.focus(&self.targets[1]),
            // Field A empty and focused: tests driven from outside (emoji panel).
            "empty" => {
                self.text_a.update(cx, |input, cx| input.set_value("", cx));
                self.text_a.read(cx).focus(window);
            }
            "list" => {
                self.list.update(cx, |list, cx| list.select(Some(7), cx));
                window.focus(&self.list.focus_handle(cx));
            }
            // Memory measurement: the list has gone through its rows before the reading.
            "bench" => self.start_bench(window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Name of the control that has the focus, for the automated test.
    pub(crate) fn focused_name(&self, window: &Window, cx: &App) -> &'static str {
        let named: [(FocusHandle, &'static str); 8] = [
            (self.back.clone(), "back"),
            (self.text_a.focus_handle(cx), "field A"),
            (self.text_b.focus_handle(cx), "field B"),
            (self.targets[0].clone(), "Alpha"),
            (self.targets[1].clone(), "Beta"),
            (self.targets[2].clone(), "Gamma"),
            (self.bench_button.clone(), "benchmark"),
            (self.list.focus_handle(cx), "list"),
        ];
        named
            .iter()
            .find(|(handle, _)| handle.is_focused(window))
            .map_or("none", |(_, name)| name)
    }

    fn note(&mut self, text: String, cx: &mut Context<Self>) {
        self.log.push_front(text);
        self.log.truncate(LOG_LINES);
        cx.notify();
    }

    fn activate_target(&mut self, index: usize, how: &str, cx: &mut Context<Self>) {
        self.activations[index] += 1;
        self.note(format!("{} activated ({how})", KEY_TARGETS[index]), cx);
    }

    // --- Scrolling bench ----------------------------------------------------------------

    pub(crate) fn is_benching(&self) -> bool {
        self.bench.is_some()
    }

    /// Starts the bench: the list scrolls from top to bottom and back for five seconds, one frame
    /// after the other, and the frame time is measured (see [`frame_stats`]).
    pub(crate) fn start_bench(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bench.is_some() {
            return;
        }
        self.stats.borrow_mut().start();
        self.bench = Some(Bench {
            started: Instant::now(),
        });
        self.bench_result = None;
        self.bench_tick(window, cx);
    }

    fn bench_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bench) = &self.bench else { return };
        let elapsed = bench.started.elapsed();
        if elapsed >= BENCH_DURATION {
            self.finish_bench(cx);
            return;
        }
        let max = self.list.read(cx).max_scroll_top();
        if max > Pixels::ZERO {
            // Triangle: go down to the bottom, then back.
            let travelled = (elapsed.as_secs_f32() * BENCH_SPEED) % (2. * f32::from(max));
            let top = if travelled < f32::from(max) {
                travelled
            } else {
                2. * f32::from(max) - travelled
            };
            self.list
                .update(cx, |list, cx| list.set_scroll_top(px(top), cx));
        }
        cx.notify();
        let this = cx.entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |this, cx| this.bench_tick(window, cx));
        });
    }

    fn finish_bench(&mut self, cx: &mut Context<Self>) {
        self.bench = None;
        let summary = {
            let mut stats = self.stats.borrow_mut();
            stats.stop();
            stats.summary()
        };
        let text = summary.describe();
        eprintln!("[loof-settings] scroll bench: {text}");
        if let Ok(path) = std::env::var("LOOF_GATES_REPORT") {
            let report = serde_json::json!({
                "scroll_bench": summary.as_json(),
                "seconds": BENCH_DURATION.as_secs(),
                "speed_px_per_s": BENCH_SPEED,
                "rows": self.row_count(),
            });
            let _ = std::fs::write(
                path,
                serde_json::to_string_pretty(&report).unwrap_or_default(),
            );
        }
        self.bench_result = Some(text);
        cx.notify();
    }

    pub(crate) fn bench_summary(&self) -> frame_stats::Summary {
        self.stats.borrow().summary()
    }

    // --- Rendering -----------------------------------------------------------------------------

    /// Keyboard button: Tab stop, focus ring, Enter and Space (`Activate` action) and
    /// click.
    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        handle: &FocusHandle,
        cx: &mut Context<Self>,
        on_activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Stateful<gpui::Div> {
        let on_key = on_activate.clone();
        let tokens = loof_gpui_kit::tokens::tokens(cx);
        focus_ring(
            div()
                .id(id)
                .key_context(ACTIVATABLE_CONTEXT)
                .track_focus(handle)
                .on_action(cx.listener(move |this, _: &Activate, window, cx| {
                    on_key(this, window, cx);
                }))
                .on_click(cx.listener(move |this, _, window, cx| on_activate(this, window, cx)))
                .cursor_pointer()
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(BORDER))
                .bg(rgb(CARD))
                .hover(|style| style.bg(rgb(0x262a33)))
                .font_weight(FontWeight::MEDIUM),
            &tokens,
        )
        .child(label.into())
    }

    fn section(title: &'static str, hint: &'static str) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(14.))
            .rounded(px(10.))
            .bg(rgb(CARD))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(hint))
    }

    fn ime_state(&self, cx: &App) -> String {
        let buffer = self.text_a.read(cx).buffer();
        let selection = buffer.selection();
        match buffer.marked() {
            Some(marked) => format!(
                "composing {:?} at {}..{} | cursor {}",
                &buffer.content()[marked.clone()],
                marked.start,
                marked.end,
                buffer.cursor()
            ),
            None => format!(
                "idle | selection {}..{} | {} bytes",
                selection.start,
                selection.end,
                buffer.content().len()
            ),
        }
    }
}

fn render_row(rows: &[Row], index: usize, selected: bool, stats: &SharedStats) -> AnyElement {
    stats.borrow_mut().row_built();
    let Some(row) = rows.get(index) else {
        return div().into_any_element();
    };
    let widget: AnyElement = match &row.widget {
        Widget::Toggle(on) => div()
            .w(px(30.))
            .h(px(16.))
            .rounded_full()
            .bg(rgb(if *on { ACCENT } else { BORDER }))
            .flex()
            .items_center()
            .px(px(2.))
            .when(*on, |track| track.justify_end())
            .child(div().size(px(12.)).rounded_full().bg(rgb(TEXT)))
            .into_any_element(),
        Widget::Swatch(color) => div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(*color)),
            )
            .child(div().text_color(rgb(MUTED)).child(format!("#{color:06x}")))
            .into_any_element(),
        Widget::Chip(value) => div()
            .px(px(8.))
            .py(px(1.))
            .rounded_full()
            .bg(rgb(BORDER))
            .ellipsis()
            .child(value.clone())
            .into_any_element(),
        Widget::Text(value) => div()
            .text_color(rgb(MUTED))
            .ellipsis()
            .child(value.clone())
            .into_any_element(),
    };
    div()
        .size_full()
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .text_size(px(13.))
        .text_color(rgb(if selected { 0xffffff } else { TEXT }))
        .child(div().flex_1().min_w_0().ellipsis().child(row.label.clone()))
        .child(
            div()
                .w(px(190.))
                .flex_none()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .ellipsis()
                .child(row.id.clone()),
        )
        .child(div().w(px(130.)).flex_none().flex().child(widget))
        .into_any_element()
}

impl Render for Gates {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stats = self.stats.clone();
        let ime_state = self.ime_state(cx);
        let benching = self.is_benching();
        let source = self.source;
        let row_count = self.row_count();

        let targets = div()
            .flex()
            .gap(px(8.))
            .children(KEY_TARGETS.iter().enumerate().map(|(index, name)| {
                self.button(
                    ("target", index),
                    format!("{name} ({})", self.activations[index]),
                    &self.targets[index],
                    cx,
                    move |this, _, cx| this.activate_target(index, "Enter, Space or click", cx),
                )
            }));

        let bench_label = if benching {
            "Benchmark running…"
        } else {
            "Run scroll benchmark (5 s)"
        };
        let bench_button = self.button(
            "bench",
            bench_label,
            &self.bench_button,
            cx,
            |this, window, cx| this.start_bench(window, cx),
        );

        let left = div()
            .w(px(470.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                Self::section(
                    "1. Text input and IME",
                    "Compose with an IME, open the emoji panel (Win+.), select with the mouse or Shift+arrows, copy and paste.",
                )
                .child(self.text_a.clone())
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(OK))
                        .child(format!("Field A: {ime_state}")),
                )
                .child(self.text_b.clone()),
            )
            .child(
                Self::section(
                    "2. Keyboard",
                    "Tab and Shift+Tab walk the controls in visual order. Enter and Space press the focused button, Escape is reported.",
                )
                .child(targets),
            )
            .child(
                Self::section(
                    "3. Scrolling and frame time",
                    "Wheel, touchpad and keyboard scroll the list. The benchmark replays a fast fling.",
                )
                .child(div().flex().child(bench_button))
                .children(self.bench_result.clone().map(|result| {
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(result)
                })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Events"))
                    .children(self.log.iter().cloned()),
            );

        let right = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Virtualized list: {row_count} real registry rows")),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "Source: {}. Arrows, Page Up/Down, Home/End move the selection.",
                        source.label()
                    )),
            )
            .child(div().flex_1().min_h_0().child(self.list.clone()));

        let header = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                self.button("back", "← Diagnostics", &self.back, cx, |_, _, cx| {
                    cx.emit(GatesEvent::Back)
                }),
            )
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Gates — blocking prerequisites"),
            );

        let probe = |probe: FrameProbe| div().absolute().top_0().left_0().size_0().child(probe);
        focus::tab_navigation(div())
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                this.escapes += 1;
                this.note("Escape reached the page".into(), cx);
            }))
            .relative()
            .size_full()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(probe(FrameProbe::begin(&stats)))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(20.))
                    .child(left)
                    .child(right),
            )
            .child(probe(FrameProbe::end(&stats)))
    }
}

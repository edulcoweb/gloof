//! The row board of the captures: one row in each of its twelve states ("Row anatomy"
//! of the mockup), drawn by the real row view in a 374 px column.
//!
//! `LOOF_SETTINGS_GPUI_SHELL_DEMO=look-rows`, with `LOOF_SETTINGS_GPUI_OFFLINE=1`,
//! `LOOF_SETTINGS_GPUI_OFFSCREEN=1` and `LOOF_SETTINGS_GPUI_CAPTURE=<png>`. Never active without
//! them. The board is a window of its own (the Carve body has no place for it), parked off every
//! screen like the other captures; the capture reads back **its** swap chain, never the screen.
//!
//! The twelve states: Rest, Hover, Focus, During the gesture, Just after the gesture, Written here
//! unsaved, Written here saved, Linked to a step, Detached (Custom), Written by the base, Written
//! by a layer, Dead lever. The model facts (a mark, a meta line, a dead lever) come from the same
//! [`build_row`] the face uses on a document built for the state; the facts that need a library
//! of Themes (the author, a layer) are set on the row, since the model tests them.

use std::cell::RefCell;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FontWeight, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, WindowBounds, WindowHandle, WindowKind, WindowOptions, div,
    prelude::*, px, size,
};
use loof_gpui_kit::tokens::tokens;
use loof_settings_model::engine::Values;
use loof_settings_model::theme_editor::look::{
    DeadReason, LookInput, MetaSource, RowMark, RowMeta, RowModel, build_row,
};

use super::row_view::{RowStage, during_text};
use crate::app::Shell;

/// The opacity row of the Dock, the row most of the states are told with.
const OPACITY: &str = "dock.background.grain.opacity";
/// A colour row the document writes with a value of its own.
const BORDER: &str = "dock.frame.border.color";
/// A row with tiers.
const RADIUS: &str = "dock.frame.radius.top-left";
/// A row that only matters under a condition.
const BLUR: &str = "dock.background.blur-radius";
/// A row of a colour the base Theme writes.
const TINT: &str = "dock.background.color";

/// The width of a board column: the Look face's body, 374 px, and a margin.
const COLUMN: f32 = 390.;
/// The size of the board window, in logical pixels.
pub(crate) const WINDOW: (f32, f32) = (2. * COLUMN + 3. * 13., 900.);

thread_local! {
    /// The board window, when the scenario asked for one: the capture is taken on it, not on the
    /// shell's window.
    static BOARD: RefCell<Option<WindowHandle<LookBoard>>> = const { RefCell::new(None) };
}

/// One state of the row.
struct Entry {
    title: &'static str,
    note: &'static str,
    row: RowModel,
    stage: RowStage,
    /// The status line of the window while the state lasts.
    status: Option<String>,
}

/// The board: the shell it borrows its rows' controls from, and the twelve states.
pub(crate) struct LookBoard {
    shell: Entity<Shell>,
    entries: Vec<Entry>,
}

fn values(entries: &[(&str, &str)]) -> Values {
    entries
        .iter()
        .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
        .collect()
}

/// The row of `id` on a document that writes `draft`, whose last save was `saved`.
fn row_of(shell: &Shell, id: &str, draft: &Values, saved: &Values) -> Option<RowModel> {
    let input = LookInput::new(shell.settings.registry(), draft, saved);
    build_row(&input, id)
}

fn entries(shell: &Shell) -> Vec<Entry> {
    let empty = Values::new();
    let written = values(&[(OPACITY, "0.82")]);
    let mut out = Vec::new();
    let mut add = |title, note, row: Option<RowModel>, stage, status| {
        if let Some(row) = row {
            out.push(Entry {
                title,
                note,
                row,
                stage,
                status,
            });
        }
    };

    let rest = row_of(shell, OPACITY, &empty, &empty);
    add(
        "Rest",
        "Inherited: dashed control, hollow thumb, the source once, as ⛓ and its name.",
        rest.clone(),
        RowStage::Live,
        None,
    );
    add(
        "Hover",
        "The veil behind the row; nothing else moves.",
        rest.clone(),
        RowStage::Hover,
        None,
    );
    add(
        "Focus",
        "Same as hover; the focus ring is on the control.",
        rest.clone(),
        RowStage::Focus,
        None,
    );
    // Only the value and the thumb move: the mark and the meta line are those of the rest.
    let during = rest.clone().map(|mut row| {
        row.value = "0.82".to_owned();
        row.reading.text = "82 %".to_owned();
        row
    });
    let status = during
        .as_ref()
        .map(|row| during_text(&row.label, &row.reading.text));
    add(
        "During the gesture",
        "Only the value and the thumb move. The status line says what happens on release.",
        during,
        RowStage::During,
        status,
    );
    let unsaved = row_of(shell, OPACITY, &written, &empty);
    add(
        "Just after the gesture",
        "One sentence, with its Undo, in place of the source line; gone at the next action.",
        unsaved.clone(),
        RowStage::Just("All Docks · Undo".to_owned()),
        None,
    );
    add(
        "Written here, unsaved",
        "Warn dot only: changed, not saved yet. Custom: a free value where a source exists.",
        unsaved,
        RowStage::Live,
        None,
    );
    add(
        "Written here, saved",
        "Saved: the warn dot becomes the info dot of a change; Custom stays.",
        row_of(shell, OPACITY, &written, &written),
        RowStage::Live,
        None,
    );
    add(
        "Linked to a step",
        "The card is chosen, the value reads Pill, no Custom.",
        row_of(
            shell,
            RADIUS,
            &values(&[(RADIUS, "{shape.radius-pill}")]),
            &empty,
        ),
        RowStage::Live,
        None,
    );
    add(
        "Detached (Custom)",
        "Custom, once, on the source line.",
        row_of(
            shell,
            BORDER,
            &values(&[(BORDER, "#cc3355")]),
            &values(&[(BORDER, "#cc3355")]),
        ),
        RowStage::Live,
        None,
    );
    add(
        "Written by the base",
        "Written by the base Theme: its name, once.",
        row_of(shell, TINT, &empty, &empty).map(|mut row| {
            row.inherited = false;
            row.mark = RowMark::None;
            row.meta = RowMeta {
                source: Some(MetaSource::Document("Daylight".to_owned())),
                custom: false,
            };
            row
        }),
        RowStage::Live,
        None,
    );
    add(
        "Written by a layer",
        "Written by a layer: its icon and its name, once.",
        row_of(shell, TINT, &empty, &empty).map(|mut row| {
            row.inherited = false;
            row.mark = RowMark::None;
            row.meta = RowMeta {
                source: Some(MetaSource::Layer("Frosted dock".to_owned())),
                custom: false,
            };
            row
        }),
        RowStage::Live,
        None,
    );
    add(
        "Dead lever",
        "Only in All settings: its reason under its name.",
        row_of(shell, BLUR, &empty, &empty).map(|mut row| {
            row.dead.get_or_insert(DeadReason::Needs {
                param: "dock.background.material".to_owned(),
                label: "Material".to_owned(),
                values: vec!["Blur".to_owned(), "Glass".to_owned()],
            });
            row
        }),
        RowStage::Live,
        None,
    );
    out
}

/// The scenario of the board.
const SCENARIO: &str = "look-rows";

/// `look-rows`: opens the board. `true` if `name` is this scenario.
///
/// The window opens a moment later, outside the update of the shell that sets the scenario up: a
/// window draws its first frame as it opens, and the board reads the shell.
pub(crate) fn apply(
    shell: &mut Shell,
    name: &str,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> bool {
    if name != SCENARIO {
        return false;
    }
    let entries = entries(shell);
    cx.spawn(async move |this, cx| {
        let Some(host) = this.upgrade() else {
            return;
        };
        let _ = cx.update(|cx| open(host, entries, cx));
    })
    .detach();
    true
}

fn open(host: Entity<Shell>, entries: Vec<Entry>, cx: &mut App) {
    let offscreen = crate::offscreen::requested();
    let bounds = Bounds::centered(None, size(px(WINDOW.0), px(WINDOW.1)), cx);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // Off-screen: created hidden, `offscreen::park` shows it off every screen.
            focus: !offscreen,
            show: !offscreen,
            kind: WindowKind::Normal,
            ..Default::default()
        },
        |_, cx| cx.new(|_| LookBoard::new(host, entries)),
    );
    match opened {
        Ok(handle) => {
            if offscreen {
                crate::offscreen::park(handle, WINDOW, cx);
            }
            BOARD.with(|board| *board.borrow_mut() = Some(handle));
        }
        Err(error) => eprintln!("[loof-settings] the row board did not open: {error}"),
    }
}

/// The capture requested for the board scenario is taken on the board window, not on the shell's:
/// waits for the window, then starts the capture the environment asks for. `true` if the scenario
/// is the board's (the caller then leaves the shell's window alone).
pub(crate) fn capture_if_requested(cx: &mut App) -> bool {
    if std::env::var("LOOF_SETTINGS_GPUI_SHELL_DEMO").as_deref() != Ok(SCENARIO) {
        return false;
    }
    cx.spawn(async move |cx| {
        for _ in 0..100 {
            let handle = BOARD.with(|board| *board.borrow());
            if let Some(handle) = handle {
                let _ = cx.update(|cx| loof_gpui_kit::capture::spawn_if_requested(handle, cx));
                return;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
        }
        eprintln!("[capture] FAILED: the row board never opened");
        std::process::exit(1);
    })
    .detach();
    true
}

impl LookBoard {
    fn new(shell: Entity<Shell>, entries: Vec<Entry>) -> Self {
        Self { shell, entries }
    }
}

impl Render for LookBoard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        crate::presentation::sync_backdrop(window, t.colors.bg);
        let shell = self.shell.clone();
        let mut cells: Vec<AnyElement> = Vec::new();
        for entry in &self.entries {
            let stage = entry.stage.clone();
            let row = entry.row.clone();
            let element = shell.update(cx, |shell, shell_cx| {
                shell.look_row_staged(&row, stage, window, shell_cx)
            });
            let status = entry.status.clone().map(|text| {
                div()
                    .px(px(12.))
                    .py(px(4.))
                    .border_t_1()
                    .border_color(t.colors.border_subtle)
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(text))
            });
            cells.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .w(px(COLUMN))
                    .child(
                        div()
                            .text_size(px(t.typography.label))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_strong)
                            .child(entry.title),
                    )
                    .child(
                        div()
                            .text_size(px(t.typography.small))
                            .text_color(t.colors.text_muted)
                            .child(entry.note),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .mt(px(3.))
                            .px(px(8.))
                            .border_1()
                            .border_color(t.colors.border_subtle)
                            .rounded(px(t.radii.md))
                            .bg(t.colors.surface)
                            .child(element)
                            .children(status),
                    )
                    .into_any_element(),
            );
        }
        div()
            .size_full()
            .p(px(13.))
            .bg(t.colors.bg)
            .text_color(t.colors.text)
            .font_family(t.typography.font.clone())
            .flex()
            .flex_wrap()
            .content_start()
            .gap(px(13.))
            .children(cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The twelve states of the board, with the real registry: none is missing.
    #[test]
    fn the_board_has_its_twelve_states() {
        let mut model = loof_settings_model::SettingsModel::new();
        let demo = crate::offline::demo_snapshot();
        model
            .adopt_snapshot(&loof_settings_model::Snapshot {
                revision: demo.revision,
                config: demo.config,
                registry: demo.registry,
                appearance: demo.appearance,
                effects: demo.effects,
            })
            .expect("the demo snapshot is valid");
        let empty = Values::new();
        let written = values(&[(OPACITY, "0.82")]);
        fn input<'a>(
            model: &'a loof_settings_model::SettingsModel,
            draft: &'a Values,
            saved: &'a Values,
        ) -> LookInput<'a> {
            LookInput::new(model.registry(), draft, saved)
        }
        let rest = build_row(&input(&model, &empty, &empty), OPACITY).expect("a row");
        assert!(rest.inherited && rest.mark == RowMark::None);
        assert_eq!(rest.meta.text(), "⛓ Shared background");
        let unsaved = build_row(&input(&model, &written, &empty), OPACITY).expect("a row");
        assert_eq!(unsaved.mark, RowMark::Unsaved);
        let saved = build_row(&input(&model, &written, &written), OPACITY).expect("a row");
        assert_eq!(saved.mark, RowMark::Changed);
        let pill = build_row(
            &input(&model, &values(&[(RADIUS, "{shape.radius-pill}")]), &empty),
            RADIUS,
        )
        .expect("a row");
        assert_eq!(
            pill.tiers.as_ref().and_then(|set| set.current),
            Some(loof_settings_model::theme_editor::look::Tier::Pill)
        );
        assert_eq!(pill.reading.text, "Pill");
        let blur = build_row(&input(&model, &empty, &empty), BLUR).expect("a row");
        assert!(
            blur.dead.is_some(),
            "the blur radius needs a custom material"
        );
    }
}

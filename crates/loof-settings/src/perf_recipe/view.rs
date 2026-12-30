//! The painting of the performance recipe, after the mockup:
//! the Developer line, the confirmation dialog and
//! the result card. The line is a row of the System page ([`crate::section::Row`]): its help in the
//! window of its name, the state of the last run in its reading column. Every colour is a token of
//! the Theme; the state dot and the badge are the semantic ok/warn, never the brand colour. What
//! the card says is decided in `table`.

use gpui::{
    AnyElement, App, Div, Entity, FontWeight, IntoElement, SharedString, Window, div, prelude::*,
    px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::tokens::{Tokens, alpha_hsla, tokens};
use loof_settings_model::perf_recipe::{Journal, PHASES_V1, PhaseKind};

use super::table::{self, Body, Tone};
use crate::advanced::Pref;
use crate::app::Shell;
use crate::section::Row;

/// The words of the line.
const LABEL: &str = "Performance recipe";
const HELP: &str = "Measures what gloof costs at rest, under the pointer, behind a full screen and across a restart. About 2 minutes, hands off.";

/// The steps the confirmation lists, in the order of recipe v1, with the duration the dialog gives
/// when it is not the phase's own (the restart takes as long as it takes).
const STEPS: [(&str, Option<&str>); 6] = [
    ("Rest, pointer away from the surfaces", None),
    ("Pointer on the Dock", None),
    ("A black full screen", None),
    ("Restart of the shell", Some("\u{2248} 5 s")),
    ("Rest after the restart", None),
    ("Memory of Settings", None),
];

/// The warning of the dialog.
const WARNING: &str = "gloof moves the pointer and restarts the shell. Do not touch the mouse or the keyboard until it ends; Esc stops the recipe.";

/// Widths of the table's columns, in pixels: step, process, then the six figures.
const STEP_WIDTH: f32 = 136.;
const PROCESS_WIDTH: f32 = 60.;
const FIGURE_WIDTHS: [f32; 6] = [72., 82., 96., 82., 44., 48.];

fn tone_color(tone: Tone, t: &Tokens) -> gpui::Hsla {
    match tone {
        Tone::Ok => t.colors.ok,
        Tone::Warn => t.colors.warn,
    }
}

/// A cell of the table: right-aligned, in the monospaced face, the delta small beside it. A figure
/// over its budget takes the warning colour, its delta too.
fn figure(width: f32, text: String, delta: Option<String>, over: bool, t: &Tokens) -> Div {
    let color = if over { t.colors.warn } else { t.colors.text };
    div()
        .w(px(width))
        .flex_none()
        .flex()
        .items_baseline()
        .justify_end()
        .gap(px(4.))
        .font_family(t.typography.mono.clone())
        .text_size(px(t.typography.body))
        .text_color(color)
        .child(SharedString::from(text))
        .when_some(delta, |cell, delta| {
            cell.child(
                div()
                    .text_size(px(t.typography.caption))
                    .text_color(if over {
                        t.colors.warn
                    } else {
                        t.colors.text_muted
                    })
                    .child(SharedString::from(delta)),
            )
        })
}

fn heading(width: f32, text: &'static str, right: bool, t: &Tokens) -> Div {
    div()
        .w(px(width))
        .flex_none()
        .flex()
        .when(right, |cell| cell.justify_end())
        .text_size(px(t.typography.caption))
        .text_color(t.colors.text_muted)
        .child(text)
}

impl Shell {
    /// The Developer line: what the recipe measures, how the last run went, and its buttons.
    pub(crate) fn perf_recipe_row(&self, entity: &Entity<Shell>, t: &Tokens) -> Row {
        let (now, offset) = crate::updates::clock();
        let last_run = self
            .perf
            .last
            .as_ref()
            .map(|last| table::last_run_line(&last.journal, now, offset));
        let running = self.perf.running();
        let mut buttons = div().flex().items_center().gap(px(8.));
        if self.perf.last.is_some() {
            let toggle = entity.clone();
            buttons = buttons.child(
                Button::new(
                    "perf-show-result",
                    if self.perf.result_open {
                        "Hide result"
                    } else {
                        "Show last result"
                    },
                )
                .ghost()
                .small()
                .on_click(move |_, cx| {
                    toggle.update(cx, |shell, cx| shell.toggle_perf_result(cx));
                }),
            );
        }
        let run = entity.clone();
        buttons = buttons.child(
            Button::new("perf-run", if running { "Running\u{2026}" } else { "Run" })
                .disabled(!self.perf_usable())
                .small()
                .on_click(move |_, cx| {
                    run.update(cx, |shell, cx| shell.open_perf_confirm(cx));
                }),
        );
        let row = self
            .sys_row(
                Pref::PerfRecipe.line_id(),
                LABEL,
                buttons.into_any_element(),
            )
            .about(HELP);
        // The last run is a reading: its dot says whether it is within budget, the bubble says it
        // whole when the column cuts it.
        match last_run {
            Some((tone, text)) => row.reading_state(tone_color(tone, t), text.clone(), text),
            None => row,
        }
    }

    /// The result card under the line, when it is open and there is a run to show.
    pub(crate) fn perf_result(&self, entity: &Entity<Shell>, t: &Tokens) -> Option<AnyElement> {
        let last = self.perf.last.as_ref().filter(|_| self.perf.result_open)?;
        Some(self.perf_result_card(&last.journal, last.previous.as_ref(), entity, t))
    }

    /// The result card: head, table, busiest threads, actions.
    fn perf_result_card(
        &self,
        journal: &Journal,
        previous: Option<&Journal>,
        entity: &Entity<Shell>,
        t: &Tokens,
    ) -> AnyElement {
        let c = &t.colors;
        let (now, offset) = crate::updates::clock();
        let head = table::header(journal, previous, now, offset);
        let (tone, badge) = table::badge(journal);
        let rows = table::rows(journal, previous);

        let mut grid = div().flex().flex_col().min_w_0().child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(6.))
                .border_b_1()
                .border_color(c.border_subtle)
                .child(heading(STEP_WIDTH, "Step", false, t))
                .child(heading(PROCESS_WIDTH, "Process", false, t))
                .children(
                    table::COLUMNS
                        .iter()
                        .zip(FIGURE_WIDTHS)
                        .map(|(name, width)| heading(width, name, true, t)),
                ),
        );
        for row in rows {
            let starts_group = row.step.is_some();
            let step = row.step.map(|title| {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(t.typography.label))
                            .text_color(c.text_strong)
                            .child(SharedString::from(title)),
                    )
                    .when_some(row.note, |column, note| {
                        column.child(
                            div()
                                .text_size(px(t.typography.caption))
                                .text_color(c.warn)
                                .child(note),
                        )
                    })
            });
            let process = div()
                .w(px(PROCESS_WIDTH))
                .flex_none()
                .text_size(px(t.typography.label))
                .text_color(c.text_muted)
                .child(SharedString::from(row.process));
            let body = match row.body {
                Body::Figures(cells) => div().flex().items_baseline().gap(px(8.)).children(
                    cells
                        .into_iter()
                        .zip(FIGURE_WIDTHS)
                        .map(|(cell, width)| figure(width, cell.text, cell.delta, cell.over, t)),
                ),
                Body::Statement { text, over } => div()
                    .flex_1()
                    .font_family(t.typography.mono.clone())
                    .text_size(px(t.typography.body))
                    .text_color(if over { c.warn } else { c.text })
                    .child(SharedString::from(text)),
            };
            grid = grid.child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .py(px(5.))
                    .when(starts_group, |row| row.pt(px(9.)))
                    .border_b_1()
                    .border_color(c.border_subtle)
                    .child(div().w(px(STEP_WIDTH)).flex_none().children(step))
                    .child(process)
                    .child(body),
            );
        }

        let task_manager = table::task_manager_at_rest(journal).map(|items| {
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(12.))
                .gap_y(px(2.))
                .text_size(px(t.typography.body))
                .text_color(c.text_muted)
                .child("Task Manager at rest")
                .children(items.into_iter().map(|item| {
                    div()
                        .font_family(t.typography.mono.clone())
                        .text_color(c.text)
                        .child(SharedString::from(item))
                }))
        });

        let threads = table::busiest_at_rest(journal);
        let busiest = (!threads.is_empty()).then(|| {
            let mut line = div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(12.))
                .gap_y(px(2.))
                .text_size(px(t.typography.body))
                .text_color(c.text_muted)
                .child("Most wake-ups at rest");
            for (process, names) in threads {
                line = line.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap(px(6.))
                        .child(SharedString::from(format!("{process}:")))
                        .children(names.into_iter().map(|name| {
                            div()
                                .font_family(t.typography.mono.clone())
                                .text_color(c.text)
                                .child(SharedString::from(name))
                        })),
                );
            }
            line
        });

        let (copy, open, again) = (entity.clone(), entity.clone(), entity.clone());
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(
                Button::new("perf-copy-summary", "Copy summary")
                    .primary()
                    .on_click(move |_, cx| {
                        copy.update(cx, |shell, cx| shell.copy_perf_summary(cx));
                    }),
            )
            .child(
                Button::new("perf-open-report", "Open report").on_click(move |_, cx| {
                    open.update(cx, |shell, cx| shell.open_perf_report(cx));
                }),
            )
            .child(
                Button::new("perf-run-again", "Run again")
                    .ghost()
                    .disabled(!self.perf_usable())
                    .on_click(move |_, cx| {
                        again.update(cx, |shell, cx| shell.open_perf_confirm(cx));
                    }),
            );

        div()
            .id("perf-result")
            .mt(px(12.))
            .mb(px(4.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(t.radii.md))
            .border_1()
            .border_color(c.border_subtle)
            .bg(c.raised)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(16.))
                    .gap_y(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(240.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_size(px(t.typography.label))
                                    .text_color(c.text_strong)
                                    .child(SharedString::from(head.title)),
                            )
                            .child(
                                div()
                                    .text_size(px(t.typography.caption))
                                    .text_color(c.text_muted)
                                    .child(SharedString::from(head.subtitle)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(8.))
                            .h(px(22.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(tone_color(tone, t))
                            .text_size(px(t.typography.body))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.bg)
                            .child(SharedString::from(badge)),
                    ),
            )
            .child(div().id("perf-table").overflow_x_scroll().child(grid))
            .children(task_manager)
            .children(busiest)
            .child(actions)
            .into_any_element()
    }

    /// The confirmation: what is about to happen, and that nothing must be touched meanwhile.
    pub(crate) fn perf_confirm_dialog(&self, cx: &mut gpui::Context<Self>) -> Option<AnyElement> {
        if !self.perf.confirm {
            return None;
        }
        let t = tokens(cx);
        let entity = cx.entity();
        let cancel = entity.clone();
        let steps = STEPS.iter().zip(PHASES_V1.iter()).enumerate().map(
            |(index, ((label, fixed), phase))| {
                let duration =
                    fixed.map_or_else(|| format!("{} s", phase.duration.as_secs()), str::to_owned);
                debug_assert!(phase.kind != PhaseKind::Restart || fixed.is_some());
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .text_size(px(t.typography.base))
                    .text_color(t.colors.text)
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(format!("{}.", index + 1))),
                    )
                    .child(SharedString::from(*label))
                    .child(
                        div()
                            .font_family(t.typography.mono.clone())
                            .text_size(px(t.typography.body))
                            .text_color(t.colors.text_muted)
                            .child(SharedString::from(duration)),
                    )
            },
        );
        let warning = div()
            .px(px(10.))
            .py(px(6.))
            .border_l_2()
            .border_color(t.colors.warn)
            .bg(alpha_hsla(t.colors.warn, 0.08))
            .rounded_r(px(t.radii.sm))
            .text_size(px(t.typography.label))
            .text_color(t.colors.text)
            .child(WARNING);
        let dialog = Dialog::new("perf-dialog")
            .width(520.)
            .title("Run the performance recipe?")
            .description(
                "gloof runs six steps on its own, then brings this window back with the result.",
            )
            .on_dismiss({
                let entity = entity.clone();
                move |window: &mut Window, cx: &mut App| {
                    entity.update(cx, |shell, cx| shell.close_perf_confirm(window, cx));
                }
            })
            .child(div().flex().flex_col().gap(px(4.)).children(steps))
            .child(warning)
            .action(
                Button::new("perf-dialog-cancel", "Cancel")
                    .ghost()
                    .on_click(move |window, cx| {
                        cancel.update(cx, |shell, cx| shell.close_perf_confirm(window, cx));
                    }),
            )
            .action(
                Button::new("perf-dialog-run", "Run")
                    .primary()
                    .on_click(move |window, cx| {
                        entity.update(cx, |shell, cx| shell.start_perf_recipe(window, cx));
                    }),
            );
        Some(dialog.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_lists_one_step_per_phase_of_the_recipe() {
        assert_eq!(STEPS.len(), PHASES_V1.len());
        // Only the restart has a duration of its own: it lasts as long as the shell takes.
        for ((_, fixed), phase) in STEPS.iter().zip(PHASES_V1.iter()) {
            assert_eq!(fixed.is_some(), phase.kind == PhaseKind::Restart);
        }
        assert!(WARNING.contains("Esc stops the recipe"));
    }

    #[test]
    fn the_line_keeps_its_sentence_for_its_help() {
        assert!(HELP.contains("2 minutes"));
    }
}

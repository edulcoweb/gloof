//! The Launcher in Carve: an object with options and no Theme node, so it has no `Look`.
//!
//! The rows are the `launcher.*` parameters of the registry, in the order of the Launcher page of
//! Settings: Enabled, Shortcut (it listens for a key combination, a refused one never reaches the
//! draft), Presentation, Width, Fullscreen apps; then what is not a setting: Status, read from the
//! running core, and History, an action applied at once. Every setting is live. The controls
//! are the page's own (`launcher`), here in the compact row; while the Launcher is off its
//! dependents stay visible but inactive, as the registry's `when` says.

use gpui::{AnyElement, Context, IntoElement, SharedString, Window, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::object_page::Section;
use serde_json::Value;

use super::rows::{Row, section, section_title};
use crate::app::Shell;
use crate::carve::arrival::arrived_row;
use crate::launcher::{Tone, segments_control, width_control};

const ENABLED: &str = "launcher.enabled";
const SHORTCUT: &str = "launcher.shortcut";
const PRESENTATION: &str = "launcher.presentation";
const WIDTH: &str = "launcher.width";
const FULLSCREEN: &str = "launcher.fullscreen";

/// The rows of the Launcher, in order.
const PARAMS: [&str; 5] = [ENABLED, SHORTCUT, PRESENTATION, WIDTH, FULLSCREEN];

/// The text of a configuration value, as the parameters read it.
fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Shell {
    /// The saved value of a `launcher.*` parameter, in text; `None` when the key is not saved.
    pub(crate) fn launcher_saved(&self, id: &str) -> Option<String> {
        let mut value = self.settings.config().baseline();
        for part in id.split('.') {
            value = value.get(part)?;
        }
        Some(value_text(value))
    }

    /// The page of the Launcher (owner's review of 26 Nov): its behaviour, then its `Appearance`
    /// (`appearance`, drawn by the editor of the Theme), as the page of a Bar or a Dock.
    pub(crate) fn opt_launcher_page(
        &mut self,
        t: &Tokens,
        appearance: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.page_arrival_observe(window, cx);
        // The Theme page leads to this section: its title signals it.
        let arrived = self.page_arrival_of_section(&Section::Appearance);
        let title = arrived_row(
            section_title(t, Section::Appearance.title()).id("opt-launcher-appearance-title"),
            arrived,
            t,
        );
        div()
            .id("carve-launcher-page")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(t.spacing.md))
            // The signal of a link goes when the pointer leaves it, or presses elsewhere.
            .on_mouse_move(cx.listener(|shell, event: &gpui::MouseMoveEvent, _, cx| {
                shell.page_arrival_pointer(event.position, cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|shell, event: &gpui::MouseDownEvent, _, cx| {
                    shell.page_arrival_press(event.position, cx);
                }),
            )
            .child(self.opt_launcher(t, cx))
            .children(section(
                t,
                "opt-launcher-appearance",
                None,
                vec![title, appearance],
            ))
            .into_any_element()
    }

    /// The behaviour of the Launcher.
    pub(super) fn opt_launcher(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        self.refresh_launcher_status(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        for id in PARAMS {
            rows.extend(self.launcher_row(t, id, cx));
            // Under the shortcut, how to open it and a way to see it now.
            if id == SHORTCUT {
                rows.extend(self.launcher_try_row(t, cx));
            }
        }
        // The switch already says whether the Launcher is on: `Status` only speaks when the
        // running gloof reports a problem with it (owner's review of 26 Nov).
        if matches!(self.launcher_status_line().0, Tone::Problem) {
            rows.push(self.launcher_status(t));
        }
        rows.push(self.launcher_history(t, cx));
        div()
            .id("carve-options")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .children(section(t, "opt-launcher", None, rows))
            .into_any_element()
    }

    /// The row of one `launcher.*` parameter, with the control that suits it.
    fn launcher_row(
        &mut self,
        t: &Tokens,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let entity = cx.entity();
        let param = self.settings.registry().param(id)?.clone();
        let state = self.settings.config_param_state(id).ok()?;
        let active = self.launcher_applies(id);
        // What the Launcher needs to be on for is not on the page while it is off.
        if !active && id != ENABLED {
            return None;
        }
        let (control, inline) = match id {
            ENABLED => {
                let on = state.value == "true";
                let entity = entity.clone();
                (
                    Switch::new("opt-launcher-enabled", on)
                        .compact()
                        .on_toggle(move |on, _, cx| {
                            entity.update(cx, |shell, cx| shell.turn_launcher(on, cx));
                        })
                        .into_any_element(),
                    true,
                )
            }
            SHORTCUT => (
                self.shortcut_control(&param, &state.value, active, &entity, t),
                false,
            ),
            WIDTH => (
                width_control(&param, &state.value, active, &entity, t),
                false,
            ),
            _ => (
                segments_control(&param, &state.value, active, &entity),
                false,
            ),
        };
        let mut row = Row::new(
            format!("opt-launcher-row-{id}"),
            param.label.clone(),
            control,
        )
        .inline(inline);
        // A switch keeps its width, the field of a shortcut needs the row's; the others take the
        // column of the row.
        if !matches!(id, ENABLED | SHORTCUT) {
            row = row.in_column().growing(id == WIDTH);
        }
        // The name is the target of the row's window: its description, its change and its
        // way back are there.
        row.name = Some(self.launcher_row_target(t, id, param.label.clone(), cx));
        row.muted = !active;
        if id == SHORTCUT {
            row.error = self.launcher_problem().map(SharedString::from);
        }
        // The settings of the Launcher hang under its switch, as its children.
        Some(if id == ENABLED {
            row.render(t)
        } else {
            div()
                .pl(px(super::page::CHILD_INDENT))
                .child(row.render(t))
                .into_any_element()
        })
    }

    /// `Press Ctrl+Alt+Space to open it` with `Try it`, once the Launcher is on with a shortcut.
    /// `Try it` is disabled, with its reason in a tooltip, when the running gloof cannot open the
    /// draft's Launcher now.
    fn launcher_try_row(&self, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (sentence, blocked) = self.launcher_try_line()?;
        let entity = cx.entity();
        let mut button = Button::new("opt-launcher-try", "Try it")
            .small()
            .disabled(blocked.is_some())
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.try_launcher(cx));
            });
        if let Some(why) = blocked {
            button = button.tooltip(why);
        }
        let row =
            Row::new("opt-launcher-try-row", sentence, button.into_any_element()).inline(true);
        Some(row.render(t))
    }

    /// Status: what the running gloof says of the Launcher. Read-only.
    fn launcher_status(&self, t: &Tokens) -> AnyElement {
        let c = &t.colors;
        let (tone, text, note) = self.launcher_status_line();
        let dot = match tone {
            Tone::Ready => c.ok,
            Tone::Idle => c.text_faint,
            Tone::Problem => c.danger,
        };
        let value = div()
            .id("opt-launcher-status-value")
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(t.typography.small))
            .text_color(c.text_strong)
            .child(div().flex_none().size(px(8.)).rounded_full().bg(dot))
            .child(div().min_w_0().child(SharedString::from(text)))
            .into_any_element();
        let mut row = Row::new("opt-launcher-status", "Status", value);
        row.hint = Some(SharedString::from(
            note.unwrap_or("What the running gloof reports about the Launcher."),
        ));
        row.render(t)
    }

    /// History: forget the launches and the favorites, at once and without Save.
    fn launcher_history(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let (label, usable, done) = self.launcher_history_button();
        let mut button = Button::new("opt-launcher-clear-history", label)
            .small()
            .disabled(!usable)
            .on_click(move |_, cx| {
                entity.update(cx, |shell, cx| shell.clear_launcher_history(cx));
            });
        if done {
            button = button.icon(Icon::Check);
        }
        let mut row =
            Row::new("opt-launcher-history", "History", button.into_any_element()).inline(true);
        row.name = Some(self.plain_row_target(
            t,
            SharedString::from("rw-launcher-history"),
            "History",
            "Launcher › Options",
            "Forget the applications and commands launched from the Launcher, and its favorites. \
             Applies at once, without Save.",
            cx,
        ));
        row.render(t)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_saved_value_reads_as_the_parameters_do() {
        assert_eq!(value_text(&json!("Ctrl+Alt+Space")), "Ctrl+Alt+Space");
        assert_eq!(value_text(&json!(640)), "640");
        assert_eq!(value_text(&json!(true)), "true");
    }

    #[test]
    fn the_rows_are_the_launcher_page_s_in_its_order() {
        assert_eq!(
            PARAMS,
            [
                "launcher.enabled",
                "launcher.shortcut",
                "launcher.presentation",
                "launcher.width",
                "launcher.fullscreen"
            ]
        );
    }
}

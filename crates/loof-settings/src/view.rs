//! Diagnostics page: discreet development access (Diagnostics entry of the Ctrl K palette, or
//! `LOOF_SETTINGS_GPUI_PAGE=diagnostics`). It shows the state of the connection to the core, the
//! versions, the number of settings in the received registry and the configuration revision, and
//! leads to the other development pages (Gates, widgets by `kind`).

use gpui::{Context, FontWeight, IntoElement, SharedString, div, prelude::*, px, rgb};

use crate::app::{After, DevPage, Shell};
use crate::model::{Link, Restart};

// Provisional palette of the diagnostics page (development page, outside the Settings path).
const BACKGROUND: u32 = 0x14161b;
const TEXT: u32 = 0xe8eaed;
const MUTED: u32 = 0x8b919c;
const CARD: u32 = 0x1d2027;
const OK: u32 = 0x4ec27a;
const WARN: u32 = 0xe5b04b;
const FAIL: u32 = 0xe5645c;
const ACCENT: u32 = 0x3b82f6;

fn row(label: &'static str, value: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex()
        .gap(px(16.))
        .child(
            div()
                .w(px(180.))
                .flex_none()
                .text_color(rgb(MUTED))
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value.into()))
}

fn button(id: &'static str, label: &'static str, primary: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_3()
        .py(px(6.))
        .rounded(px(6.))
        .bg(rgb(if primary { ACCENT } else { CARD }))
        .text_color(rgb(if primary { 0xffffff } else { TEXT }))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .child(label)
}

pub fn diagnostics(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let model = &shell.conn;
    let status_color = match (&model.link, &model.restart) {
        (_, Restart::Waiting) => WARN,
        (Link::Connected, _) => OK,
        (Link::Connecting, _) => WARN,
        (Link::Disconnected(_), _) => FAIL,
    };
    let or_dash = |value: Option<String>| value.unwrap_or_else(|| "—".to_owned());
    let core_version = match model.core_version.as_deref() {
        Some("") => Some("(unspecified)".to_owned()),
        other => other.map(str::to_owned),
    };
    let restart_button = {
        let enabled = model.can_restart();
        let button = button("restart-core", "Restart the core", enabled);
        if enabled {
            button.on_click(cx.listener(|shell, _, _, cx| shell.restart_core(After::Nothing, cx)))
        } else {
            button.bg(rgb(CARD)).text_color(rgb(MUTED))
        }
    };
    let gates_button = button("open-gates", "Gates", false)
        .border_1()
        .border_color(rgb(MUTED))
        .on_click(cx.listener(|shell, _, window, cx| {
            shell.show_dev(Some(DevPage::Gates), window, cx);
        }));
    let kinds_button = button("open-kinds", "Widgets by kind", false)
        .border_1()
        .border_color(rgb(MUTED))
        .on_click(cx.listener(|shell, _, window, cx| {
            shell.show_dev(Some(DevPage::Kinds), window, cx);
        }));
    let settings_button = button("back-to-settings", "Back to Settings", false)
        .border_1()
        .border_color(rgb(MUTED))
        .on_click(cx.listener(|shell, _, window, cx| shell.leave_dev(window, cx)));
    let failure = match &model.restart {
        Restart::Failed(reason) => Some(
            div()
                .text_color(rgb(FAIL))
                .child(format!("Restart failed — {reason}")),
        ),
        _ => None,
    };
    div()
        .size_full()
        .bg(rgb(BACKGROUND))
        .text_color(rgb(TEXT))
        .text_size(px(14.))
        .p(px(32.))
        .flex()
        .flex_col()
        .gap(px(20.))
        .child(
            div()
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Settings — GPUI diagnostics"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(20.))
                .rounded(px(10.))
                .bg(rgb(CARD))
                .child(
                    div()
                        .flex()
                        .gap(px(16.))
                        .child(
                            div()
                                .w(px(180.))
                                .flex_none()
                                .text_color(rgb(MUTED))
                                .child("Connection"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().size(px(10.)).rounded_full().bg(rgb(status_color)))
                                .child(model.connection_label()),
                        ),
                )
                .child(row("Core version", or_dash(core_version)))
                .child(row(
                    "Core process",
                    or_dash(model.core_pid.map(|pid| pid.to_string())),
                ))
                .child(row("Settings version", env!("CARGO_PKG_VERSION")))
                .child(row(
                    "Registry parameters",
                    or_dash(model.params.as_ref().map(|params| params.summary())),
                ))
                .child(row("Config revision", or_dash(model.revision.clone())))
                .child(row("RPC round trip", model.rpc.label()))
                .child(row(
                    "Pending changes",
                    shell.settings.pending_changes().len().to_string(),
                ))
                .child(row(
                    "Preview sessions",
                    format!(
                        "{} — last call: {}",
                        if shell.previews.is_active() {
                            "active"
                        } else {
                            "none"
                        },
                        shell.preview_status.as_deref().unwrap_or("none yet")
                    ),
                )),
        )
        .child(
            div()
                .flex()
                .gap(px(12.))
                .child(settings_button)
                .child(restart_button)
                .child(kinds_button)
                .child(gates_button),
        )
        .children(failure)
}

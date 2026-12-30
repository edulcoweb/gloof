//! Inspection card of a systray icon (`tray_info` view of the PopupHost), opened by
//! Alt + right click: application, tooltip, then the details returned by `systray.info`.

use std::sync::mpsc::{Sender, TryRecvError};
use std::time::{Duration, Instant};

use gpui::{App, Context, FontWeight, SharedString, Timer, Window, div, prelude::*, px, size};
use serde_json::Value;

use crate::core_link::{Command, Reply};
use crate::popup::{Align, Anchor};
use crate::popup_theme::Kind;

const WIDTH: f32 = 460.;
const PADDING: f32 = 20.;
const TITLE: f32 = 36.;
const FIELD: f32 = 44.;
/// Wait of at most the core's answer.
const WAIT: Duration = Duration::from_secs(2);

/// Inspected icon, as the Bar knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub id: String,
    pub app: String,
    pub tooltip: String,
}

/// Text of a field of the answer: string, number, or `?` for lack of a value.
fn text(info: &Value, key: &str) -> String {
    match info.get(key) {
        Some(Value::String(value)) if !value.is_empty() => value.clone(),
        Some(Value::Number(value)) => value.to_string(),
        _ => "?".into(),
    }
}

fn or_dash(value: &str) -> String {
    if value.is_empty() {
        "—".into()
    } else {
        value.to_owned()
    }
}

/// Displayed fields, in the order of `trayInfoView`.
pub fn fields(icon: &Icon, info: &Value) -> Vec<(&'static str, String)> {
    let exe = text(info, "exe");
    vec![
        ("Application", or_dash(&icon.app)),
        ("Tooltip", or_dash(&icon.tooltip)),
        ("Executable", if exe == "?" { "—".into() } else { exe }),
        (
            "HWND / UID",
            format!("{} / {}", text(info, "hwnd"), text(info, "uid")),
        ),
        (
            "Callback / version",
            format!("{} / {}", text(info, "callback"), text(info, "version")),
        ),
        ("Identifier", icon.id.clone()),
    ]
}

/// Where the inspected icon sits, which decides what the card does to the open popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// On the surface: the card replaces whatever popup is open.
    Surface,
    /// In the Flyout: the card stacks over it, and the Flyout stays open underneath, like for the
    /// application menu of a right click.
    Flyout,
}

impl Origin {
    /// Does the card open as the child of the open popup?
    pub fn stacks(self) -> bool {
        self == Origin::Flyout
    }
}

/// Opens the card in a Flyout aligned on the end of the icon, at 6 px, and requests its details.
pub fn open(cx: &mut App, anchor: Anchor, icon: Icon, commands: Sender<Command>, origin: Origin) {
    let height = 2. * PADDING + TITLE + 6. * FIELD;
    let bounds = anchor.place(
        Align::End,
        size(px(WIDTH), px(height)),
        6.,
        crate::popup_theme::current().flyout_screen_margin,
    );
    let (command, reply) = Command::request(
        loof_ipc::systray::method::INFO,
        serde_json::json!({ "id": icon.id }),
    );
    let _ = commands.send(command);
    let owner = format!("tray-info-{}", icon.id);
    let trigger = Some(anchor.trigger());
    let build = move |_, cx: &mut Context<View>| {
        cx.spawn(async move |view, cx| {
            let deadline = Instant::now() + WAIT;
            let outcome: Reply = loop {
                match reply.try_recv() {
                    Ok(outcome) => break outcome,
                    Err(TryRecvError::Empty) if Instant::now() < deadline => {
                        Timer::after(Duration::from_millis(16)).await;
                    }
                    Err(_) => break Err("the core did not answer".into()),
                }
            };
            let _ = view.update(cx, |view: &mut View, cx| {
                view.info = Some(outcome);
                cx.notify();
            });
        })
        .detach();
        View { icon, info: None }
    };
    if origin.stacks() {
        crate::popup::open_child(cx, owner, Kind::Flyout, bounds, trigger, build);
    } else {
        crate::popup::open_popup(cx, owner, Kind::Flyout, bounds, trigger, build);
    }
}

struct View {
    icon: Icon,
    info: Option<Reply>,
}

impl Render for View {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::popup_theme::current();
        let color = crate::dock_theme::color;
        let shell = crate::popup::frame(Kind::Flyout).p(px(PADDING)).child(
            div()
                .h(px(TITLE))
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Notification icon"),
        );
        let pending = Value::Null;
        let (info, error) = match &self.info {
            Some(Ok(info)) => (info, None),
            Some(Err(error)) => (&pending, Some(error.clone())),
            None => (&pending, None),
        };
        let loading = self.info.is_none();
        let rows = fields(&self.icon, info).into_iter().map(|(label, value)| {
            div()
                .h(px(FIELD))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(color(theme.muted))
                        .child(label),
                )
                .child(div().truncate().child(SharedString::from(
                    if loading && value.contains('?') {
                        "…".to_owned()
                    } else {
                        value
                    },
                )))
        });
        shell.children(rows).children(error.map(|error| {
            div()
                .text_color(color(theme.danger))
                .child(SharedString::from(error))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fields_follow_the_former_settings_order_and_fill_gaps() {
        let icon = Icon {
            id: "tray-1".into(),
            app: "".into(),
            tooltip: "Discord".into(),
        };
        let info = json!({ "hwnd": 1234, "uid": 7, "exe": "C:\\discord.exe", "version": 4 });
        assert_eq!(
            fields(&icon, &info),
            [
                ("Application", "—".to_owned()),
                ("Tooltip", "Discord".to_owned()),
                ("Executable", "C:\\discord.exe".to_owned()),
                ("HWND / UID", "1234 / 7".to_owned()),
                ("Callback / version", "? / 4".to_owned()),
                ("Identifier", "tray-1".to_owned()),
            ]
        );
        assert_eq!(fields(&icon, &Value::Null)[2].1, "—");
    }

    /// The card of a Flyout icon stacks over the Flyout, which stays open; the card of a
    /// surface icon replaces the open popup.
    #[test]
    fn only_the_card_of_a_flyout_icon_stacks_over_the_open_popup() {
        assert!(Origin::Flyout.stacks());
        assert!(!Origin::Surface.stacks());
    }
}

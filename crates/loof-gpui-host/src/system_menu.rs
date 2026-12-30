//! System menu of the Bars and Docks (`system_menu` view of the PopupHost): session actions with
//! icon and description, confirmation of destructive actions, in the surface chosen by
//! `popup_surface` — Flyout against the button, anchored Panel, or full-screen Overlay in tiles.

use std::sync::mpsc::Sender;

use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, KeyDownEvent, MouseMoveEvent, Pixels,
    SharedString, Window, div, img, prelude::*, px, size,
};
use serde_json::Value;

use crate::bar_theme::{ButtonIcons, IconInks};
use crate::core_link::Command;
use crate::popup::nav::{Key, Look, Nav, Press};
use crate::popup::{Align, Anchor};
use crate::popup_theme::Kind;

/// Known actions, in default order: identifier, label, description, core method, destructive action
/// (`SYSTEM_ACTIONS` of `popup.html`). The built-in texts only: the labels and descriptions of the
/// configuration are no longer read, they come back with the translations. The pictogram of each action
/// is `loof_style::artwork::action_pictogram`.
const ACTIONS: [(&str, &str, &str, &str, bool); 5] = [
    (
        "lock",
        "Lock",
        "Lock this Windows session",
        "system.lock",
        false,
    ),
    (
        "sleep",
        "Sleep",
        "Put this computer to sleep",
        "system.sleep",
        false,
    ),
    (
        "sign_out",
        "Sign out",
        "End this Windows session",
        "system.sign_out",
        true,
    ),
    (
        "restart",
        "Restart",
        "Restart Windows",
        "system.restart",
        true,
    ),
    (
        "shutdown",
        "Shut down",
        "Turn off this computer",
        "system.shutdown",
        true,
    ),
];

/// The pictogram (an SVG body on a 24 grid) of the session action `id`, as this menu draws it under
/// the gloof pack: the Launcher shows the same ones for the commands that do the same.
pub fn pictogram(id: &str) -> Option<&'static str> {
    loof_style::artwork::action_pictogram(id)
}

/// Actions confirmed by default.
const CONFIRMED: [&str; 3] = ["sign_out", "restart", "shutdown"];

/// Options of the `system_menu` module.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub actions: Vec<String>,
    pub confirm: Vec<String>,
    pub icons: bool,
    pub surface: Kind,
    pub align: Align,
    /// Overlay bounded to the work area (`bounds = "work_area"`) rather than to the screen.
    pub work_area: bool,
    /// Screen of the Overlay (`monitor`): `None` for the button's.
    pub monitor: Option<crate::native::MonitorTarget>,
}

impl Options {
    pub fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        let list = |key: &str, default: &[&str]| -> Vec<String> {
            options
                .get(key)
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_else(|| default.iter().map(|id| (*id).to_owned()).collect())
        };
        Self {
            actions: list("actions", &ACTIONS.map(|action| action.0)),
            confirm: list("confirm", &CONFIRMED),
            icons: options.get("icons").and_then(Value::as_bool) != Some(false),
            surface: Kind::parse(text("popup_surface").or(text("mode")), Kind::Flyout),
            // Product default: centered on the trigger.
            align: match text("alignment") {
                Some(value @ ("start" | "end")) => Align::parse(Some(value)),
                _ => Align::Center,
            },
            work_area: text("bounds") == Some("work_area"),
            monitor: match text("monitor") {
                Some("cursor") => Some(crate::native::MonitorTarget::Cursor),
                Some("primary") => Some(crate::native::MonitorTarget::Primary),
                Some(device) if !device.is_empty() && device != "anchor" => {
                    Some(crate::native::MonitorTarget::Device(device.to_owned()))
                }
                _ => None,
            },
        }
    }

    /// Actions to display, in the order of the configuration: unknown ones ignored.
    pub fn resolved(&self) -> Vec<Action> {
        self.actions
            .iter()
            .filter_map(|id| ACTIONS.iter().find(|action| action.0 == id))
            .map(|&(id, label, description, method, danger)| Action {
                id,
                label: label.to_owned(),
                description: description.to_owned(),
                method,
                danger,
                confirm: self.confirm.iter().any(|confirm| confirm == id),
            })
            .collect()
    }
}

/// A session action as the menu displays it.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub id: &'static str,
    pub label: String,
    pub description: String,
    pub method: &'static str,
    pub danger: bool,
    pub confirm: bool,
}

/// Measurements of the Flyout and Panel views (`.popup-shell`, `.system-menu-action`).
const PADDING: f32 = 20.;
/// Title (32) and its margin (12); action row at a fixed height, so that the Flyout is computed
/// exactly: 36 pill and two lines of text in 12 of inner margin.
const TITLE: f32 = 44.;
const TITLE_TEXT: f32 = 32.;
const ROW: f32 = 64.;
const GAP: f32 = 8.;
const CONFIRM: f32 = 180.;
const FLYOUT_WIDTH: f32 = 340.;
/// Overlay tile (`minmax(150px, 176px)`, `min-height: 150px`).
const TILE: f32 = 164.;

/// Height of the Flyout: title, actions, or the room of the confirmation.
pub fn flyout_height(count: usize) -> f32 {
    let rows = count.max(1) as f32 * ROW + count.saturating_sub(1) as f32 * GAP;
    2. * PADDING + (TITLE + rows).max(CONFIRM)
}

/// Bounds of the menu in its surface.
pub fn bounds(options: &Options, count: usize, anchor: &Anchor) -> Bounds<Pixels> {
    let theme = crate::popup_theme::current();
    match options.surface {
        Kind::Flyout => anchor.place(
            options.align,
            size(
                px(FLYOUT_WIDTH.min(theme.flyout_max_width)),
                px(flyout_height(count)),
            ),
            theme.flyout_anchor_gap,
            theme.flyout_screen_margin,
        ),
        Kind::Panel => anchor.place(
            options.align,
            size(px(theme.panel_width), px(theme.panel_height)),
            theme.panel_anchor_gap,
            theme.panel_screen_margin,
        ),
        Kind::Overlay => {
            let (screen, work) = options
                .monitor
                .as_ref()
                .and_then(crate::native::monitor_area)
                .unwrap_or((anchor.screen, anchor.work));
            if options.work_area { work } else { screen }
        }
    }
}

/// Opens the system menu against `anchor`, replacing the open popup. `icons` are the ones the Theme
/// gives the menu: its pack and the free icon of each action.
pub fn open(
    cx: &mut App,
    owner: String,
    options: &Options,
    icons: ButtonIcons,
    inks: IconInks,
    anchor: Anchor,
    commands: Sender<Command>,
) {
    let actions = options.resolved();
    let bounds = bounds(options, actions.len(), &anchor);
    let (kind, show_icons) = (options.surface, options.icons);
    let trigger = Some(anchor.trigger());
    crate::popup::open_popup(cx, owner, kind, bounds, trigger, move |id, cx| View {
        id,
        kind,
        icons: show_icons,
        buttons: icons,
        inks,
        actions,
        selected: None,
        commands,
        focus: cx.focus_handle(),
        claimed: false,
        nav: Nav::default(),
    });
}

/// Buttons of the confirmation, in the order they are drawn and tabbed.
const CANCEL: usize = 0;
const ACCEPT: usize = 1;

struct View {
    id: u64,
    kind: Kind,
    /// The `icons` option: whether the actions draw an icon at all.
    icons: bool,
    /// The icons the Theme gives the menu: its pack and each action's own icon.
    buttons: ButtonIcons,
    /// The button's `Icon color`, which the icons of the actions wear too (owner's acceptance of
    /// 16 Dec).
    inks: IconInks,
    actions: Vec<Action>,
    /// Action awaiting confirmation.
    selected: Option<usize>,
    commands: Sender<Command>,
    focus: FocusHandle,
    /// The view took the window's focus (once, at its first frame).
    claimed: bool,
    /// Keyboard focus: an action, or a button of the confirmation.
    nav: Nav,
}

impl View {
    fn run(&self, action: &Action) {
        let _ = self
            .commands
            .send(Command::notify(action.method, serde_json::json!({})));
        crate::popup::close_later(self.id);
    }

    /// The action `index` is chosen, by click or key. A confirmed action asks first; asked by the
    /// keyboard, the focus starts on Cancel (the safe answer).
    fn choose(&mut self, index: usize, keyboard: bool, cx: &mut Context<Self>) {
        let Some(action) = self.actions.get(index).cloned() else {
            return;
        };
        if action.confirm {
            self.selected = Some(index);
            self.nav = if keyboard {
                Nav::on(CANCEL)
            } else {
                Nav::default()
            };
            cx.notify();
        } else {
            self.run(&action);
        }
    }

    /// The confirmation is answered: Cancel goes back to the actions, with the focus on the one
    /// asked if the keyboard answered.
    fn answer(&mut self, button: usize, keyboard: bool, cx: &mut Context<Self>) {
        let Some(index) = self.selected else {
            return;
        };
        if button == ACCEPT {
            if let Some(action) = self.actions.get(index) {
                self.run(action);
            }
            return;
        }
        self.selected = None;
        self.nav = if keyboard {
            Nav::on(index)
        } else {
            Nav::default()
        };
        cx.notify();
    }

    /// Which rows can take the keyboard focus: every action, or the two buttons.
    fn focusable(&self) -> Vec<bool> {
        let count = if self.selected.is_some() {
            2
        } else {
            self.actions.len()
        };
        vec![true; count]
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(key) = Key::from_stroke(&event.keystroke) else {
            return;
        };
        // Tiles flow in lines and the buttons sit in a row: Left and Right step like Up and Down.
        let key = if self.selected.is_some() || self.kind == Kind::Overlay {
            key.flowing()
        } else {
            key
        };
        match self.nav.press(key, &self.focusable(), event.is_held) {
            Press::Ignored => return,
            Press::Moved => cx.notify(),
            Press::Activate(row) if self.selected.is_some() => self.answer(row, true, cx),
            Press::Activate(row) => self.choose(row, true, cx),
        }
        cx.stop_propagation();
    }
}

/// `color-mix(in srgb, a (1 - t), b t)`.
fn mix(a: loof_style::Rgba, b: loof_style::Rgba, t: f32) -> loof_style::Rgba {
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    loof_style::Rgba::new(
        lerp(a.r, b.r),
        lerp(a.g, b.g),
        lerp(a.b, b.b),
        lerp(a.a, b.a),
    )
}

fn alpha(color: loof_style::Rgba, a: f32) -> loof_style::Rgba {
    loof_style::Rgba {
        a: color.a * a,
        ..color
    }
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::popup::claim_focus(window, &self.focus, &mut self.claimed);
        let theme = crate::popup_theme::current();
        let surface = *theme.surface(self.kind);
        let scale = window.scale_factor();
        let color = crate::dock_theme::color;
        let overlay = self.kind == Kind::Overlay;
        let buttons = self.buttons;
        let (palette, ink) = self.inks.paint(
            crate::bar_theme::ChipKind::SystemMenu,
            crate::glyphs::Palette {
                primary: theme.primary,
                strong: theme.strong,
                ..Default::default()
            },
            theme.primary_soft,
        );
        // `.system-menu-action-icon`: a pill tinted with the icon's ink at 10 % (owner's acceptance of
        // 16 Dec), and the path at 1.7.
        let glyph = |action: &Action, side: f32, stroke: f32| {
            div()
                .flex_none()
                .size(px(side))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(if side >= 64. { 20. } else { theme.radius }))
                .bg(color(alpha(ink, 0.1)))
                .child(
                    img(crate::glyphs::action_icon(
                        action.id,
                        buttons.action(action.id),
                        buttons.system_menu_pack,
                        palette,
                        ink,
                        stroke,
                        scale,
                    ))
                    .size(px(stroke)),
                )
        };
        let hover = color(mix(surface.item, theme.text, 0.1));
        let danger_hover = color(alpha(theme.danger, 0.16));
        let mut shell = crate::popup::frame(self.kind)
            .id("system-menu")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| view.key_down(event, cx)))
            // The pointer takes the highlight back from the keyboard.
            .on_mouse_move(cx.listener(|view, _: &MouseMoveEvent, _, cx| {
                if view.nav.current().is_some() {
                    view.nav.clear();
                    cx.notify();
                }
            }))
            .p(px(if overlay {
                theme.overlay_inset
            } else {
                PADDING
            }))
            .when(overlay, |shell| {
                // A click on the Overlay's background closes it, like `isOverlayBackdrop`.
                shell
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(|view, _, _, _| crate::popup::close_later(view.id)))
            });
        if let Some(index) = self.selected {
            let action = self.actions[index].clone();
            let (title, icon, icon_svg) = if overlay {
                (28., 64., 32.)
            } else {
                (20., 36., 20.)
            };
            let button = |id: &'static str, label: String| {
                div()
                    .id(id)
                    .relative()
                    .min_w(px(if overlay { 120. } else { 0. }))
                    .px(px(16.))
                    .py(px(12.))
                    .flex()
                    .justify_center()
                    .rounded(px(theme.radius))
                    .child(SharedString::from(label))
            };
            let accept = if action.danger {
                button("system-menu-confirm", action.label.clone())
                    .bg(color(theme.danger))
                    .text_color(color(theme.raised))
            } else {
                button("system-menu-confirm", action.label.clone())
                    .bg(color(theme.primary_strong))
                    .text_color(color(theme.strong))
            };
            // The confirm button has no hover of its own: the keyboard focus is its ring alone.
            let accept = if self.nav.look(ACCEPT) == Look::Focused {
                accept.child(crate::popup::focus_ring(theme.radius))
            } else {
                accept
            };
            // Cancel rests on the item fill of its surface and answers with the hover over it,
            // like the rows of the menus.
            let item = theme.surface(self.kind).item;
            let cancel = crate::popup::highlight(
                button("system-menu-cancel", "Cancel".into()).bg(color(item)),
                self.nav.look(CANCEL),
                crate::popup::item_hover(item),
                theme.radius,
            );
            shell = shell.child(
                div()
                    .flex_1()
                    .min_h(px(CONFIRM))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(glyph(&action, icon, icon_svg))
                    .child(
                        div()
                            .text_size(px(title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(format!("{}?", action.label))),
                    )
                    .child(
                        div()
                            .text_color(color(theme.muted))
                            .child(SharedString::from(action.description.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .mt(px(if overlay { 8. } else { 0. }))
                            .child(cancel.on_click(cx.listener(|view, _, _, cx| {
                                cx.stop_propagation();
                                view.answer(CANCEL, false, cx);
                            })))
                            .child(accept.on_click(cx.listener(|view, _, _, cx| {
                                cx.stop_propagation();
                                view.answer(ACCEPT, false, cx);
                            }))),
                    ),
            );
            return shell;
        }
        shell = shell.child(
            div()
                .flex_none()
                .h(px(TITLE_TEXT))
                .flex()
                .items_center()
                .when(overlay, |title| title.justify_center())
                .mb(px(if overlay { 24. } else { TITLE - TITLE_TEXT }))
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("System"),
        );
        let icons = self.icons;
        let rows = self
            .actions
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, action)| {
                let item = div()
                    .id(("system-menu-action", index))
                    .rounded(px(theme.radius))
                    .bg(color(surface.item));
                // Hover and keyboard focus share the one highlight (red for a destructive action).
                let item = crate::popup::highlight(
                    item,
                    self.nav.look(index),
                    if action.danger { danger_hover } else { hover },
                    theme.radius,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    cx.stop_propagation();
                    view.choose(index, false, cx)
                }));
                let copy = |centered: bool| {
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .when(centered, |copy| copy.items_center())
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(SharedString::from(action.label.clone())),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(color(theme.muted))
                                .when(centered, |text| text.text_center())
                                .when(!centered, |text| text.truncate())
                                .child(SharedString::from(action.description.clone())),
                        )
                };
                if overlay {
                    item.w(px(TILE))
                        .min_h(px(150.))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .when(icons, |item| item.child(glyph(&action, 48., 26.)))
                        .child(copy(true))
                } else {
                    item.h(px(ROW))
                        .flex_none()
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .when(icons, |item| item.child(glyph(&action, 36., 20.)))
                        .child(copy(false))
                }
            });
        let list = if overlay {
            div()
                .w_full()
                .max_w(px(theme.overlay_content_max_width))
                .flex()
                .flex_wrap()
                .justify_center()
                .gap(px(16.))
        } else {
            div().flex().flex_col().gap(px(GAP))
        };
        let empty = self.actions.is_empty().then(|| {
            div()
                .text_color(color(theme.muted))
                .child("No system actions configured")
        });
        shell.child(list.children(rows).children(empty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn actions_follow_config_order_and_confirmations_with_the_built_in_texts() {
        let options = Options::parse(&json!({
            "actions": ["shutdown", "nope", "lock"],
            // No longer read: they come back with the translations.
            "labels": { "lock": " Pause ", "shutdown": "" },
            "descriptions": { "lock": "A short break" },
            "design": "gloofy",
            "confirm": ["lock"],
            "icons": false,
            "popup_surface": "overlay",
            "alignment": "center",
            "bounds": "work_area",
        }));
        let actions = options.resolved();
        assert_eq!(
            actions
                .iter()
                .map(|action| (action.label.as_str(), action.confirm, action.method))
                .collect::<Vec<_>>(),
            [
                ("Shut down", false, "system.shutdown"),
                ("Lock", true, "system.lock")
            ]
        );
        assert_eq!(actions[1].description, "Lock this Windows session");
        assert!(actions[0].danger && !options.icons && options.work_area);
        assert_eq!(options.monitor, None);
        assert_eq!(
            Options::parse(&json!({ "monitor": "primary" })).monitor,
            Some(crate::native::MonitorTarget::Primary)
        );
        assert_eq!(
            Options::parse(&json!({ "monitor": "anchor" })).monitor,
            None
        );
        assert_eq!(
            (options.surface, options.align),
            (Kind::Overlay, Align::Center)
        );
    }

    #[test]
    fn defaults_list_every_action_in_a_flyout_with_destructive_confirmations() {
        let options = Options::parse(&json!({}));
        let actions = options.resolved();
        assert_eq!(actions.len(), 5);
        assert_eq!(
            actions
                .iter()
                .filter(|action| action.confirm)
                .map(|action| action.id)
                .collect::<Vec<_>>(),
            ["sign_out", "restart", "shutdown"]
        );
        assert_eq!(options.surface, Kind::Flyout);
        assert_eq!(
            Options::parse(&json!({ "mode": "panel" })).surface,
            Kind::Panel
        );
    }

    #[test]
    fn the_flyout_fits_its_rows_or_the_confirmation() {
        assert_eq!(flyout_height(5), 2. * PADDING + TITLE + 5. * ROW + 4. * GAP);
        assert_eq!(flyout_height(1), 2. * PADDING + CONFIRM);
    }
}

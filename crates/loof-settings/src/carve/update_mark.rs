//! The mark of a Theme or layer whose update waits, in the controls of its row of `Composition`
//! (amended on November 10, 2026): the arrow of an update in `info`, alone. Nothing
//! is decided here; the mark says that a version waits and leads to Updates, to the section of that
//! Theme, unfolded.
//!
//! ```text
//! ▦ Daylight                    Base Theme                          ⬇  ›
//!                       ┌──────────────────────────────────────────────────────────────┐
//!                       │ An update of Daylight from gloof 0.1.0-beta.11 is available. │
//!                       │ Review it in Updates.                                        │
//!                       └──────────────────────────────────────────────────────────────┘
//! ```
//!
//! The bubble shows on hover **and** on focus (a tooltip of the pointer only would leave the keyboard
//! without it), fades in over 140 ms and not at all under reduced motion. It is the whole name of the
//! icon: what it says is what the click does. The kit has no accessible-name channel yet, so the bubble
//! is the name, as for every icon button of the window.
//!
//! The mark is a view of its own, because it holds a focus handle: the row repaints it each time with
//! the words of the moment, and the handle stays.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, App, Context, FocusHandle, InteractiveElement, IntoElement, Render,
    SharedString, Window, deferred, div, prelude::*, px,
};
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::{alpha_hsla, tokens};

use crate::form_motion::EASE;
use crate::motion::reduced_motion;

/// What a click or Enter does.
pub(crate) type Open = Rc<dyn Fn(&mut Window, &mut App)>;

/// The side of the mark.
const SIZE: f32 = 24.;
/// The width of the bubble.
const BUBBLE_WIDTH: f32 = 236.;
/// The fade of the bubble, in milliseconds.
const FADE_MS: u64 = 140;

/// The mark of one row.
pub(crate) struct UpdateMark {
    focus: FocusHandle,
    hovered: bool,
    id: SharedString,
    name: SharedString,
    version: SharedString,
    open: Open,
    /// Demonstrations: the bubble shows whatever the pointer and the focus do.
    pinned: bool,
}

impl UpdateMark {
    pub(crate) fn new(
        cx: &mut Context<Self>,
        id: &str,
        name: &str,
        version: &str,
        open: Open,
    ) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            hovered: false,
            id: SharedString::from(id.to_owned()),
            name: SharedString::from(name.to_owned()),
            version: SharedString::from(version.to_owned()),
            open,
            pinned: false,
        }
    }

    /// The words and the way of the moment.
    pub(crate) fn set(&mut self, name: &str, version: &str, open: Open, pinned: bool) {
        self.pinned = pinned;
        if self.name != name {
            self.name = SharedString::from(name.to_owned());
        }
        if self.version != version {
            self.version = SharedString::from(version.to_owned());
        }
        self.open = open;
    }

    /// `An update of Daylight from gloof 0.1.0-beta.11 is available.`, without the release until
    /// one is packaged.
    pub(crate) fn headline(&self) -> String {
        if self.version.is_empty() {
            format!("An update of {} is available.", self.name)
        } else {
            format!(
                "An update of {} from gloof {} is available.",
                self.name, self.version
            )
        }
    }

    /// The bubble shows (the self-test and the captures read it).
    pub(crate) fn tip_shown(&self, window: &Window) -> bool {
        self.pinned || self.hovered || self.focus.is_focused(window)
    }

    /// The mark takes the keyboard focus (the captures and the self-test).
    pub(crate) fn focus(&self, window: &mut Window) {
        window.focus(&self.focus);
    }
}

impl Render for UpdateMark {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let c = t.colors;
        let shown = self.tip_shown(window);
        let open = self.open.clone();
        let veil = alpha_hsla(c.text_strong, 0.06);
        let button = activatable_row(
            div()
                .id(SharedString::from(format!(
                    "composition-update-{}",
                    self.id
                )))
                .track_focus(&self.focus)
                .flex()
                .items_center()
                .justify_center()
                .size(px(SIZE))
                .rounded(px(t.radii.sm))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_color(c.info)
                .hover(move |style| style.bg(veil))
                .on_hover(cx.listener(|mark, hovered: &bool, _, cx| {
                    if mark.hovered != *hovered {
                        mark.hovered = *hovered;
                        cx.notify();
                    }
                })),
            &t,
            move |window, cx| {
                // The row is a button too: this click is the mark's.
                cx.stop_propagation();
                open(window, cx);
            },
        )
        // An icon takes no colour from its parent: it is painted `info` itself.
        .child(icon(Icon::Download, px(14.)).text_color(c.info));
        let bubble = shown.then(|| {
            let bubble = div()
                .absolute()
                .right(px(-6.))
                .bottom(px(SIZE + 6.))
                .w(px(BUBBLE_WIDTH))
                .flex()
                .flex_col()
                .gap(px(3.))
                .px(px(10.))
                .py(px(7.))
                .border_1()
                .border_color(c.control_border_selected)
                .rounded(px(t.radii.sm))
                .bg(c.overlay)
                .shadow(vec![t.shadows.overlay.clone()])
                .font_family(t.typography.font.clone())
                .text_size(px(t.typography.small))
                .child(
                    div()
                        .text_color(c.text_strong)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(SharedString::from(self.headline())),
                )
                .child(
                    div()
                        .text_color(c.text_muted)
                        .child("Review it in Updates."),
                );
            let bubble: gpui::AnyElement = if reduced_motion() {
                bubble.into_any_element()
            } else {
                bubble
                    .with_animation(
                        "composition-update-tip",
                        Animation::new(Duration::from_millis(FADE_MS))
                            .with_easing(|delta| EASE.at(delta)),
                        |bubble, delta| bubble.opacity(delta),
                    )
                    .into_any_element()
            };
            deferred(bubble).with_priority(4)
        });
        div().relative().flex_none().child(button).children(bubble)
    }
}

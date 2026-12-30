//! The Panel or Overlay a sample shows when no module of the Bars opens one: an empty popup
//! in the look of the Theme, which says why it is empty. Only a sample of the `Popups` page opens it
//! ([`crate::carve_sample`]); nothing else of the desktop does.

use gpui::{
    Bounds, Context, FontWeight, IntoElement, ParentElement, Pixels, Render, Styled, Window, div,
    px,
};
use loof_ipc::pick::SampleKind;

use crate::popup_theme::Kind;

/// The share of the work area an Overlay sample takes, on each axis: smaller than the screen it
/// would cover, so that the editor stays in view (owner's requests of 6 Dec).
const OVERLAY_SHARE: f32 = 0.36;

/// The margin between an Overlay sample and the edges of the work area.
const OVERLAY_MARGIN: f32 = 24.;

/// The bounds of an Overlay sample: [`OVERLAY_SHARE`] of `work`, in its bottom right corner, out of
/// the middle where the editor stands (owner's request of 6 Dec).
pub fn overlay_bounds(work: Bounds<Pixels>) -> Bounds<Pixels> {
    let size = gpui::size(
        work.size.width * OVERLAY_SHARE,
        work.size.height * OVERLAY_SHARE,
    );
    let corner = work.bottom_right();
    let origin = gpui::point(
        corner.x - size.width - px(OVERLAY_MARGIN),
        corner.y - size.height - px(OVERLAY_MARGIN),
    );
    Bounds { origin, size }
}

/// The empty popup of the surface `kind`.
struct Placeholder {
    kind: Kind,
    words: &'static str,
}

impl Render for Placeholder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let strong = crate::popup_theme::current().strong;
        let muted = crate::dock_theme::color(crate::dock_theme::faded(strong, 0.6));
        // `.popup-shell` of a Panel: 20 px inset, as the notifications have it.
        crate::popup::frame(self.kind)
            .p(px(20.))
            .flex()
            .items_center()
            .justify_center()
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .child(div().text_center().child(self.words))
    }
}

/// Opens the placeholder of a sample of `kind` from `anchor`: a Panel at the end of its Bar, in the
/// Theme's Panel dimensions; an Overlay in a corner of the work area, smaller than it. Nothing for the
/// other kinds.
pub fn open(cx: &mut gpui::App, anchor: crate::popup::Anchor, kind: SampleKind) {
    let theme = crate::popup_theme::current();
    let (surface, owner, words, bounds) = match kind {
        SampleKind::Panel => (
            Kind::Panel,
            "panel-placeholder",
            "No module of your bars opens a Panel",
            anchor.place(
                crate::popup::Align::End,
                gpui::size(px(theme.panel_width), px(theme.panel_height)),
                theme.panel_anchor_gap,
                theme.panel_screen_margin,
            ),
        ),
        SampleKind::Overlay => (
            Kind::Overlay,
            "overlay-placeholder",
            "No module of your bars opens an Overlay",
            overlay_bounds(anchor.work),
        ),
        SampleKind::Flyout | SampleKind::Launcher => return,
    };
    let trigger = Some(anchor.trigger());
    crate::popup::open_popup(
        cx,
        crate::carve_sample::owner_of(owner),
        surface,
        bounds,
        trigger,
        move |_, _| Placeholder {
            kind: surface,
            words,
        },
    );
}

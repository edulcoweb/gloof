//! Banner: persistent message in the page (inactive Theme, locked content, validation
//! error…). Same shape as the group cards: tinted icon, text, actions on the right
//! (`.banner` mockup).

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, Hsla, IntoElement, ParentElement, RenderOnce,
    SharedString, Window, div, prelude::*, px,
};

use crate::button::{Button, Handler};
use crate::icons::{Icon, icon};
use crate::tokens::{Tokens, alpha_hsla, mix_hsla, tokens};

/// Kind of a banner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BannerKind {
    #[default]
    Info,
    Success,
    /// Attention: amber.
    Warning,
    Danger,
    /// Locked content: orchid.
    Lock,
}

impl BannerKind {
    pub const ALL: [BannerKind; 5] = [
        BannerKind::Info,
        BannerKind::Success,
        BannerKind::Warning,
        BannerKind::Danger,
        BannerKind::Lock,
    ];

    pub fn icon(self) -> Icon {
        match self {
            BannerKind::Info => Icon::Info,
            BannerKind::Success => Icon::Check,
            BannerKind::Warning => Icon::Warning,
            BannerKind::Danger => Icon::Warning,
            BannerKind::Lock => Icon::Lock,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            BannerKind::Info => "info",
            BannerKind::Success => "success",
            BannerKind::Warning => "warning",
            BannerKind::Danger => "danger",
            BannerKind::Lock => "lock",
        }
    }
}

/// Colors of a banner: icon tint, border and background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BannerLook {
    pub tint: Hsla,
    pub border: Hsla,
    pub bg: Hsla,
    pub icon_bg: Hsla,
}

pub fn banner_look(kind: BannerKind, t: &Tokens) -> BannerLook {
    let c = &t.colors;
    let tinted = |tint: Hsla, strength: f32| BannerLook {
        tint,
        border: alpha_hsla(tint, 0.45),
        bg: mix_hsla(tint, strength, c.raised),
        icon_bg: alpha_hsla(tint, 0.14),
    };
    match kind {
        BannerKind::Info => BannerLook {
            tint: c.info,
            border: c.border_subtle,
            bg: c.raised,
            icon_bg: c.overlay,
        },
        BannerKind::Success => tinted(c.ok, 6.),
        BannerKind::Warning => tinted(c.warn, 6.),
        BannerKind::Danger => tinted(c.danger, 7.),
        BannerKind::Lock => BannerLook {
            border: alpha_hsla(c.primary_400, 0.55),
            ..tinted(c.accent_text, 6.)
        },
    }
}

#[derive(IntoElement)]
pub struct Banner {
    id: ElementId,
    kind: BannerKind,
    title: Option<SharedString>,
    message: SharedString,
    dismiss: Option<Handler>,
    actions: Vec<AnyElement>,
}

impl Banner {
    pub fn new(
        id: impl Into<ElementId>,
        kind: BannerKind,
        message: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            title: None,
            message: message.into(),
            dismiss: None,
            actions: Vec::new(),
        }
    }

    /// Bold part at the start of the message.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Adds a close cross.
    pub fn dismissible(mut self, on_dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.dismiss = Some(Rc::new(on_dismiss));
        self
    }
}

/// Actions are added with `.child(Button…)`, aligned right.
impl ParentElement for Banner {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.actions.extend(elements);
    }
}

impl RenderOnce for Banner {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let look = banner_look(self.kind, &t);
        let id = self.id;
        div()
            .id(id.clone())
            .flex()
            .items_center()
            .gap(px(12.))
            .w_full()
            .px(px(12.))
            .py(px(10.))
            .border_1()
            .border_color(look.border)
            .rounded(px(9.))
            .bg(look.bg)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(26.))
                    .rounded(px(7.))
                    .bg(look.icon_bg)
                    .child(icon(self.kind.icon(), px(15.)).text_color(look.tint)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.body))
                    .line_height(px(17.4))
                    .text_color(t.colors.text_muted)
                    .when_some(self.title, |text, title| {
                        text.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.colors.text)
                                .child(title),
                        )
                    })
                    .child(self.message),
            )
            .children(self.actions)
            .when_some(self.dismiss, |row, on_dismiss| {
                row.child(
                    Button::icon_button((id, "dismiss"), Icon::Close)
                        .ghost()
                        .small()
                        .tooltip("Dismiss")
                        .on_click(move |window, cx| on_dismiss(window, cx)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_its_own_tint_and_icon_set() {
        let t = Tokens::fallback();
        let tints: Vec<_> = BannerKind::ALL
            .iter()
            .map(|kind| banner_look(*kind, &t).tint)
            .collect();
        for (i, a) in tints.iter().enumerate() {
            for b in &tints[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(banner_look(BannerKind::Warning, &t).tint, t.colors.warn);
        assert_eq!(banner_look(BannerKind::Danger, &t).tint, t.colors.danger);
        // An information banner keeps the neutral shape of the cards.
        assert_eq!(banner_look(BannerKind::Info, &t).bg, t.colors.raised);
    }
}

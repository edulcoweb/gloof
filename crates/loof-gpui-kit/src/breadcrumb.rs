//! Breadcrumb: path of the current page. The last element is the title (it is not a
//! link); the previous ones take focus with Tab and activate with Enter or Space. In the
//! header version, a back button precedes the path (`.crumbs` mockup).

use crate::ellipsis::Ellipsis;
use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, IntoElement, RenderOnce, SharedString, Window, div, prelude::*, px,
};

use crate::button::{Button, Handler};
use crate::icons::{Icon, icon};
use crate::interaction::{ControlState, Look, Looks, event_is_activation, ring, stateful};
use crate::tokens::{Tokens, tokens, transparent};

/// Version of the breadcrumb.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BreadcrumbSize {
    /// Page header: 13 px links, 20 px title, back button.
    #[default]
    Header,
    /// In the editor: 11 px, links with a background on hover.
    Compact,
}

#[derive(Clone)]
pub struct Crumb {
    label: SharedString,
    on_click: Option<Handler>,
}

impl Crumb {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            on_click: None,
        }
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// Look of a breadcrumb link.
pub fn crumb_looks(size: BreadcrumbSize, t: &Tokens) -> Looks {
    raw_crumb_looks(size, t).legible(t).focusable(t)
}

fn raw_crumb_looks(size: BreadcrumbSize, t: &Tokens) -> Looks {
    let c = &t.colors;
    let normal = Look {
        bg: transparent(),
        border: transparent(),
        text: c.text_muted,
        ring: None,
        opacity: 1.,
    };
    let hover_bg = match size {
        BreadcrumbSize::Header => transparent(),
        BreadcrumbSize::Compact => c.raised,
    };
    Looks {
        hover: Look {
            bg: hover_bg,
            text: c.text_strong,
            ..normal.clone()
        },
        focus: Look {
            border: c.primary_600,
            text: c.text_strong,
            ring: Some(ring(c.focus_ring)),
            ..normal.clone()
        },
        disabled: Look {
            opacity: 0.42,
            ..normal.clone()
        },
        error: Look {
            text: c.danger,
            ..normal.clone()
        },
        normal,
    }
}

#[derive(IntoElement)]
pub struct Breadcrumb {
    id: ElementId,
    crumbs: Vec<Crumb>,
    size: BreadcrumbSize,
    back: Option<Option<Handler>>,
    preview: Option<(ControlState, usize)>,
}

impl Breadcrumb {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            crumbs: Vec::new(),
            size: BreadcrumbSize::default(),
            back: None,
            preview: None,
        }
    }

    pub fn crumb(mut self, crumb: Crumb) -> Self {
        self.crumbs.push(crumb);
        self
    }

    pub fn size(mut self, size: BreadcrumbSize) -> Self {
        self.size = size;
        self
    }

    /// Back button (header version); `None` shows it disabled.
    pub fn back(mut self, handler: Option<Handler>) -> Self {
        self.back = Some(handler);
        self
    }

    /// Freezes a state on the link `index`.
    pub fn preview(mut self, state: ControlState, index: usize) -> Self {
        self.preview = Some((state, index));
        self
    }
}

impl RenderOnce for Breadcrumb {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens(cx);
        let (link_size, title_size, gap) = match self.size {
            BreadcrumbSize::Header => (t.typography.label, t.typography.title, 8.),
            BreadcrumbSize::Compact => (t.typography.small, t.typography.small, 6.),
        };
        let last = self.crumbs.len().saturating_sub(1);
        let mut row = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .gap(px(gap))
            .min_w_0();
        if let Some(back) = self.back.clone() {
            let button = Button::icon_button((self.id.clone(), "back"), Icon::Back)
                .small()
                .tooltip("Back")
                .disabled(back.is_none());
            row = row.child(match back {
                Some(handler) => button.on_click(move |w, cx| handler(w, cx)),
                None => button,
            });
        }
        let looks = crumb_looks(self.size, &t);
        for (index, crumb) in self.crumbs.into_iter().enumerate() {
            if index > 0 {
                row = row.child(
                    icon(
                        Icon::ChevronRight,
                        px(if self.size == BreadcrumbSize::Header {
                            14.
                        } else {
                            12.
                        }),
                    )
                    .text_color(t.colors.text_faint),
                );
            }
            if index == last {
                row = row.child(
                    // The title keeps its place: when space is tight, it is the links that precede
                    // it that get shortened (never it).
                    div()
                        .flex_none()
                        .text_size(px(title_size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .whitespace_nowrap()
                        .child(crumb.label),
                );
                continue;
            }
            let forced = match self.preview {
                Some((state, at)) if at == index => Some(state),
                _ => None,
            };
            let style = looks.style(crumb.on_click.is_none(), false, forced);
            let live = crumb.on_click.is_some() && style.state != ControlState::Disabled;
            let mut link = div()
                .id((self.id.clone(), index.to_string()))
                .min_w_0()
                .px(px(4.))
                .py(px(2.))
                .border_1()
                .rounded(px(t.radii.sm))
                .text_size(px(link_size))
                .ellipsis();
            link = if live {
                link.cursor_pointer().tab_index(0)
            } else {
                link
            };
            link = stateful(link, &style);
            if let Some(handler) = crumb.on_click.filter(|_| live) {
                let key = handler.clone();
                link = link
                    .on_click(move |event, window, cx| {
                        // The key down below already activated: ignore GPUI's key-up keyboard click.
                        if !event.is_keyboard() {
                            handler(window, cx);
                        }
                    })
                    .on_key_down(move |event, window, cx| {
                        if event_is_activation(event) {
                            key(window, cx);
                            cx.stop_propagation();
                        }
                    });
            }
            row = row.child(link.child(crumb.label));
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_links_get_a_background_on_hover_header_links_do_not() {
        let t = Tokens::fallback();
        let header = crumb_looks(BreadcrumbSize::Header, &t);
        let compact = crumb_looks(BreadcrumbSize::Compact, &t);
        assert_eq!(header.hover.bg.a, 0.);
        assert_eq!(compact.hover.bg, t.colors.raised);
        assert_eq!(header.hover.text, t.colors.text_strong);
    }
}

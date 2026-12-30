//! Page « Banner, toast, tooltip, dialog and cost marks ».

use crate::banner::{Banner, BannerKind};
use crate::button::Button;
use crate::cost::{Cost, CostBadge};
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{eid, section};

fn banner_text(kind: BannerKind) -> (&'static str, &'static str) {
    match kind {
        BannerKind::Info => (
            "Preview only.",
            "Changes show on the desktop but are not saved yet.",
        ),
        BannerKind::Success => ("Saved.", "Your layout is up to date."),
        BannerKind::Warning => (
            "This Theme is not active.",
            "Edits do not appear on your desktop until you use it as the base.",
        ),
        BannerKind::Danger => (
            "Invalid value.",
            "Minimum height must be below the maximum height.",
        ),
        BannerKind::Lock => (
            "This setting is locked.",
            "Another document has unsaved changes.",
        ),
    }
}

pub fn render(_gallery: &Gallery, t: &Tokens, _cx: &mut Context<Gallery>) -> AnyElement {
    let mut costs = div().flex().items_center().gap(px(10.));
    for cost in Cost::ALL {
        costs = costs
            .child(CostBadge::new(cost))
            .child(CostBadge::new(cost).small());
    }
    let mut labelled = div().flex().items_center().gap(px(10.));
    for cost in Cost::ALL {
        labelled = labelled.child(CostBadge::new(cost).with_label());
    }

    let mut banners = div().flex().flex_col().gap(px(10.)).w(px(760.));
    for kind in BannerKind::ALL {
        let (title, text) = banner_text(kind);
        let mut banner = Banner::new(eid("banner", kind.label()), kind, text).title(title);
        if kind == BannerKind::Warning {
            banner = banner.child(Button::new("banner-use", "Use as base").small());
        }
        if kind == BannerKind::Lock {
            banner = banner.child(Button::new("banner-save", "Save first").small().primary());
        }
        if kind == BannerKind::Info {
            banner = banner.dismissible(|_, _| {});
        }
        banners = banners.child(banner);
    }

    div()
        .child(section(
            t,
            "Cost marks",
            "restart · live preview · applied immediately",
        ))
        .child(costs)
        .child(div().mt(px(8.)).child(labelled))
        .child(section(
            t,
            "Banner",
            "info · success · warning · danger · lock",
        ))
        .child(banners)
        .into_any_element()
}

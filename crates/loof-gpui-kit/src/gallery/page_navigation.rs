//! Page « Tabs, breadcrumb and sidebar ».

use std::rc::Rc;

use crate::breadcrumb::{Breadcrumb, BreadcrumbSize, Crumb};
use crate::icons::Icon;
use crate::interaction::ControlState;
use crate::tabs::{TabItem, Tabs};
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{eid, section, states_list};

fn tab_items() -> Vec<TabItem> {
    vec![
        TabItem::new("themes", "Themes").count(12),
        TabItem::new("effects", "Effects").count(5),
        TabItem::new("modules", "Modules").icon(Icon::Layers),
        TabItem::new("layouts", "Layouts").disabled(true),
    ]
}

pub fn render(gallery: &Gallery, t: &Tokens, cx: &mut Context<Gallery>) -> AnyElement {
    let entity = cx.entity();
    let tabs = states_list(t, 520., |state| {
        let tabs = Tabs::new(eid("tabs", state.label()))
            .tabs(tab_items())
            .selected("themes");
        match state {
            ControlState::Normal => tabs,
            // Hover and focus on the second tab; error on the first (invalid content).
            ControlState::Error => tabs.preview(state, 0),
            other => tabs.preview(other, 1),
        }
        .into_any_element()
    });
    let live_tabs = Tabs::new("live-tabs")
        .tabs(tab_items())
        .selected(gallery.live.tab.clone())
        .on_select(move |id, _, cx| {
            let id = id.clone();
            entity.update(cx, |gallery, cx| {
                gallery.live.tab = id;
                cx.notify();
            })
        });

    let crumbs = states_list(t, 640., |state| {
        let header = Breadcrumb::new(eid("crumb-h", state.label()))
            .back(Some(Rc::new(|_, _| {})))
            .crumb(Crumb::new("Appearance").on_click(|_, _| {}))
            .crumb(Crumb::new("Theme").on_click(|_, _| {}))
            .crumb(Crumb::new("Dock background"));
        let header = match state {
            ControlState::Normal => header,
            other => header.preview(other, 0),
        };
        header.into_any_element()
    });
    let compact = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            Breadcrumb::new("crumb-compact")
                .size(BreadcrumbSize::Compact)
                .crumb(Crumb::new("Objects").on_click(|_, _| {}))
                .crumb(Crumb::new("Dock").on_click(|_, _| {}))
                .crumb(Crumb::new("Background")),
        )
        .child(
            Breadcrumb::new("crumb-compact-hover")
                .size(BreadcrumbSize::Compact)
                .crumb(Crumb::new("Objects").on_click(|_, _| {}))
                .crumb(Crumb::new("Dock").on_click(|_, _| {}))
                .crumb(Crumb::new("Background"))
                .preview(ControlState::Hover, 1),
        );

    div()
        .child(section(
            t,
            "Tabs",
            "underlined · arrows switch tab · error = invalid content",
        ))
        .child(tabs)
        .child(div().mt(px(12.)).w(px(520.)).child(live_tabs))
        .child(section(
            t,
            "Breadcrumb",
            "header (last item is the title) and compact",
        ))
        .child(crumbs)
        .child(div().mt(px(10.)).child(compact))
        .into_any_element()
}

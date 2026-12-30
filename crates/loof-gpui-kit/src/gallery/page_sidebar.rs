//! Page « Sidebar ».

use crate::cost::Cost;
use crate::icons::Icon;
use crate::sidebar::{Sidebar, SidebarChild, SidebarChildren, SidebarItem, SidebarLabel};
use crate::tokens::Tokens;
use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px};

use super::Gallery;
use super::layout::{cell, matrix_with, section};

pub fn render(_gallery: &Gallery, t: &Tokens, _cx: &mut Context<Gallery>) -> AnyElement {
    let items = matrix_with(
        t,
        136.,
        vec![
            (
                "page",
                cell(|state| {
                    let item = SidebarItem::new("sb-plain", "Library").icon(Icon::Layers);
                    match state {
                        Some(s) => item.preview(s),
                        None => item,
                    }
                    .into_any_element()
                }),
            ),
            (
                "current",
                cell(|state| {
                    let item = SidebarItem::new("sb-current", "Overview")
                        .icon(Icon::Search)
                        .selected(true);
                    match state {
                        Some(s) => item.preview(s),
                        None => item,
                    }
                    .into_any_element()
                }),
            ),
            (
                "with cost",
                cell(|state| {
                    let item = SidebarItem::new("sb-cost", "Docks")
                        .icon(Icon::Palette)
                        .cost(Cost::Restart);
                    match state {
                        Some(s) => item.preview(s),
                        None => item,
                    }
                    .into_any_element()
                }),
            ),
        ],
    );

    // The sidebar of mockup 1 (draft states: ↻ on Docks, ◐ on Theme and Effects).
    let sidebar = Sidebar::new()
        .h(px(520.))
        .child(SidebarItem::new("sb-overview", "Overview").icon(Icon::Search))
        .child(SidebarLabel::new("Objects"))
        .child(SidebarItem::new("sb-bars", "Status bars").icon(Icon::Layers))
        .child(
            SidebarItem::new("sb-docks", "Docks")
                .icon(Icon::Palette)
                .selected(true)
                .cost(Cost::Restart),
        )
        .child(
            SidebarChildren::new()
                .child(SidebarChild::new("sb-all", "All docks").detail("Defaults"))
                .child(
                    SidebarChild::new("sb-main", "Main dock")
                        .selected(true)
                        .cost(Cost::Restart),
                )
                .child(SidebarChild::new("sb-aux", "Aux dock").detail("Left")),
        )
        .child(SidebarItem::new("sb-switcher", "Switcher").icon(Icon::Layers))
        .child(SidebarLabel::new("Appearance"))
        .child(
            SidebarItem::new("sb-theme", "Theme")
                .icon(Icon::Palette)
                .cost(Cost::Live),
        )
        .child(
            SidebarItem::new("sb-effects", "Effects")
                .icon(Icon::Live)
                .cost(Cost::Live),
        )
        .child(SidebarItem::new("sb-library", "Library").icon(Icon::Layers));

    div()
        .child(section(
            t,
            "Sidebar entry",
            "navigation entry, current page (a tone, no dot), draft cost mark",
        ))
        .child(
            div()
                .flex()
                .gap(px(24.))
                .items_start()
                .child(div().child(items))
                .child(sidebar),
        )
        .into_any_element()
}

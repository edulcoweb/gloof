//! The Third-party licenses page, a child page of System › About.
//!
//! ```text
//! [<] System > Third-party licenses                                    Go to…
//! gloof uses these projects and data, each under its own license.
//! PALETTES, ICONS, PROGRAMS AND DATA 10 | Catppuccin  Palette
//!   Catppuccin  Palette          MIT    | Used for          License
//!   …                                   | Source ↗
//! RUST CRATES 467                       | License text
//!   adler2  2.0.1   0BSD OR MIT OR …    | ┌ the text ┐
//! ```
//!
//! A plain page (the owner's call, 2026-11-09): an index and the licenses, the sources as links; no
//! search, no menu, no copy. The file is embedded and read only when the page opens
//! ([`LicensesUi::open`]); the shell drops the state when it leaves the page. The index is a
//! [`VirtualList`] (only the visible rows exist, the group headings are rows the selection skips)
//! and the detail draws one component. Below [`SPLIT_FROM`] px of page the index and the detail
//! take turns: Back closes the detail first. Words and rules come from
//! [`loof_settings_model::licenses`].

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, FontWeight, IntoElement, ScrollHandle, SharedString, div,
    prelude::*, px, relative,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::virtual_list::{VirtualList, VirtualListEvent};
use loof_settings_model::licenses::{self as model, Licenses, Row};
use loof_settings_model::route::{Element, Route};

use crate::app::Shell;

/// `licenses/third-party.json`, as `scripts/licenses.mjs` wrote it for this build.
const SHIPPED: &str = include_str!("../../../licenses/third-party.json");
/// The height of a row of the index, headings included (`uniform_list`).
const ROW_HEIGHT: f32 = 34.;
/// Below this width of page, the index and the detail take turns.
pub(crate) const SPLIT_FROM: f32 = 600.;
/// The component the Weather Module's `Licenses` opens on.
pub(crate) const WEATHER_COMPONENT: &str = "MET Norway";

/// How many components the page lists, for the line of About: the components are one per line
/// of the embedded file, which this counts without reading it.
pub(crate) fn component_count() -> usize {
    SHIPPED
        .split_once("\"components\": [")
        .and_then(|(_, rest)| rest.split_once("\n],"))
        .map_or(0, |(components, _)| {
            components
                .lines()
                .filter(|line| line.starts_with('{'))
                .count()
        })
}

/// The state of the page while it is open.
pub(crate) struct LicensesUi {
    licenses: Rc<Licenses>,
    /// The rows of the index, shared with the list's row renderer.
    rows: Rc<Vec<Row>>,
    list: Entity<VirtualList>,
    /// The component of the detail, an index into the components.
    picked: Option<usize>,
    detail_scroll: ScrollHandle,
    /// The page was single (index or detail) at its last paint.
    single: bool,
}

impl LicensesUi {
    /// Reads the embedded file and builds the index. `wide`: the index and the detail side by side,
    /// a component chosen (`name`, else the first); otherwise the index alone, or the detail of
    /// `name`.
    pub(crate) fn open(
        wide: bool,
        name: Option<&str>,
        cx: &mut Context<Shell>,
    ) -> Result<Self, model::Error> {
        let licenses = Rc::new(Licenses::parse(SHIPPED)?);
        let rows = Rc::new(licenses.rows());
        let list = {
            let licenses = licenses.clone();
            let rows = rows.clone();
            let selectable_rows = rows.clone();
            cx.new(move |cx| {
                VirtualList::new(
                    rows.len(),
                    px(ROW_HEIGHT),
                    move |index, selected, _window, cx| {
                        rows.get(index).map_or_else(
                            || div().into_any_element(),
                            |row| list_row(&licenses, row, selected, &tokens(cx)),
                        )
                    },
                    cx,
                )
                .with_selectable(move |index| {
                    selectable_rows
                        .get(index)
                        .is_some_and(|row| row.component().is_some())
                })
                .unframed()
            })
        };
        cx.subscribe(&list, |shell, _, event: &VirtualListEvent, cx| {
            let (VirtualListEvent::Selected(index) | VirtualListEvent::Activated(index)) = *event;
            shell.licenses_pick_row(index, cx);
        })
        .detach();
        let mut ui = Self {
            licenses,
            rows,
            list,
            picked: None,
            detail_scroll: ScrollHandle::new(),
            single: !wide,
        };
        let named = name.and_then(|name| {
            ui.rows.iter().position(|row| {
                row.component()
                    .is_some_and(|index| ui.licenses.components[index].name == name)
            })
        });
        let first = ui.rows.iter().position(|row| row.component().is_some());
        if let Some(row) = named.or(if wide { first } else { None }) {
            ui.picked = ui.rows[row].component();
            ui.list.update(cx, |list, cx| list.select(Some(row), cx));
        }
        Ok(ui)
    }

    /// The detail is open on a single page: Back closes it before leaving.
    pub(crate) fn detail_over_list(&self) -> bool {
        self.single && self.picked.is_some()
    }
}

impl Shell {
    /// Opens the licenses page on a component (the Weather Module's `Licenses`: MET Norway).
    pub(crate) fn open_licenses_on(&mut self, name: &str, cx: &mut Context<Self>) {
        self.licenses = None;
        self.licenses_query = Some(name.to_owned());
        self.navigate(Route::new(Element::Licenses), cx);
        // From Carve's column: the page is one of full Settings, as the gear of the header did.
        if !self.is_extended() {
            self.request_mode(crate::frame::Mode::Full, crate::frame::Show::Keep, true, cx);
        }
    }

    fn licenses_pick_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(ui) = self.licenses.as_mut() else {
            return;
        };
        let picked = ui.rows.get(index).and_then(Row::component);
        if picked.is_some() && picked != ui.picked {
            ui.picked = picked;
            ui.detail_scroll.set_offset(gpui::point(px(0.), px(0.)));
            cx.notify();
        }
    }

    /// Back on a single page with the detail open: back to the index. `true` if it did.
    pub(crate) fn licenses_close_detail(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(ui) = self.licenses.as_mut().filter(|ui| ui.detail_over_list()) else {
            return false;
        };
        ui.picked = None;
        ui.list.update(cx, |list, cx| list.select(None, cx));
        cx.notify();
        true
    }

    /// The page, opened on first paint. A file that does not read (a defect of the build, which the
    /// generator's check refuses) leaves a line that says so.
    pub(crate) fn render_licenses(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = tokens(cx);
        let page_width = self.header_width().min(crate::layout::PAGE_MAX_WIDTH);
        let wide = page_width >= SPLIT_FROM;
        if self.licenses.is_none() {
            let name = self.licenses_query.take();
            match LicensesUi::open(wide, name.as_deref(), cx) {
                Ok(ui) => self.licenses = Some(ui),
                Err(error) => {
                    return div()
                        .p(px(t.spacing.page_padding))
                        .text_size(px(t.typography.body))
                        .text_color(t.colors.danger)
                        .child(SharedString::from(error.to_string()))
                        .into_any_element();
                }
            }
        }
        let Some(ui) = self.licenses.as_mut() else {
            return div().into_any_element();
        };
        ui.single = !wide;
        let show_list = wide || ui.picked.is_none();
        let show_detail = wide || ui.picked.is_some();
        let list = show_list.then(|| {
            div()
                .id("licenses-list")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .pt(px(4.))
                .when(wide, |list| list.pr(px(12.)))
                .child(ui.list.clone())
        });
        let detail = show_detail.then(|| {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .when(wide, |pane| {
                    pane.border_l_1()
                        .border_color(t.colors.border_subtle)
                        .pl(px(20.))
                })
                .child(
                    ScrollArea::new("licenses-detail")
                        .size_full()
                        .track_scroll(&ui.detail_scroll)
                        .child(detail(ui, &t)),
                )
        });
        crate::layout::centered(
            div()
                .flex()
                .flex_col()
                .h_full()
                .px(px(t.spacing.page_padding))
                .pt(px(20.))
                .child(
                    div()
                        .flex_none()
                        .pb(px(16.))
                        .text_size(px(t.typography.body))
                        .text_color(t.colors.text_muted)
                        .child("gloof uses these projects and data, each under its own license."),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .border_t_1()
                        .border_color(t.colors.border_subtle)
                        .children(list)
                        .children(detail),
                ),
        )
        .h_full()
        .into_any_element()
    }
}

/// A row of the index: a group heading (small capitals, its count), or a component (its name, its
/// version or kind, its license).
fn list_row(licenses: &Licenses, row: &Row, selected: bool, t: &Tokens) -> AnyElement {
    match row {
        Row::Heading { label, count } => div()
            .size_full()
            .flex()
            .items_end()
            .gap(px(6.))
            .px(px(10.))
            .pb(px(6.))
            .text_color(t.colors.text_faint)
            .child(
                div()
                    .text_size(px(t.typography.micro))
                    .font_weight(FontWeight::BOLD)
                    .child(SharedString::from(label.to_uppercase())),
            )
            .child(
                div()
                    .text_size(px(t.typography.caption))
                    .child(SharedString::from(count.to_string())),
            )
            .into_any_element(),
        Row::Component(index) => {
            let component = &licenses.components[*index];
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .px(px(10.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .ellipsis()
                                .text_size(px(t.typography.label))
                                .text_color(t.colors.text_strong)
                                .when(selected, |name| name.font_weight(FontWeight::MEDIUM))
                                .child(SharedString::from(component.name.clone())),
                        )
                        .child(
                            div()
                                .flex_none()
                                .font_family(t.typography.mono.clone())
                                .text_size(px(t.typography.caption))
                                .text_color(t.colors.text_muted)
                                .child(SharedString::from(component.tail().to_owned())),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .max_w(px(170.))
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(model::license_name(&component.license))),
                )
                .into_any_element()
        }
    }
}

/// The detail of the chosen component: its name, its facts, its note, then its texts, whole.
fn detail(ui: &LicensesUi, t: &Tokens) -> AnyElement {
    let Some(index) = ui.picked else {
        return div().into_any_element();
    };
    let licenses = &ui.licenses;
    let component = &licenses.components[index];
    let facts = licenses.facts(component);
    let paired = facts.iter().any(|fact| fact.label == "Used under");
    let facts = facts.into_iter().map(|fact| {
        let half = paired && matches!(fact.label, "License" | "Used under");
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .min_w_0()
            .pr(px(16.))
            .pb(px(12.))
            .w(if half { relative(0.5) } else { relative(1.) })
            .child(
                div()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.text_muted)
                    .child(fact.label),
            )
            .child(fact_value(&fact, t))
    });
    let texts = component.texts.iter().enumerate().map(|(position, &text)| {
        div()
            .flex()
            .flex_col()
            .pt(px(16.))
            .child(
                div()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(licenses.text_label(component, position))),
            )
            .child(
                div()
                    .mt(px(6.))
                    .p(px(8.))
                    .rounded(px(t.radii.sm))
                    .bg(t.colors.raised)
                    .font_family(t.typography.mono.clone())
                    .text_size(px(t.typography.caption))
                    .line_height(px(16.))
                    .text_color(t.colors.text)
                    .child(SharedString::from(licenses.texts[text].text.clone())),
            )
    });
    div()
        .flex()
        .flex_col()
        .pt(px(16.))
        .pb(px(20.))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(t.typography.base))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.colors.text_strong)
                        .child(SharedString::from(component.name.clone())),
                )
                .child(
                    div()
                        .font_family(t.typography.mono.clone())
                        .text_size(px(t.typography.small))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(detail_tail(component))),
                ),
        )
        .child(div().flex().flex_wrap().pt(px(12.)).children(facts))
        .children(component.shown_note().map(|note| {
            div()
                .pt(px(8.))
                .text_size(px(t.typography.small))
                .text_color(t.colors.text_muted)
                .child(SharedString::from(note))
        }))
        .children(texts)
        .into_any_element()
}

/// What follows the name in the detail: the version of a crate, the kind (and version) of the rest.
fn detail_tail(component: &model::Component) -> String {
    match component.kind {
        model::Kind::Crate => component.version.clone(),
        kind if component.version.is_empty() => kind.label().to_owned(),
        kind => format!("{} {}", kind.label(), component.version),
    }
}

/// The value of a fact: a license in the monospaced face, the source as a link to the browser
/// (orchid and underlined, like every link of Settings), plain words otherwise.
fn fact_value(fact: &model::Fact, t: &Tokens) -> AnyElement {
    if fact.link {
        let url = fact.value.clone();
        let colors = loof_gpui_kit::link::colors(t);
        return activatable_row(
            div()
                .id(SharedString::from(format!("licenses-source-{url}")))
                .flex()
                .items_center()
                .gap(px(4.))
                .w_full()
                .min_w_0()
                .font_family(t.typography.mono.clone())
                .text_size(px(t.typography.body))
                .text_color(colors.rest)
                .hover(move |style| style.text_color(colors.hover)),
            t,
            move |_, cx| {
                if loof_settings_model::release_notes::safe_https_url(&url) {
                    cx.open_url(&url);
                }
            },
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ellipsis()
                .underline()
                .child(SharedString::from(model::short_url(&fact.value).to_owned())),
        )
        .child(icon(Icon::External, px(12.)).text_color(colors.rest))
        .into_any_element();
    }
    let value = div()
        .min_w_0()
        .text_color(t.colors.text_strong)
        .child(SharedString::from(fact.value.clone()));
    if fact.code {
        value
            .ellipsis()
            .font_family(t.typography.mono.clone())
            .text_size(px(t.typography.body))
            .into_any_element()
    } else {
        value.text_size(px(t.typography.body)).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_of_about_is_the_count_of_the_page() {
        let licenses = Licenses::parse(SHIPPED).unwrap();
        assert_eq!(component_count(), licenses.components.len());
    }

    #[test]
    fn the_weather_link_names_a_component_of_the_page() {
        let licenses = Licenses::parse(SHIPPED).unwrap();
        assert!(
            licenses
                .components
                .iter()
                .any(|component| component.name == WEATHER_COMPONENT)
        );
    }
}

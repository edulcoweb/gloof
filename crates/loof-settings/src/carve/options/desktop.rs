//! The page of a module type: its two sections of the first level, `Defaults`
//! (its legend here, its groups and its appearance as parts, drawn by [`super::page`]) and `On your
//! desktop`, drawn here.
//!
//! ```text
//! v On desktop
//!     All docks ↗     ● Window counter: Dots
//!     main_dock ↗     Same as all docks
//!     dock-right ↗   ● Open window: On
//!                     ● Window counter: Number
//! ```
//!
//! Each line is a place of the module ([`loof_settings_model::module_desktop`]). Its name leads to the
//! page of the module there, whether or not something differs. A deviation wears the full dot of the
//! mark of inheritance with its bubble ([`crate::carve::inherit_mark`]): why it is there, the value it
//! would take otherwise, `Reset to …` (which removes it, as an unsaved change) and `Open in …`
//! (which arrives on its row, [`crate::carve::arrival`]). No `Open` at the end of a line.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, px,
};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::Object;
use loof_settings_model::inherit_mark::MarkAct;
use loof_settings_model::module_desktop::{DesktopPlace, Deviation};
use loof_settings_model::object_page::Section;

use crate::app::Shell;
use crate::carve::look::row_view::layout::{GAP, MARK, MIN_HEIGHT};
use crate::carve::row_window::real::MarkRun;
use loof_settings_model::row_window::{RowParts, RowWindow};

/// The column of the names of the places, in px: the names of most objects fit, a longer one is cut.
const NAME_COLUMN: f32 = 150.;

/// What `On desktop` says under its title: the list is not every setting of the module.
const DESKTOP_LEGEND: &str = "Only what is set differently for this module, object by object.";

impl Shell {
    /// What `Defaults` says under its title: what the module starts with, and who keeps their own.
    pub(super) fn page_defaults_legend(&mut self, t: &Tokens, object: &Object) -> AnyElement {
        let Object::ModuleType { module_type } = object else {
            return div().into_any_element();
        };
        let label = self.obj_module_label(module_type);
        let applies_to = self
            .settings
            .config_schema()
            .module_definition(module_type)
            .map(|module| module.applies_to.clone());
        let text = super::page::defaults_legend(&label, applies_to.as_deref());
        div()
            .id("page-defaults-legend")
            .pl(px(MARK + GAP))
            .pb(px(t.spacing.xs))
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted)
            .child(SharedString::from(text))
            .into_any_element()
    }

    /// The body of `On desktop`: what the list is, then one line per place of the module.
    pub(super) fn page_on_desktop(
        &mut self,
        t: &Tokens,
        module_type: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let places = self.settings.module_desktop(module_type);
        let legend = div()
            .id("page-desktop-legend")
            .pl(px(MARK + GAP))
            .pb(px(t.spacing.xs))
            .text_size(px(t.typography.small))
            .text_color(t.colors.text_muted)
            .child(DESKTOP_LEGEND)
            .into_any_element();
        std::iter::once(legend)
            .chain(
                places
                    .iter()
                    .enumerate()
                    .map(|(at, place)| self.desktop_place(t, at, place, cx)),
            )
            .collect()
    }

    /// `Modules` on the page of the Docks or of the Bars: one line per module type placed in
    /// at least one of them, by name. The line leads to the page of the module in all of them.
    ///
    /// ```text
    /// v Modules
    ///     Applications     main_dock, dock-right
    ///     Tray             main_dock
    /// ```
    ///
    /// A line of a list, as the other lists of the page: a hairline under it, no frame, the ground of
    /// a hovered control under the pointer, and nothing at its end (owner's review of 26 Nov).
    pub(super) fn page_kind_modules(
        &mut self,
        t: &Tokens,
        kind: loof_settings_model::nav::ObjectKind,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = t.colors;
        self.settings
            .kind_modules(kind)
            .into_iter()
            .map(|module| {
                let entity = cx.entity();
                let selection = module.open.clone();
                let line = activatable_row(
                    div()
                        .id(SharedString::from(format!(
                            "kind-module-{}",
                            module.module_type
                        )))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .pl(px(MARK + GAP))
                        .py(px(4.))
                        .min_h(px(MIN_HEIGHT))
                        // The room of the focus ring, which only the keyboard draws.
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .rounded(px(t.radii.sm))
                        .hover(move |style| style.bg(c.control_bg_hover))
                        .child(
                            div()
                                .flex_none()
                                .w(px(NAME_COLUMN))
                                .min_w_0()
                                .ellipsis()
                                .text_size(px(t.typography.label))
                                .text_color(c.text_strong)
                                .child(SharedString::from(module.label)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .ellipsis()
                                .text_size(px(t.typography.small))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(c.text_muted)
                                .child(SharedString::from(module.places.join(", "))),
                        ),
                    t,
                    move |_, cx| {
                        let selection = selection.clone();
                        entity.update(cx, |shell, cx| shell.look_goto(selection, cx));
                    },
                );
                div()
                    .w_full()
                    .border_b_1()
                    .border_color(c.border_subtle)
                    .child(line)
                    .into_any_element()
            })
            .collect()
    }

    /// One place: its name, which leads there, and what is set there or that nothing is.
    fn desktop_place(
        &mut self,
        t: &Tokens,
        at: usize,
        place: &DesktopPlace,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = t.colors;
        let name = {
            let entity = cx.entity();
            let selection = place.open.clone();
            let label = SharedString::from(place.title.clone());
            activatable_row(
                div()
                    .id(SharedString::from(format!("desktop-place-{at}")))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(2.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(t.radii.sm))
                    .text_size(px(t.typography.label))
                    .text_color(c.text_strong)
                    .hover(move |style| style.text_color(c.accent_text))
                    .child(div().min_w_0().ellipsis().child(label))
                    .child(
                        icon(Icon::External, px(12.))
                            .flex_none()
                            .text_color(c.accent_text),
                    ),
                t,
                move |_, cx| {
                    let Some(selection) = selection.clone() else {
                        return;
                    };
                    entity.update(cx, |shell, cx| {
                        shell.look_goto(selection, cx);
                    });
                },
            )
        };
        let what = if place.deviations.is_empty() {
            div()
                .text_color(c.text_muted)
                .child(SharedString::from(place.same_as.clone()))
                .into_any_element()
        } else {
            div()
                // One under the other: a list that wraps lays its items over one another here.
                .flex()
                .flex_col()
                .items_start()
                .gap(px(2.))
                .children(
                    place
                        .deviations
                        .iter()
                        .map(|deviation| self.desktop_deviation(t, at, place, deviation, cx)),
                )
                .into_any_element()
        };
        div()
            .id(SharedString::from(format!("desktop-line-{at}")))
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(MARK + GAP))
            .py(px(4.))
            .min_h(px(MIN_HEIGHT))
            .border_b_1()
            .border_color(c.border_subtle)
            .child(div().flex_none().w(px(NAME_COLUMN)).flex().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(c.text)
                    .child(what),
            )
            .into_any_element()
    }

    /// One deviation: the dot of its mark, the label of the setting and its value there.
    fn desktop_deviation(
        &mut self,
        t: &Tokens,
        at: usize,
        place: &DesktopPlace,
        deviation: &Deviation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (target, key, open, theme) = (
            deviation.target.clone(),
            deviation.key.clone(),
            place.open.clone(),
            deviation.theme.clone(),
        );
        let run: MarkRun = Rc::new(move |shell, act, cx| match act {
            MarkAct::UseParent => match &theme {
                Some(at) => {
                    if shell.settings.remove_theme_deviation(at, &key) {
                        shell.look_refresh_colours();
                        shell.changed(cx);
                    }
                }
                None => shell.obj_write_field(&target, &key, None, cx),
            },
            MarkAct::OpenIn(_) | MarkAct::OpenInAll(_) => {
                if let Some(selection) = open.clone() {
                    if theme.is_some() {
                        // The row is in `Appearance`: its section opens and the row arrives.
                        shell.page_arrive(selection.object(), Some(&Section::Appearance), &key, cx);
                        shell.look_goto(selection, cx);
                    } else {
                        shell.page_open_in(selection, &key, cx);
                    }
                }
            }
            // A line of this list is a place of its own: nobody more precise keeps a value of it.
            MarkAct::MakeUse(_)
            | MarkAct::MakeUseModule(_)
            | MarkAct::OpenInModule(_)
            | MarkAct::MakeUseLink(_)
            | MarkAct::OpenInLink(_)
            | MarkAct::MakePopupUse(_)
            | MarkAct::OpenInPopup(_) => {}
        });
        // The line is the target of its window: the setting and its value there, and one sign.
        let window = RowWindow::from_parts(RowParts {
            name: format!("{}: {}", deviation.label, deviation.value),
            crumb: "On desktop".to_owned(),
            value: Some(deviation.value.clone()),
            inherit: Some(deviation.mark.clone()),
            ..RowParts::default()
        });
        // Each one keeps its line.
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .whitespace_nowrap()
            .child(self.marked_row_target(
                t,
                SharedString::from(format!("rw-desktop-{at}-{}", deviation.key)),
                window,
                run,
                cx,
            ))
            .into_any_element()
    }
}

//! The list of the modules (`Objects › Modules`) and `Restore gloof's defaults` (the
//! Defaults pages of the Objects section, absorbed by the scope tool).
//!
//! - **`Modules`** (`Object::Modules`) is a page with no tabs, the Options face's to draw. From top to
//!   bottom: the `Find a module` field, `Shared by all modules` (`Object::AllModules`, hidden while
//!   searching), then the module types of the catalog by where they stand
//!   ([`loof_settings_model::modules_list`]): `On desktop` (with the `+` of the one `Add` popup),
//!   `In standby`, `Not placed`. A section with nothing in it has no title. A row opens the type
//!   (`Object::ModuleType`), on `Every <Module>`, where the rows write `defaults.modules.<type>`.
//! - **`Restore gloof's defaults`** is on the rows of a type's defaults (`All Docks`, `Every
//!   Battery`): the first press arms it, the second forgets every value written there, so the
//!   product values apply again. It is one step of the draft, so one `Undo`, and one sentence in the
//!   recap.

use std::time::Duration;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, SharedString, Window, div, prelude::*, px, svg,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::{Tokens, mix_hsla};
use loof_settings_model::carve::Object;
use loof_settings_model::modules_list::{self, ListedModule};
use loof_settings_model::objects;
use loof_settings_model::options::{OptionsPlan, Scope, Target};

use crate::app::Shell;
use crate::objects::lines::first_sentence;

/// How long a first press on `Restore gloof's defaults` stays armed.
const DISARM_AFTER: Duration = Duration::from_millis(2_400);

/// What the field of the list says when it is empty.
const FIND_PLACEHOLDER: &str = "Find a module";

/// What `Shared by all modules` says under its name: the settings it holds.
const SHARED_META: &str = "Radius, padding, hover, chip";

/// What a row of the list draws in its tile.
enum Tile {
    Module(String),
    Icon(Icon),
}

/// The three sections of the list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    OnDesktop,
    InStandby,
    NotPlaced,
}

/// A row of the list, before it is painted.
struct ListRow {
    id: SharedString,
    tile: Tile,
    title: String,
    /// The line under the title: the objects the type stands in, or its help.
    meta: String,
    /// `2 values changed`, said after the meta in the accent color.
    changed: Option<String>,
    /// Where a click leads.
    target: Object,
}

impl ListRow {
    /// A module type in `On desktop` (its objects and its changed defaults), `In standby` (its
    /// objects) or `Not placed` (the first sentence of its help).
    fn of(module: &ListedModule, section: Section) -> Self {
        let (meta, changed) = match section {
            Section::OnDesktop => (module.objects_text(), module.changed_text()),
            Section::InStandby => (module.objects_text(), None),
            Section::NotPlaced => (
                module
                    .description
                    .as_deref()
                    .map(first_sentence)
                    .unwrap_or_default(),
                None,
            ),
        };
        Self {
            id: SharedString::from(format!("opt-modules-{}", module.module_type)),
            tile: Tile::Module(module.module_type.clone()),
            title: module.label.clone(),
            meta,
            changed,
            target: Object::module_type(module.module_type.clone()),
        }
    }
}

impl Shell {
    /// The `Find a module` field of the list, created with the page: typing narrows the list on the
    /// name; `Esc` empties it, and goes up from an empty one.
    pub(crate) fn opt_find_field(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Entity<TextInput> {
        if let Some(find) = self.carve.options.find.clone() {
            return find;
        }
        let find = cx.new(|cx| TextInput::new(cx).with_placeholder(FIND_PLACEHOLDER));
        cx.subscribe_in(
            &find,
            window,
            |this, input, event: &TextInputEvent, _, cx| match event {
                TextInputEvent::Changed => cx.notify(),
                TextInputEvent::Submitted => {}
                TextInputEvent::Cancelled => {
                    if input.read(cx).value().is_empty() {
                        if !this.carve_escape(cx) {
                            this.leave_carve(cx);
                        }
                    } else {
                        input.update(cx, |input, cx| input.set_value_at_start("", cx));
                        cx.notify();
                    }
                }
            },
        )
        .detach();
        self.carve.options.find = Some(find.clone());
        find
    }

    /// `Modules`: the page of the module types (see the module documentation).
    pub(super) fn opt_modules_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let find = self.opt_find_field(window, cx);
        let query = find.read(cx).value().to_owned();
        let draft = self.settings.config().draft();
        let catalog = modules_list::catalog(
            self.settings.registry(),
            self.settings.config_schema(),
            draft,
        );
        let list = modules_list::modules_list(draft, &catalog, &query);
        let searching = !query.trim().is_empty();

        let mut column: Vec<AnyElement> = vec![div().w_full().child(find).into_any_element()];
        // What all the modules share is a page of its own; a search is for the types.
        if !searching {
            column.push(self.opt_list_row(
                t,
                ListRow {
                    id: SharedString::from("opt-modules-shared"),
                    tile: Tile::Icon(Icon::NavPackage),
                    title: Object::AllModules.label(&|_| None),
                    meta: SHARED_META.to_owned(),
                    changed: None,
                    target: Object::AllModules,
                },
                cx,
            ));
        }
        for (section, title, modules) in [
            (Section::OnDesktop, "On desktop", &list.on_desktop),
            (Section::InStandby, "Off", &list.in_standby),
            (Section::NotPlaced, "Not placed", &list.not_placed),
        ] {
            if modules.is_empty() {
                continue;
            }
            let add = (section == Section::OnDesktop).then(|| {
                let entity = cx.entity();
                super::add::plus("opt-modules-add", "Add an object or a module").on_click(
                    move |window, cx| {
                        entity.update(cx, |shell, cx| {
                            shell.opt_open_add(Object::Modules, window, cx);
                        });
                    },
                )
            });
            column.push(Self::opt_section_head(t, title, add));
            let rows: Vec<AnyElement> = modules
                .iter()
                .map(|module| self.opt_list_row(t, ListRow::of(module, section), cx))
                .collect();
            column.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(t.spacing.xs))
                    .children(rows)
                    .into_any_element(),
            );
        }
        if list.is_empty() {
            column.push(super::muted_note(
                t,
                &format!("No module matches \u{201c}{}\u{201d}.", query.trim()),
            ));
        }
        div()
            .id("carve-options")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .children(column)
            .into_any_element()
    }

    /// The title of a section, with the action at the end of its line when it has one.
    fn opt_section_head(t: &Tokens, title: &str, action: Option<impl IntoElement>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(t.spacing.sm))
            .pt(px(t.spacing.sm))
            .child(
                div()
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_muted)
                    .child(SharedString::from(title.to_owned())),
            )
            .children(action)
            .into_any_element()
    }

    /// One row of the list: the tile, the name, the line under it, and the cost of a changed default.
    fn opt_list_row(&mut self, t: &Tokens, row: ListRow, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let c = &t.colors;
        let target = row.target.clone();
        let tile = match row.tile {
            Tile::Module(module_type) => svg()
                .path(crate::module_art::path(&module_type))
                .size(px(t.spacing.xl))
                .flex_none()
                .text_color(mix_hsla(c.accent_text, 72., c.text_muted))
                .into_any_element(),
            Tile::Icon(glyph) => icon(glyph, px(t.spacing.xl))
                .flex_none()
                .text_color(mix_hsla(c.accent_text, 72., c.text_muted))
                .into_any_element(),
        };
        loof_gpui_kit::focus::activatable_row(
            div()
                .id(row.id)
                .flex()
                .items_center()
                .gap(px(t.spacing.md))
                .px(px(t.spacing.md))
                .py(px(t.spacing.sm))
                .border_1()
                .border_color(c.control_border_rest)
                .rounded(px(t.radii.md))
                .bg(c.surface)
                .hover(|row| row.border_color(c.control_border_hover).bg(c.raised)),
            t,
            move |_, cx| {
                let target = target.clone();
                entity.update(cx, |shell, cx| shell.carve_select(target, cx));
            },
        )
        .child(
            div()
                .flex_none()
                .size(px(t.spacing.xl + t.spacing.sm))
                .flex()
                .items_center()
                .justify_center()
                .child(tile),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .ellipsis()
                        .text_size(px(t.typography.small))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_strong)
                        .child(SharedString::from(row.title)),
                )
                .child(
                    div()
                        .flex()
                        .text_size(px(t.typography.caption))
                        .child(
                            div()
                                .min_w_0()
                                .ellipsis()
                                .text_color(c.text_muted)
                                .child(SharedString::from(row.meta)),
                        )
                        .children(row.changed.map(|changed| {
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(c.accent_text)
                                .child(SharedString::from(format!(" \u{b7} {changed}")))
                        })),
                ),
        )
        .into_any_element()
    }

    /// Under the scope tool, on a type's defaults: how many values differ from the product's, and
    /// `Restore gloof's defaults`. `None` where the rows are not defaults.
    pub(super) fn opt_restore_row(
        &mut self,
        t: &Tokens,
        plan: &OptionsPlan,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if plan.scope != Scope::All {
            return None;
        }
        let target = plan.target.clone()?;
        let what = match &target {
            Target::TypeDefaults(kind) => format!("every {}", kind.singular()),
            Target::ModuleDefaults(module_type) => {
                format!(
                    "every {}",
                    loof_settings_model::carve::module_noun(&self.obj_module_label(module_type))
                )
            }
            _ => return None,
        };
        let changed = plan
            .fields()
            .filter(|row| row.field.differs_from_inherited())
            .count();
        let armed = self.carve.options.restore_armed.as_ref() == Some(&target);
        let entity = cx.entity();
        let button = Button::new(
            "opt-restore-defaults",
            if armed {
                "Press again to restore"
            } else {
                "Restore gloof's defaults"
            },
        )
        .small()
        .icon(Icon::Undo)
        .disabled(changed == 0)
        .tooltip(format!(
            "Forget the values set here: {what} uses gloof's defaults again"
        ))
        .on_click(move |_, cx| {
            let target = target.clone();
            entity.update(cx, |shell, cx| shell.opt_restore_defaults(target, cx));
        });
        let button = if armed {
            button.danger()
        } else {
            button.ghost()
        };
        let status = match changed {
            0 => "gloof's defaults".to_owned(),
            1 => "1 value changed".to_owned(),
            many => format!("{many} values changed"),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(t.spacing.sm))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ellipsis()
                        .text_size(px(t.typography.caption))
                        .text_color(t.colors.text_muted)
                        .child(SharedString::from(status)),
                )
                .child(button)
                .into_any_element(),
        )
    }

    /// `Restore gloof's defaults`: the first press arms it, the second forgets the values written
    /// for the whole type. One step of the draft.
    pub(crate) fn opt_restore_defaults(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.carve.options.restore_armed.as_ref() != Some(&target) {
            self.carve.options.restore_armed = Some(target);
            self.opt_disarm_later(cx);
            cx.notify();
            return;
        }
        self.carve.options.restore_armed = None;
        match target {
            Target::TypeDefaults(kind) => self.obj_edit_config(
                |config, baseline| objects::restore_defaults(config, baseline, kind),
                cx,
            ),
            Target::ModuleDefaults(module_type) => self.obj_edit_config(
                |config, baseline| objects::restore_module_defaults(config, baseline, &module_type),
                cx,
            ),
            _ => cx.notify(),
        }
    }

    /// An armed button goes back to rest after a moment, unless another press armed it again.
    pub(super) fn opt_disarm_later(&mut self, cx: &mut Context<Self>) {
        let generation = self.carve.options.arm_generation + 1;
        self.carve.options.arm_generation = generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DISARM_AFTER).await;
            let _ = this.update(cx, |shell, cx| {
                if shell.carve.options.arm_generation == generation {
                    shell.opt_ui(cx, |ui| {
                        ui.armed = None;
                        ui.restore_armed = None;
                    });
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(changed: usize, description: Option<&str>) -> ListedModule {
        ListedModule {
            module_type: "datetime".to_owned(),
            label: "Date & time".to_owned(),
            description: description.map(str::to_owned),
            changed,
            objects: vec!["dock-right".to_owned(), "main".to_owned()],
        }
    }

    #[test]
    fn a_type_on_the_desktop_says_its_objects_then_its_changed_defaults() {
        let row = ListRow::of(&listed(2, Some("Local time.")), Section::OnDesktop);
        assert_eq!(row.meta, "dock-right, main");
        assert_eq!(row.changed.as_deref(), Some("2 values changed"));
        assert_eq!(row.target, Object::module_type("datetime"));
        assert_eq!(row.id.as_ref(), "opt-modules-datetime");
        // Product values say nothing.
        assert_eq!(
            ListRow::of(&listed(0, None), Section::OnDesktop).changed,
            None
        );
    }

    #[test]
    fn a_type_in_standby_says_its_objects_and_one_not_placed_its_help() {
        let standby = ListRow::of(&listed(3, Some("Local time.")), Section::InStandby);
        assert_eq!(standby.meta, "dock-right, main");
        assert_eq!(standby.changed, None);
        let free = ListRow::of(
            &ListedModule {
                objects: Vec::new(),
                ..listed(3, Some("Local time. More help."))
            },
            Section::NotPlaced,
        );
        assert_eq!(free.meta, "Local time.");
        assert_eq!(free.changed, None);
        assert_eq!(
            ListRow::of(&listed(0, None), Section::NotPlaced).meta,
            "",
            "a type with no help has an empty line"
        );
    }
}

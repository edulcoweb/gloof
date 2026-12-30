//! The configuration in Carve: the page of a Bar, a Dock or a
//! module ([`page`]), the `Options` face of what keeps one (the Launcher, an Effect, the list
//! of the modules) and the `Add` tool.
//!
//! The shell calls [`render`] with the [`Selection`] it holds for a face, and
//! [`Shell::opt_object_page`] for the page of an object. What they show and where a write goes is
//! the model's ([`loof_settings_model::options`], [`loof_settings_model::object_page`]); this module
//! only paints it, with the controls of the Objects pages ([`Shell::obj_field_control`]) in a
//! compact row ([`rows`]).
//!
//! ```text
//! Edge ?   ↻                             [ tiles ]      rows by section, ◐ live / ↻ restart
//! ...
//! ─────────────────────────────────────────────────────
//! Modules                                         + Add   the band, fixed above the foot, on
//! START     [Start menu]                                  `Look` too: one line per zone,
//! CENTER    [Applications] [Separator]                     sideways when it is long
//! END       [Battery] [Clock]
//! ```
//!
//! | File | Content |
//! | --- | --- |
//! | `page.rs` | the page of an object: its sections, behaviour and appearance together |
//! | `rows.rs` | the compact row and the section |
//! | `scope.rs` | the one scope of the page of an object, its row under the header |
//! | `module.rs` | the band of the modules of an object (its `STANDBY` line), the banner of a module or an object in standby |
//! | `strip.rs` | where the band shows, its height, how a change of its chips moves |
//! | `chip_menu.rs` | the menu of a chip of the band and of a row of the root, where they are; the keyboard of every menu of an object |
//! | `weather.rs` | the place of a Weather Module: search, `Use my location` |
//! | `launcher.rs` | the Launcher, an object of Carve with no Theme node |
//! | `effect.rs` | the page of an Effect: its level, its scope, its situations and its settings |
//! | `actions.rs` | `⋯`, on the title line of an object's page: Rename…, Duplicate, Turn off, Turn on, Remove, Manage applications… |
//! | `defaults.rs` | `Modules`, the list page of the module types, `Restore gloof's defaults` |
//! | `../add.rs` | `Add`: the one popup, from the `+` of `Objects`, of `On desktop` and of an object's `Modules` |
//!
//! The view state the model does not carry (the open menu, the Add popup, the search and rename
//! fields) is [`Ui`], the `options` field of [`crate::carve::State`]: it lives
//! with the window, like the selection. Nothing here reads the viewport; every size comes from the
//! kit tokens.
//!
//! # The selection
//!
//! Choosing a module inside the face changes the selection the shell holds: [`Shell::carve_select`]
//! is the one place that does it, on the [`Selection`] of the shell's `CarveSession`.

mod actions;
pub(crate) use actions::{DUPLICATE_ICON, InstanceAct, InstanceMenu, confirms, has_actions};
#[path = "../add.rs"]
pub(crate) mod add;
mod chip_menu;
pub(crate) use chip_menu::{MenuFocus, MenuKey, OBJECT_ENTRIES, menu_key, menu_panel};
mod defaults;
pub(crate) mod demo;
mod desktop;
pub(crate) mod effect;
mod effect_part;
mod launcher;
mod module;
pub(crate) use module::{STANDBY_OPACITY, chip_key};
pub(crate) mod page;
pub(crate) mod realtest;
pub(crate) mod rows;
mod scope;
pub(crate) use scope::current as scope_of;
pub(crate) use scope::object_scope;
pub(crate) mod selftest;
pub(crate) mod strip;
mod weather;

use gpui::{AnyElement, Context, Entity, IntoElement, SharedString, Window, div, prelude::*, px};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::text_input::TextInput;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, NameError};
use loof_settings_model::options::Target;

use crate::app::Shell;

/// The words of the empty states and of the notices.
const NEW_OBJECT_NOTE: &str = "New \u{b7} appears when you save";

/// What the face keeps between two frames and the model does not carry.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ui {
    /// The `⋯` menu is open.
    pub menu: bool,
    /// The focus of the `⋯`: its menu gives it back when the keyboard closes it.
    pub more_focus: Option<gpui::FocusHandle>,
    /// The entries of the open `⋯` menu, for the arrows.
    pub menu_focus: chip_menu::MenuFocus,
    /// Enter or Space opened the `⋯` menu: its first entry takes the focus once the key is up.
    pub more_focus_on_release: bool,
    /// The menu of a row of the root: the `⋯` of an object, where it is listed.
    pub row_menu: Option<chip_menu::RowMenu>,
    /// The focus of each object row of the root, by its object.
    pub row_focus: std::collections::HashMap<Object, gpui::FocusHandle>,
    /// The band of the modules: the focus and the scroll of its chips, its motion, a chip's menu.
    pub band: strip::Band,
    /// The pointer is on `⋯`: a press there is its own click, not one outside the menu.
    pub more_hovered: bool,
    /// The object whose `Remove` is armed: a second press removes it.
    pub armed: Option<Object>,
    /// When it was armed: a second press within a double click's time is not a second press.
    pub armed_at: Option<std::time::Instant>,
    /// The defaults whose `Restore gloof's defaults` is armed: a second press restores them.
    pub restore_armed: Option<Target>,
    /// Bumped by every arming, so that an old timer does not disarm a new one.
    pub arm_generation: u64,
    /// The rename field, while it is open.
    pub rename: Option<Rename>,
    /// The Add popup, for the object it was opened on: the root or the list of the modules for every
    /// object and module, an instance or a module in it for what that object takes.
    pub add: Option<Object>,
    /// `Add a module` of the right-click menu of the desktop: the Add popup of this object
    /// opens with the next frame of the editor, once the window shows its page.
    pub add_pending: Option<Object>,
    /// The focus handles of the rows of the Add popup, kept from one frame to the next.
    pub rows: Vec<gpui::FocusHandle>,
    /// The search field of the Add popup, created with the first one.
    pub search: Option<Entity<TextInput>>,
    /// The panel of the Add popup, so that `Tab` stays in it.
    pub panel: Option<gpui::FocusHandle>,
    /// `Add a module`: the module whose detail is open.
    pub add_detail: Option<String>,
    /// The object the detail places on, when it is not the one it proposes.
    pub add_to: Option<(ObjectKind, String)>,
    /// The zone of a Bar the detail places in, when it is not the one it proposes.
    pub add_zone: Option<loof_settings_model::objects::Zone>,
    /// The focus of `Place on …`: `Enter` on a row gives it the keyboard.
    pub add_place: Option<gpui::FocusHandle>,
    /// The keyboard goes to `Place on …` (`Some(true)`) or back to the row of this module
    /// (`Some(false)`) with the next frame.
    pub add_focus: Option<(String, bool)>,
    /// A row (or `Drag to place`) pressed and not yet dragged: its module type and where the button
    /// went down, in the window's pixels.
    pub add_press: Option<(String, (f32, f32))>,
    /// The full window folded to the column for a carry: it comes back when the carry ends.
    pub add_folded: bool,
    /// The `Find a module` field of the list of the modules, created with the page.
    pub find: Option<Entity<TextInput>>,
    /// The place of a Weather Module.
    pub weather: weather::Ui,
    /// The situation unfolded on the page of an Effect.
    pub effect_open: Option<String>,
    /// The page of Popup motion: its tab, its component, its modal.
    pub motion: crate::effects::popup_motion::Ui,
}

/// The rename field of `⋯ › Rename`.
#[derive(Clone, Debug)]
pub(crate) struct Rename {
    pub input: Entity<TextInput>,
    pub error: Option<NameError>,
    pub kind: ObjectKind,
    pub name: String,
}

impl Shell {
    /// The selection of Carve, the one the shell renders from.
    pub(crate) fn carve_selection(&self) -> Selection {
        self.carve.selection().clone()
    }

    /// Selects `object` in Carve (a module the face just added or moved, an object it created, the
    /// parent it goes back to): the face is kept, the Theme part is dropped
    /// ([`Selection::select_object`]), so the breadcrumb of the shell follows. The `⋯` menu, the
    /// rename field and the Add popup belong to the object left: they close.
    pub(crate) fn carve_select(&mut self, object: Object, cx: &mut Context<Self>) {
        self.carve.selection_mut().select_object(object);
        self.carve.options.menu = false;
        self.carve.options.armed = None;
        self.carve.options.armed_at = None;
        self.carve.options.restore_armed = None;
        self.carve.options.rename = None;
        self.carve.options.add = None;
        // `Add a module` closes with the page it was on.
        self.carve.options.add_detail = None;
        self.carve.options.add_press = None;
        self.carve.options.band.menu = None;
        self.carve.options.row_menu = None;
        cx.notify();
    }

    /// Whatever moved the selection (a click, a crumb, Pick, the history), nothing stays armed for
    /// the object left: called with every frame of Carve.
    pub(crate) fn opt_disarm_on_change(&mut self) {
        let current = self.carve.selection().object().clone();
        let options = &mut self.carve.options;
        // The menu of a chip belongs to the page of its instance.
        if options
            .band
            .menu
            .as_ref()
            .is_some_and(|menu| !module::is_of(&menu.module, &current))
        {
            options.band.menu = None;
        }
        // The menu of a row belongs to the root.
        if options.row_menu.is_some() && current != Object::Root {
            options.row_menu = None;
        }
        // A `Remove` armed in the menu of a chip is that module's, on the page of its instance; in
        // the menu of a row, that object's, on the root.
        let in_chip_menu = |armed: &Object| {
            options
                .band
                .menu
                .as_ref()
                .is_some_and(|menu| menu.module == *armed)
                || options
                    .row_menu
                    .as_ref()
                    .is_some_and(|menu| menu.object == *armed)
        };
        if options
            .armed
            .as_ref()
            .is_some_and(|armed| *armed != current && !in_chip_menu(armed))
        {
            options.armed = None;
            options.armed_at = None;
            options.menu = false;
        }
    }

    /// The band of the modules of the selection, in the `Modules` of the page of an instance.
    /// `None` anywhere else, or when the object is gone.
    pub(crate) fn opt_band(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        (strip::shows_on(selection) && !self.opt_is_gone(selection.object()))
            .then(|| self.opt_modules_strip(t, selection.object(), window, cx))
            .flatten()
    }

    /// Changes the state of the face and redraws.
    pub(super) fn opt_ui(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Ui)) {
        change(&mut self.carve.options);
        cx.notify();
    }
}

/// The face for `selection`. Called by the shell where the `Options` face of the object goes.
pub(crate) fn render(
    shell: &mut Shell,
    selection: &Selection,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let t = tokens(cx);
    if shell.settings.registry().params().is_empty() {
        return muted_note(&t, "Connect to the running core to edit the options.");
    }
    let object = selection.object();
    match object {
        Object::Launcher => shell.opt_launcher(&t, cx),
        Object::Effect { id } => shell.opt_effect(&t, id, cx),
        Object::Effects => shell.opt_effects_page(&t, cx),
        // The root is the Look face's page: nothing of the Options face is its own.
        Object::Root => div().into_any_element(),
        // The list of the module types: their defaults are the types' own. A page with no tabs, so
        // the shell draws it whatever the face.
        Object::Modules => shell.opt_modules_page(&t, window, cx),
        // The old management of the composition is `All settings › Layers`: the body of the
        // editor opens it before any face is drawn.
        Object::Composition => div().into_any_element(),
        // The popups and what all the modules share have no `Options`.
        Object::Popups | Object::AllModules => muted_note(
            &t,
            "No options of its own. Select a module to configure it.",
        ),
        // A Bar, a Dock, a module and their « all » pages are one page.
        _ => shell.opt_object_page(&t, selection, window, cx),
    }
}

pub(super) fn muted_note(t: &Tokens, text: &str) -> AnyElement {
    div()
        .text_size(px(t.typography.small))
        .text_color(t.colors.text_muted)
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// A short, stable slug of the place the rows write: the identifier prefix of the rows (and of
/// their text fields), so that two places never share a field.
pub(crate) fn target_slug(target: &Target) -> String {
    match target {
        Target::Instance(kind, name) => format!("opt-{}-{name}", kind.type_key()),
        Target::TypeDefaults(kind) => format!("opt-defaults-{}", kind.type_key()),
        Target::ModuleDefaults(module_type) => format!("opt-module-{module_type}"),
        Target::KindModuleDefaults { kind, module_type } => {
            format!("opt-kind-module-{}-{module_type}", kind.type_key())
        }
        Target::Occurrence {
            kind,
            name,
            zone,
            index,
        } => format!("opt-occ-{}-{name}-{}-{index}", kind.type_key(), zone.key()),
    }
}

impl Shell {
    /// The object (or its parent) is no longer in the draft: a Discard, a rename elsewhere.
    fn opt_is_gone(&self, object: &Object) -> bool {
        let config = self.settings.config().draft();
        match object {
            Object::Instance { kind, name } => {
                objects::find_instance(config, *kind, name).is_none()
            }
            Object::Module { kind, instance, .. } => {
                objects::find_instance(config, *kind, instance).is_none()
            }
            _ => false,
        }
    }

    fn opt_gone_note(&mut self, t: &Tokens, object: &Object, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let text = match object.kind() {
            Some(kind) => format!("This {} no longer exists.", kind.singular()),
            None => "This object no longer exists.".to_owned(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.sm))
            .child(muted_note(t, &text))
            .child(div().flex().child(
                Button::new("opt-gone-back", "Back to the objects").on_click(move |_, cx| {
                    entity.update(cx, |shell, cx| shell.carve_select(Object::Root, cx));
                }),
            ))
            .into_any_element()
    }

    /// `New · appears when you save` on an object the draft added: it has no live preview, and the
    /// Save relaunches the Bars and Docks alone, not the shell.
    fn opt_new_note(&self, t: &Tokens, object: &Object) -> Option<AnyElement> {
        let Object::Instance { kind, name } = object else {
            return None;
        };
        let saved = objects::find_instance(self.settings.config().baseline(), *kind, name);
        saved.is_none().then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(t.radii.control))
                .bg(t.colors.raised)
                .text_size(px(t.typography.small))
                .text_color(t.colors.text)
                .child(SharedString::from(NEW_OBJECT_NOTE))
                .into_any_element()
        })
    }

    /// The `⋯` of `object`, if it has actions: a bordered icon button, `height` tall (that of
    /// the faces it ends; `None`: a compact control, on the fixed line of an Effect), its tooltip
    /// naming its target. Its menu hangs under it, right edge on right edge, painted above all.
    /// Enter or Space opens it with the focus on its first entry.
    pub(crate) fn opt_more(
        &mut self,
        t: &Tokens,
        object: &Object,
        height: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !actions::has_actions(object) {
            return None;
        }
        let state = self.carve.options.clone();
        let open = state.menu;
        let handle = self
            .carve
            .options
            .more_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let tooltip = actions::more_tooltip(&self.opt_more_name(object));
        let mut button = Button::icon_button("opt-more", Icon::More)
            .small()
            .selected(open)
            .tooltip(tooltip)
            .focus_handle(handle);
        if let Some(height) = height {
            button = button.height(height);
        }
        let menu = open
            .then(|| self.opt_menu(t, &state, object, cx))
            .flatten()
            .map(|panel| {
                div().absolute().top_full().right_0().size_0().child(
                    gpui::deferred(
                        gpui::anchored()
                            .anchor(gpui::Corner::TopRight)
                            .offset(gpui::point(px(0.), px(t.spacing.xs)))
                            .snap_to_window_with_margin(px(8.))
                            .child(panel),
                    )
                    .with_priority(4),
                )
            });
        let hover = cx.listener(|shell: &mut Self, hovered: &bool, _, _| {
            shell.carve.options.more_hovered = *hovered;
        });
        Some(
            div()
                .id("opt-more-slot")
                .flex_none()
                .on_hover(hover)
                // The pointer toggles it; the keyboard opens it with the focus inside.
                .on_click(cx.listener(|shell, _, window, cx| {
                    if shell.carve.options.menu {
                        shell.opt_close_more(false, window, cx);
                    } else {
                        shell.opt_open_more(window, cx);
                    }
                }))
                .on_key_down(
                    cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                        shell.opt_more_key(event, window, cx);
                    }),
                )
                .on_key_up(cx.listener(|shell, event: &gpui::KeyUpEvent, window, cx| {
                    shell.opt_more_key_up(event, window, cx);
                }))
                .child(button)
                .children(menu)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_of_two_places_never_share_an_identifier() {
        let slugs = [
            target_slug(&Target::Instance(ObjectKind::Dock, "main".into())),
            target_slug(&Target::Instance(ObjectKind::StatusBar, "main".into())),
            target_slug(&Target::TypeDefaults(ObjectKind::Dock)),
            target_slug(&Target::ModuleDefaults("battery".into())),
            target_slug(&Target::Occurrence {
                kind: ObjectKind::Dock,
                name: "main".into(),
                zone: objects::Zone::End,
                index: 0,
            }),
            target_slug(&Target::Occurrence {
                kind: ObjectKind::Dock,
                name: "main".into(),
                zone: objects::Zone::End,
                index: 1,
            }),
        ];
        let mut sorted = slugs.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), slugs.len(), "{slugs:?}");
    }

    #[test]
    fn an_object_goes_by_its_type_and_its_name() {
        // The title never shows the internal word for a Status bar or a Dock.
        assert_eq!(ObjectKind::Dock.singular(), "Dock");
        assert_eq!(ObjectKind::StatusBar.singular(), "Bar");
    }
}

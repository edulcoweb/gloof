//! The window of a real row: the rows of the pages are targets, one window opens on
//! the one that was clicked, and its actions are carried out here.
//!
//! ```text
//! a page draws its rows      row_target(...)        registers  RowSource   (id → what to rebuild)
//! the page draws its pane    row_window_page_pane   reads      RowSource → model → RowWindow
//! an action of the window    row_window_run         carries out BlockAct on the open row's source
//! ```
//!
//! A row at rest says nothing but its name and its one sign; its [`RowWindow`] is built from its
//! [`RowSource`], by the pane or by the floating window, only while it is shown. A source is a
//! place and a key: the rows themselves are not kept.
//!
//! # Navigation
//!
//! `Open in Panel`, `Open Shared background` and the like go through the entry points `Open in…`
//! already had: [`Shell::page_arrive`] then [`Shell::look_goto`] (or [`Shell::page_open_in`]). Each
//! of them tells [`Shell::row_window_follow`] the row it leads to, so that the window follows it:
//! once the destination page is drawn, [`Shell::row_window_sync`] opens the window on that row, in
//! the form in use. That is the only place a history will have to hook into.
//!
//! # Cost
//!
//! A row registers its source once per frame: one small struct (a place, a key) and the sign it
//! computes from the mark it already had. Nothing of a window is built until one is shown.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Window, div};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::inherit_mark::MarkAct;
use loof_settings_model::object_page::page_label;
use loof_settings_model::objects::Field;
use loof_settings_model::options::Target;
use loof_settings_model::row_window::{
    BlockAct, EffectRowParts, RowState, RowWindow, effect_row_window,
};
use loof_settings_model::theme_editor::look::{RowModel, build_row, build_veil_row};

use super::{RowRun, RowSpec};
use crate::app::Shell;
use crate::section::Row;

/// What carries out the actions of a [`RowSource::Marked`] window.
pub(crate) type MarkRun = Rc<dyn Fn(&mut Shell, &MarkAct, &mut Context<Shell>)>;

/// What carries out `Undo` of a [`RowSource::Marked`] window: the line goes back to its saved value.
pub(crate) type UndoRun = Rc<dyn Fn(&mut Shell, &mut Context<Shell>)>;

/// What a row's window is rebuilt from.
#[derive(Clone)]
pub(crate) enum RowSource {
    /// A configuration row: the place it writes and its key.
    Config { target: Target, key: String },
    /// A Theme row on the page of `selection`: its id and the Theme keys it stands for.
    Look {
        selection: Selection,
        id: String,
        keys: Vec<String>,
    },
    /// A row of an Effect (`param` is `None` for its `Enabled`) at the Effect (`surface` `None`) or
    /// at a surface that overrides it: what its window says, as it was when the row was drawn.
    Effect {
        parts: EffectRowParts,
        effect: String,
        param: Option<String>,
        surface: Option<String>,
    },
    /// A `launcher.*` parameter.
    Launcher { id: String },
    /// A line that is no row of the model (`Icons`, a deviation `On desktop`): its window was built
    /// from its mark when it was drawn, and `run` carries out the actions of that mark.
    Marked {
        window: RowWindow,
        run: MarkRun,
        /// `None` for a line whose window never says a change not saved yet.
        undo: Option<UndoRun>,
    },
}

/// What the Settings window keeps of the windows of real rows.
#[derive(Default)]
pub(crate) struct RowSources {
    /// The rows drawn since the page last changed, by the id of their target.
    sources: HashMap<SharedString, RowSource>,
    /// The page the open window belongs to; another page closes it.
    page: Option<String>,
    /// The row the last navigation led to: the window opens on it once its page is drawn.
    follow: Option<SharedString>,
}

impl RowSources {
    /// Registers the source of the window of `All settings`.
    pub(super) fn sources_insert(&mut self, id: SharedString, source: RowSource) {
        self.sources.insert(id, source);
    }

    /// The page being drawn is `page`: another page than the last one closes the window and forgets
    /// its rows, and the row a navigation led to opens its window, pinned.
    fn sync(&mut self, page: String, machine: &mut super::Machine) {
        if self.page.as_deref() != Some(page.as_str()) {
            self.page = Some(page);
            self.sources.clear();
            machine.close();
        }
        if let Some(id) = self.follow.take() {
            machine.open_pinned(id);
        }
    }
}

/// The id of the target of a configuration row.
pub(crate) fn config_row_id(target: &Target, key: &str) -> SharedString {
    SharedString::from(format!(
        "rw-cfg-{}-{key}",
        crate::carve::options::target_slug(target)
    ))
}

/// The id of the target of a Theme row.
pub(crate) fn look_row_id(id: &str) -> SharedString {
    SharedString::from(format!("rw-look-{id}"))
}

/// The page, as the window of a row sees it: another one closes the window.
fn page_key(shell: &Shell) -> String {
    // The page of a Dock or a Bar takes the scope its object says once it is drawn: a
    // selection that arrives at the other one (`Open in …`, the history) is the same page, and the
    // window a link opened on it stays.
    let mut selection = shell.carve.selection().clone();
    if let Some(scope) = crate::carve::options::object_scope(selection.object()) {
        selection.set_scope(scope);
    }
    format!(
        "{:?}|{}|{}",
        selection,
        shell.carve.library,
        shell.all_is_open()
    )
}

impl Shell {
    /// Once a frame, before a page is drawn: the window goes with its page, and the row a navigation
    /// led to gets it.
    pub(crate) fn row_window_sync(&mut self) {
        let page = page_key(self);
        self.row_window
            .rows
            .sync(page, &mut self.row_window.machine);
    }

    /// [`Self::row_window_sync`] for a page outside the editor (System, Updates), which `page`
    /// names: the lines that say what they are have their window there too.
    pub(crate) fn row_window_sync_page(&mut self, page: String) {
        self.row_window
            .rows
            .sync(page, &mut self.row_window.machine);
    }

    /// A line of a page outside the editor. One that says what it is (`about`) has its name for a
    /// target, whose window says it under `crumb`, the place of the line: no line keeps a `?`
    /// beside its name.
    pub(crate) fn page_row(
        &mut self,
        t: &Tokens,
        mut row: Row,
        crumb: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(about) = row.about.clone() {
            let id = SharedString::from(format!("rw-page-{}", row.id));
            let name = row.label.to_string();
            row.name = Some(self.plain_row_target(t, id, name, crumb, &about, cx));
        }
        row.render(t)
    }

    /// A navigation led to the row `id`: its window opens once its page is drawn.
    pub(crate) fn row_window_follow(&mut self, id: SharedString) {
        self.row_window.rows.follow = Some(id);
    }

    /// The window of the row whose target is `id`, rebuilt from the model.
    pub(crate) fn row_window_of(&self, id: &str) -> Option<RowWindow> {
        match self.row_window.rows.sources.get(id)? {
            RowSource::Config { target, key } => {
                let field = self
                    .settings
                    .option_fields(target)
                    .into_iter()
                    .find(|field| &field.key == key)?;
                let keepers = self.settings.config_keepers(target);
                let crumb = format!("{} › Options", self.settings.config_level_name(target));
                Some(
                    self.settings
                        .config_row_window(target, &field, &keepers, crumb),
                )
            }
            RowSource::Look {
                selection,
                id,
                keys,
            } => self.look_source_window(selection, id, keys),
            RowSource::Effect { parts, .. } => Some(effect_row_window(parts.clone())),
            RowSource::Marked { window, .. } => Some(window.clone()),
            RowSource::Launcher { id } => self
                .settings
                .launcher_row_window(id, "Launcher › Options")
                .ok(),
        }
    }

    /// The window of the Theme row `id` (its keys `keys`) on the page of `selection`.
    fn look_source_window(
        &self,
        selection: &Selection,
        id: &str,
        keys: &[String],
    ) -> Option<RowWindow> {
        let input = self.settings.look_input_at(selection);
        let row = build_veil_row(&input, id).or_else(|| build_row(&input, id))?;
        drop(input);
        let level = self.settings.look_level_name(selection);
        let crumb = match selection.object() {
            Object::Popups => format!("Popups › {level}"),
            _ => format!("{level} › Appearance"),
        };
        Some(self.settings.look_row_window(selection, &row, keys, crumb))
    }

    /// The keys the Theme row `id` stands for on the page being edited.
    fn look_keys_of_setting(&self, id: &str) -> Option<Vec<String>> {
        let input = self.settings.look_input_at(self.carve.selection());
        let row = build_veil_row(&input, id).or_else(|| build_row(&input, id))?;
        drop(input);
        Some(self.look_row_keys(&row))
    }

    /// The window of the Theme setting `id` on the page being edited, as its target builds it,
    /// whether the page draws the row or keeps its part folded (the in-process test reads it).
    pub(crate) fn look_window_of_setting(&self, id: &str) -> Option<RowWindow> {
        let keys = self.look_keys_of_setting(id)?;
        self.look_source_window(self.carve.selection(), id, &keys)
    }

    /// An action of the window of the Theme setting `id` on the page being edited, carried out as
    /// a press on it is (the in-process test).
    pub(crate) fn look_window_act(&mut self, id: &str, act: &BlockAct, cx: &mut Context<Self>) {
        let Some(keys) = self.look_keys_of_setting(id) else {
            return;
        };
        let selection = self.carve.selection().clone();
        self.look_row_act(&selection, id, &keys, act, cx);
    }

    /// The target of an Effect row: `parts` is what its window says, drawn with the row.
    pub(crate) fn effect_row_target(
        &mut self,
        t: &Tokens,
        parts: EffectRowParts,
        effect: &str,
        param: Option<&str>,
        surface: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!(
            "rw-effect-{effect}-{}-{}",
            param.unwrap_or("enabled"),
            surface.unwrap_or("common")
        ));
        let sign = effect_row_window(parts.clone()).sign();
        let name = parts.name.clone();
        self.row_window.rows.sources.insert(
            id.clone(),
            RowSource::Effect {
                parts,
                effect: effect.to_owned(),
                param: param.map(str::to_owned),
                surface: surface.map(str::to_owned),
            },
        );
        self.real_row_target(t, id, name, sign, cx)
    }

    /// The target of a line whose window is `window` and whose mark's actions `run` carries out.
    pub(crate) fn marked_row_target(
        &mut self,
        t: &Tokens,
        id: SharedString,
        window: RowWindow,
        run: MarkRun,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.marked_row_target_with_undo(t, id, window, run, None, cx)
    }

    /// The target of a line that is no setting (the place of a Bar, the history of the Launcher):
    /// its name opens a window that says what the line is, `description`, and nothing else. No
    /// line of a page keeps a `?` beside its name.
    pub(crate) fn plain_row_target(
        &mut self,
        t: &Tokens,
        id: SharedString,
        name: impl Into<String>,
        crumb: impl Into<String>,
        description: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let window = RowWindow::new(name, crumb, Some(description.to_owned()), None, Vec::new());
        self.marked_row_target(t, id, window, Rc::new(|_, _, _| {}), cx)
    }

    /// [`Self::marked_row_target`] for a line whose window may say a change not saved yet: `undo`
    /// carries out its `Undo`.
    pub(crate) fn marked_row_target_with_undo(
        &mut self,
        t: &Tokens,
        id: SharedString,
        window: RowWindow,
        run: MarkRun,
        undo: Option<UndoRun>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (name, sign) = (window.name.clone(), window.sign());
        self.row_window
            .rows
            .sources
            .insert(id.clone(), RowSource::Marked { window, run, undo });
        self.real_row_target(t, id, name, sign, cx)
    }

    /// The target of the Launcher parameter `param`.
    pub(crate) fn launcher_row_target(
        &mut self,
        t: &Tokens,
        param: &str,
        name: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(format!("rw-launcher-{param}"));
        let sign = self
            .settings
            .launcher_row_window(param, "")
            .ok()
            .and_then(|window| window.sign());
        self.row_window.rows.sources.insert(
            id.clone(),
            RowSource::Launcher {
                id: param.to_owned(),
            },
        );
        self.real_row_target(t, id, name, sign, cx)
    }

    /// The target of the configuration row `field` at `target`: its name and its one sign, whose
    /// window opens on a click.
    pub(crate) fn config_row_target(
        &mut self,
        t: &Tokens,
        target: &Target,
        field: &Field,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = page_label(&field.label);
        self.config_row_target_named(t, target, field, name, cx)
    }

    /// [`Self::config_row_target`] with the name the page gives the row: the title of a part names
    /// its own switch, and the target of that switch has no name of its own (`""`).
    pub(crate) fn config_row_target_named(
        &mut self,
        t: &Tokens,
        target: &Target,
        field: &Field,
        name: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = config_row_id(target, &field.key);
        let sign = self.opt_config_sign(target, field);
        self.row_window.rows.sources.insert(
            id.clone(),
            RowSource::Config {
                target: target.clone(),
                key: field.key.clone(),
            },
        );
        self.real_row_target(t, id, name, sign, cx)
    }

    /// The target of the Theme row `row` on the page being drawn.
    pub(crate) fn look_row_target(
        &mut self,
        t: &Tokens,
        row: &RowModel,
        keys: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selection = self.carve.selection().clone();
        self.look_row_target_at(t, selection, row, keys, cx)
    }

    /// [`Self::look_row_target`] for a row whose level is `selection` rather than the page's: a
    /// setting of an Effect the Theme carries, in the modal of the Effect, at the level the modal
    /// writes.
    pub(crate) fn look_row_target_at(
        &mut self,
        t: &Tokens,
        selection: Selection,
        row: &RowModel,
        keys: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = look_row_id(&row.id);
        let sign = self.settings.look_row_sign(&selection, row, keys);
        self.row_window.rows.sources.insert(
            id.clone(),
            RowSource::Look {
                selection,
                id: row.id.clone(),
                keys: keys.to_vec(),
            },
        );
        self.real_row_target(t, id, row.label.clone(), sign, cx)
    }

    /// The target of the Theme setting `id` on the page being drawn, for a place that holds no
    /// [`RowModel`] (the decision at the head of a panel, a swatch of the palette, the switch of a
    /// group): the row is built from the model, the name is `name` when given (`""` for a target
    /// that is its sign alone, drawn only when there is one).
    pub(crate) fn look_target_of_id(
        &mut self,
        t: &Tokens,
        id: &str,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selection = self.carve.selection().clone();
        let input = self.settings.look_input_at(&selection);
        let row = build_veil_row(&input, id).or_else(|| build_row(&input, id));
        drop(input);
        let Some(mut row) = row else {
            return div()
                .child(SharedString::from(name.unwrap_or_default()))
                .into_any_element();
        };
        let keys = self.look_row_keys(&row);
        if let Some(name) = name {
            if name.is_empty()
                && self
                    .settings
                    .look_row_sign(&selection, &row, &keys)
                    .is_none()
            {
                return div().into_any_element();
            }
            row.label = name;
        }
        self.look_row_target(t, &row, &keys, cx)
    }

    fn real_row_target(
        &mut self,
        t: &Tokens,
        id: SharedString,
        name: String,
        sign: Option<RowState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let build = {
            let id = id.clone();
            let name = name.clone();
            move |shell: &Shell| {
                shell
                    .row_window_of(&id)
                    .unwrap_or_else(|| RowWindow::new(name, "", None, None, Vec::new()))
            }
        };
        self.row_target(
            t,
            RowSpec {
                id,
                name: name.into(),
                sign,
            },
            build,
            row_run(),
            cx,
        )
    }

    /// The pane of the page, at the right of its content: the window of the row that is open.
    pub(crate) fn row_window_page_pane(
        &mut self,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.row_window_pane(t, |shell, id| shell.row_window_of(id), row_run(), cx)
    }

    /// An action of the window of the row that is open, carried out on that row.
    fn row_window_act(&mut self, act: &BlockAct, cx: &mut Context<Self>) {
        // A line of the stack of `All settings` resets to its source, whatever the row.
        if let BlockAct::ResetTo(source) = act {
            self.all_reset_to(source.clone(), cx);
            return;
        }
        let Some(open) = self.row_window.machine.acting() else {
            return;
        };
        let Some(source) = self.row_window.rows.sources.get(&open).cloned() else {
            return;
        };
        match source {
            RowSource::Config { target, key, .. } => self.config_row_act(&target, &key, act, cx),
            // `Open in dock-right` on a setting of an Effect, on its page: the page goes to that
            // Dock's level and stays where it is.
            RowSource::Look { ref id, .. }
                if id.starts_with("effects.")
                    && matches!(self.carve.selection().object(), Object::Effect { .. })
                    && matches!(act, BlockAct::Mark(MarkAct::OpenIn(_))) =>
            {
                if let BlockAct::Mark(MarkAct::OpenIn(holder)) = act {
                    self.carve.place.effect_from = Some((holder.kind, holder.name.clone()));
                    self.carve.place.effect_only = true;
                    cx.notify();
                }
            }
            RowSource::Look {
                selection,
                id,
                keys,
            } => self.look_row_act(&selection, &id, &keys, act, cx),
            RowSource::Effect {
                effect,
                param,
                surface,
                ..
            } => {
                let undo = matches!(act, BlockAct::RestoreSaved);
                let reset = matches!(act, BlockAct::Mark(MarkAct::UseParent));
                if undo || reset {
                    self.edit_effects(cx, |draft| match &param {
                        Some(name) if undo => {
                            draft.undo_parameter(&effect, surface.as_deref(), name);
                        }
                        Some(name) => {
                            draft.clear_parameter(&effect, surface.as_deref(), name);
                        }
                        None => {
                            if let Some(surface) = &surface {
                                draft.set_override_enabled(&effect, surface, None);
                            }
                        }
                    });
                }
            }
            RowSource::Marked { run, undo, .. } => match act {
                BlockAct::Mark(act) => run(self, act, cx),
                BlockAct::RestoreSaved => {
                    if let Some(undo) = undo {
                        undo(self, cx);
                    }
                }
                _ => {}
            },
            RowSource::Launcher { id } => match act {
                BlockAct::RestoreSaved => match self.launcher_saved(&id) {
                    Some(saved) => self.edit_param(&id, &saved, cx),
                    None => self.reset_param(&id, cx),
                },
                BlockAct::Mark(MarkAct::UseParent) => self.reset_param(&id, cx),
                _ => {}
            },
        }
    }

    /// An action on a configuration row.
    fn config_row_act(
        &mut self,
        target: &Target,
        key: &str,
        act: &BlockAct,
        cx: &mut Context<Self>,
    ) {
        match act {
            BlockAct::RestoreSaved => {
                self.settings.restore_saved_option(target, key);
                self.changed(cx);
            }
            BlockAct::Mark(act) => self.opt_mark_act(target, key, act, cx),
            // A configuration row has no `Why`, no setting it follows and no level under it.
            BlockAct::Why(_)
            | BlockAct::OpenSetting(_)
            | BlockAct::MakeLevelUse { .. }
            | BlockAct::OpenLevel { .. }
            | BlockAct::ResetTo(_) => {}
        }
    }

    /// `Undo` of the Theme keys `keys` on the page of `selection`: they go back to what was saved.
    pub(crate) fn look_restore_saved(
        &mut self,
        selection: &Selection,
        keys: &[String],
        cx: &mut Context<Self>,
    ) {
        self.look_at();
        if self.settings.restore_saved_look(selection, keys) {
            self.look.after = None;
            self.look_refresh_colours();
            self.changed(cx);
        }
    }

    /// An action on a Theme row.
    fn look_row_act(
        &mut self,
        selection: &Selection,
        id: &str,
        keys: &[String],
        act: &BlockAct,
        cx: &mut Context<Self>,
    ) {
        match act {
            BlockAct::RestoreSaved => self.look_restore_saved(selection, keys, cx),
            BlockAct::Mark(act) => self.look_mark_act(keys, act, cx),
            BlockAct::Why(action) => {
                if let super::super::look::actions::WhyOutcome::OpenLayer(layer) =
                    self.look_why_action(id, action, cx)
                {
                    self.look_open_base(&layer, cx);
                }
            }
            BlockAct::OpenSetting(place) => {
                // The page of the setting opens, its part unfolds and the row arrives.
                self.page_arrive(&place.object, None, &place.key, cx);
                self.row_window_follow(look_row_id(&place.key));
                self.look_goto(Selection::new(place.object.clone()), cx);
            }
            BlockAct::MakeLevelUse { keys, .. } => self.look_follow_parent(keys, cx),
            BlockAct::OpenLevel { reach, key } => {
                self.look_open_level(reach.clone(), key, cx);
            }
            // Carried out before the source is looked up ([`Shell::row_window_act`]).
            BlockAct::ResetTo(_) => {}
        }
    }
}

/// What carries out the actions of every window of Settings.
pub(super) fn row_run() -> RowRun {
    Rc::new(
        |shell: &mut Shell, act: &BlockAct, _: &mut Window, cx: &mut Context<Shell>| {
            shell.row_window_act(act, cx);
        },
    )
}

#[cfg(test)]
mod tests {
    use loof_settings_model::nav::ObjectKind;

    use super::super::Machine;
    use super::*;

    fn dock(name: &str) -> Target {
        Target::Instance(ObjectKind::Dock, name.into())
    }

    #[test]
    fn a_window_goes_with_its_page_and_stays_while_the_page_does() {
        let (mut rows, mut machine) = (RowSources::default(), Machine::default());
        rows.sync("all docks".into(), &mut machine);
        machine.click(&config_row_id(&dock("main_dock"), "thickness"));
        rows.sync("all docks".into(), &mut machine);
        assert!(machine.open().is_some(), "the same page keeps it");
        rows.sync("main_dock".into(), &mut machine);
        assert!(machine.open().is_none(), "another page closes it");
    }

    #[test]
    fn a_navigation_opens_the_window_on_the_row_it_led_to() {
        let (mut rows, mut machine) = (RowSources::default(), Machine::default());
        rows.sync("all docks".into(), &mut machine);
        machine.click(&config_row_id(
            &Target::TypeDefaults(ObjectKind::Dock),
            "thickness",
        ));
        // `Open in main_dock`: the page changes, and the window follows to the row there.
        rows.follow = Some(config_row_id(&dock("main_dock"), "thickness"));
        rows.sync("main_dock".into(), &mut machine);
        let open = machine.open().expect("a window");
        assert_eq!(open.id, config_row_id(&dock("main_dock"), "thickness"));
        assert!(open.pinned);
        // The follow was taken: the next frame does not open it again.
        machine.close();
        rows.sync("main_dock".into(), &mut machine);
        assert!(machine.open().is_none());
        // A row of the same page (another section) is followed as well.
        rows.follow = Some(look_row_id("dock.items.gap"));
        rows.sync("main_dock".into(), &mut machine);
        assert!(machine.shows("rw-look-dock.items.gap"));
    }

    #[test]
    fn leaving_carve_for_a_page_closes_the_window_and_a_line_there_opens_its_own() {
        let (mut rows, mut machine) = (RowSources::default(), Machine::default());
        rows.sync("all docks".into(), &mut machine);
        machine.click(&look_row_id("dock.items.gap"));
        // System is a page like another: the window of the editor does not follow there.
        rows.sync("page|Advanced|windows".into(), &mut machine);
        assert!(machine.open().is_none());
        assert!(rows.sources.is_empty());
        machine.click(&SharedString::from("rw-page-start-with-windows"));
        assert!(machine.is_pinned("rw-page-start-with-windows"));
        // Another part of System is another page: its lines are not the same.
        rows.sync("page|Advanced|troubleshooting".into(), &mut machine);
        assert!(machine.open().is_none());
    }

    #[test]
    fn the_ids_of_two_rows_of_two_places_never_meet() {
        assert_ne!(
            config_row_id(&dock("main_dock"), "thickness"),
            config_row_id(&dock("side_dock"), "thickness")
        );
        assert_ne!(
            config_row_id(&dock("main_dock"), "thickness"),
            look_row_id("thickness")
        );
    }
}

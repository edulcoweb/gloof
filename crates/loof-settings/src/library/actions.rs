//! The Library gestures: switch tab, open a sheet, Customize, double-gesture deletion, import,
//! export, duplicate, restore.
//!
//! The lifecycle actions are **immediate**: they go to the core without going through
//! Save, adopt the answer into the model (which touches no draft, see
//! `SettingsModel::apply_package_response`) and say so in their confirmation. Each is a
//! sequence of calls (importing an Effect takes two) driven by [`Shell::library_run`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Context, PathPromptOptions};
use loof_gpui_kit::banner::BannerKind;
use loof_gpui_kit::toast::ToastKind;
use loof_ipc::setup::{Conflict, ImportParams, SetupAnalysis};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::catalog::actions::{
    Done, PackageAction, PackageError, PackageOutcome, PackageRequest, Refused, copy_name,
};
use loof_settings_model::catalog::{Destination, SheetAction, UsageLink, item_route, tab_route};
use loof_settings_model::objects::{self, Zone};
use loof_settings_model::route::legacy::Landing;
use loof_settings_model::route::{Element, LibraryTab, Route};
use serde_json::Value;

use super::{ARM_TIMEOUT, Notice, TryOnAnswer, files};
use crate::app::Shell;
use crate::client::CallError;
use crate::frame::{Mode, Show};

/// A Module or Effect import is longer than a read: the core decompresses, validates and
/// installs under a lock.
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Where an export's file goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportTarget {
    /// The action writes no file.
    None,
    /// The system "Save as" picker.
    Prompt,
    /// An imposed path (automated test): no dialog box.
    Path(PathBuf),
}

/// The label of the action in progress, and the opening of its failure message.
fn describe(action: &PackageAction) -> (&'static str, &'static str) {
    match action {
        PackageAction::DuplicateTheme { .. } => {
            ("Duplicating the Theme…", "Couldn’t duplicate the Theme")
        }
        PackageAction::DeleteTheme { .. } => ("Deleting the Theme…", "Couldn’t delete the Theme"),
        PackageAction::ExportTheme { .. } => ("Exporting the Theme…", "Couldn’t export the Theme"),
        PackageAction::ImportTheme { .. } => ("Importing the Theme…", "Couldn’t import the Theme"),
        PackageAction::RestoreTheme { .. } => {
            ("Restoring the Theme…", "Couldn’t restore the Theme")
        }
        PackageAction::BringBack { .. } => ("Bringing them back…", "Couldn’t bring them back"),
        PackageAction::ImportEffect { .. } => {
            ("Installing the Effect…", "Couldn’t install the Effect")
        }
        PackageAction::DeleteEffect { .. } => {
            ("Deleting the Effect…", "Couldn’t delete the Effect")
        }
        PackageAction::ExportEffect { .. } => {
            ("Exporting the Effect…", "Couldn’t export the Effect")
        }
        PackageAction::DuplicateEffect { .. } => {
            ("Duplicating the Effect…", "Couldn’t duplicate the Effect")
        }
        PackageAction::ImportModule { .. } => {
            ("Installing the Module…", "Couldn’t install the Module")
        }
        PackageAction::DeleteModule { .. } => {
            ("Deleting the Module…", "Couldn’t delete the Module")
        }
        PackageAction::ImportSetup(_) => ("Adding the desktop…", "Couldn’t add the desktop"),
        PackageAction::ExportSetup(_) => ("Sharing your desktop…", "Couldn’t share your desktop"),
        PackageAction::DeleteSetup { .. } => {
            ("Deleting the desktop…", "Couldn’t delete the desktop")
        }
    }
}

/// What the core says when a Setup of that identity is already in the library (`Conflict::Ask`).
const ALREADY_THERE: &str = "is already in your library";

/// What the answer of a call becomes in the model.
enum Adopted {
    /// Boxed: the requests of a Setup are large.
    Next(Box<PackageRequest>),
    Done(Done),
    Failed(String),
    /// The Setup of the file is in the library already: the user chooses (update, keep both).
    Conflict(ImportParams, String),
}

impl Shell {
    // -----------------------------------------------------------------------------------------
    // Navigation in the Library
    // -----------------------------------------------------------------------------------------

    pub fn library_open_tab(&mut self, tab: LibraryTab, cx: &mut Context<Self>) {
        self.library.armed = None;
        self.library.arm_timer = None;
        // An action's message concerns the tab where it took place.
        self.library.notice = None;
        self.navigate(tab_route(tab), cx);
    }

    /// Opens the sheet of an item (`item` of the route), or closes it with `None`.
    pub fn library_select(&mut self, tab: LibraryTab, id: Option<&str>, cx: &mut Context<Self>) {
        self.library.armed = None;
        self.library.arm_timer = None;
        match id {
            Some(id) => self.navigate(item_route(tab, id), cx),
            None => {
                self.library.pane_open = false;
                // Closing the sheet goes back to the list it was opened from: the history does not
                // keep the list twice, and going back leaves the page.
                self.note_history(cx);
                self.settings.router_mut().replace(tab_route(tab));
                if !self.on_carve_page() {
                    let stop = self.current_stop(cx);
                    self.history.close_sheet(stop);
                }
                cx.notify();
            }
        }
    }

    /// The cross of the empty pane: the list takes the whole page again.
    pub fn library_close_pane(&mut self, cx: &mut Context<Self>) {
        self.library.pane_open = false;
        cx.notify();
    }

    /// **Customize** and the sheet's links: opens where the setting lives now. What
    /// Carve edits opens in Carve: a Theme or a layer on the page `Theme`, signalled there and left
    /// as it is ([`Shell::library_open_in_theme`]), a Module type's defaults on `Options`, an Effect on its
    /// page. The rest is a Settings page: from the panel of Carve the window goes to full Settings
    /// for it.
    pub fn library_open(&mut self, destination: Destination, cx: &mut Context<Self>) {
        match destination {
            Destination::Theme(document) => self.library_open_in_theme(&document, cx),
            Destination::Carve(selection) => self.library_open_carve(selection, cx),
            Destination::Route(route) => match self.settings.resolve_route(&route) {
                Landing::Page(route) => self.library_open_page(route, cx),
                Landing::Carve(selection) => self.library_open_carve(selection, cx),
            },
        }
    }

    /// A page of Settings: shown in full Settings, which the compact window switches to.
    fn library_open_page(&mut self, route: Route, cx: &mut Context<Self>) {
        self.navigate(route, cx);
        if self.mode == Mode::Compact && !crate::inert::is_on() {
            self.request_mode(Mode::Full, Show::Keep, true, cx);
        }
    }

    /// `Open in Theme` (owner's decision of 6 Dec): the page `Theme`, its Theme or layer `document`
    /// signalled there. The Library changes nothing of the composition: the page previews and
    /// chooses, `Save` keeps.
    pub(crate) fn library_open_in_theme(&mut self, document: &str, cx: &mut Context<Self>) {
        // A base Theme the draft does not use is in `Change Theme`: the modal opens on it and
        // the desktop previews it, as a click on its card would; `Cancel` gives the draft back.
        let other_base = self.settings.active_theme_id() != Some(document)
            && crate::carve::look::theme_modal::theme_cards(self)
                .iter()
                .any(|card| card.id == document);
        if other_base {
            self.look_theme_modal_open(Some(document.to_owned()), cx);
            self.look_theme_modal_pick(document, cx);
        }
        self.page_arrive(
            Selection::root().object(),
            None,
            &crate::carve::look::recipe_view::theme_arrival_key(document),
            cx,
        );
        self.library_open_carve(Selection::root(), cx);
    }

    /// Switches the window to Carve on `selection`, in a task: a sheet's button has no window at
    /// hand to give `open_carve`. The keyboard run sheet keeps the window as it is.
    pub(crate) fn library_open_carve(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if crate::inert::is_on() {
            return;
        }
        let Some(handle) = self.window.downcast::<Shell>() else {
            return;
        };
        cx.spawn(async move |_, cx| {
            let _ = handle.update(cx, |shell, window, cx| {
                // The panel (or the page) the pencil was pressed on is the place the window leaves:
                // `Previous` returns to it (the history), `‹` is a step up in Carve.
                shell.open_carve(selection, window, cx);
            });
        })
        .detach();
    }

    /// The sheet's main action, or Activate beside it.
    pub fn library_sheet_action(&mut self, action: SheetAction, cx: &mut Context<Self>) {
        match action {
            SheetAction::Customize(place) => self.library_open(place, cx),
            SheetAction::EditDefaults(route) => self.library_open(Destination::Route(route), cx),
            SheetAction::TryOn { id } => self.library_try_on(&id, cx),
        }
    }

    /// A "Used in" row: opens the place, and on a Status bar or a Dock selects the Module
    /// occurrence it names, as the shell's "open settings" does (`launch`): arrive first, then
    /// select, and scroll to the Modules section.
    pub fn library_jump(&mut self, link: UsageLink, cx: &mut Context<Self>) {
        let landing = match link.destination {
            Destination::Route(route) => self.settings.resolve_route(&route),
            Destination::Carve(selection) => Landing::Carve(selection),
            Destination::Theme(document) => {
                self.library_open_in_theme(&document, cx);
                return;
            }
        };
        match landing {
            Landing::Carve(selection) => {
                let selection = self.library_usage_selection(selection, link.select);
                self.library_open_carve(selection, cx);
            }
            Landing::Page(route) => self.library_open_page(route, cx),
        }
    }

    /// The Options of the module occurrence a « Used in » row names, when the row leads to its
    /// Status bar or Dock and says where the module sits in it (zone, place in the draft).
    pub(crate) fn library_usage_selection(
        &self,
        selection: Selection,
        at: Option<(Zone, usize)>,
    ) -> Selection {
        let (Object::Instance { kind, name }, Some((zone, index))) = (selection.object(), at)
        else {
            return selection;
        };
        let config = self.settings.config().draft();
        match objects::occurrence_at(config, *kind, name, zone, index) {
            Some(occurrence) => Selection::new(Object::module(
                *kind,
                name.clone(),
                zone,
                index,
                occurrence.module_type,
            )),
            None => selection,
        }
    }

    pub fn library_dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.library.notice = None;
        cx.notify();
    }

    pub(crate) fn library_notice(
        &mut self,
        kind: BannerKind,
        text: impl Into<gpui::SharedString>,
        cx: &mut Context<Self>,
    ) {
        // An action started off the Library (the menu of a Theme's card in Carve) has no banner
        // in view: a toast says how it went.
        if !matches!(
            self.settings.router().current().element(),
            Element::Library { .. }
        ) {
            self.toast(toast_kind(kind), text, cx);
            return;
        }
        self.library.notice = Some(Notice {
            kind,
            text: text.into(),
        });
        cx.notify();
    }

    // -----------------------------------------------------------------------------------------
    // Double-gesture deletion
    // -----------------------------------------------------------------------------------------

    /// First press: arms (the button becomes "Click again to delete", 2.4 s); second press:
    /// deletes. A blocked deletion arms nothing: the model refuses it with its reason.
    pub fn library_delete(&mut self, tab: LibraryTab, id: &str, cx: &mut Context<Self>) {
        if self.library.is_busy() {
            return;
        }
        if !self.library.is_armed(tab, id) {
            self.library.armed = Some((tab, id.to_owned()));
            let armed = (tab, id.to_owned());
            self.library.arm_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(ARM_TIMEOUT).await;
                let _ = this.update(cx, |shell, cx| {
                    if shell.library.armed.as_ref() == Some(&armed) {
                        shell.library.armed = None;
                        cx.notify();
                    }
                });
            }));
            cx.notify();
            return;
        }
        self.library.armed = None;
        self.library.arm_timer = None;
        let action = match tab {
            LibraryTab::Themes | LibraryTab::Layers => {
                self.library_leave_preview(id, cx);
                PackageAction::DeleteTheme { id: id.to_owned() }
            }
            LibraryTab::Effects => PackageAction::DeleteEffect { id: id.to_owned() },
            LibraryTab::Modules => PackageAction::DeleteModule { id: id.to_owned() },
            LibraryTab::Setups => PackageAction::DeleteSetup { id: id.to_owned() },
        };
        self.library_run(action, ExportTarget::None, cx);
    }

    /// The composition draft stops using the Theme about to be deleted: the base goes back to the
    /// saved one, a layer leaves the draft. Only a Theme the draft alone uses gets here (the model
    /// refuses to delete the saved base and a saved layer), so nothing saved changes.
    fn library_leave_preview(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some((layer, saved_base)) = self.settings.library().and_then(|library| {
            let entry = library.theme(id)?;
            Some((entry.is_layer(), library.active_theme.clone()))
        }) else {
            return;
        };
        if layer {
            self.theme_layer_remove(id, cx);
        } else if self.settings.composition().draft().base.as_deref() == Some(id)
            && let Some(saved) = saved_base.filter(|saved| saved != id)
        {
            self.theme_set_base(&saved, cx);
        }
    }

    pub fn library_cancel_delete(&mut self, cx: &mut Context<Self>) {
        self.library.armed = None;
        self.library.arm_timer = None;
        cx.notify();
    }

    // -----------------------------------------------------------------------------------------
    // Import, export, duplicate, restore
    // -----------------------------------------------------------------------------------------

    /// **Import**: the native file picker (`prompt_for_paths`), then the import of the file.
    pub fn library_import(&mut self, tab: LibraryTab, cx: &mut Context<Self>) {
        if self.library.is_busy() || files::extensions(tab).is_empty() || crate::inert::is_on() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = receiver.await;
            let _ = this.update(cx, |shell, cx| match chosen {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        shell.library_import_path(tab, &path, cx);
                    }
                }
                Ok(Err(error)) => shell.library_notice(
                    BannerKind::Danger,
                    format!("Couldn’t open the file picker: {error}"),
                    cx,
                ),
                // Cancelled: nothing changes.
                _ => {}
            });
        })
        .detach();
    }

    /// The import of an already chosen file (the picker, or the automated test).
    pub fn library_import_path(&mut self, tab: LibraryTab, path: &Path, cx: &mut Context<Self>) {
        self.library.last_dir = files::directory_of(path).or(self.library.last_dir.take());
        match files::import_action(tab, path) {
            Ok(action) => self.library_run(action, ExportTarget::None, cx),
            Err(reason) => {
                let what = match tab {
                    LibraryTab::Themes => "Couldn’t import the Theme",
                    LibraryTab::Layers => "Couldn’t import the layer",
                    LibraryTab::Effects => "Couldn’t install the Effect",
                    LibraryTab::Setups => "Couldn’t add the desktop",
                    LibraryTab::Modules => "Couldn’t install the Module",
                };
                self.library_notice(BannerKind::Danger, format!("{what}: {reason}"), cx);
            }
        }
    }

    /// **Export** of an imported Theme or Effect: the core gives the file's name and content
    /// (the Theme text, the `.gloof-effect` archive), the "Save as" picker
    /// (`prompt_for_new_path`) chooses where to write it.
    pub fn library_export(
        &mut self,
        tab: LibraryTab,
        id: &str,
        target: ExportTarget,
        cx: &mut Context<Self>,
    ) {
        let id = id.to_owned();
        let action = match tab {
            LibraryTab::Themes | LibraryTab::Layers => PackageAction::ExportTheme { id },
            LibraryTab::Effects => PackageAction::ExportEffect { id },
            // A Setup is shared from the desktop (`Share`), never exported from the library.
            LibraryTab::Modules | LibraryTab::Setups => return,
        };
        self.library_run(action, target, cx);
    }

    /// **Duplicate** of an imported Effect: a package of your own, named "<name> copy",
    /// applied nowhere.
    pub fn library_duplicate_effect(&mut self, id: &str, cx: &mut Context<Self>) {
        let name = loof_settings_model::catalog::item_name(&self.settings, LibraryTab::Effects, id)
            .map_or_else(|| id.to_owned(), |name| copy_name(&name));
        self.library_run(
            PackageAction::DuplicateEffect {
                id: id.to_owned(),
                name,
            },
            ExportTarget::None,
            cx,
        );
    }

    /// **Duplicate**: an ordinary Theme, fully editable, named "<name> copy".
    pub fn library_duplicate(&mut self, id: &str, cx: &mut Context<Self>) {
        let name = self
            .settings
            .library()
            .and_then(|library| library.theme(id))
            .map_or_else(|| id.to_owned(), |theme| copy_name(&theme.name));
        self.library_run(
            PackageAction::DuplicateTheme {
                id: id.to_owned(),
                name,
                description: None,
            },
            ExportTarget::None,
            cx,
        );
    }

    /// `Use it` of the dialog: the copy is the previewed Theme, picked in `Change Theme` when it is
    /// open; `Save` keeps it.
    pub(crate) fn library_use_copy(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = self.library.copy_offer.take() else {
            return;
        };
        if self.look.theme_modal.is_some() {
            self.look_theme_modal_pick(&offer.id, cx);
        } else {
            self.theme_choose(&offer.id, cx);
        }
        cx.notify();
    }

    /// `Not now`, `Esc` or the scrim: the copy stays in the library, nothing else changes.
    pub(crate) fn library_dismiss_copy(&mut self, cx: &mut Context<Self>) {
        if self.library.copy_offer.take().is_some() {
            cx.notify();
        }
    }

    /// **Restore original**: restores the original preset of an embedded Theme.
    pub fn library_restore(&mut self, id: &str, cx: &mut Context<Self>) {
        self.library_run(
            PackageAction::RestoreTheme { id: id.to_owned() },
            ExportTarget::None,
            cx,
        );
    }

    // -----------------------------------------------------------------------------------------
    // Setups: the conflict of an import, Try on, Go back
    // -----------------------------------------------------------------------------------------

    /// The answer to "already in your Setups": update it, or keep both. `None`: neither, nothing
    /// is imported.
    pub fn library_resolve_conflict(&mut self, choice: Option<Conflict>, cx: &mut Context<Self>) {
        let Some(conflicting) = self.library.conflict.take() else {
            return;
        };
        cx.notify();
        if let Some(conflict) = choice {
            let params = ImportParams {
                conflict,
                ..conflicting.params
            };
            self.library_run(PackageAction::ImportSetup(params), ExportTarget::None, cx);
        }
    }

    /// Asks the core for what a Setup of the library holds (`settings.setup.inspect`), for the
    /// cards and the sheets that have not got it yet. Called by the Setups tab when it paints; a
    /// Setup is asked for once.
    pub(crate) fn library_analyse_setups(&mut self, cx: &mut Context<Self>) {
        if crate::offline::is_offline() {
            return;
        }
        let wanted: Vec<String> = self
            .settings
            .setups()
            .unanalysed()
            .filter(|id| !self.library.analysing.contains(*id))
            .map(str::to_owned)
            .collect();
        for id in wanted {
            self.library.analysing.insert(id.clone());
            let (method, params) = loof_settings_model::setup::inspect_library_request(&id);
            let call = self.client.call_with_timeout(method, params, CALL_TIMEOUT);
            cx.spawn(async move |this, cx| {
                let reply = call.await;
                let _ = this.update(cx, |shell, cx| {
                    match reply
                        .map_err(|error| error.to_string())
                        .and_then(|value| loof_settings_model::setup::analysis_of(&value))
                    {
                        Ok(analysis) => {
                            shell.settings.adopt_setup_analysis(&id, analysis);
                            shell.library.analysing.remove(&id);
                        }
                        // Not asked again until the next snapshot.
                        Err(reason) => log::warn!("The Setup `{id}` could not be read: {reason}"),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// **Try on**: the whole Setup lands on the desktop as drafts (`Keep` or `Go back` decide), and
    /// the page stays where it is: the band of the Try on opens under the header. The Windows
    /// wallpaper is never touched, and the layout only shows at the Keep (it restarts the shell).
    pub fn library_try_on(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.library.is_busy() {
            return;
        }
        // A Try on starts from a desktop with no drafts: changes of the user's own are saved
        // or discarded first, so that `Keep` and `Go back` are only about the Setup. During a Try on
        // the drafts are its own: another Setup replaces it (`Go back` first).
        if self.settings.trying_on().is_none() && self.settings.has_pending_changes() {
            self.library.try_on_ask = Some(id.to_owned());
            cx.notify();
            return;
        }
        if let Some(analysis) = self.settings.setups().analysis(id).cloned() {
            self.library_start_try_on(&analysis, cx);
            return;
        }
        let (method, params) = loof_settings_model::setup::inspect_library_request(id);
        let call = self.client.call_with_timeout(method, params, CALL_TIMEOUT);
        self.library.busy = Some("Reading the desktop…".into());
        self.library.notice = None;
        cx.notify();
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let reply = call
                .await
                .map_err(|error| error.to_string())
                .and_then(|value| loof_settings_model::setup::analysis_of(&value));
            let _ = this.update(cx, |shell, cx| {
                shell.library.busy = None;
                match reply {
                    Ok(analysis) => {
                        shell.settings.adopt_setup_analysis(&id, analysis.clone());
                        shell.library_start_try_on(&analysis, cx);
                    }
                    Err(reason) => shell.library_notice(
                        BannerKind::Danger,
                        format!("Couldn’t try the desktop on: {reason}"),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// The answer to « Save your changes first? »: `None` leaves things as they are, `Discard`
    /// drops the drafts and tries the Setup on, `Save` opens the single Save, and the Try on follows
    /// once it went through ([`Shell::library_try_on_after_save`]).
    pub(crate) fn library_answer_try_on(
        &mut self,
        answer: Option<TryOnAnswer>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.library.try_on_ask.take() else {
            return;
        };
        match answer {
            None => cx.notify(),
            Some(TryOnAnswer::Discard) => {
                self.discard_all(cx);
                self.library_try_on(&id, cx);
            }
            Some(TryOnAnswer::Save) => {
                self.open_recap(cx);
                if self.changes_open {
                    self.library.try_on_after_save = Some(id);
                } else {
                    // Nothing to review after all: nothing stands in the way.
                    self.library_try_on(&id, cx);
                }
            }
        }
    }

    /// The Save (or the Discard) of the sheet the dialog opened went through: the Setup waiting for
    /// it is tried on, if nothing is left in the drafts. A Save that restarts the shell ends the
    /// wait: the Try on is pressed again once it is back.
    pub(crate) fn library_try_on_after_save(&mut self, restarting: bool, cx: &mut Context<Self>) {
        let Some(id) = self.library.try_on_after_save.take() else {
            return;
        };
        if !restarting && !self.settings.has_pending_changes() {
            self.library_try_on(&id, cx);
        }
    }

    pub(crate) fn library_start_try_on(
        &mut self,
        analysis: &SetupAnalysis,
        cx: &mut Context<Self>,
    ) {
        // A recap opened for the Setup that was tried on before is not the new one's.
        self.recap.keeping = None;
        // Nothing edits during a Try on: Pick, which drops and places, ends with the rest.
        self.end_pick(cx);
        self.settings.try_on_whole(analysis);
        self.library.notice = None;
        self.changed(cx);
    }

    /// **Go back**: takes off what the Try on wrote, nothing else.
    pub fn library_go_back(&mut self, cx: &mut Context<Self>) {
        self.recap.keeping = None;
        let Some(back) = self.settings.go_back() else {
            return;
        };
        self.changed(cx);
        self.sync_previews_now(false, cx);
        if back.kept > 0 {
            let pieces = if back.kept == 1 {
                "1 change you made since".to_owned()
            } else {
                format!("{} changes you made since", back.kept)
            };
            self.toast(
                loof_gpui_kit::toast::ToastKind::Info,
                format!("Went back. {pieces} stays as you left it."),
                cx,
            );
        }
    }

    /// **Keep**: the single Save reviews what the Try on wrote. A Setup that wrote nothing has
    /// nothing to save: it is simply kept.
    pub fn library_keep_try_on(&mut self, cx: &mut Context<Self>) {
        // What an old Setup set for the Effects the Theme carries goes into the Theme and the layers
        // of the desktop kept: the recap lists it with the rest. Never left behind in
        // silence: while another Theme holds unsaved changes, the Keep waits.
        if self.settings.has_setup_effects_for_theme() {
            if !self.look_open_document() {
                self.toast(
                    loof_gpui_kit::toast::ToastKind::Error,
                    "Another Theme has unsaved changes: save or discard them first, then keep this Setup.",
                    cx,
                );
                return;
            }
            self.settings.move_setup_effects_into_theme();
        }
        if self.settings.has_pending_changes() {
            let name = self
                .settings
                .trying_on()
                .map(|try_on| try_on.setup().name.clone());
            self.open_recap(cx);
            // Only a recap that opened is the Keep one.
            self.recap.keeping = name.filter(|_| self.changes_open);
        } else {
            let name = self
                .settings
                .trying_on()
                .map(|try_on| try_on.setup().name.clone());
            self.settings.keep_try_on();
            if let Some(name) = name {
                self.after_keep(&name, cx);
            }
            cx.notify();
        }
    }

    /// The Keep went through: the toast says so, and Carve opens at its root on the desktop as it is.
    /// It is the only change of page of the whole Try on.
    pub(crate) fn after_keep(&mut self, name: &str, cx: &mut Context<Self>) {
        self.toast(
            loof_gpui_kit::toast::ToastKind::Info,
            format!("Kept {name}."),
            cx,
        );
        self.library_open_carve(Selection::root(), cx);
    }

    /// The Try on whose writes are all saved, discarded or gone is over: the band and the card stop
    /// saying so, and a later draft does not bring it back.
    pub(crate) fn settle_try_on(&mut self) {
        if self.settings.trying_on().is_none() {
            self.settings.keep_try_on();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Execution
    // -----------------------------------------------------------------------------------------

    /// Drives an immediate action end to end: request, call to the core, adoption of the answer
    /// (and second request if there is one), confirmation. A refusal by the model (package in use,
    /// modified document) is shown as is, without a call.
    pub(crate) fn library_run(
        &mut self,
        action: PackageAction,
        export: ExportTarget,
        cx: &mut Context<Self>,
    ) {
        if self.library.is_busy() {
            return;
        }
        let request = match self.settings.package_request(&action) {
            Ok(request) => request,
            Err(Refused(reason)) => {
                self.library_notice(BannerKind::Warning, reason, cx);
                return;
            }
        };
        let (busy, failure) = describe(&action);
        self.library.busy = Some(busy.into());
        self.library.notice = None;
        self.library.armed = None;
        self.library.arm_timer = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let mut request = request;
            let done = loop {
                let call = this.update(cx, |shell, _| {
                    shell.client.call_with_timeout(
                        request.method(),
                        request.params().clone(),
                        CALL_TIMEOUT,
                    )
                });
                let Ok(call) = call else { return };
                let reply = call.await;
                let step =
                    this.update(cx, |shell, _| shell.library_adopt(&request, reply, failure));
                match step {
                    Ok(Adopted::Next(next)) => request = *next,
                    Ok(Adopted::Done(done)) => break done,
                    Ok(Adopted::Failed(text)) => {
                        let _ = this.update(cx, |shell, cx| shell.library_fail(&text, cx));
                        return;
                    }
                    Ok(Adopted::Conflict(params, text)) => {
                        let _ = this.update(cx, |shell, cx| {
                            shell.library.busy = None;
                            shell.library.conflict = Some(super::Conflicting {
                                params,
                                text: text.into(),
                            });
                            cx.notify();
                        });
                        return;
                    }
                    Err(_) => return,
                }
            };
            // The export writes a file: the picker is asynchronous, outside the entity.
            let done = match &done.export {
                Some(file) => {
                    let directory = this
                        .update(cx, |shell, _| shell.library.last_dir.clone())
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    let path = match export {
                        ExportTarget::Path(path) => Some(path),
                        ExportTarget::Prompt if crate::inert::is_on() => None,
                        ExportTarget::Prompt => {
                            let receiver = cx.update(|app| {
                                app.prompt_for_new_path(&directory, Some(&file.filename))
                            });
                            match receiver {
                                Ok(receiver) => match receiver.await {
                                    Ok(Ok(Some(path))) => Some(path),
                                    _ => None,
                                },
                                Err(_) => None,
                            }
                        }
                        ExportTarget::None => None,
                    };
                    let Some(path) = path else {
                        // Cancelled: nothing was written.
                        let _ = this.update(cx, |shell, cx| {
                            shell.library.busy = None;
                            cx.notify();
                        });
                        return;
                    };
                    match files::write_export(&path, &file.content) {
                        Ok(()) => {
                            let shown = format!(
                                "{} to {}. Nothing changed in Settings: no Save needed.",
                                done.message,
                                path.display()
                            );
                            let _ = this.update(cx, |shell, _| {
                                shell.library.last_dir = files::directory_of(&path);
                            });
                            Done {
                                message: shown,
                                ..done
                            }
                        }
                        Err(reason) => {
                            let _ = this.update(cx, |shell, cx| {
                                shell.library_fail(&format!("{failure}: {reason}"), cx);
                            });
                            return;
                        }
                    }
                }
                None => done,
            };
            let _ = this.update(cx, |shell, cx| shell.library_done(done, cx));
        })
        .detach();
    }

    fn library_adopt(
        &mut self,
        request: &PackageRequest,
        reply: Result<Value, CallError>,
        failure: &str,
    ) -> Adopted {
        let response = match reply {
            Ok(response) => response,
            Err(error) => {
                if let PackageAction::ImportSetup(params) = request.action() {
                    let text = error.to_string();
                    if text.contains(ALREADY_THERE) {
                        return Adopted::Conflict(params.clone(), text);
                    }
                }
                return Adopted::Failed(format!("{failure}: {error}"));
            }
        };
        match self.settings.apply_package_response(request, &response) {
            Ok(PackageOutcome::Next(next)) => Adopted::Next(Box::new(next)),
            Ok(PackageOutcome::Done(done)) => Adopted::Done(done),
            Err(PackageError(text)) => Adopted::Failed(format!("{failure}: {text}")),
        }
    }

    fn library_fail(&mut self, text: &str, cx: &mut Context<Self>) {
        self.library.busy = None;
        self.library.offer_copy = false;
        self.library.preview_import = false;
        self.library_notice(BannerKind::Danger, text.to_owned(), cx);
    }

    /// The action is finished: the confirmation (which says "immediate"), the selection or the
    /// closing of the sheet, and the fields that follow a reloaded Theme document.
    fn library_done(&mut self, done: Done, cx: &mut Context<Self>) {
        self.library.busy = None;
        let mut text = done.message;
        let kind = if done.warnings.is_empty() {
            BannerKind::Success
        } else {
            text.push(' ');
            text.push_str(&done.warnings.join(" "));
            BannerKind::Warning
        };
        // Select the created item, or close the sheet of the one that no longer exists: without
        // filling the history, these are not new pages.
        let on_library = matches!(
            self.settings.router().current().element(),
            Element::Library { .. }
        );
        if on_library {
            if let Some((tab, id)) = &done.select {
                self.settings.router_mut().replace(item_route(*tab, id));
            }
            if let Some((tab, id)) = &done.removed
                && matches!(
                    self.settings.router().current().element(),
                    Element::Library { item: Some(item), .. } if item == id
                )
            {
                self.settings.router_mut().replace(tab_route(*tab));
            }
        }
        let offer = std::mem::take(&mut self.library.offer_copy)
            .then(|| done.select.as_ref().map(|(_, id)| id.clone()))
            .flatten();
        // A clean Theme document may have been reread from the library.
        self.changed(cx);
        match offer {
            // The dialog says it: a toast would say it twice, unless something went amiss.
            Some(id) => {
                let name = self
                    .settings
                    .library()
                    .and_then(|library| library.theme(&id))
                    .map_or_else(|| id.clone(), |theme| theme.name.clone());
                self.library.copy_offer = Some(super::CopyOffer { id, name });
                if kind == BannerKind::Warning {
                    self.library_notice(kind, text, cx);
                }
                cx.notify();
            }
            None => self.library_notice(kind, text, cx),
        }
        // A double clicked Theme file is previewed once it is in.
        if let Some(id) = self.library_preview_imported(done.select.as_ref()) {
            self.library_open_in_theme(&id, cx);
        }
    }
}

/// The toast that says what a banner of the Library would.
fn toast_kind(kind: BannerKind) -> ToastKind {
    match kind {
        BannerKind::Success => ToastKind::Success,
        BannerKind::Warning => ToastKind::Warning,
        BannerKind::Danger => ToastKind::Error,
        _ => ToastKind::Info,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_banner_becomes_the_toast_of_the_same_tone() {
        assert_eq!(toast_kind(BannerKind::Success), ToastKind::Success);
        assert_eq!(toast_kind(BannerKind::Warning), ToastKind::Warning);
        assert_eq!(toast_kind(BannerKind::Danger), ToastKind::Error);
        assert_eq!(toast_kind(BannerKind::Info), ToastKind::Info);
    }
}

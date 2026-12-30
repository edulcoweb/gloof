//! The packages installed in [`SettingsModel`]: Modules, adoption of core projections **without
//! touching drafts**, and the Library's immediate actions (see
//! [`crate::catalog`]).

use serde_json::{Value, json};

use super::{SettingsModel, document_of};
use crate::catalog::actions::{
    Done, ExportFile, IMMEDIATE, INSTALLED_MODULE_NOTICE, PackageAction, PackageError,
    PackageOutcome, PackageRequest, Refused, Step, base64_decode,
};
use crate::catalog::{ModuleLibrary, item_name};
use crate::config_schema::ConfigSchema;
use crate::drafts::{EffectImport, SentEffects, ThemeDraft};
use crate::library::AppearanceSnapshot;
use crate::registry::Registry;
use crate::route::LibraryTab;
use crate::save::{
    EffectImportParams, EffectsParams, SaveOutcome, SaveParams, SaveRequest, SaveScope, Sent,
};
use crate::setup::dropped_sentence;
use loof_ipc::setup::PackageKind;

impl SettingsModel {
    // -----------------------------------------------------------------------------------------
    // Adoption without touching drafts
    // -----------------------------------------------------------------------------------------

    /// Adopts the `modules` projection of the snapshot or of an import or deletion response.
    pub fn adopt_modules(&mut self, modules: &Value) {
        self.modules = ModuleLibrary::from_value(modules);
    }

    /// The installed Modules.
    pub fn modules(&self) -> &ModuleLibrary {
        &self.modules
    }

    /// Adopts the extended registry of installed Modules (response to a Module import or
    /// deletion). The drafts do not move.
    pub fn adopt_registry(&mut self, registry: &Value) -> Result<(), serde_json::Error> {
        let registry = Registry::from_value(registry)?;
        self.config_schema = ConfigSchema::from_registry(&registry);
        self.registry = registry;
        self.registry_serial += 1;
        Ok(())
    }

    /// Adopts the `appearance` projection after an immediate Library action: the Theme
    /// library is replaced, **without touching** the configuration draft, the Effects, the
    /// draft composition or a modified Theme document. A clean Theme document follows
    /// the library (new revision, restored values).
    pub fn adopt_library_appearance(
        &mut self,
        appearance: &Value,
    ) -> Result<(), serde_json::Error> {
        let snapshot: AppearanceSnapshot = serde_json::from_value(appearance.clone())?;
        self.appearance_available = snapshot.available;
        self.appearance_reason = snapshot.reason.unwrap_or_default();
        if snapshot.material_support.is_some() {
            self.material_support = snapshot.material_support;
        }
        self.library_error = snapshot.library_error.unwrap_or_default();
        self.library = snapshot.library;
        self.refresh_clean_theme();
        Ok(())
    }

    /// An unmodified Theme document is re-read from the library; if it vanished, the active base
    /// Theme replaces it. A modified document is never replaced.
    fn refresh_clean_theme(&mut self) {
        if self.theme.is_dirty() {
            return;
        }
        let Some(library) = self.library.as_ref() else {
            return;
        };
        let chosen = self
            .theme
            .document_id()
            .and_then(|id| library.theme(id))
            .or_else(|| library.active_base());
        if let Some(entry) = chosen {
            self.theme = ThemeDraft::load(document_of(entry));
        }
    }

    // -----------------------------------------------------------------------------------------
    // Immediate action requests
    // -----------------------------------------------------------------------------------------

    /// The request of an immediate action, or the reason that blocks it.
    pub fn package_request(&self, action: &PackageAction) -> Result<PackageRequest, Refused> {
        use loof_ipc::settings::method;
        let single = |method: &'static str, params: Value| PackageRequest {
            method,
            params,
            action: action.clone(),
            step: Step::Plain,
        };
        match action {
            PackageAction::DuplicateTheme {
                id,
                name,
                description,
            } => {
                self.require_theme(id)?;
                let mut params = json!({ "theme_id": id, "name": name });
                if let Some(description) = description {
                    params["description"] = json!(description);
                }
                Ok(single(method::THEME_DUPLICATE, params))
            }
            PackageAction::DeleteTheme { id } => {
                self.require_offer(LibraryTab::Themes, id, |lifecycle| &lifecycle.delete)?;
                Ok(single(method::THEME_DELETE, json!({ "theme_id": id })))
            }
            PackageAction::ExportTheme { id } => {
                self.require_theme(id)?;
                Ok(single(method::THEME_EXPORT, json!({ "theme_id": id })))
            }
            PackageAction::ImportTheme { content } => {
                if self.library.is_none() {
                    return Err(Refused("The Theme library is not available.".to_owned()));
                }
                Ok(single(method::THEME_IMPORT, json!({ "content": content })))
            }
            PackageAction::RestoreTheme { id } => {
                self.require_offer(LibraryTab::Themes, id, |lifecycle| &lifecycle.restore)?;
                Ok(single(method::THEME_RESTORE, json!({ "theme_id": id })))
            }
            PackageAction::BringBack { layers } => {
                let gone = self.library().map_or(0, |library| {
                    if *layers {
                        library.shipped_removed.layers.len()
                    } else {
                        library.shipped_removed.themes.len()
                    }
                });
                if gone == 0 {
                    return Err(Refused("Nothing shipped was removed.".to_owned()));
                }
                Ok(single(
                    method::THEME_BRING_BACK,
                    json!({ "kind": if *layers { "layer" } else { "theme" } }),
                ))
            }
            PackageAction::ImportEffect {
                filename,
                archive_base64,
            } => {
                self.require_effects()?;
                Ok(PackageRequest {
                    method: method::EFFECT_INSPECT,
                    params: json!({ "filename": filename, "archive_base64": archive_base64 }),
                    action: action.clone(),
                    step: Step::EffectInspect {
                        filename: filename.clone(),
                        archive_base64: archive_base64.clone(),
                    },
                })
            }
            PackageAction::DeleteEffect { id } => {
                // A package the core set aside has no Library sheet: its own flag decides.
                match self.effects.invalid_effect(id) {
                    Some(invalid) if invalid.deletable => {}
                    Some(_) => {
                        return Err(Refused(
                            "This Effect package cannot be deleted from Settings.".to_owned(),
                        ));
                    }
                    None => {
                        self.require_offer(LibraryTab::Effects, id, |lifecycle| &lifecycle.delete)?
                    }
                }
                let name = item_name(self, LibraryTab::Effects, id).unwrap_or_else(|| id.clone());
                let request = self.effects_save_request(Vec::new(), vec![id.clone()])?;
                Ok(PackageRequest {
                    method: method::SAVE,
                    params: request.params_value(),
                    action: action.clone(),
                    step: Step::EffectSave {
                        request: Box::new(request),
                        effect_name: name,
                        deleted: vec![id.clone()],
                    },
                })
            }
            PackageAction::ExportEffect { id } => {
                self.require_offer(LibraryTab::Effects, id, |lifecycle| &lifecycle.export)?;
                Ok(single(method::EFFECT_EXPORT, json!({ "effect_id": id })))
            }
            PackageAction::DuplicateEffect { id, name } => {
                self.require_offer(LibraryTab::Effects, id, |lifecycle| &lifecycle.duplicate)?;
                Ok(single(
                    method::EFFECT_DUPLICATE,
                    json!({ "effect_id": id, "name": name }),
                ))
            }
            PackageAction::ImportModule {
                filename,
                archive_base64,
            } => {
                if !self.modules.is_available() {
                    return Err(Refused("The Module library is not available.".to_owned()));
                }
                Ok(single(
                    method::MODULE_IMPORT,
                    json!({ "filename": filename, "archive_base64": archive_base64 }),
                ))
            }
            PackageAction::DeleteModule { id } => {
                self.require_offer(LibraryTab::Modules, id, |lifecycle| &lifecycle.delete)?;
                Ok(single(method::MODULE_DELETE, json!({ "id": id })))
            }
            PackageAction::ImportSetup(params) => {
                if !self.setups.is_available() {
                    return Err(Refused("The shared desktops are not available.".to_owned()));
                }
                Ok(single(method::SETUP_IMPORT, params_of(params)))
            }
            PackageAction::ExportSetup(params) => {
                let name = params.name.trim();
                if name.is_empty() || name.chars().count() > loof_ipc::setup::MAX_NAME_CHARS {
                    return Err(Refused(
                        "Give your desktop a name of 1 to 80 characters.".to_owned(),
                    ));
                }
                Ok(single(method::SETUP_EXPORT, params_of(params)))
            }
            PackageAction::DeleteSetup { id } => {
                self.require_offer(LibraryTab::Setups, id, |lifecycle| &lifecycle.delete)?;
                Ok(single(method::SETUP_DELETE, json!({ "id": id })))
            }
        }
    }

    fn require_theme(&self, id: &str) -> Result<(), Refused> {
        match self.library().and_then(|library| library.theme(id)) {
            Some(_) => Ok(()),
            None => Err(Refused(format!("The Theme `{id}` is not installed."))),
        }
    }

    fn require_effects(&self) -> Result<(), Refused> {
        if !self.effects.is_available() {
            return Err(Refused("The Effect library is not available.".to_owned()));
        }
        if self.effects.conflict().is_some() {
            return Err(Refused(
                "The Effects changed outside Settings. Close and reopen Settings first.".to_owned(),
            ));
        }
        if self.effects.revision().is_none() {
            return Err(Refused(
                "The Effect library is not loaded from the core yet.".to_owned(),
            ));
        }
        Ok(())
    }

    /// Is the action offered by the item's sheet? Otherwise the reason for the block.
    fn require_offer(
        &self,
        tab: LibraryTab,
        id: &str,
        pick: impl Fn(&crate::catalog::Lifecycle) -> &crate::catalog::Offer,
    ) -> Result<(), Refused> {
        let Some(sheet) = crate::catalog::sheet(self, tab, id) else {
            return Err(Refused(format!("`{id}` is not installed.")));
        };
        match pick(&sheet.lifecycle) {
            crate::catalog::Offer::Enabled => Ok(()),
            crate::catalog::Offer::Blocked(reason) => Err(Refused(reason.clone())),
            crate::catalog::Offer::Hidden => Err(Refused(
                "This action is not available for this package.".to_owned(),
            )),
        }
    }

    /// `settings.save` that only sends the Effect packages: the saved assignments
    /// (never those of the draft), the archives to install and the Effects to remove, under the
    /// Effects revision guard. No draft is read or consumed.
    fn effects_save_request(
        &self,
        imports: Vec<EffectImport>,
        deletions: Vec<String>,
    ) -> Result<SaveRequest, Refused> {
        self.require_effects()?;
        let baseline = self.effects.baseline().clone();
        let assignments = baseline
            .assignments
            .iter()
            .filter(|assignment| {
                !deletions
                    .iter()
                    .any(|deleted| assignment["effect"] == deleted.as_str())
            })
            .cloned()
            .collect();
        let params = SaveParams {
            config_changed: false,
            expected_revision: None,
            config: None,
            appearance: None,
            effects: Some(EffectsParams {
                expected_revision: self.effects.revision().unwrap_or_default().to_owned(),
                assignments,
                imports: imports.iter().map(EffectImportParams::from).collect(),
                deletions: deletions.clone(),
            }),
            composition: None,
            layers: std::collections::BTreeMap::new(),
            theme_updates: std::collections::BTreeMap::new(),
        };
        Ok(SaveRequest {
            scope: SaveScope::LiveOnly,
            params,
            sent: Sent {
                layers: std::collections::BTreeMap::new(),
                config: None,
                theme: None,
                effects: Some(SentEffects {
                    content: baseline,
                    imports,
                    deletions,
                }),
                composition: None,
                partial: false,
            },
        })
    }

    // -----------------------------------------------------------------------------------------
    // Responses
    // -----------------------------------------------------------------------------------------

    /// Adopts the core's response to `request`. Drafts stay intact: only the Theme
    /// library, the Effects catalog (and its baseline), the Modules and the registry
    /// change.
    pub fn apply_package_response(
        &mut self,
        request: &PackageRequest,
        response: &Value,
    ) -> Result<PackageOutcome, PackageError> {
        match (&request.action, &request.step) {
            (PackageAction::DuplicateTheme { id, name, .. }, _) => {
                let source = self.theme_name(id);
                self.adopt_appearance_of(response)?;
                let theme_id = response["theme_id"].as_str().unwrap_or_default().to_owned();
                let shown = self.theme_name(&theme_id).unwrap_or_else(|| name.clone());
                let tab = crate::catalog::tab_of_item(self, LibraryTab::Themes, &theme_id);
                Ok(done(
                    format!(
                        "Duplicated {} as “{shown}”. {IMMEDIATE}",
                        quoted(source.as_deref().unwrap_or(id))
                    ),
                    |done| done.select = Some((tab, theme_id)),
                ))
            }
            (PackageAction::DeleteTheme { id }, _) => {
                let name = self.theme_name(id).unwrap_or_else(|| id.clone());
                // The tab the item lives in, read before it is gone.
                let tab = crate::catalog::tab_of_item(self, LibraryTab::Themes, id);
                self.adopt_appearance_of(response)?;
                Ok(done(format!("Deleted “{name}”. {IMMEDIATE}"), |done| {
                    done.removed = Some((tab, id.clone()));
                }))
            }
            (PackageAction::ExportTheme { id }, _) => {
                let content = response["content"].as_str().ok_or_else(|| {
                    PackageError("The core did not send the Theme file.".to_owned())
                })?;
                let filename = response["filename"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map_or_else(|| format!("{id}.gloof-theme"), str::to_owned);
                let name = self.theme_name(id).unwrap_or_else(|| id.clone());
                Ok(done(format!("Exported “{name}”"), |done| {
                    done.export = Some(ExportFile {
                        filename,
                        content: content.as_bytes().to_vec(),
                    });
                }))
            }
            (PackageAction::ExportEffect { id }, _) => {
                let content = response["archive_base64"]
                    .as_str()
                    .and_then(base64_decode)
                    .ok_or_else(|| {
                        PackageError("The core did not send the Effect archive.".to_owned())
                    })?;
                let filename = response["filename"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map_or_else(|| format!("{id}.gloof-effect"), str::to_owned);
                let name = item_name(self, LibraryTab::Effects, id).unwrap_or_else(|| id.clone());
                Ok(done(format!("Exported “{name}”"), |done| {
                    done.export = Some(ExportFile { filename, content });
                }))
            }
            (PackageAction::DuplicateEffect { id, name }, _) => {
                let source = item_name(self, LibraryTab::Effects, id).unwrap_or_else(|| id.clone());
                let effect_id = response["effect_id"]
                    .as_str()
                    .filter(|effect_id| !effect_id.is_empty())
                    .ok_or_else(|| {
                        PackageError("The core did not name the duplicated Effect.".to_owned())
                    })?
                    .to_owned();
                if response["effects"]["available"] != true {
                    return Err(PackageError(
                        "The core did not send the Effect library.".to_owned(),
                    ));
                }
                self.effects.adopt_library(&response["effects"]);
                let shown = item_name(self, LibraryTab::Effects, &effect_id)
                    .unwrap_or_else(|| name.clone());
                Ok(done(
                    format!(
                        "Duplicated {} as “{shown}”. {IMMEDIATE} It is applied to nothing until you turn it on.",
                        quoted(&source)
                    ),
                    |done| done.select = Some((LibraryTab::Effects, effect_id)),
                ))
            }
            (PackageAction::ImportTheme { .. }, _) => {
                self.adopt_appearance_of(response)?;
                let theme_id = response["theme_id"].as_str().unwrap_or_default().to_owned();
                let name = self
                    .theme_name(&theme_id)
                    .unwrap_or_else(|| theme_id.clone());
                // A layer opens on its own tab.
                let tab = crate::catalog::tab_of_item(self, LibraryTab::Themes, &theme_id);
                Ok(done(
                    format!("Imported “{name}”. {IMMEDIATE} It is not active until you choose it."),
                    |done| done.select = Some((tab, theme_id)),
                ))
            }
            (PackageAction::RestoreTheme { id }, _) => {
                self.adopt_appearance_of(response)?;
                // The original name, once the library is up to date.
                let name = self.theme_name(id).unwrap_or_else(|| id.clone());
                Ok(done(
                    format!("Restored “{name}” to its original preset. {IMMEDIATE}"),
                    |_| {},
                ))
            }
            (PackageAction::BringBack { layers }, _) => {
                let (one, many) = if *layers {
                    ("layer", "layers")
                } else {
                    ("Theme", "Themes")
                };
                self.adopt_appearance_of(response)?;
                let count = response["theme_ids"].as_array().map_or(0, Vec::len);
                Ok(done(
                    format!(
                        "Brought back {count} shipped {}. {IMMEDIATE}",
                        if count == 1 { one } else { many }
                    ),
                    |_| {},
                ))
            }
            (
                PackageAction::ImportEffect { .. },
                Step::EffectInspect {
                    filename,
                    archive_base64,
                },
            ) => {
                let effect = &response["effect"];
                let effect_id = effect["id"].as_str().ok_or_else(|| {
                    PackageError("The core did not recognise this Effect package.".to_owned())
                })?;
                if self
                    .effects
                    .baseline()
                    .effects
                    .iter()
                    .any(|installed| installed["id"] == effect_id)
                {
                    return Err(PackageError(format!(
                        "The Effect `{effect_id}` is already installed."
                    )));
                }
                let name = effect["name"].as_str().unwrap_or(effect_id).to_owned();
                let import = EffectImport {
                    effect_id: effect_id.to_owned(),
                    filename: filename.clone(),
                    archive_base64: archive_base64.clone(),
                };
                let save = self
                    .effects_save_request(vec![import], Vec::new())
                    .map_err(|refused| PackageError(refused.0))?;
                Ok(PackageOutcome::Next(PackageRequest {
                    method: loof_ipc::settings::method::SAVE,
                    params: save.params_value(),
                    action: request.action.clone(),
                    step: Step::EffectSave {
                        request: Box::new(save),
                        effect_name: name,
                        deleted: Vec::new(),
                    },
                }))
            }
            (
                action,
                Step::EffectSave {
                    request: save,
                    effect_name,
                    deleted,
                },
            ) => self.apply_effects_save(action, save, effect_name, deleted, response),
            (PackageAction::ImportModule { filename, .. }, _) => {
                let before: Vec<String> = self
                    .modules
                    .modules()
                    .iter()
                    .map(|module| module.id.clone())
                    .collect();
                self.adopt_modules(&response["modules"]);
                self.adopt_registry(&response["registry"])
                    .map_err(|error| {
                        PackageError(format!("The core's registry could not be read: {error}"))
                    })?;
                let installed = self
                    .modules
                    .modules()
                    .iter()
                    .find(|module| !before.contains(&module.id))
                    .map(|module| (module.id.clone(), module.name.clone()));
                let (id, name) = installed.unwrap_or_else(|| (String::new(), filename.clone()));
                Ok(done(
                    // Honest: the GPUI host runs no installable Module (waiting for the SDK). The
                    // Module is stored, not displayed, and Settings does not offer it in
                    // a zone.
                    format!("Installed “{name}”. {INSTALLED_MODULE_NOTICE}"),
                    |done| {
                        if !id.is_empty() {
                            done.select = Some((LibraryTab::Modules, id));
                        }
                    },
                ))
            }
            (PackageAction::ImportSetup(_), _) => self.apply_setup_import(response),
            (PackageAction::ExportSetup(params), _) => self.apply_setup_export(params, response),
            (PackageAction::DeleteSetup { id }, _) => {
                let name = item_name(self, LibraryTab::Setups, id).unwrap_or_else(|| id.clone());
                let result: loof_ipc::setup::DeleteResult = read(response, "deletion")?;
                self.setups.adopt_entries(result.setups);
                Ok(done(format!("Deleted “{name}”. {IMMEDIATE}"), |done| {
                    done.removed = Some((LibraryTab::Setups, id.clone()));
                }))
            }
            (PackageAction::DeleteModule { id }, _) => {
                let name = item_name(self, LibraryTab::Modules, id).unwrap_or_else(|| id.clone());
                self.adopt_modules(&response["modules"]);
                self.adopt_registry(&response["registry"])
                    .map_err(|error| {
                        PackageError(format!("The core's registry could not be read: {error}"))
                    })?;
                Ok(done(format!("Deleted “{name}”. {IMMEDIATE}"), |done| {
                    done.removed = Some((LibraryTab::Modules, id.clone()));
                }))
            }
            _ => Err(PackageError(
                "This response does not match the request.".to_owned(),
            )),
        }
    }

    /// A Setup entered the library, with the Themes and Effects it embeds: the projections of the
    /// answer replace the Theme library and the Effects catalog, the drafts do not move.
    fn apply_setup_import(&mut self, response: &Value) -> Result<PackageOutcome, PackageError> {
        let result: loof_ipc::setup::ImportResult = read(response, "import")?;
        if let Some(appearance) = &result.appearance {
            self.adopt_library_appearance(appearance).map_err(|error| {
                PackageError(format!(
                    "The core's Theme library could not be read: {error}"
                ))
            })?;
        }
        if let Some(effects) = result
            .effects
            .as_ref()
            .filter(|effects| effects["available"] == true)
        {
            self.effects.adopt_library(effects);
        }
        self.setups.adopt_entries(result.setups);
        let entry = self.setups.entry(&result.setup_id);
        let name = entry.map_or_else(|| result.setup_id.clone(), |entry| entry.name.clone());
        let author = entry.and_then(|entry| entry.author.clone());
        let themes = result
            .installed
            .iter()
            .filter(|package| package.kind != PackageKind::Effect)
            .count();
        let effects = result.installed.len() - themes;
        let brought = match (themes, effects) {
            (0, 0) => String::new(),
            (themes, 0) => format!(" It brought {}.", counted(themes, "Theme")),
            (0, effects) => format!(" It brought {}.", counted(effects, "Effect")),
            (themes, effects) => format!(
                " It brought {} and {}.",
                counted(themes, "Theme"),
                counted(effects, "Effect")
            ),
        };
        let by = author.map_or_else(String::new, |author| format!(" by {author}"));
        let warnings = result.dropped.iter().map(dropped_sentence).collect();
        Ok(done(
            format!(
                "Added “{name}”{by} to your shared desktops. {IMMEDIATE}{brought} It changes nothing on your desktop until you try it on."
            ),
            |done| {
                done.select = Some((LibraryTab::Setups, result.setup_id.clone()));
                done.warnings = warnings;
            },
        ))
    }

    /// `Share`: the archive to write, and what the capture left out.
    fn apply_setup_export(
        &mut self,
        params: &loof_ipc::setup::ExportParams,
        response: &Value,
    ) -> Result<PackageOutcome, PackageError> {
        let result: loof_ipc::setup::ExportResult = read(response, "export")?;
        let content = base64_decode(&result.archive_base64)
            .ok_or_else(|| PackageError("The core did not send the desktop's file.".to_owned()))?;
        if let Some(entries) = result.setups.clone() {
            self.setups.adopt_entries(entries);
        }
        let filename = Some(result.filename.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("setup.{}", loof_ipc::setup::EXTENSION));
        let mut warnings: Vec<String> = result.left_out.iter().map(dropped_sentence).collect();
        warnings.extend(result.warnings.iter().cloned());
        let kept = if params.keep {
            " It is also in your shared desktops."
        } else {
            ""
        };
        Ok(done(
            format!("Shared “{}”.{kept}", params.name.trim()),
            |done| {
                done.export = Some(ExportFile { filename, content });
                done.warnings = warnings;
            },
        ))
    }

    fn theme_name(&self, id: &str) -> Option<String> {
        self.library()?.theme(id).map(|theme| theme.name.clone())
    }

    fn adopt_appearance_of(&mut self, response: &Value) -> Result<(), PackageError> {
        self.adopt_library_appearance(&response["appearance"])
            .map_err(|error| {
                PackageError(format!(
                    "The core's Theme library could not be read: {error}"
                ))
            })
    }

    /// The response to saving Effects (package import or deletion): the catalog and
    /// the baseline advance, the Effects draft keeps its modifications.
    fn apply_effects_save(
        &mut self,
        action: &PackageAction,
        save: &SaveRequest,
        effect_name: &str,
        deleted: &[String],
        response: &Value,
    ) -> Result<PackageOutcome, PackageError> {
        match self
            .apply_save_response(save, response)
            .map_err(|error| PackageError(error.to_string()))?
        {
            SaveOutcome::Saved(report) => {
                // The draft catalog follows the core's (Effect installed or removed); its modified
                // assignments stay, minus those of a deleted Effect.
                let fresh = self.effects.baseline().clone();
                self.effects.edit(|draft| {
                    draft.effects = fresh.effects.clone();
                    draft.surfaces = fresh.surfaces.clone();
                    draft.invalid = fresh.invalid.clone();
                    draft.issues = fresh.issues.clone();
                    draft.assignments.retain(|assignment| {
                        !deleted.iter().any(|id| assignment["effect"] == id.as_str())
                    });
                });
                let message = match action {
                    PackageAction::ImportEffect { .. } => format!(
                        "Installed “{effect_name}”. {IMMEDIATE} It is applied to nothing until you turn it on."
                    ),
                    _ => format!("Deleted “{effect_name}”. {IMMEDIATE}"),
                };
                Ok(done(message, |done| {
                    done.warnings = report.import_warnings;
                    match action {
                        PackageAction::ImportEffect { .. } => {
                            // The identity of the installed Effect: the only new id in the catalog.
                            done.select = fresh_effect(&fresh.effects, save);
                        }
                        PackageAction::DeleteEffect { id } => {
                            done.removed = Some((LibraryTab::Effects, id.clone()));
                        }
                        _ => {}
                    }
                }))
            }
            other => {
                Err(PackageError(other.failure_detail().unwrap_or_else(|| {
                    "The Effect library was not changed.".to_owned()
                })))
            }
        }
    }
}

/// The Effect that the save just installed, according to the archive sent.
fn fresh_effect(effects: &[Value], save: &SaveRequest) -> Option<(LibraryTab, String)> {
    let import = save.sent.effects.as_ref()?.imports.first()?;
    effects
        .iter()
        .any(|effect| effect["id"] == import.effect_id.as_str())
        .then(|| (LibraryTab::Effects, import.effect_id.clone()))
}

/// The parameters of a Setup method as the JSON the request carries.
fn params_of(params: &impl serde::Serialize) -> Value {
    serde_json::to_value(params).unwrap_or(Value::Null)
}

/// The typed answer of a Setup method.
fn read<T: serde::de::DeserializeOwned>(response: &Value, what: &str) -> Result<T, PackageError> {
    serde_json::from_value(response.clone()).map_err(|error| {
        PackageError(format!(
            "The core's answer to the desktop {what} could not be read: {error}"
        ))
    })
}

/// « 2 Themes », « 1 Effect ».
fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn quoted(name: &str) -> String {
    format!("“{name}”")
}

fn done(message: String, set: impl FnOnce(&mut Done)) -> PackageOutcome {
    let mut done = Done::message(message);
    set(&mut done);
    PackageOutcome::Done(done)
}

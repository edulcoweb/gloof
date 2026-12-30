//! What became of `design`, the artwork option of the Start and System menu buttons: a style of the
//! instance that holds the button, moved once at startup.
//!
//! The button's artwork was a Module option, `design`, written per occurrence or under
//! `[defaults.modules.<type>]`. The icon of those buttons is a Theme key now
//! (`modules.start.icon`, `modules.system-menu.icon`, `modules.system-menu.icon-color`), so the old
//! value is a style that differs for one instance: a layer of the Theme library, named after the
//! instance and targeting it alone (`layer_targets`). [`migrate`] writes that
//! layer and takes `design` out of the configuration. It follows [`crate::instance_looks`], in the
//! order that keeps it whole through a cut at any point:
//!
//! 1. each layer is written to the library, with a provenance that names the instance
//!    (`migration`, `design:<instance>`), which is how a second run finds the layer it already wrote
//!    instead of making another. An instance that already has a layer of its own (one that targets
//!    it alone) takes the keys there instead, and a key that layer already holds is never replaced:
//!    a value written in the Theme is newer than the one in the file;
//! 2. `library.toml` takes the layers and their targets, after a `.bak` of it;
//! 3. `gloof.toml` is rewritten without `design`, after a `.bak` of it: this is the commit.
//!
//! A cut after 1 leaves a layer nothing uses, after 2 a layer that already applies, with `design`
//! still in the file for the next run to settle: it finds the layer, writes no second one, and the
//! keys it merges are the ones already there. A file without `design` is never touched, which is
//! why the move needs no schema version.
//!
//! The `labels` and `descriptions` of the System menu are not moved: nothing reads them any more.
//! They go with the next Save, like the other options that left the registry and a `design` this
//! move could not settle (`Config::remove_former_module_options`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use crate::config::{self, Config, ModuleDecl, SurfaceConfig};
use crate::themes::{ThemeLibrary, ThemeProvenance};

/// The `source` of the provenance of a layer made by [`migrate`].
const SOURCE: &str = "migration";
/// The extension of the copy [`migrate`] keeps of `gloof.toml` and `library.toml`.
const BACKUP: &str = "toml.module-designs.bak";
const OPTION: &str = "design";
const START: &str = "start";
const SYSTEM_MENU: &str = "system_menu";
/// The colour `power` and `system` keep: the one the gloof drawings paint with
/// (`palette.accent.rest`), written as Carve writes the primary colour when it is picked, so the
/// violet does not change.
const PRIMARY: &str = "{palette.accent.rest}";

type Options = Map<String, Value>;

/// The Theme keys that stand for the `design` of a button, and `None` for a value that is not one.
fn keys_for(kind: &str, design: &str) -> Option<Vec<(&'static str, &'static str)>> {
    let icon = if kind == START {
        "modules.start.icon"
    } else {
        "modules.system-menu.icon"
    };
    let color = ("modules.system-menu.icon-color", PRIMARY);
    Some(match (kind, design) {
        (START, "windows") => vec![(icon, "gloof:windows")],
        // The default of the Theme: nothing to write.
        (START, "gloof_windows") => Vec::new(),
        (START, "gloofy") => vec![(icon, "gloof:gloofy")],
        // Start drew these as the Windows mark already.
        (START, "system" | "power" | "gloof_power") => vec![(icon, "gloof:windows")],
        (SYSTEM_MENU, "windows") => vec![(icon, "gloof:windows")],
        (SYSTEM_MENU, "gloof_windows") => vec![(icon, "gloof:windows-colored")],
        (SYSTEM_MENU, "gloofy") => vec![(icon, "gloof:gloofy")],
        (SYSTEM_MENU, "gloof_power") => vec![(icon, "gloof:gloof-power")],
        (SYSTEM_MENU, "power") => vec![(icon, "lucide:power"), color],
        (SYSTEM_MENU, "system") => vec![(icon, "lucide:settings-2"), color],
        _ => return None,
    })
}

fn button_name(kind: &str) -> &'static str {
    if kind == START {
        "Start"
    } else {
        "System menu"
    }
}

fn zones(surface: &SurfaceConfig) -> impl Iterator<Item = &ModuleDecl> {
    surface
        .start
        .iter()
        .chain(&surface.center)
        .chain(&surface.end)
}

fn is_button(module: &ModuleDecl) -> bool {
    matches!(module.kind(), START | SYSTEM_MENU)
}

/// The `design` a button draws with: its own, else the one of `[defaults.modules.<type>]`.
fn effective_design<'a>(
    module: &'a ModuleDecl,
    defaults: &'a BTreeMap<String, Options>,
) -> Option<&'a Value> {
    module
        .options()
        .and_then(|options| options.get(OPTION))
        .or_else(|| defaults.get(module.kind())?.get(OPTION))
}

/// What each instance wants in its layer, and what is reported. The first button of a type in
/// layout order wins; a later one that disagrees is a problem.
fn wanted(config: &Config) -> (BTreeMap<String, BTreeMap<String, String>>, Vec<String>) {
    let mut problems = Vec::new();
    let mut wanted: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for surface in &config.surfaces {
        let name = &surface.name;
        let mut chosen: BTreeMap<&str, String> = BTreeMap::new();
        for module in zones(surface).filter(|module| is_button(module)) {
            let kind = module.kind();
            let Some(design) = effective_design(module, &config.defaults.modules) else {
                continue;
            };
            let shown = design
                .as_str()
                .map_or_else(|| design.to_string(), str::to_owned);
            let button = button_name(kind);
            if let Some(first) = chosen.get(kind) {
                if *first != shown {
                    problems.push(format!(
                        "`{name}` holds two {button} buttons drawn differently: the first (`{first}`) is kept, `{shown}` is not moved"
                    ));
                }
                continue;
            }
            chosen.insert(kind, shown.clone());
            match design.as_str().and_then(|design| keys_for(kind, design)) {
                Some(keys) if keys.is_empty() => {}
                Some(keys) => wanted.entry(name.clone()).or_default().extend(
                    keys.into_iter()
                        .map(|(key, value)| (key.to_owned(), value.to_owned())),
                ),
                None => problems.push(format!(
                    "the {button} button of `{name}` was drawn as `{shown}`, which is not known: it takes the icon of the Theme"
                )),
            }
        }
    }
    (wanted, problems)
}

/// Whether `design` is in `config` anywhere a button reads it.
fn holds_design(config: &Config) -> bool {
    [START, SYSTEM_MENU].iter().any(|kind| {
        config
            .defaults
            .modules
            .get(*kind)
            .is_some_and(|options| options.contains_key(OPTION))
    }) || config.surfaces.iter().any(|surface| {
        zones(surface)
            .filter(|module| is_button(module))
            .any(|module| {
                module
                    .options()
                    .is_some_and(|options| options.contains_key(OPTION))
            })
    })
}

/// Takes `design` out of the buttons, in memory.
fn strip(config: &mut Config) {
    for kind in [START, SYSTEM_MENU] {
        let emptied = config
            .defaults
            .modules
            .get_mut(kind)
            .is_some_and(|options| {
                options.remove(OPTION);
                options.is_empty()
            });
        if emptied {
            config.defaults.modules.remove(kind);
        }
    }
    for surface in &mut config.surfaces {
        for modules in [&mut surface.start, &mut surface.center, &mut surface.end] {
            for module in modules.iter_mut().filter(|module| is_button(module)) {
                module.remove_option(OPTION);
            }
        }
    }
}

/// Moves the `design` of the Start and System menu buttons to the layers of their instances (see
/// the module documentation), and takes it out of `config` in memory once the layers are whole.
/// `rewrite_config` says whether the file `config_path` may be rewritten (it may not while Settings
/// leaves it as it is): the move then stays whole in the library and `design`
/// waits for a save. Returns what went wrong, for the diagnostics; none of it stops the start.
pub(crate) fn migrate(
    config_path: &Path,
    config: &mut Config,
    themes: &mut ThemeLibrary,
    rewrite_config: bool,
) -> Vec<String> {
    if !holds_design(config) {
        return Vec::new();
    }
    let (wanted, mut problems) = wanted(config);
    for kind in [START, SYSTEM_MENU] {
        let default_held = config
            .defaults
            .modules
            .get(kind)
            .is_some_and(|options| options.contains_key(OPTION));
        let placed = config
            .surfaces
            .iter()
            .any(|surface| zones(surface).any(|module| module.kind() == kind));
        if default_held && !placed {
            problems.push(format!(
                "the default {} artwork has no button to apply to: it is dropped",
                button_name(kind)
            ));
        }
    }

    let base = themes.active_id().to_owned();
    let mut layers = themes.active_layer_ids().to_vec();
    let mut targets = themes.layer_targets().clone();
    for (name, values) in &wanted {
        let item = format!("design:{name}");
        // The layer a cut run already wrote, else the one that is the instance's alone.
        let known = themes
            .layer_from(SOURCE, &item)
            .map(|profile| profile.id.clone())
            .or_else(|| {
                layers
                    .iter()
                    .find(|id| {
                        targets
                            .get(*id)
                            .is_some_and(|list| list.len() == 1 && list[0] == *name)
                    })
                    .cloned()
            });
        let layer = match known {
            Some(id) => {
                let Some(profile) = themes.profile(&id) else {
                    problems.push(format!(
                        "the style of `{name}` could not move: the layer `{id}` is missing"
                    ));
                    return problems;
                };
                let mut merged = profile.values.clone();
                for (key, value) in values {
                    merged.entry(key.clone()).or_insert_with(|| value.clone());
                }
                if merged != profile.values {
                    let written = themes
                        .prepare_update(&id, None, None, None, merged, false)
                        .and_then(|prepared| {
                            themes.write_profile(&prepared)?;
                            Ok(prepared)
                        });
                    match written {
                        Ok(prepared) => themes.publish_profile(prepared),
                        Err(error) => {
                            problems.push(format!("the style of `{name}` could not move: {error}"));
                            return problems;
                        }
                    }
                }
                id
            }
            None => {
                let written = themes
                    .prepare_new_layer(
                        name,
                        values.clone(),
                        Some(ThemeProvenance {
                            source: SOURCE.to_owned(),
                            item: Some(item),
                        }),
                        &[],
                    )
                    .and_then(|prepared| {
                        themes.write_profile(&prepared)?;
                        Ok(prepared)
                    });
                match written {
                    Ok(prepared) => {
                        let id = prepared.id().to_owned();
                        themes.publish_profile(prepared);
                        id
                    }
                    Err(error) => {
                        // The next start tries again: a layer already written is found by its provenance.
                        problems.push(format!("the style of `{name}` could not move: {error}"));
                        return problems;
                    }
                }
            }
        };
        if !layers.contains(&layer) {
            layers.push(layer.clone());
        }
        let list = targets.entry(layer).or_default();
        if !list.contains(name) {
            list.push(name.clone());
            list.sort();
        }
    }

    match themes.prepare_composition(&base, &layers, &targets, &BTreeSet::new()) {
        Ok(Some(activation)) => {
            let state = themes.root().join("library.toml");
            let backup = config::backup_path(&state, BACKUP);
            if state.exists()
                && let Err(error) = fs::copy(&state, &backup)
            {
                problems.push(format!(
                    "the library could not be backed up ({error}): the artwork of the buttons stays in the file"
                ));
                return problems;
            }
            if let Err(error) = themes.write_activation(&activation) {
                problems.push(format!(
                    "the artwork of the buttons could not move: {error}"
                ));
                return problems;
            }
            themes.publish_activation(activation);
        }
        Ok(None) => {}
        Err(error) => {
            problems.push(format!(
                "the artwork of the buttons could not move: {error}"
            ));
            return problems;
        }
    }

    // The layers are whole: `design` never stays in memory.
    strip(config);
    if !rewrite_config {
        return problems;
    }
    let backup = config::backup_path(config_path, BACKUP);
    if config_path.exists()
        && let Err(error) = fs::copy(config_path, &backup)
    {
        problems.push(format!(
            "gloof.toml could not be backed up ({error}): it keeps `design`"
        ));
        return problems;
    }
    let rewritten = config::serialize_document(config)
        .map_err(|error| error.to_string())
        .and_then(|body| config::write_atomic(config_path, &body).map_err(|e| e.to_string()));
    if let Err(error) = rewritten {
        problems.push(format!(
            "gloof.toml could not drop `design` ({error}): the next start settles it"
        ));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("loof-module-designs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn library(themes: &Path) -> ThemeLibrary {
        ThemeLibrary::open_or_seed(themes.to_path_buf(), BTreeMap::new()).unwrap()
    }

    /// A configuration of surfaces, from the `[[surface]]` tables of `body`.
    fn config_of(body: &str) -> Config {
        toml::from_str(&format!("version = 12\n{body}")).unwrap()
    }

    fn write_config(path: &Path, config: &Config) {
        fs::write(path, config::serialize_document(config).unwrap()).unwrap();
    }

    /// The values of the layer that targets `name` alone.
    fn layer_of(lib: &ThemeLibrary, name: &str) -> Option<BTreeMap<String, String>> {
        lib.layer_targets()
            .iter()
            .find(|(_, list)| list.len() == 1 && list[0] == name)
            .map(|(id, _)| lib.profile(id).unwrap().values.clone())
    }

    fn values(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// One Bar `top` holding one button, moved; the layer it ends with.
    fn moved(kind: &str, design: &str) -> (Vec<String>, Option<BTreeMap<String, String>>) {
        let root = root(&format!("{kind}-{design}"));
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        let mut config = config_of(&format!(
            "[[surface]]\ntype = \"bar\"\nname = \"top\"\nstart = [{{ type = \"{kind}\", design = \"{design}\" }}]\n"
        ));
        write_config(&path, &config);
        let problems = migrate(&path, &mut config, &mut lib, true);
        let layer = layer_of(&lib, "top");
        let disk = fs::read_to_string(&path).unwrap();
        assert!(!disk.contains("design"), "{disk}");
        let _ = fs::remove_dir_all(&root);
        (problems, layer)
    }

    const PRIMARY_COLOR: (&str, &str) = ("modules.system-menu.icon-color", "{palette.accent.rest}");

    #[test]
    fn each_artwork_of_the_system_menu_becomes_its_icon() {
        for (design, expected) in [
            (
                "windows",
                vec![("modules.system-menu.icon", "gloof:windows")],
            ),
            (
                "gloof_windows",
                vec![("modules.system-menu.icon", "gloof:windows-colored")],
            ),
            ("gloofy", vec![("modules.system-menu.icon", "gloof:gloofy")]),
            (
                "gloof_power",
                vec![("modules.system-menu.icon", "gloof:gloof-power")],
            ),
            (
                "power",
                vec![("modules.system-menu.icon", "lucide:power"), PRIMARY_COLOR],
            ),
            (
                "system",
                vec![
                    ("modules.system-menu.icon", "lucide:settings-2"),
                    PRIMARY_COLOR,
                ],
            ),
        ] {
            let (problems, layer) = moved("system_menu", design);
            assert!(problems.is_empty(), "{design}: {problems:?}");
            assert_eq!(layer, Some(values(&expected)), "{design}");
        }
    }

    #[test]
    fn each_artwork_of_start_becomes_its_icon_and_the_default_writes_nothing() {
        for (design, expected) in [
            ("windows", Some("gloof:windows")),
            ("gloofy", Some("gloof:gloofy")),
            // Start already drew these as the Windows mark.
            ("system", Some("gloof:windows")),
            ("power", Some("gloof:windows")),
            ("gloof_power", Some("gloof:windows")),
            // The default of the Theme.
            ("gloof_windows", None),
        ] {
            let (problems, layer) = moved("start", design);
            assert!(problems.is_empty(), "{design}: {problems:?}");
            assert_eq!(
                layer,
                expected.map(|icon| values(&[("modules.start.icon", icon)])),
                "{design}"
            );
        }
    }

    #[test]
    fn an_unknown_artwork_writes_nothing_and_is_reported() {
        for kind in ["start", "system_menu"] {
            let (problems, layer) = moved(kind, "sparkly");
            assert_eq!(layer, None);
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(problems[0].contains("sparkly"), "{problems:?}");
        }
    }

    #[test]
    fn the_layer_targets_its_instance_alone_in_a_bar_and_in_a_dock() {
        let root = root("surfaces");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        // The real configuration of the owner, and a Dock.
        let mut config = config_of(
            r#"
            [[surface]]
            type = "bar"
            name = "top"
            start = [{ type = "system_menu", design = "gloof_windows", popup_surface = "overlay" }]

            [[surface]]
            type = "dock"
            name = "main"
            end = [{ type = "start", design = "gloofy" }, "datetime"]
            "#,
        );
        write_config(&path, &config);
        let before = lib.active_layer_ids().to_vec();

        let problems = migrate(&path, &mut config, &mut lib, true);
        assert!(problems.is_empty(), "{problems:?}");

        let layers = lib.active_layer_ids();
        assert_eq!(layers.len(), before.len() + 2);
        assert_eq!(layers[..before.len()], before[..]);
        // In the order of the names of the instances.
        let top = lib.profile(&layers[before.len() + 1]).unwrap();
        assert_eq!(top.name, "top");
        assert_eq!(
            top.values,
            values(&[("modules.system-menu.icon", "gloof:windows-colored")])
        );
        assert_eq!(lib.layer_targets()[&top.id], ["top"]);
        let provenance = top.provenance.as_ref().unwrap();
        assert_eq!(
            (provenance.source.as_str(), provenance.item.as_deref()),
            ("migration", Some("design:top"))
        );
        let main = lib.profile(&layers[before.len()]).unwrap();
        assert_eq!(main.name, "main");
        assert_eq!(
            main.values,
            values(&[("modules.start.icon", "gloof:gloofy")])
        );
        assert_eq!(lib.layer_targets()[&main.id], ["main"]);

        // What is on disk is what is in memory.
        let reopened = library(&themes);
        assert_eq!(reopened.active_layer_ids(), lib.active_layer_ids());
        assert_eq!(reopened.layer_targets(), lib.layer_targets());
        let disk = fs::read_to_string(&path).unwrap();
        assert!(!disk.contains("design"), "{disk}");
        // The rest of the module is kept, and the copies are there.
        assert!(disk.contains("popup_surface"), "{disk}");
        assert!(disk.contains("datetime"), "{disk}");
        assert!(root.join("gloof.toml.module-designs.bak").exists());
        assert!(themes.join("library.toml.module-designs.bak").exists());
        let kept = fs::read_to_string(root.join("gloof.toml.module-designs.bak")).unwrap();
        assert!(kept.contains("design"), "the copy is the file as it was");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_run_changes_nothing_and_makes_no_second_layer() {
        let root = root("idempotent");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        let mut config = config_of(
            "[[surface]]\ntype = \"bar\"\nname = \"top\"\nstart = [{ type = \"system_menu\", design = \"power\" }]\n",
        );
        write_config(&path, &config);
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        let layers = lib.active_layer_ids().to_vec();
        let targets = lib.layer_targets().clone();
        let disk = fs::read_to_string(&path).unwrap();
        let library_body = fs::read_to_string(themes.join("library.toml")).unwrap();

        // The next start reads the file the first one wrote, and the library on disk.
        let mut config = toml::from_str::<Config>(&disk).unwrap();
        let mut lib = library(&themes);
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        assert_eq!(lib.active_layer_ids(), layers);
        assert_eq!(lib.layer_targets(), &targets);
        assert_eq!(fs::read_to_string(&path).unwrap(), disk);
        assert_eq!(
            fs::read_to_string(themes.join("library.toml")).unwrap(),
            library_body
        );
        // No second copy either.
        let copies = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".bak"))
            .count();
        assert_eq!(copies, 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_without_design_is_left_alone() {
        let root = root("nothing");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        let mut config = config_of(
            "[[surface]]\ntype = \"bar\"\nname = \"top\"\nstart = [\"start\", { type = \"system_menu\", actions = [\"lock\"] }]\n",
        );
        write_config(&path, &config);
        let disk = fs::read_to_string(&path).unwrap();
        let layers = lib.active_layer_ids().to_vec();
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        assert_eq!(lib.active_layer_ids(), layers);
        assert_eq!(fs::read_to_string(&path).unwrap(), disk);
        assert!(!root.join("gloof.toml.module-designs.bak").exists());
        assert!(!themes.join("library.toml.module-designs.bak").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_first_button_in_layout_order_wins_and_the_other_is_reported() {
        let root = root("two");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        let mut config = config_of(
            r#"
            [[surface]]
            type = "bar"
            name = "top"
            start = [{ type = "system_menu", design = "gloofy" }]
            center = [{ type = "system_menu", design = "power" }, { type = "system_menu", design = "gloofy" }]
            "#,
        );
        write_config(&path, &config);
        let problems = migrate(&path, &mut config, &mut lib, true);
        assert_eq!(
            layer_of(&lib, "top"),
            Some(values(&[("modules.system-menu.icon", "gloof:gloofy")]))
        );
        // The one that disagrees is reported; the one that agrees is not.
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("power"), "{problems:?}");
        assert!(!fs::read_to_string(&path).unwrap().contains("design"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_default_of_a_type_reaches_every_button_that_does_not_set_its_own() {
        let root = root("defaults");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        let mut config = config_of(
            r#"
            [defaults.modules.start]
            design = "gloofy"
            click = "launcher"

            [[surface]]
            type = "bar"
            name = "top"
            start = ["start"]

            [[surface]]
            type = "dock"
            name = "main"
            start = [{ type = "start", design = "windows" }]
            "#,
        );
        write_config(&path, &config);
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        assert_eq!(
            layer_of(&lib, "top"),
            Some(values(&[("modules.start.icon", "gloof:gloofy")]))
        );
        assert_eq!(
            layer_of(&lib, "main"),
            Some(values(&[("modules.start.icon", "gloof:windows")]))
        );
        // The default loses `design` and keeps the rest.
        let disk = fs::read_to_string(&path).unwrap();
        assert!(!disk.contains("design"), "{disk}");
        assert!(disk.contains("launcher"), "{disk}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_instance_that_has_a_layer_of_its_own_takes_the_keys_there() {
        let root = root("merge");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        // A layer called `top` that targets `top` alone, made by hand: it already holds an icon.
        let prepared = lib
            .prepare_new_layer(
                "top",
                values(&[
                    ("bar.background.grain.opacity", "0.4"),
                    ("modules.system-menu.icon", "lucide:lock"),
                ]),
                None,
                &[],
            )
            .unwrap();
        lib.write_profile(&prepared).unwrap();
        let own = prepared.id().to_owned();
        lib.publish_profile(prepared);
        let mut layers = lib.active_layer_ids().to_vec();
        layers.push(own.clone());
        let targets = BTreeMap::from([(own.clone(), vec!["top".to_owned()])]);
        let base = lib.active_id().to_owned();
        let activation = lib
            .prepare_composition(&base, &layers, &targets, &BTreeSet::new())
            .unwrap()
            .unwrap();
        lib.write_activation(&activation).unwrap();
        lib.publish_activation(activation);
        let before = lib.active_layer_ids().len();

        let mut config = config_of(
            "[[surface]]\ntype = \"bar\"\nname = \"top\"\nstart = [{ type = \"system_menu\", design = \"power\" }]\n",
        );
        write_config(&path, &config);
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());

        assert_eq!(lib.active_layer_ids().len(), before, "no second layer");
        // The key the layer held stays (it is newer than the file); the others are merged in.
        let merged = values(&[
            ("bar.background.grain.opacity", "0.4"),
            ("modules.system-menu.icon", "lucide:lock"),
            PRIMARY_COLOR,
        ]);
        assert_eq!(lib.profile(&own).unwrap().values, merged);
        assert_eq!(library(&themes).profile(&own).unwrap().values, merged);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_cut_after_each_step_finishes_on_the_next_run() {
        let source = "[[surface]]\ntype = \"dock\"\nname = \"main\"\nstart = [{ type = \"system_menu\", design = \"gloofy\" }]\n";
        let wanted_values = values(&[("modules.system-menu.icon", "gloof:gloofy")]);

        // Cut 1: the layer is written, the library does not know it, the file still has `design`.
        let root1 = root("cut-layer");
        let themes = root1.join("themes");
        let path = root1.join("gloof.toml");
        let lib = library(&themes);
        let mut config = config_of(source);
        write_config(&path, &config);
        let prepared = lib
            .prepare_new_layer(
                "main",
                wanted_values.clone(),
                Some(ThemeProvenance {
                    source: SOURCE.to_owned(),
                    item: Some("design:main".to_owned()),
                }),
                &[],
            )
            .unwrap();
        lib.write_profile(&prepared).unwrap();
        drop(lib);
        let mut lib = library(&themes);
        let before = lib.active_layer_ids().len();
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        assert_eq!(lib.active_layer_ids().len(), before + 1);
        assert_eq!(layer_of(&lib, "main"), Some(wanted_values.clone()));
        assert_eq!(
            lib.profile_ids()
                .iter()
                .filter(|id| lib.profile(id).unwrap().name.starts_with("main"))
                .count(),
            1,
            "no second layer was made"
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("design"));

        // Cut 2: the library took the layer, the file may not be rewritten and keeps `design`.
        let root2 = root("cut-config");
        let themes = root2.join("themes");
        let path = root2.join("gloof.toml");
        let mut lib = library(&themes);
        let mut config = config_of(source);
        write_config(&path, &config);
        assert!(migrate(&path, &mut config, &mut lib, false).is_empty());
        assert!(fs::read_to_string(&path).unwrap().contains("design"));
        assert!(
            !config.surfaces[0]
                .start
                .iter()
                .any(|module| module.options().is_some_and(|o| o.contains_key("design"))),
            "never in memory once the layers are whole"
        );
        let applied = lib.active_layer_ids().to_vec();
        drop(lib);
        let mut lib = library(&themes);
        let mut config = toml::from_str::<Config>(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        assert_eq!(lib.active_layer_ids(), applied, "no second layer");
        assert_eq!(layer_of(&lib, "main"), Some(wanted_values.clone()));
        assert!(!fs::read_to_string(&path).unwrap().contains("design"));

        // Cut 3: all done, but the file still has `design` (the rewrite was cut): the same.
        let mut config = config_of(source);
        write_config(&path, &config);
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        assert_eq!(lib.active_layer_ids(), applied);
        assert_eq!(layer_of(&lib, "main"), Some(wanted_values));
        assert!(!fs::read_to_string(&path).unwrap().contains("design"));
        let _ = fs::remove_dir_all(&root1);
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn the_overrides_of_labels_and_descriptions_stay_in_the_file() {
        let root = root("overrides");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        let mut config = config_of(
            r#"
            [[surface]]
            type = "bar"
            name = "top"
            start = [{ type = "system_menu", design = "gloofy", labels = { lock = "Seal" }, descriptions = { lock = "Seals it" } }]
            "#,
        );
        write_config(&path, &config);
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        let disk = fs::read_to_string(&path).unwrap();
        assert!(disk.contains("Seal") && disk.contains("Seals it"), "{disk}");
        assert!(!disk.contains("design"), "{disk}");
        // Nothing of them reaches the library.
        assert_eq!(
            layer_of(&lib, "top"),
            Some(values(&[("modules.system-menu.icon", "gloof:gloofy")]))
        );
        let _ = fs::remove_dir_all(&root);
    }
}

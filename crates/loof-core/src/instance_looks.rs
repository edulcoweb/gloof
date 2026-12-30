//! What became of the style of an instance: a layer like any other, moved once at startup.
//!
//! gloof once kept the style of a Status bar or a Dock that Settings styled alone in a document of
//! its own, `<config dir>/themes/instances/<id>.toml`, that the instance pointed at with
//! `look = "<id>"` in its `[[surface]]`. A layer is the only way to differ: that
//! style is a layer of the Theme library, named after the instance, active last in the order and
//! targeting that instance alone (`layer_targets`), and `look` is gone from the configuration and
//! from the registry. This module is what is left of the old way: it reads those old files and
//! [`migrate`] moves them, once.
//!
//! The move is meant to survive a cut at any point, and run again until it is whole. In this order:
//!
//! 1. each layer is written to the library with a provenance that names the old file and the
//!    instance (`migration`, `look:<id>`), which is how a second run finds the layer it
//!    already wrote instead of making another;
//! 2. `library.toml` takes the layers and their targets, after a `.bak` of it;
//! 3. `gloof.toml` is rewritten without `look`, after a `.bak` of it: this is the commit, nothing
//!    points at the old files any more;
//! 4. the old files go.
//!
//! A cut after 1 leaves a layer nothing uses; after 2, a layer that already applies, with the old
//! reference and file still there for the next run to settle. Nothing is ever lost before the end.
//! A reference whose file is missing or unreadable is dropped with a problem for the diagnostics:
//! the instance follows its type, and the start goes on.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{self, Config};
use crate::themes::{
    FORMAT_VERSION, ThemeLibrary, ThemeProfile, ThemeProfileKind, ThemeProvenance, migrate_profile,
    serialize, validate_profile,
};

/// The directory of the old files, below the Theme library.
pub(crate) const DIR: &str = "instances";
const EXTENSION: &str = "toml";
/// The `source` of the provenance of a layer made by [`migrate`].
const SOURCE: &str = "migration";
/// The extension of the copy [`migrate`] keeps of `gloof.toml` and `library.toml`.
const BACKUP: &str = "toml.instance-looks.bak";

/// The old files of one configuration directory, read as they were.
#[derive(Debug)]
pub(crate) struct InstanceLooks {
    dir: PathBuf,
    looks: BTreeMap<String, ThemeProfile>,
    problems: Vec<String>,
}

impl InstanceLooks {
    /// Reads `dir`, migrating the documents of an older format. A missing directory is an empty set;
    /// a document that cannot be read is a problem, never an error.
    pub(crate) fn open(dir: PathBuf) -> Self {
        let mut this = Self {
            dir,
            looks: BTreeMap::new(),
            problems: Vec::new(),
        };
        let Ok(entries) = fs::read_dir(&this.dir) else {
            return this;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_file
                || name.starts_with('.')
                || path.extension().and_then(|e| e.to_str()) != Some(EXTENSION)
            {
                continue;
            }
            match this.read(&path) {
                Ok(profile) => {
                    this.looks.insert(profile.id.clone(), profile);
                }
                Err(error) => this.problems.push(error),
            }
        }
        this
    }

    fn read(&self, path: &Path) -> Result<ThemeProfile, String> {
        let shown = path.display();
        let body = fs::read_to_string(path)
            .map_err(|error| format!("instance style `{shown}` is unavailable: {error}"))?;
        let mut profile: ThemeProfile = toml::from_str(&body)
            .map_err(|error| format!("instance style `{shown}` is invalid: {error}"))?;
        if profile.format != FORMAT_VERSION {
            let previous = profile.format;
            profile = migrate_profile(profile)
                .map_err(|error| format!("instance style `{shown}` cannot be migrated: {error}"))?
                .profile;
            let backup = path.with_extension(format!("toml.v{previous}.bak"));
            if !backup.exists() {
                fs::copy(path, &backup).map_err(|error| {
                    format!(
                        "instance style backup `{}` failed: {error}",
                        backup.display()
                    )
                })?;
            }
            config::write_atomic(path, &serialize(&profile)?)
                .map_err(|error| format!("instance style `{shown}` migration failed: {error}"))?;
        }
        validate_profile(&profile)
            .map_err(|error| format!("instance style `{shown}` is invalid: {error}"))?;
        if profile.kind != ThemeProfileKind::Layer {
            return Err(format!("instance style `{shown}` is not a layer"));
        }
        if self.path_of(&profile.id) != path {
            return Err(format!(
                "instance style `{}` must live at `{}`",
                profile.id,
                self.path_of(&profile.id).display()
            ));
        }
        Ok(profile)
    }

    fn path_of(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.{EXTENSION}"))
    }

    /// Why some documents could not be read. They are not in the set.
    pub(crate) fn problems(&self) -> &[String] {
        &self.problems
    }

    fn values(&self, id: &str) -> Option<&BTreeMap<String, String>> {
        self.looks.get(id).map(|profile| &profile.values)
    }
}

/// Moves the styles of the instances that still point at an old file to the library (see the module
/// documentation), and takes `look` out of `config` in memory. `rewrite_config` says whether the
/// file `config_path` may be rewritten (it may not while Settings leaves it as it is): the move
/// then stays whole in the library and the reference waits for a save. Returns what
/// went wrong, for the diagnostics; none of it stops the start.
pub(crate) fn migrate(
    config_path: &Path,
    config: &mut Config,
    themes: &mut ThemeLibrary,
    rewrite_config: bool,
) -> Vec<String> {
    let references: Vec<(String, String)> = config
        .surfaces
        .iter()
        .filter_map(|surface| Some((surface.name.clone(), surface.look.clone()?)))
        .collect();
    // The old reference never stays in memory, whatever happens below.
    for surface in &mut config.surfaces {
        surface.look = None;
    }
    if references.is_empty() {
        return Vec::new();
    }
    let dir = themes.root().join(DIR);
    let store = InstanceLooks::open(dir.clone());
    let mut problems = store.problems().to_vec();
    let mut layers = themes.active_layer_ids().to_vec();
    let mut targets = themes.layer_targets().clone();
    let mut moved: Vec<&str> = Vec::new();
    let mut whole = true;

    for (name, id) in &references {
        let item = format!("look:{id}");
        let layer = match themes
            .layer_from(SOURCE, &item)
            .map(|profile| profile.id.clone())
        {
            Some(layer) => layer,
            None => {
                let Some(values) = store.values(id) else {
                    problems.push(format!(
                        "`{name}` pointed at the style `{id}`, which is missing: it follows its type"
                    ));
                    continue;
                };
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
                        let layer = prepared.id().to_owned();
                        themes.publish_profile(prepared);
                        layer
                    }
                    Err(error) => {
                        problems.push(format!("the style of `{name}` could not move: {error}"));
                        whole = false;
                        continue;
                    }
                }
            }
        };
        moved.push(id);
        if !layers.contains(&layer) {
            layers.push(layer.clone());
        }
        // Two instances that pointed at one file (a copy) share the one layer: two targets.
        let list = targets.entry(layer).or_default();
        if !list.contains(name) {
            list.push(name.clone());
            list.sort();
        }
    }
    if !whole {
        // The next start tries again: the layers already written are found by their provenance.
        return problems;
    }

    let base = themes.active_id().to_owned();
    match themes.prepare_composition(&base, &layers, &targets, &std::collections::BTreeSet::new()) {
        Ok(Some(activation)) => {
            let state = themes.root().join("library.toml");
            let backup = config::backup_path(&state, BACKUP);
            if state.exists()
                && let Err(error) = fs::copy(&state, &backup)
            {
                problems.push(format!(
                    "the library could not be backed up ({error}): the styles of the instances stay where they were"
                ));
                return problems;
            }
            if let Err(error) = themes.write_activation(&activation) {
                problems.push(format!(
                    "the styles of the instances could not move: {error}"
                ));
                return problems;
            }
            themes.publish_activation(activation);
        }
        Ok(None) => {}
        Err(error) => {
            problems.push(format!(
                "the styles of the instances could not move: {error}"
            ));
            return problems;
        }
    }

    if !rewrite_config {
        return problems;
    }
    let backup = config::backup_path(config_path, BACKUP);
    if config_path.exists()
        && let Err(error) = fs::copy(config_path, &backup)
    {
        problems.push(format!(
            "gloof.toml could not be backed up ({error}): it keeps its old references"
        ));
        return problems;
    }
    let rewritten = config::serialize_document(config)
        .map_err(|error| error.to_string())
        .and_then(|body| config::write_atomic(config_path, &body).map_err(|e| e.to_string()));
    if let Err(error) = rewritten {
        problems.push(format!(
            "gloof.toml could not drop its old references ({error}): the next start settles it"
        ));
        return problems;
    }
    // The commit is done: the old files go.
    for id in moved {
        let _ = fs::remove_file(dir.join(format!("{id}.{EXTENSION}")));
    }
    let _ = fs::remove_dir(&dir);
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SurfaceKind;

    fn root(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("loof-instance-looks-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn values(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// An old file, as gloof wrote it then.
    fn write_old(themes: &Path, id: &str, entries: &[(&str, &str)]) {
        let dir = themes.join(DIR);
        fs::create_dir_all(&dir).unwrap();
        let profile = ThemeProfile {
            format: FORMAT_VERSION,
            id: id.to_owned(),
            name: "Instance style".to_owned(),
            version: "1.0.0".to_owned(),
            kind: ThemeProfileKind::Layer,
            author: None,
            description: None,
            provenance: None,
            values: values(entries),
        };
        fs::write(dir.join(format!("{id}.toml")), serialize(&profile).unwrap()).unwrap();
    }

    /// A configuration whose `main` Dock and `top` Status bar point at old files.
    fn config_with(looks: &[(&str, &str)]) -> Config {
        let mut config = Config::default();
        let dock = config
            .surfaces
            .iter()
            .find(|surface| surface.kind == SurfaceKind::Dock)
            .unwrap()
            .clone();
        config.surfaces.clear();
        for (name, look) in looks {
            let mut surface = dock.clone();
            surface.name = (*name).to_owned();
            surface.look = Some((*look).to_owned());
            config.surfaces.push(surface);
        }
        config
    }

    fn write_config(path: &Path, config: &Config) {
        // `look` is read-only in the structure: the old file is written by hand.
        let mut body = config::serialize_document(config).unwrap();
        for surface in &config.surfaces {
            if let Some(look) = &surface.look {
                let marker = format!("name = \"{}\"\n", surface.name);
                assert!(body.contains(&marker), "{body}");
                body = body.replacen(&marker, &format!("{marker}look = \"{look}\"\n"), 1);
            }
        }
        fs::write(path, body).unwrap();
    }

    fn library(themes: &Path) -> ThemeLibrary {
        ThemeLibrary::open_or_seed(themes.to_path_buf(), BTreeMap::new()).unwrap()
    }

    #[test]
    fn a_style_moves_to_the_library_as_a_layer_that_targets_its_instance() {
        let root = root("nominal");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        write_old(
            &themes,
            "look-aaaaaaaaaaaa",
            &[("dock.background.grain.opacity", "0.5")],
        );
        write_old(
            &themes,
            "look-bbbbbbbbbbbb",
            &[("bar.background.grain.opacity", "0.4")],
        );
        let mut config =
            config_with(&[("main", "look-aaaaaaaaaaaa"), ("top", "look-bbbbbbbbbbbb")]);
        write_config(&path, &config);
        let before = lib.active_layer_ids().to_vec();

        let problems = migrate(&path, &mut config, &mut lib, true);
        assert!(problems.is_empty(), "{problems:?}");

        // The layers are last in the order, named after the instance, each targeting it alone.
        let layers = lib.active_layer_ids();
        assert_eq!(layers.len(), before.len() + 2);
        assert_eq!(layers[..before.len()], before[..]);
        let main = lib.profile(&layers[before.len()]).unwrap();
        assert_eq!(main.name, "main");
        assert_eq!(main.values["dock.background.grain.opacity"], "0.5");
        assert_eq!(lib.layer_targets()[&main.id], ["main"]);
        let top = lib.profile(&layers[before.len() + 1]).unwrap();
        assert_eq!(top.name, "top");
        assert_eq!(lib.layer_targets()[&top.id], ["top"]);
        // What is on disk is what is in memory, and `look` is gone from the configuration.
        let reopened = library(&themes);
        assert_eq!(reopened.active_layer_ids(), lib.active_layer_ids());
        assert_eq!(reopened.layer_targets(), lib.layer_targets());
        let disk = fs::read_to_string(&path).unwrap();
        assert!(!disk.contains("look"), "{disk}");
        assert!(config.surfaces.iter().all(|surface| surface.look.is_none()));
        // The old files are gone, the copies are there.
        assert!(!themes.join(DIR).exists());
        assert!(root.join("gloof.toml.instance-looks.bak").exists());
        assert!(themes.join("library.toml.instance-looks.bak").exists());
        // A second start finds nothing to do.
        let mut again = Config::default();
        assert!(migrate(&path, &mut again, &mut lib, true).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn two_instances_that_shared_one_file_share_one_layer() {
        let root = root("shared");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        write_old(
            &themes,
            "look-aaaaaaaaaaaa",
            &[("dock.background.grain.opacity", "0.5")],
        );
        let mut config = config_with(&[
            ("main", "look-aaaaaaaaaaaa"),
            ("main-copy", "look-aaaaaaaaaaaa"),
        ]);
        write_config(&path, &config);
        let before = lib.active_layer_ids().len();
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        assert_eq!(lib.active_layer_ids().len(), before + 1, "one layer");
        let layer = lib.active_layer_ids().last().unwrap();
        assert_eq!(lib.layer_targets()[layer], ["main", "main-copy"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_name_that_is_taken_gets_a_suffix() {
        let root = root("name");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        // A layer called `main` is in the library already.
        let existing = lib
            .prepare_new_layer(
                "main",
                values(&[("dock.background.grain.opacity", "0.9")]),
                None,
                &[],
            )
            .unwrap();
        lib.write_profile(&existing).unwrap();
        let existing_id = existing.id().to_owned();
        lib.publish_profile(existing);
        write_old(
            &themes,
            "look-aaaaaaaaaaaa",
            &[("dock.background.grain.opacity", "0.5")],
        );
        let mut config = config_with(&[("main", "look-aaaaaaaaaaaa")]);
        write_config(&path, &config);

        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        let layer = lib.active_layer_ids().last().unwrap().clone();
        assert_ne!(layer, existing_id, "the existing layer is left alone");
        assert_eq!(lib.profile(&layer).unwrap().name, "main 2");
        assert_eq!(lib.profile(&existing_id).unwrap().name, "main");
        assert_eq!(lib.layer_targets()[&layer], ["main"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_reference_without_a_file_is_dropped_with_a_problem_and_the_rest_moves() {
        let root = root("missing");
        let themes = root.join("themes");
        let path = root.join("gloof.toml");
        let mut lib = library(&themes);
        write_old(
            &themes,
            "look-aaaaaaaaaaaa",
            &[("dock.background.grain.opacity", "0.5")],
        );
        let mut config =
            config_with(&[("main", "look-aaaaaaaaaaaa"), ("gone", "look-cccccccccccc")]);
        write_config(&path, &config);

        let problems = migrate(&path, &mut config, &mut lib, true);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("gone") && problems[0].contains("look-cccccccccccc"));
        assert_eq!(lib.layer_targets().len(), 1, "only `main` moved");
        assert!(!fs::read_to_string(&path).unwrap().contains("look"));
        let _ = fs::remove_dir_all(&root);
    }

    /// A cut at any step leaves nothing lost, and the next run ends with the same result as an
    /// uninterrupted one.
    #[test]
    fn a_migration_cut_in_the_middle_is_resumed_without_loss_or_duplicate() {
        // The uninterrupted result is the reference.
        let whole = {
            let root = root("whole");
            let themes = root.join("themes");
            let path = root.join("gloof.toml");
            let mut lib = library(&themes);
            write_old(
                &themes,
                "look-aaaaaaaaaaaa",
                &[("dock.background.grain.opacity", "0.5")],
            );
            let mut config = config_with(&[("main", "look-aaaaaaaaaaaa")]);
            write_config(&path, &config);
            migrate(&path, &mut config, &mut lib, true);
            let layer = lib.active_layer_ids().last().unwrap().clone();
            let result = (
                lib.profile(&layer).unwrap().name.clone(),
                lib.layer_targets()[&layer].clone(),
                lib.active_layer_ids().len(),
            );
            let _ = fs::remove_dir_all(&root);
            result
        };

        // Cut 1: the layer is written, the library does not know it and the configuration still
        // points at the old file.
        let root1 = root("cut-layer");
        let themes = root1.join("themes");
        let path = root1.join("gloof.toml");
        let lib = library(&themes);
        write_old(
            &themes,
            "look-aaaaaaaaaaaa",
            &[("dock.background.grain.opacity", "0.5")],
        );
        let mut config = config_with(&[("main", "look-aaaaaaaaaaaa")]);
        write_config(&path, &config);
        let prepared = lib
            .prepare_new_layer(
                "main",
                values(&[("dock.background.grain.opacity", "0.5")]),
                Some(ThemeProvenance {
                    source: SOURCE.to_owned(),
                    item: Some("look:look-aaaaaaaaaaaa".to_owned()),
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
        let layer = lib.active_layer_ids().last().unwrap().clone();
        assert_eq!(
            (
                lib.profile(&layer).unwrap().name.clone(),
                lib.layer_targets()[&layer].clone(),
                lib.active_layer_ids().len()
            ),
            whole,
            "no second layer was made"
        );
        assert_eq!(
            lib.profile_ids()
                .iter()
                .filter(|id| lib.profile(id).unwrap().name.starts_with("main"))
                .count(),
            1
        );

        // Cut 2: the library took the layer, but the configuration was not rewritten and the old
        // file is still there.
        let root2 = root("cut-config");
        let themes = root2.join("themes");
        let path = root2.join("gloof.toml");
        let mut lib = library(&themes);
        write_old(
            &themes,
            "look-aaaaaaaaaaaa",
            &[("dock.background.grain.opacity", "0.5")],
        );
        let mut config = config_with(&[("main", "look-aaaaaaaaaaaa")]);
        write_config(&path, &config);
        assert!(migrate(&path, &mut config, &mut lib, false).is_empty());
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("look-aaaaaaaaaaaa"),
            "the reference waits for the file to be writable"
        );
        assert!(themes.join(DIR).join("look-aaaaaaaaaaaa.toml").exists());
        drop(lib);
        let mut lib = library(&themes);
        let mut config = config_with(&[("main", "look-aaaaaaaaaaaa")]);
        assert!(migrate(&path, &mut config, &mut lib, true).is_empty());
        let layer = lib.active_layer_ids().last().unwrap().clone();
        assert_eq!(
            (
                lib.profile(&layer).unwrap().name.clone(),
                lib.layer_targets()[&layer].clone(),
                lib.active_layer_ids().len()
            ),
            whole
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("look"));
        assert!(!themes.join(DIR).exists());

        // Cut 3: all done but the old file, which is gone with a reference still there: the layer is
        // found, nothing is reported missing.
        let mut config = config_with(&[("main", "look-aaaaaaaaaaaa")]);
        write_config(&path, &config);
        let problems = migrate(&path, &mut config, &mut lib, true);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(lib.active_layer_ids().len(), whole.2);
        let _ = fs::remove_dir_all(&root1);
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn a_document_that_cannot_be_read_is_a_problem_and_the_rest_still_loads() {
        let root = root("problems");
        let dir = root.join("themes").join(DIR);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("look-bbbbbbbbbbbb.toml"), "not a layer").unwrap();
        fs::write(dir.join("notes.txt"), "ignored").unwrap();
        write_old(
            &root.join("themes"),
            "look-cccccccccccc",
            &[("bar.background.grain.opacity", "0.5")],
        );
        let looks = InstanceLooks::open(dir.clone());
        assert!(looks.values("look-cccccccccccc").is_some());
        assert!(looks.values("look-bbbbbbbbbbbb").is_none());
        assert_eq!(looks.problems().len(), 1, "{:?}", looks.problems());
        // A document at the wrong place is refused, like the library does.
        fs::copy(
            dir.join("look-cccccccccccc.toml"),
            dir.join("look-dddddddddddd.toml"),
        )
        .unwrap();
        assert_eq!(InstanceLooks::open(dir).problems().len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_older_format_is_migrated_with_its_backup() {
        let root = root("format");
        let dir = root.join(DIR);
        fs::create_dir_all(&dir).unwrap();
        let old = "format = 13
id = \"look-eeeeeeeeeeee\"
name = \"Instance style\"
version = \"1.0.0\"
kind = \"layer\"

[values]
\"dock.background.grain.opacity\" = \"0.5\"
";
        let path = dir.join("look-eeeeeeeeeeee.toml");
        fs::write(&path, old).unwrap();
        let looks = InstanceLooks::open(dir.clone());
        assert!(looks.problems().is_empty(), "{:?}", looks.problems());
        assert!(looks.values("look-eeeeeeeeeeee").is_some());
        let migrated = fs::read_to_string(&path).unwrap();
        assert!(
            migrated.contains(&format!("format = {FORMAT_VERSION}")),
            "{migrated}"
        );
        let backup = fs::read_to_string(dir.join("look-eeeeeeeeeeee.toml.v13.bak")).unwrap();
        assert_eq!(backup, old);
        let _ = fs::remove_dir_all(&root);
    }
}

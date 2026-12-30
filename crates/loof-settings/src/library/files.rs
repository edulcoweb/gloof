//! Library files: GPUI's native pickers and the reading of archives.
//!
//! GPUI 0.2.2 offers, on Windows, `App::prompt_for_paths` (system "Open" box, files or
//! folders, optional multiple selection, button label) and `App::prompt_for_new_path` (system
//! "Save as" box, starting folder and suggested name). Both are asynchronous (a `oneshot`
//! channel) and modal for the active window. No type filter is exposed: the extension is
//! checked after the choice ([`accepts`]).
//!
//! The reading of the files to import is bounded (the core refuses a too large archive anyway)
//! and has no dependency on the window: it is tested with temporary files.

use std::path::{Path, PathBuf};

use loof_ipc::setup::{Conflict, ImportParams};
use loof_settings_model::catalog::actions::{PackageAction, base64_encode};
use loof_settings_model::route::LibraryTab;

/// Maximum size of a file to import: more than any legitimate package (the core caps
/// Module archives at 1 MiB), less than enough to saturate memory. A Setup has its own bound
/// ([`MAX_SETUP_BYTES`]).
pub const MAX_IMPORT_BYTES: u64 = 4 * 1024 * 1024;

/// A `.gloof-setup` may carry a wallpaper: the core's own bound for the archive (8 MiB).
pub const MAX_SETUP_BYTES: u64 = loof_ipc::setup::MAX_ARCHIVE_BYTES as u64;

/// The extensions the tab accepts at import (compared case-insensitively).
pub fn extensions(tab: LibraryTab) -> &'static [&'static str] {
    match tab {
        LibraryTab::Themes | LibraryTab::Layers => &["gloof-theme", "toml"],
        LibraryTab::Effects => &["gloof-effect"],
        LibraryTab::Modules => &["gloof-module"],
        LibraryTab::Setups => &["gloof-setup"],
    }
}

/// The tab a shared file opens on when it is double clicked: a Theme, an Effect or a shared
/// desktop. Anything else (a Module, a bare `.toml`) is not offered that way.
pub fn opened_tab(path: &Path) -> Option<LibraryTab> {
    let extension = path.extension()?.to_str()?;
    [
        ("gloof-theme", LibraryTab::Themes),
        ("gloof-effect", LibraryTab::Effects),
        ("gloof-setup", LibraryTab::Setups),
    ]
    .into_iter()
    .find(|(known, _)| known.eq_ignore_ascii_case(extension))
    .map(|(_, tab)| tab)
}

/// ".gloof-module" or ".gloof-theme or .toml", for the messages.
pub fn extensions_label(tab: LibraryTab) -> String {
    extensions(tab)
        .iter()
        .map(|extension| format!(".{extension}"))
        .collect::<Vec<_>>()
        .join(" or ")
}

/// Does the file have an extension of the tab?
pub fn accepts(tab: LibraryTab, path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extensions(tab)
                .iter()
                .any(|accepted| accepted.eq_ignore_ascii_case(extension))
        })
}

/// The file name, for the messages and for the archives' `filename`.
pub fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("package")
        .to_owned()
}

/// Reads the chosen file and makes the tab's import action of it, or says why it does not fit.
/// A Theme is TOML text; an Effect, a Module or a Setup is an archive sent as base64.
pub fn import_action(tab: LibraryTab, path: &Path) -> Result<PackageAction, String> {
    if !accepts(tab, path) {
        return Err(format!("Choose one {} file.", extensions_label(tab)));
    }
    let metadata =
        std::fs::metadata(path).map_err(|error| format!("Could not read the file: {error}"))?;
    let limit = if tab == LibraryTab::Setups {
        MAX_SETUP_BYTES
    } else {
        MAX_IMPORT_BYTES
    };
    if metadata.len() > limit {
        return Err(format!(
            "This file is too large to import ({} MiB, at most {} MiB).",
            metadata.len().div_ceil(1024 * 1024),
            limit / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|error| format!("Could not read the file: {error}"))?;
    let filename = file_name(path);
    match tab {
        LibraryTab::Themes | LibraryTab::Layers => {
            let content = String::from_utf8(bytes)
                .map_err(|_| "A Theme file is UTF-8 text; this file is not.".to_owned())?;
            Ok(PackageAction::ImportTheme { content })
        }
        LibraryTab::Effects => Ok(PackageAction::ImportEffect {
            filename,
            archive_base64: base64_encode(&bytes),
        }),
        LibraryTab::Modules => Ok(PackageAction::ImportModule {
            filename,
            archive_base64: base64_encode(&bytes),
        }),
        LibraryTab::Setups => Ok(PackageAction::ImportSetup(ImportParams {
            filename,
            archive_base64: base64_encode(&bytes),
            conflict: Conflict::Ask,
        })),
    }
}

/// Writes the export of a Theme (text) or of an Effect (archive) at the chosen place.
pub fn write_export(path: &Path, content: &[u8]) -> Result<(), String> {
    std::fs::write(path, content).map_err(|error| format!("Could not write the file: {error}"))
}

/// The folder of a chosen path, which the next picker reopens.
pub fn directory_of(path: &Path) -> Option<PathBuf> {
    path.parent()
        .map(Path::to_path_buf)
        .filter(|directory| !directory.as_os_str().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("loof-library-files-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("directory");
        let path = directory.join(name);
        std::fs::write(&path, bytes).expect("file");
        path
    }

    #[test]
    fn each_tab_accepts_its_own_extensions_without_regard_to_case() {
        assert!(accepts(LibraryTab::Themes, Path::new("a.gloof-theme")));
        assert!(accepts(LibraryTab::Themes, Path::new("a.TOML")));
        // A layer is a Theme file too: the Layers tab imports what the Themes tab does.
        assert!(accepts(LibraryTab::Layers, Path::new("a.gloof-theme")));
        assert_eq!(
            extensions(LibraryTab::Layers),
            extensions(LibraryTab::Themes)
        );
        assert!(accepts(
            LibraryTab::Effects,
            Path::new("dir/a.Gloof-Effect")
        ));
        assert!(accepts(LibraryTab::Modules, Path::new("a.gloof-module")));
        assert!(!accepts(LibraryTab::Modules, Path::new("a.gloof-effect")));
        assert!(!accepts(LibraryTab::Themes, Path::new("a")));
        assert!(accepts(LibraryTab::Setups, Path::new("a.Gloof-Setup")));
        assert!(!accepts(LibraryTab::Setups, Path::new("a.toml")));
        assert_eq!(extensions_label(LibraryTab::Setups), ".gloof-setup");
        assert_eq!(extensions_label(LibraryTab::Modules), ".gloof-module");
        assert_eq!(
            extensions_label(LibraryTab::Themes),
            ".gloof-theme or .toml"
        );
    }

    #[test]
    fn a_double_click_opens_a_theme_an_effect_or_a_shared_desktop() {
        assert_eq!(
            opened_tab(Path::new(r"C:\a\Nord.Gloof-Theme")),
            Some(LibraryTab::Themes)
        );
        assert_eq!(
            opened_tab(Path::new("aura.gloof-effect")),
            Some(LibraryTab::Effects)
        );
        assert_eq!(
            opened_tab(Path::new("harbor.gloof-setup")),
            Some(LibraryTab::Setups)
        );
        assert_eq!(opened_tab(Path::new("ticker.gloof-module")), None);
        assert_eq!(opened_tab(Path::new("nord.toml")), None);
        assert_eq!(opened_tab(Path::new("gloof-theme")), None);
    }

    #[test]
    fn a_theme_is_read_as_text_and_an_archive_as_base64() {
        let theme = temp("nord.gloof-theme", b"name = \"Nord\"\n");
        assert_eq!(
            import_action(LibraryTab::Themes, &theme),
            Ok(PackageAction::ImportTheme {
                content: "name = \"Nord\"\n".to_owned()
            })
        );
        let module = temp("ticker.gloof-module", b"PK\x03\x04");
        assert_eq!(
            import_action(LibraryTab::Modules, &module),
            Ok(PackageAction::ImportModule {
                filename: "ticker.gloof-module".to_owned(),
                archive_base64: "UEsDBA==".to_owned()
            })
        );
        let setup = temp("harbor.gloof-setup", b"PK");
        assert_eq!(
            import_action(LibraryTab::Setups, &setup),
            Ok(PackageAction::ImportSetup(ImportParams {
                filename: "harbor.gloof-setup".to_owned(),
                archive_base64: "UEsDBA==".to_owned(),
                conflict: Conflict::Ask,
            }))
        );
        let effect = temp("aura.gloof-effect", b"abc");
        assert_eq!(
            import_action(LibraryTab::Effects, &effect),
            Ok(PackageAction::ImportEffect {
                filename: "aura.gloof-effect".to_owned(),
                archive_base64: "YWJj".to_owned()
            })
        );
    }

    #[test]
    fn a_wrong_extension_a_missing_file_and_a_binary_theme_are_refused_with_a_reason() {
        let wrong = temp("a.gloof-effect", b"x");
        let error = import_action(LibraryTab::Modules, &wrong).expect_err("extension");
        assert!(error.contains(".gloof-module"), "{error}");
        let missing = std::env::temp_dir().join("loof-library-files-absent.gloof-module");
        assert!(import_action(LibraryTab::Modules, &missing).is_err());
        let binary = temp("b.gloof-theme", &[0xff, 0xfe, 0x00]);
        let error = import_action(LibraryTab::Themes, &binary).expect_err("utf-8");
        assert!(error.contains("UTF-8"), "{error}");
        assert!(import_action(LibraryTab::Setups, &wrong).is_err());
    }

    #[test]
    fn exports_are_written_where_chosen_and_the_directory_is_remembered() {
        let path = temp("seed.txt", b"x").with_file_name("export.gloof-theme");
        write_export(&path, b"name = \"X\"").expect("written");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "name = \"X\""
        );
        assert_eq!(directory_of(&path), path.parent().map(Path::to_path_buf));
        assert_eq!(directory_of(Path::new("loose.gloof-theme")), None);
        assert!(write_export(&path.join("nope").join("x"), b"x").is_err());
    }
}

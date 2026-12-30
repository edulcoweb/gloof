//! One-time adoption of the `loof` era's data by the gloof roots.
//!
//! The default profile used to live in `%APPDATA%\loof` and `%LOCALAPPDATA%\loof`. On its first
//! start, a gloof core copies that data into `%APPDATA%\gloof`, then writes [`ADOPTION_MARKER`]
//! there: adoption runs once per machine, whether there was anything to adopt or not, so an older
//! release installed later can never overwrite what gloof wrote since.
//!
//! - The legacy roaming root is **copied**, never moved: an older release reinstalled afterwards
//!   still finds its own data, frozen at the date of the adoption. `loof.toml` and its backups
//!   take the `gloof.toml` name; the generated reference doc is not copied (the core rewrites it).
//! - `settings-ui.json` is copied from the legacy local root. Caches, session files, logs and the
//!   daily installation stay behind: they are rebuilt or belong elsewhere.
//! - The taskbar recovery marker is **moved**: it has one owner, and only exists after a session
//!   that hid the taskbar ended without restoring it.
//! - What the gloof root already holds under an adopted name (a build of the renaming that ran
//!   before adoption existed) is set aside in a `pre-adoption-*` folder, never deleted.
//!
//! The copy goes to a staging folder first; entries reach their place by renames, and the marker is
//! written last. An interrupted adoption leaves no marker and runs again on the next start, from the
//! legacy root, which it never modified.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    CONFIG_FILE, LEGACY_CONFIG_FILE, Profile, SETTINGS_UI_FILE, TASKBAR_RECOVERY_MARKER_FILE,
};

/// File of the gloof roaming root telling that adoption ran.
pub const ADOPTION_MARKER: &str = "adopted-from-loof.state";

/// Generated file of the legacy roaming root that adoption leaves behind.
const LEGACY_REFERENCE_FILE: &str = "loof-reference.md";
const STAGING_PREFIX: &str = ".adoption-";
const SET_ASIDE_PREFIX: &str = "pre-adoption-";
const MARKER_VERSION: u32 = 1;

/// The roots one adoption reads and writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    /// `%APPDATA%\gloof`.
    pub roaming: PathBuf,
    /// `%APPDATA%\loof`.
    pub legacy_roaming: PathBuf,
    /// `%LOCALAPPDATA%\loof`.
    pub legacy_local: PathBuf,
}

impl Roots {
    /// The roots of the default profile; `None` when Windows does not name the user folders.
    pub fn default_profile() -> Option<Self> {
        let profile = Profile::DEFAULT;
        Some(Self {
            roaming: profile.roaming_dir()?,
            legacy_roaming: profile.legacy_roaming_dir()?,
            legacy_local: profile.legacy_local_dir()?,
        })
    }
}

/// What an adoption did.
#[derive(Debug, PartialEq, Eq)]
pub enum Adoption {
    /// The marker was already there: nothing was read or written.
    AlreadyDone,
    /// No data of the `loof` era: only the marker was written.
    NothingToAdopt,
    /// The data of the `loof` era now lives in the gloof root.
    Adopted(Report),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files copied from the legacy roots.
    pub files: usize,
    /// Folder that received what the gloof root held under an adopted name.
    pub set_aside: Option<PathBuf>,
    /// What happened to the taskbar recovery marker of the `loof` era.
    pub taskbar_marker: MarkerMove,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum MarkerMove {
    /// The `loof` era left no marker.
    #[default]
    Absent,
    /// The marker now lives in the gloof root.
    Moved,
    /// The gloof root already holds a marker: the legacy one stays where it is.
    KeptBoth,
}

/// Adopts the default profile's legacy data. Only the default profile has any: named profiles are
/// development sessions and start afresh.
pub fn adopt_default_profile() -> io::Result<Adoption> {
    let roots = Roots::default_profile()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "user folders are unknown"))?;
    adopt(&roots)
}

/// [`adopt_default_profile`] against explicit roots.
pub fn adopt(roots: &Roots) -> io::Result<Adoption> {
    let marker = roots.roaming.join(ADOPTION_MARKER);
    if marker.exists() {
        return Ok(Adoption::AlreadyDone);
    }
    fs::create_dir_all(&roots.roaming)?;
    remove_stale_staging(&roots.roaming);
    let legacy_marker = roots.legacy_local.join(TASKBAR_RECOVERY_MARKER_FILE);
    let legacy_ui = roots.legacy_local.join(SETTINGS_UI_FILE);
    let has_legacy = has_entries(&roots.legacy_roaming) || legacy_ui.is_file();
    if !has_legacy && !legacy_marker.is_file() {
        write_marker(&marker, false, roots, None)?;
        return Ok(Adoption::NothingToAdopt);
    }

    let mut report = Report::default();
    if has_legacy {
        let staging = roots.roaming.join(format!("{STAGING_PREFIX}{}", unique()));
        let staged = stage(roots, &legacy_ui, &staging, &mut report.files);
        let placed = staged.and_then(|()| place(&staging, &roots.roaming, &mut report.set_aside));
        let _ = fs::remove_dir_all(&staging);
        placed?;
    }
    report.taskbar_marker = move_taskbar_marker(
        &legacy_marker,
        &roots.roaming.join(TASKBAR_RECOVERY_MARKER_FILE),
    )?;
    write_marker(&marker, true, roots, report.set_aside.as_deref())?;
    Ok(Adoption::Adopted(report))
}

/// Copies what adoption takes into `staging`, under its gloof names.
fn stage(roots: &Roots, legacy_ui: &Path, staging: &Path, files: &mut usize) -> io::Result<()> {
    fs::create_dir_all(staging)?;
    if roots.legacy_roaming.is_dir() {
        for entry in fs::read_dir(&roots.legacy_roaming)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(adopted) = adopted_name(&name.to_string_lossy()) else {
                continue;
            };
            copy_entry(&entry.path(), &staging.join(adopted), files)?;
        }
    }
    if legacy_ui.is_file() {
        fs::copy(legacy_ui, staging.join(SETTINGS_UI_FILE))?;
        *files += 1;
    }
    Ok(())
}

/// Gloof name of a top-level entry of the legacy roaming root, `None` for what stays behind.
fn adopted_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    if lower == LEGACY_REFERENCE_FILE
        || lower == TASKBAR_RECOVERY_MARKER_FILE
        || lower == ADOPTION_MARKER
        || lower.starts_with(STAGING_PREFIX)
        || lower.starts_with(SET_ASIDE_PREFIX)
    {
        return None;
    }
    // `loof.toml` and its backups (`loof.toml.bak`, `loof.toml.v11.<date>.bak`…).
    match lower.strip_prefix(LEGACY_CONFIG_FILE) {
        Some(rest) if rest.is_empty() || rest.starts_with('.') => Some(format!(
            "{CONFIG_FILE}{}",
            &name[LEGACY_CONFIG_FILE.len()..]
        )),
        _ => Some(name.to_owned()),
    }
}

/// Copies a file or a folder tree. Links and junctions are skipped, never followed.
fn copy_entry(source: &Path, target: &Path, files: &mut usize) -> io::Result<()> {
    let kind = fs::symlink_metadata(source)?.file_type();
    if kind.is_symlink() {
        return Ok(());
    }
    if kind.is_dir() {
        fs::create_dir_all(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_entry(&entry.path(), &target.join(entry.file_name()), files)?;
        }
    } else {
        fs::copy(source, target)?;
        *files += 1;
    }
    Ok(())
}

/// Moves each staged entry into `roaming`, setting aside what is already there under its name.
fn place(staging: &Path, roaming: &Path, set_aside: &mut Option<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(staging)? {
        let entry = entry?;
        let target = roaming.join(entry.file_name());
        if fs::symlink_metadata(&target).is_ok() {
            let folder = match set_aside {
                Some(folder) => folder.clone(),
                None => {
                    let folder = roaming.join(format!("{SET_ASIDE_PREFIX}{}", unique()));
                    fs::create_dir_all(&folder)?;
                    set_aside.insert(folder).clone()
                }
            };
            fs::rename(&target, folder.join(entry.file_name()))?;
        }
        fs::rename(entry.path(), &target)?;
    }
    Ok(())
}

fn move_taskbar_marker(legacy: &Path, target: &Path) -> io::Result<MarkerMove> {
    if !legacy.is_file() {
        return Ok(MarkerMove::Absent);
    }
    if target.exists() {
        return Ok(MarkerMove::KeptBoth);
    }
    if fs::rename(legacy, target).is_err() {
        // Another volume: copy, then remove the original.
        fs::copy(legacy, target)?;
        fs::remove_file(legacy)?;
    }
    Ok(MarkerMove::Moved)
}

fn write_marker(
    marker: &Path,
    adopted: bool,
    roots: &Roots,
    set_aside: Option<&Path>,
) -> io::Result<()> {
    let mut body = format!(
        "version={MARKER_VERSION}\nadopted={adopted}\nat={}\nfrom={}\n",
        unix_seconds(),
        roots.legacy_roaming.display()
    );
    if let Some(folder) = set_aside {
        body.push_str(&format!("set_aside={}\n", folder.display()));
    }
    let temporary = marker.with_extension("state.tmp");
    fs::write(&temporary, body)?;
    fs::rename(&temporary, marker)
}

/// Staging folders an interrupted adoption left behind.
fn remove_stale_staging(roaming: &Path) {
    let Ok(entries) = fs::read_dir(roaming) else {
        return;
    };
    for entry in entries.flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(STAGING_PREFIX)
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn has_entries(directory: &Path) -> bool {
    fs::read_dir(directory).is_ok_and(|mut entries| entries.next().is_some())
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn unique() -> String {
    format!("{}-{}", unix_seconds(), std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("loof-profile-adopt-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn roots(&self) -> Roots {
            Roots {
                roaming: self.0.join("Roaming").join("gloof"),
                legacy_roaming: self.0.join("Roaming").join("loof"),
                legacy_local: self.0.join("Local").join("loof"),
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    /// A machine of the `loof` era: configuration, backups, a Theme, per-surface state, the
    /// generated reference doc, Settings preferences, caches and a taskbar marker.
    fn legacy_machine(roots: &Roots) {
        write(
            &roots.legacy_roaming.join("loof.toml"),
            "[behavior]\nversion = 8\n",
        );
        write(
            &roots.legacy_roaming.join("loof.toml.v7.20261001.bak"),
            "old",
        );
        write(
            &roots.legacy_roaming.join("themes/mine/theme.css"),
            ":root {}",
        );
        write(
            &roots.legacy_roaming.join("dock-taskbar.json"),
            "{\"pinned\":[]}",
        );
        write(&roots.legacy_roaming.join("loof-reference.md"), "# loof");
        write(
            &roots.legacy_local.join("settings-ui.json"),
            "{\"developer_mode\":true}",
        );
        write(&roots.legacy_local.join("icons/app.png"), "png");
        write(&roots.legacy_local.join("settings-connection.json"), "{}");
        write(&roots.legacy_local.join("bin/loof-core.exe"), "exe");
        write(
            &roots.legacy_local.join("taskbar-recovery.state"),
            "version=1\nprevious_abm_state=0\n",
        );
    }

    #[test]
    fn a_machine_of_the_loof_era_is_adopted_once_and_its_roots_stay_intact() {
        let scratch = Scratch::new("adopt");
        let roots = scratch.roots();
        legacy_machine(&roots);

        let Adoption::Adopted(report) = adopt(&roots).unwrap() else {
            panic!("nothing adopted");
        };
        let gloof = &roots.roaming;
        assert_eq!(read(&gloof.join("gloof.toml")), "[behavior]\nversion = 8\n");
        assert_eq!(read(&gloof.join("gloof.toml.v7.20261001.bak")), "old");
        assert_eq!(read(&gloof.join("themes/mine/theme.css")), ":root {}");
        assert_eq!(read(&gloof.join("dock-taskbar.json")), "{\"pinned\":[]}");
        assert_eq!(
            read(&gloof.join("settings-ui.json")),
            "{\"developer_mode\":true}"
        );
        assert_eq!(report.files, 5);
        assert_eq!(report.set_aside, None);
        // Left behind: the generated doc, caches, session files, the daily installation.
        for name in [
            "loof-reference.md",
            "loof.toml",
            "icons",
            "bin",
            "settings-connection.json",
        ] {
            assert!(!gloof.join(name).exists(), "{name}");
        }
        // The marker moved; everything else of the legacy roots is untouched.
        assert_eq!(report.taskbar_marker, MarkerMove::Moved);
        assert!(gloof.join("taskbar-recovery.state").is_file());
        assert!(!roots.legacy_local.join("taskbar-recovery.state").exists());
        assert_eq!(
            read(&roots.legacy_roaming.join("loof.toml")),
            "[behavior]\nversion = 8\n"
        );
        assert!(roots.legacy_local.join("settings-ui.json").is_file());
        assert!(read(&gloof.join(ADOPTION_MARKER)).contains("adopted=true"));
        // No staging folder survives.
        assert!(fs::read_dir(gloof).unwrap().flatten().all(|entry| {
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(STAGING_PREFIX)
        }));

        // Once: a later change in the legacy root is never brought over.
        write(
            &roots.legacy_roaming.join("loof.toml"),
            "changed by an older release",
        );
        write(&gloof.join("gloof.toml"), "edited in gloof");
        assert_eq!(adopt(&roots).unwrap(), Adoption::AlreadyDone);
        assert_eq!(read(&gloof.join("gloof.toml")), "edited in gloof");
    }

    #[test]
    fn a_fresh_machine_only_records_that_adoption_ran() {
        let scratch = Scratch::new("fresh");
        let roots = scratch.roots();
        assert_eq!(adopt(&roots).unwrap(), Adoption::NothingToAdopt);
        assert!(read(&roots.roaming.join(ADOPTION_MARKER)).contains("adopted=false"));
        // An older release installed afterwards does not get adopted over gloof's own data.
        write(&roots.legacy_roaming.join("loof.toml"), "older");
        assert_eq!(adopt(&roots).unwrap(), Adoption::AlreadyDone);
        assert!(!roots.roaming.join("gloof.toml").exists());
    }

    #[test]
    fn what_a_build_wrote_before_adoption_is_set_aside_not_lost() {
        let scratch = Scratch::new("aside");
        let roots = scratch.roots();
        legacy_machine(&roots);
        // A build of the renaming without adoption started on defaults, and logs exist.
        write(&roots.roaming.join("gloof.toml"), "defaults");
        write(&roots.roaming.join("logs/crash.log"), "log");

        let Adoption::Adopted(report) = adopt(&roots).unwrap() else {
            panic!("nothing adopted");
        };
        let aside = report.set_aside.expect("the defaults are set aside");
        assert!(aside.starts_with(&roots.roaming));
        assert_eq!(read(&aside.join("gloof.toml")), "defaults");
        assert_eq!(
            read(&roots.roaming.join("gloof.toml")),
            "[behavior]\nversion = 8\n"
        );
        // Logs are not an adopted name: they stay in place.
        assert_eq!(read(&roots.roaming.join("logs/crash.log")), "log");
        assert!(read(&roots.roaming.join(ADOPTION_MARKER)).contains("set_aside="));
    }

    #[test]
    fn a_gloof_marker_wins_over_the_legacy_one() {
        let scratch = Scratch::new("marker");
        let roots = scratch.roots();
        legacy_machine(&roots);
        write(&roots.roaming.join("taskbar-recovery.state"), "gloof");
        let Adoption::Adopted(report) = adopt(&roots).unwrap() else {
            panic!("nothing adopted");
        };
        assert_eq!(report.taskbar_marker, MarkerMove::KeptBoth);
        assert_eq!(read(&roots.roaming.join("taskbar-recovery.state")), "gloof");
        assert!(roots.legacy_local.join("taskbar-recovery.state").is_file());
    }

    #[test]
    fn a_lone_legacy_marker_is_still_moved() {
        let scratch = Scratch::new("lone");
        let roots = scratch.roots();
        write(&roots.legacy_local.join("taskbar-recovery.state"), "m");
        let Adoption::Adopted(report) = adopt(&roots).unwrap() else {
            panic!("the marker is adopted");
        };
        assert_eq!(report.taskbar_marker, MarkerMove::Moved);
        assert_eq!(report.files, 0);
        assert_eq!(read(&roots.roaming.join("taskbar-recovery.state")), "m");
    }

    #[test]
    fn an_interrupted_adoption_runs_again_from_the_intact_legacy_root() {
        let scratch = Scratch::new("again");
        let roots = scratch.roots();
        legacy_machine(&roots);
        // Interrupted: a staging folder and one entry already placed, no marker.
        write(&roots.roaming.join(".adoption-1-1/gloof.toml"), "partial");
        write(&roots.roaming.join("themes/mine/theme.css"), ":root {}");

        let Adoption::Adopted(report) = adopt(&roots).unwrap() else {
            panic!("nothing adopted");
        };
        assert!(!roots.roaming.join(".adoption-1-1").exists());
        assert_eq!(
            read(&roots.roaming.join("gloof.toml")),
            "[behavior]\nversion = 8\n"
        );
        assert!(report.set_aside.unwrap().join("themes").is_dir());
    }

    #[test]
    fn only_the_configuration_and_its_backups_change_name() {
        assert_eq!(adopted_name("loof.toml").as_deref(), Some("gloof.toml"));
        assert_eq!(
            adopted_name("loof.toml.bak").as_deref(),
            Some("gloof.toml.bak")
        );
        assert_eq!(
            adopted_name("loof.toml.set-aside.bak").as_deref(),
            Some("gloof.toml.set-aside.bak")
        );
        assert_eq!(
            adopted_name("loof.tomlish").as_deref(),
            Some("loof.tomlish")
        );
        assert_eq!(adopted_name("themes").as_deref(), Some("themes"));
        for skipped in [
            "loof-reference.md",
            ADOPTION_MARKER,
            ".adoption-1-2",
            "pre-adoption-3",
        ] {
            assert_eq!(adopted_name(skipped), None, "{skipped}");
        }
    }
}

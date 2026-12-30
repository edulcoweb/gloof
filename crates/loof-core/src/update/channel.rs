//! The release channel this installation follows.
//!
//! Velopack inscribes a channel in each package (`current\sq.version`), and after an apply the
//! installation would follow whatever channel the applied package names: a release promoted from
//! `beta` to `stable` without a rebuild still says `beta`. gloof therefore always tells Velopack
//! the channel to read (`ExplicitChannel`), from the user's choice in `update\channel.json`, and
//! writes that choice down before any swap ([`freeze`]). The inscribed channel is only the default
//! of a fresh installation.
//!
//! A public installation follows a public channel (`beta`, `stable`) only: a file naming
//! anything else is ignored. The disposable identity, whose packages are on a test channel (`b1`),
//! may follow any well-formed name, which its tests write by hand; its channel cannot be chosen
//! from Settings.

use std::io;
use std::path::Path;

use loof_ipc::update::Channel;
use loof_profile::install;
use loof_update::channel::{is_valid_name, load_channel, save_channel};

/// The manifest of the installed release, in `current\`.
const MANIFEST_FILE: &str = "sq.version";

/// The channel inscribed in the installed package.
pub(super) fn inscribed(root: &Path) -> io::Result<String> {
    let path = install::current_dir(root).join(MANIFEST_FILE);
    let in_path = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path)
        .map_err(|error| io::Error::new(error.kind(), in_path(&error)))?;
    let manifest = velopack::bundle::read_manifest_from_string(&text)
        .map_err(|error| io::Error::other(in_path(&error)))?;
    if is_valid_name(&manifest.channel) {
        Ok(manifest.channel)
    } else {
        Err(io::Error::other(format!(
            "{} names no valid channel ({:?})",
            path.display(),
            manifest.channel
        )))
    }
}

/// Whether an installation whose package names `inscribed` may follow `chosen`: a public channel
/// always; a test channel only when the package itself is on a test channel.
fn admissible(chosen: &str, inscribed: Option<&str>) -> bool {
    Channel::from_name(chosen).is_some()
        || inscribed.is_some_and(|inscribed| Channel::from_name(inscribed).is_none())
}

/// The channel followed, and whether it comes from a choice written in `update\channel.json`.
struct Resolved {
    name: String,
    written: bool,
}

fn resolve(root: &Path) -> io::Result<Resolved> {
    let inscribed = inscribed(root);
    match load_channel(root) {
        Ok(Some(name)) if admissible(&name, inscribed.as_deref().ok()) => {
            return Ok(Resolved {
                name,
                written: true,
            });
        }
        Ok(Some(name)) => eprintln!(
            "[loof-core] update\\channel.json names {name:?}, which this installation does not follow: ignored"
        ),
        Ok(None) => {}
        Err(error) => eprintln!("[loof-core] update\\channel.json ignored: {error}"),
    }
    inscribed.map(|name| Resolved {
        name,
        written: false,
    })
}

/// The channel this installation follows: the admissible choice of `update\channel.json`, else
/// the inscribed one. An error only when neither exists (no readable `sq.version`).
pub(super) fn followed(root: &Path) -> io::Result<String> {
    resolve(root).map(|resolved| resolved.name)
}

/// Before a swap: the followed channel, written to `update\channel.json` when it was not (absent,
/// damaged or not admissible), so that the next package cannot move this installation to the
/// channel it names. A failure to write it refuses the update.
pub(super) fn freeze(root: &Path) -> io::Result<String> {
    let resolved = resolve(root)?;
    if !resolved.written {
        save_channel(root, &resolved.name).map_err(|error| {
            io::Error::other(format!(
                "the update channel was not written down ({error}): update refused"
            ))
        })?;
        eprintln!(
            "[loof-core] update channel {:?} written down before the swap",
            resolved.name
        );
    }
    Ok(resolved.name)
}

/// The user's choice from Settings.
pub(super) fn choose(root: &Path, channel: Channel) -> io::Result<()> {
    save_channel(root, channel.as_str())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use loof_profile::install::update as files;
    use std::path::PathBuf;

    /// A temporary install root, removed on drop.
    pub struct Root(pub PathBuf);

    impl Root {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "loof-core-channel-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(install::current_dir(&path)).unwrap();
            Self(path)
        }

        /// Installs a package of `version` inscribed with `channel`, as `Update.exe` leaves it.
        pub fn with_package(self, version: &str, channel: &str) -> Self {
            std::fs::write(
                install::current_dir(&self.0).join(MANIFEST_FILE),
                format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package><metadata><id>gloof</id>\
                     <version>{version}</version><title>gloof</title><mainExe>gloof-core.exe</mainExe>\
                     <channel>{channel}</channel></metadata></package>"
                ),
            )
            .unwrap();
            std::fs::write(install::update_exe(&self.0), b"").unwrap();
            self
        }

        /// Velopack's view of this root, as `Update.exe` would give it to the running core.
        pub fn locator(&self) -> velopack::locator::VelopackLocatorConfig {
            let current = install::current_dir(&self.0);
            velopack::locator::VelopackLocatorConfig {
                RootAppDir: self.0.clone(),
                UpdateExePath: install::update_exe(&self.0),
                PackagesDir: self.0.join("packages"),
                ManifestPath: current.join(MANIFEST_FILE),
                CurrentBinaryDir: current,
                IsPortable: false,
            }
        }

        pub fn choice(&self) -> Option<String> {
            load_channel(&self.0).unwrap()
        }

        pub fn write_choice(&self, body: &str) {
            let file = files::channel_file(&self.0);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, body).unwrap();
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_inscribed_channel_is_the_default_and_a_valid_choice_wins() {
        let root = Root::new("followed").with_package("0.4.2", "beta");
        assert_eq!(inscribed(&root.0).unwrap(), "beta");
        assert_eq!(followed(&root.0).unwrap(), "beta");
        choose(&root.0, Channel::Stable).unwrap();
        assert_eq!(followed(&root.0).unwrap(), "stable");
        // A rollback re-inscribes N-1's channel: the choice still wins.
        let root = root.with_package("0.4.1", "alpha");
        assert_eq!(followed(&root.0).unwrap(), "stable");
    }

    #[test]
    fn a_damaged_or_foreign_choice_is_ignored_for_the_inscribed_channel() {
        let root = Root::new("ignored").with_package("0.4.2", "beta");
        for body in [
            "{ not json",
            "",
            r#"{"channel":""}"#,
            r#"{"channel":"../x"}"#,
            // A test channel on a public installation.
            r#"{"channel":"b1"}"#,
            // The retired alpha channel (2026-10-26).
            r#"{"channel":"alpha"}"#,
            r#"{"channel":"Stable"}"#,
        ] {
            root.write_choice(body);
            assert_eq!(followed(&root.0).unwrap(), "beta", "{body:?}");
        }
    }

    #[test]
    fn the_disposable_identity_may_follow_a_test_channel_written_by_hand() {
        let root = Root::new("probe").with_package("0.1.0-b1.51", "b1");
        assert_eq!(followed(&root.0).unwrap(), "b1");
        root.write_choice(r#"{"channel":"b2"}"#);
        assert_eq!(followed(&root.0).unwrap(), "b2");
        root.write_choice(r#"{"channel":"beta"}"#);
        assert_eq!(followed(&root.0).unwrap(), "beta");
    }

    #[test]
    fn without_a_package_manifest_nothing_is_followed() {
        let root = Root::new("bare");
        assert!(followed(&root.0).is_err());
        // A choice alone is enough for a public channel, never for a test one.
        choose(&root.0, Channel::Beta).unwrap();
        assert_eq!(followed(&root.0).unwrap(), "beta");
        root.write_choice(r#"{"channel":"b1"}"#);
        assert!(followed(&root.0).is_err());
        assert!(freeze(&root.0).is_err());
    }

    #[test]
    fn freezing_writes_the_followed_channel_down_once() {
        let root = Root::new("freeze").with_package("0.4.2", "stable");
        assert_eq!(root.choice(), None);
        assert_eq!(freeze(&root.0).unwrap(), "stable");
        assert_eq!(root.choice().as_deref(), Some("stable"));
        // N is a promoted package that still names beta: the installation keeps reading stable.
        let root = root.with_package("0.5.0", "beta");
        assert_eq!(followed(&root.0).unwrap(), "stable");
        assert_eq!(freeze(&root.0).unwrap(), "stable");
        // A damaged file is replaced by the channel followed meanwhile, the inscribed one.
        root.write_choice("{ not json");
        assert_eq!(freeze(&root.0).unwrap(), "beta");
        assert_eq!(root.choice().as_deref(), Some("beta"));
    }

    #[test]
    fn a_choice_that_cannot_be_written_refuses_the_freeze() {
        let root = Root::new("unwritable").with_package("0.4.2", "beta");
        // `update` is a file: nothing can be written under it.
        std::fs::write(files::dir(&root.0), b"").unwrap();
        let error = freeze(&root.0).unwrap_err();
        assert!(error.to_string().contains("update refused"), "{error}");
        assert!(choose(&root.0, Channel::Stable).is_err());
    }
}

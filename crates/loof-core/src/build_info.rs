//! What the core says of its own build and installation, for Settings to show which gloof
//! runs: the public release, the developer's daily installation or a development build.
//!
//! The installation comes from where the executable runs ([`loof_profile::install::install_kind`]),
//! the commit from `LOOF_BUILD_PROVENANCE` as `dev-run.ps1` and `package.ps1` set it
//! for the build (`DEV 1a2b3c4d+dirty @ worktree`, `DAILY 1a2b3c4d @ main`,
//! `RELEASE 1a2b3c4d @ package`). A plain `cargo build` records none.

use std::path::Path;

use loof_ipc::settings::{BuildInfo, Provenance};
use loof_profile::install::{InstallKind, install_kind};

/// The day of the build (`YYYY-MM-DD`, UTC), see `build.rs`.
const BUILD_DATE: &str = env!("LOOF_BUILD_DATE");
/// The provenance string of the build environment, when the build recorded one.
const RECORDED: Option<&str> = option_env!("LOOF_BUILD_PROVENANCE");

/// The build information of this process.
pub(crate) fn current() -> BuildInfo {
    let exe = std::env::current_exe().unwrap_or_default();
    let profile = loof_profile::Profile::current()
        .ok()
        .and_then(loof_profile::Profile::name);
    describe(&exe, install_kind(&exe), profile, RECORDED, BUILD_DATE)
}

/// [`current`] against explicit inputs.
fn describe(
    exe: &Path,
    kind: InstallKind,
    profile: Option<&str>,
    recorded: Option<&str>,
    built: &str,
) -> BuildInfo {
    let (commit, dirty) = recorded.and_then(commit_of).unwrap_or_default();
    BuildInfo {
        provenance: match kind {
            InstallKind::Public => Provenance::Public,
            InstallKind::Daily => Provenance::Daily,
            InstallKind::Development => Provenance::Development,
        },
        commit,
        dirty,
        built: built.to_owned(),
        exe: exe.display().to_string(),
        profile: profile.unwrap_or_default().to_owned(),
    }
}

/// The commit of a provenance string (`<KIND> <commit>[+dirty] @ <where>`) and whether the working
/// tree was dirty. The second word only counts when it is a commit hash: the real-test scripts
/// record a profile there (`TEST default @ shell-realtest`).
fn commit_of(recorded: &str) -> Option<(String, bool)> {
    let word = recorded.split_whitespace().nth(1)?;
    let (hash, dirty) = match word.strip_suffix("+dirty") {
        Some(hash) => (hash, true),
        None => (word, false),
    };
    let is_hash = (7..=40).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_hexdigit());
    is_hash.then(|| (hash.to_ascii_lowercase(), dirty))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commit_comes_from_the_second_word_of_the_provenance() {
        assert_eq!(
            commit_of("DEV 1a2b3c4d @ roadmap-discussion-c8098b"),
            Some(("1a2b3c4d".into(), false))
        );
        assert_eq!(
            commit_of("DEV 1A2B3C4D+dirty @ roadmap"),
            Some(("1a2b3c4d".into(), true))
        );
        assert_eq!(
            commit_of("DAILY 0123456789abcdef0123456789abcdef01234567 @ main"),
            Some(("0123456789abcdef0123456789abcdef01234567".into(), false))
        );
    }

    #[test]
    fn a_provenance_without_a_commit_gives_none() {
        for recorded in [
            "",
            "DEV",
            "DEV unknown @ main",
            "TEST default @ shell-realtest",
            "TEST-RELEASE abc @ x",
            "DEV 1a2b3c4dzz @ x",
            "DEV +dirty @ x",
        ] {
            assert_eq!(commit_of(recorded), None, "{recorded:?}");
        }
    }

    #[test]
    fn the_installation_the_profile_and_the_day_are_reported() {
        let exe = Path::new(r"C:\Users\alex\AppData\Local\gloof-daily\bin\gloof-core.exe");
        let build = describe(
            exe,
            InstallKind::Daily,
            Some("work"),
            Some("DAILY 1a2b3c4d @ main"),
            "2026-10-20",
        );
        assert_eq!(build.provenance, Provenance::Daily);
        assert_eq!(build.commit, "1a2b3c4d");
        assert!(!build.dirty);
        assert_eq!(build.built, "2026-10-20");
        assert_eq!(build.exe, exe.display().to_string());
        assert_eq!(build.profile, "work");

        // The public release records nothing; the default profile has no name.
        let public = describe(exe, InstallKind::Public, None, None, "2026-10-08");
        assert_eq!(public.provenance, Provenance::Public);
        assert_eq!(public.commit, "");
        assert_eq!(public.profile, "");

        let dev = describe(
            exe,
            InstallKind::Development,
            None,
            Some("DEV 1a2b3c4d+dirty @ wt"),
            "2026-10-20",
        );
        assert_eq!(dev.provenance, Provenance::Development);
        assert!(dev.dirty);
    }

    #[test]
    fn this_test_binary_is_a_development_build() {
        // The test executable runs from target\, never from an installation.
        assert_eq!(current().provenance, Provenance::Development);
        assert_eq!(current().built.len(), "2026-10-20".len());
    }
}

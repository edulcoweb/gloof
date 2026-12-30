//! Session profile: the single place that names on-disk roots, their files and kernel objects.
//!
//! The default profile keeps its data in `%APPDATA%\gloof`, the only durable root, and its caches
//! and session files in `%LOCALAPPDATA%\gloof`, the Velopack install root, which the uninstallation
//! removes. The `legacy_*` accessors name the roots of the `loof` era, read only to
//! adopt them. A named profile (`LOOF_PROFILE=<name>`) gets its own roaming and local roots and its
//! own instance mutex and event, so a candidate session can run next to the active shell without
//! sharing any state with it. Child processes inherit the variable.
//!
//! A candidate session (`LOOF_CANDIDATE=1`, named profile required) additionally owns no system
//! effect: it never hides the taskbar, reserves screen space, captures the notification area or
//! runs a command on the user's windows and applications.
//!
//! Logs live apart from both roots, under the public product name: see
//! [`Profile::logs_dir`] and [`logs`].

pub mod adopt;
pub mod crashes;
pub mod install;
pub mod logs;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Environment variable selecting the session profile. Absent or empty means the default profile.
pub const ENV: &str = "LOOF_PROFILE";
/// Environment variable marking a candidate session: `1`, or absent/empty for a normal session.
pub const CANDIDATE_ENV: &str = "LOOF_CANDIDATE";
/// Object name of the core single-instance mutex, scoped by [`Profile::object_name`]. The GPUI host
/// opens it to tell a restart or an update handoff from a core that died for good.
pub const CORE_INSTANCE_OBJECT: &str = "core.instance";
/// Object name of the Settings single-instance mutex, scoped by [`Profile::object_name`].
pub const SETTINGS_INSTANCE_OBJECT: &str = "settings.instance";
/// Object name of the uninstaller window's mutex, shared by every profile
/// ([`shared_object_name`]): one uninstallation at a time.
pub const SETTINGS_UNINSTALL_OBJECT: &str = "settings.uninstall";

/// File name of the taskbar recovery marker in the roaming root. Its format belongs to
/// `loof-winsys`; its place belongs here, the single source of on-disk paths.
pub const TASKBAR_RECOVERY_MARKER_FILE: &str = "taskbar-recovery.state";

/// Name of the configuration file in the roaming root.
pub const CONFIG_FILE: &str = "gloof.toml";
/// Name of the configuration file of the `loof` era, in the legacy roaming root.
pub const LEGACY_CONFIG_FILE: &str = "loof.toml";
/// Generated reference documentation written next to the configuration file.
pub const REFERENCE_FILE: &str = "gloof-reference.md";

/// Root name of the default profile, and prefix of the named profiles' roots.
const DEFAULT_DIR: &str = "gloof";
/// Root name of the `loof` era: never written, read only to adopt its data.
const LEGACY_DIR: &str = "loof";
/// Public product name of the log root, which is also the default roaming root.
const PUBLIC_DIR: &str = "gloof";
const LOGS_DIR: &str = "logs";
const ICONS_DIR: &str = "icons";
pub(crate) const SETTINGS_UI_FILE: &str = "settings-ui.json";
/// The unsaved changes of Settings, kept while they are pending.
pub(crate) const SETTINGS_DRAFTS_FILE: &str = "settings-drafts.json";
/// Name of the notes of the Scratchpad in the roaming root.
pub const SCRATCHPAD_FILE: &str = "scratchpad.txt";
const MAX_NAME_LEN: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    name: Option<String>,
    candidate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidProfile {
    Name(String),
    Candidate(String),
    CandidateWithoutProfile,
}

impl fmt::Display for InvalidProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Name(value) => write!(
                f,
                "invalid {ENV} value {value:?}: expected 1 to {MAX_NAME_LEN} characters among a-z, 0-9 and '-', not starting or ending with '-'"
            ),
            Self::Candidate(value) => {
                write!(f, "invalid {CANDIDATE_ENV} value {value:?}: expected 1")
            }
            Self::CandidateWithoutProfile => write!(
                f,
                "{CANDIDATE_ENV}=1 requires a named {ENV}: a candidate never runs in the default profile"
            ),
        }
    }
}

impl std::error::Error for InvalidProfile {}

impl Profile {
    pub const DEFAULT: Self = Self {
        name: None,
        candidate: false,
    };

    /// Profile of this process, read once from [`ENV`]. An invalid value is an error rather than a
    /// silent fallback: writing a candidate session into the default roots is the failure to avoid.
    pub fn current() -> Result<&'static Self, InvalidProfile> {
        static CURRENT: OnceLock<Result<Profile, InvalidProfile>> = OnceLock::new();
        CURRENT
            .get_or_init(|| {
                Self::parse(std::env::var(ENV).ok().as_deref())?
                    .with_candidate(std::env::var(CANDIDATE_ENV).ok().as_deref())
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    pub fn parse(value: Option<&str>) -> Result<Self, InvalidProfile> {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return Ok(Self::DEFAULT);
        };
        let valid = value.len() <= MAX_NAME_LEN
            && !value.starts_with('-')
            && !value.ends_with('-')
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if valid {
            Ok(Self {
                name: Some(value.to_owned()),
                candidate: false,
            })
        } else {
            Err(InvalidProfile::Name(value.to_owned()))
        }
    }

    /// Applies the candidate marker. Only a named profile may be a candidate.
    pub fn with_candidate(self, value: Option<&str>) -> Result<Self, InvalidProfile> {
        let candidate = match value.filter(|value| !value.is_empty()) {
            None => false,
            Some("1") => true,
            Some(other) => return Err(InvalidProfile::Candidate(other.to_owned())),
        };
        if candidate && self.is_default() {
            return Err(InvalidProfile::CandidateWithoutProfile);
        }
        Ok(Self { candidate, ..self })
    }

    /// A candidate session owns no system effect (taskbar, AppBar, notification area, commands).
    pub fn is_candidate(&self) -> bool {
        self.candidate
    }

    /// Whether this session may act on the shell and on the user's windows and applications.
    pub fn owns_system_effects(&self) -> bool {
        !self.candidate
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn is_default(&self) -> bool {
        self.name.is_none()
    }

    /// Directory name under the roaming and local roots: `gloof`, or `gloof-profile-<name>`.
    pub fn dir_name(&self) -> String {
        dir_name_with(DEFAULT_DIR, self.name.as_deref())
    }

    /// Directory name of the `loof` era: `loof`, or `loof-profile-<name>`.
    pub fn legacy_dir_name(&self) -> String {
        dir_name_with(LEGACY_DIR, self.name.as_deref())
    }

    /// `%APPDATA%\<dir>`, the only durable root: configuration, themes, effects, modules,
    /// per-surface state, Settings preferences and the taskbar recovery marker.
    pub fn roaming_dir(&self) -> Option<PathBuf> {
        dirs::config_dir().map(|root| root.join(self.dir_name()))
    }

    /// `%LOCALAPPDATA%\<dir>`: caches and session files only. For the default profile it is the
    /// Velopack install root, removed with everything in it by the uninstallation.
    pub fn local_dir(&self) -> Option<PathBuf> {
        dirs::data_local_dir().map(|root| root.join(self.dir_name()))
    }

    /// `%APPDATA%\<legacy dir>`, the roaming root of the `loof` era.
    pub fn legacy_roaming_dir(&self) -> Option<PathBuf> {
        dirs::config_dir().map(|root| root.join(self.legacy_dir_name()))
    }

    /// `%LOCALAPPDATA%\<legacy dir>`, the local root of the `loof` era.
    pub fn legacy_local_dir(&self) -> Option<PathBuf> {
        dirs::data_local_dir().map(|root| root.join(self.legacy_dir_name()))
    }

    /// `<roaming root>\gloof.toml`: the configuration of this profile.
    pub fn config_file(&self) -> Option<PathBuf> {
        self.roaming_dir().map(|root| root.join(CONFIG_FILE))
    }

    /// `<local root>\icons`: the icon cache, rebuilt when missing.
    pub fn icon_cache_dir(&self) -> Option<PathBuf> {
        self.local_dir().map(|root| root.join(ICONS_DIR))
    }

    /// `<roaming root>\settings-ui.json`: the user's Settings preferences (navigation, developer
    /// mode), kept across reinstallations.
    pub fn settings_ui_file(&self) -> Option<PathBuf> {
        self.roaming_dir().map(|root| root.join(SETTINGS_UI_FILE))
    }

    /// `<roaming root>\settings-drafts.json`: the changes Settings has not saved yet, written while
    /// they are pending and removed once they are saved or discarded, so that a Settings that ends
    /// without being asked offers them again at its next start.
    pub fn settings_drafts_file(&self) -> Option<PathBuf> {
        self.roaming_dir()
            .map(|root| root.join(SETTINGS_DRAFTS_FILE))
    }

    /// `<roaming root>\scratchpad.txt`: the notes of the Scratchpad, plain UTF-8 text the GPUI
    /// host alone reads and writes. They are the user's, so they stay across reinstallations and
    /// belong to no log, bundle or cache.
    pub fn scratchpad_file(&self) -> Option<PathBuf> {
        self.roaming_dir().map(|root| root.join(SCRATCHPAD_FILE))
    }

    /// `%APPDATA%\gloof\logs`, or `%APPDATA%\gloof\logs\profile-<name>` for a named profile: the
    /// only source of the log folder, which holds nothing but logs. It survives the
    /// uninstallation, which removes `%LOCALAPPDATA%\gloof`.
    pub fn logs_dir(&self) -> Option<PathBuf> {
        dirs::config_dir().map(|appdata| self.logs_dir_in(&appdata))
    }

    /// `<roaming root>\taskbar-recovery.state`: the undo journal of the taskbar mutations.
    /// It lives in the durable root: an uninstallation that could not restore the taskbar must not
    /// remove it with the Velopack root.
    pub fn taskbar_recovery_marker(&self) -> Option<PathBuf> {
        self.roaming_dir()
            .map(|root| root.join(TASKBAR_RECOVERY_MARKER_FILE))
    }

    /// `<legacy local root>\taskbar-recovery.state`, where the `loof` era kept the marker.
    pub fn legacy_taskbar_recovery_marker(&self) -> Option<PathBuf> {
        self.legacy_local_dir()
            .map(|root| root.join(TASKBAR_RECOVERY_MARKER_FILE))
    }

    fn logs_dir_in(&self, appdata: &Path) -> PathBuf {
        let logs = public_roaming_dir_in(appdata).join(LOGS_DIR);
        match &self.name {
            None => logs,
            Some(name) => logs.join(format!("profile-{name}")),
        }
    }

    /// Session-local kernel object name: `Local\gloof.<object>` or
    /// `Local\gloof.profile.<name>.<object>`.
    pub fn object_name(&self, object: &str) -> String {
        object_name_with(DEFAULT_DIR, self.name.as_deref(), object)
    }

    /// The same object under its `loof` era name: a gloof core asks a core of that era to hand
    /// over through it.
    pub fn legacy_object_name(&self, object: &str) -> String {
        object_name_with(LEGACY_DIR, self.name.as_deref(), object)
    }

    /// Title of this profile's Settings window: `gloof Settings`, or `gloof Settings (<name>)`.
    /// GPUI fixes the window class, so the exact title is what tells the Settings windows of two
    /// profiles apart: the core closes, and a second launch focuses, only its own.
    pub fn settings_window_title(&self) -> String {
        match &self.name {
            None => "gloof Settings".to_owned(),
            Some(name) => format!("gloof Settings ({name})"),
        }
    }
}

/// Session-local kernel object name shared by every profile: `Local\gloof.<object>`.
pub fn shared_object_name(object: &str) -> String {
    object_name_with(DEFAULT_DIR, None, object)
}

fn object_name_with(root: &str, profile: Option<&str>, object: &str) -> String {
    match profile {
        None => format!("Local\\{root}.{object}"),
        Some(name) => format!("Local\\{root}.profile.{name}.{object}"),
    }
}

fn dir_name_with(root: &str, profile: Option<&str>) -> String {
    match profile {
        None => root.to_owned(),
        Some(name) => format!("{root}-profile-{name}"),
    }
}

/// `%APPDATA%\gloof`, the public roaming root: the log folder of every profile, and the
/// whole roaming root of the default profile.
pub fn public_roaming_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|appdata| public_roaming_dir_in(&appdata))
}

fn public_roaming_dir_in(appdata: &Path) -> PathBuf {
    appdata.join(PUBLIC_DIR)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Profile {
        Profile::parse(Some(name)).unwrap()
    }

    #[test]
    fn absent_or_empty_is_default() {
        assert_eq!(Profile::parse(None), Ok(Profile::DEFAULT));
        assert_eq!(Profile::parse(Some("")), Ok(Profile::DEFAULT));
        assert!(Profile::DEFAULT.is_default());
    }

    #[test]
    fn default_roots_and_objects_are_gloof() {
        let profile = Profile::DEFAULT;
        assert_eq!(profile.dir_name(), "gloof");
        assert_eq!(profile.legacy_dir_name(), "loof");
        assert_eq!(profile.settings_window_title(), "gloof Settings");
        assert_eq!(
            profile.object_name("core.instance"),
            r"Local\gloof.core.instance"
        );
        assert_eq!(
            profile.object_name("core.restart"),
            r"Local\gloof.core.restart"
        );
        assert_eq!(
            profile.legacy_object_name("core.instance"),
            r"Local\loof.core.instance"
        );
        assert_eq!(
            shared_object_name(SETTINGS_UNINSTALL_OBJECT),
            r"Local\gloof.settings.uninstall"
        );
        let (roaming, local) = (dirs::config_dir(), dirs::data_local_dir());
        assert_eq!(
            profile.roaming_dir(),
            roaming.as_ref().map(|root| root.join("gloof"))
        );
        assert_eq!(
            profile.local_dir(),
            local.as_ref().map(|root| root.join("gloof"))
        );
        assert_eq!(
            profile.legacy_roaming_dir(),
            roaming.as_ref().map(|root| root.join("loof"))
        );
        assert_eq!(
            profile.legacy_local_dir(),
            local.as_ref().map(|root| root.join("loof"))
        );
        // The local root of the default profile is the Velopack install root.
        assert_eq!(profile.local_dir(), install::expected_public_install_root());
    }

    #[test]
    fn files_live_in_the_root_that_keeps_them() {
        let profile = Profile::DEFAULT;
        let (roaming, local) = (profile.roaming_dir().unwrap(), profile.local_dir().unwrap());
        // Durable: the roaming root.
        assert_eq!(profile.config_file(), Some(roaming.join("gloof.toml")));
        assert_eq!(
            profile.settings_ui_file(),
            Some(roaming.join("settings-ui.json"))
        );
        assert_eq!(
            profile.scratchpad_file(),
            Some(roaming.join("scratchpad.txt"))
        );
        assert_ne!(named("gpui").scratchpad_file(), profile.scratchpad_file());
        assert_eq!(
            profile.taskbar_recovery_marker(),
            Some(roaming.join("taskbar-recovery.state"))
        );
        // Rebuilt or per session: the local root, which the uninstallation removes.
        assert_eq!(profile.icon_cache_dir(), Some(local.join("icons")));
        // Velopack reserves `app-*` and `staging` in its root (legacy Squirrel migration).
        let icons = ICONS_DIR.to_ascii_lowercase();
        assert!(!icons.starts_with("app-") && icons != "staging");
        // Where the `loof` era kept the marker.
        assert_eq!(
            profile.legacy_taskbar_recovery_marker(),
            profile
                .legacy_local_dir()
                .map(|root| root.join("taskbar-recovery.state"))
        );
        assert_ne!(
            named("gpui").taskbar_recovery_marker(),
            profile.taskbar_recovery_marker()
        );
    }

    #[test]
    fn named_profile_shares_nothing_with_default() {
        let profile = named("gpui-1");
        let default = Profile::DEFAULT;
        assert_eq!(profile.name(), Some("gpui-1"));
        assert_eq!(profile.dir_name(), "gloof-profile-gpui-1");
        assert_eq!(profile.legacy_dir_name(), "loof-profile-gpui-1");
        assert_eq!(profile.settings_window_title(), "gloof Settings (gpui-1)");
        assert_ne!(profile.roaming_dir(), default.roaming_dir());
        assert_ne!(profile.local_dir(), default.local_dir());
        assert_eq!(
            profile.object_name("core.instance"),
            r"Local\gloof.profile.gpui-1.core.instance"
        );
        assert_ne!(
            profile.object_name(SETTINGS_INSTANCE_OBJECT),
            default.object_name(SETTINGS_INSTANCE_OBJECT)
        );
        // No named root may nest inside the default one, and vice versa.
        for (named_root, default_root) in [
            (profile.local_dir().unwrap(), default.local_dir().unwrap()),
            (
                profile.roaming_dir().unwrap(),
                default.roaming_dir().unwrap(),
            ),
        ] {
            assert!(!named_root.starts_with(&default_root));
            assert!(!default_root.starts_with(&named_root));
        }
    }

    #[test]
    fn logs_live_under_the_public_name_and_named_profiles_get_their_own_folder() {
        let appdata = Path::new(r"C:\Users\tester\AppData\Roaming");
        assert_eq!(
            Profile::DEFAULT.logs_dir_in(appdata),
            Path::new(r"C:\Users\tester\AppData\Roaming\gloof\logs")
        );
        assert_eq!(
            named("gpui-1").logs_dir_in(appdata),
            Path::new(r"C:\Users\tester\AppData\Roaming\gloof\logs\profile-gpui-1")
        );
        assert_eq!(
            Profile::DEFAULT.logs_dir(),
            dirs::config_dir().map(|root| root.join("gloof").join("logs"))
        );
        // The default roaming root is the public one; logs never enter a local root,
        // which the uninstallation removes, nor a named profile's roots.
        assert_eq!(public_roaming_dir(), Profile::DEFAULT.roaming_dir());
        let logs = Profile::DEFAULT.logs_dir().unwrap();
        assert!(!logs.starts_with(Profile::DEFAULT.local_dir().unwrap()));
        let gpui = named("gpui-1");
        assert!(!logs.starts_with(gpui.roaming_dir().unwrap()));
        assert!(!logs.starts_with(gpui.local_dir().unwrap()));
        // The candidate marker never changes where logs go.
        let candidate = named("gpui-1").with_candidate(Some("1")).unwrap();
        assert_eq!(candidate.logs_dir(), named("gpui-1").logs_dir());
    }

    #[test]
    fn rejects_names_that_could_escape_or_collide() {
        for value in [
            "GPUI",
            "a b",
            "../x",
            "a\\b",
            "a/b",
            "a.b",
            "-a",
            "a-",
            "é",
            "a_b",
            "123456789012345678901234567890123",
        ] {
            assert!(Profile::parse(Some(value)).is_err(), "{value:?} accepted");
        }
        assert!(Profile::parse(Some("12345678901234567890123456789012")).is_ok());
    }

    #[test]
    fn candidate_requires_a_named_profile() {
        assert_eq!(
            Profile::DEFAULT.with_candidate(Some("1")),
            Err(InvalidProfile::CandidateWithoutProfile)
        );
        let candidate = named("gpui").with_candidate(Some("1")).unwrap();
        assert!(candidate.is_candidate() && !candidate.owns_system_effects());
        let normal = named("gpui").with_candidate(None).unwrap();
        assert!(!normal.is_candidate() && normal.owns_system_effects());
        assert!(Profile::DEFAULT.owns_system_effects());
        for value in ["0", "true", "yes", " 1"] {
            assert_eq!(
                named("gpui").with_candidate(Some(value)),
                Err(InvalidProfile::Candidate(value.to_owned()))
            );
        }
        // The marker never changes where data lives.
        assert_eq!(candidate.local_dir(), named("gpui").local_dir());
    }

    #[test]
    fn error_names_the_variable() {
        let error = Profile::parse(Some("A")).unwrap_err().to_string();
        assert!(error.contains(ENV) && error.contains("\"A\""));
    }
}

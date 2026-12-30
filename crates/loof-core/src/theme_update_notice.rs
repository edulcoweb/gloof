//! The one notification about Theme updates (amendment of 10 November 2026).
//!
//! A new version of gloof may ship new versions of Themes and layers. Nothing is ever applied
//! without the user's answer, and the answer is given in the Updates page of Settings. The core says
//! so **once per version of gloof**: at the first start of a version, a few seconds after it is up,
//! a Windows toast tells how many of the user's Themes have a new version, with `Review` (opens
//! Settings on `Updates`) and `Dismiss`. When Settings is open at that moment the user is already
//! looking at the counter, so the version is counted as seen and nothing shows.
//!
//! What is shown, and whether, is [`decide`], a pure function. The rest is the thread that waits,
//! asks, and remembers the version in `shipped/notified-version` beside the references.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use loof_ipc::SurfaceId;
use loof_ipc::update::ThemeWaiting;
use loof_winsys::toast::{self, ToastAction};

use crate::publisher::Publisher;
use crate::settings::{self, SettingsState};

/// The title of the toast.
pub(crate) const TITLE: &str = "Theme updates";

/// How long the core is up before it looks: the Themes are loaded, and Settings, if the user just
/// opened it, has had the time to connect.
const SETTLE: Duration = Duration::from_secs(10);

/// The file, beside the references of the shipped Themes, that holds the version of gloof the user
/// was last told about.
const SEEN_FILE: &str = "notified-version";

/// The file, beside [`SEEN_FILE`], that holds the Theme updates whose element the user hid in the
/// Bar: one `id@version` per line.
const HIDDEN_FILE: &str = "bar-hidden";

/// The protocol `Review` activates. Registered for the current user at the first toast.
const SCHEME: &str = "gloof-settings";

/// The page of Settings the notification leads to.
pub(crate) const ROUTE: &str = "updates";

/// The route of Settings the protocol opens.
const ROUTE_ARGUMENT: &str = "--route=updates";

/// What the toast says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NoticeText {
    pub title: &'static str,
    pub body: String,
}

/// Whether the user has been told, or has been counted as told, about this version of gloof.
pub(crate) fn already_seen(current: &str, seen: Option<&str>) -> bool {
    seen.map(str::trim) == Some(current)
}

/// The toast to show, if any: `current` is the version of gloof running, `seen` the one the user was
/// told about last, `waiting` the names of the Themes and layers with a new version, and
/// `settings_connected` whether Settings is open.
pub(crate) fn decide(
    current: &str,
    seen: Option<&str>,
    waiting: &[String],
    settings_connected: bool,
) -> Option<NoticeText> {
    if already_seen(current, seen) || settings_connected {
        return None;
    }
    let body = match waiting {
        [] => return None,
        [only] => format!("{only} has a new version. Nothing changes until you choose."),
        many => format!(
            "{} of your Themes have a new version. Nothing changes until you choose.",
            many.len()
        ),
    };
    Some(NoticeText { title: TITLE, body })
}

/// Whether a notification of the system center is this one: shown under gloof's own identity, with
/// this title. The Bar's notifications Module opens Settings on [`ROUTE`] for it, as the toast does,
/// instead of launching the source application, which gloof's identity is not.
pub(crate) fn is_notice(aumid: &str, title: &str) -> bool {
    aumid.trim().eq_ignore_ascii_case(toast::AUMID) && title.trim() == TITLE
}

/// Whether a successful `settings.*` command may change the Theme updates waiting: a save (an
/// answer, `Go back`), a reload, and the commands that add, bring back or remove a Theme. Never the
/// live ones (`validate`, the previews), which come at the pace of a slider.
pub(crate) fn may_change_updates(method: &str) -> bool {
    use loof_ipc::settings::method as m;
    [
        m::SAVE,
        m::RELOAD,
        m::THEME_RESTORE,
        m::THEME_BRING_BACK,
        m::THEME_DELETE,
        m::THEME_IMPORT,
    ]
    .contains(&method)
}

/// The key of a Theme update in [`HIDDEN_FILE`].
fn hidden_key(theme: &ThemeWaiting) -> String {
    format!("{}@{}", theme.id, theme.version)
}

/// What the Bar's element shows of `waiting`: all of them, unless the user hid every one;
/// a Theme with a version the element did not show brings them all back.
pub(crate) fn shown_in_bar(waiting: Vec<ThemeWaiting>, hidden: &[String]) -> Vec<ThemeWaiting> {
    if waiting
        .iter()
        .all(|theme| hidden.contains(&hidden_key(theme)))
    {
        return Vec::new();
    }
    waiting
}

/// The hidden keys once the user hid `showed`: only those still waiting, so the file never grows,
/// and a stale request (an older version) hides nothing.
pub(crate) fn hide_in_bar(
    waiting: &[ThemeWaiting],
    hidden: &[String],
    showed: &[ThemeWaiting],
) -> Vec<String> {
    waiting
        .iter()
        .map(hidden_key)
        .filter(|key| hidden.contains(key) || showed.iter().any(|theme| hidden_key(theme) == *key))
        .collect()
}

/// The Theme updates of the Bar's update element, read from Settings' state at each push.
pub(crate) struct BarThemes {
    settings: Arc<SettingsState>,
    hidden: Mutex<Vec<String>>,
}

impl BarThemes {
    pub(crate) fn new(settings: Arc<SettingsState>) -> Self {
        let hidden = settings
            .themes_root()
            .and_then(|root| std::fs::read_to_string(hidden_path(&root)).ok())
            .map(|text| {
                text.lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            settings,
            hidden: Mutex::new(hidden),
        }
    }

    fn waiting(&self) -> Vec<ThemeWaiting> {
        self.settings
            .theme_updates_waiting_versions()
            .unwrap_or_default()
    }

    fn hidden(&self) -> MutexGuard<'_, Vec<String>> {
        self.hidden.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl crate::update::session::ThemeSource for BarThemes {
    fn shown(&self) -> Vec<ThemeWaiting> {
        let waiting = self.waiting();
        shown_in_bar(waiting, &self.hidden())
    }

    fn hide(&self, showed: &[ThemeWaiting]) {
        let waiting = self.waiting();
        let mut hidden = self.hidden();
        *hidden = hide_in_bar(&waiting, &hidden, showed);
        let Some(root) = self.settings.themes_root() else {
            return;
        };
        let path = hidden_path(&root);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text: String = hidden.iter().map(|key| format!("{key}\n")).collect();
        if let Err(error) = crate::config::write_atomic(&path, &text) {
            // Hidden for this session at least; the next one shows them again.
            eprintln!("[loof-core] theme updates: the hidden Bar element was not kept ({error})");
        }
    }
}

fn hidden_path(themes_root: &Path) -> std::path::PathBuf {
    themes_root.join("shipped").join(HIDDEN_FILE)
}

fn seen_path(themes_root: &Path) -> std::path::PathBuf {
    themes_root.join("shipped").join(SEEN_FILE)
}

/// Starts the check for this run. It never blocks the start and never fails it.
pub(crate) fn spawn(settings: Arc<SettingsState>, publisher: Arc<Publisher>) {
    let Some(root) = settings.themes_root() else {
        return;
    };
    let current = settings::installed_app_version();
    let path = seen_path(&root);
    let seen = std::fs::read_to_string(&path).ok();
    if already_seen(&current, seen.as_deref()) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("theme-update-notice".to_owned())
        .spawn(move || {
            std::thread::sleep(SETTLE);
            let waiting = settings.theme_updates_waiting().unwrap_or_default();
            let connected = publisher.has_surface(&SurfaceId::internal_settings());
            let notice = decide(&current, seen.as_deref(), &waiting, connected);
            // Told, or counted as told: either way this version is not looked at again.
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(error) = crate::config::write_atomic(&path, &current) {
                eprintln!("[loof-core] theme updates: the notified version was not kept ({error})");
            }
            if let Some(notice) = notice {
                show(&notice);
            }
        });
    if let Err(error) = spawned {
        eprintln!("[loof-core] theme updates: the notification thread did not start ({error})");
    }
}

fn show(notice: &NoticeText) {
    let command = match crate::control_tray::settings_executable_path() {
        Ok(path) => toast::protocol_command(&path, ROUTE_ARGUMENT),
        Err(error) => {
            eprintln!("[loof-core] theme updates: Settings was not found ({error})");
            return;
        }
    };
    // SAFETY: apartment initialization of this thread, before the WinRT calls; an existing
    // apartment is kept.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
    let uri = format!("{SCHEME}:updates");
    let result = toast::show_with_actions(
        notice.title,
        &notice.body,
        Some(&uri),
        &[
            ToastAction::Protocol {
                label: "Review",
                uri: &uri,
            },
            ToastAction::Dismiss { label: "Dismiss" },
        ],
        Some((SCHEME, "gloof Settings", &command)),
    );
    if let Err(error) = result {
        eprintln!("[loof-core] theme updates: the notification was not shown ({error})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn one_theme_is_named() {
        let notice = decide("0.2.0", Some("0.1.0"), &names(&["Daylight"]), false).unwrap();
        assert_eq!(notice.title, "Theme updates");
        assert_eq!(
            notice.body,
            "Daylight has a new version. Nothing changes until you choose."
        );
    }

    #[test]
    fn several_themes_are_counted() {
        let notice = decide("0.2.0", None, &names(&["A", "B", "C", "D"]), false).unwrap();
        assert_eq!(
            notice.body,
            "4 of your Themes have a new version. Nothing changes until you choose."
        );
    }

    #[test]
    fn a_version_already_seen_says_nothing_again() {
        assert!(decide("0.2.0", Some("0.2.0"), &names(&["Daylight"]), false).is_none());
        assert!(decide("0.2.0", Some("0.2.0\n"), &names(&["Daylight"]), false).is_none());
        assert!(already_seen("0.2.0", Some("0.2.0")));
        assert!(!already_seen("0.2.0", Some("0.1.0")));
        assert!(!already_seen("0.2.0", None));
    }

    #[test]
    fn the_notice_is_recognized_by_gloof_s_identity_and_its_title() {
        assert!(is_notice("gloof.clock", "Theme updates"));
        assert!(is_notice("GLOOF.CLOCK", "Theme updates"));
        // A timer of the Date & time Module, under the same identity.
        assert!(!is_notice("gloof.clock", "Timer ended"));
        // Another application cannot borrow the title.
        assert!(!is_notice("Contoso.App", "Theme updates"));
        assert!(!is_notice("", "Theme updates"));
        assert_eq!(format!("--route={ROUTE}"), ROUTE_ARGUMENT);
    }

    #[test]
    fn only_the_commands_that_can_answer_an_update_refresh_the_bar() {
        assert!(may_change_updates("settings.save"));
        assert!(may_change_updates("settings.theme.import"));
        assert!(!may_change_updates("settings.validate"));
        assert!(!may_change_updates("settings.theme.preview"));
    }

    fn theme(id: &str, version: &str) -> ThemeWaiting {
        ThemeWaiting {
            id: id.to_owned(),
            name: id.to_owned(),
            version: version.to_owned(),
        }
    }

    #[test]
    fn the_bar_shows_the_theme_updates_until_all_are_hidden() {
        let waiting = vec![theme("daylight", "1.1.0"), theme("paper", "2.0.0")];
        assert_eq!(shown_in_bar(waiting.clone(), &[]), waiting);
        let hidden = hide_in_bar(&waiting, &[], &waiting);
        assert_eq!(hidden, ["daylight@1.1.0", "paper@2.0.0"]);
        assert!(shown_in_bar(waiting.clone(), &hidden).is_empty());
        // One answered in Settings: the other stays hidden.
        assert!(shown_in_bar(vec![theme("paper", "2.0.0")], &hidden).is_empty());
        // Nothing waits: nothing to show.
        assert!(shown_in_bar(Vec::new(), &[]).is_empty());
    }

    #[test]
    fn a_version_the_bar_did_not_show_brings_them_all_back() {
        let shown = vec![theme("daylight", "1.1.0")];
        let hidden = hide_in_bar(&shown, &[], &shown);
        // A newer Daylight.
        let newer = vec![theme("daylight", "1.2.0")];
        assert_eq!(shown_in_bar(newer.clone(), &hidden), newer);
        // Another Theme gets a version: both come back.
        let more = vec![theme("daylight", "1.1.0"), theme("paper", "2.0.0")];
        assert_eq!(shown_in_bar(more.clone(), &hidden), more);
    }

    #[test]
    fn hiding_keeps_only_what_still_waits_and_ignores_a_stale_request() {
        let waiting = vec![theme("daylight", "1.1.0")];
        let hidden = vec!["paper@2.0.0".to_owned()];
        // The request showed an older Daylight: nothing of it is hidden, and Paper no longer waits.
        assert!(hide_in_bar(&waiting, &hidden, &[theme("daylight", "1.0.5")]).is_empty());
        assert_eq!(
            hide_in_bar(&waiting, &hidden, &[theme("daylight", "1.1.0")]),
            ["daylight@1.1.0"]
        );
    }

    #[test]
    fn nothing_is_said_when_nothing_waits_or_settings_is_open() {
        assert!(decide("0.2.0", Some("0.1.0"), &[], false).is_none());
        assert!(decide("0.2.0", Some("0.1.0"), &names(&["Daylight"]), true).is_none());
    }
}
